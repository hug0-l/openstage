//! Output / session state model (WC-M-20, WC-M-23, WC-M-24):
//! broadcast (network), record-to-disk, archive, ISO record, snapshots and the
//! multistream single-active-destination rule.
//!
//! All methods are deterministic: no clocks are read here. Recording history
//! takes explicit `time_ms` values from the caller.
use serde_json::{json, Map, Value};

/// One record-to-disk run. `stopped_ms` is `None` while the recording is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    /// Configured record-to-disk location captured when the run started.
    pub path: Option<String>,
    pub started_ms: u64,
    pub stopped_ms: Option<u64>,
}

impl Recording {
    pub fn is_active(&self) -> bool { self.stopped_ms.is_none() }

    pub fn duration_ms(&self) -> Option<u64> {
        self.stopped_ms.map(|end| end.saturating_sub(self.started_ms))
    }
}

/// Streaming protocols recognized for output destinations.
pub const STREAM_PROTOCOLS: [&str; 12] = [
    "rtmp", "rtmps", "srt", "rist", "hls", "dash", "rtsp", "udp", "rtp", "mpegts", "tcp", "webrtc",
];

/// One registered destination, keeping the user-entered stream target and
/// stream key separate from the composed destination URL, plus per-destination
/// output metadata (display name, encoding preset snapshot, audio routing,
/// bitrate, location, stream delay, captions, multistream flag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestinationEntry {
    pub destination: String,
    pub target: String,
    pub stream_key: String,
    pub protocol: String,
    /// User-entered display name (empty = fall back to `destination`).
    pub name: String,
    pub encoding_preset: String,
    pub encoding_preset_name: String,
    pub output_format: String,
    pub preset_width: u32,
    pub preset_height: u32,
    pub preset_fps: u32,
    pub audio_track: String,
    pub audio_track_map: String,
    pub bitrate_kbps: u32,
    pub location: String,
    pub stream_delay_ms: u32,
    pub captions_cea608: bool,
    pub add_to_multistream: bool,
    /// Optional encoder selection fields honored by the live publisher.
    pub encode_prefer: String,
    pub encode_encoder: Option<String>,
    pub encode_device: Option<String>,
    pub encode_force_gpu: bool,
    pub encode_threads: Option<u32>,
    pub encode_filter_threads: Option<u32>,
    pub encode_low_priority: Option<bool>,
    /// Set when a referenced custom preset was deleted from the catalog.
    pub preset_missing: bool,
}

impl DestinationEntry {
    /// New destination with default metadata (built-in default preset,
    /// program audio mix, automatic track map, no delay, no captions).
    pub fn new(destination: &str, target: &str, stream_key: &str, protocol: &str) -> Self {
        let p = crate::encoder_catalog::default_preset();
        Self {
            destination: destination.to_string(),
            target: target.to_string(),
            stream_key: stream_key.to_string(),
            protocol: protocol.to_string(),
            name: String::new(),
            encoding_preset: p.id.clone(),
            encoding_preset_name: p.name.clone(),
            output_format: p.format.clone(),
            preset_width: p.width,
            preset_height: p.height,
            preset_fps: p.fps,
            audio_track: "mix".to_string(),
            audio_track_map: "auto".to_string(),
            bitrate_kbps: p.bitrate_kbps,
            location: String::new(),
            stream_delay_ms: 0,
            captions_cea608: false,
            add_to_multistream: true,
            encode_prefer: "cpu".to_string(),
            encode_encoder: None,
            encode_device: None,
            encode_force_gpu: false,
            encode_threads: None,
            encode_filter_threads: None,
            encode_low_priority: None,
            preset_missing: false,
        }
    }

    /// Display name: custom name when set, otherwise the composed destination.
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() { &self.destination } else { &self.name }
    }

    /// Snapshot fields resolved against built-in presets when the snapshot name
    /// is empty (e.g. a destination created directly from a preset id).
    fn resolved_snapshot(&self) -> (String, String, u32, u32, u32) {
        if !self.encoding_preset_name.is_empty() {
            return (
                self.encoding_preset_name.clone(),
                if self.output_format.is_empty() { "mp4".to_string() } else { self.output_format.clone() },
                self.preset_width,
                self.preset_height,
                self.preset_fps,
            );
        }
        if let Some(p) = crate::encoder_catalog::builtin_by_id(&self.encoding_preset) {
            return (p.name, p.format, p.width, p.height, p.fps);
        }
        (
            self.encoding_preset.clone(),
            if self.output_format.is_empty() { "mp4".to_string() } else { self.output_format.clone() },
            self.preset_width,
            self.preset_height,
            self.preset_fps,
        )
    }

    pub fn estimated_memory_mb(&self) -> u32 {
        crate::encoder_catalog::estimate_memory_mb(
            self.preset_width,
            self.preset_height,
            self.preset_fps,
            self.bitrate_kbps,
        )
    }

    /// Deterministic warning/help rows derived from the destination metadata.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.preset_missing {
            out.push(format!(
                "Encoding preset '{}' is no longer in the catalog; choose another preset.",
                self.encoding_preset
            ));
        }
        if self.stream_delay_ms >= 1000 {
            out.push(format!(
                "Stream delay of {} ms adds latency to this destination.",
                self.stream_delay_ms
            ));
        }
        if self.stream_delay_ms > 30_000 {
            out.push("Stream delay above 30000 ms is unusual; verify the destination accepts it.".into());
        }
        if self.bitrate_kbps > 50_000 {
            out.push("Bitrate above 50000 kbps may exceed uplink capacity.".into());
        }
        if (self.protocol == "rtmp" || self.protocol == "rtmps")
            && self.stream_key.is_empty()
            && !self.target.contains("streamkey")
            && !self.target.contains("key=")
        {
            out.push(format!("No separate stream key is set for this {} destination.", self.protocol.to_uppercase()));
        }
        if self.captions_cea608 {
            out.push("CEA-608/708 captions will be embedded in the output video.".into());
        }
        if self.estimated_memory_mb() > 1024 {
            out.push(format!("Estimated memory usage is high ({} MB).", self.estimated_memory_mb()));
        }
        if self.protocol == "custom" {
            out.push("Protocol is not recognized; the target URL is used as entered.".into());
        }
        out
    }

    pub fn apply_options(&mut self, o: &DestinationOptions) {
        if let Some(v) = &o.name {
            self.name = v.clone();
        }
        if let Some(v) = &o.encoding_preset {
            self.encoding_preset = v.clone();
            self.preset_missing = false;
            match (o.preset_name.as_ref(), crate::encoder_catalog::builtin_by_id(v)) {
                (Some(_), _) => {}
                (None, Some(p)) => {
                    self.encoding_preset_name = p.name.clone();
                    self.output_format = p.format.clone();
                    self.preset_width = p.width;
                    self.preset_height = p.height;
                    self.preset_fps = p.fps;
                }
                (None, None) => {
                    self.encoding_preset_name.clear();
                    self.output_format.clear();
                    self.preset_width = 0;
                    self.preset_height = 0;
                    self.preset_fps = 0;
                }
            }
        }
        if let Some(v) = &o.preset_name {
            self.encoding_preset_name = v.clone();
            self.preset_missing = false;
        }
        if let Some(v) = &o.output_format {
            self.output_format = v.clone();
        }
        if let Some(v) = o.preset_width {
            self.preset_width = v;
        }
        if let Some(v) = o.preset_height {
            self.preset_height = v;
        }
        if let Some(v) = o.preset_fps {
            self.preset_fps = v;
        }
        if let Some(v) = &o.audio_track {
            self.audio_track = v.clone();
        }
        if let Some(v) = &o.audio_track_map {
            self.audio_track_map = v.clone();
        }
        if let Some(v) = o.bitrate_kbps {
            self.bitrate_kbps = v;
        }
        if let Some(v) = &o.location {
            self.location = v.clone();
        }
        if let Some(v) = o.stream_delay_ms {
            self.stream_delay_ms = v;
        }
        if let Some(v) = o.captions_cea608 {
            self.captions_cea608 = v;
        }
        if let Some(v) = o.add_to_multistream {
            self.add_to_multistream = v;
        }
        if let Some(v) = &o.encode_prefer {
            self.encode_prefer = v.clone();
        }
        if let Some(v) = &o.encode_encoder {
            self.encode_encoder = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = &o.encode_device {
            self.encode_device = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = o.encode_force_gpu {
            self.encode_force_gpu = v;
        }
        if let Some(v) = o.encode_threads {
            self.encode_threads = Some(v);
        }
        if let Some(v) = o.encode_filter_threads {
            self.encode_filter_threads = Some(v);
        }
        if let Some(v) = o.encode_low_priority {
            self.encode_low_priority = Some(v);
        }
    }

    pub fn to_json(&self) -> Value {
        let (preset_name, format, width, height, fps) = self.resolved_snapshot();
        json!({
            "destination": self.destination,
            "target": self.target,
            "streamKey": self.stream_key,
            "protocol": self.protocol,
            "hasStreamKey": !self.stream_key.is_empty(),
            "name": self.name,
            "displayName": self.display_name(),
            "encodingPreset": self.encoding_preset,
            "encodingPresetName": preset_name,
            "outputFormat": format,
            "audioTrack": self.audio_track,
            "audioTrackMap": self.audio_track_map,
            "bitrateKbps": self.bitrate_kbps,
            "location": self.location,
            "streamDelayMs": self.stream_delay_ms,
            "captionsCea608": self.captions_cea608,
            "addToMultistream": self.add_to_multistream,
            "encodePrefer": self.encode_prefer,
            "encodeEncoder": self.encode_encoder,
            "encodeDevice": self.encode_device,
            "encodeForceGpu": self.encode_force_gpu,
            "encodeThreads": self.encode_threads,
            "encodeFilterThreads": self.encode_filter_threads,
            "encodeLowPriority": self.encode_low_priority,
            "estimatedMemoryMb": self.estimated_memory_mb(),
            "presetWidth": width,
            "presetHeight": height,
            "presetFps": fps,
            "presetMissing": self.preset_missing,
            "warnings": self.warnings(),
        })
    }
}

/// Normalize an audio track selection: `mix` (program mix), `none`, or
/// `track:N` for N in 1..=8. Empty means the program mix.
pub fn normalize_audio_track(raw: &str) -> Result<String, String> {
    let t = raw.trim().to_ascii_lowercase();
    if t.is_empty() || matches!(t.as_str(), "mix" | "program" | "master" | "mixdown") {
        return Ok("mix".into());
    }
    if matches!(t.as_str(), "none" | "off" | "mute") {
        return Ok("none".into());
    }
    let num = t
        .strip_prefix("track")
        .map(str::trim)
        .and_then(|r| {
            let body = r
                .strip_prefix(':')
                .or_else(|| r.strip_prefix('-'))
                .or(Some(r))?;
            body.trim().parse::<u32>().ok()
        });
    match num {
        Some(n) if (1..=8).contains(&n) => Ok(format!("track:{n}")),
        _ => Err(format!(
            "'audio_track' must be mix, none, or track:1..track:8 (got '{raw}')"
        )),
    }
}

/// Normalize an audio track map: `auto` (or empty) or comma-separated
/// `source:destination` pairs (0..=16), e.g. `1:0,2:1`.
pub fn normalize_audio_track_map(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        return Ok("auto".into());
    }
    if t.len() > 128 {
        return Err("'audio_track_map' is too long".into());
    }
    let mut parts_out = Vec::new();
    for part in t.split(',') {
        let p = part.trim();
        let Some((a, b)) = p.split_once(':') else {
            return Err("'audio_track_map' entries must look like '1:0,2:1' or 'auto'".into());
        };
        let parse = |s: &str, label: &str| -> Result<u32, String> {
            let n = s
                .trim()
                .parse::<u32>()
                .map_err(|_| format!("'audio_track_map' {label} must be an integer 0..=16"))?;
            if n > 16 {
                return Err(format!("'audio_track_map' {label} must be 0..=16"));
            }
            Ok(n)
        };
        let a = parse(a, "source")?;
        let b = parse(b, "destination")?;
        parts_out.push(format!("{a}:{b}"));
    }
    Ok(parts_out.join(","))
}

/// Optional per-destination metadata patch parsed from action requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DestinationOptions {
    pub name: Option<String>,
    pub encoding_preset: Option<String>,
    pub preset_name: Option<String>,
    pub output_format: Option<String>,
    pub preset_width: Option<u32>,
    pub preset_height: Option<u32>,
    pub preset_fps: Option<u32>,
    pub audio_track: Option<String>,
    pub audio_track_map: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub location: Option<String>,
    pub stream_delay_ms: Option<u32>,
    pub captions_cea608: Option<bool>,
    pub add_to_multistream: Option<bool>,
    pub encode_prefer: Option<String>,
    pub encode_encoder: Option<String>,
    pub encode_device: Option<String>,
    pub encode_force_gpu: Option<bool>,
    pub encode_threads: Option<u32>,
    pub encode_filter_threads: Option<u32>,
    pub encode_low_priority: Option<bool>,
}

fn opt_field<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| obj.get(*k)).filter(|v| !v.is_null())
}

fn opt_text(obj: &Map<String, Value>, keys: &[&str], field: &str, max: usize, allow_empty: bool) -> Result<Option<String>, String> {
    let Some(v) = opt_field(obj, keys) else { return Ok(None) };
    let s = v.as_str().ok_or_else(|| format!("'{field}' must be a string"))?;
    let t = s.trim();
    if t.chars().any(|c| c.is_control()) {
        return Err(format!("'{field}' must not contain control characters"));
    }
    if t.chars().count() > max {
        return Err(format!("'{field}' must be at most {max} characters"));
    }
    if !allow_empty && t.is_empty() {
        return Err(format!("'{field}' must not be empty"));
    }
    Ok(Some(t.to_string()))
}

fn opt_uint(obj: &Map<String, Value>, keys: &[&str], field: &str, min: u32, max: u32) -> Result<Option<u32>, String> {
    let Some(v) = opt_field(obj, keys) else { return Ok(None) };
    let n = match v {
        Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| f.is_finite() && f.fract() == 0.0 && *f >= 0.0).map(|f| f as u64)),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
    .ok_or_else(|| format!("'{field}' must be an integer"))?;
    if n < min as u64 || n > max as u64 {
        return Err(format!("'{field}' must be between {min} and {max}"));
    }
    Ok(Some(n as u32))
}

fn opt_bool(obj: &Map<String, Value>, keys: &[&str], field: &str) -> Result<Option<bool>, String> {
    let Some(v) = opt_field(obj, keys) else { return Ok(None) };
    v.as_bool().map(Some).ok_or_else(|| format!("'{field}' must be a boolean"))
}

impl DestinationOptions {
    /// Parse destination metadata fields from an action body. Unknown fields
    /// (e.g. `action`, `target`, `stream_key`, `protocol`) are ignored.
    pub fn parse(obj: &Map<String, Value>) -> Result<Self, String> {
        let mut o = DestinationOptions::default();
        o.name = opt_text(obj, &["name", "destination_name", "destinationName", "display_name", "displayName"], "name", 120, true)?;
        o.encoding_preset = match opt_text(
            obj,
            &["encoding_preset", "encodingPreset", "preset", "preset_id", "presetId"],
            "encoding_preset",
            80,
            false,
        )? {
            Some(v) => {
                if !v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
                    return Err("'encoding_preset' may only contain letters, digits, '-', '_' and '.'".into());
                }
                Some(v)
            }
            None => None,
        };
        o.preset_name = opt_text(
            obj,
            &["preset_name", "encoding_preset_name", "encodingPresetName"],
            "encoding_preset_name",
            80,
            false,
        )?;
        o.output_format = match opt_text(obj, &["output_format", "outputFormat", "format"], "output_format", 32, false)? {
            Some(v) => {
                let low = v.to_ascii_lowercase();
                if !matches!(low.as_str(), "flv" | "ts" | "mp4" | "mov" | "mkv" | "webm" | "m4a") {
                    return Err("'output_format' must be one of flv, ts, mp4, mov, mkv, webm".into());
                }
                Some(low)
            }
            None => None,
        };
        o.preset_width = opt_uint(obj, &["preset_width", "presetWidth"], "preset_width", 0, 7680)?;
        o.preset_height = opt_uint(obj, &["preset_height", "presetHeight"], "preset_height", 0, 4320)?;
        o.preset_fps = opt_uint(obj, &["preset_fps", "presetFps"], "preset_fps", 0, 120)?;
        o.audio_track = match opt_text(
            obj,
            &["audio_track", "audioTrack", "audio_track_selection", "audioTrackSelection"],
            "audio_track",
            32,
            true,
        )? {
            Some(v) => Some(normalize_audio_track(&v)?),
            None => None,
        };
        o.audio_track_map = match opt_text(
            obj,
            &["audio_track_map", "audioTrackMap", "audio_map", "audioMap", "track_map", "trackMap"],
            "audio_track_map",
            128,
            true,
        )? {
            Some(v) => Some(normalize_audio_track_map(&v)?),
            None => None,
        };
        o.bitrate_kbps = opt_uint(
            obj,
            &["bitrate_kbps", "bitrateKbps", "bitrate", "video_bitrate_kbps"],
            "bitrate_kbps",
            64,
            200_000,
        )?;
        o.location = opt_text(obj, &["location", "output_location", "outputLocation"], "location", 512, true)?;
        o.stream_delay_ms = opt_uint(
            obj,
            &["stream_delay_ms", "streamDelayMs", "delay_ms", "delayMs", "stream_delay", "streamDelay"],
            "stream_delay_ms",
            0,
            600_000,
        )?;
        o.captions_cea608 = opt_bool(
            obj,
            &["captions_cea608", "captionsCea608", "captions", "cea608", "captions_enabled"],
            "captions_cea608",
        )?;
        o.add_to_multistream = opt_bool(
            obj,
            &["add_to_multistream", "addToMultistream", "multistream"],
            "add_to_multistream",
        )?;
        o.encode_prefer = match opt_text(
            obj,
            &["prefer", "encode_prefer", "encodePrefer"],
            "prefer",
            80,
            true,
        )? {
            Some(raw) if raw.is_empty() => Some("auto".to_string()),
            Some(raw) => {
                let mut tokens: Vec<String> = Vec::new();
                for part in raw.split(',') {
                    let t = part.trim().to_ascii_lowercase();
                    if t.is_empty() {
                        continue;
                    }
                    if !matches!(
                        t.as_str(),
                        "auto" | "nvidia" | "amd" | "intel" | "microsoft" | "vaapi" | "cpu"
                    ) {
                        return Err("'prefer' must be auto, nvidia, amd, intel, microsoft, vaapi or cpu (comma-separated order allowed)".into());
                    }
                    if !tokens.contains(&t) {
                        tokens.push(t);
                    }
                }
                if tokens.is_empty() {
                    return Err("'prefer' must not be empty".into());
                }
                Some(tokens.join(","))
            }
            None => None,
        };
        o.encode_encoder = match opt_text(
            obj,
            &["encoder", "encode_encoder", "encodeEncoder"],
            "encoder",
            64,
            true,
        )? {
            Some(raw) if !raw.is_empty() => {
                if !raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                    return Err("'encoder' contains invalid characters".into());
                }
                Some(raw)
            }
            Some(_) => Some(String::new()),
            None => None,
        };
        o.encode_device = match opt_field(obj, &["device", "gpu", "encode_device", "encodeDevice", "encodeGpu"]) {
            None => None,
            Some(Value::String(s)) => {
                let t = s.trim();
                if t.is_empty() {
                    Some(String::new())
                } else if t.len() <= 32
                    && t.chars().all(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '/' | '\\')
                    })
                {
                    Some(t.to_string())
                } else {
                    return Err("'device' contains invalid characters".into());
                }
            }
            Some(Value::Number(n)) => Some(n.to_string()),
            Some(_) => return Err("'device' must be a string or integer".into()),
        };
        o.encode_force_gpu = opt_bool(
            obj,
            &["force_gpu", "encode_force_gpu", "encodeForceGpu"],
            "force_gpu",
        )?;
        o.encode_threads = opt_uint(
            obj,
            &["threads", "encode_threads", "encodeThreads"],
            "threads",
            1,
            256,
        )?;
        o.encode_filter_threads = opt_uint(
            obj,
            &["filter_threads", "encode_filter_threads", "encodeFilterThreads"],
            "filter_threads",
            1,
            256,
        )?;
        o.encode_low_priority = opt_bool(
            obj,
            &["low_priority", "encode_low_priority", "encodeLowPriority"],
            "low_priority",
        )?;
        Ok(o)
    }

    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.encoding_preset.is_none()
            && self.preset_name.is_none()
            && self.output_format.is_none()
            && self.preset_width.is_none()
            && self.preset_height.is_none()
            && self.preset_fps.is_none()
            && self.audio_track.is_none()
            && self.audio_track_map.is_none()
            && self.bitrate_kbps.is_none()
            && self.location.is_none()
            && self.stream_delay_ms.is_none()
            && self.captions_cea608.is_none()
            && self.add_to_multistream.is_none()
            && self.encode_prefer.is_none()
            && self.encode_encoder.is_none()
            && self.encode_device.is_none()
            && self.encode_force_gpu.is_none()
            && self.encode_threads.is_none()
            && self.encode_filter_threads.is_none()
            && self.encode_low_priority.is_none()
    }
}

/// Parse a protocol name or alias. Returns the canonical lowercase name.
pub fn parse_protocol_name(name: &str) -> Result<&'static str, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "rtmp" => Ok("rtmp"),
        "rtmps" => Ok("rtmps"),
        "srt" => Ok("srt"),
        "rist" => Ok("rist"),
        "hls" => Ok("hls"),
        "dash" => Ok("dash"),
        "rtsp" | "rtsps" => Ok("rtsp"),
        "udp" => Ok("udp"),
        "rtp" => Ok("rtp"),
        "mpegts" | "mpeg-ts" | "ts" => Ok("mpegts"),
        "tcp" => Ok("tcp"),
        "webrtc" | "whip" | "whep" => Ok("webrtc"),
        other => Err(format!(
            "unsupported protocol '{other}' (supported: {})",
            STREAM_PROTOCOLS.join(", ")
        )),
    }
}

/// Infer the streaming protocol from the target URL scheme/path. Local paths
/// ending in `.m3u8` are recognized as local HLS outputs.
pub fn detect_protocol(target: &str) -> Option<&'static str> {
    let trimmed = target.trim();
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let Some((scheme, rest)) = lower.split_once("://") else {
        // Local HLS manifest target (no URL scheme).
        if lower.len() > ".m3u8".len() && lower.ends_with(".m3u8") {
            return Some("hls");
        }
        return None;
    };
    if rest.trim().is_empty() {
        return None;
    }
    match scheme {
        "rtmp" => Some("rtmp"),
        "rtmps" => Some("rtmps"),
        "srt" => Some("srt"),
        "rist" => Some("rist"),
        "rtsp" | "rtsps" => Some("rtsp"),
        "udp" => Some("udp"),
        "rtp" => Some("rtp"),
        "tcp" => Some("tcp"),
        "webrtc" | "whip" | "whep" => Some("webrtc"),
        "http" | "https" => {
            let path = rest.split(['?', '#']).next().unwrap_or(rest);
            if path.ends_with(".mpd") {
                Some("dash")
            } else {
                Some("hls")
            }
        }
        _ => None,
    }
}

fn protocol_scheme_compatible(protocol: &str, target: &str) -> bool {
    let lower = target.trim().to_ascii_lowercase();
    match protocol {
        "rtmp" => lower.starts_with("rtmp://"),
        "rtmps" => lower.starts_with("rtmps://"),
        "srt" => lower.starts_with("srt://"),
        "rist" => lower.starts_with("rist://"),
        "hls" | "dash" => lower.starts_with("http://") || lower.starts_with("https://"),
        "rtsp" => lower.starts_with("rtsp://") || lower.starts_with("rtsps://"),
        "udp" => lower.starts_with("udp://"),
        "rtp" => lower.starts_with("rtp://"),
        "mpegts" => lower.starts_with("udp://") || lower.starts_with("tcp://") || lower.starts_with("mpegts://"),
        "tcp" => lower.starts_with("tcp://"),
        "webrtc" => {
            lower.starts_with("webrtc://") || lower.starts_with("whip://") || lower.starts_with("whep://")
        }
        _ => false,
    }
}

fn encode_query_value(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Validate and compose a stream target + separate stream key for `protocol`
/// (auto-detected from the target when `protocol` is `None`).
///
/// * RTMP/RTMPS/HLS/DASH/RTSP: `target + "/" + stream_key` when key is present.
/// * SRT/RIST: appends `?streamid=<key>` (or `&streamid=`), percent-encoded.
/// * UDP/RTP/MPEGTS/TCP/WebRTC: no path key; key must be empty.
pub fn compose_stream_destination(
    target: &str,
    stream_key: &str,
    protocol: Option<&str>,
) -> Result<DestinationEntry, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("stream target is required".into());
    }
    if target.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("stream target must not contain whitespace or control characters".into());
    }
    let key = stream_key.trim();
    // Local HLS target (no URL scheme): `.m3u8` manifest path or directory
    // with explicit protocol `hls`. A separate stream key is not supported.
    if !target.contains("://") {
        let requested = match protocol.map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) if p.eq_ignore_ascii_case("auto") => None,
            Some(p) => Some(parse_protocol_name(p)?),
            None => None,
        };
        let inferred = detect_protocol(target);
        let proto = match requested {
            Some("hls") => "hls",
            Some(other) => {
                return Err(format!(
                    "protocol '{other}' is not compatible with local target '{target}'"
                ))
            }
            None => match inferred {
                Some("hls") => "hls",
                _ => {
                    return Err(
                        "stream target must include a scheme (rtmp://, rtmps://, srt://, rist://, http(s)://, rtsp://, udp://, rtp://, tcp://, webrtc://) or be a local .m3u8 HLS path"
                            .into(),
                    )
                }
            },
        };
        let _ = proto;
        if !key.is_empty() {
            return Err(
                "stream key is not supported for a local HLS target; include it in the path if needed"
                    .into(),
            );
        }
        return Ok(DestinationEntry::new(target, target, "", "hls"));
    }
    let inferred = detect_protocol(target).ok_or_else(|| {
        format!(
            "unsupported or invalid stream target scheme (supported: {})",
            STREAM_PROTOCOLS.join(", ")
        )
    })?;
    let proto = match protocol.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) if p.eq_ignore_ascii_case("auto") => inferred,
        Some(p) => {
            let parsed = parse_protocol_name(p)?;
            if !protocol_scheme_compatible(parsed, target) {
                return Err(format!(
                    "protocol '{parsed}' is not compatible with target scheme '{target}'"
                ));
            }
            parsed
        }
        None => inferred,
    };
    if !protocol_scheme_compatible(proto, target) {
        return Err(format!(
            "protocol '{proto}' is not compatible with target scheme '{target}'"
        ));
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("stream key must not contain whitespace or control characters".into());
    }
    let destination = if key.is_empty() {
        target.to_string()
    } else {
        match proto {
            "rtmp" | "rtmps" | "hls" | "dash" | "rtsp" => {
                format!("{}/{}", target.trim_end_matches('/'), key.trim_matches('/'))
            }
            "srt" | "rist" => {
                if target.to_ascii_lowercase().contains("streamid=") {
                    return Err("stream target already contains streamid=; leave stream key empty or remove it from the target".into());
                }
                let sep = if target.contains('?') { '&' } else { '?' };
                format!("{target}{sep}streamid={}", encode_query_value(key))
            }
            _ => {
                return Err(format!(
                    "stream key is not supported for protocol '{proto}'; provide the full target URL and leave stream key empty"
                ));
            }
        }
    };
    Ok(DestinationEntry::new(&destination, target, key, proto))
}

/// Aggregated output/session state. Broadcast and record-to-disk are independent
/// toggles; at most one multistream destination is active at any time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputState {
    pub broadcast: bool,
    pub record_to_disk: bool,
    pub archive: bool,
    pub iso_record: bool,
    pub recording_path: Option<String>,
    pub recordings: Vec<Recording>,
    /// Sidecar marker files written when a record run starts with a configured
    /// `recording_path` (metadata-only recordings: no media pipeline exists).
    pub recording_markers: Vec<String>,
    pub snapshots: Vec<String>,
    pub active_stream_destination: Option<String>,
    pub destinations: Vec<String>,
    /// Structured destination records (target + separate stream key + protocol).
    pub destination_entries: Vec<DestinationEntry>,
}

impl Default for OutputState {
    fn default() -> Self { Self::new() }
}

impl OutputState {
    pub fn new() -> Self {
        Self {
            broadcast: false,
            record_to_disk: false,
            archive: false,
            iso_record: false,
            recording_path: None,
            recordings: Vec::new(),
            recording_markers: Vec::new(),
            snapshots: Vec::new(),
            active_stream_destination: None,
            destinations: Vec::new(),
            destination_entries: Vec::new(),
        }
    }

    /// Register a known stream destination (empty names and duplicates are ignored).
    /// Returns `true` when the destination was added. Uses default metadata.
    pub fn add_destination(&mut self, dest: &str) -> bool {
        self.add_destination_with_options(dest, &DestinationOptions::default())
    }

    /// Register a known stream destination with explicit metadata.
    pub fn add_destination_with_options(&mut self, dest: &str, options: &DestinationOptions) -> bool {
        if dest.is_empty() || self.destinations.iter().any(|d| d == dest) {
            return false;
        }
        self.destinations.push(dest.to_string());
        let protocol = detect_protocol(dest).unwrap_or("custom").to_string();
        let mut entry = DestinationEntry::new(dest, dest, "", &protocol);
        entry.apply_options(options);
        self.destination_entries.push(entry);
        true
    }

    /// Register a destination from a separate stream target and stream key.
    /// Returns the composed destination URL.
    pub fn add_stream_destination(
        &mut self,
        target: &str,
        stream_key: &str,
        protocol: Option<&str>,
    ) -> Result<String, String> {
        self.add_stream_destination_with_options(target, stream_key, protocol, &DestinationOptions::default())
    }

    /// Register a destination from a separate target + key with metadata.
    pub fn add_stream_destination_with_options(
        &mut self,
        target: &str,
        stream_key: &str,
        protocol: Option<&str>,
        options: &DestinationOptions,
    ) -> Result<String, String> {
        let mut entry = compose_stream_destination(target, stream_key, protocol)?;
        if self.destinations.iter().any(|d| d == &entry.destination) {
            return Err(format!(
                "destination '{}' was not added (already registered)",
                entry.destination
            ));
        }
        entry.apply_options(options);
        let dest = entry.destination.clone();
        self.destinations.push(dest.clone());
        self.destination_entries.push(entry);
        Ok(dest)
    }

    /// Structured entry for a registered destination.
    pub fn destination_entry(&self, dest: &str) -> Option<&DestinationEntry> {
        self.destination_entries.iter().find(|e| e.destination == dest)
    }

    /// Update metadata on an existing destination. Returns the updated entry.
    /// Unknown destinations are rejected.
    pub fn update_destination(
        &mut self,
        dest: &str,
        options: &DestinationOptions,
    ) -> Result<DestinationEntry, String> {
        if !self.destinations.iter().any(|d| d == dest) {
            return Err(format!("unknown destination: {dest}"));
        }
        let protocol = detect_protocol(dest).unwrap_or("custom").to_string();
        if let Some(pos) = self.destination_entries.iter().position(|e| e.destination == dest) {
            self.destination_entries[pos].apply_options(options);
            return Ok(self.destination_entries[pos].clone());
        }
        let mut entry = DestinationEntry::new(dest, dest, "", &protocol);
        entry.apply_options(options);
        self.destination_entries.push(entry.clone());
        Ok(entry)
    }

    /// Remove a destination (and its metadata). If it was the active broadcast
    /// destination the broadcast is stopped. Unknown destinations are rejected.
    pub fn remove_destination(&mut self, dest: &str) -> Result<(), String> {
        let Some(pos) = self.destinations.iter().position(|d| d == dest) else {
            return Err(format!("unknown destination: {dest}"));
        };
        self.destinations.remove(pos);
        self.destination_entries.retain(|e| e.destination != dest);
        if self.active_stream_destination.as_deref() == Some(dest) {
            self.stop_broadcast();
        }
        Ok(())
    }

    /// Refresh stored preset snapshot fields for destinations using `preset`.
    pub fn sync_destination_preset(&mut self, preset: &crate::encoder_catalog::CatalogPreset) {
        for entry in self.destination_entries.iter_mut().filter(|e| e.encoding_preset == preset.id) {
            entry.encoding_preset_name = preset.name.clone();
            entry.output_format = preset.format.clone();
            entry.preset_width = preset.width;
            entry.preset_height = preset.height;
            entry.preset_fps = preset.fps;
            entry.preset_missing = false;
        }
    }

    /// Flag destinations referencing a deleted preset.
    pub fn mark_destination_preset_missing(&mut self, preset_id: &str) {
        for entry in self.destination_entries.iter_mut().filter(|e| e.encoding_preset == preset_id) {
            entry.preset_missing = true;
        }
    }

    /// Start network broadcast to `dest`. Unknown destinations are rejected.
    /// If another destination was active it is replaced (single-active rule).
    pub fn start_broadcast(&mut self, dest: &str) -> Result<(), String> {
        if !self.destinations.iter().any(|d| d == dest) {
            return Err(format!("unknown destination: {dest}"));
        }
        self.broadcast = true;
        self.active_stream_destination = Some(dest.to_string());
        Ok(())
    }

    /// Stop network broadcast and clear the active destination. Recording state is untouched.
    pub fn stop_broadcast(&mut self) {
        self.broadcast = false;
        self.active_stream_destination = None;
    }

    /// the original product the active broadcast destination. Rejects unknown destinations and
    /// requires an active broadcast; the previously active destination is replaced.
    pub fn switch_destination(&mut self, dest: &str) -> Result<(), String> {
        if !self.destinations.iter().any(|d| d == dest) {
            return Err(format!("unknown destination: {dest}"));
        }
        if !self.broadcast || self.active_stream_destination.is_none() {
            return Err("broadcast is not active".into());
        }
        self.active_stream_destination = Some(dest.to_string());
        Ok(())
    }

    /// Set (or clear, with an empty string) the record-to-disk location.
    pub fn set_recording_path(&mut self, path: &str) {
        self.recording_path = if path.is_empty() { None } else { Some(path.to_string()) };
    }

    /// Toggle record-to-disk. Starting opens a recording stamped with `time_ms`;
    /// stopping closes the open recording with `time_ms`. Returns the new
    /// `record_to_disk` value. Does not affect broadcast state.
    pub fn toggle_record(&mut self, time_ms: u64) -> bool {
        if self.record_to_disk {
            if let Some(open) = self.recordings.iter_mut().rev().find(|r| r.is_active()) {
                open.stopped_ms = Some(time_ms);
            }
            self.record_to_disk = false;
        } else {
            self.recordings.push(Recording {
                path: self.recording_path.clone(),
                started_ms: time_ms,
                stopped_ms: None,
            });
            self.record_to_disk = true;
        }
        self.record_to_disk
    }

    /// The currently open recording, if record-to-disk is active.
    pub fn active_recording(&self) -> Option<&Recording> {
        self.recordings.iter().rev().find(|r| r.is_active())
    }

    /// Archive-to-disk toggle (`wm_archive_file_path` archive path token).
    pub fn set_archive(&mut self, on: bool) {
        self.archive = on;
    }

    /// Enable ISO (isolated source/shot) recording.
    pub fn add_iso(&mut self) {
        self.iso_record = true;
    }

    /// Explicit ISO record flag setter.
    pub fn set_iso(&mut self, on: bool) {
        self.iso_record = on;
    }

    /// Toggle ISO recording, returning the new value.
    pub fn toggle_iso(&mut self) -> bool {
        self.iso_record = !self.iso_record;
        self.iso_record
    }

    /// `Create Snapshot`: record a PNG still of the live output. Metadata only —
    /// no image bytes are produced. Returns the stored file name (`name.png`).
    pub fn take_snapshot(&mut self, name: &str) -> String {
        let file = Self::snapshot_file_name(name);
        self.snapshots.push(file.clone());
        file
    }

    /// File name for a snapshot (`<name>.png`, `.png` appended unless present).
    pub fn snapshot_file_name(name: &str) -> String {
        if name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".png") {
            name.to_string()
        } else {
            format!("{name}.png")
        }
    }

    /// JSON export of the full output state.
    pub fn to_json(&self) -> Value {
        json!({
            "broadcast": self.broadcast,
            "record_to_disk": self.record_to_disk,
            "archive": self.archive,
            "iso_record": self.iso_record,
            "recording_path": self.recording_path,
            "recordings": self.recordings.iter().map(|r| json!({
                "path": r.path,
                "started_ms": r.started_ms,
                "stopped_ms": r.stopped_ms,
                "active": r.is_active(),
                "duration_ms": r.duration_ms(),
            })).collect::<Vec<_>>(),
            "snapshots": self.snapshots,
            "recording_markers": self.recording_markers,
            "active_stream_destination": self.active_stream_destination,
            "destinations": self.destinations,
            "destinationEntries": self.destination_entries.iter().map(DestinationEntry::to_json).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_dests() -> OutputState {
        let mut s = OutputState::new();
        s.add_destination("rtmp://primary");
        s.add_destination("rtmp://backup");
        s
    }

    #[test]
    fn default_state_is_idle() {
        let s = OutputState::default();
        assert!(!s.broadcast);
        assert!(!s.record_to_disk);
        assert!(!s.archive);
        assert!(!s.iso_record);
        assert_eq!(s.recording_path, None);
        assert!(s.recordings.is_empty());
        assert!(s.snapshots.is_empty());
        assert_eq!(s.active_stream_destination, None);
        assert!(s.destinations.is_empty());
        assert_eq!(s, OutputState::new());
    }

    #[test]
    fn add_destination_rejects_empty_and_duplicates() {
        let mut s = OutputState::new();
        assert!(!s.add_destination(""));
        assert!(s.add_destination("rtmp://a"));
        assert!(!s.add_destination("rtmp://a"));
        assert!(s.add_destination("srt://b"));
        assert_eq!(s.destinations, vec!["rtmp://a", "srt://b"]);
    }

    #[test]
    fn broadcast_start_stop_and_unknown_rejected() {
        let mut s = state_with_dests();
        assert!(s.start_broadcast("rtmp://nope").is_err());
        assert!(!s.broadcast);
        assert_eq!(s.active_stream_destination, None);

        s.start_broadcast("rtmp://primary").unwrap();
        assert!(s.broadcast);
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));

        s.stop_broadcast();
        assert!(!s.broadcast);
        assert_eq!(s.active_stream_destination, None);
    }

    #[test]
    fn only_one_destination_active_at_a_time() {
        let mut s = state_with_dests();
        s.start_broadcast("rtmp://primary").unwrap();
        // switching replaces the active destination
        s.switch_destination("rtmp://backup").unwrap();
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://backup"));
        assert!(s.broadcast);
        // direct start on another known destination also replaces, never stacks
        s.start_broadcast("rtmp://primary").unwrap();
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));
        assert!(s.broadcast);
        // only one active destination can ever be represented
        let active = s.active_stream_destination.iter().filter(|d| s.destinations.contains(d)).count();
        assert_eq!(active, 1);
    }

    #[test]
    fn switch_destination_rejects_unknown_or_inactive() {
        let mut s = state_with_dests();
        assert!(s.switch_destination("rtmp://backup").is_err());
        assert_eq!(s.active_stream_destination, None);

        s.start_broadcast("rtmp://primary").unwrap();
        assert!(s.switch_destination("rtmp://unknown").is_err());
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));
        assert!(s.broadcast);
    }

    #[test]
    fn broadcast_and_record_are_independent() {
        let mut s = state_with_dests();
        s.set_recording_path("C:/rec/out.mov");
        s.start_broadcast("rtmp://primary").unwrap();
        assert!(!s.record_to_disk);

        // start recording while broadcasting; broadcast stays active
        assert!(s.toggle_record(1_000));
        assert!(s.broadcast && s.record_to_disk);
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));

        // stopping broadcast leaves recording running
        s.stop_broadcast();
        assert!(!s.broadcast);
        assert!(s.record_to_disk);
        assert_eq!(s.active_stream_destination, None);
        assert!(s.active_recording().is_some());

        // restart broadcast, stop recording: broadcast stays active
        s.start_broadcast("rtmp://backup").unwrap();
        assert!(!s.toggle_record(2_000));
        assert!(!s.record_to_disk);
        assert!(s.broadcast);
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://backup"));
        assert!(s.active_recording().is_none());

        // record-only operation never sets broadcast
        let mut r = OutputState::new();
        assert!(r.toggle_record(10));
        assert!(!r.broadcast);
        assert_eq!(r.active_stream_destination, None);
        assert!(!r.toggle_record(20));
        assert!(!r.broadcast);
    }

    #[test]
    fn archive_and_iso_are_independent_toggles() {
        let mut s = OutputState::new();
        s.set_archive(true);
        assert!(s.archive);
        assert!(!s.iso_record && !s.broadcast && !s.record_to_disk);
        s.add_iso();
        assert!(s.iso_record);
        s.set_archive(false);
        assert!(!s.archive);
        assert!(s.iso_record);
        s.set_iso(false);
        assert!(!s.iso_record);
        assert!(s.toggle_iso());
        assert!(s.iso_record);
        assert!(!s.toggle_iso());
        assert!(!s.iso_record);
    }

    #[test]
    fn recording_start_stop_pairing_and_history() {
        let mut s = OutputState::new();
        assert_eq!(s.recording_path, None);
        s.set_recording_path("C:/rec/a.mov");

        assert!(s.toggle_record(1_000));
        assert_eq!(s.recordings.len(), 1);
        assert_eq!(
            s.recordings[0],
            Recording { path: Some("C:/rec/a.mov".into()), started_ms: 1_000, stopped_ms: None }
        );
        assert!(s.recordings[0].is_active());
        assert_eq!(s.active_recording(), Some(&s.recordings[0]));

        assert!(!s.toggle_record(3_500));
        assert_eq!(s.recordings[0].stopped_ms, Some(3_500));
        assert_eq!(s.recordings[0].duration_ms(), Some(2_500));
        assert!(!s.recordings[0].is_active());
        assert_eq!(s.active_recording(), None);

        // second run with a different path stays a separate pair
        s.set_recording_path("C:/rec/b.mov");
        assert!(s.toggle_record(5_000));
        assert!(!s.toggle_record(6_250));
        assert_eq!(s.recordings.len(), 2);
        assert_eq!(s.recordings[0].started_ms, 1_000);
        assert_eq!(s.recordings[0].stopped_ms, Some(3_500));
        assert_eq!(
            s.recordings[1],
            Recording { path: Some("C:/rec/b.mov".into()), started_ms: 5_000, stopped_ms: Some(6_250) }
        );
        assert_eq!(s.recordings[1].duration_ms(), Some(1_250));

        // clearing the path yields a recording without a location
        s.set_recording_path("");
        assert_eq!(s.recording_path, None);
        s.toggle_record(7_000);
        assert_eq!(s.active_recording().unwrap().path, None);
        assert!(!s.toggle_record(7_100));
        assert_eq!(s.recordings.len(), 3);
        assert!(s.recordings.iter().all(|r| !r.is_active()));
    }

    #[test]
    fn snapshot_count_and_png_naming() {
        let mut s = OutputState::new();
        assert_eq!(s.take_snapshot("live_001"), "live_001.png");
        assert_eq!(s.take_snapshot("already.png"), "already.png");
        assert_eq!(s.take_snapshot("UPPER.PNG"), "UPPER.PNG");
        assert_eq!(s.take_snapshot("again"), "again.png");
        assert_eq!(s.snapshots.len(), 4);
        assert_eq!(
            s.snapshots,
            vec!["live_001.png", "already.png", "UPPER.PNG", "again.png"]
        );
        // snapshots do not disturb broadcast/record flags
        assert!(!s.broadcast && !s.record_to_disk && !s.archive && !s.iso_record);
    }

    #[test]
    fn json_export_reflects_state() {
        let mut s = state_with_dests();
        s.set_recording_path("C:/rec/a.mov");
        s.start_broadcast("rtmp://backup").unwrap();
        s.toggle_record(100);
        s.take_snapshot("snap");
        s.set_archive(true);
        s.add_iso();
        let v = s.to_json();
        assert_eq!(v["broadcast"], json!(true));
        assert_eq!(v["record_to_disk"], json!(true));
        assert_eq!(v["archive"], json!(true));
        assert_eq!(v["iso_record"], json!(true));
        assert_eq!(v["recording_path"], json!("C:/rec/a.mov"));
        assert_eq!(v["active_stream_destination"], json!("rtmp://backup"));
        assert_eq!(v["destinations"], json!(["rtmp://primary", "rtmp://backup"]));
        assert_eq!(v["snapshots"], json!(["snap.png"]));
        assert_eq!(v["recordings"].as_array().unwrap().len(), 1);
        assert_eq!(v["recordings"][0]["started_ms"], json!(100));
        assert_eq!(v["recordings"][0]["stopped_ms"], Value::Null);
        assert_eq!(v["recordings"][0]["active"], json!(true));
        assert_eq!(v["recordings"][0]["path"], json!("C:/rec/a.mov"));

        s.toggle_record(600);
        s.stop_broadcast();
        let v = s.to_json();
        assert_eq!(v["broadcast"], json!(false));
        assert_eq!(v["record_to_disk"], json!(false));
        assert_eq!(v["active_stream_destination"], Value::Null);
        assert_eq!(v["recordings"][0]["stopped_ms"], json!(600));
        assert_eq!(v["recordings"][0]["active"], json!(false));
        assert_eq!(v["recordings"][0]["duration_ms"], json!(500));
    }

    #[test]
    fn separate_target_and_stream_key_protocols() {
        let e = compose_stream_destination("rtmp://studio:1935/live", "key123", None).unwrap();
        assert_eq!(e.destination, "rtmp://studio:1935/live/key123");
        assert_eq!(e.target, "rtmp://studio:1935/live");
        assert_eq!(e.stream_key, "key123");
        assert_eq!(e.protocol, "rtmp");

        let e = compose_stream_destination("rtmps://studio/live", "abc", Some("rtmps")).unwrap();
        assert_eq!(e.destination, "rtmps://studio/live/abc");
        assert_eq!(e.protocol, "rtmps");

        let e = compose_stream_destination("srt://studio:9000?mode=caller", "stream-1&x", None).unwrap();
        assert_eq!(e.destination, "srt://studio:9000?mode=caller&streamid=stream-1%26x");
        assert_eq!(e.protocol, "srt");
        let e = compose_stream_destination("rist://studio:9000", "r1", None).unwrap();
        assert_eq!(e.destination, "rist://studio:9000?streamid=r1");
        assert_eq!(e.protocol, "rist");

        let e = compose_stream_destination("https://cdn.example/live", "hls-key", None).unwrap();
        assert_eq!(e.destination, "https://cdn.example/live/hls-key");
        assert_eq!(e.protocol, "hls");
        let e = compose_stream_destination("https://cdn.example/live/manifest.mpd", "", None).unwrap();
        assert_eq!(e.protocol, "dash");
        assert_eq!(compose_stream_destination("rtsp://cam/stream", "", None).unwrap().protocol, "rtsp");
        assert_eq!(compose_stream_destination("udp://239.0.0.1:5000", "", None).unwrap().protocol, "udp");
        assert_eq!(compose_stream_destination("rtp://239.0.0.1:5002", "", None).unwrap().protocol, "rtp");
        assert_eq!(compose_stream_destination("tcp://host:9000", "", Some("mpegts")).unwrap().protocol, "mpegts");
        assert_eq!(compose_stream_destination("whip://host/app", "", None).unwrap().protocol, "webrtc");
        assert!(compose_stream_destination("udp://239.0.0.1:5000", "nope", None).is_err());
        assert!(compose_stream_destination("rtmp://studio/live", "a b", None).is_err());
        assert!(compose_stream_destination("rtmp://studio/live", "", Some("srt")).is_err());
        assert!(compose_stream_destination("srt://h:9000?streamid=x", "y", None).is_err());
        assert!(compose_stream_destination("ftp://host/x", "", None).is_err());

        let mut s = OutputState::new();
        let d = s.add_stream_destination("rtmp://studio/live", "secret", None).unwrap();
        assert_eq!(d, "rtmp://studio/live/secret");
        assert_eq!(s.destinations, vec![d.clone()]);
        assert!(s.add_stream_destination("rtmp://studio/live", "secret", None).is_err());
        let entry = s.destination_entry(&d).unwrap();
        assert_eq!(entry.target, "rtmp://studio/live");
        assert_eq!(entry.stream_key, "secret");
        assert_eq!(entry.protocol, "rtmp");
        s.start_broadcast(&d).unwrap();
        assert_eq!(s.active_stream_destination.as_deref(), Some(d.as_str()));
        let v = s.to_json();
        assert_eq!(v["destinationEntries"][0]["target"], json!("rtmp://studio/live"));
        assert_eq!(v["destinationEntries"][0]["streamKey"], json!("secret"));
        assert_eq!(v["destinationEntries"][0]["protocol"], json!("rtmp"));
        assert_eq!(v["destinationEntries"][0]["hasStreamKey"], json!(true));
    }

    #[test]
    fn destination_metadata_options_update_remove_and_preset_sync() {
        let opts = DestinationOptions::parse(
            json!({
                "name": "Main",
                "encoding_preset": "h264-720p30-3000",
                "audio_track": "track 2",
                "audio_track_map": "1:0, 2:1",
                "bitrate_kbps": 3300,
                "location": "D:/out/main",
                "stream_delay_ms": 1200,
                "captions_cea608": true,
                "add_to_multistream": false
            })
            .as_object()
            .unwrap(),
        )
        .unwrap();
        assert_eq!(opts.audio_track.as_deref(), Some("track:2"));
        assert_eq!(opts.audio_track_map.as_deref(), Some("1:0,2:1"));
        assert!(!opts.is_empty());

        let mut s = OutputState::new();
        assert!(s.add_destination_with_options("rtmp://studio/primary", &opts));
        let e = s.destination_entry("rtmp://studio/primary").unwrap();
        assert_eq!(e.name, "Main");
        assert_eq!(e.display_name(), "Main");
        assert_eq!(e.audio_track, "track:2");
        assert_eq!(e.bitrate_kbps, 3300);
        assert_eq!(e.stream_delay_ms, 1200);
        assert!(e.captions_cea608);
        assert!(!e.add_to_multistream);
        assert_eq!(e.encoding_preset, "h264-720p30-3000");
        assert_eq!(e.output_format, "flv");
        assert_eq!(e.preset_width, 1280);
        assert!(e.estimated_memory_mb() > 0);
        let w = e.warnings();
        assert!(w.iter().any(|m| m.contains("Stream delay")));
        assert!(w.iter().any(|m| m.contains("CEA-608/708")));
        let j = e.to_json();
        assert_eq!(j["displayName"], json!("Main"));
        assert_eq!(j["captionsCea608"], json!(true));
        assert_eq!(j["addToMultistream"], json!(false));

        // Update only given fields.
        let patch = DestinationOptions::parse(
            json!({"name": "Renamed", "stream_delay_ms": 0, "captions_cea608": false, "audio_track": "none"})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        let updated = s.update_destination("rtmp://studio/primary", &patch).unwrap();
        assert_eq!(updated.name, "Renamed");
        assert_eq!(updated.stream_delay_ms, 0);
        assert!(!updated.captions_cea608);
        assert_eq!(updated.audio_track, "none");
        assert_eq!(updated.bitrate_kbps, 3300, "unspecified fields unchanged");
        assert!(s.update_destination("rtmp://nope", &patch).is_err());

        // Parse validation.
        let bad = [
            json!({"audio_track": "track:9"}),
            json!({"audio_track_map": "x"}),
            json!({"audio_track_map": "1:99"}),
            json!({"bitrate_kbps": 1}),
            json!({"stream_delay_ms": -1}),
            json!({"captions_cea608": "yes"}),
            json!({"encoding_preset": "bad preset!"}),
            json!({"encoding_preset": ""}),
            json!({"output_format": "avi"}),
            json!({"location": 5}),
            json!({"name": 9}),
        ];
        for b in bad {
            assert!(DestinationOptions::parse(b.as_object().unwrap()).is_err(), "should reject {b}");
        }

        // Preset sync + missing marker.
        let mut p = crate::encoder_catalog::default_preset();
        p.id = "custom-x".into();
        p.name = "Custom X".into();
        p.format = "mkv".into();
        p.width = 1280;
        p.height = 720;
        p.fps = 50;
        let popts = DestinationOptions::parse(
            json!({"encoding_preset": "custom-x", "preset_name": "Custom X", "output_format": "mkv", "preset_width": 1280, "preset_height": 720, "preset_fps": 50})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        assert!(s.add_destination_with_options("rtmp://studio/custom", &popts));
        p.name = "Custom X v2".into();
        s.sync_destination_preset(&p);
        let ce = s.destination_entry("rtmp://studio/custom").unwrap();
        assert_eq!(ce.encoding_preset_name, "Custom X v2");
        assert!(!ce.preset_missing);
        s.mark_destination_preset_missing("custom-x");
        let ce = s.destination_entry("rtmp://studio/custom").unwrap();
        assert!(ce.preset_missing);
        assert!(ce.warnings().iter().any(|m| m.contains("no longer in the catalog")));

        // Remove active destination stops broadcast; unknown remove errors.
        s.start_broadcast("rtmp://studio/primary").unwrap();
        s.remove_destination("rtmp://studio/primary").unwrap();
        assert!(!s.broadcast);
        assert_eq!(s.active_stream_destination, None);
        assert_eq!(s.destinations, vec!["rtmp://studio/custom".to_string()]);
        assert!(s.destination_entry("rtmp://studio/primary").is_none());
        assert!(s.remove_destination("rtmp://studio/primary").is_err());
    }

    #[test]
    fn local_hls_targets_are_recognized_and_composed() {
        assert_eq!(detect_protocol("C:/out/hls/index.m3u8"), Some("hls"));
        assert_eq!(detect_protocol("/var/media/live.m3u8"), Some("hls"));
        assert_eq!(detect_protocol("relative/stream.M3U8"), Some("hls"));
        assert_eq!(detect_protocol("C:/out/hlsdir"), None);
        assert_eq!(detect_protocol("not a path.m3u8"), None);

        let e = compose_stream_destination("C:/out/hls/index.m3u8", "", None).unwrap();
        assert_eq!(e.destination, "C:/out/hls/index.m3u8");
        assert_eq!(e.protocol, "hls");
        let e = compose_stream_destination("C:/out/hlsdir", "", Some("hls")).unwrap();
        assert_eq!(e.destination, "C:/out/hlsdir");
        assert_eq!(e.protocol, "hls");
        assert!(compose_stream_destination("C:/out/hlsdir", "", Some("rtmp")).is_err());
        assert!(compose_stream_destination("C:/out/index.m3u8", "key", None).is_err());
        assert!(compose_stream_destination("C:/out/index.m3u8", "", Some("srt")).is_err());
        // HTTP(S) HLS/DASH composition is unchanged.
        let e = compose_stream_destination("https://cdn.example/live", "hls-key", None).unwrap();
        assert_eq!(e.destination, "https://cdn.example/live/hls-key");
        assert_eq!(e.protocol, "hls");

        let mut s = OutputState::new();
        let d = s.add_stream_destination("C:/out/dir", "", Some("hls")).unwrap();
        assert_eq!(d, "C:/out/dir");
        assert_eq!(s.destination_entry(&d).unwrap().protocol, "hls");
        assert!(s.add_destination("C:/out/legacy.m3u8"));
        assert!(!s.add_destination("C:/out/legacy.m3u8"));
        assert_eq!(s.destination_entry("C:/out/legacy.m3u8").unwrap().protocol, "hls");
    }
}
