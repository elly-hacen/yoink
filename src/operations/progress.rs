//! Progress rendering: byte bars, plus a smoothing thread that turns
//! bursty kernel copy callbacks into steady motion.

use indicatif::{ProgressBar, ProgressStyle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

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

/// Smooths irregular `fcopyfile` progress callbacks.
///
/// The copy path reports real byte counts; a render thread moves the bar
/// toward them with an exponential lerp and a short rate-based prediction.
pub struct SmoothProgress {
    actual_pos: Arc<AtomicU64>,
    rate_bps: Arc<AtomicU64>,
    last_report_ms: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    start: Instant,
    render_thread: Option<std::thread::JoinHandle<()>>,
}

// Higher values make the display catch up faster. Too high turns sparse
// kernel reports into visible jumps.
const LERP_RATE: f64 = 3.5;
// 50 ms is 20 updates per second.
const TICK_MS: u64 = 50;
// Small files finish before smoothing helps.
const MIN_SMOOTH_SIZE: u64 = 15 * 1024 * 1024; // 15MB
// Predict only a short distance past the last real kernel report.
const MAX_PREDICT_AHEAD_MS: u64 = 900;

impl SmoothProgress {
    /// Wrap a [`ProgressBar`] with smoothing.
    ///
    /// Returns `None` below the smoothing threshold: small files finish
    /// before interpolation helps, so they update the bar directly.
    pub fn new(pb: &ProgressBar, total: u64) -> Option<Self> {
        if total < MIN_SMOOTH_SIZE {
            return None;
        }

        let start = Instant::now();
        let actual_pos = Arc::new(AtomicU64::new(0));
        let rate_bps = Arc::new(AtomicU64::new(0));
        let last_report_ms = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));

        // During a directory copy the bar is shared and already part-way
        // along; this file's progress renders relative to that base.
        let base = pb.position();

        let pb_clone = pb.clone();
        let actual_clone = Arc::clone(&actual_pos);
        let rate_clone = Arc::clone(&rate_bps);
        let last_report_clone = Arc::clone(&last_report_ms);
        let done_clone = Arc::clone(&done);
        let render_start = start;

        let render_thread = std::thread::spawn(move || {
            let mut display_pos: f64 = 0.0;
            let mut last_tick = Instant::now();
            let total_f = total as f64;

            loop {
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f64();
                last_tick = now;

                if done_clone.load(Ordering::Relaxed) {
                    // Snap to actual progress on exit so failed copies do
                    // not show as complete.
                    let actual = actual_clone.load(Ordering::Relaxed).min(total);
                    pb_clone.set_position(base + actual);
                    break;
                }

                let actual = actual_clone.load(Ordering::Relaxed).min(total);
                let rate = rate_clone.load(Ordering::Relaxed);
                let last_report = last_report_clone.load(Ordering::Relaxed);
                let now_ms = elapsed_millis(render_start);
                let stale_ms = now_ms.saturating_sub(last_report);
                let target = predicted_target(actual, rate, stale_ms, total) as f64;

                // Exponential lerp: display chases a short prediction, not
                // just the last kernel callback.
                // display = target + (display - target) * e^(-rate * dt)
                let decay = (-LERP_RATE * dt).exp();
                display_pos = target + (display_pos - target) * decay;

                display_pos = display_pos.max(0.0).min(total_f);

                pb_clone.set_position(base + display_pos as u64);

                // park_timeout instead of sleep so Drop can unpark for an
                // immediate exit; a plain sleep would stall every file's
                // finish by up to one tick.
                std::thread::park_timeout(Duration::from_millis(TICK_MS));
            }
        });

        Some(Self {
            actual_pos,
            rate_bps,
            last_report_ms,
            done,
            start,
            render_thread: Some(render_thread),
        })
    }

    /// Record bytes reported by fcopyfile. The render thread owns the bar.
    pub fn report(&self, delta: u64) {
        let now_ms = elapsed_millis(self.start);
        let previous_ms = self.last_report_ms.swap(now_ms, Ordering::Relaxed);
        let actual = self
            .actual_pos
            .fetch_add(delta, Ordering::Relaxed)
            .saturating_add(delta);

        let elapsed = if previous_ms == 0 {
            now_ms
        } else {
            now_ms.saturating_sub(previous_ms)
        };
        let sample_bytes = if previous_ms == 0 { actual } else { delta };

        if let Some(sample_rate) = bytes_per_second(sample_bytes, elapsed) {
            let current_rate = self.rate_bps.load(Ordering::Relaxed);
            self.rate_bps
                .store(blend_rate(current_rate, sample_rate), Ordering::Relaxed);
        }
    }

    /// Set the final real position returned by the copy operation.
    pub fn set_actual(&self, pos: u64) {
        self.actual_pos.store(pos, Ordering::Relaxed);
        self.last_report_ms
            .store(elapsed_millis(self.start), Ordering::Relaxed);
    }

    /// Reset when kernel copy fails and manual copy starts over.
    pub fn reset(&self) {
        self.actual_pos.store(0, Ordering::Relaxed);
        self.rate_bps.store(0, Ordering::Relaxed);
        self.last_report_ms
            .store(elapsed_millis(self.start), Ordering::Relaxed);
    }

    /// Consume self so Drop joins the render thread.
    pub fn finish(self) {}
}

impl Drop for SmoothProgress {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        // Join before the caller clears or replaces the bar. Unpark first so
        // the render thread notices `done` without waiting out its tick.
        if let Some(handle) = self.render_thread.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

fn elapsed_millis(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn bytes_per_second(bytes: u64, elapsed_ms: u64) -> Option<u64> {
    if bytes == 0 || elapsed_ms == 0 {
        return None;
    }
    Some(
        ((bytes as u128)
            .saturating_mul(1000)
            .checked_div(elapsed_ms as u128)
            .unwrap_or(0))
        .min(u64::MAX as u128) as u64,
    )
}

fn blend_rate(current: u64, sample: u64) -> u64 {
    if current == 0 {
        return sample;
    }
    ((current as u128 * 7 + sample as u128 * 3) / 10).min(u64::MAX as u128) as u64
}

fn predicted_target(actual: u64, rate_bps: u64, stale_ms: u64, total: u64) -> u64 {
    if rate_bps == 0 || actual >= total {
        return actual.min(total);
    }

    let lead_ms = stale_ms.min(MAX_PREDICT_AHEAD_MS);
    let predicted = ((rate_bps as u128 * lead_ms as u128) / 1000).min(u64::MAX as u128) as u64;
    actual.saturating_add(predicted).min(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predicted_target_advances_between_reports() {
        let target = predicted_target(100, 1_000, 500, 1_000);
        assert_eq!(target, 600);
    }

    #[test]
    fn predicted_target_caps_stale_reports() {
        let target = predicted_target(100, 1_000, 5_000, 10_000);
        assert_eq!(target, 1_000);
    }

    #[test]
    fn rate_blend_keeps_most_of_existing_rate() {
        assert_eq!(blend_rate(1_000, 2_000), 1_300);
    }
}
