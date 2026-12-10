//! Delay-gradient congestion control (Google Congestion Control style) for VmaX.
//!
//! The host never guesses about the last mile.  The Android client measures the
//! arrival time of every video shard and echoes a compact 16 ms feedback report
//! back to the host.  The host turns `send_delta` / `recv_delta` into an
//! accumulated one-way-delay trend, detects bufferbloat before loss, and emits
//! a target bitrate for the NVENC rate-control loop.
//!
//! Wire compatibility:
//! * Feedback reports use channel `0x05` and a fixed 248-byte little-endian
//!   `FeedbackPacket`.  They are deliberately small enough for a single
//!   unfragmented mobile datagram.
//! * The media packet format is unchanged.  Samples reference an existing
//!   `(frame_id, chunk_idx)` pair, which is already present in
//!   `VideoChunkHeader`.
//!
//! Reference behaviour is modelled on WebRTC's `AimdRateControl`,
//! `TrendlineEstimator` and `OveruseDetector`, simplified for a one-way video
//! stream with a host-side encoder.

use crate::bitrate::{BitrateDecision, CongestionState};
use crate::encoder_recovery::NvencRateParams;
use crate::protocol::ChannelId;
use bytemuck::{Pod, Zeroable};
use bytes::{BufMut, Bytes, BytesMut};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

pub const FEEDBACK_MAGIC: u32 = 0x564D_5846; // "VMXF"
pub const FEEDBACK_VERSION: u8 = 1;
pub const MAX_ARRIVAL_SAMPLES: usize = 12;
/// 100 Hz delay-gradient sampling. Faster than a 60 Hz frame so a transit
/// increase is caught before the modem buffer fills and packets drop.
pub const FEEDBACK_INTERVAL: Duration = Duration::from_millis(10);

/// Minimum bitrate floor — 2 Mbps keeps text readable on thin links.
pub const DEFAULT_MIN_BITRATE_BPS: u32 = 2_000_000;
pub const DEFAULT_MAX_BITRATE_BPS: u32 = crate::bitrate::MAX_VIDEO_BITRATE_BPS;

/// How many consecutive feedback intervals with no samples before the
/// delay gradient is considered stale and reset. At 10 ms/interval,
/// 8 = 80 ms (≈5 frames at 60 FPS). Longer than a frame but short
/// enough that idle-screen pauses don't keep stale queue evidence.
const IDLE_SAMPLE_RESET_INTERVALS: u32 = 8;

/// Delay gradient threshold (ms/s) for declaring Overusing.
/// WebRTC uses ~12.5; we use 9.0 for delay-sensitive game streaming.
/// Lower = more sensitive to queue buildup, earlier backoff.
const DEFAULT_DELAY_THRESHOLD_MS_PER_S: f64 = 9.0;

/// Hold time before a state transition commits. Prevents single-sample
/// fluctuations from triggering backoff/backon cycles.
const DEFAULT_STATE_HOLD: Duration = Duration::from_millis(10);

/// The client has packets missing from `nack_bitmap`.
pub const FLAG_NACK: u8 = 1 << 0;
/// The client explicitly asks for a reference refresh (RFI).
pub const FLAG_RFI: u8 = 1 << 1;
/// At least one NACK bit is set for a *complete* frame that the decoder needs.
pub const FLAG_FRAME_DAMAGED: u8 = 1 << 2;
const ARRIVAL_PARITY: u16 = 1;

/// One video shard arrival.  `frame_id` and `chunk_idx` map back to the
/// `VideoChunkHeader` the host sent, so the host can recover the matching send
/// timestamp without changing the media packet layout.
///
/// Parity uses a distinct sample flag because parity and data indices can overlap.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct ArrivalSample {
    pub frame_id: u32,
    pub chunk_idx: u16,
    pub flags: u16,
    pub arrival_ts_us: u64,
}

/// Fixed-size ACK / congestion feedback datagram (channel `0x05`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct FeedbackPacket {
    pub magic: u32,
    pub version: u8,
    pub flags: u8,
    pub sample_count: u8,
    pub reserved: u8,
    pub report_seq: u32,
    /// Client's current RTT estimate in microseconds (from QUIC / Ping).
    pub rtt_us: u32,
    /// Client monotonic clock, microseconds.  Only differences matter.
    pub client_ts_us: u64,
    pub highest_frame_id: u32,
    /// Highest frame that the reassembler and FEC fully recovered.
    pub last_intact_frame_id: u32,
    /// Bit `i` means frame `highest_frame_id - i` has at least one missing shard.
    pub nack_bitmap: u64,
    /// Cumulative video payload bytes received, for throughput estimation.
    pub recv_video_bytes: u64,
    /// Client-measured RFC 3550 interarrival jitter.
    pub recv_jitter_us: u32,
    /// Feedback-report loss measured by the host.  The client leaves this zero.
    pub ack_loss_permille: u16,
    /// Media loss estimated by the client.
    pub loss_permille: u16,
    pub samples: [ArrivalSample; MAX_ARRIVAL_SAMPLES],
}

const _: () = assert!(core::mem::size_of::<FeedbackPacket>() == 248);
const _: () = assert!(core::mem::size_of::<ArrivalSample>() == 16);

impl FeedbackPacket {
    pub fn new(report_seq: u32, client_ts_us: u64) -> Self {
        Self {
            magic: FEEDBACK_MAGIC,
            version: FEEDBACK_VERSION,
            report_seq,
            client_ts_us,
            ..Self::default()
        }
    }

    /// Wire bytes including the one-byte VmaX channel tag.
    pub fn encode_datagram(&self) -> Bytes {
        let mut out = BytesMut::with_capacity(1 + core::mem::size_of::<Self>());
        out.put_u8(ChannelId::Feedback as u8);
        out.extend_from_slice(bytemuck::bytes_of(self));
        out.freeze()
    }

    pub fn decode_datagram(buf: &[u8]) -> Option<Self> {
        if buf.len() != 1 + core::mem::size_of::<Self>()
            || buf.first().copied() != Some(ChannelId::Feedback as u8)
        {
            return None;
        }
        let packet: Self = bytemuck::pod_read_unaligned(&buf[1..]);
        if packet.magic != FEEDBACK_MAGIC
            || packet.version != FEEDBACK_VERSION
            || packet.sample_count as usize > MAX_ARRIVAL_SAMPLES
        {
            return None;
        }
        Some(packet)
    }

    pub fn has_flag(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// Client-side feedback builder.  Call `on_video_datagram` from the datagram
/// receive loop, `note_frame_completed` when the reassembler emits a full
/// frame, then `build` every 16 ms from the client's telemetry tick.
pub struct FeedbackBuilder {
    origin: Instant,
    report_seq: u32,
    samples: VecDeque<ArrivalSample>,
    last_report: Instant,
    last_arrival_us: Option<u64>,
    last_sent_us: Option<u64>,
    last_jitter_frame: Option<u32>,
    jitter_us: f64,
    recv_video_bytes: u64,
    highest_frame_id: u32,
    last_intact_frame_id: u32,
    nack_bitmap: u64,
    loss_permille: u16,
    rtt_us: u32,
    flags: u8,
}

impl Default for FeedbackBuilder {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            report_seq: 0,
            samples: VecDeque::with_capacity(MAX_ARRIVAL_SAMPLES),
            last_report: Instant::now(),
            last_arrival_us: None,
            last_sent_us: None,
            last_jitter_frame: None,
            jitter_us: 0.0,
            recv_video_bytes: 0,
            highest_frame_id: 0,
            last_intact_frame_id: 0,
            nack_bitmap: 0,
            loss_permille: 0,
            rtt_us: 0,
            flags: 0,
        }
    }
}

impl FeedbackBuilder {
    pub fn new(now: Instant) -> Self {
        Self {
            origin: now,
            last_report: now,
            ..Self::default()
        }
    }

    /// `sent_ts_us` is `VideoChunkHeader::timestamp_us` (capture timestamp on
    /// the host).  `arrival` is the client monotonic Instant.
    pub fn on_video_datagram(
        &mut self,
        frame_id: u32,
        chunk_idx: u16,
        sent_ts_us: u64,
        arrival: Instant,
        payload_len: usize,
        parity: bool,
    ) {
        self.highest_frame_id = self.highest_frame_id.max(frame_id);
        self.recv_video_bytes = self.recv_video_bytes.saturating_add(payload_len as u64);

        let arrival_us = arrival.saturating_duration_since(self.origin).as_micros() as u64;
        if self.last_jitter_frame.is_none_or(|last| frame_id > last) {
            if let (Some(prev_arrival), Some(prev_sent)) = (self.last_arrival_us, self.last_sent_us)
            {
                // RFC 3550 interarrival jitter, using capture timestamps to remove
                // the host's frame cadence from the arrival delta.
                let recv_delta = arrival_us.saturating_sub(prev_arrival) as i64;
                let send_delta = sent_ts_us.saturating_sub(prev_sent) as i64;
                let d = (recv_delta - send_delta).unsigned_abs() as f64;
                self.jitter_us += (d - self.jitter_us) / 16.0;
            }
            self.last_arrival_us = Some(arrival_us);
            self.last_sent_us = Some(sent_ts_us);
            self.last_jitter_frame = Some(frame_id);
        }

        self.samples.push_back(ArrivalSample {
            frame_id,
            chunk_idx,
            flags: if parity { ARRIVAL_PARITY } else { 0 },
            arrival_ts_us: arrival_us,
        });
        while self.samples.len() > MAX_ARRIVAL_SAMPLES {
            self.samples.pop_front();
        }
    }

    /// `frame_id` is complete and decodable.  This is the value echoed in
    /// `last_intact_frame_id` and drives host-side RFI decisions.
    pub fn note_frame_completed(&mut self, frame_id: u32) {
        self.note_completed_video(frame_id, false);
    }

    pub fn note_completed_video(&mut self, frame_id: u32, independent: bool) {
        if independent
            || self.last_intact_frame_id == 0
            || frame_id == self.last_intact_frame_id.wrapping_add(1)
        {
            self.last_intact_frame_id = frame_id;
        } else if frame_id > self.last_intact_frame_id {
            self.note_missing(self.last_intact_frame_id.wrapping_add(1));
            // The loss is reported via NACK/FRAME_DAMAGED; freezing here made the host's gap grow until it forced an IDR.
            self.last_intact_frame_id = frame_id;
        }
    }

    pub fn note_missing(&mut self, frame_id: u32) {
        if frame_id > self.highest_frame_id {
            return;
        }
        let bit = self.highest_frame_id.saturating_sub(frame_id);
        if bit < 64 {
            self.nack_bitmap |= 1u64 << bit;
            self.flags |= FLAG_NACK | FLAG_FRAME_DAMAGED;
        }
    }

    pub fn note_rfi(&mut self) {
        self.flags |= FLAG_RFI;
    }

    pub fn set_loss_permille(&mut self, loss_permille: u16) {
        self.loss_permille = loss_permille;
    }

    pub fn set_rtt(&mut self, rtt: Duration) {
        self.rtt_us = rtt.as_micros().min(u128::from(u32::MAX)) as u32;
    }

    pub fn p95_jitter_us(&self) -> u32 {
        self.jitter_us.min(f64::from(u32::MAX)) as u32
    }

    /// Returns `None` until the 20 ms report interval has elapsed.
    pub fn build(&mut self, now: Instant) -> Option<FeedbackPacket> {
        if now.saturating_duration_since(self.last_report) < FEEDBACK_INTERVAL {
            return None;
        }
        self.last_report = now;

        let count = self.samples.len().min(MAX_ARRIVAL_SAMPLES);
        let mut samples = [ArrivalSample::default(); MAX_ARRIVAL_SAMPLES];
        for (dst, sample) in samples[..count]
            .iter_mut()
            .zip(self.samples.iter().skip(self.samples.len() - count))
        {
            *dst = *sample;
        }
        self.samples.clear();

        let packet = FeedbackPacket {
            magic: FEEDBACK_MAGIC,
            version: FEEDBACK_VERSION,
            flags: std::mem::take(&mut self.flags),
            sample_count: count as u8,
            reserved: 0,
            report_seq: self.report_seq,
            rtt_us: self.rtt_us,
            client_ts_us: now.saturating_duration_since(self.origin).as_micros() as u64,
            highest_frame_id: self.highest_frame_id,
            last_intact_frame_id: self.last_intact_frame_id,
            nack_bitmap: self.nack_bitmap,
            recv_video_bytes: self.recv_video_bytes,
            recv_jitter_us: self.p95_jitter_us(),
            ack_loss_permille: 0,
            loss_permille: self.loss_permille,
            samples,
        };
        self.report_seq = self.report_seq.wrapping_add(1);
        self.nack_bitmap = 0;
        Some(packet)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelayState {
    Normal,
    Overusing,
    Underusing,
}

/// Sliding-window linear regression over accumulated one-way delay.
pub struct DelayGradient {
    window: VecDeque<(f64, f64)>, // (time_us since first sample, accumulated_delay_us)
    accumulated_delay_us: f64,
    previous: Option<(u64, u64)>, // (send_us, arrival_us)
    state: DelayState,
    state_since: Option<Instant>,
    threshold_ms_per_s: f64,
    hold: Duration,
    last_trend_ms_per_s: f64,
    /// Count of consecutive feedback intervals with no arrival samples.
    /// Used to reset stale delay evidence when the stream goes idle.
    idle_intervals: u32,
}

impl DelayGradient {
    pub fn new() -> Self {
        Self::with_params(DEFAULT_DELAY_THRESHOLD_MS_PER_S, DEFAULT_STATE_HOLD)
    }

    /// Create with custom sensitivity for different network profiles.
    /// - `threshold_ms_per_s`: lower = more sensitive to queue buildup (earlier backoff)
    /// - `hold`: minimum time in a state before transitioning
    pub fn with_params(threshold_ms_per_s: f64, hold: Duration) -> Self {
        Self {
            window: VecDeque::with_capacity(24),
            accumulated_delay_us: 0.0,
            previous: None,
            state: DelayState::Normal,
            state_since: None,
            threshold_ms_per_s,
            hold,
            last_trend_ms_per_s: 0.0,
            idle_intervals: 0,
        }
    }

    pub fn reset(&mut self) {
        self.window.clear();
        self.previous = None;
        self.accumulated_delay_us = 0.0;
        self.state = DelayState::Normal;
        self.state_since = None;
        self.last_trend_ms_per_s = 0.0;
        self.idle_intervals = 0;
    }

    /// Feed a pair of timestamps in microseconds.  `send_us` and `arrival_us`
    /// may use different clock origins; the offset cancels in the deltas.
    pub fn push(&mut self, send_us: u64, arrival_us: u64, now: Instant) -> DelayState {
        let Some((prev_send, prev_arrival)) = self.previous.replace((send_us, arrival_us)) else {
            return self.state;
        };

        if send_us < prev_send || arrival_us < prev_arrival {
            self.previous = Some((prev_send, prev_arrival));
            return self.state;
        }
        let send_delta = send_us.saturating_sub(prev_send) as f64;
        let recv_delta = arrival_us.saturating_sub(prev_arrival) as f64;
        let delay_delta = recv_delta - send_delta;
        // Clamp pathological counter jumps (clock changes, wrap).
        let delay_delta = delay_delta.clamp(-250_000.0, 250_000.0);
        self.accumulated_delay_us += delay_delta;

        let x = arrival_us as f64;
        self.window.push_back((x, self.accumulated_delay_us));
        while self.window.len() > 20 {
            self.window.pop_front();
        }
        self.last_trend_ms_per_s = self.trend_slope_ms_per_s();
        self.update_state(now)
    }

    fn trend_slope_ms_per_s(&self) -> f64 {
        if self.window.len() < 3 {
            return 0.0;
        }
        let n = self.window.len() as f64;
        let x0 = self.window.front().map(|s| s.0).unwrap_or(0.0);
        let (mut sum_x, mut sum_y, mut sum_xy, mut sum_xx) = (0.0, 0.0, 0.0, 0.0);
        for &(x, y) in &self.window {
            let x = x - x0;
            sum_x += x;
            sum_y += y;
            sum_xy += x * y;
            sum_xx += x * x;
        }
        let denom = n * sum_xx - sum_x * sum_x;
        if denom.abs() < f64::EPSILON {
            return 0.0;
        }
        // slope is us/us.  Convert to ms/s: (us/1000) / (us/1e6) = slope*1000.
        let slope = (n * sum_xy - sum_x * sum_y) / denom;
        slope * 1000.0
    }

    fn update_state(&mut self, now: Instant) -> DelayState {
        let trend = self.last_trend_ms_per_s;
        let next = if trend > self.threshold_ms_per_s {
            DelayState::Overusing
        } else if trend < -self.threshold_ms_per_s {
            DelayState::Underusing
        } else {
            DelayState::Normal
        };

        if next == self.state {
            self.state_since = None;
            return self.state;
        }
        let since = self.state_since.get_or_insert(now);
        if now.saturating_duration_since(*since) >= self.hold {
            self.state = next;
            self.state_since = None;
        }
        self.state
    }

    pub fn state(&self) -> DelayState {
        self.state
    }

    fn queue_growth_us(&self) -> f64 {
        let baseline = self.window.iter().map(|(_, delay)| *delay).fold(
            self.window
                .front()
                .map_or(0.0, |(_, delay)| *delay)
                .min(self.accumulated_delay_us),
            f64::min,
        );
        self.accumulated_delay_us - baseline
    }

    pub fn trend_ms_per_s(&self) -> f64 {
        self.last_trend_ms_per_s
    }
}

impl Default for DelayGradient {
    fn default() -> Self {
        Self::new()
    }
}

/// Send-side history used to map an echoed `(frame_id, chunk_idx)` back to the
/// host monotonic send timestamp.
struct SendHistory {
    origin: Instant,
    by_key: HashMap<u64, (u32, u64)>, // key -> (bytes, sent_us)
    order: VecDeque<(u64, Instant)>,
    capacity: usize,
}

impl SendHistory {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            by_key: HashMap::with_capacity(2048),
            order: VecDeque::with_capacity(2048),
            capacity: 4096,
        }
    }

    fn key(frame_id: u32, chunk_idx: u16, parity: bool) -> u64 {
        (u64::from(frame_id) << 17) | (u64::from(parity) << 16) | u64::from(chunk_idx)
    }

    fn record(&mut self, frame_id: u32, chunk_idx: u16, parity: bool, bytes: usize, sent: Instant) {
        let key = Self::key(frame_id, chunk_idx, parity);
        let sent_us = sent.saturating_duration_since(self.origin).as_micros() as u64;
        self.by_key
            .insert(key, (bytes.min(u32::MAX as usize) as u32, sent_us));
        self.order.push_back((key, sent));
        while self.order.len() > self.capacity {
            if let Some((old, _)) = self.order.pop_front() {
                self.by_key.remove(&old);
            }
        }
    }

    fn lookup(&self, frame_id: u32, chunk_idx: u16, parity: bool) -> Option<(u32, u64)> {
        self.by_key
            .get(&Self::key(frame_id, chunk_idx, parity))
            .copied()
    }
}

struct AckLossTracker {
    window: VecDeque<bool>,
    last_report_seq: Option<u32>,
}

impl AckLossTracker {
    fn new() -> Self {
        Self {
            window: VecDeque::with_capacity(128),
            last_report_seq: None,
        }
    }

    /// Returns the current ACK-loss estimate in permille.
    fn observe(&mut self, report_seq: u32) -> u16 {
        let Some(last) = self.last_report_seq else {
            self.last_report_seq = Some(report_seq);
            return 0;
        };
        let expected = last.wrapping_add(1);
        if report_seq == last || report_seq.wrapping_sub(last) > 1_000 {
            // Duplicate or reordered report; do not count it as loss.
            return self.permille();
        }
        let missing = report_seq.wrapping_sub(expected).min(64);
        for _ in 0..missing {
            self.window.push_back(true);
        }
        self.window.push_back(false);
        while self.window.len() > 100 {
            self.window.pop_front();
        }
        self.last_report_seq = Some(report_seq);
        self.permille()
    }

    fn permille(&self) -> u16 {
        if self.window.is_empty() {
            return 0;
        }
        let missing = self.window.iter().filter(|&&lost| lost).count();
        ((missing * 1000) / self.window.len()).min(1000) as u16
    }
}

struct ThroughputEstimator {
    last_bytes: Option<u64>,
    /// Client clock (`client_ts_us`) of the window start, so feedback-path jitter does not skew the rate.
    last_at: Option<u64>,
    bps: u64,
}

impl ThroughputEstimator {
    fn new() -> Self {
        Self {
            last_bytes: None,
            last_at: None,
            bps: 0,
        }
    }

    fn observe(&mut self, total_bytes: u64, client_ts_us: u64) {
        let (Some(prev), Some(at)) = (self.last_bytes, self.last_at) else {
            self.last_bytes = Some(total_bytes);
            self.last_at = Some(client_ts_us);
            return;
        };
        if total_bytes < prev || client_ts_us < at {
            self.last_bytes = Some(total_bytes);
            self.last_at = Some(client_ts_us);
            return;
        }
        // 10 ms reports catch 0 or 2 frames each, and the fast-attack filter then settles far below the real rate.
        let dt = (client_ts_us - at) as f64 / 1_000_000.0;
        if dt < 0.1 {
            return;
        }
        let sample = ((total_bytes - prev) as f64 * 8.0 / dt) as u64;
        self.bps = if self.bps == 0 {
            sample
        } else {
            // Fast attack, slow decay: a stalled link must show up immediately.
            if sample < self.bps {
                (self.bps as f64 * 0.5 + sample as f64 * 0.5) as u64
            } else {
                (self.bps as f64 * 0.85 + sample as f64 * 0.15) as u64
            }
        };
        self.last_bytes = Some(total_bytes);
        self.last_at = Some(client_ts_us);
    }

    fn bps(&self) -> u64 {
        self.bps
    }
}

/// Fraction of the current rate added per 100 ms increase tick once the path
/// has cut us down.  `current / 12` is 8.3% per tick, so a 25% cut is undone
/// in four ticks (400 ms) and a 50% cut in eight (800 ms): fast enough that a
/// one-off Wi-Fi retransmit burst does not leave the picture soft for seconds.
const RECOVERY_DIVISOR: u32 = 12;

/// Fraction of the current rate added per tick when probing *above* the
/// remembered ceiling.  `current / 256` is 0.39% per tick, about 4% per second
/// at 20 Mbps: a slow, non-disruptive probe of headroom we have not proven yet.
const PROBE_DIVISOR: u32 = 256;

/// Floor for the recovery step, so a 2 Mbps stream still climbs at a useful
/// 400 kbps/s rather than crawling.
const MIN_RECOVERY_STEP_BPS: u32 = 40_000;

/// Floor for the careful probe step.
const MIN_PROBE_STEP_BPS: u32 = 20_000;

/// How far below the remembered ceiling still counts as "recovering".  The last
/// 6% is probed carefully, which turns the steady state into a shallow
/// limit cycle instead of a full-rate overshoot every time.
const RECOVERY_HEADROOM_DIVISOR: u32 = 16;

/// Ticks spent clean above the ceiling before that rate is accepted as proven.
/// Keeps the fast-recovery target tracking a link that genuinely got better,
/// without ever jumping to an unproven rate.
const CEILING_PROMOTION_TICKS: u32 = 50;

/// Multiplicative decrease for a pure delay signal with no loss.  A queue that
/// is growing while nothing is being dropped is the mildest form of congestion,
/// and cutting a quarter of the bitrate for it is what makes a healthy link look
/// soft.  0.85 is the WebRTC/GC value; 0.75 stays reserved for real loss.
const DELAY_DECREASE_NUM: u32 = 17;
const DELAY_DECREASE_DEN: u32 = 20;

/// Host-side controller.  Feed it every `FeedbackPacket`; it returns a
/// `BitrateDecision` that maps directly onto your existing
/// `NetworkEvent::BitrateUpdated` path.
pub struct GccController {
    min_bps: u32,
    max_bps: u32,
    current_bps: u32,
    last_notified_bps: u32,
    delay: DelayGradient,
    sends: SendHistory,
    ack_loss: AckLossTracker,
    throughput: ThroughputEstimator,
    last_increase: Option<Instant>,
    last_feedback_samples: Option<Instant>,
    cooldown_until: Option<Instant>,
    last_loss_permille: u16,
    last_ack_loss_permille: u16,
    last_jitter_us: u32,
    last_rtt_us: u32,
    min_rtt_us: u32,
    /// The rate the path was running at when it last pushed back.  Recovery
    /// climbs quickly back to it, then probes above it carefully: the failure
    /// there was real, but a momentary one must not cost permanent softness.
    probe_ceiling_bps: Option<u32>,
    /// Consecutive clean ticks spent above `probe_ceiling_bps`.
    ceiling_clean_ticks: u32,
    /// Last cut of the current congestion episode; cleared by any increase.
    last_cut_at: Option<Instant>,
}

/// Network sensitivity profile for the delay gradient.
#[derive(Clone, Copy, Debug, Default)]
pub enum GccSensitivity {
    /// Standard WebRTC-like sensitivity (~9 ms/s threshold).
    /// Good for general streaming on Wi-Fi/cellular.
    #[default]
    Balanced,
    /// Higher sensitivity (~6 ms/s threshold, shorter hold).
    /// Catches queue buildup earlier for competitive gaming / esports.
    LowLatency,
    /// Lower sensitivity (~14 ms/s threshold, longer hold).
    /// Tolerates more jitter for maximum quality on stable links.
    Quality,
}

impl GccController {
    /// Create with a sensitivity profile.
    pub fn with_sensitivity(
        initial_bps: u32,
        max_bps: u32,
        sensitivity: GccSensitivity,
    ) -> Self {
        let (threshold, hold) = match sensitivity {
            GccSensitivity::LowLatency => (6.0, Duration::from_millis(5)),
            GccSensitivity::Balanced => (DEFAULT_DELAY_THRESHOLD_MS_PER_S, DEFAULT_STATE_HOLD),
            GccSensitivity::Quality => (14.0, Duration::from_millis(20)),
        };
        let max_bps = max_bps.clamp(1, DEFAULT_MAX_BITRATE_BPS);
        let min_bps = DEFAULT_MIN_BITRATE_BPS.min(max_bps);
        Self {
            min_bps,
            max_bps,
            current_bps: initial_bps.clamp(min_bps, max_bps),
            last_notified_bps: initial_bps.clamp(min_bps, max_bps),
            delay: DelayGradient::with_params(threshold, hold),
            sends: SendHistory::new(),
            ack_loss: AckLossTracker::new(),
            throughput: ThroughputEstimator::new(),
            last_increase: None,
            last_feedback_samples: None,
            cooldown_until: None,
            last_loss_permille: 0,
            last_ack_loss_permille: 0,
            last_jitter_us: 0,
            last_rtt_us: 0,
            min_rtt_us: u32::MAX,
            probe_ceiling_bps: None,
            ceiling_clean_ticks: 0,
            last_cut_at: None,
        }
    }

    pub fn new(initial_bps: u32, max_bps: u32) -> Self {
        Self::with_sensitivity(initial_bps, max_bps, GccSensitivity::Balanced)
    }

    pub fn current_bitrate_bps(&self) -> u32 {
        self.current_bps
    }

    pub fn set_max_bitrate_bps(&mut self, max_bps: u32) {
        self.max_bps = max_bps.clamp(1, DEFAULT_MAX_BITRATE_BPS);
        self.min_bps = DEFAULT_MIN_BITRATE_BPS.min(self.max_bps);
        self.current_bps = self.current_bps.clamp(self.min_bps, self.max_bps);
    }

    /// Record a data shard immediately before `quinn::Connection::send_datagram`.
    pub fn record_sent(
        &mut self,
        frame_id: u32,
        chunk_idx: u16,
        parity: bool,
        bytes: usize,
        sent: Instant,
    ) {
        self.sends.record(frame_id, chunk_idx, parity, bytes, sent);
    }

    /// Feed one client report.  `now` is the host receive time.
    pub fn on_feedback_at(&mut self, packet: &FeedbackPacket, now: Instant) -> BitrateDecision {
        self.last_ack_loss_permille = self.ack_loss.observe(packet.report_seq);
        self.last_loss_permille = packet.loss_permille.min(1000);
        self.last_jitter_us = packet.recv_jitter_us;
        self.last_rtt_us = packet.rtt_us;
        if packet.rtt_us > 0 {
            self.min_rtt_us = self.min_rtt_us.min(packet.rtt_us);
        }

        self.throughput
            .observe(packet.recv_video_bytes, packet.client_ts_us);

        // Reconstruct consecutive (send, arrival) pairs from the last samples.
        let mut pairs: Vec<(u64, u64)> = Vec::with_capacity(packet.sample_count as usize);
        let count = packet.sample_count as usize;
        for sample in packet.samples.iter().take(count) {
            let parity = sample.flags & ARRIVAL_PARITY != 0;
            if let Some((_bytes, sent_us)) =
                self.sends.lookup(sample.frame_id, sample.chunk_idx, parity)
            {
                pairs.push((sent_us, sample.arrival_ts_us));
            }
        }
        pairs.sort_by_key(|&(_, arrival)| arrival);
        let has_samples = !pairs.is_empty();
        if !has_samples {
            // No shard arrived during this window: the screen is idle, the
            // sender paused, or every packet was lost. Track consecutive
            // empty reports and reset the delay gradient after a short
            // idle period so stale queue evidence doesn't cause false backoff.
            self.delay.idle_intervals = self.delay.idle_intervals.saturating_add(1);
            if self.delay.idle_intervals >= IDLE_SAMPLE_RESET_INTERVALS {
                self.delay.reset();
            }
        } else {
            self.delay.idle_intervals = 0;
            self.last_feedback_samples = Some(now);
        }
        for pair in pairs {
            self.delay.push(pair.0, pair.1, now);
        }

        let delay_state = self.delay.state();
        let ack_loss = self.last_ack_loss_permille;
        let loss = self.last_loss_permille;
        let in_cooldown = self.cooldown_until.is_some_and(|until| now < until);
        let throughput_bps = self.throughput.bps();
        // The rate in effect before this report decides anything: if the report
        // forces a cut, this is the rate that overran and therefore the target
        // fast recovery should climb back toward.
        let pre_cut_bps = self.current_bps;

        let (next_bps, state, reason) = if in_cooldown {
            (
                self.current_bps,
                CongestionState::Cooldown,
                "holding during post-congestion drain".into(),
            )
        } else if loss >= 50 || ack_loss >= 60 {
            // Loss fallback.  GCC is delay-first, but a 5%/6% loss link has
            // already crossed the point where delay probing is safe.
            let reduced = self.current_bps * 3 / 4;
            self.cooldown_until = Some(now + Duration::from_millis(500));
            (
                reduced,
                CongestionState::SevereCongestion,
                format!("loss backoff: media={loss}‰ ack={ack_loss}‰"),
            )
        } else if has_samples
            && (delay_state == DelayState::Overusing
                // A single late sample on a jittery (5G) link is not a queue: scale with jitter and need a rising trend.
                || (self.delay.queue_growth_us()
                    >= 4_000f64.max(3.0 * f64::from(packet.recv_jitter_us))
                    && self.delay.trend_ms_per_s() > 0.0))
        {
            let throughput_cap = if throughput_bps > 0 {
                (throughput_bps as f64 * 0.90) as u32
            } else {
                u32::MAX
            };
            let reduced =
                (self.current_bps * DELAY_DECREASE_NUM / DELAY_DECREASE_DEN).min(throughput_cap);
            self.cooldown_until = Some(now + Duration::from_millis(300));
            (
                reduced,
                CongestionState::SevereCongestion,
                format!(
                    "delay gradient {:.1} ms/s: queue building (rtt={:.1} ms)",
                    self.delay.trend_ms_per_s(),
                    packet.rtt_us as f64 / 1000.0
                ),
            )
        } else if loss >= 10 || ack_loss >= 30 {
            let reduced = ((self.current_bps as f64) * 0.90) as u32;
            self.cooldown_until = Some(now + Duration::from_millis(250));
            (
                reduced,
                CongestionState::MildCongestion,
                format!("mild loss backoff: media={loss}‰ ack={ack_loss}‰"),
            )
        } else {
            let can_increase = self.last_increase.is_none_or(|last| {
                now.saturating_duration_since(last) >= Duration::from_millis(100)
            });
            if can_increase && has_samples && loss < 5 && self.delay.trend_ms_per_s() <= 0.0 {
                self.last_increase = Some(now);
                // A cut after a ramp hit the real capacity again: let it lower the mark.
                self.last_cut_at = None;
                // Two-speed ramp.  Below the remembered ceiling the link has
                // already carried this rate, so climb multiplicatively and get
                // the picture back fast; above it, probe carefully.  The old
                // controller added a flat 40 kbps per tick, which needed 12.5 s
                // to undo a single 25% cut from 20 Mbps and left the stream
                // visibly soft for that whole time.
                let ceiling = self.probe_ceiling_bps.unwrap_or(self.max_bps);
                let recovering =
                    self.current_bps < ceiling.saturating_sub(ceiling / RECOVERY_HEADROOM_DIVISOR);
                let step = if recovering {
                    (self.current_bps / RECOVERY_DIVISOR).max(MIN_RECOVERY_STEP_BPS)
                } else {
                    // Held this rate long enough above the mark: accept it as
                    // proven, so the next cut recovers to here.  `max` means
                    // the mark can follow a link that improved, but never
                    // outrun what has actually been sustained.
                    self.ceiling_clean_ticks = self.ceiling_clean_ticks.saturating_add(1);
                    if self.ceiling_clean_ticks >= CEILING_PROMOTION_TICKS {
                        self.probe_ceiling_bps = Some(self.current_bps);
                        self.ceiling_clean_ticks = 0;
                    }
                    (self.current_bps / PROBE_DIVISOR).max(MIN_PROBE_STEP_BPS)
                };
                (
                    self.current_bps.saturating_add(step),
                    CongestionState::RampingUp,
                    format!(
                        "clean path: {} trend={:.1} ms/s loss={}‰",
                        if recovering { "recovery" } else { "probe" },
                        self.delay.trend_ms_per_s(),
                        loss
                    ),
                )
            } else {
                (
                    self.current_bps,
                    CongestionState::Stable,
                    "steady state".to_string(),
                )
            }
        };

        // Never let the target run far ahead of what the client actually
        // receives during a decrease; allow 25% headroom for FEC/pacing.
        let next_bps = if throughput_bps > 0
            && matches!(
                state,
                CongestionState::SevereCongestion | CongestionState::MildCongestion
            ) {
            next_bps.min((throughput_bps as f64 * 1.10) as u32)
        } else {
            next_bps
        };
        self.current_bps = next_bps.clamp(self.min_bps, self.max_bps);

        // A decrease is evidence about the path: remember the rate that
        // overran, so recovery has a target and the careful probe knows where
        // "above" begins.  `min` makes the mark the *lowest* rate that has
        // failed recently, which is the only estimate of capacity this
        // controller has; it never ratchets down on its own because a link that
        // improves gets promoted back up by a long clean run.
        if matches!(
            state,
            CongestionState::SevereCongestion | CongestionState::MildCongestion
        ) {
            // Only the first cut of an episode marks the ceiling: a cascade must not leave it at the bottom rate.
            let new_episode = self
                .last_cut_at
                .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(2));
            if new_episode {
                let ceiling = self
                    .probe_ceiling_bps
                    .map_or(pre_cut_bps, |known| known.min(pre_cut_bps));
                self.probe_ceiling_bps = Some(ceiling.max(self.min_bps));
            }
            self.last_cut_at = Some(now);
            self.ceiling_clean_ticks = 0;
            // The delay samples that produced this cut describe the rate we
            // just left behind.  Keeping them would let the same evidence
            // trigger another cut the moment the cooldown expires, and three of
            // those leave the picture at 42% of a rate the link had already
            // recovered to.  Re-measure from here instead.
            self.delay.reset();
        }

        let diff = self.current_bps.abs_diff(self.last_notified_bps);
        let threshold = (self.last_notified_bps / 40).max(100_000);
        let encoder_reconfigure_recommended = diff >= threshold
            || (self.current_bps == self.min_bps && self.last_notified_bps != self.min_bps)
            || (self.current_bps == self.max_bps && self.last_notified_bps != self.max_bps);
        if encoder_reconfigure_recommended {
            self.last_notified_bps = self.current_bps;
        }

        BitrateDecision {
            target_bitrate_bps: self.current_bps,
            state,
            rtt_ms: packet.rtt_us as f64 / 1000.0,
            min_rtt_ms: if self.min_rtt_us == u32::MAX {
                0.0
            } else {
                f64::from(self.min_rtt_us) / 1000.0
            },
            loss_pct: f64::from(loss) / 10.0,
            reason,
            encoder_reconfigure_recommended,
        }
    }

    pub fn on_feedback(&mut self, packet: &FeedbackPacket) -> BitrateDecision {
        self.on_feedback_at(packet, Instant::now())
    }

    /// NVENC reconfiguration values for the current target.  `vbv_buffer_size`
    /// is deliberately one frame worth of bits, as requested: the encoder must
    /// never accumulate a multi-frame burst that the network then has to pace.
    pub fn nvenc_params(
        &self,
        fps: u16,
        ir: crate::encoder_recovery::IntraRefreshConfig,
    ) -> NvencRateParams {
        NvencRateParams::new(self.current_bps, u32::from(fps.max(1)), ir)
    }

    pub fn delay_trend_ms_per_s(&self) -> f64 {
        self.delay.trend_ms_per_s()
    }

    pub fn ack_loss_permille(&self) -> u16 {
        self.last_ack_loss_permille
    }

    pub fn jitter_us(&self) -> u32 {
        self.last_jitter_us
    }

    pub fn rtt_us(&self) -> u32 {
        self.last_rtt_us
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet_with_samples(
        samples: &[(u32, u16, u64)],
        now_us: u64,
        report_seq: u32,
    ) -> FeedbackPacket {
        let mut packet = FeedbackPacket::new(report_seq, now_us);
        packet.sample_count = samples.len() as u8;
        for (i, &(frame, chunk, arrival)) in samples.iter().enumerate() {
            packet.samples[i] = ArrivalSample {
                frame_id: frame,
                chunk_idx: chunk,
                flags: 0,
                arrival_ts_us: arrival,
            };
        }
        packet
    }

    #[test]
    fn feedback_packet_round_trips_on_the_wire() {
        let mut packet = FeedbackPacket::new(7, 123_456);
        packet.sample_count = 2;
        packet.samples[0] = ArrivalSample {
            frame_id: 9,
            chunk_idx: 4,
            flags: 0,
            arrival_ts_us: 999,
        };
        let wire = packet.encode_datagram();
        assert_eq!(wire.len(), 249);
        let decoded = FeedbackPacket::decode_datagram(&wire).expect("decode");
        assert_eq!(decoded.report_seq, 7);
        assert_eq!(decoded.sample_count, 2);
        assert_eq!(decoded.samples[0].frame_id, 9);
    }

    #[test]
    fn builder_emits_reports_after_the_interval() {
        let t0 = Instant::now();
        let mut builder = FeedbackBuilder::new(t0);
        builder.on_video_datagram(1, 0, 0, t0, 1200, false);
        assert!(builder.build(t0 + Duration::from_millis(5)).is_none());
        let report = builder
            .build(t0 + Duration::from_millis(21))
            .expect("report");
        assert_eq!(report.sample_count, 1);
        assert_eq!(report.highest_frame_id, 1);
    }

    #[test]
    fn feedback_marks_parity_samples() {
        let t0 = Instant::now();
        let mut builder = FeedbackBuilder::new(t0);
        // A data shard and a parity shard of the same block share
        // `(frame_id, chunk_idx)`; the parity bit must survive the report.
        builder.on_video_datagram(4, 0, 0, t0, 1000, false);
        builder.on_video_datagram(4, 0, 0, t0, 1100, true);
        let report = builder
            .build(t0 + Duration::from_millis(21))
            .expect("report");
        assert_eq!(report.sample_count, 2);
        assert_eq!(report.samples[0].flags & ARRIVAL_PARITY, 0);
        assert_ne!(report.samples[1].flags & ARRIVAL_PARITY, 0);
    }

    #[test]
    fn send_history_distinguishes_parity_from_data_shards() {
        let t0 = Instant::now();
        let mut history = SendHistory::new();
        history.record(7, 3, false, 1000, t0);
        history.record(7, 3, true, 1200, t0 + Duration::from_millis(2));

        let (data_bytes, data_sent) = history.lookup(7, 3, false).expect("data");
        let (parity_bytes, parity_sent) = history.lookup(7, 3, true).expect("parity");
        assert_eq!(data_bytes, 1000);
        assert_eq!(parity_bytes, 1200);
        assert_ne!(data_sent, parity_sent);
    }

    #[test]
    fn growing_queue_delay_is_detected_before_loss() {
        let origin = Instant::now();
        let mut controller = GccController::new(20_000_000, 80_000_000);
        for i in 0..8u32 {
            controller.record_sent(
                1,
                i as u16,
                false,
                1180,
                origin + Duration::from_micros(u64::from(i) * 2_000),
            );
        }

        let mut seq = 0;
        let mut target = controller.current_bitrate_bps();
        // Each packet is sent 2 ms later, but arrives 3.5 ms later: 1.5 ms of
        // queue growth per packet, no loss at all.
        for i in 0..8u64 {
            let packet = packet_with_samples(&[(1, i as u16, 10_000 + i * 3_500)], i * 20_000, seq);
            seq += 1;
            let decision =
                controller.on_feedback_at(&packet, origin + Duration::from_millis(20 + i * 20));
            target = decision.target_bitrate_bps;
        }
        assert!(
            target < 20_000_000,
            "target should decrease on growing delay, got {target}"
        );
    }

    #[test]
    fn idle_feedback_stops_queue_reduction() {
        let origin = Instant::now();
        let mut controller = GccController::new(20_000_000, 80_000_000);
        for i in 0..8u32 {
            controller.record_sent(
                1,
                i as u16,
                false,
                1180,
                origin + Duration::from_micros(u64::from(i) * 2_000),
            );
        }

        let mut seq = 0u32;
        // Send cadence is 2 ms, arrival cadence 3.5 ms: the queue grows
        // without any loss and drives the trendline into Overusing.
        for i in 0..8u64 {
            let packet = packet_with_samples(&[(1, i as u16, 10_000 + i * 3_500)], i * 20_000, seq);
            seq += 1;
            controller.on_feedback_at(&packet, origin + Duration::from_millis(20 + i * 20));
        }
        let bottom = controller.current_bitrate_bps();
        assert!(
            bottom < 20_000_000,
            "overuse should reduce first, got {bottom}"
        );

        // Screen went idle: reports keep arriving every 16 ms but carry no
        // shard samples. After the post-congestion cooldown the controller
        // must stop cutting and hold or ramp.
        let mut previous = bottom;
        for i in 0..10u64 {
            let packet = packet_with_samples(&[], 200_000 + i * 20_000, seq);
            seq += 1;
            let decision =
                controller.on_feedback_at(&packet, origin + Duration::from_millis(500 + i * 20));
            assert!(
                decision.target_bitrate_bps >= previous,
                "idle report {i} cut bitrate from {previous} to {}",
                decision.target_bitrate_bps
            );
            previous = decision.target_bitrate_bps;
        }
    }

    #[test]
    fn clean_path_ramps_up() {
        let origin = Instant::now();
        let mut controller = GccController::new(5_000_000, 80_000_000);
        for i in 0..12u32 {
            controller.record_sent(
                1,
                i as u16,
                false,
                1180,
                origin + Duration::from_micros(u64::from(i) * 2_000),
            );
        }
        let mut seq = 0;
        let mut previous = controller.current_bitrate_bps();
        for i in 0..12u64 {
            let packet = packet_with_samples(&[(1, i as u16, 20_000 + i * 2_000)], i * 20_000, seq);
            seq += 1;
            let decision =
                controller.on_feedback_at(&packet, origin + Duration::from_millis(20 + i * 20));
            assert!(decision.target_bitrate_bps >= previous);
            previous = decision.target_bitrate_bps;
        }
        assert!(previous > 5_000_000);
    }

    #[test]
    fn report_loss_is_measured_by_the_host() {
        let mut controller = GccController::new(10_000_000, 80_000_000);
        let now = Instant::now();
        for seq in [0u32, 1, 2, 5, 6] {
            let packet = FeedbackPacket::new(seq, 0);
            controller.on_feedback_at(&packet, now);
        }
        assert!(controller.ack_loss_permille() > 0);
    }

    /// One report on a perfectly flat path: send and arrival advance together,
    /// so the queue neither grows nor drains.
    fn flat_tick(
        controller: &mut GccController,
        origin: Instant,
        frame: u32,
        at: Instant,
        seq: u32,
    ) -> u32 {
        let send_us = 1_000_000u64 + u64::from(frame) * 16_000;
        controller.record_sent(
            frame,
            0,
            false,
            1180,
            origin + Duration::from_micros(send_us),
        );
        let mut packet = FeedbackPacket::new(seq, send_us);
        packet.sample_count = 1;
        packet.samples[0] = ArrivalSample {
            frame_id: frame,
            chunk_idx: 0,
            flags: 0,
            arrival_ts_us: send_us + 10_000,
        };
        controller.on_feedback_at(&packet, at);
        controller.current_bitrate_bps()
    }

    /// Drive 20 Mbps into a queue that grows 1.5 ms per packet with no loss,
    /// which is the mildest possible congestion signal.  Returns the report
    /// time offset (ms) of the last report and the next unused report sequence
    /// number: feedback loss is measured by sequence gaps, so a test that jumps
    /// the counter is a test that throws away the whole window.
    fn cut_once(
        controller: &mut GccController,
        origin: Instant,
        base_us: u64,
        seq0: u32,
        at_ms: u64,
    ) -> (u64, u32) {
        for i in 0..8u32 {
            controller.record_sent(
                1,
                i as u16,
                false,
                1180,
                origin + Duration::from_micros(base_us + u64::from(i) * 2_000),
            );
        }
        let mut seq = seq0;
        for i in 0..8u64 {
            let packet = packet_with_samples(
                &[(1, i as u16, base_us + 10_000 + i * 3_500)],
                base_us + i * 20_000,
                seq,
            );
            seq = seq.wrapping_add(1);
            controller.on_feedback_at(&packet, origin + Duration::from_millis(at_ms + 20 + i * 20));
        }
        (at_ms + 20 + 8 * 20, seq)
    }

    #[test]
    fn a_transient_cut_is_undone_within_a_second() {
        let origin = Instant::now();
        let mut controller = GccController::new(20_000_000, 80_000_000);
        let (cut_end, mut seq) = cut_once(&mut controller, origin, 0, 0, 0);
        let mut at = origin + Duration::from_millis(cut_end);

        let bottom = controller.current_bitrate_bps();
        assert!(
            bottom < 20_000_000,
            "a growing queue must cut the target, got {bottom}"
        );
        assert!(
            bottom >= 17_000_000,
            "a lossless queue is mild congestion: cutting more than 15% for it is the quality drop, got {bottom}"
        );

        // The queue drained.  One report per 100 ms, the cadence the ramp is
        // actually allowed to step on.
        let mut frame = 100u32;
        let mut recovered = None;
        for tick in 1..=12u32 {
            at += Duration::from_millis(100);
            let now = flat_tick(&mut controller, origin, frame, at, seq);
            seq = seq.wrapping_add(1);
            frame += 1;
            assert!(
                now >= bottom,
                "a clean path must never cut again: {bottom} -> {now} on tick {tick}"
            );
            assert!(
                now <= 22_000_000,
                "recovery must stop at the proven 20 Mbps, not race to the 80 Mbps cap (got {now})"
            );
            if now >= 19_000_000 {
                recovered = Some(tick);
                break;
            }
        }
        let ticks = recovered.expect("bitrate must recover to 19 Mbps within 1.2 s");
        assert!(
            ticks <= 10,
            "recovery took {ticks} ticks ({} ms)",
            ticks * 100
        );
    }

    #[test]
    fn a_cut_discards_the_delay_evidence_that_produced_it() {
        let origin = Instant::now();
        let mut controller = GccController::new(20_000_000, 80_000_000);
        cut_once(&mut controller, origin, 0, 0, 0);
        // Stale samples describe the rate that was just abandoned.  Replaying
        // them against the reduced rate is what produced cascade cuts.
        assert_eq!(controller.delay.trend_ms_per_s(), 0.0);
        assert_eq!(controller.delay.state(), DelayState::Normal);
        assert!(
            controller
                .probe_ceiling_bps
                .is_some_and(|c| c >= 20_000_000),
            "recovery target is the rate that overran, got {:?}",
            controller.probe_ceiling_bps
        );
    }

    #[test]
    fn the_mark_is_the_lowest_recently_failing_rate() {
        let origin = Instant::now();
        let mut controller = GccController::new(20_000_000, 80_000_000);

        // Stand in for a history the test cannot reproduce: a mark of 80 Mbps
        // that has never actually been sustained.  A failure at ~20 Mbps must
        // collapse it, because the lowest failing rate is the only capacity
        // estimate the controller has.
        controller.probe_ceiling_bps = Some(80_000_000);
        cut_once(&mut controller, origin, 0, 0, 0);
        let first = controller.probe_ceiling_bps.expect("mark recorded");
        assert!(
            first < 25_000_000,
            "an unproven 80 Mbps mark must collapse to the rate that failed, got {first}"
        );

        // A failure above the mark must never raise it: otherwise a burst of
        // successful probing would let the mark chase an unproven rate.
        controller.probe_ceiling_bps = Some(10_000_000);
        cut_once(&mut controller, origin, 4_000_000, 8, 5_000);
        assert_eq!(
            controller.probe_ceiling_bps,
            Some(10_000_000),
            "a cut above the mark must leave the mark alone"
        );
    }

    #[test]
    fn one_lost_frame_does_not_freeze_last_intact() {
        let t0 = Instant::now();
        let mut builder = FeedbackBuilder::new(t0);
        for frame in 1..=6 {
            builder.on_video_datagram(frame, 0, 0, t0, 1000, false);
        }
        builder.note_completed_video(1, true);
        builder.note_completed_video(2, false);
        // Frame 3 is lost beyond FEC.
        builder.note_completed_video(4, false);
        let report = builder.build(t0 + Duration::from_millis(11)).expect("report");
        assert_eq!(report.last_intact_frame_id, 4);
        assert_ne!(report.flags & FLAG_FRAME_DAMAGED, 0);
        builder.note_completed_video(5, false);
        builder.note_completed_video(6, false);
        let report = builder.build(t0 + Duration::from_millis(22)).expect("report");
        assert_eq!(report.last_intact_frame_id, 6);
        assert_eq!(report.nack_bitmap, 0);
    }

    #[test]
    fn throughput_matches_the_real_rate_with_bursty_frames() {
        // 20 Mbps at 60 fps, each frame arriving as one burst, reported every 10 ms.
        let mut estimator = ThroughputEstimator::new();
        let frame_bytes = 20_000_000 / 8 / 60;
        for report in 0..300u64 {
            let ts_us = report * 10_000;
            estimator.observe(ts_us / 16_667 * frame_bytes, ts_us);
        }
        let bps = estimator.bps();
        assert!(
            (17_000_000..=22_000_000).contains(&bps),
            "estimate must track 20 Mbps, got {bps}"
        );
    }

    #[test]
    fn flat_jitter_does_not_cut() {
        let origin = Instant::now();
        let mut controller = GccController::new(20_000_000, 80_000_000);
        // Flat average delay, every other frame 6 ms late: no queue at all.
        let offsets_us = [0i64, 6_000];
        for i in 0..125u32 {
            let send_us = 1_000_000u64 + u64::from(i) * 16_000;
            controller.record_sent(i, 0, false, 1180, origin + Duration::from_micros(send_us));
            let mut packet = FeedbackPacket::new(i, send_us);
            packet.recv_jitter_us = 6_000;
            packet.sample_count = 1;
            packet.samples[0] = ArrivalSample {
                frame_id: i,
                chunk_idx: 0,
                flags: 0,
                arrival_ts_us: (send_us as i64 + 10_000 + offsets_us[i as usize % 2]) as u64,
            };
            let decision = controller.on_feedback_at(&packet, origin + Duration::from_micros(send_us));
            // Once the 20-sample trend window is full; the old 4 ms backstop cut every 300 ms here.
            assert!(
                i < 40 || decision.state != CongestionState::SevereCongestion,
                "jitter alone cut the rate on report {i}: {}",
                decision.reason
            );
        }
    }

    #[test]
    fn a_loss_cascade_keeps_the_mark_at_the_rate_before_it() {
        let origin = Instant::now();
        let mut controller = GccController::new(20_000_000, 80_000_000);
        for seq in 0..8u32 {
            let mut packet = FeedbackPacket::new(seq, u64::from(seq) * 600_000);
            packet.loss_permille = 60;
            controller.on_feedback_at(&packet, origin + Duration::from_millis(u64::from(seq) * 600));
        }
        assert!(controller.current_bitrate_bps() < 5_000_000);
        assert_eq!(controller.probe_ceiling_bps, Some(20_000_000));
    }
}
