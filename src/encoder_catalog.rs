//! Own encoder preset catalog and per-server preset store (select/save/delete).
//!
//! Presets describe output container format, video codec / resolution / frame
//! rate / bitrate and audio codec / bitrate / sample rate / channels.  Built-in
//! presets are read-only; custom presets are created by the user and persisted
//! next to the settings file when a settings path is configured.
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// Built-in default preset identifier used by new destinations.
pub const DEFAULT_PRESET_ID: &str = "h264-1080p30-6000";
/// Environment override for the custom encoder-preset persistence file.
pub const PRESET_PATH_ENV: &str = "OPENSTAGE_ENCODER_PRESETS_PATH";
/// Default persistence file name next to the settings file.
pub const PRESET_FILE_NAME: &str = "encoder-presets.json";

/// Resolve the custom-preset persistence path out of the box:
/// 1. `OPENSTAGE_ENCODER_PRESETS_PATH` when set and non-empty,
/// 2. `encoder-presets.json` next to an explicit settings path,
/// 3. `encoder-presets.json` next to [`crate::settings::default_settings_path`]
///    (which itself honours `OPENSTAGE_SETTINGS_PATH` and the platform data dir).
pub fn default_preset_path(settings_path: Option<&Path>) -> PathBuf {
    if let Some(p) = std::env::var_os(PRESET_PATH_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    if let Some(sp) = settings_path {
        return sp.with_file_name(PRESET_FILE_NAME);
    }
    crate::settings::default_settings_path().with_file_name(PRESET_FILE_NAME)
}

/// Canonical output container formats accepted by presets.
pub const OUTPUT_FORMATS: [&str; 6] = ["flv", "ts", "mp4", "mov", "mkv", "webm"];
/// Canonical video codecs accepted by presets.
pub const VIDEO_CODECS: [&str; 4] = ["h264", "hevc", "av1", "vp9"];
/// Canonical audio codecs accepted by presets.
pub const AUDIO_CODECS: [&str; 5] = ["aac", "opus", "mp3", "pcm", "none"];

/// One encoder preset (built-in or user-saved custom).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogPreset {
    pub id: String,
    pub name: String,
    pub group: String,
    pub format: String,
    pub video_codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub audio_codec: String,
    pub audio_bitrate_kbps: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub builtin: bool,
    pub notes: String,
}

/// Deterministic estimated memory footprint (MB) for an encoder at the given
/// resolution / frame rate / bitrate: a fixed pipeline overhead plus three
/// RGBA frame buffers plus a short bitrate buffer.
pub fn estimate_memory_mb(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> u32 {
    let frames = width as u64 * height as u64 * 4 * 3;
    let (frame_mb, fps_extra) = if width == 0 || height == 0 {
        (0u64, 0u64)
    } else {
        let fps = fps.max(1) as u64;
        (frames / 1_048_576, (frames * fps) / (1_048_576 * 30))
    };
    let bitrate_mb = bitrate_kbps as u64 / 512;
    let total = 96u64 + frame_mb + fps_extra + bitrate_mb;
    total.min(u32::MAX as u64) as u32
}

impl CatalogPreset {
    pub fn estimated_memory_mb(&self) -> u32 {
        let base = estimate_memory_mb(self.width, self.height, self.fps, self.bitrate_kbps);
        if self.audio_codec == "none" || self.audio_codec.is_empty() {
            base
        } else {
            base.saturating_add(8)
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "group": self.group,
            "format": self.format,
            "videoCodec": self.video_codec,
            "width": self.width,
            "height": self.height,
            "fps": self.fps,
            "bitrateKbps": self.bitrate_kbps,
            "audioCodec": self.audio_codec,
            "audioBitrateKbps": self.audio_bitrate_kbps,
            "audioSampleRate": self.audio_sample_rate,
            "audioChannels": self.audio_channels,
            "builtin": self.builtin,
            "notes": self.notes,
            "resolution": format!("{}x{}", self.width, self.height),
            "estimatedMemoryMb": self.estimated_memory_mb(),
        })
    }
}

fn builtin(
    id: &str,
    name: &str,
    group: &str,
    format: &str,
    video_codec: &str,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    audio_codec: &str,
    audio_bitrate_kbps: u32,
    audio_sample_rate: u32,
    audio_channels: u32,
    notes: &str,
) -> CatalogPreset {
    CatalogPreset {
        id: id.to_string(),
        name: name.to_string(),
        group: group.to_string(),
        format: format.to_string(),
        video_codec: video_codec.to_string(),
        width,
        height,
        fps,
        bitrate_kbps,
        audio_codec: audio_codec.to_string(),
        audio_bitrate_kbps,
        audio_sample_rate,
        audio_channels,
        builtin: true,
        notes: notes.to_string(),
    }
}

/// Own built-in preset catalog (clean-room definitions, no external data).
pub fn builtin_presets() -> Vec<CatalogPreset> {
    vec![
        builtin(
            "h264-1080p30-6000", "1080p30 6 Mbps (H.264/AAC)", "Streaming", "flv", "h264",
            1920, 1080, 30, 6000, "aac", 128, 48000, 2,
            "Balanced live streaming preset for 1080p30.",
        ),
        builtin(
            "h264-1080p30-4500", "1080p30 4.5 Mbps (H.264/AAC)", "Streaming", "flv", "h264",
            1920, 1080, 30, 4500, "aac", 128, 48000, 2,
            "Lower-bitrate 1080p30 streaming preset for limited uplinks.",
        ),
        builtin(
            "h264-720p30-3000", "720p30 3 Mbps (H.264/AAC)", "Streaming", "flv", "h264",
            1280, 720, 30, 3000, "aac", 128, 48000, 2,
            "Standard 720p30 streaming preset.",
        ),
        builtin(
            "h264-720p60-4500", "720p60 4.5 Mbps (H.264/AAC)", "Streaming", "flv", "h264",
            1280, 720, 60, 4500, "aac", 160, 48000, 2,
            "Smooth-motion 720p60 streaming preset.",
        ),
        builtin(
            "h264-480p30-1500", "480p30 1.5 Mbps (H.264/AAC)", "Streaming", "flv", "h264",
            854, 480, 30, 1500, "aac", 96, 48000, 2,
            "Low-bandwidth 480p30 streaming preset.",
        ),
        builtin(
            "h264-1080p30-8000", "1080p30 8 Mbps transport stream", "Streaming", "ts", "h264",
            1920, 1080, 30, 8000, "aac", 192, 48000, 2,
            "MPEG-TS preset for transport-stream protocols.",
        ),
        builtin(
            "lowlatency-720p30-2500", "Low latency 720p30 2.5 Mbps", "Low latency", "ts", "h264",
            1280, 720, 30, 2500, "aac", 128, 48000, 2,
            "Reduced buffering preset for low-latency transports.",
        ),
        builtin(
            "recording-1080p30-12000", "Recording 1080p30 12 Mbps", "Recording", "mp4", "h264",
            1920, 1080, 30, 12000, "aac", 192, 48000, 2,
            "High-quality 1080p30 recording preset.",
        ),
        builtin(
            "recording-1080p60-18000", "Recording 1080p60 18 Mbps", "Recording", "mp4", "h264",
            1920, 1080, 60, 18000, "aac", 192, 48000, 2,
            "High-frame-rate 1080p60 recording preset.",
        ),
        builtin(
            "recording-2160p30-30000", "Recording 2160p30 30 Mbps (HEVC)", "Recording", "mp4", "hevc",
            3840, 2160, 30, 30000, "aac", 256, 48000, 2,
            "Ultra-high-definition recording preset.",
        ),
        builtin(
            "archive-1080p30-10000", "Archive 1080p30 10 Mbps (MKV)", "Archive", "mkv", "h264",
            1920, 1080, 30, 10000, "aac", 192, 48000, 2,
            "Long-term archive preset in a flexible container.",
        ),
        builtin(
            "webrtc-720p30-2500", "WebRTC 720p30 2.5 Mbps (VP9/Opus)", "WebRTC", "webm", "vp9",
            1280, 720, 30, 2500, "opus", 96, 48000, 2,
            "Browser-friendly preset for real-time transports.",
        ),
        builtin(
            "webrtc-1080p30-4500", "WebRTC 1080p30 4.5 Mbps (VP9/Opus)", "WebRTC", "webm", "vp9",
            1920, 1080, 30, 4500, "opus", 128, 48000, 2,
            "Higher-quality preset for real-time transports.",
        ),
    ]
}

/// Look up one of the built-in presets by identifier.
pub fn builtin_by_id(id: &str) -> Option<CatalogPreset> {
    builtin_presets().into_iter().find(|p| p.id == id)
}

/// The default built-in preset used when a destination does not specify one.
pub fn default_preset() -> CatalogPreset {
    builtin_by_id(DEFAULT_PRESET_ID).expect("default built-in preset exists")
}

fn clean_text(value: &Value, field: &str, max: usize) -> Result<String, String> {
    let s = value.as_str().ok_or_else(|| format!("'{field}' must be a string"))?;
    let t = s.trim();
    if t.chars().any(|c| c.is_control()) {
        return Err(format!("'{field}' must not contain control characters"));
    }
    if t.chars().count() > max {
        return Err(format!("'{field}' must be at most {max} characters"));
    }
    Ok(t.to_string())
}

fn optional_field<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| obj.get(*k)).filter(|v| !v.is_null())
}

fn parse_u32_field(value: &Value, field: &str, min: u32, max: u32) -> Result<u32, String> {
    let n = match value {
        Value::Number(n) => n.as_u64().ok_or_else(|| format!("'{field}' must be an integer"))?,
        Value::String(s) => s
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("'{field}' must be an integer"))?,
        _ => return Err(format!("'{field}' must be an integer")),
    };
    if n < min as u64 || n > max as u64 {
        return Err(format!("'{field}' must be between {min} and {max}"));
    }
    Ok(n as u32)
}

fn parse_codec(value: &Value, field: &str, allowed: &[&str]) -> Result<String, String> {
    let raw = value.as_str().ok_or_else(|| format!("'{field}' must be a string"))?;
    let low = raw.trim().to_ascii_lowercase();
    if allowed.contains(&low.as_str()) {
        Ok(low)
    } else {
        Err(format!("'{field}' must be one of {}", allowed.join(", ")))
    }
}

/// Per-server encoder preset store: built-ins plus user-saved custom presets
/// and the currently selected preset identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncoderPresetStore {
    custom: Vec<CatalogPreset>,
    selected: String,
    next_id: u32,
}

impl Default for EncoderPresetStore {
    fn default() -> Self {
        Self::new()
    }
}

impl EncoderPresetStore {
    pub fn new() -> Self {
        Self {
            custom: Vec::new(),
            selected: DEFAULT_PRESET_ID.to_string(),
            next_id: 1,
        }
    }

    /// Restore a persisted store (lenient: invalid custom entries are skipped,
    /// unknown selected ids fall back to the default preset).
    pub fn from_json(value: &Value) -> Self {
        let mut store = Self::new();
        if let Some(sel) = value.get("selected").and_then(Value::as_str) {
            if store.contains(sel) {
                store.selected = sel.to_string();
            }
        }
        if let Some(items) = value.get("custom").and_then(Value::as_array) {
            for item in items {
                let Some(obj) = item.as_object() else { continue };
                let mut loaded = CatalogPreset {
                    id: String::new(),
                    name: String::new(),
                    group: "Custom".into(),
                    format: "mp4".into(),
                    video_codec: "h264".into(),
                    width: 1920,
                    height: 1080,
                    fps: 30,
                    bitrate_kbps: 4500,
                    audio_codec: "aac".into(),
                    audio_bitrate_kbps: 128,
                    audio_sample_rate: 48000,
                    audio_channels: 2,
                    builtin: false,
                    notes: String::new(),
                };
                let (Some(id), Some(name)) = (
                    obj.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()),
                    obj.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()),
                ) else {
                    continue;
                };
                if builtin_by_id(id).is_some() || store.custom.iter().any(|p| p.id == id) {
                    continue;
                }
                loaded.id = id.to_string();
                loaded.name = name.to_string();
                if let Some(g) = obj.get("group").and_then(Value::as_str) {
                    if !g.trim().is_empty() {
                        loaded.group = g.trim().to_string();
                    }
                }
                let apply = |field: &str, target: &mut String| {
                    if let Some(s) = obj.get(field).and_then(Value::as_str) {
                        if allowed_or_safe(s) {
                            *target = s.trim().to_ascii_lowercase();
                        }
                    }
                };
                apply("format", &mut loaded.format);
                apply("videoCodec", &mut loaded.video_codec);
                apply("audioCodec", &mut loaded.audio_codec);
                if let Some(s) = obj.get("notes").and_then(Value::as_str) {
                    loaded.notes = s.chars().take(200).collect();
                }
                let num = |field: &str, slot: &mut u32| {
                    if let Some(n) = obj.get(field).and_then(Value::as_u64) {
                        if n <= u32::MAX as u64 {
                            *slot = n as u32;
                        }
                    }
                };
                num("width", &mut loaded.width);
                num("height", &mut loaded.height);
                num("fps", &mut loaded.fps);
                num("bitrateKbps", &mut loaded.bitrate_kbps);
                num("audioBitrateKbps", &mut loaded.audio_bitrate_kbps);
                num("audioSampleRate", &mut loaded.audio_sample_rate);
                num("audioChannels", &mut loaded.audio_channels);
                store.custom.push(loaded);
                if let Some(n) = id.strip_prefix("custom-").and_then(|s| s.parse::<u32>().ok()) {
                    store.next_id = store.next_id.max(n + 1);
                }
            }
        }
        if let Some(sel) = value.get("selected").and_then(Value::as_str) {
            if store.contains(sel) {
                store.selected = sel.to_string();
            }
        }
        store
    }

    pub fn to_persist_json(&self) -> Value {
        json!({
            "version": 1,
            "selected": self.selected,
            "custom": self.custom.iter().map(CatalogPreset::to_json).collect::<Vec<_>>(),
        })
    }

    pub fn contains(&self, id: &str) -> bool {
        id == DEFAULT_PRESET_ID
            || builtin_by_id(id).is_some()
            || self.custom.iter().any(|p| p.id == id)
    }

    /// All presets: built-ins first, then custom presets in creation order.
    pub fn presets(&self) -> Vec<CatalogPreset> {
        let mut out = builtin_presets();
        out.extend(self.custom.iter().cloned());
        out
    }

    pub fn find(&self, id: &str) -> Option<CatalogPreset> {
        self.presets().into_iter().find(|p| p.id == id)
    }

    pub fn selected(&self) -> &str {
        &self.selected
    }

    pub fn select(&mut self, id: &str) -> Result<CatalogPreset, String> {
        let id = id.trim();
        if id.is_empty() {
            return Err("'id' must not be empty".into());
        }
        match self.find(id) {
            Some(p) => {
                self.selected = p.id.clone();
                Ok(p)
            }
            None => Err(format!("unknown encoder preset '{id}'")),
        }
    }

    /// Create or update a custom preset from a JSON object.
    pub fn save(&mut self, obj: &Map<String, Value>) -> Result<CatalogPreset, String> {
        let requested_id = optional_field(obj, &["id", "preset_id", "presetId"])
            .map(|v| clean_text(v, "id", 80))
            .transpose()?
            .filter(|s| !s.is_empty());
        if let Some(id) = &requested_id {
            if builtin_by_id(id).is_some() {
                return Err(format!(
                    "built-in preset '{id}' cannot be modified; save it under a new name"
                ));
            }
            if !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
                return Err("'id' may only contain letters, digits, '-' and '_'".into());
            }
        }
        let existing = requested_id
            .as_ref()
            .and_then(|id| self.custom.iter().find(|p| &p.id == id).cloned());
        let base = if let Some(e) = existing.clone() {
            e
        } else if let Some(base_id) = optional_field(obj, &["base", "based_on", "base_id", "baseId", "from"]) {
            let raw = base_id.as_str().ok_or_else(|| "'base' must be a string".to_string())?;
            let id = raw.trim();
            if builtin_by_id(id).is_some() || self.custom.iter().any(|p| p.id == id) {
                self.find(id).unwrap_or_else(default_preset)
            } else {
                return Err(format!("unknown base encoder preset '{id}'"));
            }
        } else {
            default_preset()
        };

        let name = match optional_field(obj, &["name", "preset_name", "presetName"]) {
            Some(v) => {
                let n = clean_text(v, "name", 80)?;
                if n.is_empty() {
                    return Err("'name' must not be empty".into());
                }
                n
            }
            None if existing.is_some() => base.name.clone(),
            None => return Err("'name' is required".into()),
        };
        let group = match optional_field(obj, &["group", "preset_group", "presetGroup"]) {
            Some(v) => {
                let g = clean_text(v, "group", 40)?;
                if g.is_empty() { "Custom".to_string() } else { g }
            }
            None if existing.is_some() => base.group.clone(),
            None => "Custom".to_string(),
        };
        let format = match optional_field(obj, &["format", "output_format", "outputFormat", "container"]) {
            Some(v) => parse_codec(v, "format", &OUTPUT_FORMATS)?,
            None if existing.is_some() => base.format.clone(),
            None => base.format.clone(),
        };
        let video_codec = match optional_field(obj, &["video_codec", "videoCodec", "codec"]) {
            Some(v) => parse_codec(v, "video_codec", &VIDEO_CODECS)?,
            None if existing.is_some() => base.video_codec.clone(),
            None => base.video_codec.clone(),
        };
        let width = match optional_field(obj, &["width", "video_width", "videoWidth"]) {
            Some(v) => parse_u32_field(v, "width", 0, 7680)?,
            None if existing.is_some() => base.width,
            None => base.width,
        };
        let height = match optional_field(obj, &["height", "video_height", "videoHeight"]) {
            Some(v) => parse_u32_field(v, "height", 0, 4320)?,
            None if existing.is_some() => base.height,
            None => base.height,
        };
        if (width == 0) != (height == 0) {
            return Err("'width' and 'height' must both be zero or both be positive".into());
        }
        if width > 0 && (width < 16 || height < 16) {
            return Err("'width' and 'height' must be at least 16 when set".into());
        }
        let fps = match optional_field(obj, &["fps", "frame_rate", "frameRate"]) {
            Some(v) => parse_u32_field(v, "fps", 1, 120)?,
            None if existing.is_some() => base.fps,
            None => base.fps,
        };
        let bitrate_kbps = match optional_field(obj, &["bitrate_kbps", "bitrateKbps", "bitrate", "video_bitrate_kbps"]) {
            Some(v) => parse_u32_field(v, "bitrate_kbps", 64, 200_000)?,
            None if existing.is_some() => base.bitrate_kbps,
            None => base.bitrate_kbps,
        };
        let audio_codec = match optional_field(obj, &["audio_codec", "audioCodec"]) {
            Some(v) => parse_codec(v, "audio_codec", &AUDIO_CODECS)?,
            None if existing.is_some() => base.audio_codec.clone(),
            None => base.audio_codec.clone(),
        };
        let audio_bitrate_kbps = match optional_field(obj, &["audio_bitrate_kbps", "audioBitrateKbps", "audio_bitrate"]) {
            Some(v) => parse_u32_field(v, "audio_bitrate_kbps", 0, 1536)?,
            None if existing.is_some() => base.audio_bitrate_kbps,
            None => base.audio_bitrate_kbps,
        };
        if audio_codec != "none" && audio_bitrate_kbps < 32 {
            return Err("'audio_bitrate_kbps' must be between 32 and 1536".into());
        }
        let audio_sample_rate = match optional_field(obj, &["audio_sample_rate", "audioSampleRate", "sample_rate"]) {
            Some(v) => parse_u32_field(v, "audio_sample_rate", 8000, 192_000)?,
            None if existing.is_some() => base.audio_sample_rate,
            None => base.audio_sample_rate,
        };
        let audio_channels = match optional_field(obj, &["audio_channels", "audioChannels", "channels"]) {
            Some(v) => parse_u32_field(v, "audio_channels", 1, 8)?,
            None if existing.is_some() => base.audio_channels,
            None => base.audio_channels,
        };
        let notes = match optional_field(obj, &["notes", "description"]) {
            Some(v) => clean_text(v, "notes", 200)?,
            None if existing.is_some() => base.notes.clone(),
            None => String::new(),
        };

        let id = match requested_id {
            Some(id) if existing.is_some() => id,
            Some(id) => {
                // A caller-specified new id must also be free.
                if self.custom.iter().any(|p| p.id == id) {
                    return Err(format!("preset id '{id}' is already in use"));
                }
                id
            }
            None => {
                let candidate = loop {
                    let c = format!("custom-{}", self.next_id);
                    self.next_id = self.next_id.saturating_add(1);
                    if !self.contains(&c) {
                        break c;
                    }
                };
                candidate
            }
        };
        let saved = CatalogPreset {
            id: id.clone(),
            name,
            group,
            format,
            video_codec,
            width,
            height,
            fps,
            bitrate_kbps,
            audio_codec,
            audio_bitrate_kbps,
            audio_sample_rate,
            audio_channels,
            builtin: false,
            notes,
        };
        if let Some(slot) = self.custom.iter_mut().find(|p| p.id == id) {
            *slot = saved.clone();
        } else {
            self.custom.push(saved.clone());
        }
        Ok(saved)
    }

    /// Delete a custom preset. Built-in presets cannot be deleted.
    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        let id = id.trim();
        if id.is_empty() {
            return Err("'id' must not be empty".into());
        }
        if builtin_by_id(id).is_some() {
            return Err(format!("built-in preset '{id}' cannot be deleted"));
        }
        let Some(pos) = self.custom.iter().position(|p| p.id == id) else {
            return Err(format!("unknown encoder preset '{id}'"));
        };
        self.custom.remove(pos);
        if self.selected == id {
            self.selected = DEFAULT_PRESET_ID.to_string();
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        let presets = self.presets();
        let builtin_count = presets.iter().filter(|p| p.builtin).count();
        let custom_count = presets.len() - builtin_count;
        let mut groups: Vec<String> = Vec::new();
        for p in &presets {
            if !groups.contains(&p.group) {
                groups.push(p.group.clone());
            }
        }
        let selected_preset = presets
            .iter()
            .find(|p| p.id == self.selected)
            .cloned()
            .unwrap_or_else(default_preset);
        let preset_json: Vec<Value> = presets.iter().map(CatalogPreset::to_json).collect();
        json!({
            "presets": preset_json.clone(),
            "encoder_presets": preset_json,
            "count": presets.len(),
            "builtinCount": builtin_count,
            "customCount": custom_count,
            "selected": self.selected,
            "selectedPreset": selected_preset.to_json(),
            "groups": groups,
            "formats": OUTPUT_FORMATS,
            "videoCodecs": VIDEO_CODECS,
            "audioCodecs": AUDIO_CODECS,
        })
    }
}

fn allowed_or_safe(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && t.len() <= 32
        && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_is_own_and_consistent() {
        let presets = builtin_presets();
        assert!(presets.len() >= 10);
        let mut ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), presets.len());
        assert!(presets.iter().all(|p| p.builtin));
        assert!(presets.iter().all(|p| OUTPUT_FORMATS.contains(&p.format.as_str())));
        assert!(presets.iter().all(|p| VIDEO_CODECS.contains(&p.video_codec.as_str())));
        assert!(presets.iter().all(|p| AUDIO_CODECS.contains(&p.audio_codec.as_str())));
        let def = default_preset();
        assert_eq!(def.id, DEFAULT_PRESET_ID);
        assert_eq!(def.width, 1920);
        assert_eq!(def.height, 1080);
        assert_eq!(def.bitrate_kbps, 6000);
        let mem_1080 = def.estimated_memory_mb();
        assert!(mem_1080 >= 100 && mem_1080 < 400, "{mem_1080}");
        let mem_4k = builtin_by_id("recording-2160p30-30000").unwrap().estimated_memory_mb();
        assert!(mem_4k > mem_1080);
        assert!(builtin_by_id("nope").is_none());
    }

    #[test]
    fn store_save_select_delete_and_persist_roundtrip() {
        let mut store = EncoderPresetStore::new();
        assert_eq!(store.presets().len(), builtin_presets().len());
        assert_eq!(store.selected(), DEFAULT_PRESET_ID);

        // select built-in
        let sel = store.select("h264-720p30-3000").unwrap();
        assert_eq!(sel.name, "720p30 3 Mbps (H.264/AAC)");
        assert_eq!(store.selected(), "h264-720p30-3000");
        assert!(store.select("missing").is_err());
        assert!(store.select("").is_err());

        // save custom preset based on a built-in
        let saved = store
            .save(
                json!({
                "base": "h264-1080p30-6000",
                "name": "Studio 1080p30 High",
                "group": "Custom",
                "format": "mp4",
                "video_codec": "hevc",
                "width": 1920, "height": 1080, "fps": 30,
                "bitrate_kbps": 9000,
                "audio_codec": "aac", "audio_bitrate_kbps": 192,
                "audio_sample_rate": 48000, "audio_channels": 2,
                "notes": "Own custom preset"
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        assert_eq!(saved.id, "custom-1");
        assert!(!saved.builtin);
        assert_eq!(saved.bitrate_kbps, 9000);
        assert_eq!(store.presets().len(), builtin_presets().len() + 1);
        assert!(store.find("custom-1").is_some());

        // update the custom preset in place
        let updated = store
            .save(json!({"id": "custom-1", "bitrate_kbps": 10000}).as_object().unwrap())
            .unwrap();
        assert_eq!(updated.id, "custom-1");
        assert_eq!(updated.bitrate_kbps, 10000);
        assert_eq!(updated.name, "Studio 1080p30 High");
        assert_eq!(store.presets().len(), builtin_presets().len() + 1);

        // validation errors
        for bad in [
            json!({}),
            json!({"name": ""}),
            json!({"name": "x", "format": "avi"}),
            json!({"name": "x", "video_codec": "mpeg2"}),
            json!({"name": "x", "bitrate_kbps": 1}),
            json!({"name": "x", "fps": 500}),
            json!({"name": "x", "width": 100, "height": 0}),
            json!({"name": "x", "audio_codec": "aac", "audio_bitrate_kbps": 8}),
            json!({"name": "x", "audio_channels": 9}),
            json!({"id": "h264-1080p30-6000", "name": "edit builtin"}),
            json!({"base": "nope", "name": "x"}),
        ] {
            assert!(
                store.save(bad.as_object().unwrap()).is_err(),
                "should reject {bad}"
            );
        }
        assert!(store.delete("h264-1080p30-6000").is_err());
        assert!(store.delete("missing").is_err());

        // persistence round-trip + selected fallback when deleting selected preset
        let persist = store.to_persist_json();
        let mut restored = EncoderPresetStore::from_json(&persist);
        assert_eq!(restored.presets(), store.presets());
        restored.select("custom-1").unwrap();
        restored.delete("custom-1").unwrap();
        assert_eq!(restored.selected(), DEFAULT_PRESET_ID);
        assert_eq!(restored.presets().len(), builtin_presets().len());

        let fallback = EncoderPresetStore::from_json(&json!({"selected": "gone", "custom": []}));
        assert_eq!(fallback.selected(), DEFAULT_PRESET_ID);
    }

    #[test]
    fn persist_path_env_settings_and_default_resolution() {
        std::env::remove_var(PRESET_PATH_ENV);
        let sp = PathBuf::from("C:/data/openstage/settings.json");
        assert_eq!(
            default_preset_path(Some(&sp)),
            PathBuf::from("C:/data/openstage/encoder-presets.json")
        );
        assert_eq!(
            default_preset_path(None),
            crate::settings::default_settings_path().with_file_name(PRESET_FILE_NAME)
        );
        let tmp = std::env::temp_dir().join(format!("openstage-preset-path-{}.json", std::process::id()));
        std::env::set_var(PRESET_PATH_ENV, &tmp);
        assert_eq!(default_preset_path(Some(&sp)), tmp);
        assert_eq!(default_preset_path(None), tmp);
        std::env::remove_var(PRESET_PATH_ENV);
    }
}
