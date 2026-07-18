use indicatif::{ProgressBar, ProgressStyle};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Progress bar for byte copy operations.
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

/// Spinner used while scanning directories.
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

/// Smooths sparse fcopyfile progress callbacks.
/// The copy path reports real byte counts; a render thread moves the bar toward them.
pub struct SmoothProgress {
    actual_pos: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    render_thread: Option<std::thread::JoinHandle<()>>,
}

// Higher values make the display catch up faster.
const LERP_RATE: f64 = 5.0;
// 50 ms is 20 updates per second.
const TICK_MS: u64 = 50;
// Small files finish before smoothing helps.
const MIN_SMOOTH_SIZE: u64 = 15 * 1024 * 1024; // 15MB

impl SmoothProgress {
    /// Wrap a ProgressBar with smoothing. Small files use direct bar updates.
    pub fn new(pb: &ProgressBar, total: u64) -> Option<Self> {
        if total < MIN_SMOOTH_SIZE {
            return None;
        }

        let actual_pos = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));

        // During a directory copy the bar is shared and already part-way
        // along; this file's progress renders relative to that base.
        let base = pb.position();

        let pb_clone = pb.clone();
        let actual_clone = Arc::clone(&actual_pos);
        let done_clone = Arc::clone(&done);

        let render_thread = std::thread::spawn(move || {
            let mut display_pos: f64 = 0.0;
            let dt = TICK_MS as f64 / 1000.0;
            let total_f = total as f64;

            loop {
                if done_clone.load(Ordering::Relaxed) {
                    // Snap to actual progress on exit so failed copies do
                    // not show as complete.
                    let actual = actual_clone.load(Ordering::Relaxed).min(total);
                    pb_clone.set_position(base + actual);
                    break;
                }

                let actual = actual_clone.load(Ordering::Relaxed) as f64;

                // Exponential lerp: display chases actual.
                // display = actual + (display - actual) * e^(-rate * dt)
                let decay = (-LERP_RATE * dt).exp();
                display_pos = actual + (display_pos - actual) * decay;

                // Keep rendered progress inside this file's bounds.
                display_pos = display_pos.max(0.0).min(total_f);

                pb_clone.set_position(base + display_pos as u64);

                std::thread::sleep(Duration::from_millis(TICK_MS));
            }
        });

        Some(Self {
            actual_pos,
            done,
            render_thread: Some(render_thread),
        })
    }

    /// Record bytes reported by fcopyfile. The render thread owns the bar.
    pub fn report(&self, delta: u64) {
        self.actual_pos.fetch_add(delta, Ordering::Relaxed);
    }

    /// Reset when kernel copy fails and manual copy starts over.
    pub fn reset(&self) {
        self.actual_pos.store(0, Ordering::Relaxed);
    }

    /// Consume self so Drop joins the render thread.
    pub fn finish(self) {}
}

impl Drop for SmoothProgress {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        // Join before the caller clears or replaces the bar.
        if let Some(handle) = self.render_thread.take() {
            let _ = handle.join();
        }
    }
}
