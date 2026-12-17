//! A/V latency governor (model of the closed-loop behaviour in cleanroom-spec/12 §1 WC-M-03):
//! each task reports (video, audio) latency in ms; when video leads audio, extra audio delay is
//! added in bounded micro-adjustment steps until the drift converges to zero.

#[derive(Debug, Clone)]
pub struct LatencyGovernor {
    /// Fixed target latency configured by the user (`fixed_latency_ms` preference).
    pub target_ms: f64,
    /// Extra audio delay currently applied, in milliseconds.
    pub audio_delay_ms: f64,
    /// Maximum change applied per observation (micro-adjustment step), in milliseconds.
    pub max_step_ms: f64,
}

impl LatencyGovernor {
    pub fn new(target_ms: f64) -> Self {
        Self { target_ms, audio_delay_ms: 0.0, max_step_ms: 5.0 }
    }

    /// Feed one pair of latency reports; returns the updated extra audio delay (ms).
    /// Desired delay aligns audio to video: D = max(0, video - audio).
    pub fn observe(&mut self, video_ms: f64, audio_ms: f64) -> f64 {
        let desired = (video_ms - audio_ms).max(0.0);
        let step = (desired - self.audio_delay_ms).clamp(-self.max_step_ms, self.max_step_ms);
        self.audio_delay_ms = (self.audio_delay_ms + step).max(0.0);
        self.audio_delay_ms
    }

    /// Residual video-minus-audio drift after the current audio delay is applied.
    pub fn drift_ms(&self, video_ms: f64, audio_ms: f64) -> f64 {
        video_ms - (audio_ms + self.audio_delay_ms)
    }

    /// Estimated total latency once aligned (fixed target + larger of the two paths).
    pub fn total_latency_ms(&self, video_ms: f64, audio_ms: f64) -> f64 {
        self.target_ms + video_ms.max(audio_ms + self.audio_delay_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converges_in_bounded_steps() {
        let mut g = LatencyGovernor::new(50.0);
        assert_eq!(g.observe(100.0, 0.0), 5.0); // capped at max_step per observation
        let mut last = 0.0;
        for _ in 0..40 {
            last = g.observe(100.0, 0.0);
        }
        assert!((last - 100.0).abs() < 1e-9);
        assert!(g.drift_ms(100.0, 0.0).abs() < 1e-9);
        // already aligned: no further change
        assert_eq!(g.observe(100.0, 0.0), 100.0);
    }

    #[test]
    fn no_delay_when_audio_leads_or_equal() {
        let mut g = LatencyGovernor::new(50.0);
        assert_eq!(g.observe(80.0, 80.0), 0.0);
        assert_eq!(g.observe(70.0, 90.0), 0.0); // audio leads: cannot advance audio
        assert_eq!(g.drift_ms(70.0, 90.0), -20.0);
        assert_eq!(g.total_latency_ms(70.0, 90.0), 140.0); // 50 + max(70, 90 + 0)
    }

    #[test]
    fn delay_reduces_when_streams_become_aligned() {
        let mut g = LatencyGovernor::new(50.0);
        for _ in 0..10 {
            g.observe(50.0, 0.0);
        }
        assert_eq!(g.audio_delay_ms, 50.0);
        let v = g.observe(20.0, 20.0); // desired 0 -> step -5
        assert_eq!(v, 45.0);
    }
}
