//! Audio meter ballistics recovered from the original meter widget.
//!
//! Update model (all in one shot per channel):
//! * `amplitude` is linear (not dB). `dB = 20*log10(|amplitude|)`, clamped to
//!   `[min_db, max_db]` and normalised to `[0, 1]` by the range span.
//! * Normalised value decays linearly at **2.0 units/s** measured from an anchor
//!   timestamp (`anchor_value`, `anchor_ts_ns`). Any input above the decayed value
//!   is an instantaneous attack and resets the anchor.
//! * Peak hold lasts **7.5 s** (strictly `>`); when it expires the peak drops to the
//!   current raw normalised input (not to the smoothed value).
//! * The returned dirty `[min, max]` range covers all changed values so a caller can
//!   invalidate only the repainted span.

pub const DEFAULT_MIN_DB: f64 = -60.0;
pub const DEFAULT_MAX_DB: f64 = 0.0;
pub const FALL_RATE_PER_SEC: f64 = 2.0;
pub const PEAK_HOLD_NS: i64 = 7_500_000_000;

#[derive(Debug, Clone)]
pub struct AudioMeter {
    pub min_db: f64,
    pub max_db: f64,
    /// Clamped dB of the latest input.
    pub clamped_db: f64,
    /// Current smoothed (displayed) normalised level.
    pub smoothed: f64,
    /// Held peak normalised level.
    pub peak: f64,
    /// Clamped dB recorded when the peak last reset.
    pub peak_db: f64,
    /// Anchor value for the linear release envelope.
    pub anchor: f64,
    /// Anchor timestamp in nanoseconds.
    pub anchor_ts_ns: i64,
    /// Peak timestamp in nanoseconds.
    pub peak_ts_ns: i64,
    /// Dirty normalised range from the last update (both 0 when unchanged).
    pub dirty_min: f64,
    pub dirty_max: f64,
}

impl Default for AudioMeter {
    fn default() -> Self {
        Self::new(DEFAULT_MIN_DB, DEFAULT_MAX_DB)
    }
}

impl AudioMeter {
    pub fn new(min_db: f64, max_db: f64) -> Self {
        Self {
            min_db,
            max_db,
            clamped_db: min_db,
            smoothed: 0.0,
            peak: 0.0,
            peak_db: min_db,
            anchor: 0.0,
            anchor_ts_ns: 0,
            peak_ts_ns: 0,
            dirty_min: 0.0,
            dirty_max: 0.0,
        }
    }

    /// Feed one linear amplitude sample at monotonic `now_ns`.
    /// Returns true when the dirty range is non-empty (repaint needed).
    pub fn update(&mut self, amplitude: f64, now_ns: i64) -> bool {
        let prev_smoothed = self.smoothed;
        let old_peak = self.peak;

        let lin = amplitude.abs();
        let db = if lin > 0.0 && lin.is_finite() {
            20.0 * lin.log10()
        } else {
            f64::NEG_INFINITY
        };
        let cdb = if db > self.max_db {
            self.max_db
        } else if db < self.min_db {
            self.min_db
        } else if db.is_nan() {
            self.min_db
        } else {
            db
        };
        self.clamped_db = cdb;
        let span = self.max_db - self.min_db;
        let norm = if span > 0.0 { (cdb - self.min_db) / span } else { 0.0 };

        // Release vs attack.
        let mut cur;
        if norm < self.anchor {
            let dt = (now_ns - self.anchor_ts_ns) as f64 / 1e9;
            let decayed = (self.anchor - FALL_RATE_PER_SEC * dt).clamp(0.0, 1.0);
            self.smoothed = decayed;
            cur = decayed;
            if norm > decayed {
                self.smoothed = norm;
                self.anchor = norm;
                self.anchor_ts_ns = now_ns;
                cur = norm;
            }
        } else {
            self.smoothed = norm;
            self.anchor = norm;
            self.anchor_ts_ns = now_ns;
            cur = norm;
        }

        // Peak hold (strictly greater than 7.5 s resets).
        let cur_peak;
        if old_peak <= norm || now_ns - self.peak_ts_ns > PEAK_HOLD_NS {
            self.peak = norm;
            self.peak_db = cdb;
            self.peak_ts_ns = now_ns;
            cur_peak = norm;
        } else {
            cur_peak = old_peak;
        }

        // Dirty range.
        let mut changed = false;
        let mut dmin = f64::INFINITY;
        let mut dmax = f64::NEG_INFINITY;
        if prev_smoothed != cur {
            dmin = dmin.min(prev_smoothed).min(cur);
            dmax = dmax.max(prev_smoothed).max(cur);
            changed = true;
        }
        if old_peak != cur_peak {
            dmin = dmin.min(old_peak).min(cur_peak);
            dmax = dmax.max(old_peak).max(cur_peak);
            changed = true;
        }
        if changed {
            self.dirty_min = dmin;
            self.dirty_max = dmax;
        } else {
            self.dirty_min = 0.0;
            self.dirty_max = 0.0;
        }
        changed
    }

    /// Vertical mapping: `y = top + (1 - v) * height`.
    pub fn norm_to_y(norm: f64, top: f64, height: f64) -> f64 {
        top + (1.0 - norm) * height
    }

    /// Format a dB value for the meter readout.
    pub fn format_db(db: f64) -> String {
        if db == f64::NEG_INFINITY || db.is_nan() {
            "-INF dB".to_string()
        } else if db < -10.0 {
            format!("{db:<6.2} dB")
        } else {
            format!("{db:<6.2} dB")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    }

    #[test]
    fn attack_is_instant_and_dirty_range_tracks_changes() {
        let mut m = AudioMeter::default();
        // 0 dB full-scale at t=0.
        assert!(m.update(1.0, 0));
        approx(m.smoothed, 1.0);
        approx(m.peak, 1.0);
        approx(m.dirty_min, 0.0);
        approx(m.dirty_max, 1.0);
        // Same input again: nothing changes.
        assert!(!m.update(1.0, 0));
        assert_eq!(m.dirty_min, 0.0);
        assert_eq!(m.dirty_max, 0.0);
        // 0.25 s later, input -60 dB: decayed from anchor = 1 - 2*0.25 = 0.5.
        assert!(m.update(0.001, 250_000_000));
        approx(m.smoothed, 0.5);
        approx(m.peak, 1.0); // still inside 7.5 s hold
        approx(m.dirty_min, 0.5);
        approx(m.dirty_max, 1.0);
    }

    #[test]
    fn release_uses_anchor_timestamp_not_previous_frame() {
        let mut m = AudioMeter::default();
        m.update(1.0, 0);
        m.update(0.001, 100_000_000); // 1.0 - 0.2 = 0.8
        approx(m.smoothed, 0.8);
        // Irregular jump of 1.9 s from the anchor (t=2.0 s): 1.0 - 3.8 -> clamp 0.
        m.update(0.001, 2_000_000_000);
        approx(m.smoothed, 0.0);
        // A later input above the decayed value attacks immediately.
        m.update(0.5011872336, 2_100_000_000); // -6 dB -> 0.9
        approx(m.smoothed, 0.9);
        assert_eq!(m.anchor_ts_ns, 2_100_000_000);
    }

    #[test]
    fn peak_hold_expires_after_strictly_more_than_7_5_seconds() {
        let mut m = AudioMeter::default();
        m.update(1.0, 0);
        m.update(0.1, 7_500_000_000); // exactly 7.5 s -> hold remains
        approx(m.peak, 1.0);
        m.update(0.1, 7_500_000_001); // strictly greater -> peak drops to input
        let norm = (20.0 * 0.1f64.log10() + 60.0) / 60.0;
        approx(m.peak, norm);
        assert_eq!(m.peak_ts_ns, 7_500_000_001);
    }

    #[test]
    fn silence_clamps_to_min_and_formats() {
        let mut m = AudioMeter::default();
        m.update(0.0, 0);
        approx(m.clamped_db, -60.0);
        approx(m.smoothed, 0.0);
        assert_eq!(AudioMeter::format_db(f64::NEG_INFINITY), "-INF dB");
        assert_eq!(AudioMeter::norm_to_y(1.0, 10.0, 100.0), 10.0);
        assert_eq!(AudioMeter::norm_to_y(0.0, 10.0, 100.0), 110.0);
    }
}
