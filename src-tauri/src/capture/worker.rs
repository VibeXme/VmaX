// Desktop Duplication and the encoder use separate threads and GPU surfaces.
use super::*;
use std::ops::{Deref, DerefMut};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering},
};
use std::thread::{self, JoinHandle};
use windows::Win32::Graphics::Direct3D11::ID3D11Multithread;

#[derive(Default)]
struct Mailbox {
    ready: bool,
    texture_changed: bool,
    discontinuity: bool,
    static_screen: bool,
    pointer: Option<Arc<crate::cursor::PointerShape>>,
    position: (i32, i32),
    visible: bool,
    error: Option<String>,
    capture_count: u32,
    capture_time: Duration,
}

pub struct CaptureWorker {
    view: DxgiCapturer,
    // GPU commands copying into and out of this surface are ordered by the mailbox mutex.
    snapshot: ID3D11Texture2D,
    // The condvar wakes `wait_frame` as soon as the capture thread publishes.
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
    // The work texture holds a drawn pointer and must be restored before reuse.
    pointer_drawn: bool,
    sharpness: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Deref for CaptureWorker {
    type Target = DxgiCapturer;
    fn deref(&self) -> &DxgiCapturer {
        &self.view
    }
}
impl DerefMut for CaptureWorker {
    fn deref_mut(&mut self) -> &mut DxgiCapturer {
        &mut self.view
    }
}

impl CaptureWorker {
    pub fn new(
        w: u32,
        h: u32,
        display: Option<&str>,
        fps: Arc<AtomicU16>,
        connected: Arc<AtomicBool>,
        pointer: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let mut source = DxgiCapturer::new(w, h, display)?;
        let protection = source
            .context
            .cast::<ID3D11Multithread>()
            .map_err(|e| e.to_string())?;
        unsafe {
            let _ = protection.SetMultithreadProtected(true);
        }
        let blank = || {
            create_bgra_texture(
                &source.device,
                source.encode_width,
                source.encode_height,
                false,
            )
        };
        let snapshot = blank()?;
        let view = DxgiCapturer {
            device: source.device.clone(),
            context: source.context.clone(),
            work_tex: blank()?,
            rotation: source.rotation,
            desktop_bounds: source.desktop_bounds,
            native_width: source.native_width,
            native_height: source.native_height,
            encode_width: source.encode_width,
            encode_height: source.encode_height,
            adapter_vendor_id: source.adapter_vendor_id,
            adapter_luid: source.adapter_luid,
            vram_total_gb: source.vram_total_gb,
            adapter_name: source.adapter_name.clone(),
            acquired_frame: None,
            capture_discontinuity: false,
            duplication: None,
            output1: None,
            staging_tex: None,
            scaler: None,
            has_valid_frame: false,
            surface_size: (0, 0),
            static_screen: false,
            refinement_frames_left: 0,
            last_picture: Instant::now(),
            pointer_shape: None,
            pointer_position: (0, 0),
            pointer_visible: false,
            pointer_overlay: true,
            pointer_staging: None,
        };
        let mut worker = Self {
            view,
            snapshot,
            mailbox: Default::default(),
            pointer_drawn: false,
            sharpness: Arc::new(AtomicU8::new(35)),
            stop: Default::default(),
            thread: None,
        };
        let target = worker.snapshot.clone();
        let mailbox = worker.mailbox.clone();
        let stop = worker.stop.clone();
        let sharpness = worker.sharpness.clone();
        worker.thread = Some(
            thread::Builder::new()
                .name("vmax-dxgi-capture".into())
                .spawn(move || {
                    let _timer = super::super::WindowsTimerPeriod::new();
                    let mut previous_sharpness = None;
                    let mut previous_pointer_overlay = None;
                    let mut last_published: Option<Instant> = None;
                    while !stop.load(Ordering::Acquire) {
                        if !connected.load(Ordering::Relaxed) {
                            last_published = None;
                            thread::park_timeout(Duration::from_millis(25));
                            continue;
                        }
                        let level = sharpness.load(Ordering::Relaxed);
                        if previous_sharpness != Some(level) {
                            source.set_sharpness(level);
                            previous_sharpness = Some(level);
                        }
                        let pointer_overlay = pointer.load(Ordering::Relaxed);
                        if previous_pointer_overlay != Some(pointer_overlay) {
                            source.set_pointer_overlay(pointer_overlay);
                            previous_pointer_overlay = Some(pointer_overlay);
                        }
                        let target_fps = fps.load(Ordering::Relaxed).max(1);
                        let wait_ms = (1000 / u32::from(target_fps)).clamp(1, 16);
                        let started = Instant::now();
                        // Never block in AcquireNextFrame: it holds the device's multithread
                        // lock for the whole wait and stalls every GPU call of the encoder.
                        let result = source.capture_frame(0, false);
                        let capture_time = started.elapsed();
                        if !matches!(result, Ok(true)) || source.static_screen {
                            thread::sleep(Duration::from_millis(1));
                        }
                        let retry = matches!(&result, Ok(false)) && !source.has_valid_frame();
                        {
                            let (lock, signal) = &*mailbox;
                            let mut slot = lock.lock().unwrap_or_else(|e| e.into_inner());
                            if source.take_capture_discontinuity() {
                                slot.discontinuity = true;
                                slot.ready = false;
                                slot.texture_changed = false;
                                last_published = None;
                                signal.notify_one();
                            }
                            match result {
                                Ok(true) => {
                                    let now = Instant::now();
                                    if source.static_screen
                                        && last_published.is_some_and(|last| {
                                            now.duration_since(last)
                                                < Duration::from_millis(u64::from(wait_ms))
                                        })
                                    {
                                        continue;
                                    }
                                    last_published = Some(now);
                                    if !source.static_screen {
                                        slot.texture_changed = true;
                                        unsafe {
                                            source.context.CopyResource(&target, source.texture());
                                        }
                                    }
                                    slot.ready = true;
                                    slot.static_screen = source.static_screen;
                                    slot.pointer = source.pointer_shape.clone();
                                    slot.position = source.pointer_position;
                                    slot.visible = source.pointer_visible;
                                    slot.capture_count += 1;
                                    slot.capture_time += capture_time;
                                    signal.notify_one();
                                }
                                Ok(false) => {}
                                Err(error) => {
                                    slot.error = Some(error);
                                    signal.notify_one();
                                    break;
                                }
                            }
                        }
                        // Recreating a lost duplication can return immediately.
                        if retry {
                            thread::park_timeout(Duration::from_millis(5));
                        }
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(worker)
    }

    pub fn set_sharpness(&self, level: u8) {
        self.sharpness.store(level, Ordering::Relaxed);
    }
    pub fn take_capture_sample(&self) -> (u32, Duration) {
        let mut slot = self.mailbox.0.lock().unwrap_or_else(|e| e.into_inner());
        (
            std::mem::take(&mut slot.capture_count),
            std::mem::take(&mut slot.capture_time),
        )
    }

    /// Block until the capture thread publishes a frame, a discontinuity or an
    /// error, or until `deadline`. True when something arrived; then call
    /// [`Self::latest_frame`] at once instead of waiting for the pacing grid.
    pub fn wait_frame(&self, deadline: Instant) -> bool {
        wait_published(&self.mailbox, deadline)
    }

    pub fn latest_frame(&mut self, force: bool) -> Result<bool, String> {
        let mut slot = self.mailbox.0.lock().map_err(|_| "Capture thread stopped")?;
        if let Some(error) = &slot.error {
            return Err(error.clone());
        }
        if std::mem::take(&mut slot.discontinuity) {
            self.view.has_valid_frame = false;
            self.view.capture_discontinuity = true;
        }
        if !std::mem::take(&mut slot.ready) {
            return Ok(self.view.has_valid_frame && (force || is_constant_fps()));
        }
        if std::mem::take(&mut slot.texture_changed) || self.pointer_drawn {
            unsafe {
                self.view
                    .context
                    .CopyResource(self.view.texture(), &self.snapshot);
            }
        }
        self.view.has_valid_frame = true;
        self.view.static_screen = slot.static_screen;
        self.view.pointer_shape = slot.pointer.clone();
        self.view.pointer_position = slot.position;
        self.view.pointer_visible = slot.visible;
        drop(slot);
        // The pointer is cosmetic: a failed draw must not cost the frame.
        self.pointer_drawn = self.view.draw_pointer().unwrap_or(false);
        Ok(true)
    }
}

fn wait_published(mailbox: &(Mutex<Mailbox>, Condvar), deadline: Instant) -> bool {
    let (lock, signal) = mailbox;
    let Ok(slot) = lock.lock() else {
        return true;
    };
    let timeout = deadline.saturating_duration_since(Instant::now());
    signal
        .wait_timeout_while(slot, timeout, |s| {
            !s.ready && !s.discontinuity && s.error.is_none()
        })
        .map_or(true, |(_, result)| !result.timed_out())
}

impl Drop for CaptureWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_published_wakes_on_publish_and_times_out_without_one() {
        let mailbox: Arc<(Mutex<Mailbox>, Condvar)> = Default::default();
        let started = Instant::now();
        assert!(!wait_published(&mailbox, started + Duration::from_millis(20)));
        assert!(started.elapsed() >= Duration::from_millis(20));

        let publisher = mailbox.clone();
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            publisher.0.lock().unwrap().ready = true;
            publisher.1.notify_one();
        });
        let started = Instant::now();
        assert!(wait_published(&mailbox, started + Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(1));
        thread.join().unwrap();
    }
}
