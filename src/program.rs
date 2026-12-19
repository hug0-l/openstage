//! Multi-layer program compositor backed by ffmpeg: black canvas of the
//! configured size/duration, with each shot image/video scaled and overlaid at
//! its layer coordinates, encoded to an H.264 MP4 file.

use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

fn ffmpeg() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerInput {
    pub path: String,
    pub x: i32,
    pub y: i32,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl LayerInput {
    pub fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "x": self.x,
            "y": self.y,
            "width": self.width,
            "height": self.height,
        })
    }
}

/// Parse a JSON array of layer objects (`{"path": "...", "x": 0, "y": 0,
/// "width"?: u32, "height"?: u32}`).
pub fn parse_layer_inputs(value: &Value) -> Result<Vec<LayerInput>, String> {
    let Some(items) = value.as_array() else {
        return Err("inputs must be an array".into());
    };
    if items.len() > 8 {
        return Err("at most 8 layers are supported".into());
    }
    let mut inputs = Vec::with_capacity(items.len());
    for (i, layer) in items.iter().enumerate() {
        let Some(l) = layer.as_object() else {
            return Err(format!("inputs[{i}] must be an object"));
        };
        let Some(path) = l.get("path").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
            return Err(format!("inputs[{i}].path is required"));
        };
        inputs.push(LayerInput {
            path: path.to_string(),
            x: l.get("x").and_then(Value::as_i64).unwrap_or(0) as i32,
            y: l.get("y").and_then(Value::as_i64).unwrap_or(0) as i32,
            width: l.get("width").and_then(Value::as_u64).map(|v| v as u32),
            height: l.get("height").and_then(Value::as_u64).map(|v| v as u32),
        });
    }
    Ok(inputs)
}

/// Persistent program compositor configuration used by output actions
/// (`configure-program` / `start-broadcast` / `toggle-record`).
#[derive(Debug, Clone, Default)]
pub struct ProgramConfig {
    pub inputs: Vec<LayerInput>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub duration_secs: Option<f64>,
    pub out: Option<String>,
}

impl ProgramConfig {
    pub fn apply_json(&mut self, o: &serde_json::Map<String, Value>) -> Result<(), String> {
        if let Some(v) = o.get("inputs") {
            if v.is_null() {
                self.inputs.clear();
            } else {
                self.inputs = parse_layer_inputs(v)?;
            }
        }
        if let Some(v) = o.get("width") {
            if !v.is_null() {
                self.width = Some(v.as_u64().ok_or("width must be an integer")? as u32);
            }
        }
        if let Some(v) = o.get("height") {
            if !v.is_null() {
                self.height = Some(v.as_u64().ok_or("height must be an integer")? as u32);
            }
        }
        if let Some(v) = o.get("fps") {
            if !v.is_null() {
                self.fps = Some(v.as_u64().ok_or("fps must be an integer")? as u32);
            }
        }
        if let Some(v) = o.get("duration_secs") {
            if !v.is_null() {
                let d = v.as_f64().ok_or("duration_secs must be a number")?;
                if !(0.1..=3600.0).contains(&d) {
                    return Err("duration_secs must be 0.1..=3600".into());
                }
                self.duration_secs = Some(d);
            }
        }
        if let Some(v) = o.get("out").or_else(|| o.get("program_out")) {
            match v {
                Value::Null => self.out = None,
                Value::String(s) if s.trim().is_empty() => self.out = None,
                Value::String(s) => self.out = Some(s.trim().to_string()),
                _ => return Err("out must be a string".into()),
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "inputs": self.inputs.iter().map(LayerInput::to_json).collect::<Vec<_>>(),
            "width": self.width.unwrap_or(1920),
            "height": self.height.unwrap_or(1080),
            "fps": self.fps.unwrap_or(25),
            "duration_secs": self.duration_secs.unwrap_or(1.0),
            "out": self.out,
        })
    }

    pub fn width(&self) -> u32 { self.width.unwrap_or(1920) }
    pub fn height(&self) -> u32 { self.height.unwrap_or(1080) }
    pub fn fps(&self) -> u32 { self.fps.unwrap_or(25) }
    pub fn duration_secs(&self) -> f64 { self.duration_secs.unwrap_or(1.0) }
}

fn is_still_image(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp"].iter().any(|e| lower.ends_with(e))
}

/// Encoder/resource options for [`render_composite_with_options`].
#[derive(Debug, Clone)]
pub struct ProgramRenderOptions {
    pub codec: Option<String>,
    pub prefer: String,
    pub encoder: Option<String>,
    pub device: Option<String>,
    pub force_gpu: bool,
    pub threads: Option<u32>,
    pub filter_threads: Option<u32>,
    pub bitrate: Option<String>,
    pub low_priority: bool,
}

impl Default for ProgramRenderOptions {
    fn default() -> Self {
        let d = crate::hwaccel::EncodeOptions::default();
        Self {
            codec: None,
            prefer: "auto".into(),
            encoder: None,
            device: None,
            force_gpu: false,
            threads: None,
            filter_threads: None,
            bitrate: None,
            low_priority: d.low_priority,
        }
    }
}

/// Parse per-request encoder/resource options from a JSON object.
pub fn render_options_from_json(o: &serde_json::Map<String, Value>) -> ProgramRenderOptions {
    let prefer = match o.get("prefer") {
        Some(Value::String(s)) => s.trim().to_ascii_lowercase(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(","),
        _ => "auto".into(),
    };
    let device = o.get("device").or_else(|| o.get("gpu")).and_then(|v| match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    ProgramRenderOptions {
        codec: o.get("codec").and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase()),
        prefer: if prefer.is_empty() { "auto".into() } else { prefer },
        encoder: o.get("encoder").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        device,
        force_gpu: o.get("force_gpu").and_then(Value::as_bool).unwrap_or(false),
        threads: o.get("threads").and_then(Value::as_u64).map(|v| v.max(1) as u32),
        filter_threads: o.get("filter_threads").and_then(Value::as_u64).map(|v| v.max(1) as u32),
        bitrate: o.get("bitrate").and_then(Value::as_str).map(String::from),
        low_priority: o
            .get("low_priority")
            .and_then(Value::as_bool)
            .unwrap_or_else(crate::hwaccel::low_priority_default),
    }
}

impl ProgramRenderOptions {
    pub(crate) fn encode_options(&self) -> crate::hwaccel::EncodeOptions {
        let d = crate::hwaccel::EncodeOptions::default();
        crate::hwaccel::EncodeOptions {
            codec: self.codec.clone(),
            prefer: if self.prefer.is_empty() { "auto".into() } else { self.prefer.clone() },
            encoder: self.encoder.clone(),
            device: self.device.clone(),
            force_gpu: self.force_gpu,
            threads: self.threads.unwrap_or(d.threads),
            filter_threads: self.filter_threads.unwrap_or(d.filter_threads),
            bitrate: self.bitrate.clone(),
            low_priority: self.low_priority,
        }
    }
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
    render_composite_with_options(width, height, duration_secs, fps, inputs, out, &ProgramRenderOptions::default())
}

/// Render with explicit hardware-acceleration / resource options. The default
/// path uses CPU libx264 with capped threads; `force_gpu` requires a usable
/// hardware encoder (failing rather than silently using CPU).
pub fn render_composite_with_options(
    width: u32,
    height: u32,
    duration_secs: f64,
    fps: u32,
    inputs: &[LayerInput],
    out: &Path,
    options: &ProgramRenderOptions,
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
    let enc_opts = options.encode_options();
    let codec = crate::hwaccel::requested_codec(&enc_opts).unwrap_or_else(|| "h264".into());
    let (resolved_encoder, resolved_hw, resolved_vendor) = match crate::hwaccel::resolve_encoder(&codec, &enc_opts) {
        Ok((enc, hw, vendor)) => (enc, hw, vendor),
        Err(e) => return Err(e),
    };
    let _slot = crate::hwaccel::acquire_job(&resolved_encoder, enc_opts.threads, None)?;
    let build_and_run = |encoder: &str, hw: bool| -> Result<(), String> {
        let mut cmd = Command::new(ffmpeg());
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
        for arg in enc_opts.global_args() {
            cmd.arg(arg);
        }
        cmd.args(["-f", "lavfi", "-i"])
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
        cmd.args(["-c:v", encoder]);
        if hw {
            for arg in enc_opts.encoder_args(encoder)? {
                cmd.arg(arg);
            }
        }
        if !hw {
            if encoder == "libx264" || encoder == "libx265" {
                cmd.args(["-preset", "veryfast", "-pix_fmt", "yuv420p"]);
            }
        }
        if let Some(bitrate) = &enc_opts.bitrate {
            cmd.args(["-b:v", bitrate, "-maxrate", bitrate, "-bufsize", bitrate]);
        }
        cmd.args(["-r", &fps.to_string()]);
        cmd.args(["-threads", &enc_opts.threads.max(1).to_string()]);
        cmd.arg(out);
        crate::hwaccel::apply_low_priority(&mut cmd, enc_opts.low_priority);
        let output = cmd.output().map_err(|e| format!("run ffmpeg: {e}"))?;
        if !output.status.success() {
            return Err(format!("ffmpeg composite failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        Ok(())
    };
    let mut used_encoder = resolved_encoder.clone();
    let mut used_hw = resolved_hw;
    let mut used_vendor = resolved_vendor.clone();
    if let Err(first_err) = build_and_run(&used_encoder, used_hw) {
        if used_hw && !enc_opts.force_gpu {
            // Hardware encode failed at runtime: retry on CPU.
            used_encoder = crate::hwaccel::cpu_encoder(&codec).to_string();
            used_hw = false;
            used_vendor = "cpu".into();
            build_and_run(&used_encoder, used_hw)?;
        } else {
            return Err(first_err);
        }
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
        "codec": codec,
        "encoder": used_encoder,
        "vendor": used_vendor,
        "hardware": used_hw,
        "force_gpu": enc_opts.force_gpu,
        "threads": enc_opts.threads,
        "filter_threads": enc_opts.filter_threads,
        "low_priority": enc_opts.low_priority,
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
