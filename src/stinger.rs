//! Stinger / playlist transition compositor backed by ffmpeg.
//!
//! Timing model (recovered stinger transition semantics):
//! * A stinger movie is overlaid (RGBA, alpha) starting at `offset_secs` of the
//!   main A/B timeline.
//! * `inOffsetTime` (`in_offset_secs`, movie time) is the moment clip B appears:
//!   the A -> B swap happens at `offset_secs + in_offset_secs`.
//! * `outOffsetTime` (`out_offset_secs`, movie time) ends the stinger window and
//!   the A/B swap window: at `offset_secs + out_offset_secs` the stinger movie
//!   stops and B is fully live.
//! * `useAudio` (`use_audio`): the stinger's own audio track is mixed over the
//!   A/B audio when the stinger movie has an audio stream.
//! * A stinger movie longer than 5 s produces a warning (`may not be suitable`),
//!   never a hard rejection.
//!
//! Without a stinger movie the legacy crossfade (`xfade` with `duration_secs`
//! at `offset_secs`) is kept.

use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

pub const STINGER_LONG_WARNING_SECS: f64 = 5.0;
pub const STINGER_LONG_WARNING: &str = "may not be suitable";
/// Default `inOffsetTime` (seconds into the stinger movie): B appears when the
/// stinger starts.
pub const DEFAULT_IN_OFFSET_SECS: f64 = 0.0;

fn ffmpeg() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
}

fn is_still_image(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp"]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// Parse ffprobe `format=duration` output for a media file (None if unavailable).
pub fn probe_duration_secs(path: &Path) -> Option<f64> {
    crate::audio_analyze::probe_media_duration(path)
}

/// `true` when ffprobe reports at least one audio stream in `path`.
pub fn has_audio_stream(path: &Path) -> bool {
    let bin = std::env::var("FFPROBE_BIN").unwrap_or_else(|_| "ffprobe".to_string());
    let out = Command::new(bin)
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=index", "-of", "csv=p=0", "-i"])
        .arg(path)
        .output();
    match out {
        Ok(o) if o.status.success() => !String::from_utf8_lossy(&o.stdout).trim().is_empty(),
        _ => false,
    }
}

/// Validate a stinger movie length: longer than 5 s only warns.
pub fn stinger_length_warning(duration_secs: f64) -> Option<&'static str> {
    if duration_secs.is_finite() && duration_secs > STINGER_LONG_WARNING_SECS {
        Some(STINGER_LONG_WARNING)
    } else {
        None
    }
}

/// Resolved stinger timing: `inOffsetTime` / `outOffsetTime` / `useAudio` plus
/// the optional movie duration used for validation.
#[derive(Debug, Clone, PartialEq)]
pub struct StingerTiming {
    pub in_offset_secs: f64,
    pub out_offset_secs: f64,
    pub use_audio: bool,
    pub movie_duration_secs: Option<f64>,
    /// Blocking validation failures (empty when valid).
    pub warnings: Vec<String>,
}

impl StingerTiming {
    /// Resolve and validate the timing fields.
    ///
    /// * `in_offset` defaults to `0.0` s.
    /// * `out_offset` defaults to the movie duration when known, otherwise a
    ///   caller-provided fallback (`fallback_out_secs`).
    /// * Rejects negative/non-finite offsets, `out <= in`, offsets past the end
    ///   of a known movie duration, and `in >= duration`.
    /// * A movie longer than 5 s (or `out_offset > 5 s` on an unknown-length
    ///   movie) appends the non-blocking warning `"may not be suitable"`.
    pub fn resolve(
        in_offset: Option<f64>,
        out_offset: Option<f64>,
        use_audio: bool,
        movie_duration_secs: Option<f64>,
        fallback_out_secs: Option<f64>,
    ) -> Result<Self, String> {
        let movie = movie_duration_secs.filter(|d| d.is_finite() && *d > 0.0);
        let in_off = in_offset.unwrap_or(DEFAULT_IN_OFFSET_SECS);
        if !in_off.is_finite() || in_off < 0.0 {
            return Err("inOffsetTime must be a finite value >= 0".into());
        }
        let out_off = match out_offset.or(movie).or(fallback_out_secs) {
            Some(v) => v,
            None => return Err("outOffsetTime is required when the stinger movie duration is unknown".into()),
        };
        if !out_off.is_finite() || out_off < 0.0 {
            return Err("outOffsetTime must be a finite value >= 0".into());
        }
        if out_off <= in_off {
            return Err(format!(
                "outOffsetTime ({out_off}s) must be greater than inOffsetTime ({in_off}s)"
            ));
        }
        if let Some(dur) = movie {
            if in_off >= dur {
                return Err(format!(
                    "inOffsetTime ({in_off}s) must be inside the stinger movie duration ({dur}s)"
                ));
            }
            if out_off > dur + 1e-9 {
                return Err(format!(
                    "outOffsetTime ({out_off}s) exceeds the stinger movie duration ({dur}s)"
                ));
            }
        }
        let mut warnings = Vec::new();
        if let Some(dur) = movie {
            if let Some(w) = stinger_length_warning(dur) {
                warnings.push(format!("stinger movie duration {dur:.2}s {w}"));
            }
        } else if out_off > STINGER_LONG_WARNING_SECS {
            warnings.push(format!("stinger duration {out_off:.2}s may not be suitable"));
        }
        Ok(Self {
            in_offset_secs: in_off,
            out_offset_secs: out_off,
            use_audio,
            movie_duration_secs: movie,
            warnings,
        })
    }

    /// Length of the A/B swap window (`outOffsetTime - inOffsetTime`).
    pub fn swap_window_secs(&self) -> f64 {
        self.out_offset_secs - self.in_offset_secs
    }

    /// Main-timeline time at which B appears (`offset_secs + inOffsetTime`).
    pub fn swap_time_secs(&self, offset_secs: f64) -> f64 {
        offset_secs + self.in_offset_secs
    }

    /// Main-timeline time at which the stinger movie/transition ends
    /// (`offset_secs + outOffsetTime`).
    pub fn end_time_secs(&self, offset_secs: f64) -> f64 {
        offset_secs + self.out_offset_secs
    }

    /// `true` when clip B is visible at main-timeline time `t` (A/B swap).
    pub fn b_visible_at(&self, t: f64, offset_secs: f64) -> bool {
        t + 1e-9 >= self.swap_time_secs(offset_secs)
    }

    /// `true` while the stinger movie overlay is visible at main-timeline `t`.
    pub fn stinger_visible_at(&self, t: f64, offset_secs: f64) -> bool {
        t + 1e-9 >= offset_secs && t <= self.end_time_secs(offset_secs) + 1e-9
    }

    pub fn to_json(&self) -> Value {
        json!({
            "inOffsetTime": self.in_offset_secs,
            "outOffsetTime": self.out_offset_secs,
            "useAudio": self.use_audio,
            "movieDurationSecs": self.movie_duration_secs,
            "swapWindowSecs": self.swap_window_secs(),
            "warnings": self.warnings,
        })
    }
}

/// Render a transition between `clip_a` and `clip_b` into `out`.
///
/// With a `stinger_movie`, `offset_secs` is where the stinger starts on the
/// main timeline and `timing` controls when B appears and when the stinger
/// ends. Without a stinger movie, `offset_secs`/`duration_secs` drive the
/// legacy crossfade and `use_audio` selects audio output.
pub fn render_transition_with_timing(
    clip_a: &Path,
    clip_b: &Path,
    out: &Path,
    offset_secs: f64,
    duration_secs: f64,
    stinger_movie: Option<&Path>,
    timing: StingerTiming,
) -> Result<Value, String> {
    render_transition_with_timing_and_options(
        clip_a,
        clip_b,
        out,
        offset_secs,
        duration_secs,
        stinger_movie,
        timing,
        &crate::program::ProgramRenderOptions::default(),
    )
}

/// Same as [`render_transition_with_timing`] with explicit encoder/resource
/// options (hardware acceleration preference, forced GPU, thread caps and
/// below-normal priority).
pub fn render_transition_with_timing_and_options(
    clip_a: &Path,
    clip_b: &Path,
    out: &Path,
    offset_secs: f64,
    duration_secs: f64,
    stinger_movie: Option<&Path>,
    timing: StingerTiming,
    options: &crate::program::ProgramRenderOptions,
) -> Result<Value, String> {
    for (label, path) in [("clip_a", clip_a), ("clip_b", clip_b)] {
        if !path.is_file() {
            return Err(format!("{label} not found: {}", path.display()));
        }
    }
    if let Some(st) = stinger_movie {
        if !st.is_file() {
            return Err(format!("stinger_movie not found: {}", st.display()));
        }
    }
    if !offset_secs.is_finite() || offset_secs < 0.0 {
        return Err("offset_secs must be >= 0".into());
    }
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return Err("duration_secs must be > 0".into());
    }
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
    }
    let use_audio = timing.use_audio;
    let enc_opts = options.encode_options();
    let codec = crate::hwaccel::requested_codec(&enc_opts).unwrap_or_else(|| "h264".into());
    let (resolved_encoder, resolved_hw, resolved_vendor) = crate::hwaccel::resolve_encoder(&codec, &enc_opts)?;
    let _slot = crate::hwaccel::acquire_job(&resolved_encoder, enc_opts.threads, None)?;
    let use_stinger_audio = use_audio && stinger_movie.map(has_audio_stream).unwrap_or(false);

    let run = |encoder: &str, hw: bool| -> Result<(), String> {
        let mut cmd = Command::new(ffmpeg());
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
        for arg in enc_opts.global_args() {
            cmd.arg(arg);
        }
        cmd.arg("-i").arg(clip_a);
        cmd.arg("-i").arg(clip_b);
        if let Some(st) = stinger_movie {
            if is_still_image(st) {
                cmd.args(["-loop", "1", "-t"]).arg(format!("{:.3}", timing.out_offset_secs));
            }
            cmd.arg("-i").arg(st);
        }

        let mut filter = String::new();
        let video_label;
        if stinger_movie.is_some() {
            let swap = timing.swap_time_secs(offset_secs);
            let end = timing.end_time_secs(offset_secs);
            // A plays until `swap`, B (time-aligned, last frame repeated if short)
            // appears at `swap`; the stinger overlay runs from `offset` to `end`.
            filter.push_str(&format!(
                "[0:v]format=yuv420p,setpts=PTS-STARTPTS[a];[1:v]format=yuv420p,setpts=PTS-STARTPTS[b];[a][b]overlay=0:0:enable='gte(t,{swap})':eof_action=repeat[ab];[2:v]format=rgba,trim=start=0:end={:.6},setpts=PTS-STARTPTS+{offset_secs}/TB[st];[ab][st]overlay=0:0:eof_action=pass:shortest=0:enable='between(t,{offset_secs},{end})'[v]",
                timing.out_offset_secs
            ));
            video_label = "[v]";
        } else {
            filter.push_str(&format!(
                "[0:v]format=yuv420p,setpts=PTS-STARTPTS[a];[1:v]format=yuv420p,setpts=PTS-STARTPTS[b];[a][b]xfade=transition=fade:duration={duration_secs}:offset={offset_secs}[v]"
            ));
            video_label = "[v]";
        }

        let mut maps: Vec<String> = vec!["-map".into(), video_label.into()];
        if use_audio {
            if stinger_movie.is_some() {
                let swap = timing.swap_time_secs(offset_secs);
                let window = timing.swap_window_secs();
                let offset = offset_secs;
                // A/B audio swap aligned with the video swap window.
                filter.push_str(&format!(
                    ";[0:a]atrim=0:{:.6},asetpts=PTS-STARTPTS[au0];[1:a]atrim={swap:.6},asetpts=PTS-STARTPTS[au1];[au0][au1]acrossfade=d={window:.6}[aba]",
                    swap + window
                ));
                if use_stinger_audio {
                    filter.push_str(&format!(
                        ";[2:a]atrim=0:{:.6},asetpts=PTS-STARTPTS+{offset}/TB[sa];[aba][sa]amix=inputs=2:duration=first:dropout_transition=0:normalize=0[aout]",
                        timing.out_offset_secs
                    ));
                } else {
                    filter.push_str(";[aba]anull[aout]");
                }
            } else {
                filter.push_str(&format!(";[0:a][1:a]acrossfade=d={duration_secs}[aout]"));
            }
            maps.push("-map".into());
            maps.push("[aout]".into());
        }
        cmd.arg("-filter_complex").arg(&filter);
        for m in &maps {
            cmd.arg(m);
        }
        cmd.args(["-c:v", encoder]);
        if hw {
            for arg in enc_opts.encoder_args(encoder)? {
                cmd.arg(arg);
            }
        }
        if !hw && (encoder == "libx264" || encoder == "libx265") {
            cmd.args(["-preset", "veryfast", "-pix_fmt", "yuv420p"]);
        }
        if let Some(bitrate) = &enc_opts.bitrate {
            cmd.args(["-b:v", bitrate, "-maxrate", bitrate, "-bufsize", bitrate]);
        }
        cmd.args(["-movflags", "+faststart", "-threads", &enc_opts.threads.max(1).to_string()]);
        if use_audio {
            cmd.args(["-c:a", "aac", "-b:a", "128k"]);
        } else {
            cmd.arg("-an");
        }
        cmd.arg(out);
        crate::hwaccel::apply_low_priority(&mut cmd, enc_opts.low_priority);
        let output = cmd.output().map_err(|e| format!("run ffmpeg: {e}"))?;
        if !output.status.success() {
            return Err(format!("ffmpeg transition failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        Ok(())
    };
    let mut used_encoder = resolved_encoder;
    let mut used_hw = resolved_hw;
    let mut used_vendor = resolved_vendor;
    if let Err(first_err) = run(&used_encoder, used_hw) {
        if used_hw && !enc_opts.force_gpu {
            used_encoder = crate::hwaccel::cpu_encoder(&codec).to_string();
            used_hw = false;
            used_vendor = "cpu".into();
            run(&used_encoder, used_hw)?;
        } else {
            return Err(first_err);
        }
    }
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err("ffmpeg produced an empty transition".into());
    }
    let mut report = json!({
        "ok": true,
        "out": out.display().to_string(),
        "size_bytes": size,
        "offset_secs": offset_secs,
        "duration_secs": duration_secs,
        "stinger": stinger_movie.map(|p| p.display().to_string()),
        "use_audio": use_audio,
        "stinger_audio_mixed": use_stinger_audio,
        "timing": timing.to_json(),
        "warnings": timing.warnings.clone(),
        "codec": codec,
        "encoder": used_encoder,
        "vendor": used_vendor,
        "hardware": used_hw,
        "force_gpu": enc_opts.force_gpu,
        "threads": enc_opts.threads,
        "filter_threads": enc_opts.filter_threads,
        "low_priority": enc_opts.low_priority,
    });
    if stinger_movie.is_some() {
        if let Some(o) = report.as_object_mut() {
            o.insert("swap_time_secs".into(), json!(timing.swap_time_secs(offset_secs)));
            o.insert("end_time_secs".into(), json!(timing.end_time_secs(offset_secs)));
            o.insert("in_offset_secs".into(), json!(timing.in_offset_secs));
            o.insert("out_offset_secs".into(), json!(timing.out_offset_secs));
            o.insert("swap_window_secs".into(), json!(timing.swap_window_secs()));
        }
    }
    Ok(report)
}

/// Backwards-compatible entry point: for a stinger movie the offsets default to
/// `in = 0` and `out = movie duration` (or `duration_secs` when unknown).
pub fn render_transition(
    clip_a: &Path,
    clip_b: &Path,
    out: &Path,
    offset_secs: f64,
    duration_secs: f64,
    stinger_movie: Option<&Path>,
    use_audio: bool,
) -> Result<Value, String> {
    let movie_duration = stinger_movie.and_then(|p| {
        if is_still_image(p) {
            None
        } else {
            probe_duration_secs(p)
        }
    });
    let timing = StingerTiming::resolve(
        None,
        None,
        use_audio,
        movie_duration,
        Some(duration_secs),
    )?;
    render_transition_with_timing(clip_a, clip_b, out, offset_secs, duration_secs, stinger_movie, timing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ffmpeg_available() -> bool {
        Command::new(ffmpeg()).args(["-version"]).output().map(|o| o.status.success()).unwrap_or(false)
    }

    fn synth_clip(path: &Path, color: &str, seconds: f64) {
        let status = Command::new(ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c={color}:s=320x180:r=25:d={seconds}"))
            .args(["-f", "lavfi", "-i"])
            .arg(format!("sine=frequency=440:sample_rate=48000:duration={seconds}"))
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(path)
            .status()
            .expect("ffmpeg available");
        assert!(status.success());
    }

    fn frame_avg_rgb(path: &Path, at: f64) -> (f64, f64, f64) {
        let out = Command::new(ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{at}"), "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let b = &out.stdout;
        assert!(b.len() >= 3, "no frame at {at}");
        let n = (b.len() / 3) as f64;
        let mut r = 0.0;
        let mut g = 0.0;
        let mut bl = 0.0;
        for px in b.chunks_exact(3) {
            r += px[0] as f64;
            g += px[1] as f64;
            bl += px[2] as f64;
        }
        (r / n, g / n, bl / n)
    }

    #[test]
    fn timing_validation_and_warnings() {
        // Default in=0, out=movie duration.
        let t = StingerTiming::resolve(None, None, true, Some(2.0), None).unwrap();
        assert_eq!(t.in_offset_secs, 0.0);
        assert_eq!(t.out_offset_secs, 2.0);
        assert!(t.use_audio);
        assert!(t.warnings.is_empty());
        assert_eq!(t.swap_window_secs(), 2.0);
        assert_eq!(t.swap_time_secs(0.5), 0.5);
        assert_eq!(t.end_time_secs(0.5), 2.5);
        assert!(!t.b_visible_at(0.49, 0.5));
        assert!(t.b_visible_at(0.5, 0.5));
        assert!(t.stinger_visible_at(0.5, 0.5));
        assert!(t.stinger_visible_at(2.5, 0.5));
        assert!(!t.stinger_visible_at(2.51, 0.5));

        let t = StingerTiming::resolve(Some(0.25), Some(1.5), false, Some(2.0), None).unwrap();
        assert_eq!(t.swap_time_secs(1.0), 1.25);
        assert_eq!(t.end_time_secs(1.0), 2.5);
        assert_eq!(t.swap_window_secs(), 1.25);
        assert!(!t.b_visible_at(1.24, 1.0));
        assert!(t.b_visible_at(1.25, 1.0));

        // Errors: out <= in, negative, beyond movie duration, in past duration.
        assert!(StingerTiming::resolve(Some(1.0), Some(1.0), false, Some(2.0), None).is_err());
        assert!(StingerTiming::resolve(Some(1.5), Some(1.0), false, Some(2.0), None).is_err());
        assert!(StingerTiming::resolve(Some(-0.1), Some(1.0), false, Some(2.0), None).is_err());
        assert!(StingerTiming::resolve(Some(0.0), Some(2.5), false, Some(2.0), None).is_err());
        assert!(StingerTiming::resolve(Some(2.0), Some(2.5), false, Some(2.0), None).is_err());
        assert!(StingerTiming::resolve(None, None, false, None, None).is_err());

        // Long movie (>5 s) warns but resolves.
        let long = StingerTiming::resolve(Some(0.5), None, false, Some(6.0), None).unwrap();
        assert_eq!(long.out_offset_secs, 6.0);
        assert!(long.warnings.iter().any(|w| w.contains("may not be suitable")), "{:?}", long.warnings);
        assert!(stinger_length_warning(5.0).is_none());
        assert_eq!(stinger_length_warning(5.01), Some("may not be suitable"));
        // Unknown movie duration falls back to the caller's duration.
        let fb = StingerTiming::resolve(None, None, false, None, Some(1.0)).unwrap();
        assert_eq!(fb.out_offset_secs, 1.0);
    }

    #[test]
    fn renders_real_ab_crossfade_with_stinger_overlay_and_audio() {
        if !ffmpeg_available() {
            return;
        }
        let tmp = std::env::temp_dir().join(format!("os-stinger-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let a = tmp.join("a.mp4");
        let b = tmp.join("b.mp4");
        let st = tmp.join("stinger.mp4");
        synth_clip(&a, "red", 2.0);
        synth_clip(&b, "blue", 2.0);
        synth_clip(&st, "green@0.5", 1.0);
        let out = tmp.join("transition.mp4");
        let report = render_transition(&a, &b, &out, 1.0, 1.0, Some(&st), true).unwrap();
        assert_eq!(report["ok"], true);
        assert!(report["size_bytes"].as_u64().unwrap() > 1000);
        assert!(out.is_file());
        assert_eq!(report["swap_time_secs"].as_f64().unwrap(), 1.0);
        // Probe: output has both video and audio streams.
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .unwrap();
        let streams = String::from_utf8_lossy(&probe.stdout);
        assert!(streams.contains("video"), "{streams}");
        assert!(streams.contains("audio"), "{streams}");
        // Without stinger and without audio mapping also works.
        let out2 = tmp.join("transition2.mp4");
        let report2 = render_transition(&a, &b, &out2, 0.5, 0.5, None, false).unwrap();
        assert!(report2["size_bytes"].as_u64().unwrap() > 1000);
        assert!(render_transition(&a, &tmp.join("missing.mp4"), &out2, 0.5, 0.5, None, false).is_err());
        assert!(render_transition(&a, &b, &out2, -1.0, 1.0, None, false).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stinger_in_out_offsets_control_when_b_appears() {
        if !ffmpeg_available() {
            return;
        }
        let tmp = std::env::temp_dir().join(format!("os-stinger-timing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let a = tmp.join("a.mp4");
        let b = tmp.join("b.mp4");
        let st = tmp.join("stinger_transparent.mov");
        synth_clip(&a, "red", 3.0);
        synth_clip(&b, "blue", 3.0);
        // Fully transparent stinger with its own audio track (PNG-in-MOV keeps
        // the alpha channel): the A/B swap is directly observable and the
        // stinger audio exercises useAudio mixing.
        let status = Command::new(ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=black@0.0:s=320x180:r=25:d=1.2,format=rgba")
            .args(["-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000:duration=1.2"])
            .args(["-c:v", "png", "-pix_fmt", "rgba", "-c:a", "aac", "-shortest"])
            .arg(&st)
            .status()
            .unwrap();
        assert!(status.success());
        let out = tmp.join("swap.mp4");
        // Transition starts at 0.5 s; inOffsetTime=0.3 -> B appears at 0.8 s;
        // outOffsetTime=0.9 -> stinger/swap end at 1.4 s.
        let timing = StingerTiming::resolve(Some(0.3), Some(0.9), true, Some(1.2), None).unwrap();
        let report = render_transition_with_timing(&a, &b, &out, 0.5, 1.0, Some(&st), timing).unwrap();
        assert_eq!(report["ok"], true);
        assert_eq!(report["swap_time_secs"], 0.8);
        assert_eq!(report["end_time_secs"], 1.4);
        assert!((report["swap_window_secs"].as_f64().unwrap() - 0.6).abs() < 1e-9);
        assert_eq!(report["stinger_audio_mixed"], true);
        assert!(report["warnings"].as_array().unwrap().is_empty());
        // Before swap: red (A). After swap: blue (B).
        let (r0, _, b0) = frame_avg_rgb(&out, 0.3);
        assert!(r0 > 150.0 && b0 < 100.0, "t=0.3 expected red, got r={r0} b={b0}");
        let (r1, _, b1) = frame_avg_rgb(&out, 1.0);
        assert!(b1 > 150.0 && r1 < 100.0, "t=1.0 expected blue, got r={r1} b={b1}");
        let (r2, _, b2) = frame_avg_rgb(&out, 1.8);
        assert!(b2 > 150.0 && r2 < 100.0, "t=1.8 expected blue, got r={r2} b={b2}");
        // Audio present (stinger audio + A/B crossfade).
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_type", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&probe.stdout).contains("audio"));
        // useAudio=false renders without an audio stream.
        let out_na = tmp.join("noaudio.mp4");
        let timing_na = StingerTiming::resolve(Some(0.3), Some(0.9), false, Some(1.2), None).unwrap();
        render_transition_with_timing(&a, &b, &out_na, 0.5, 1.0, Some(&st), timing_na).unwrap();
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"])
            .arg(&out_na)
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&probe.stdout).contains("audio"));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
