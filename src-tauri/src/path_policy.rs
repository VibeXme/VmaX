//! Direct-vs-relay choice for a new session.
//!
//! Direct P2P wins unless it failed, loses more than 2% of packets, or its
//! round trip is far beyond what interactive play tolerates, in which case a
//! host-provided relay (Cloudflare TURN or a self-hosted `vmax-relay`) is used.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayMode {
    /// Direct first, relay only as a fallback.
    Auto,
    /// Always use the host's relay (bad ISP peering between the two networks).
    ForceRelay,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectProbe {
    pub rtt_ms: u32,
    /// `None` until enough packets were sent to judge loss.
    pub loss_pct: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    Direct,
    Relay,
    /// Direct failed and no relay is available.
    Unreachable,
}

pub const MAX_DIRECT_LOSS_PCT: f32 = 2.0;
/// Above this a direct path is unusable for play even if it is lossless.
pub const MAX_DIRECT_RTT_MS: u32 = 300;
/// Packets needed before a loss ratio means anything.
pub const MIN_LOSS_SAMPLE: u64 = 50;

pub fn choose(mode: RelayMode, direct: Option<DirectProbe>, relay_ready: bool) -> Path {
    if mode == RelayMode::ForceRelay && relay_ready {
        return Path::Relay;
    }
    let healthy = direct.is_some_and(|probe| {
        probe.rtt_ms <= MAX_DIRECT_RTT_MS && probe.loss_pct.is_none_or(|loss| loss <= MAX_DIRECT_LOSS_PCT)
    });
    match (direct, healthy, relay_ready) {
        (_, true, _) => Path::Direct,
        (_, false, true) => Path::Relay,
        // A poor direct path still beats no path at all.
        (Some(_), false, false) => Path::Direct,
        (None, false, false) => Path::Unreachable,
    }
}

/// Loss ratio from QUIC path counters, once the sample is large enough.
pub fn loss_pct(sent: u64, lost: u64) -> Option<f32> {
    (sent >= MIN_LOSS_SAMPLE).then(|| lost as f32 * 100.0 / sent as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: DirectProbe = DirectProbe { rtt_ms: 40, loss_pct: Some(0.5) };

    #[test]
    fn direct_wins_when_healthy() {
        assert_eq!(choose(RelayMode::Auto, Some(GOOD), true), Path::Direct);
        assert_eq!(choose(RelayMode::Auto, Some(DirectProbe { rtt_ms: 40, loss_pct: None }), true), Path::Direct);
    }

    #[test]
    fn lossy_or_slow_direct_falls_back_to_a_ready_relay() {
        let lossy = DirectProbe { rtt_ms: 40, loss_pct: Some(3.0) };
        let slow = DirectProbe { rtt_ms: 450, loss_pct: Some(0.0) };
        assert_eq!(choose(RelayMode::Auto, Some(lossy), true), Path::Relay);
        assert_eq!(choose(RelayMode::Auto, Some(slow), true), Path::Relay);
        // Without a relay, a poor direct path is still used.
        assert_eq!(choose(RelayMode::Auto, Some(lossy), false), Path::Direct);
    }

    #[test]
    fn failed_direct_uses_the_relay_or_reports_unreachable() {
        assert_eq!(choose(RelayMode::Auto, None, true), Path::Relay);
        assert_eq!(choose(RelayMode::Auto, None, false), Path::Unreachable);
    }

    #[test]
    fn force_relay_overrides_a_healthy_direct_path_only_when_a_relay_exists() {
        assert_eq!(choose(RelayMode::ForceRelay, Some(GOOD), true), Path::Relay);
        assert_eq!(choose(RelayMode::ForceRelay, Some(GOOD), false), Path::Direct);
    }

    #[test]
    fn loss_needs_a_sample() {
        assert_eq!(loss_pct(10, 5), None);
        assert_eq!(loss_pct(100, 3), Some(3.0));
    }
}
