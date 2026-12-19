//! Recovered A/V timestamp latency governor (`CheckAndAdjustLatency` model).
//!
//! Works in integer microseconds; timestamps in nanoseconds are only used for
//! queue windows. Key recovered semantics:
//! * `danger`/`difference` computation: `delta_us = -1000 * (video_quotient - audio_quotient)`
//!   using integer division of summed timestamps by counts.
//! * Per-sign last-difference filters: `extra_audio_delay_us` for `delta_us > 0`,
//!   `video_leads_us` for `delta_us < 0`; update only when
//!   `|stored/1e6 - diff_s| > 1/120` (strict).
//! * One-shot warning when `|diff_s| > 0.1`; key becomes
//!   `p_audio_video_timestamp_diff_greatly` when also `> 600.0`; latched forever.
//! * Residual `total_us = max(delayA, delayV) + applied_latency_us + extra_audio_delay_us - queued_avg`.
//! * Commit when `|total_s| > 0.1` or the first adjustment (`adjustments == 0` and
//!   audio running); requires audio running; commits the *full* residual to every
//!   node accumulator (no step clamp).
//! * Latency clamps: maximum `[0.1, 10.0]` s, fixed `[0.0, 10.0]` s, default target
//!   66,666 µs when target <= 0, applied latency clamped to maximum.

use std::collections::{HashMap, VecDeque};

pub const CHANGE_THRESHOLD_S: f64 = 1.0 / 120.0;
pub const WARNING_THRESHOLD_S: f64 = 0.1;
pub const GREATLY_THRESHOLD_S: f64 = 600.0;
pub const MAX_LATENCY_MIN_S: f64 = 0.1;
pub const MAX_LATENCY_MAX_S: f64 = 10.0;
pub const FIXED_LATENCY_MIN_S: f64 = 0.0;
pub const FIXED_LATENCY_MAX_S: f64 = 10.0;
pub const DEFAULT_TARGET_US: i64 = 66_666;
pub const SYNC_TIMER_QUANTUM_US: i64 = 500_000_000;

pub mod warning_keys {
    pub const DIFF: &str = "p_audio_video_timestamp_diff";
    pub const DIFF_GREATLY: &str = "p_audio_video_timestamp_diff_greatly";
}

/// Result of applying the recovered latency configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencyConfigApplied {
    pub max_latency_us: i64,
    pub target_us: i64,
    pub request_us: i64,
    pub applied_latency_us: i64,
    pub clamped_to_max: bool,
}

/// Clamp `maximumLatencySeconds` to `[0.1, 10.0]`.
pub fn clamp_max_latency_seconds(s: f64) -> f64 {
    if s.is_nan() {
        MAX_LATENCY_MIN_S
    } else {
        s.clamp(MAX_LATENCY_MIN_S, MAX_LATENCY_MAX_S)
    }
}

/// Clamp `fixedLatencySeconds` to `[0.0, 10.0]`.
pub fn clamp_fixed_latency_seconds(s: f64) -> f64 {
    if s.is_nan() {
        FIXED_LATENCY_MIN_S
    } else {
        s.clamp(FIXED_LATENCY_MIN_S, FIXED_LATENCY_MAX_S)
    }
}

/// Apply latency configuration: clamp inputs, resolve the target (fixed latency
/// or global floor), default to 66,666 µs when target <= 0, and clamp the applied
/// latency against the maximum.
pub fn apply_latency_config(
    max_latency_seconds: f64,
    fixed_latency_seconds: f64,
    use_fixed: bool,
    global_latency_us: i64,
) -> LatencyConfigApplied {
    let max_us = (clamp_max_latency_seconds(max_latency_seconds) * 1e6) as i64;
    let fixed_us = (clamp_fixed_latency_seconds(fixed_latency_seconds) * 1e6) as i64;
    let mut target = if use_fixed { fixed_us } else { global_latency_us };
    if global_latency_us > 0 && target < global_latency_us {
        target = global_latency_us;
    }
    let request = if target > 0 { target } else { DEFAULT_TARGET_US };
    let clamped = request > max_us;
    let applied = if clamped { max_us } else { request };
    LatencyConfigApplied {
        max_latency_us: max_us,
        target_us: target,
        request_us: request,
        applied_latency_us: applied,
        clamped_to_max: clamped,
    }
}

/// Bounded queue of `(frame_t, value_us)` samples used for `queued_us = sum/count`.
#[derive(Debug, Clone, Default)]
pub struct QueueWindow {
    pub window: i64,
    samples: VecDeque<(i64, i64)>,
    sum: i64,
}

impl QueueWindow {
    pub fn new(window: i64) -> Self {
        Self { window, samples: VecDeque::new(), sum: 0 }
    }

    pub fn push(&mut self, frame_t: i64, value_us: i64) {
        self.samples.push_back((frame_t, value_us));
        self.sum += value_us;
        while self.samples.len() > 1 {
            if let (Some(front), Some(back)) = (self.samples.front(), self.samples.back()) {
                if back.0 - front.0 > self.window {
                    self.sum -= front.1;
                    self.samples.pop_front();
                    continue;
                }
            }
            break;
        }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn queued_avg_us(&self) -> i64 {
        if self.samples.is_empty() {
            0
        } else {
            self.sum / self.samples.len() as i64
        }
    }
}

/// Rate gate condition `(max == 0 || count <= max) && count % mod == 0`.
pub fn rate_gate_allows(count: u32, max: u32, modulus: u32) -> bool {
    let modulus = if modulus == 0 { 1 } else { modulus };
    (max == 0 || count <= max) && count % modulus == 0
}

/// Outcome of one `check_and_adjust` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdjustOutcome {
    /// Sync averages were unavailable (counts zero).
    NoAverages,
    /// Committed an adjustment of the full residual.
    Adjusted { total_us: i64 },
    /// Residual inside tolerance and not the first adjustment.
    WithinTolerance { total_us: i64 },
    /// Audio is not running: flag `8` would be set and nothing commits.
    AudioNotRunning,
}

#[derive(Debug, Default, Clone)]
pub struct LatencyGovernorState {
    /// `+0x430`: last positive difference (extra audio delay, µs).
    pub extra_audio_delay_us: i64,
    /// `+0x438`: last negative difference (video leads audio, µs).
    pub video_leads_us: i64,
    /// `+0x4a0`: number of committed adjustments.
    pub adjustments: u32,
    /// `+0x48`: audio running flag.
    pub audio_running: bool,
    /// `+0x98`: one-shot warning latch.
    pub warning_latched: bool,
    /// `+0x4d0`/`+0x4d4`/`+0x4d8`: commit log gate.
    pub commit_log_max: u32,
    pub commit_log_modulus: u32,
    pub commit_log_count: u32,
    /// `+0x4dc`/`+0x4e0`/`+0x4e4`: video-leads log gate.
    pub video_log_max: u32,
    pub video_log_modulus: u32,
    pub video_log_count: u32,
    /// `+0x4e8`/`+0x4ec`/`+0x4f0`: extra-delay log gate.
    pub delay_log_max: u32,
    pub delay_log_modulus: u32,
    pub delay_log_count: u32,
    /// `+0x110`-style log events produced by the most recent call.
    pub events: Vec<String>,
    /// `+0xec` bit flags (bit 8 set when audio is not running).
    pub flags: u32,
    /// Per-node delay accumulators (`sync+0x100` map).
    pub nodes: HashMap<String, i64>,
    /// Primary node id whose accumulator is copied to `sync+0x180`.
    pub primary_node: Option<String>,
    /// `sync+0x180`.
    pub primary_accumulator: i64,
    /// `sync[0x120]` applied latency µs.
    pub applied_latency_us: i64,
    /// `sync[0x128]` maximum latency µs.
    pub max_latency_us: i64,
    /// `sync[0x160]` max(DelayA, DelayV) µs.
    pub max_delay_us: i64,
    /// Integer sums/counts for the audio/video timestamp averages.
    pub video_sum: i64,
    pub video_count: i64,
    pub audio_sum: i64,
    pub audio_count: i64,
    /// Queue of recent frame values.
    pub queue: QueueWindow,
    /// Last processed entry timestamp (`+0x440`).
    pub last_processed_ts: i64,
}

impl LatencyGovernorState {
    pub fn new() -> Self {
        let mut s = Self::default();
        s.commit_log_modulus = 1;
        s.video_log_modulus = 1;
        s.delay_log_modulus = 1;
        s.queue = QueueWindow::new(500_000_000);
        s
    }

    pub fn set_sync_averages(&mut self, video_sum: i64, video_count: i64, audio_sum: i64, audio_count: i64) {
        self.video_sum = video_sum;
        self.video_count = video_count;
        self.audio_sum = audio_sum;
        self.audio_count = audio_count;
    }

    /// Compute `delta_us = -1000 * (video_quotient - audio_quotient)`.
    pub fn delta_us(&self) -> Option<i64> {
        if self.video_count == 0 || self.audio_count == 0 {
            return None;
        }
        let q_video = self.video_sum / self.video_count;
        let q_audio = self.audio_sum / self.audio_count;
        Some(-1000 * (q_video - q_audio))
    }

    /// Run one governor step with an explicit `delta_us` (bypasses averages).
    pub fn check_and_adjust_delta(
        &mut self,
        delta_us: i64,
        frame_t: i64,
        _frame_count: i64,
    ) -> AdjustOutcome {
        self.events.clear();
        let diff_s = delta_us as f64 / 1_000_000.0;

        // Per-sign thresholded record.
        if delta_us > 0 {
            let err = ((self.extra_audio_delay_us as f64) / 1e6 - diff_s).abs();
            if err > CHANGE_THRESHOLD_S {
                self.delay_log_count = self.delay_log_count.saturating_add(1);
                if rate_gate_allows(self.delay_log_count, self.delay_log_max, self.delay_log_modulus) {
                    self.events.push(format!(
                        "vaTaskRenderer::CheckAndAdjustLatency: ExtraAudioDelay {:.2}",
                        diff_s
                    ));
                }
                self.extra_audio_delay_us = delta_us;
            }
        } else if delta_us < 0 {
            let err = ((self.video_leads_us as f64) / 1e6 - diff_s).abs();
            if err > CHANGE_THRESHOLD_S {
                self.video_log_count = self.video_log_count.saturating_add(1);
                if rate_gate_allows(self.video_log_count, self.video_log_max, self.video_log_modulus) {
                    self.events.push(format!(
                        "vaTaskAudioRenderer::CheckAndAdjustLatency : Video Leads Audio {:.2}",
                        diff_s.abs()
                    ));
                }
                self.video_leads_us = delta_us;
            }
        }

        // One-shot warning.
        if !self.warning_latched && diff_s.abs() > WARNING_THRESHOLD_S {
            let key = if diff_s.abs() > GREATLY_THRESHOLD_S {
                warning_keys::DIFF_GREATLY
            } else {
                warning_keys::DIFF
            };
            self.events.push(format!("warning:{key}"));
            self.warning_latched = true;
        }

        // Queue accounting: callers may feed samples via `queue.push(...)`; an empty
        // queue averages to 0 µs.
        let queued_us = self.queue.queued_avg_us();
        let total_us = self.max_delay_us + self.applied_latency_us + self.extra_audio_delay_us - queued_us;
        let total_s = total_us as f64 / 1_000_000.0;
        let first = self.adjustments == 0 && self.audio_running;
        if total_s.abs() <= WARNING_THRESHOLD_S && !first {
            return AdjustOutcome::WithinTolerance { total_us };
        }
        if !self.audio_running {
            self.flags |= 8;
            return AdjustOutcome::AudioNotRunning;
        }
        // Commit the full residual to every node accumulator.
        self.commit_log_count = self.commit_log_count.saturating_add(1);
        if rate_gate_allows(self.commit_log_count, self.commit_log_max, self.commit_log_modulus) {
            self.events.push(format!(
                "{:.2} : Audio driving a/v converter adjustments '{}' '{}' adjustment {:.4} {}",
                frame_t as f64 / 1e9,
                total_us,
                total_s,
                "",
                ""
            ));
        }
        for value in self.nodes.values_mut() {
            *value += total_us;
        }
        if let Some(primary) = &self.primary_node {
            if let Some(v) = self.nodes.get(primary) {
                self.primary_accumulator = *v;
            }
        }
        self.queue = QueueWindow::new(self.queue.window);
        self.adjustments = self.adjustments.saturating_add(1);
        self.last_processed_ts = frame_t;
        AdjustOutcome::Adjusted { total_us }
    }

    /// Convenience: compute `delta_us` from the stored averages and run a step.
    pub fn check_and_adjust(&mut self, frame_t: i64, frame_count: i64) -> AdjustOutcome {
        match self.delta_us() {
            Some(delta) => self.check_and_adjust_delta(delta, frame_t, frame_count),
            None => {
                self.events.clear();
                AdjustOutcome::NoAverages
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_and_default_target() {
        assert_eq!(clamp_max_latency_seconds(0.01), 0.1);
        assert_eq!(clamp_max_latency_seconds(50.0), 10.0);
        assert_eq!(clamp_fixed_latency_seconds(-1.0), 0.0);
        assert_eq!(clamp_fixed_latency_seconds(99.0), 10.0);
        let a = apply_latency_config(1.0, 0.0, true, 0);
        assert_eq!(a.target_us, 0);
        assert_eq!(a.request_us, 66_666);
        assert_eq!(a.applied_latency_us, 66_666);
        assert!(!a.clamped_to_max);
        let b = apply_latency_config(0.1, 1.0, true, 0);
        assert_eq!(b.max_latency_us, 100_000);
        assert_eq!(b.request_us, 1_000_000);
        assert_eq!(b.applied_latency_us, 100_000);
        assert!(b.clamped_to_max);
        let c = apply_latency_config(1.0, 0.0, false, 5_000);
        assert_eq!(c.target_us, 5_000);
        assert_eq!(c.applied_latency_us, 5_000);
    }

    #[test]
    fn delta_uses_integer_quotients() {
        let mut s = LatencyGovernorState::new();
        assert_eq!(s.delta_us(), None);
        // video quotient 100, audio quotient 40 -> delta = -1000 * 60 = -60_000 us.
        s.set_sync_averages(1000, 10, 400, 10);
        assert_eq!(s.delta_us(), Some(-60_000));
        // Integer division truncates before scaling.
        s.set_sync_averages(25, 2, 7, 3); // 12 and 2
        assert_eq!(s.delta_us(), Some(-10_000));
    }

    #[test]
    fn per_sign_filter_update_threshold_and_warning() {
        let mut s = LatencyGovernorState::new();
        s.audio_running = true;
        // First negative diff beyond warning threshold.
        let out = s.check_and_adjust_delta(-200_000, 1_000_000_000, 0);
        assert!(matches!(out, AdjustOutcome::Adjusted { .. }));
        assert_eq!(s.video_leads_us, -200_000);
        assert!(s.warning_latched);
        assert!(s.events.iter().any(|e| e == "warning:p_audio_video_timestamp_diff"));
        assert!(s.events.iter().any(|e| e.contains("Video Leads Audio 0.20")));
        // A small change <= 1/120 s does not update the stored value.
        let prev = s.video_leads_us;
        let _ = s.check_and_adjust_delta(-205_000, 2_000_000_000, 0); // 5 ms change
        assert_eq!(s.video_leads_us, prev);
        // Positive branch updates extra delay beyond 1/120 s.
        let _ = s.check_and_adjust_delta(300_000, 3_000_000_000, 0);
        assert_eq!(s.extra_audio_delay_us, 300_000);
        assert!(s.events.iter().any(|e| e.contains("ExtraAudioDelay 0.30")));
    }

    #[test]
    fn first_commits_small_and_tolerance_gates_later_calls() {
        let mut s = LatencyGovernorState::new();
        s.nodes.insert("n1".into(), 0);
        s.primary_node = Some("n1".into());
        s.applied_latency_us = 10_000;
        s.max_delay_us = 0;
        s.audio_running = true;
        // First call commits even though residual is within 0.1 s.
        let out = s.check_and_adjust_delta(0, 1_000_000_000, 0);
        assert!(matches!(out, AdjustOutcome::Adjusted { total_us } if total_us == 10_000));
        assert_eq!(s.nodes["n1"], 10_000);
        assert_eq!(s.primary_accumulator, 10_000);
        assert_eq!(s.adjustments, 1);
        // Next small residual within tolerance does not commit.
        let out = s.check_and_adjust_delta(0, 2_000_000_000, 0);
        assert!(matches!(out, AdjustOutcome::WithinTolerance { .. }));
        assert_eq!(s.adjustments, 1);
        // Large residual commits the full amount (no step clamp).
        s.max_delay_us = 500_000;
        let out = s.check_and_adjust_delta(0, 3_000_000_000, 0);
        assert!(matches!(out, AdjustOutcome::Adjusted { .. }));
        assert_eq!(s.adjustments, 2);
        assert!(s.nodes["n1"] > 500_000);
    }

    #[test]
    fn audio_not_running_sets_flag_and_greatly_warning_key() {
        let mut s = LatencyGovernorState::new();
        s.applied_latency_us = 5_000;
        s.max_delay_us = 200_000; // residual 0.205 s > 0.1 s tolerance
        let out = s.check_and_adjust_delta(0, 1_000_000_000, 0);
        assert_eq!(out, AdjustOutcome::AudioNotRunning);
        assert_eq!(s.flags & 8, 8);
        let mut s = LatencyGovernorState::new();
        s.audio_running = true;
        let _ = s.check_and_adjust_delta(-700_000_000, 1_000_000_000, 0);
        assert!(s.events.iter().any(|e| e == "warning:p_audio_video_timestamp_diff_greatly"));
        // Latched: a second call produces no new warning.
        let _ = s.check_and_adjust_delta(-800_000_000, 2_000_000_000, 0);
        assert!(!s.events.iter().any(|e| e.starts_with("warning:")));
    }

    #[test]
    fn queue_window_keeps_sum_and_rate_gate() {
        let mut q = QueueWindow::new(100);
        q.push(0, 10);
        q.push(50, 20);
        assert_eq!(q.queued_avg_us(), 15);
        q.push(200, 30); // evicts 0 (200 > 100) then 50 (150 > 100), leaving the newest sample
        assert_eq!(q.len(), 1);
        assert_eq!(q.queued_avg_us(), 30);
        assert!(rate_gate_allows(1, 0, 1));
        assert!(!rate_gate_allows(3, 2, 1));
        assert!(rate_gate_allows(4, 0, 2));
        assert!(!rate_gate_allows(3, 0, 2));
    }
}
