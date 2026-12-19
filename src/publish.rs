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
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::encoder_catalog::CatalogPreset;
use crate::hwaccel::JobPermit;
use crate::outputs::DestinationEntry;

/// Protocols with a live publish path implemented.
pub const SUPPORTED_PUBLISH_PROTOCOLS: [&str; 9] = [
    "rtmp", "rtmps", "srt", "rist", "mpegts", "udp", "rtp", "tcp", "hls",
];
/// Protocols recognized by the output model but rejected for live publish.
pub const UNSUPPORTED_LIVE_PUBLISH: [&str; 3] = ["rtsp", "dash", "webrtc"];

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default)
}

fn ffmpeg_bin() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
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

fn ffmpeg_local_path(path: &str) -> String {
    path.replace('\\', "/")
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
    pub source: String,
    pub encoder: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub audio_codec: String,
    pub audio_bitrate_kbps: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub audio_track: String,
    pub audio_track_map: String,
    pub captions_cea608: bool,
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
            "source": self.source,
            "encoder": self.encoder,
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
            "captionsCea608": self.captions_cea608,
            "threads": self.threads,
            "filterThreads": self.filter_threads,
            "lowPriority": self.low_priority,
            "warnings": self.warnings,
        })
    }
}

/// Validate a destination + source and build its publisher plan.
///
/// `preset` supplies the codec/audio details of the destination encoding
/// preset (or `None` to fall back to H.264/AAC defaults).
pub fn plan_publish(
    entry: &DestinationEntry,
    preset: Option<&CatalogPreset>,
    source: &str,
) -> Result<PublishPlan, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("'source' is required for live publish".into());
    }
    if source.chars().any(|c| c.is_control()) {
        return Err("publish source must not contain control characters".into());
    }
    if !Path::new(source).is_file() {
        return Err(format!("publish source not found or not a file: {source}"));
    }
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

    let mut output_format;
    let mut output_target;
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

    // Keep type inference happy for the initial placeholders.
    let _ = (&mut output_format, &mut output_target);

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
    let encoder = match p.video_codec.as_str() {
        "h264" => "libx264",
        "hevc" => "libx265",
        other => {
            return Err(format!(
                "live publish supports H.264 or HEVC video presets (preset uses '{other}')"
            ))
        }
    };
    let width = if p.width > 0 { p.width } else { p.width };
    let height = p.height;
    if (width == 0) != (height == 0) || (width > 0 && (width < 16 || height < 16)) {
        return Err("preset width/height must both be positive (>= 16) or both zero".into());
    }
    let fps = p.fps.max(1);
    let bitrate_kbps = if entry.bitrate_kbps > 0 { entry.bitrate_kbps } else { p.bitrate_kbps.max(64) };
    let audio_codec = match p.audio_codec.as_str() {
        "aac" => "aac",
        "opus" => "libopus",
        "mp3" => "libmp3lame",
        "pcm" => "pcm_s16le",
        "none" => "none",
        _ => "aac",
    }
    .to_string();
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

    let mut warnings = entry.warnings();
    if entry.captions_cea608 {
        warnings.push(
            "CEA-608/708 caption embedding is not applied by the ffmpeg publisher; the flag stays stored on the destination."
                .into(),
        );
    }
    if entry.stream_delay_ms >= 1000 {
        warnings.push(
            "Stream delay is not applied by the ffmpeg publisher; the delay value stays stored on the destination."
                .into(),
        );
    }
    if audio_track.starts_with("track:") {
        warnings.push(format!(
            "Publisher maps the requested audio track selection '{audio_track}' to the source audio stream."
        ));
    }
    if audio_track_map != "auto" {
        warnings.push(
            "Custom audio track maps are stored on the destination; the publisher maps the selected/first audio stream only."
                .into(),
        );
    }
    if output_format == "hls" {
        if let Some(dir) = &hls_dir {
            warnings.push(format!("Local HLS output directory: {dir}"));
        }
    }

    let opts = crate::hwaccel::EncodeOptions::default();
    Ok(PublishPlan {
        destination: dest,
        protocol: effective_proto,
        output_format,
        output_target,
        hls_dir,
        source: source.to_string(),
        encoder: encoder.to_string(),
        width,
        height,
        fps,
        bitrate_kbps,
        audio_codec,
        audio_bitrate_kbps,
        audio_sample_rate,
        audio_channels,
        audio_track,
        audio_track_map,
        captions_cea608: entry.captions_cea608,
        threads: opts.threads.max(1),
        filter_threads: opts.filter_threads.max(1),
        low_priority: opts.low_priority,
        warnings,
    })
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
    push(&mut a, "-re");
    if is_still_image(&plan.source) {
        push(&mut a, "-loop");
        push(&mut a, "1");
    } else {
        push(&mut a, "-stream_loop");
        push(&mut a, "-1");
    }
    push(&mut a, "-i");
    a.push(plan.source.clone());
    push(&mut a, "-map");
    push(&mut a, "0:v:0");
    if plan.audio_codec == "none" || plan.audio_track == "none" {
        push(&mut a, "-an");
    } else {
        let audio_map = match plan.audio_track.strip_prefix("track:") {
            Some(n) => {
                let idx = n.trim().parse::<u32>().ok().map(|v| v.saturating_sub(1)).unwrap_or(0);
                format!("0:a:{idx}?")
            }
            None => "0:a:0?".to_string(),
        };
        push(&mut a, "-map");
        a.push(audio_map);
        push(&mut a, "-c:a");
        a.push(plan.audio_codec.clone());
        push(&mut a, "-b:a");
        a.push(format!("{}k", plan.audio_bitrate_kbps.max(32)));
        push(&mut a, "-ar");
        a.push(plan.audio_sample_rate.max(8000).to_string());
        push(&mut a, "-ac");
        a.push(plan.audio_channels.clamp(1, 8).to_string());
    }
    push(&mut a, "-c:v");
    a.push(plan.encoder.clone());
    if plan.encoder == "libx264" || plan.encoder == "libx265" {
        push(&mut a, "-preset");
        push(&mut a, "veryfast");
        push(&mut a, "-tune");
        push(&mut a, "zerolatency");
    }
    let mut vf: Vec<String> = Vec::new();
    if plan.width > 0 && plan.height > 0 {
        vf.push(format!("scale={}:{}", plan.width, plan.height));
    }
    vf.push("format=yuv420p".to_string());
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
            if let Some(dir) = &plan.hls_dir {
                push(&mut a, "-hls_segment_filename");
                a.push(format!(
                    "{}/segment_%03d.ts",
                    ffmpeg_local_path(dir.trim_end_matches(['/', '\\']))
                ));
            }
            a.push(ffmpeg_local_path(&plan.output_target));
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

struct Publisher {
    child: Child,
    stderr: Arc<Mutex<Vec<String>>>,
    stderr_thread: Option<JoinHandle<()>>,
    _permit: Option<JobPermit>,
    stop_timeout_ms: u64,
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
        let record = record_from_plan(&plan, &args, &bin, now_ms, Some(pid));
        self.records.insert(plan.destination.clone(), record.clone());
        self.active.insert(
            plan.destination.clone(),
            Publisher {
                child,
                stderr: stderr_buf,
                stderr_thread,
                _permit: Some(permit),
                stop_timeout_ms: publish_stop_timeout_ms(),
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

    /// Reap publishers that exited on their own. An unexpected failure updates
    /// the record and stops the matching active broadcast.
    pub fn reconcile(&mut self, now_ms: u64, mut outputs: Option<&mut crate::outputs::OutputState>) {
        let keys = self.active_keys();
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
            self.records.insert(dest.clone(), rec.clone());
            self.push_history(rec);
            drop(publisher);
            if let Some(out) = outputs.as_deref_mut() {
                if out.active_stream_destination.as_deref() == Some(dest.as_str()) {
                    out.stop_broadcast();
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

        let p = plan_publish(&entry("rtmp", "rtmp://studio/live/key", "rtmp://studio/live"), Some(&preset), &src).unwrap();
        assert_eq!(p.output_format, "flv");
        assert_eq!(p.output_target, "rtmp://studio/live/key");
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "flv"));
        assert_eq!(args.last().map(String::as_str), Some("rtmp://studio/live/key"));
        assert!(args.iter().any(|a| a == "libx264"));
        assert!(args.iter().any(|a| a == "veryfast"));
        assert!(args.iter().any(|a| a.contains("scale=1920:1080")));
        assert!(args.iter().any(|a| a == "-re"));
        assert!(args.iter().any(|a| a == "-stream_loop"));

        let p = plan_publish(&entry("rtmps", "rtmps://studio/live/key", "rtmps://studio/live"), Some(&preset), &src).unwrap();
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
            let p = plan_publish(&e, Some(&preset), &src).unwrap();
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
    fn plan_local_hls_and_unsupported_protocols() {
        let src = temp_file("hls_source.mp4");
        let preset = builtin_by_id("h264-480p30-1500").unwrap();

        let p = plan_publish(
            &entry("hls", "C:/out/live/index.m3u8", "C:/out/live/index.m3u8"),
            Some(&preset),
            &src,
        )
        .unwrap();
        assert_eq!(p.output_format, "hls");
        assert_eq!(p.output_target, "C:/out/live/index.m3u8");
        assert_eq!(p.hls_dir.as_deref(), Some("C:/out/live"));
        let args = ffmpeg_args(&p);
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "hls"));
        assert!(args.iter().any(|a| a.contains("segment_%03d.ts")));
        assert_eq!(args.last().map(String::as_str), Some("C:/out/live/index.m3u8"));

        let p = plan_publish(&entry("hls", "C:/out/hlsdir", "C:/out/hlsdir"), Some(&preset), &src).unwrap();
        assert_eq!(p.output_target, "C:/out/hlsdir/index.m3u8");
        assert_eq!(p.hls_dir.as_deref(), Some("C:/out/hlsdir"));

        // Legacy custom protocol with .m3u8 destination infers local HLS.
        let mut legacy = entry("custom", "C:/out/legacy/stream.m3u8", "C:/out/legacy/stream.m3u8");
        legacy.name = String::new();
        let p = plan_publish(&legacy, Some(&preset), &src).unwrap();
        assert_eq!(p.protocol, "hls");
        assert_eq!(p.output_format, "hls");

        // Remote HLS URL rejected.
        let remote = entry("hls", "https://cdn.example/live/key", "https://cdn.example/live");
        let err = plan_publish(&remote, Some(&preset), &src).unwrap_err();
        assert!(err.contains("remote HLS URL"), "{err}");

        // rtsp / dash / webrtc rejected with clear errors.
        for proto in ["rtsp", "dash", "webrtc"] {
            let e = entry(proto, "rtsp://cam/stream", "rtsp://cam/stream");
            let err = plan_publish(&e, Some(&preset), &src).unwrap_err();
            assert!(err.contains("live publish is not supported for protocol"), "{proto}: {err}");
            assert!(err.contains(proto), "{proto}: {err}");
        }
        // Missing source / missing preset codec validation.
        let err = plan_publish(&entry("rtmp", "rtmp://studio/live", "rtmp://studio/live"), Some(&preset), "").unwrap_err();
        assert!(err.contains("'source' is required"), "{err}");
        let err = plan_publish(&entry("rtmp", "rtmp://studio/live", "rtmp://studio/live"), Some(&preset), "C:/definitely/missing.mp4").unwrap_err();
        assert!(err.contains("publish source not found"), "{err}");
        let vp9 = builtin_by_id("webrtc-720p30-2500").unwrap();
        let err = plan_publish(&entry("rtmp", "rtmp://studio/live", "rtmp://studio/live"), Some(&vp9), &src).unwrap_err();
        assert!(err.contains("H.264 or HEVC"), "{err}");
        let _ = std::fs::remove_file(&src);
    }

    #[test]
    fn audio_selection_and_warnings_are_reflected_in_args() {
        let src = temp_file("audio_source.mp4");
        let preset = default_preset();
        let mut e = entry("udp", "udp://239.0.0.1:5000", "udp://239.0.0.1:5000");
        e.audio_track = "track:2".into();
        e.audio_track_map = "1:0,2:1".into();
        e.captions_cea608 = true;
        e.stream_delay_ms = 2500;
        let p = plan_publish(&e, Some(&preset), &src).unwrap();
        let args = ffmpeg_args(&p);
        let pos = args.iter().position(|a| a == "-map").unwrap();
        assert_eq!(args[pos + 1], "0:v:0");
        assert_eq!(args[pos + 2], "-map");
        assert_eq!(args[pos + 3], "0:a:1?");
        assert!(p.warnings.iter().any(|w| w.contains("CEA-608/708")));
        assert!(p.warnings.iter().any(|w| w.contains("Stream delay")));
        assert!(p.warnings.iter().any(|w| w.contains("audio track maps")));

        e.audio_track = "none".into();
        let p = plan_publish(&e, Some(&preset), &src).unwrap();
        assert!(ffmpeg_args(&p).iter().any(|a| a == "-an"));
        let _ = std::fs::remove_file(&src);
    }
}
