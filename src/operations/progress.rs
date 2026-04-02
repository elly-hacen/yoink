use indicatif::{ProgressBar, ProgressStyle};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// progress bar for byte-based operations (file copy)
pub fn byte_progress_bar(total_bytes: u64) -> ProgressBar {
    let pb = ProgressBar::new(total_bytes);
    pb.set_style(
        ProgressStyle::with_template(
            "{msg} [{bar:40}] {percent}%  {bytes}/{total_bytes}  {bytes_per_sec}  ETA {eta}",
        )
        .unwrap()
        .progress_chars("#>-"),
    );
    pb
}

/// spinner for scanning directories
pub fn scan_spinner(msg: &str) -> ProgressBar {
    let pb = ProgressBar::new_spinner();
    pb.set_style(
        ProgressStyle::with_template("{spinner:.green} {msg}")
            .unwrap()
            .tick_chars("|/-\\"),
    );
    pb.set_message(msg.to_string());
    pb.enable_steady_tick(Duration::from_millis(100));
    pb
}

/// Smooth progress wrapper. Sits between fcopyfile's chunky callbacks and the
/// actual progress bar. A render thread interpolates the display position toward
/// the real position using exponential lerp — bar moves smoothly, never jumps,
/// never goes backwards, never overshoots.
pub struct SmoothProgress {
    actual_pos: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    render_thread: Option<std::thread::JoinHandle<()>>,
}

// How fast the display chases the actual position.
// Higher = snappier. 5.0 means ~converges in 1 second.
const LERP_RATE: f64 = 5.0;
// Render tick interval
const TICK_MS: u64 = 50;
// Don't bother with smooth interpolation under this size
const MIN_SMOOTH_SIZE: u64 = 10 * 1024 * 1024; // 10MB

impl SmoothProgress {
    /// Wrap a ProgressBar with smooth interpolation.
    /// For small files (< 10MB), returns None — just use bar.inc() directly.
    pub fn new(pb: &ProgressBar, total: u64) -> Option<Self> {
        if total < MIN_SMOOTH_SIZE {
            return None;
        }

        let actual_pos = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));

        let pb_clone = pb.clone();
        let actual_clone = Arc::clone(&actual_pos);
        let done_clone = Arc::clone(&done);

        let render_thread = std::thread::spawn(move || {
            let mut display_pos: f64 = 0.0;
            let dt = TICK_MS as f64 / 1000.0;
            let total_f = total as f64;

            loop {
                if done_clone.load(Ordering::Relaxed) {
                    // snap to final position
                    pb_clone.set_position(total);
                    break;
                }

                let actual = actual_clone.load(Ordering::Relaxed) as f64;

                // exponential lerp: display chases actual, can't overshoot
                // display = actual + (display - actual) * e^(-rate * dt)
                let decay = (-LERP_RATE * dt).exp();
                display_pos = actual + (display_pos - actual) * decay;

                // clamp: never go backwards, never exceed total
                display_pos = display_pos.max(0.0).min(total_f);

                pb_clone.set_position(display_pos as u64);

                std::thread::sleep(Duration::from_millis(TICK_MS));
            }
        });

        Some(Self {
            actual_pos,
            done,
            render_thread: Some(render_thread),
        })
    }

    /// Called by fcopyfile callback — just stores the real position, no bar update.
    pub fn report(&self, delta: u64) {
        self.actual_pos.fetch_add(delta, Ordering::Relaxed);
    }

    /// Signal the render thread to stop and wait for it.
    pub fn finish(mut self) {
        self.done.store(true, Ordering::Relaxed);
        if let Some(handle) = self.render_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SmoothProgress {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        // don't join in drop — finish() handles that
    }
}
