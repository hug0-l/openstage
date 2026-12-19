//! Stinger / playlist transition compositor backed by ffmpeg.
//!
//! A transition swaps clip A for clip B starting at `offset_secs` with the given
//! window `duration_secs` (crossfade). If a stinger movie is supplied it is
//! overlaid (RGBA) on top of the transition window; when `use_audio` is set and
//! both clips carry audio, an audio crossfade of the same duration is mixed in.

use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

fn ffmpeg() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
}

pub fn render_transition(
    clip_a: &Path,
    clip_b: &Path,
    out: &Path,
    offset_secs: f64,
    duration_secs: f64,
    stinger_movie: Option<&Path>,
    use_audio: bool,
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
    if offset_secs < 0.0 || duration_secs <= 0.0 {
        return Err("offset_secs must be >= 0 and duration_secs > 0".into());
    }
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
    }
    let mut filter = format!(
        "[0:v]format=yuv420p,setpts=PTS-STARTPTS[a];[1:v]format=yuv420p,setpts=PTS-STARTPTS[b];[a][b]xfade=transition=fade:duration={duration_secs}:offset={offset_secs}[ab]"
    );
    let video_label = if stinger_movie.is_some() {
        filter.push_str(&format!(
            ";[2:v]format=rgba,setpts=PTS-STARTPTS+{offset_secs}/TB[st];[ab][st]overlay=0:0:eof_action=pass:shortest=0[v]"
        ));
        "[v]"
    } else {
        "[ab]"
    };
    let mut cmd = Command::new(ffmpeg());
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(clip_a);
    cmd.arg("-i").arg(clip_b);
    if let Some(st) = stinger_movie {
        cmd.arg("-i").arg(st);
    }
    let mut maps: Vec<String> = vec!["-map".into(), video_label.into()];
    if use_audio {
        if stinger_movie.is_some() {
            filter.push_str(&format!(
                ";[0:a][1:a]acrossfade=d={duration_secs}[aout]"
            ));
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
    cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-movflags", "+faststart"]);
    if use_audio {
        cmd.args(["-c:a", "aac", "-b:a", "128k"]);
    } else {
        cmd.arg("-an");
    }
    cmd.arg(out);
    let output = cmd.output().map_err(|e| format!("run ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg transition failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err("ffmpeg produced an empty transition".into());
    }
    Ok(json!({
        "ok": true,
        "out": out.display().to_string(),
        "size_bytes": size,
        "offset_secs": offset_secs,
        "duration_secs": duration_secs,
        "stinger": stinger_movie.map(|p| p.display().to_string()),
        "use_audio": use_audio,
    }))
}

/// Validate stinger movie length: longer than 5 s only warns.
pub fn stinger_length_warning(duration_secs: f64) -> Option<&'static str> {
    if duration_secs > 5.0 {
        Some("may not be suitable")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn renders_real_ab_crossfade_with_stinger_overlay_and_audio() {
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
}
