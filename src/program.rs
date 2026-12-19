//! Multi-layer program compositor backed by ffmpeg: black canvas of the
//! configured size/duration, with each shot image/video scaled and overlaid at
//! its layer coordinates, encoded to an H.264 MP4 file.

use std::path::Path;
use std::process::Command;

use serde_json::{json, Map, Value};

fn ffmpeg() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChromaKey {
    pub color: String,
    pub similarity: f64,
    pub blend: f64,
    pub despill: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LumaKey {
    pub threshold: f64,
    pub tolerance: f64,
    pub softness: f64,
}

/// Keying configuration for a program layer: chroma key (colorkey + despill),
/// luma key, and/or alpha passthrough of the source format.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerKeying {
    pub chroma: Option<ChromaKey>,
    pub luma: Option<LumaKey>,
    pub preserve_alpha: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerInput {
    pub path: String,
    pub x: i32,
    pub y: i32,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub keying: Option<LayerKeying>,
}

fn normalize_key_color(raw: &str) -> Result<String, String> {
    let c = raw.trim();
    if c.is_empty() {
        return Err("key color must not be empty".into());
    }
    if c.len() > 32 {
        return Err("key color is too long".into());
    }
    let lower = c.to_ascii_lowercase();
    if lower.starts_with('#') {
        let hex = &lower[1..];
        if hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Ok(format!("0x{}", hex.to_ascii_uppercase()));
        }
        return Err("key color '#RRGGBB' must have 6 hex digits".into());
    }
    if lower.starts_with("0x") {
        let hex = &lower[2..];
        if hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Ok(format!("0x{}", hex.to_ascii_uppercase()));
        }
        return Err("key color '0xRRGGBB' must have 6 hex digits".into());
    }
    if lower.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        Ok(lower)
    } else {
        Err(format!("invalid key color '{raw}'"))
    }
}

fn unit_f64(v: &Value, name: &str, default: f64) -> Result<f64, String> {
    match v {
        Value::Null => Ok(default),
        Value::Number(n) => {
            let f = n.as_f64().ok_or_else(|| format!("{name} must be a number"))?;
            if !f.is_finite() || !(0.0..=1.0).contains(&f) {
                return Err(format!("{name} must be between 0 and 1"));
            }
            Ok(f)
        }
        _ => Err(format!("{name} must be a number between 0 and 1")),
    }
}

fn parse_layer_keying(l: &Map<String, Value>, label: &str) -> Result<Option<LayerKeying>, String> {
    let mut chroma: Option<ChromaKey> = None;
    let mut luma: Option<LumaKey> = None;
    let mut preserve_alpha = false;

    if let Some(v) = l.get("chroma_key").or_else(|| l.get("key_color")) {
        match v {
            Value::Bool(false) | Value::Null => {}
            Value::Bool(true) => {
                chroma = Some(ChromaKey { color: "0x00FF00".into(), similarity: 0.3, blend: 0.1, despill: true });
            }
            Value::String(s) => {
                let low = s.trim().to_ascii_lowercase();
                if !matches!(low.as_str(), "off" | "none" | "false" | "disabled") {
                    chroma = Some(ChromaKey {
                        color: normalize_key_color(&s)?,
                        similarity: 0.3,
                        blend: 0.1,
                        despill: true,
                    });
                }
            }
            Value::Object(o) => {
                let enabled = o.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                if enabled {
                    let color_raw = o
                        .get("color")
                        .or_else(|| o.get("key_color"))
                        .or_else(|| o.get("hex"))
                        .and_then(Value::as_str)
                        .unwrap_or("0x00FF00");
                    let color = normalize_key_color(color_raw)?;
                    let similarity = match o.get("similarity").or_else(|| o.get("threshold")).or_else(|| o.get("tolerance")) {
                        Some(v) => unit_f64(v, &format!("{label}.chroma_key.similarity"), 0.3)?,
                        None => 0.3,
                    };
                    let blend = match o.get("blend").or_else(|| o.get("softness")) {
                        Some(v) => unit_f64(v, &format!("{label}.chroma_key.blend"), 0.1)?,
                        None => 0.1,
                    };
                    let despill = o.get("despill").and_then(Value::as_bool).unwrap_or(true);
                    chroma = Some(ChromaKey { color, similarity: similarity.max(1e-5), blend, despill });
                }
            }
            _ => return Err(format!("{label}.chroma_key must be a boolean, string or object")),
        }
    }
    if chroma.is_some() {
        // Top-level overrides for chroma tuning (also lets `chroma_key: true`
        // plus `key_color` round-trip the flattened serialized form).
        if let Some(c) = chroma.take() {
            let color = match l.get("key_color").or_else(|| l.get("color")) {
                Some(Value::String(s)) => normalize_key_color(s)?,
                Some(Value::Null) | None => c.color,
                Some(_) => return Err(format!("{label}.key_color must be a string")),
            };
            let similarity = match l.get("key_similarity").or_else(|| l.get("similarity")) {
                Some(v) => unit_f64(v, &format!("{label}.key_similarity"), c.similarity)?,
                None => c.similarity,
            };
            let blend = match l.get("key_blend").or_else(|| l.get("blend")) {
                Some(v) => unit_f64(v, &format!("{label}.key_blend"), c.blend)?,
                None => c.blend,
            };
            let despill = l.get("key_despill").and_then(Value::as_bool).unwrap_or(c.despill);
            chroma = Some(ChromaKey { color, similarity: similarity.max(1e-5), blend, despill });
        }
    }

    if let Some(v) = l.get("luma_key") {
        match v {
            Value::Bool(false) | Value::Null => {}
            Value::Bool(true) => {
                luma = Some(LumaKey { threshold: 0.1, tolerance: 0.1, softness: 0.0 });
            }
            Value::String(s) => {
                let low = s.trim().to_ascii_lowercase();
                if !matches!(low.as_str(), "off" | "none" | "false" | "disabled") {
                    luma = Some(LumaKey { threshold: 0.1, tolerance: 0.1, softness: 0.0 });
                }
            }
            Value::Object(o) => {
                let enabled = o.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                if enabled {
                    let threshold = match o.get("threshold") {
                        Some(v) => unit_f64(v, &format!("{label}.luma_key.threshold"), 0.1)?,
                        None => 0.1,
                    };
                    let tolerance = match o.get("tolerance") {
                        Some(v) => unit_f64(v, &format!("{label}.luma_key.tolerance"), 0.1)?,
                        None => 0.1,
                    };
                    let softness = match o.get("softness") {
                        Some(v) => unit_f64(v, &format!("{label}.luma_key.softness"), 0.0)?,
                        None => 0.0,
                    };
                    luma = Some(LumaKey { threshold, tolerance, softness });
                }
            }
            _ => return Err(format!("{label}.luma_key must be a boolean, string or object")),
        }
    }
    if let Some(v) = l.get("preserve_alpha").or_else(|| l.get("alpha")) {
        preserve_alpha = v.as_bool().ok_or_else(|| format!("{label}.preserve_alpha must be a boolean"))?;
    }
    if chroma.is_none() && luma.is_none() && !preserve_alpha {
        Ok(None)
    } else {
        Ok(Some(LayerKeying { chroma, luma, preserve_alpha }))
    }
}

/// Parse a keying configuration object (top-level `chroma_key` / `luma_key` /
/// `preserve_alpha`, the short aliases `chroma` / `luma` / `alpha`, or a nested
/// `keying` object) into an optional [`LayerKeying`]. Disabled keys parse as
/// `None`; an all-disabled configuration returns `Ok(None)`.
pub fn parse_keying_config(obj: &Map<String, Value>) -> Result<Option<LayerKeying>, String> {
    let source = match obj.get("keying") {
        Some(Value::Object(inner)) => inner,
        Some(Value::Null) => return Ok(None),
        Some(_) => return Err("'keying' must be an object".into()),
        None => obj,
    };
    let mut l = Map::new();
    l.insert("path".into(), Value::String("keying".into()));
    for (k, v) in source {
        l.insert(k.clone(), v.clone());
    }
    if !l.contains_key("chroma_key") && !l.contains_key("key_color") {
        if let Some(v) = l.remove("chroma") {
            l.insert("chroma_key".into(), v);
        }
    }
    if !l.contains_key("luma_key") {
        if let Some(v) = l.remove("luma") {
            l.insert("luma_key".into(), v);
        }
    }
    if !l.contains_key("preserve_alpha") {
        if let Some(v) = l.remove("alpha") {
            l.insert("preserve_alpha".into(), v);
        }
    }
    parse_layer_keying(&l, "keying")
}

impl LayerInput {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "path": self.path,
            "x": self.x,
            "y": self.y,
            "width": self.width,
            "height": self.height,
        });
        if let Some(k) = &self.keying {
            if let Some(obj) = v.as_object_mut() {
                if let Some(c) = &k.chroma {
                    obj.insert("chroma_key".into(), json!(true));
                    obj.insert("key_color".into(), json!(c.color));
                    obj.insert("key_similarity".into(), json!(c.similarity));
                    obj.insert("key_blend".into(), json!(c.blend));
                    obj.insert("key_despill".into(), json!(c.despill));
                }
                if let Some(l) = &k.luma {
                    obj.insert("luma_key".into(), json!({
                        "threshold": l.threshold, "tolerance": l.tolerance, "softness": l.softness
                    }));
                }
                if k.preserve_alpha {
                    obj.insert("preserve_alpha".into(), json!(true));
                }
                let mut keying = Map::new();
                keying.insert(
                    "chroma".into(),
                    match &k.chroma {
                        Some(c) => json!({
                            "color": c.color, "similarity": c.similarity,
                            "blend": c.blend, "despill": c.despill
                        }),
                        None => Value::Null,
                    },
                );
                keying.insert(
                    "luma".into(),
                    match &k.luma {
                        Some(l) => json!({
                            "threshold": l.threshold, "tolerance": l.tolerance, "softness": l.softness
                        }),
                        None => Value::Null,
                    },
                );
                keying.insert("preserveAlpha".into(), json!(k.preserve_alpha));
                obj.insert("keying".into(), Value::Object(keying));
            }
        }
        v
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
            keying: parse_layer_keying(l, &format!("inputs[{i}]"))?,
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
    /// Replace the keying configuration of an existing program layer.
    pub fn set_layer_keying(&mut self, index: usize, keying: Option<LayerKeying>) -> Result<(), String> {
        match self.inputs.get_mut(index) {
            Some(input) => {
                input.keying = keying;
                Ok(())
            }
            None => Err(format!(
                "layer index {index} out of range ({} program layer(s) configured)",
                self.inputs.len()
            )),
        }
    }

    /// Append a program layer (used when the keying panel creates a new layer).
    pub fn push_layer(&mut self, input: LayerInput) -> usize {
        self.inputs.push(input);
        self.inputs.len() - 1
    }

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

/// Filter-chain fragment applied to one layer's `[N:v]` input (before scale /
/// setpts in the compositor). Shared by the program renderer and the
/// authoritative keyed preview frame endpoint so both use the same chain.
pub fn layer_keying_filter_suffix(keying: Option<&LayerKeying>) -> String {
    let Some(k) = keying else {
        return "format=yuv420p".to_string();
    };
    let mut chain = String::new();
    if let Some(c) = &k.chroma {
        chain.push_str(&format!(
            "format=rgba,colorkey={}:{}:{}",
            c.color, c.similarity, c.blend
        ));
        if c.despill {
            let low = c.color.to_ascii_lowercase();
            let dtype = if low == "blue" || low == "0x0000FF" { "blue" } else { "green" };
            chain.push_str(&format!(",despill=type={dtype}"));
        }
        if let Some(l) = &k.luma {
            chain.push_str(&format!(
                ",format=yuva420p,lumakey={}:{}:{}",
                l.threshold, l.tolerance, l.softness
            ));
        } else {
            chain.push_str(",format=yuva420p");
        }
    } else if let Some(l) = &k.luma {
        chain.push_str(&format!(
            "format=yuva420p,lumakey={}:{}:{}",
            l.threshold, l.tolerance, l.softness
        ));
    } else if k.preserve_alpha {
        chain.push_str("format=yuva420p");
    } else {
        chain.push_str("format=yuv420p");
    }
    chain
}

/// Render the first (or `time_secs`-seeked) frame of `path` through the same
/// keying filter chain used by the program compositor and return PNG bytes
/// (RGBA, keyed-out pixels transparent). Width is capped by the caller.
pub fn render_keyed_frame_png(
    path: &str,
    keying: Option<&LayerKeying>,
    width: u32,
    time_secs: Option<f64>,
) -> Result<Vec<u8>, String> {
    if !Path::new(path).is_file() {
        return Err(format!("layer input not found: {path}"));
    }
    if !(16..=1920).contains(&width) {
        return Err("width must be 16..=1920".into());
    }
    let mut cmd = Command::new(ffmpeg());
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if let Some(t) = time_secs {
        if !t.is_finite() || t < 0.0 || t > 86_400.0 {
            return Err("time must be between 0 and 86400 seconds".into());
        }
        if t > 0.0 {
            cmd.arg("-ss").arg(format!("{t:.3}"));
        }
    }
    cmd.arg("-i").arg(path);
    let suffix = layer_keying_filter_suffix(keying);
    cmd.arg("-vf").arg(format!("{suffix},scale={width}:-2,format=rgba"));
    cmd.args(["-frames:v", "1", "-an", "-f", "image2pipe", "-vcodec", "png", "-"]);
    crate::hwaccel::apply_low_priority(&mut cmd, crate::hwaccel::low_priority_default());
    let output = cmd.output().map_err(|e| format!("run ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    if output.stdout.is_empty() {
        return Err("ffmpeg produced an empty keyed frame".into());
    }
    Ok(output.stdout)
}

/// Render one keyed preview frame as JPEG for the multipart MJPEG stream,
/// using the same keying chain as the compositor, scaled/letterboxed into a
/// `width` x `height` black canvas (transparent keyed pixels become black).
pub fn render_keyed_frame_jpeg(
    path: &str,
    keying: Option<&LayerKeying>,
    width: u32,
    height: u32,
    time_secs: Option<f64>,
) -> Result<Vec<u8>, String> {
    if !Path::new(path).is_file() {
        return Err(format!("layer input not found: {path}"));
    }
    if !(16..=1920).contains(&width) || !(16..=1920).contains(&height) {
        return Err("width/height must be 16..=1920".into());
    }
    let mut cmd = Command::new(ffmpeg());
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if let Some(t) = time_secs {
        if !t.is_finite() || t < 0.0 || t > 86_400.0 {
            return Err("time must be between 0 and 86400 seconds".into());
        }
        if t > 0.0 {
            cmd.arg("-ss").arg(format!("{t:.3}"));
        }
    }
    cmd.arg("-i").arg(path);
    let suffix = layer_keying_filter_suffix(keying);
    let filter = format!(
        "[0:v]{suffix},scale={width}:{height}:force_original_aspect_ratio=decrease[fg];color=c=black:s={width}x{height}:r=25[bg];[bg][fg]overlay=x=(W-w)/2:y=(H-h)/2:shortest=1:format=auto,format=yuvj420p"
    );
    cmd.arg("-filter_complex").arg(filter);
    cmd.args(["-frames:v", "1", "-an", "-f", "image2pipe", "-vcodec", "mjpeg", "-q:v", "5", "-"]);
    crate::hwaccel::apply_low_priority(&mut cmd, crate::hwaccel::low_priority_default());
    let output = cmd.output().map_err(|e| format!("run ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    if output.stdout.is_empty() {
        return Err("ffmpeg produced an empty keyed JPEG frame".into());
    }
    Ok(output.stdout)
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
            let mut chain = format!("[{idx}:v]");
            chain.push_str(&layer_keying_filter_suffix(input.keying.as_ref()));
            if let (Some(w), Some(h)) = (input.width, input.height) {
                chain.push_str(&format!(",scale={w}:{h}"));
            }
            chain.push_str(&format!(",setpts=PTS-STARTPTS[{label}]"));
            filter.push(';');
            filter.push_str(&chain);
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
            LayerInput { path: red.display().to_string(), x: 0, y: 0, width: Some(160), height: Some(90), keying: None },
            LayerInput { path: blue.display().to_string(), x: 100, y: 50, width: Some(100), height: Some(100), keying: None },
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
        assert!(render_composite(320, 180, 1.0, 25, &[LayerInput { path: tmp.join("missing.png").display().to_string(), x: 0, y: 0, width: None, height: None, keying: None }], &out).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn chroma_luma_and_alpha_keying_parse_and_render() {
        let tmp = std::env::temp_dir().join(format!("os-program-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let key_png = tmp.join("green_redbox.png");
        let status = Command::new(ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x00FF00:s=160x90"])
            .args(["-vf", "drawbox=x=40:y=20:w=40:h=40:color=red:t=fill", "-frames:v", "1"])
            .arg(&key_png)
            .status()
            .expect("ffmpeg available");
        assert!(status.success());
        let parsed = parse_layer_inputs(&json!([{
            "path": key_png.display().to_string(),
            "x": 0, "y": 0,
            "chroma_key": {"color": "green", "similarity": 0.35, "blend": 0.1, "despill": true}
        }]))
        .unwrap();
        assert_eq!(parsed.len(), 1);
        let keying = parsed[0].keying.as_ref().expect("keying parsed");
        let chroma = keying.chroma.as_ref().expect("chroma parsed");
        assert_eq!(chroma.color, "green");
        assert!((chroma.similarity - 0.35).abs() < 1e-9);
        assert!(chroma.despill);
        // Luma + alpha parse validation.
        let parsed2 = parse_layer_inputs(&json!([{
            "path": key_png.display().to_string(),
            "luma_key": {"threshold": 0.2, "tolerance": 0.15, "softness": 0.05},
            "preserve_alpha": true
        }]))
        .unwrap();
        let k2 = parsed2[0].keying.as_ref().unwrap();
        assert!(k2.luma.is_some() && k2.preserve_alpha);
        assert!(parse_layer_inputs(&json!([{"path": key_png.display().to_string(), "chroma_key": {"color": "bad color!"}}])).is_err());
        assert!(parse_layer_inputs(&json!([{"path": key_png.display().to_string(), "key_color": "#00FF00", "key_similarity": 2.0}])).is_err());

        let out = tmp.join("keyed.mp4");
        let report = render_composite(320, 180, 0.8, 25, &parsed, &out).expect("keyed composite");
        assert_eq!(report["ok"], true);
        let raw = Command::new(ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-ss", "0.2", "-i"])
            .arg(&out)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output()
            .unwrap();
        assert!(raw.status.success());
        let px = |x: usize, y: usize| -> (u8, u8, u8) {
            let o = (y * 320 + x) * 3;
            (raw.stdout[o], raw.stdout[o + 1], raw.stdout[o + 2])
        };
        let bg = px(10, 10);
        assert!(bg.0 < 40 && bg.1 < 40 && bg.2 < 40, "green screen should be keyed out to black, got {bg:?}");
        let box_px = px(60, 40);
        assert!(box_px.0 > 140 && box_px.1 < 120, "red box should remain visible, got {box_px:?}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn keying_config_parse_and_flattened_roundtrip() {
        let parsed = parse_keying_config(
            json!({
                "chroma_key": {"color": "#00FF00", "similarity": 0.32, "blend": 0.12, "despill": false},
                "luma_key": {"threshold": 0.2, "tolerance": 0.15, "softness": 0.05},
                "preserve_alpha": true
            })
            .as_object()
            .unwrap(),
        )
        .unwrap()
        .expect("keying parsed");
        let c = parsed.chroma.as_ref().unwrap();
        assert_eq!(c.color, "0x00FF00");
        assert!((c.similarity - 0.32).abs() < 1e-9);
        assert!((c.blend - 0.12).abs() < 1e-9);
        assert!(!c.despill);
        let l = parsed.luma.as_ref().unwrap();
        assert!((l.threshold - 0.2).abs() < 1e-9);
        assert!((l.tolerance - 0.15).abs() < 1e-9);
        assert!((l.softness - 0.05).abs() < 1e-9);
        assert!(parsed.preserve_alpha);

        // Nested `keying` object and short aliases.
        let parsed2 = parse_keying_config(
            json!({"keying": {"chroma": {"color": "blue", "similarity": 0.4}, "alpha": true}})
                .as_object()
                .unwrap(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(parsed2.chroma.as_ref().unwrap().color, "blue");
        assert!(parsed2.preserve_alpha);
        assert!(parsed2.luma.is_none());

        // All-disabled returns None.
        assert!(parse_keying_config(
            json!({"chroma_key": false, "luma_key": false, "preserve_alpha": false})
                .as_object()
                .unwrap()
        )
        .unwrap()
        .is_none());

        // Flattened serialized form round-trips the key color and tuning.
        let input = LayerInput {
            path: "a.png".into(),
            x: 1,
            y: 2,
            width: Some(64),
            height: Some(36),
            keying: Some(parsed.clone()),
        };
        let flat = input.to_json();
        assert_eq!(flat["key_color"], json!("0x00FF00"));
        assert_eq!(flat["keying"]["chroma"]["color"], json!("0x00FF00"));
        let reparsed = parse_layer_inputs(&Value::Array(vec![flat])).unwrap();
        assert_eq!(reparsed.len(), 1);
        assert_eq!(reparsed[0].keying, Some(parsed));

        // Validation.
        for bad in [
            json!({"chroma_key": {"color": "bad color!"}}),
            json!({"chroma_key": {"similarity": 2.0}}),
            json!({"chroma_key": "green", "key_similarity": 2.0}),
            json!({"chroma_key": "green", "key_color": 7}),
            json!({"luma_key": {"threshold": -0.5}}),
            json!({"preserve_alpha": "yes"}),
            json!({"keying": []}),
        ] {
            assert!(parse_keying_config(bad.as_object().unwrap()).is_err(), "should reject {bad}");
        }
    }
}
