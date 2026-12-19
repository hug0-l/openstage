//! Multi-layer program compositor backed by ffmpeg: black canvas of the
//! configured size/duration, with each shot image/video scaled and overlaid at
//! its layer coordinates, encoded to an H.264 MP4 file.

use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

fn ffmpeg() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
}

#[derive(Debug, Clone)]
pub struct LayerInput {
    pub path: String,
    pub x: i32,
    pub y: i32,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

fn is_still_image(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp"].iter().any(|e| lower.ends_with(e))
}

/// Render `inputs` over a black canvas into `out`.
pub fn render_composite(
    width: u32,
    height: u32,
    duration_secs: f64,
    fps: u32,
    inputs: &[LayerInput],
    out: &Path,
) -> Result<Value, String> {
    if width < 16 || height < 16 || width > 7680 || height > 4320 {
        return Err("canvas dimensions out of range".into());
    }
    if !(0.1..=3600.0).contains(&duration_secs) {
        return Err("duration_secs must be 0.1..=3600".into());
    }
    if fps < 1 || fps > 120 {
        return Err("fps must be 1..=120".into());
    }
    if inputs.len() > 8 {
        return Err("at most 8 layers are supported".into());
    }
    for input in inputs {
        if !Path::new(&input.path).is_file() {
            return Err(format!("layer input not found: {}", input.path));
        }
    }
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
    }
    let mut cmd = Command::new(ffmpeg());
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c=black:s={width}x{height}:r={fps}:d={duration_secs}"));
    for input in inputs {
        if is_still_image(&input.path) {
            cmd.arg("-loop").arg("1");
        }
        cmd.arg("-i").arg(&input.path);
    }
    let mut filter = String::from("[0:v]format=yuv420p[base]");
    let mut prev = "base".to_string();
    for (i, input) in inputs.iter().enumerate() {
        let idx = i + 1;
        let label = format!("l{i}");
        if let (Some(w), Some(h)) = (input.width, input.height) {
            filter.push_str(&format!(
                ";[{idx}:v]scale={w}:{h},format=yuv420p,setpts=PTS-STARTPTS[{label}]"
            ));
        } else {
            filter.push_str(&format!(
                ";[{idx}:v]format=yuv420p,setpts=PTS-STARTPTS[{label}]"
            ));
        }
        let next = format!("o{i}");
        filter.push_str(&format!(
            ";[{prev}][{label}]overlay=x={}:y={}:shortest=0[{next}]",
            input.x, input.y
        ));
        prev = next;
    }
    cmd.arg("-filter_complex").arg(&filter);
    cmd.args(["-map", &format!("[{prev}]"), "-t", &format!("{duration_secs}"), "-an"]);
    cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-r", &fps.to_string()]);
    cmd.arg(out);
    let output = cmd.output().map_err(|e| format!("run ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg composite failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err("ffmpeg produced an empty composite".into());
    }
    Ok(json!({
        "ok": true,
        "out": out.display().to_string(),
        "size_bytes": size,
        "width": width,
        "height": height,
        "duration_secs": duration_secs,
        "fps": fps,
        "layers": inputs.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_png(path: &Path, color: &str) {
        let status = Command::new(ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c={color}:s=80x80"))
            .args(["-frames:v", "1"])
            .arg(path)
            .status()
            .expect("ffmpeg available");
        assert!(status.success());
    }

    #[test]
    fn composites_real_layers_over_canvas() {
        let tmp = std::env::temp_dir().join(format!("os-program-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let red = tmp.join("red.png");
        let blue = tmp.join("blue.png");
        make_png(&red, "red");
        make_png(&blue, "blue");
        let out = tmp.join("program.mp4");
        let inputs = vec![
            LayerInput { path: red.display().to_string(), x: 0, y: 0, width: Some(160), height: Some(90) },
            LayerInput { path: blue.display().to_string(), x: 100, y: 50, width: Some(100), height: Some(100) },
        ];
        let report = render_composite(320, 180, 1.0, 25, &inputs, &out).unwrap();
        assert_eq!(report["layers"], 2);
        assert!(report["size_bytes"].as_u64().unwrap() > 1000);
        assert!(out.is_file());
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "320,180");
        assert!(render_composite(320, 180, 1.0, 25, &[LayerInput { path: tmp.join("missing.png").display().to_string(), x: 0, y: 0, width: None, height: None }], &out).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
