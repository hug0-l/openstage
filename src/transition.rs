//! Transition execution state (own model).
//!
//! `TRANSITION_SPEEDS` tokens come from the spec; durations are the specimen-recovered
//! values (evidence/wirecast-runtime-constants.md): the original helper 0x1403311f0 maps
//! slowest/slow/normal/fast/fastest to raw integers 4,000,000 / 2,000,000 / 1,000,000 /
//! 333,333 / 166,666 (inferred microseconds, 1,000,000 = 1 s).  Here they are expressed in
//! whole milliseconds (rounded: 4000 / 2000 / 1000 / 333 / 167).
//! All timing is explicit (`now_ms`), no clocks are read here.
use serde_json::{json, Value};

/// Transition duration for each speed token (milliseconds; rounded from recovered µs).
pub const SPEED_DURATIONS_MS: [(&str, u32); 5] = [
    ("slowest", 4000),
    ("slow", 2000),
    ("normal", 1000),
    ("fast", 333),
    ("fastest", 167),
];

pub fn speed_duration_ms(speed: &str) -> Option<u32> {
    SPEED_DURATIONS_MS
        .iter()
        .find(|(name, _)| *name == speed)
        .map(|(_, ms)| *ms)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitionRunner {
    /// 0-based layer index the transition applies to.
    pub layer: usize,
    pub speed: String,
    pub duration_ms: u32,
    pub started_ms: u64,
    pub active: bool,
    /// Progress in permille (0..=1000).
    pub progress_milli: u32,
}

impl Default for TransitionRunner {
    fn default() -> Self {
        Self {
            layer: 0,
            speed: "normal".to_string(),
            duration_ms: 1000,
            started_ms: 0,
            active: false,
            progress_milli: 1000,
        }
    }
}

impl TransitionRunner {
    pub fn new() -> Self { Self::default() }

    /// Begin a transition on `layer` using a documented speed token.
    pub fn start(&mut self, layer: usize, speed: &str, now_ms: u64) -> Result<(), String> {
        let dur = speed_duration_ms(speed).ok_or_else(|| format!("unknown transition speed '{speed}'"))?;
        self.layer = layer;
        self.speed = speed.to_string();
        self.duration_ms = dur;
        self.started_ms = now_ms;
        self.active = true;
        self.progress_milli = 0;
        Ok(())
    }

    /// Advance according to `now_ms`; returns progress in permille (1000 = done).
    pub fn tick(&mut self, now_ms: u64) -> u32 {
        if !self.active {
            return self.progress_milli;
        }
        let elapsed = now_ms.saturating_sub(self.started_ms);
        let p = if self.duration_ms == 0 {
            1000
        } else {
            ((elapsed as u128 * 1000) / self.duration_ms as u128).min(1000) as u32
        };
        self.progress_milli = p;
        if p >= 1000 {
            self.active = false;
        }
        p
    }

    /// Jump to the end of the running transition (cut).
    pub fn finish(&mut self) {
        self.active = false;
        self.progress_milli = 1000;
    }

    pub fn is_running(&self) -> bool { self.active }

    pub fn to_json(&self) -> Value {
        json!({
            "layer": self.layer,
            "speed": self.speed,
            "durationMs": self.duration_ms,
            "startedMs": self.started_ms,
            "active": self.active,
            "progressMilli": self.progress_milli,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_tokens_map_to_positive_durations() {
        for (name, ms) in SPEED_DURATIONS_MS {
            assert!(ms > 0);
            assert_eq!(speed_duration_ms(name), Some(ms));
        }
        assert_eq!(speed_duration_ms("unknown"), None);
    }

    #[test]
    fn start_tick_and_complete() {
        let mut t = TransitionRunner::new();
        assert!(!t.is_running());
        assert!(t.start(2, "bogus", 0).is_err());
        t.start(2, "normal", 1000).unwrap(); // 1000 ms (specimen: 1,000,000 us)
        assert!(t.is_running());
        assert_eq!(t.tick(1000), 0);
        assert_eq!(t.tick(1500), 500);
        assert!(t.is_running());
        assert_eq!(t.tick(1999), 999);
        assert_eq!(t.tick(2000), 1000);
        assert!(!t.is_running());
        // tick after completion stays at 1000
        assert_eq!(t.tick(9999), 1000);
        let j = t.to_json();
        assert_eq!(j["speed"], "normal");
        assert_eq!(j["progressMilli"], 1000);
        assert_eq!(j["active"], false);
    }

    #[test]
    fn start_restarts_and_finish_cuts() {
        let mut t = TransitionRunner::new();
        t.start(0, "fastest", 50).unwrap(); // 167 ms (specimen raw 166,666 us)
        assert_eq!(t.tick(133), 497);
        t.finish();
        assert!(!t.is_running());
        assert_eq!(t.progress_milli, 1000);
        // restart resets progress
        t.start(1, "slowest", 5000).unwrap(); // 4000 ms (specimen: 4,000,000 us)
        assert_eq!(t.progress_milli, 0);
        assert_eq!(t.tick(9000), 1000);
        assert_eq!(t.layer, 1);
    }
}
