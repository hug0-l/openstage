//! Real outbound live publishing via ffmpeg child processes.
//!
//! Supported publish outputs:
//! * `rtmp` / `rtmps` -> FLV over RTMP(S)
//! * `srt` / `rist` / `mpegts` / `udp` / `rtp` / `tcp` -> MPEG-TS
//! * local `hls` -> `.m3u8` manifest or directory (`index.m3u8` + segments)
//!
//! `rtsp`, `dash` and `webrtc` destinations are rejected with a clear
//! validation error for live publish. Every publisher runs as a child ffmpeg
//! process with PID tracking, status/warnings, a hardware-acceleration
//! capacity permit (`hwaccel::JobPermit`), low-priority process settings and a
//! graceful stdin `q` stop with a bounded wait before a forced kill.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::encoder_catalog::CatalogPreset;
use crate::hwaccel::JobPermit;
use crate::outputs::DestinationEntry;

/// Protocols with a live publish path implemented.
pub const SUPPORTED_PUBLISH_PROTOCOLS: [&str; 9] = [
    "rtmp", "rtmps", "srt", "rist", "mpegts", "udp", "rtp", "tcp", "hls",
];
/// Protocols recognized by the output model but rejected for live publish.
pub const UNSUPPORTED_LIVE_PUBLISH: [&str; 3] = ["rtsp", "dash", "webrtc"];

/// ffmpeg capabilities detected from the configured binary (cached per path).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FfmpegCapabilities {
    pub ffmpeg: String,
    pub encoders: Vec<String>,
    /// ffmpeg exposes the `-a53cc` option for A/53 closed-caption side data.
    pub a53cc: bool,
    /// ffmpeg exposes the `subtitles` filter (libass) for caption burn-in.
    pub subtitles: bool,
}

static CAPABILITY_CACHE: Mutex<Option<FfmpegCapabilities>> = Mutex::new(None);

/// Probe ffmpeg for available encoder names and the `-a53cc` option. Results
/// are cached per ffmpeg binary path. Missing/unusable ffmpeg yields an empty
/// capability set (callers return explicit validation errors).
pub fn probe_ffmpeg_capabilities(bin: &str) -> FfmpegCapabilities {
    if let Ok(guard) = CAPABILITY_CACHE.lock() {
        if let Some(cached) = guard.as_ref() {
            if cached.ffmpeg == bin {
                return cached.clone();
            }
        }
    }
    let mut caps = FfmpegCapabilities {
        ffmpeg: bin.to_string(),
        encoders: Vec::new(),
        a53cc: false,
        subtitles: false,
    };
    if let Ok(out) = Command::new(bin).args(["-hide_banner", "-filters"]).output() {
        if out.status.success() {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            caps.subtitles = text.lines().any(|line| {
                let toks: Vec<&str> = line.split_whitespace().collect();
                toks.len() >= 2 && toks[1] == "subtitles"
            });
        }
    }
    if let Ok(out) = Command::new(bin).args(["-hide_banner", "-encoders"]).output() {
        if out.status.success() {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            for line in text.lines() {
                let toks: Vec<&str> = line.split_whitespace().collect();
                if toks.len() >= 2
                    && toks[0].chars().all(|c| matches!(c, 'V' | 'A' | 'S' | 'F' | 'X' | 'B' | 'D' | '.'))
                    && toks[0].chars().any(|c| matches!(c, 'V' | 'A' | 'S'))
                {
                    caps.encoders.push(toks[1].to_string());
                }
            }
        }
    }
    if let Ok(out) = Command::new(bin).args(["-hide_banner", "-h", "full"]).output() {
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        caps.a53cc = combined.contains("-a53cc");
    }
    caps.encoders.sort();
    caps.encoders.dedup();
    if let Ok(mut guard) = CAPABILITY_CACHE.lock() {
        *guard = Some(caps.clone());
    }
    caps
}

fn pick_video_encoder(codec: &str, available: &[String]) -> Result<String, String> {
    let candidates: &[&str] = match codec {
        "h264" => &["libx264", "libopenh264"],
        "hevc" => &["libx265", "libkvazaar"],
        "vp9" => &["libvpx-vp9"],
        "av1" => &["libsvtav1", "libaom-av1", "librav1e"],
        other => {
            return Err(format!(
                "live publish does not support video codec '{other}' (supported: h264, hevc, vp9, av1)"
            ))
        }
    };
    for c in candidates {
        if available.iter().any(|a| a == c) {
            return Ok((*c).to_string());
        }
    }
    Err(format!(
        "no ffmpeg encoder available for video codec '{codec}' (need one of {})",
        candidates.join(", ")
    ))
}

fn ffmpeg_audio_encoder(codec: &str) -> &'static str {
    match codec {
        "aac" => "aac",
        "opus" => "libopus",
        "mp3" => "libmp3lame",
        "pcm" => "pcm_s16le",
        _ => "aac",
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default)
}

fn ffmpeg_bin() -> String {
    crate::hwaccel::ffmpeg_bin()
}

/// (name, default before env override) -> env override uses positive integer values.
pub fn publish_stop_timeout_ms() -> u64 {
    env_u64("OPENSTAGE_PUBLISH_STOP_MS", 1500)
}

pub fn publish_capacity_wait_ms() -> u64 {
    env_u64("OPENSTAGE_PUBLISH_CAPACITY_WAIT_MS", 1500)
}

fn is_still_image(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp"]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// Complete plan for one live publisher (built and validated before spawning).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishPlan {
    pub destination: String,
    pub protocol: String,
    /// `flv`, `mpegts` or `hls`.
    pub output_format: String,
    /// Final output argument passed to ffmpeg (HLS manifest path for HLS).
    pub output_target: String,
    pub hls_dir: Option<String>,
    /// HLS segment mode: MPEG-TS segments for H.264/HEVC, fMP4 for VP9/AV1.
    pub hls_fmp4: bool,
    pub source: String,
    /// `file`, `image`, `lavfi` or `url`.
    pub input_kind: String,
    pub video_codec: String,
    pub encoder: String,
    /// Selected hardware encoder path (false = software/CPU encoder).
    pub hardware: bool,
    /// `nvidia`/`amd`/`intel`/`microsoft`/`vaapi` for hardware, `cpu` otherwise.
    pub vendor: String,
    /// Encoder-specific args from `hwaccel::EncodeOptions::encoder_args` (e.g. `-gpu`).
    pub encoder_args: Vec<String>,
    pub encode_prefer: String,
    pub force_gpu: bool,
    /// CPU encoder available for an automatic runtime fallback (hardware plans only).
    pub cpu_fallback_encoder: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Canonical audio codec name (`aac`, `opus`, `mp3`, `pcm`, `none`).
    pub audio_codec: String,
    pub audio_bitrate_kbps: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub audio_track: String,
    pub audio_track_map: String,
    /// Source audio stream indices (0-based) in output-track order.
    pub audio_track_sources: Vec<u32>,
    pub stream_delay_ms: u32,
    pub captions_cea608: bool,
    /// `Some("a53cc")` when captions are embedded via ffmpeg A/53 side data;
    /// `Some("burn-in")` when authored caption text/SRT/VTT is burned into video.
    pub captions_mode: Option<String>,
    /// Temporary/generated or user-provided SRT/VTT used for burn-in.
    pub caption_burn_in_file: Option<String>,
    /// `true` when `caption_burn_in_file` is a generated temp file to remove.
    pub caption_temp: bool,
    pub threads: u32,
    pub filter_threads: u32,
    pub low_priority: bool,
    pub warnings: Vec<String>,
}

impl PublishPlan {
    pub fn to_json(&self) -> Value {
        json!({
            "destination": self.destination,
            "protocol": self.protocol,
            "outputFormat": self.output_format,
            "outputTarget": self.output_target,
            "hlsDir": self.hls_dir,
            "hlsFmp4": self.hls_fmp4,
            "source": self.source,
            "inputKind": self.input_kind,
            "videoCodec": self.video_codec,
            "encoder": self.encoder,
            "hardware": self.hardware,
            "vendor": self.vendor,
            "encoderArgs": self.encoder_args,
            "encodePrefer": self.encode_prefer,
            "forceGpu": self.force_gpu,
            "cpuFallbackEncoder": self.cpu_fallback_encoder,
            "width": self.width,
            "height": self.height,
            "fps": self.fps,
            "bitrateKbps": self.bitrate_kbps,
            "audioCodec": self.audio_codec,
            "audioBitrateKbps": self.audio_bitrate_kbps,
            "audioSampleRate": self.audio_sample_rate,
            "audioChannels": self.audio_channels,
            "audioTrack": self.audio_track,
            "audioTrackMap": self.audio_track_map,
            "audioTrackSources": self.audio_track_sources,
            "streamDelayMs": self.stream_delay_ms,
            "captionsCea608": self.captions_cea608,
            "captionsMode": self.captions_mode,
            "captionBurnIn": self.caption_burn_in_file.is_some(),
            "threads": self.threads,
            "filterThreads": self.filter_threads,
            "lowPriority": self.low_priority,
            "warnings": self.warnings,
        })
    }

    /// Derive a CPU fallback plan for an automatic hardware plan (only when
    /// `force_gpu` is false and a CPU encoder is available).
    pub fn cpu_fallback_plan(&self) -> Option<PublishPlan> {
        let cpu = self.cpu_fallback_encoder.as_ref()?;
        let mut p = self.clone();
        p.warnings.push(format!(
            "Hardware encoder '{}' ({} / {}) failed at runtime; falling back to CPU encoder '{}'.",
            self.encoder, self.vendor, self.video_codec, cpu
        ));
        p.encoder = cpu.clone();
        p.hardware = false;
        p.vendor = "cpu".to_string();
        p.force_gpu = false;
        p.encoder_args.clear();
        p.cpu_fallback_encoder = None;
        Some(p)
    }
}

/// Authored caption input supplied on a publish request (plain text/SRT text
/// or a path to an `.srt`/`.vtt` file). When present, captions are burned into
/// the video via the ffmpeg `subtitles` filter; `captions_cea608` remains the
/// separate A/53 side-data pass-through flag.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptionAuthoring {
    pub text: Option<String>,
    pub file: Option<String>,
}

impl CaptionAuthoring {
    pub fn from_request(obj: &Map<String, Value>) -> Result<Self, String> {
        let mut text: Option<String> = None;
        let mut file: Option<String> = None;
        for key in [
            "captions_text",
            "caption_text",
            "captionsText",
            "captionText",
            "subtitle_text",
            "subtitles_text",
            "subtitlesText",
        ] {
            let Some(v) = obj.get(key) else { continue };
            if v.is_null() {
                continue;
            }
            let s = v.as_str().ok_or_else(|| format!("'{key}' must be a string"))?;
            let t = s.trim();
            if t.is_empty() {
                return Err(format!("'{key}' must not be empty"));
            }
            if t.chars().any(|c| c == '\0' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))) {
                return Err(format!("'{key}' contains unsupported control characters"));
            }
            if t.chars().count() > 8000 {
                return Err(format!("'{key}' is too long (max 8000 characters)"));
            }
            text = Some(t.to_string());
            break;
        }
        for key in [
            "captions_file",
            "caption_file",
            "captions_srt",
            "captionsSrt",
            "captions_vtt",
            "captionsVtt",
            "subtitle_file",
            "subtitles_file",
            "captions_srt_file",
            "captions_vtt_file",
        ] {
            let Some(v) = obj.get(key) else { continue };
            if v.is_null() {
                continue;
            }
            let s = v.as_str().ok_or_else(|| format!("'{key}' must be a string"))?;
            let raw = s.trim();
            if raw.is_empty() {
                return Err(format!("'{key}' must not be empty"));
            }
            let p = Path::new(raw);
            if !p.is_file() {
                return Err(format!("caption file not found: {raw}"));
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(ext.as_str(), "srt" | "vtt") {
                return Err("caption file must be .srt or .vtt".into());
            }
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                std::env::current_dir()
                    .map_err(|e| format!("cannot resolve caption file path: {e}"))?
                    .join(p)
            };
            file = Some(abs.to_string_lossy().into_owned());
            break;
        }
        // Optional nested `captions: { text: ... }` / `{ file|srt|vtt: ... }`.
        if text.is_none() && file.is_none() {
            if let Some(Value::Object(nested)) = obj.get("captions") {
                for key in ["text", "caption_text", "captions_text"] {
                    if let Some(v) = nested.get(key) {
                        if v.is_null() {
                            continue;
                        }
                        let s = v.as_str().ok_or_else(|| format!("'captions.{key}' must be a string"))?;
                        let t = s.trim();
                        if t.is_empty() {
                            return Err(format!("'captions.{key}' must not be empty"));
                        }
                        if t.chars().any(|c| c == '\0' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))) {
                            return Err(format!("'captions.{key}' contains unsupported control characters"));
                        }
                        if t.chars().count() > 8000 {
                            return Err(format!("'captions.{key}' is too long (max 8000 characters)"));
                        }
                        text = Some(t.to_string());
                        break;
                    }
                }
                if text.is_none() {
                    for key in ["file", "path", "srt", "vtt", "captions_file"] {
                        if let Some(v) = nested.get(key) {
                            if v.is_null() {
                                continue;
                            }
                            let s = v.as_str().ok_or_else(|| format!("'captions.{key}' must be a string"))?;
                            let raw = s.trim();
                            if raw.is_empty() {
                                return Err(format!("'captions.{key}' must not be empty"));
                            }
                            // Inline SRT/VTT text in `captions.srt`/`captions.vtt` is accepted.
                            if raw.contains("-->") {
                                text = Some(raw.to_string());
                                break;
                            }
                            let p = Path::new(raw);
                            if !p.is_file() {
                                return Err(format!("caption file not found: {raw}"));
                            }
                            let ext = p
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|e| e.to_ascii_lowercase())
                                .unwrap_or_default();
                            if !matches!(ext.as_str(), "srt" | "vtt") {
                                return Err("caption file must be .srt or .vtt".into());
                            }
                            let abs = if p.is_absolute() {
                                p.to_path_buf()
                            } else {
                                std::env::current_dir()
                                    .map_err(|e| format!("cannot resolve caption file path: {e}"))?
                                    .join(p)
                            };
                            file = Some(abs.to_string_lossy().into_owned());
                            break;
                        }
                    }
                }
            }
        }
        if text.is_some() && file.is_some() {
            return Err("provide either caption text or a caption file, not both".into());
        }
        Ok(Self { text, file })
    }

    pub fn is_some(&self) -> bool {
        self.text.is_some() || self.file.is_some()
    }
}

fn write_caption_temp_srt(text: &str) -> Result<String, String> {
    static CAPTION_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = CAPTION_TEMP_COUNTER.fetch_add(1, AtomicOrdering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "openstage_captions_{}_{}.srt",
        std::process::id(),
        n
    ));
    let body = if text.contains("-->") {
        // Caller supplied SRT-like text with timestamps; keep it verbatim.
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        format!("1\r\n00:00:00,000 --> 23:59:59,000\r\n{}\r\n", text)
    };
    std::fs::write(&path, body).map_err(|e| format!("cannot write caption file: {e}"))?;
    Ok(path.to_string_lossy().into_owned())
}

fn escape_subtitles_filter_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut escaped = String::new();
    for ch in normalized.chars() {
        if matches!(ch, ':' | '\'' | ',' | '[' | ']' | ';') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    format!("'{escaped}'")
}

/// Classify a publisher media source: `lavfi:<graph>`, network URL
/// (`rtmp/rtmps/rtsp/srt/http/https/udp/rtp/tcp/rist`) or local file path.
fn classify_source(source: &str) -> Result<(String, String), String> {
    let low_prefix = source.len() >= 6 && source[..6].eq_ignore_ascii_case("lavfi:");
    if low_prefix {
        let graph = source[6..].trim();
        if graph.is_empty() {
            return Err("lavfi source requires a filter graph after 'lavfi:'".into());
        }
        if graph.chars().any(|c| c.is_control()) {
            return Err("lavfi graph must not contain control characters".into());
        }
        return Ok(("lavfi".to_string(), graph.to_string()));
    }
    if source.contains("://") {
        let (scheme, rest) = source.split_once("://").unwrap();
        let scheme_low = scheme.to_ascii_lowercase();
        if !matches!(
            scheme_low.as_str(),
            "rtmp" | "rtmps" | "rtsp" | "srt" | "http" | "https" | "udp" | "rtp" | "tcp" | "rist"
        ) {
            return Err(format!(
                "unsupported publisher input URL scheme '{scheme}' (supported: rtmp, rtmps, rtsp, srt, http, https, udp, rtp, tcp, rist)"
            ));
        }
        if rest.trim().is_empty() {
            return Err("publisher input URL must include a host/path".into());
        }
        if source.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("publisher source URL must not contain whitespace or control characters".into());
        }
        return Ok(("url".to_string(), source.to_string()));
    }
    if !Path::new(source).is_file() {
        return Err(format!("publish source not found or not a file/lavfi/URL: {source}"));
    }
    let kind = if is_still_image(source) { "image" } else { "file" };
    Ok((kind.to_string(), source.to_string()))
}

/// Validate a destination + source and build its publisher plan, probing the
/// configured ffmpeg binary for encoder availability and `-a53cc` support.
pub fn plan_publish(
    entry: &DestinationEntry,
    preset: Option<&CatalogPreset>,
    source: &str,
) -> Result<PublishPlan, String> {
    let opts = crate::hwaccel::EncodeOptions {
        prefer: "cpu".into(),
        ..Default::default()
    };
    plan_publish_with_options(entry, preset, source, &opts)
}

/// Plan with explicit encode options (prefer/encoder/device/force_gpu/threads/
/// low_priority/codec), probing the configured ffmpeg binary.
pub fn plan_publish_with_options(
    entry: &DestinationEntry,
    preset: Option<&CatalogPreset>,
    source: &str,
    encode_opts: &crate::hwaccel::EncodeOptions,
) -> Result<PublishPlan, String> {
    plan_publish_request(entry, preset, source, encode_opts, &CaptionAuthoring::default())
}

/// Plan a publish request with encode options and optional authored captions
/// (caption text or SRT/VTT file burned in via ffmpeg subtitles/libass).
pub fn plan_publish_request(
    entry: &DestinationEntry,
    preset: Option<&CatalogPreset>,
    source: &str,
    encode_opts: &crate::hwaccel::EncodeOptions,
    caption: &CaptionAuthoring,
) -> Result<PublishPlan, String> {
    let bin = ffmpeg_bin();
    let caps = probe_ffmpeg_capabilities(&bin);
    plan_publish_with_capabilities_and_options_and_captions(
        entry, preset, source, &caps, encode_opts, caption,
    )
}

/// Pure planning variant with explicit ffmpeg capabilities (default encode
/// options: `prefer: auto`).
pub fn plan_publish_with_capabilities(
    entry: &DestinationEntry,
    preset: Option<&CatalogPreset>,
    source: &str,
    caps: &FfmpegCapabilities,
) -> Result<PublishPlan, String> {
    plan_publish_with_capabilities_and_options(
        entry,
        preset,
        source,
        caps,
        &crate::hwaccel::EncodeOptions {
            prefer: "cpu".into(),
            ..Default::default()
        },
    )
}

/// Resolve the publisher encoder via the shared hardware-acceleration
/// selection (`hwaccel::resolve_encoder`): honors prefer/encoder/device/
/// force_gpu, falls back to CPU unless forced, and returns hardware/vendor/
/// encoder-specific args plus a CPU fallback encoder when not forced.
fn resolve_publish_encoder(
    codec: &str,
    encode_opts: &crate::hwaccel::EncodeOptions,
    caps: &FfmpegCapabilities,
) -> Result<(String, bool, String, Vec<String>, Option<String>), String> {
    if caps.encoders.is_empty() {
        return Err(format!(
            "ffmpeg encoder probe failed for '{}' (is ffmpeg installed and runnable?)",
            caps.ffmpeg
        ));
    }
    if codec == "vp9" {
        if encode_opts.force_gpu {
            return Err(
                "force_gpu is set but hardware encode is not available for video codec 'vp9' (supported hardware codecs: h264, hevc, av1)"
                    .into(),
            );
        }
        if let Some(enc) = &encode_opts.encoder {
            if enc != "libvpx-vp9" {
                return Err(format!(
                    "encoder '{enc}' does not match video codec 'vp9' (expected libvpx-vp9)"
                ));
            }
        }
        if encode_opts.device.is_some() {
            return Err("device selection is not supported for video codec 'vp9'".into());
        }
        let enc = pick_video_encoder("vp9", &caps.encoders)?;
        return Ok((enc, false, "cpu".into(), Vec::new(), None));
    }
    if !crate::hwaccel::CODECS.contains(&codec) {
        return Err(format!(
            "live publish does not support video codec '{codec}' (supported: h264, hevc, av1, vp9)"
        ));
    }
    let (mut encoder, mut hardware, mut vendor) = crate::hwaccel::resolve_encoder(codec, encode_opts)?;
    if hardware && !caps.encoders.iter().any(|e| e == &encoder) {
        if encode_opts.force_gpu {
            return Err(format!(
                "forced hardware encoder '{encoder}' is not reported by ffmpeg -encoders"
            ));
        }
        encoder = pick_video_encoder(codec, &caps.encoders)?;
        hardware = false;
        vendor = "cpu".into();
    }
    if !hardware && !caps.encoders.iter().any(|e| e == &encoder) {
        encoder = pick_video_encoder(codec, &caps.encoders)?;
    }
    let encoder_args = if hardware {
        encode_opts.encoder_args(&encoder)?
    } else {
        Vec::new()
    };
    let cpu_fallback_encoder = if hardware && !encode_opts.force_gpu {
        pick_video_encoder(codec, &caps.encoders)
            .ok()
            .filter(|c| c != &encoder)
    } else {
        None
    };
    Ok((encoder, hardware, vendor, encoder_args, cpu_fallback_encoder))
}

/// Pure planning variant with explicit ffmpeg capabilities and encode options
/// (no authored captions).
pub fn plan_publish_with_capabilities_and_options(
    entry: &DestinationEntry,
    preset: Option<&CatalogPreset>,
    source: &str,
    caps: &FfmpegCapabilities,
    encode_opts: &crate::hwaccel::EncodeOptions,
) -> Result<PublishPlan, String> {
    plan_publish_with_capabilities_and_options_and_captions(
        entry,
        preset,
        source,
        caps,
        encode_opts,
        &CaptionAuthoring::default(),
    )
}

/// Pure planning variant with ffmpeg capabilities, encode options and authored
/// caption input (used by unit tests and the server).
pub fn plan_publish_with_capabilities_and_options_and_captions(
    entry: &DestinationEntry,
    preset: Option<&CatalogPreset>,
    source: &str,
    caps: &FfmpegCapabilities,
    encode_opts: &crate::hwaccel::EncodeOptions,
    caption: &CaptionAuthoring,
) -> Result<PublishPlan, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("'source' is required for live publish".into());
    }
    if source.chars().any(|c| c.is_control()) && !source.to_ascii_lowercase().starts_with("lavfi:") {
        return Err("publish source must not contain control characters".into());
    }
    let (input_kind, input_spec) = classify_source(source)?;
    let _ = &input_spec;
    let raw_proto = entry.protocol.trim().to_ascii_lowercase();
    let dest = entry.destination.clone();
    let effective_proto = if raw_proto.is_empty() || raw_proto == "custom" {
        if dest.to_ascii_lowercase().ends_with(".m3u8") {
            "hls".to_string()
        } else {
            raw_proto
        }
    } else {
        raw_proto
    };
    if UNSUPPORTED_LIVE_PUBLISH.contains(&effective_proto.as_str()) {
        return Err(format!(
            "live publish is not supported for protocol '{}' (supported: rtmp, rtmps, srt, rist, mpegts, udp, rtp, tcp, local hls)",
            effective_proto
        ));
    }
    if !SUPPORTED_PUBLISH_PROTOCOLS.contains(&effective_proto.as_str()) {
        return Err(format!(
            "live publish is not supported for protocol '{}' (supported: rtmp, rtmps, srt, rist, mpegts, udp, rtp, tcp, local hls)",
            if effective_proto.is_empty() { "custom" } else { effective_proto.as_str() }
        ));
    }

    let output_format: String;
    let output_target: String;
    let mut hls_dir = None;
    match effective_proto.as_str() {
        "rtmp" | "rtmps" => {
            output_format = "flv".to_string();
            output_target = dest.clone();
        }
        "srt" | "rist" | "mpegts" | "udp" | "rtp" | "tcp" => {
            output_format = "mpegts".to_string();
            output_target = if effective_proto == "mpegts" && dest.to_ascii_lowercase().starts_with("mpegts://") {
                // ffmpeg has no `mpegts://` protocol handler; send MPEG-TS over UDP.
                format!("udp://{}", &dest["mpegts://".len()..])
            } else {
                dest.clone()
            };
        }
        "hls" => {
            let target = entry.target.trim();
            let target_trim = if target.is_empty() { dest.trim() } else { target };
            let low = target_trim.to_ascii_lowercase();
            if low.starts_with("http://") || low.starts_with("https://") {
                return Err(
                    "live publish to a remote HLS URL is not supported; use a local .m3u8 path or directory"
                        .into(),
                );
            }
            if target_trim.contains("://") {
                return Err(format!(
                    "local HLS output must be a filesystem path, got '{target_trim}'"
                ));
            }
            if target_trim.is_empty() || target_trim.chars().any(|c| c.is_control()) {
                return Err("local HLS target must be a non-empty path".into());
            }
            if Path::new(target_trim).is_file() && !low.ends_with(".m3u8") {
                return Err(format!(
                    "local HLS output path '{target_trim}' is a file but does not end with .m3u8"
                ));
            }
            let (dir, manifest) = if low.ends_with(".m3u8") {
                let p = Path::new(target_trim);
                let parent = p
                    .parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_else(|| ".".to_string());
                (parent, target_trim.to_string())
            } else {
                let cleaned = target_trim.trim_end_matches(['/', '\\']);
                if cleaned.is_empty() {
                    return Err("local HLS output directory must not be empty".into());
                }
                let sep = if cleaned.contains('\\') && !cleaned.contains('/') { '\\' } else { '/' };
                let manifest = format!("{cleaned}{sep}index.m3u8");
                (cleaned.to_string(), manifest)
            };
            output_format = "hls".to_string();
            output_target = manifest;
            hls_dir = Some(dir);
        }
        _ => unreachable!("supported protocol matched above"),
    }

    let default_fallback = CatalogPreset {
        id: String::new(),
        name: String::new(),
        group: String::new(),
        format: String::new(),
        video_codec: "h264".into(),
        width: entry.preset_width,
        height: entry.preset_height,
        fps: entry.preset_fps.max(1),
        bitrate_kbps: entry.bitrate_kbps.max(64),
        audio_codec: "aac".into(),
        audio_bitrate_kbps: 128,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        builtin: false,
        notes: String::new(),
    };
    let p = preset.unwrap_or(&default_fallback);
    let mut video_codec = p.video_codec.trim().to_ascii_lowercase();
    if let Some(c) = &encode_opts.codec {
        video_codec = c.trim().to_ascii_lowercase();
    }
    if caps.encoders.is_empty() {
        return Err(format!(
            "ffmpeg encoder probe failed for '{}' (is ffmpeg installed and runnable?)",
            caps.ffmpeg
        ));
    }
    // Container / codec compatibility validation before encoder probing.
    match (output_format.as_str(), video_codec.as_str()) {
        ("flv", "h264") => {}
        ("flv", other) => {
            return Err(format!(
                "RTMP/RTMPS (FLV) live publish supports H.264 video only (preset uses '{other}')"
            ))
        }
        ("mpegts", "h264") | ("mpegts", "hevc") | ("mpegts", "vp9") | ("mpegts", "av1") => {}
        ("hls", "h264") | ("hls", "hevc") | ("hls", "vp9") | ("hls", "av1") => {}
        (fmt, other) => {
            return Err(format!(
                "live publish format '{fmt}' does not support video codec '{other}'"
            ))
        }
    }
    let hls_fmp4 = output_format == "hls" && matches!(video_codec.as_str(), "vp9" | "av1");
    let audio_codec_name = {
        let raw = p.audio_codec.trim().to_ascii_lowercase();
        match raw.as_str() {
            "aac" | "opus" | "mp3" | "pcm" | "none" => raw,
            other => return Err(format!("unsupported preset audio codec '{other}'")),
        }
    };
    match output_format.as_str() {
        "flv" => {
            if !matches!(audio_codec_name.as_str(), "aac" | "none") {
                return Err(format!(
                    "RTMP/RTMPS (FLV) live publish supports AAC audio only (preset uses '{audio_codec_name}')"
                ));
            }
        }
        "mpegts" => {
            if !matches!(audio_codec_name.as_str(), "aac" | "mp3" | "opus" | "none") {
                return Err(format!(
                    "MPEG-TS live publish supports AAC, MP3, Opus or no audio (preset uses '{audio_codec_name}')"
                ));
            }
        }
        "hls" if hls_fmp4 => {
            if !matches!(audio_codec_name.as_str(), "aac" | "opus" | "none") {
                return Err(format!(
                    "VP9/AV1 HLS (fMP4) live publish supports AAC, Opus or no audio (preset uses '{audio_codec_name}')"
                ));
            }
        }
        "hls" => {
            if !matches!(audio_codec_name.as_str(), "aac" | "mp3" | "opus" | "none") {
                return Err(format!(
                    "HLS live publish supports AAC, MP3, Opus or no audio (preset uses '{audio_codec_name}')"
                ));
            }
        }
        _ => {}
    }
    let (encoder, hardware, vendor, encoder_args, cpu_fallback_encoder) =
        resolve_publish_encoder(&video_codec, encode_opts, caps)?;

    // Captions:
    // * authored caption text/SRT/VTT -> real burn-in via ffmpeg subtitles
    //   (libass); requires the `subtitles` filter, otherwise explicit error.
    // * `captions_cea608` without authored input -> real A/53 side-data
    //   pass-through via `-a53cc 1`; requires H.264/HEVC + ffmpeg `-a53cc`.
    let mut captions_mode: Option<String> = None;
    let mut caption_burn_in_file: Option<String> = None;
    let mut caption_temp = false;
    if caption.is_some() {
        if !caps.subtitles {
            return Err(format!(
                "ffmpeg '{}' does not expose the subtitles filter (libass) required for caption burn-in from caption text/SRT/VTT; omit caption authoring or use ffmpeg with libass",
                caps.ffmpeg
            ));
        }
        if let Some(file) = &caption.file {
            caption_burn_in_file = Some(file.clone());
        } else if let Some(text) = &caption.text {
            let tmp = write_caption_temp_srt(text)?;
            caption_burn_in_file = Some(tmp);
            caption_temp = true;
        }
        captions_mode = Some("burn-in".to_string());
    } else if entry.captions_cea608 {
        if !matches!(video_codec.as_str(), "h264" | "hevc") {
            return Err(format!(
                "CEA-608/708 caption embedding via A/53 side data requires H.264 or HEVC video (preset uses '{video_codec}')"
            ));
        }
        if !caps.a53cc {
            return Err(format!(
                "ffmpeg '{}' does not expose the -a53cc option required for CEA-608/708 caption embedding; disable captions_cea608 or use ffmpeg with A/53 caption support",
                caps.ffmpeg
            ));
        }
        captions_mode = Some("a53cc".to_string());
    }

    let width = p.width;
    let height = p.height;
    if (width == 0) != (height == 0) || (width > 0 && (width < 16 || height < 16)) {
        return Err("preset width/height must both be positive (>= 16) or both zero".into());
    }
    let fps = p.fps.max(1);
    let bitrate_kbps = if entry.bitrate_kbps > 0 { entry.bitrate_kbps } else { p.bitrate_kbps.max(64) };
    let audio_bitrate_kbps = p.audio_bitrate_kbps.max(32);
    let audio_sample_rate = p.audio_sample_rate.max(8000);
    let audio_channels = p.audio_channels.clamp(1, 8);
    let audio_track = if entry.audio_track.trim().is_empty() {
        "mix".to_string()
    } else {
        entry.audio_track.trim().to_string()
    };
    let audio_track_map = if entry.audio_track_map.trim().is_empty() {
        "auto".to_string()
    } else {
        entry.audio_track_map.trim().to_string()
    };

    // Audio source stream mapping. Explicit `audioTrackMap` pairs
    // `source:destination` (both 0-based) are ordered by destination index;
    // otherwise `audioTrack` `track:N` selects input stream N-1 or mix uses
    // the first audio stream.
    let mut audio_track_sources: Vec<u32> = Vec::new();
    let mut warnings = entry.warnings();
    if audio_codec_name != "none" && audio_track != "none" {
        if !audio_track_map.eq_ignore_ascii_case("auto") {
            let mut pairs: Vec<(u32, u32)> = Vec::new();
            for part in audio_track_map.split(',') {
                let p = part.trim();
                if p.is_empty() {
                    continue;
                }
                let Some((s, d)) = p.split_once(':') else {
                    return Err(format!(
                        "invalid audio_track_map entry '{p}' (expected source:destination)"
                    ));
                };
                let src: u32 = s
                    .trim()
                    .parse()
                    .map_err(|_| format!("invalid audio_track_map source '{s}'"))?;
                let dst: u32 = d
                    .trim()
                    .parse()
                    .map_err(|_| format!("invalid audio_track_map destination '{d}'"))?;
                if src > 16 || dst > 16 {
                    return Err("audio_track_map source/destination indices must be 0..=16".into());
                }
                if pairs.iter().any(|(_, existing)| *existing == dst) {
                    return Err(format!(
                        "audio_track_map destination index {dst} is used more than once"
                    ));
                }
                pairs.push((src, dst));
            }
            if pairs.is_empty() {
                return Err("audio_track_map must contain at least one source:destination pair".into());
            }
            pairs.sort_by_key(|&(_, dst)| dst);
            audio_track_sources = pairs.into_iter().map(|(src, _)| src).collect();
            if audio_track.starts_with("track:") {
                warnings.push(
                    "audio_track_map overrides the single audio_track selection for this publisher."
                        .into(),
                );
            }
        } else if let Some(n) = audio_track.strip_prefix("track:") {
            let t: u32 = n
                .trim()
                .parse()
                .map_err(|_| "invalid audio_track selection (expected track:1..track:8)".to_string())?;
            if t == 0 || t > 8 {
                return Err("audio_track selection must be track:1..track:8".into());
            }
            audio_track_sources.push(t - 1);
        } else {
            audio_track_sources.push(0);
        }
    }

    if let Some(mode) = &captions_mode {
        if mode == "a53cc" {
            warnings.push(
                "CEA-608/708: ffmpeg -a53cc 1 passes A/53 caption side data from the source into the output video."
                    .into(),
            );
        } else if mode == "burn-in" {
            warnings.push(
                "Caption authoring: captions are burned into the video via the ffmpeg subtitles filter (libass), not embedded as CEA-608/708 side data."
                    .into(),
            );
        }
    }
    if entry.stream_delay_ms > 0 {
        warnings.push(format!(
            "Stream delay of {} ms is applied via video tpad and audio adelay filters.",
            entry.stream_delay_ms
        ));
    }
    if output_format == "hls" {
        if let Some(dir) = &hls_dir {
            warnings.push(format!("Local HLS output directory: {dir}"));
        }
    }

    Ok(PublishPlan {
        destination: dest,
        protocol: effective_proto,
        output_format,
        output_target,
        hls_dir,
        hls_fmp4,
        source: source.to_string(),
        input_kind,
        video_codec,
        encoder,
        hardware,
        vendor,
        encoder_args,
        encode_prefer: encode_opts.prefer.clone(),
        force_gpu: encode_opts.force_gpu,
        cpu_fallback_encoder,
        width,
        height,
        fps,
        bitrate_kbps,
        audio_codec: audio_codec_name,
        audio_bitrate_kbps,
        audio_sample_rate,
        audio_channels,
        audio_track,
        audio_track_map,
        audio_track_sources,
        stream_delay_ms: entry.stream_delay_ms,
        captions_cea608: entry.captions_cea608,
        captions_mode,
        caption_burn_in_file,
        caption_temp,
        threads: encode_opts.threads.max(1),
        filter_threads: encode_opts.filter_threads.max(1),
        low_priority: encode_opts.low_priority,
        warnings,
    })
}

/// ffmpeg input arguments for the plan's media source (file, still image,
/// `lavfi:<graph>` or network URL). Local files/images are paced with `-re`
/// and looped (`-stream_loop -1` or `-loop 1`); lavfi graphs are paced and
/// network URLs are read directly.
pub fn publisher_input_args(plan: &PublishPlan) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let push = |a: &mut Vec<String>, s: &str| a.push(s.to_string());
    match plan.input_kind.as_str() {
        "lavfi" => {
            let graph = if plan.source.len() >= 6 && plan.source[..6].eq_ignore_ascii_case("lavfi:") {
                plan.source[6..].trim()
            } else {
                plan.source.trim()
            };
            push(&mut a, "-re");
            push(&mut a, "-f");
            push(&mut a, "lavfi");
            push(&mut a, "-i");
            a.push(graph.to_string());
        }
        "url" => {
            push(&mut a, "-i");
            a.push(plan.source.clone());
        }
        "image" => {
            push(&mut a, "-re");
            push(&mut a, "-loop");
            push(&mut a, "1");
            push(&mut a, "-i");
            a.push(plan.source.clone());
        }
        _ => {
            push(&mut a, "-re");
            push(&mut a, "-stream_loop");
            push(&mut a, "-1");
            push(&mut a, "-i");
            a.push(plan.source.clone());
        }
    }
    a
}

/// Build the ffmpeg argument vector (without the binary) for a plan.
pub fn ffmpeg_args(plan: &PublishPlan) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let push = |a: &mut Vec<String>, s: &str| a.push(s.to_string());
    push(&mut a, "-hide_banner");
    push(&mut a, "-loglevel");
    push(&mut a, "error");
    push(&mut a, "-threads");
    a.push(plan.threads.max(1).to_string());
    push(&mut a, "-filter_threads");
    a.push(plan.filter_threads.max(1).to_string());
    push(&mut a, "-filter_complex_threads");
    a.push(plan.filter_threads.max(1).to_string());
    a.extend(publisher_input_args(plan));
    push(&mut a, "-map");
    push(&mut a, "0:v:0");
    let audio_sources: Vec<u32> = if plan.audio_codec == "none" || plan.audio_track == "none" {
        Vec::new()
    } else {
        plan.audio_track_sources.clone()
    };
    if audio_sources.is_empty() {
        push(&mut a, "-an");
    } else {
        for src in &audio_sources {
            push(&mut a, "-map");
            a.push(format!("0:a:{src}?"));
        }
        push(&mut a, "-c:a");
        push(&mut a, ffmpeg_audio_encoder(&plan.audio_codec));
        push(&mut a, "-b:a");
        a.push(format!("{}k", plan.audio_bitrate_kbps.max(32)));
        push(&mut a, "-ar");
        a.push(plan.audio_sample_rate.max(8000).to_string());
        push(&mut a, "-ac");
        a.push(plan.audio_channels.clamp(1, 8).to_string());
        if plan.stream_delay_ms > 0 {
            let delay_filter = format!("adelay={}:all=1", plan.stream_delay_ms);
            if audio_sources.len() == 1 {
                push(&mut a, "-af");
                a.push(delay_filter);
            } else {
                for idx in 0..audio_sources.len() {
                    push(&mut a, &format!("-filter:a:{idx}"));
                    a.push(delay_filter.clone());
                }
            }
        }
    }
    push(&mut a, "-c:v");
    a.push(plan.encoder.clone());
    for extra in &plan.encoder_args {
        a.push(extra.clone());
    }
    match plan.encoder.as_str() {
        "libx264" | "libx265" => {
            push(&mut a, "-preset");
            push(&mut a, "veryfast");
            push(&mut a, "-tune");
            push(&mut a, "zerolatency");
        }
        "libvpx-vp9" => {
            push(&mut a, "-deadline");
            push(&mut a, "realtime");
            push(&mut a, "-cpu-used");
            push(&mut a, "8");
        }
        "libsvtav1" => {
            push(&mut a, "-preset");
            push(&mut a, "10");
        }
        "libaom-av1" => {
            push(&mut a, "-cpu-used");
            push(&mut a, "8");
            push(&mut a, "-deadline");
            push(&mut a, "realtime");
        }
        _ => {}
    }
    let mut vf: Vec<String> = Vec::new();
    if plan.width > 0 && plan.height > 0 {
        vf.push(format!("scale={}:{}", plan.width, plan.height));
    }
    vf.push("format=yuv420p".to_string());
    if plan.stream_delay_ms > 0 {
        vf.push(format!(
            "tpad=start_duration={:.3}:start_mode=add:color=black",
            plan.stream_delay_ms as f64 / 1000.0
        ));
    }
    if let Some(caption_file) = &plan.caption_burn_in_file {
        vf.push(format!(
            "subtitles={}",
            escape_subtitles_filter_path(caption_file)
        ));
        vf.push("format=yuv420p".to_string());
    }
    push(&mut a, "-vf");
    a.push(vf.join(","));
    push(&mut a, "-r");
    a.push(plan.fps.max(1).to_string());
    push(&mut a, "-g");
    a.push((plan.fps.max(1).saturating_mul(2)).to_string());
    let br = plan.bitrate_kbps.max(64);
    push(&mut a, "-b:v");
    a.push(format!("{br}k"));
    push(&mut a, "-maxrate");
    a.push(format!("{br}k"));
    push(&mut a, "-bufsize");
    a.push(format!("{}k", br.saturating_mul(2)));
    if plan.captions_mode.as_deref() == Some("a53cc") {
        push(&mut a, "-a53cc");
        push(&mut a, "1");
    }
    match plan.output_format.as_str() {
        "flv" => {
            push(&mut a, "-f");
            push(&mut a, "flv");
            a.push(plan.output_target.clone());
        }
        "hls" => {
            push(&mut a, "-f");
            push(&mut a, "hls");
            push(&mut a, "-hls_time");
            push(&mut a, "1");
            push(&mut a, "-hls_list_size");
            push(&mut a, "3");
            push(&mut a, "-hls_flags");
            push(&mut a, "delete_segments+independent_segments");
            if plan.hls_dir.is_some() {
                if plan.hls_fmp4 {
                    push(&mut a, "-hls_segment_type");
                    push(&mut a, "fmp4");
                    push(&mut a, "-hls_fmp4_init_filename");
                    push(&mut a, "init.mp4");
                    push(&mut a, "-hls_segment_filename");
                    push(&mut a, "segment_%03d.m4s");
                } else {
                    push(&mut a, "-hls_segment_filename");
                    push(&mut a, "segment_%03d.ts");
                }
            }
            let manifest_name = Path::new(&plan.output_target)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| plan.output_target.clone());
            a.push(manifest_name);
        }
        _ => {
            push(&mut a, "-f");
            push(&mut a, "mpegts");
            a.push(plan.output_target.clone());
        }
    }
    a
}

/// Status snapshot for one destination publisher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishRecord {
    pub destination: String,
    pub protocol: String,
    pub output_format: String,
    pub output_target: String,
    pub source: String,
    pub input_kind: String,
    pub video_codec: String,
    pub encoder: String,
    pub hardware: bool,
    pub vendor: String,
    pub encode_prefer: String,
    pub force_gpu: bool,
    pub audio_codec: String,
    pub audio_track_sources: Vec<u32>,
    pub stream_delay_ms: u32,
    pub captions_mode: Option<String>,
    pub pid: Option<u32>,
    pub status: String,
    pub started_ms: u64,
    pub stopped_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    pub command_args: Vec<String>,
    pub ffmpeg: String,
}

impl PublishRecord {
    pub fn to_json(&self) -> Value {
        json!({
            "destination": self.destination,
            "protocol": self.protocol,
            "outputFormat": self.output_format,
            "outputTarget": self.output_target,
            "source": self.source,
            "inputKind": self.input_kind,
            "videoCodec": self.video_codec,
            "encoder": self.encoder,
            "hardware": self.hardware,
            "vendor": self.vendor,
            "encodePrefer": self.encode_prefer,
            "forceGpu": self.force_gpu,
            "audioCodec": self.audio_codec,
            "audioTrackSources": self.audio_track_sources,
            "streamDelayMs": self.stream_delay_ms,
            "captionsMode": self.captions_mode,
            "pid": self.pid,
            "status": self.status,
            "startedMs": self.started_ms,
            "stoppedMs": self.stopped_ms,
            "exitCode": self.exit_code,
            "error": self.error,
            "warnings": self.warnings,
            "commandArgs": self.command_args,
            "ffmpeg": self.ffmpeg,
        })
    }
}

fn record_from_plan(plan: &PublishPlan, command_args: &[String], ffmpeg: &str, now_ms: u64, pid: Option<u32>) -> PublishRecord {
    PublishRecord {
        destination: plan.destination.clone(),
        protocol: plan.protocol.clone(),
        output_format: plan.output_format.clone(),
        output_target: plan.output_target.clone(),
        source: plan.source.clone(),
        input_kind: plan.input_kind.clone(),
        video_codec: plan.video_codec.clone(),
        encoder: plan.encoder.clone(),
        hardware: plan.hardware,
        vendor: plan.vendor.clone(),
        encode_prefer: plan.encode_prefer.clone(),
        force_gpu: plan.force_gpu,
        audio_codec: plan.audio_codec.clone(),
        audio_track_sources: plan.audio_track_sources.clone(),
        stream_delay_ms: plan.stream_delay_ms,
        captions_mode: plan.captions_mode.clone(),
        pid,
        status: "publishing".to_string(),
        started_ms: now_ms,
        stopped_ms: None,
        exit_code: None,
        error: None,
        warnings: plan.warnings.clone(),
        command_args: command_args.to_vec(),
        ffmpeg: ffmpeg.to_string(),
    }
}

fn last_stderr_line(lines: &[String]) -> Option<String> {
    lines
        .iter()
        .rev()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

struct TempFileGuard {
    path: Option<String>,
    armed: bool,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            if let Some(p) = &self.path {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

struct Publisher {
    child: Child,
    stderr: Arc<Mutex<Vec<String>>>,
    stderr_thread: Option<JoinHandle<()>>,
    _permit: Option<JobPermit>,
    stop_timeout_ms: u64,
    fallback_plan: Option<PublishPlan>,
    cleanup_caption: Option<String>,
}

impl Publisher {
    fn stderr_snapshot(&self) -> Vec<String> {
        self.stderr
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    fn join_stderr(&mut self) {
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
    }

    fn shutdown(&mut self) -> Option<ExitStatus> {
        if let Ok(Some(st)) = self.child.try_wait() {
            self.join_stderr();
            return Some(st);
        }
        if let Some(stdin) = self.child.stdin.as_mut() {
            let _ = stdin.write_all(b"q\n");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_millis(self.stop_timeout_ms);
        loop {
            match self.child.try_wait() {
                Ok(Some(st)) => {
                    self.join_stderr();
                    return Some(st);
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        let st = self.child.wait().ok();
        self.join_stderr();
        st
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.shutdown();
        }
        if let Some(path) = self.cleanup_caption.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Tracks active ffmpeg publisher children and their latest status records.
pub struct PublishManager {
    pub ffmpeg: String,
    active: BTreeMap<String, Publisher>,
    records: BTreeMap<String, PublishRecord>,
    history: Vec<PublishRecord>,
}

impl Default for PublishManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PublishManager {
    pub fn new() -> Self {
        Self {
            ffmpeg: ffmpeg_bin(),
            active: BTreeMap::new(),
            records: BTreeMap::new(),
            history: Vec::new(),
        }
    }

    pub fn active_keys(&self) -> Vec<String> {
        self.active.keys().cloned().collect()
    }

    pub fn is_active(&self, dest: &str) -> bool {
        self.active.contains_key(dest)
    }

    pub fn active_destination(&self) -> Option<String> {
        self.active.keys().next().cloned()
    }

    pub fn record(&self, dest: &str) -> Option<&PublishRecord> {
        self.records.get(dest)
    }

    fn push_history(&mut self, record: PublishRecord) {
        if self.history.len() >= 30 {
            self.history.remove(0);
        }
        self.history.push(record);
    }

    /// Start a publisher for `plan`. Acquires a real capacity permit and
    /// returns `capacity: ...` errors unchanged so callers can map them to 429.
    pub fn start(&mut self, plan: PublishPlan, now_ms: u64) -> Result<PublishRecord, String> {
        if self.active.contains_key(&plan.destination) {
            let _ = self.stop(&plan.destination, now_ms, None);
        }
        let mut caption_guard = TempFileGuard {
            path: if plan.caption_temp {
                plan.caption_burn_in_file.clone()
            } else {
                None
            },
            armed: true,
        };
        // Validate/create HLS output directories before consuming capacity.
        if plan.output_format == "hls" {
            if let Some(dir) = &plan.hls_dir {
                std::fs::create_dir_all(dir)
                    .map_err(|e| format!("cannot create HLS output directory {dir}: {e}"))?;
            }
            if let Some(parent) = Path::new(&plan.output_target).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        format!("cannot create output directory {}: {e}", parent.display())
                    })?;
                }
            }
        }
        let permit = crate::hwaccel::acquire_job(
            &plan.encoder,
            plan.threads,
            Some(publish_capacity_wait_ms()),
        )?;
        let args = ffmpeg_args(&plan);
        let bin = self.ffmpeg.clone();
        let mut cmd = Command::new(&bin);
        cmd.args(&args);
        if plan.output_format == "hls" {
            if let Some(dir) = &plan.hls_dir {
                cmd.current_dir(dir);
            }
        }
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::piped());
        crate::hwaccel::apply_low_priority(&mut cmd, plan.low_priority);
        let mut child = cmd.spawn().map_err(|e| {
            format!("cannot start ffmpeg publisher '{bin}': {e}")
        })?;
        let pid = child.id();
        let stderr_buf: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let stderr_thread = match child.stderr.take() {
            Some(err) => {
                let shared = Arc::clone(&stderr_buf);
                Some(thread::spawn(move || {
                    let reader = BufReader::new(err);
                    for line in reader.lines().map_while(Result::ok) {
                        if let Ok(mut guard) = shared.lock() {
                            if guard.len() < 60 {
                                guard.push(line);
                            }
                        }
                    }
                }))
            }
            None => None,
        };
        let fallback_plan = plan.cpu_fallback_plan();
        let record = record_from_plan(&plan, &args, &bin, now_ms, Some(pid));
        self.records.insert(plan.destination.clone(), record.clone());
        caption_guard.armed = false;
        let cleanup_caption = caption_guard.path.take();
        self.active.insert(
            plan.destination.clone(),
            Publisher {
                child,
                stderr: stderr_buf,
                stderr_thread,
                _permit: Some(permit),
                stop_timeout_ms: publish_stop_timeout_ms(),
                fallback_plan,
                cleanup_caption,
            },
        );
        Ok(record)
    }

    /// Stop one active publisher gracefully (`q` on stdin, bounded wait, then
    /// kill). Updates its status record and optionally stops the matching
    /// active broadcast in `outputs`. Returns the stopped record when a
    /// publisher was running.
    pub fn stop(
        &mut self,
        dest: &str,
        now_ms: u64,
        mut outputs: Option<&mut crate::outputs::OutputState>,
    ) -> Option<PublishRecord> {
        let mut publisher = self.active.remove(dest)?;
        let status = publisher.shutdown();
        let lines = publisher.stderr_snapshot();
        let mut rec = self
            .records
            .get(dest)
            .cloned()
            .unwrap_or_else(|| PublishRecord {
                destination: dest.to_string(),
                protocol: String::new(),
                output_format: String::new(),
                output_target: String::new(),
                source: String::new(),
                input_kind: String::new(),
                video_codec: String::new(),
                encoder: String::new(),
                hardware: false,
                vendor: String::new(),
                encode_prefer: String::new(),
                force_gpu: false,
                audio_codec: String::new(),
                audio_track_sources: Vec::new(),
                stream_delay_ms: 0,
                captions_mode: None,
                pid: None,
                status: "stopped".into(),
                started_ms: now_ms,
                stopped_ms: Some(now_ms),
                exit_code: None,
                error: None,
                warnings: Vec::new(),
                command_args: Vec::new(),
                ffmpeg: self.ffmpeg.clone(),
            });
        rec.status = "stopped".to_string();
        rec.stopped_ms = Some(now_ms);
        rec.exit_code = status.and_then(|s| s.code());
        rec.error = None;
        if rec.warnings.is_empty() && !lines.is_empty() {
            if let Some(last) = last_stderr_line(&lines) {
                rec.warnings.push(format!("ffmpeg stderr: {last}"));
            }
        }
        self.records.insert(dest.to_string(), rec.clone());
        self.push_history(rec.clone());
        drop(publisher);
        if let Some(out) = outputs.as_deref_mut() {
            if out.active_stream_destination.as_deref() == Some(dest) {
                out.stop_broadcast();
            }
        }
        Some(rec)
    }

    /// Stop every active publisher. Returns stopped records.
    pub fn stop_all(
        &mut self,
        now_ms: u64,
        mut outputs: Option<&mut crate::outputs::OutputState>,
    ) -> Vec<PublishRecord> {
        let keys = self.active_keys();
        let mut stopped = Vec::new();
        for dest in keys {
            if let Some(rec) = self.stop(&dest, now_ms, None) {
                stopped.push(rec);
            }
        }
        if let Some(out) = outputs.as_deref_mut() {
            if out.broadcast || out.active_stream_destination.is_some() {
                out.stop_broadcast();
            }
        }
        stopped
    }

    /// Stop all active publishers except `keep` (used after switching the
    /// single active broadcast destination).
    pub fn stop_except(&mut self, keep: &str, now_ms: u64) -> Vec<PublishRecord> {
        let keys: Vec<String> = self.active_keys().into_iter().filter(|k| k != keep).collect();
        let mut stopped = Vec::new();
        for dest in keys {
            if let Some(rec) = self.stop(&dest, now_ms, None) {
                stopped.push(rec);
            }
        }
        stopped
    }

    /// Reap publishers that exited on their own. An unexpected hardware
    /// failure automatically retries with the CPU fallback plan unless
    /// `force_gpu` was requested; otherwise the record becomes failed/stopped
    /// and the matching active broadcast is stopped.
    pub fn reconcile(&mut self, now_ms: u64, mut outputs: Option<&mut crate::outputs::OutputState>) {
        let keys = self.active_keys();
        let mut fallbacks: Vec<(PublishPlan, String)> = Vec::new();
        for dest in keys {
            let exited: Option<Option<ExitStatus>> = match self.active.get_mut(&dest) {
                Some(p) => match p.child.try_wait() {
                    Ok(Some(st)) => Some(Some(st)),
                    Ok(None) => None,
                    Err(_) => Some(None),
                },
                None => None,
            };
            let Some(exit) = exited else { continue };
            let Some(mut publisher) = self.active.remove(&dest) else { continue };
            publisher.join_stderr();
            let lines = publisher.stderr_snapshot();
            let mut rec = self
                .records
                .get(&dest)
                .cloned()
                .unwrap_or_else(|| PublishRecord {
                    destination: dest.clone(),
                    protocol: String::new(),
                    output_format: String::new(),
                    output_target: String::new(),
                    source: String::new(),
                    input_kind: String::new(),
                    video_codec: String::new(),
                    encoder: String::new(),
                    hardware: false,
                    vendor: String::new(),
                    encode_prefer: String::new(),
                    force_gpu: false,
                    audio_codec: String::new(),
                    audio_track_sources: Vec::new(),
                    stream_delay_ms: 0,
                    captions_mode: None,
                    pid: None,
                    status: "failed".into(),
                    started_ms: now_ms,
                    stopped_ms: Some(now_ms),
                    exit_code: None,
                    error: None,
                    warnings: Vec::new(),
                    command_args: Vec::new(),
                    ffmpeg: self.ffmpeg.clone(),
                });
            let success = exit.map(|s| s.success()).unwrap_or(false);
            rec.stopped_ms = Some(now_ms);
            rec.exit_code = exit.and_then(|s| s.code());
            if success {
                rec.status = "stopped".to_string();
                rec.error = None;
            } else {
                rec.status = "failed".to_string();
                rec.error = Some(
                    last_stderr_line(&lines)
                        .unwrap_or_else(|| format!("ffmpeg publisher exited unexpectedly (code {:?})", rec.exit_code)),
                );
            }
            let fallback = publisher.fallback_plan.take();
            if fallback.is_some() {
                // Ownership of a generated caption file moves to the CPU fallback
                // publisher (or its start guard removes it on failure).
                publisher.cleanup_caption = None;
            }
            let failure_text = rec.error.clone().unwrap_or_else(|| "hardware encoder failed".into());
            self.records.insert(dest.clone(), rec.clone());
            self.push_history(rec);
            drop(publisher);
            if !success {
                if let Some(fb) = fallback {
                    fallbacks.push((fb, failure_text));
                    continue;
                }
            }
            if let Some(out) = outputs.as_deref_mut() {
                if out.active_stream_destination.as_deref() == Some(dest.as_str()) {
                    out.stop_broadcast();
                }
            }
        }
        for (fb, failure) in fallbacks {
            let dest = fb.destination.clone();
            match self.start(fb, now_ms) {
                Ok(mut rec) => {
                    rec.warnings.insert(
                        0,
                        format!(
                            "Hardware encoder failed ({}); fell back to CPU encoder '{}'.",
                            failure, rec.encoder
                        ),
                    );
                    rec.warnings.sort();
                    rec.warnings.dedup();
                    self.records.insert(dest, rec);
                }
                Err(e) => {
                    if let Some(rec) = self.records.get_mut(&dest) {
                        rec.status = "failed".to_string();
                        rec.error = Some(format!(
                            "hardware encoder failed ({}); CPU fallback failed: {e}",
                            failure
                        ));
                    }
                    if let Some(out) = outputs.as_deref_mut() {
                        if out.active_stream_destination.as_deref() == Some(dest.as_str()) {
                            out.stop_broadcast();
                        }
                    }
                }
            }
        }
    }

    /// JSON status document exposed by `GET /api/v1/publish` and output actions.
    pub fn status_json(&self) -> Value {
        let mut publishers = Vec::new();
        for (dest, rec) in &self.records {
            let mut v = rec.to_json();
            if let Some(p) = self.active.get(dest) {
                if let Some(m) = v.as_object_mut() {
                    m.insert("status".into(), json!("publishing"));
                    m.insert("stderr".into(), json!(p.stderr_snapshot()));
                    m.insert("pid".into(), json!(p.child.id()));
                }
            }
            publishers.push(v);
        }
        let active_destination = if self.active.len() == 1 {
            self.active.keys().next().cloned()
        } else {
            None
        };
        json!({
            "supportedProtocols": SUPPORTED_PUBLISH_PROTOCOLS,
            "unsupportedLivePublish": UNSUPPORTED_LIVE_PUBLISH,
            "activeDestination": active_destination,
            "activeCount": self.active.len(),
            "activeDestinations": self.active.keys().cloned().collect::<Vec<_>>(),
            "publishers": publishers,
            "history": self.history.iter().rev().take(20).map(PublishRecord::to_json).collect::<Vec<_>>(),
            "ffmpeg": self.ffmpeg,
        })
    }
}

impl Drop for PublishManager {
    fn drop(&mut self) {
        let keys: Vec<String> = self.active.keys().cloned().collect();
        for dest in keys {
            if let Some(mut p) = self.active.remove(&dest) {
                let _ = p.shutdown();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder_catalog::{builtin_by_id, default_preset};
    use crate::outputs::DestinationEntry;

    fn caps_all() -> FfmpegCapabilities {
        FfmpegCapabilities {
            ffmpeg: "ffmpeg".into(),
            encoders: [
                "libx264", "libx265", "libvpx-vp9", "libsvtav1", "libaom-av1", "librav1e",
                "libopenh264", "libkvazaar", "aac", "libopus", "libmp3lame",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            a53cc: true,
            subtitles: true,
        }
    }

    fn cpu_options() -> crate::hwaccel::EncodeOptions {
        crate::hwaccel::EncodeOptions {
            prefer: "cpu".into(),
            ..Default::default()
        }
    }

    fn plan_with(entry: &DestinationEntry, preset: Option<&CatalogPreset>, source: &str) -> Result<PublishPlan, String> {
        plan_publish_with_capabilities_and_options(entry, preset, source, &caps_all(), &cpu_options())
    }

    fn entry(protocol: &str, dest: &str, target: &str) -> DestinationEntry {
        let mut e = DestinationEntry::new(dest, target, "", protocol);
        e.bitrate_kbps = 2500;
        e
    }

    fn temp_file(name: &str) -> String {
        let p = std::env::temp_dir().join(format!("openstage-publish-test-{}-{name}", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn plan_outputs_and_args_for_supported_protocols() {
        let src = temp_file("clip.mp4");
        let preset = default_preset();

        let p = plan_with(&entry("rtmp", "rtmp://studio/live/key", "rtmp://studio/live"), Some(&preset), &src).unwrap();
        assert_eq!(p.output_format, "flv");
        assert_eq!(p.output_target, "rtmp://studio/live/key");
        assert_eq!(p.input_kind, "file");
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "flv"));
        assert_eq!(args.last().map(String::as_str), Some("rtmp://studio/live/key"));
        assert!(args.iter().any(|a| a == "libx264"));
        assert!(args.iter().any(|a| a == "veryfast"));
        assert!(args.iter().any(|a| a.contains("scale=1920:1080")));
        assert!(args.windows(2).any(|w| w[0] == "-re" && w[1] == "-stream_loop"));
        assert!(args.windows(2).any(|w| w[0] == "-map" && w[1] == "0:a:0?"));
        assert!(args.windows(2).any(|w| w[0] == "-c:a" && w[1] == "aac"));
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "flv"));
        assert!(!args.iter().any(|a| a == "-a53cc"));

        let p = plan_with(&entry("rtmps", "rtmps://studio/live/key", "rtmps://studio/live"), Some(&preset), &src).unwrap();
        assert_eq!(p.output_format, "flv");
        assert!(ffmpeg_args(&p).windows(2).any(|w| w[0] == "-f" && w[1] == "flv"));

        for proto in ["srt", "rist", "mpegts", "udp", "rtp", "tcp"] {
            let dest = match proto {
                "srt" => "srt://studio:9000?streamid=k",
                "rist" => "rist://studio:9000?streamid=k",
                "mpegts" => "mpegts://studio:9000",
                "udp" => "udp://239.0.0.1:5000",
                "rtp" => "rtp://239.0.0.1:5002",
                _ => "tcp://studio:9000",
            };
            let e = entry(proto, dest, dest);
            let p = plan_with(&e, Some(&preset), &src).unwrap();
            assert_eq!(p.output_format, "mpegts", "{proto}");
            let args = ffmpeg_args(&p);
            assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "mpegts"), "{proto}: {args:?}");
            if proto == "mpegts" {
                assert_eq!(p.output_target, "udp://studio:9000");
            } else {
                assert_eq!(p.output_target, dest);
            }
        }
    }

    #[test]
    fn input_kinds_file_image_lavfi_and_network_urls() {
        let file_src = temp_file("input_clip.mp4");
        let img_src = temp_file("input_still.png");
        let preset = default_preset();
        let e = entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000");

        let p = plan_with(&e, Some(&preset), &file_src).unwrap();
        assert_eq!(p.input_kind, "file");
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-re" && w[1] == "-stream_loop"));
        assert!(args.iter().any(|a| a == "-1"));
        assert!(args.windows(2).any(|w| w[0] == "-i" && w[1] == file_src));

        let p = plan_with(&e, Some(&preset), &img_src).unwrap();
        assert_eq!(p.input_kind, "image");
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-re" && w[1] == "-loop"));
        assert!(args.windows(2).any(|w| w[0] == "-loop" && w[1] == "1"));
        assert!(!args.iter().any(|a| a == "-stream_loop"));

        // lavfi graph does not need to exist on disk and is passed with -f lavfi.
        let lavfi = "lavfi:testsrc=size=160x90:rate=25";
        let p = plan_with(&e, Some(&preset), lavfi).unwrap();
        assert_eq!(p.input_kind, "lavfi");
        assert_eq!(p.source, lavfi);
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "lavfi"));
        assert!(args.windows(2).any(|w| w[0] == "-i" && w[1] == "testsrc=size=160x90:rate=25"));
        assert!(!args.iter().any(|a| a == "-stream_loop" || a == "-loop"));
        let p = plan_with(&e, Some(&preset), "LAVFI:sine=frequency=440").unwrap();
        assert_eq!(p.input_kind, "lavfi");
        assert!(ffmpeg_args(&p).windows(2).any(|w| w[0] == "-i" && w[1] == "sine=frequency=440"));

        // Network URLs for allowed input schemes: direct -i, no loop.
        for url in [
            "rtmp://127.0.0.1/live/in",
            "rtmps://127.0.0.1/live/in",
            "rtsp://127.0.0.1/stream",
            "srt://127.0.0.1:9000",
            "http://127.0.0.1:8080/media.mp4",
            "https://127.0.0.1:8443/media.mp4",
            "udp://239.0.0.1:5000",
            "tcp://127.0.0.1:9000",
        ] {
            let p = plan_with(&e, Some(&preset), url).unwrap();
            assert_eq!(p.input_kind, "url", "{url}");
            let args = ffmpeg_args(&p);
            assert!(args.windows(2).any(|w| w[0] == "-i" && w[1] == url), "{url}: {args:?}");
            assert!(!args.iter().any(|a| a == "-stream_loop" || a == "-loop"), "{url}");
        }

        // Validation errors for empty lavfi graph, bad scheme, missing file.
        assert!(plan_with(&e, Some(&preset), "lavfi:").is_err());
        let err = plan_with(&e, Some(&preset), "ftp://127.0.0.1/file").unwrap_err();
        assert!(err.contains("unsupported publisher input URL scheme"), "{err}");
        let err = plan_with(&e, Some(&preset), "http://").unwrap_err();
        assert!(err.contains("must include a host/path"), "{err}");
        let err = plan_with(&e, Some(&preset), "C:/definitely/missing-source.mp4").unwrap_err();
        assert!(err.contains("publish source not found"), "{err}");
        let _ = std::fs::remove_file(&file_src);
        let _ = std::fs::remove_file(&img_src);
    }

    #[test]
    fn plan_local_hls_and_unsupported_protocols() {
        let src = temp_file("hls_source.mp4");
        let preset = builtin_by_id("h264-480p30-1500").unwrap();

        let p = plan_with(
            &entry("hls", "C:/out/live/index.m3u8", "C:/out/live/index.m3u8"),
            Some(&preset),
            &src,
        )
        .unwrap();
        assert_eq!(p.output_format, "hls");
        assert_eq!(p.output_target, "C:/out/live/index.m3u8");
        assert_eq!(p.hls_dir.as_deref(), Some("C:/out/live"));
        assert!(!p.hls_fmp4);
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "hls"));
        assert!(args.iter().any(|a| a.contains("segment_%03d.ts")));
        assert!(!args.iter().any(|a| a == "-hls_segment_type"));
        assert_eq!(args.last().map(String::as_str), Some("index.m3u8"));
        assert_eq!(p.output_target, "C:/out/live/index.m3u8");

        let p = plan_with(&entry("hls", "C:/out/hlsdir", "C:/out/hlsdir"), Some(&preset), &src).unwrap();
        assert_eq!(p.output_target, "C:/out/hlsdir/index.m3u8");
        assert_eq!(p.hls_dir.as_deref(), Some("C:/out/hlsdir"));

        // Legacy custom protocol with .m3u8 destination infers local HLS.
        let mut legacy = entry("custom", "C:/out/legacy/stream.m3u8", "C:/out/legacy/stream.m3u8");
        legacy.name = String::new();
        let p = plan_with(&legacy, Some(&preset), &src).unwrap();
        assert_eq!(p.protocol, "hls");
        assert_eq!(p.output_format, "hls");

        // VP9/AV1 presets are allowed for local HLS via fMP4 segments.
        let vp9 = builtin_by_id("webrtc-720p30-2500").unwrap();
        let p = plan_with(&entry("hls", "C:/out/vp9", "C:/out/vp9"), Some(&vp9), &src).unwrap();
        assert_eq!(p.output_format, "hls");
        assert!(p.hls_fmp4);
        assert_eq!(p.encoder, "libvpx-vp9");
        assert_eq!(p.audio_codec, "opus");
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-hls_segment_type" && w[1] == "fmp4"));
        assert!(args.iter().any(|a| a.contains("init.mp4")));
        assert!(args.iter().any(|a| a.contains("segment_%03d.m4s")));
        assert!(args.windows(2).any(|w| w[0] == "-c:v" && w[1] == "libvpx-vp9"));
        assert!(args.windows(2).any(|w| w[0] == "-deadline" && w[1] == "realtime"));

        let mut av1 = default_preset();
        av1.video_codec = "av1".into();
        let p = plan_with(&entry("hls", "C:/out/av1", "C:/out/av1"), Some(&av1), &src).unwrap();
        assert_eq!(p.encoder, "libsvtav1");
        assert!(p.hls_fmp4);
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-c:v" && w[1] == "libsvtav1"));
        assert!(args.windows(2).any(|w| w[0] == "-preset" && w[1] == "10"));

        // MPEG-TS transports allow VP9/AV1 (tested against ffmpeg muxer).
        for (codec, encoder) in [("vp9", "libvpx-vp9"), ("av1", "libsvtav1")] {
            let mut pr = default_preset();
            pr.video_codec = codec.into();
            let p = plan_with(&entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000"), Some(&pr), &src).unwrap();
            assert_eq!(p.output_format, "mpegts");
            assert_eq!(p.encoder, encoder);
            let args = ffmpeg_args(&p);
            assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "mpegts"));
            assert!(args.windows(2).any(|w| w[0] == "-c:v" && w[1] == encoder));
        }

        // RTMP/FLV remains H.264 + AAC only, with explicit validation.
        for codec in ["vp9", "av1", "hevc"] {
            let mut pr = default_preset();
            pr.video_codec = codec.into();
            let err = plan_with(&entry("rtmp", "rtmp://studio/live", "rtmp://studio/live"), Some(&pr), &src).unwrap_err();
            assert!(err.contains("RTMP/RTMPS (FLV) live publish supports H.264 video only"), "{codec}: {err}");
        }
        let mut opus = default_preset();
        opus.audio_codec = "opus".into();
        let err = plan_with(&entry("rtmp", "rtmp://studio/live", "rtmp://studio/live"), Some(&opus), &src).unwrap_err();
        assert!(err.contains("supports AAC audio only"), "{err}");
        let mut pcm = default_preset();
        pcm.audio_codec = "pcm".into();
        let err = plan_with(&entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000"), Some(&pcm), &src).unwrap_err();
        assert!(err.contains("MPEG-TS live publish supports AAC, MP3, Opus or no audio"), "{err}");
        let mut vp9_mp3 = vp9.clone();
        vp9_mp3.audio_codec = "mp3".into();
        let err = plan_with(&entry("hls", "C:/out/vp9", "C:/out/vp9"), Some(&vp9_mp3), &src).unwrap_err();
        assert!(err.contains("VP9/AV1 HLS (fMP4)"), "{err}");

        // Encoder availability detection drives selection and validation.
        let mut caps = caps_all();
        caps.encoders = vec!["libx264".into()];
        let err = plan_publish_with_capabilities(&entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000"), Some(&vp9), &src, &caps).unwrap_err();
        assert!(err.contains("no ffmpeg encoder available") && err.contains("libvpx-vp9"), "{err}");
        let mut caps_alt = caps_all();
        caps_alt.encoders = vec!["libaom-av1".into()];
        let p = plan_publish_with_capabilities(&entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000"), Some(&av1), &src, &caps_alt).unwrap();
        assert_eq!(p.encoder, "libaom-av1");
        assert!(ffmpeg_args(&p).windows(2).any(|w| w[0] == "-c:v" && w[1] == "libaom-av1"));
        let mut caps_none = caps_all();
        caps_none.encoders.clear();
        let err = plan_publish_with_capabilities(&entry("rtmp", "rtmp://studio/live", "rtmp://studio/live"), Some(&preset), &src, &caps_none).unwrap_err();
        assert!(err.contains("ffmpeg encoder probe failed"), "{err}");

        // Remote HLS URL rejected; rtsp/dash/webrtc rejected.
        let remote = entry("hls", "https://cdn.example/live/key", "https://cdn.example/live");
        let err = plan_with(&remote, Some(&preset), &src).unwrap_err();
        assert!(err.contains("remote HLS URL"), "{err}");
        for proto in ["rtsp", "dash", "webrtc"] {
            let e = entry(proto, "rtsp://cam/stream", "rtsp://cam/stream");
            let err = plan_with(&e, Some(&preset), &src).unwrap_err();
            assert!(err.contains("live publish is not supported for protocol"), "{proto}: {err}");
            assert!(err.contains(proto), "{proto}: {err}");
        }
        let err = plan_with(&entry("rtmp", "rtmp://studio/live", "rtmp://studio/live"), Some(&preset), "").unwrap_err();
        assert!(err.contains("'source' is required"), "{err}");
        let _ = std::fs::remove_file(&src);
    }

    #[test]
    fn audio_mapping_delay_and_captions_are_applied_in_args() {
        let src = temp_file("audio_source.mp4");
        let preset = default_preset();
        let mut e = entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000");
        e.audio_track = "track:2".into();
        e.audio_track_map = "1:0,2:1".into();
        e.captions_cea608 = true;
        e.stream_delay_ms = 2500;
        let p = plan_with(&e, Some(&preset), &src).unwrap();
        assert_eq!(p.audio_track_sources, vec![1, 2]);
        assert_eq!(p.captions_mode.as_deref(), Some("a53cc"));
        assert_eq!(p.stream_delay_ms, 2500);
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-map" && w[1] == "0:a:1?"));
        assert!(args.windows(2).any(|w| w[0] == "-map" && w[1] == "0:a:2?"));
        assert!(args.windows(2).any(|w| w[0] == "-a53cc" && w[1] == "1"));
        let vf = args.iter().find(|a| a.starts_with("scale=") || a.contains("tpad=")).unwrap();
        assert!(vf.contains("tpad=start_duration=2.500:start_mode=add:color=black"), "{vf}");
        assert!(args.windows(2).any(|w| w[0] == "-filter:a:0" && w[1] == "adelay=2500:all=1"));
        assert!(args.windows(2).any(|w| w[0] == "-filter:a:1" && w[1] == "adelay=2500:all=1"));
        assert!(p.warnings.iter().any(|w| w.contains("CEA-608/708")));
        assert!(p.warnings.iter().any(|w| w.contains("overrides")));
        assert!(p.warnings.iter().any(|w| w.contains("Stream delay of 2500 ms is applied")));

        // Single track selection + single track delay uses -af adelay.
        let mut single = entry("tcp", "tcp://127.0.0.1:9000", "tcp://127.0.0.1:9000");
        single.audio_track = "track:3".into();
        single.stream_delay_ms = 400;
        let p = plan_with(&single, Some(&preset), &src).unwrap();
        assert_eq!(p.audio_track_sources, vec![2]);
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-map" && w[1] == "0:a:2?"));
        assert!(args.windows(2).any(|w| w[0] == "-af" && w[1] == "adelay=400:all=1"));
        assert!(args.iter().any(|a| a.contains("tpad=start_duration=0.400")));

        // audio_track none disables audio and audio filters.
        single.audio_track = "none".into();
        single.audio_track_map = "1:0,2:1".into();
        let p = plan_with(&single, Some(&preset), &src).unwrap();
        assert!(p.audio_track_sources.is_empty());
        let args = ffmpeg_args(&p);
        assert!(args.iter().any(|a| a == "-an"));
        assert!(!args.iter().any(|a| a.contains("adelay=")));

        // Destination formatting/sort: 2:1,1:0 orders by destination index.
        let mut sorted = entry("tcp", "tcp://127.0.0.1:9000", "tcp://127.0.0.1:9000");
        sorted.audio_track_map = "2:1,1:0".into();
        let p = plan_with(&sorted, Some(&preset), &src).unwrap();
        assert_eq!(p.audio_track_sources, vec![1, 2]);
        let args = ffmpeg_args(&p);
        let a1 = args.iter().position(|x| x == "0:a:1?").unwrap();
        let a2 = args.iter().position(|x| x == "0:a:2?").unwrap();
        assert!(a1 < a2);
        // Duplicate destination indices rejected.
        sorted.audio_track_map = "1:0,2:0".into();
        let err = plan_with(&sorted, Some(&preset), &src).unwrap_err();
        assert!(err.contains("used more than once"), "{err}");

        // Captions capability/container validation.
        let mut capt = entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000");
        capt.captions_cea608 = true;
        let mut caps_no_cc = caps_all();
        caps_no_cc.a53cc = false;
        let err = plan_publish_with_capabilities(&capt, Some(&preset), &src, &caps_no_cc).unwrap_err();
        assert!(err.contains("-a53cc") && err.contains("CEA-608/708"), "{err}");
        let vp9 = builtin_by_id("webrtc-720p30-2500").unwrap();
        let err = plan_publish_with_capabilities(&capt, Some(&vp9), &src, &caps_all()).unwrap_err();
        assert!(err.contains("H.264 or HEVC"), "{err}");
        // H.264 + AAC captions succeed for FLV as well.
        let mut rtmp_capt = entry("rtmp", "rtmp://studio/live/key", "rtmp://studio/live");
        rtmp_capt.captions_cea608 = true;
        let p = plan_with(&rtmp_capt, Some(&preset), &src).unwrap();
        assert_eq!(p.captions_mode.as_deref(), Some("a53cc"));
        assert!(ffmpeg_args(&p).windows(2).any(|w| w[0] == "-a53cc" && w[1] == "1"));
        let _ = std::fs::remove_file(&src);
    }

    #[test]
    fn encode_options_cpu_selection_fallback_plan_and_vp9_guards() {
        let src = temp_file("encode_opts.mp4");
        let preset = default_preset();
        let e = entry("hls", "C:/out/hw", "C:/out/hw");
        let caps = caps_all();

        // prefer cpu -> CPU encoder, no hardware or fallback plan.
        let p = plan_publish_with_capabilities_and_options(&e, Some(&preset), &src, &caps, &cpu_options()).unwrap();
        assert_eq!(p.encoder, "libx264");
        assert!(!p.hardware);
        assert_eq!(p.vendor, "cpu");
        assert_eq!(p.encode_prefer, "cpu");
        assert!(!p.force_gpu);
        assert!(p.cpu_fallback_encoder.is_none());
        assert!(p.cpu_fallback_plan().is_none());

        // Explicit CPU encoder honors custom threads/filter threads/low priority.
        let mut opts = cpu_options();
        opts.encoder = Some("libx264".into());
        opts.threads = 2;
        opts.filter_threads = 1;
        opts.low_priority = false;
        let p = plan_publish_with_capabilities_and_options(&e, Some(&preset), &src, &caps, &opts).unwrap();
        assert_eq!(p.encoder, "libx264");
        assert_eq!(p.threads, 2);
        assert_eq!(p.filter_threads, 1);
        assert!(!p.low_priority);
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-threads" && w[1] == "2"));
        assert!(args.windows(2).any(|w| w[0] == "-filter_threads" && w[1] == "1"));

        // Explicit encoder that cannot be used fails clearly.
        let mut bad = cpu_options();
        bad.encoder = Some("h264_amf".into());
        // With fake caps lacking h264_amf, real probe may succeed on this host; force a
        // fake requirement mismatch instead: non-existent encoder always errors.
        bad.encoder = Some("h264_notreal".into());
        let err = plan_publish_with_capabilities_and_options(&e, Some(&preset), &src, &caps, &bad).unwrap_err();
        assert!(err.contains("unknown encoder") || err.contains("not usable"), "{err}");

        // force_gpu with prefer cpu is rejected by hwaccel policy.
        let mut bad = cpu_options();
        bad.force_gpu = true;
        let err = plan_publish_with_capabilities_and_options(&e, Some(&preset), &src, &caps, &bad).unwrap_err();
        assert!(err.contains("force_gpu is set but prefer is cpu"), "{err}");

        // VP9 has no hardware path.
        let vp9 = builtin_by_id("webrtc-720p30-2500").unwrap();
        let mut bad = cpu_options();
        bad.force_gpu = true;
        let err = plan_publish_with_capabilities_and_options(&e, Some(&vp9), &src, &caps, &bad).unwrap_err();
        assert!(err.contains("hardware encode is not available for video codec 'vp9'"), "{err}");
        let mut bad = cpu_options();
        bad.encoder = Some("h264_amf".into());
        let err = plan_publish_with_capabilities_and_options(&e, Some(&vp9), &src, &caps, &bad).unwrap_err();
        assert!(err.contains("does not match video codec 'vp9'"), "{err}");

        // CPU fallback plan derivation from a hardware plan.
        let mut hw_plan = p.clone();
        hw_plan.encoder = "h264_amf".into();
        hw_plan.hardware = true;
        hw_plan.vendor = "amd".into();
        hw_plan.cpu_fallback_encoder = Some("libx264".into());
        hw_plan.encoder_args = vec!["-gpu".into(), "1".into()];
        let fb = hw_plan.cpu_fallback_plan().unwrap();
        assert_eq!(fb.encoder, "libx264");
        assert!(!fb.hardware);
        assert_eq!(fb.vendor, "cpu");
        assert!(fb.encoder_args.is_empty());
        assert!(fb.force_gpu == false);
        assert!(fb.warnings.iter().any(|w| w.contains("falling back to CPU")));
        let mut hw_forced = hw_plan.clone();
        hw_forced.force_gpu = true;
        hw_forced.cpu_fallback_encoder = None;
        assert!(hw_forced.cpu_fallback_plan().is_none());
        let _ = std::fs::remove_file(&src);
    }

    #[test]
    fn caption_authoring_burn_in_and_validation() {
        let src = temp_file("caption_src.mp4");
        let preset = default_preset();
        let e = entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000");
        let caps = caps_all();
        let opts = cpu_options();

        // Plain text -> generated temp SRT + subtitles burn-in filter.
        let cap = CaptionAuthoring { text: Some("Hello captions".into()), file: None };
        let p = plan_publish_with_capabilities_and_options_and_captions(&e, Some(&preset), &src, &caps, &opts, &cap).unwrap();
        assert_eq!(p.captions_mode.as_deref(), Some("burn-in"));
        assert!(p.caption_temp);
        let temp_path = p.caption_burn_in_file.clone().unwrap();
        assert!(Path::new(&temp_path).is_file(), "generated caption SRT should exist");
        let body = std::fs::read_to_string(&temp_path).unwrap();
        assert!(body.contains("Hello captions") && body.contains("-->"), "{body}");
        let args = ffmpeg_args(&p);
        assert!(args.iter().any(|a| a.contains("subtitles=") && a.contains("openstage_captions_")), "{args:?}");
        assert!(!args.iter().any(|a| a == "-a53cc"), "burn-in should not use a53cc: {args:?}");
        assert!(p.warnings.iter().any(|w| w.contains("burned into the video")));
        let _ = std::fs::remove_file(&temp_path);
        let fb = p.cpu_fallback_plan();
        assert!(fb.is_none());

        // SRT text with timestamps is preserved as SRT.
        let srt_text = "1\n00:00:00,000 --> 00:00:01,000\nHello\n";
        let cap = CaptionAuthoring { text: Some(srt_text.into()), file: None };
        let p = plan_publish_with_capabilities_and_options_and_captions(&e, Some(&preset), &src, &caps, &opts, &cap).unwrap();
        let tp = p.caption_burn_in_file.clone().unwrap();
        assert!(std::fs::read_to_string(&tp).unwrap().contains("00:00:00,000 --> 00:00:01,000"));
        let _ = std::fs::remove_file(&tp);

        // Existing SRT/VTT file authoring via request parser.
        let dir = std::env::temp_dir().join(format!("openstage-publish-caption-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let srt = dir.join("captions.srt");
        std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:02,000\nFile captions\n").unwrap();
        let vtt = dir.join("captions.vtt");
        std::fs::write(&vtt, "WEBVTT\n\n00:00.000 --> 00:02.000\nVTT captions\n").unwrap();
        let req = json!({"captions_srt": srt.to_string_lossy()});
        let parsed = CaptionAuthoring::from_request(req.as_object().unwrap()).unwrap();
        assert!(parsed.file.is_some() && parsed.text.is_none());
        let p = plan_publish_with_capabilities_and_options_and_captions(&e, Some(&preset), &src, &caps, &opts, &parsed).unwrap();
        assert_eq!(p.captions_mode.as_deref(), Some("burn-in"));
        assert!(!p.caption_temp);
        let args = ffmpeg_args(&p);
        let sub_arg = args.iter().find(|a| a.contains("subtitles=")).unwrap();
        assert!(sub_arg.contains("captions.srt"), "{sub_arg}");
        assert!(sub_arg.contains("\\:"), "Windows drive colon should be escaped: {sub_arg}");
        assert!(!args.iter().any(|a| a == "-a53cc"));
        let parsed_vtt = CaptionAuthoring::from_request(json!({"captions_vtt": vtt.to_string_lossy()}).as_object().unwrap()).unwrap();
        let p = plan_publish_with_capabilities_and_options_and_captions(&e, Some(&preset), &src, &caps, &opts, &parsed_vtt).unwrap();
        assert!(ffmpeg_args(&p).iter().any(|a| a.contains("captions.vtt")));

        // Authored captions take precedence over (and do not silently combine with) a53cc.
        let mut both = e.clone();
        both.captions_cea608 = true;
        let p = plan_publish_with_capabilities_and_options_and_captions(&both, Some(&preset), &src, &caps, &opts, &parsed).unwrap();
        assert_eq!(p.captions_mode.as_deref(), Some("burn-in"));
        assert!(!ffmpeg_args(&p).iter().any(|a| a == "-a53cc"));

        // Missing subtitles filter -> explicit validation error.
        let mut no_subs = caps_all();
        no_subs.subtitles = false;
        let err = plan_publish_with_capabilities_and_options_and_captions(&e, Some(&preset), &src, &no_subs, &opts, &parsed).unwrap_err();
        assert!(err.contains("subtitles filter") && err.contains("libass"), "{err}");

        // Request validation.
        assert!(CaptionAuthoring::from_request(json!({"captions_text": ""}).as_object().unwrap()).is_err());
        assert!(CaptionAuthoring::from_request(json!({"captions_text": "hi", "captions_srt": srt.to_string_lossy()}).as_object().unwrap()).is_err());
        assert!(CaptionAuthoring::from_request(json!({"captions_file": "C:/definitely/missing.srt"}).as_object().unwrap()).is_err());
        let txt = dir.join("captions.txt");
        std::fs::write(&txt, "x").unwrap();
        let err = CaptionAuthoring::from_request(json!({"captions_file": txt.to_string_lossy()}).as_object().unwrap()).unwrap_err();
        assert!(err.contains(".srt or .vtt"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&src);
    }

}
