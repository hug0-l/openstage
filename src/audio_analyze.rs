//! Real audio/media analysis wired into the meter ballistics and the A/V
//! latency governor.
//!
//! * `.wav` files are parsed natively in pure Rust (PCM 8/16/24/32-bit and
//!   IEEE float 32/64-bit, any channel count / sample rate).
//! * Any other media file is decoded to PCM `s16le` with `ffmpeg` (optional;
//!   a missing binary or a decode failure returns a descriptive error).
//! * The decoded samples are split into fixed-duration blocks (default 10 ms).
//!   The per-block peak amplitude feeds one [`AudioMeter`] per channel with
//!   timestamps derived from the real sample clock, and the real block
//!   timestamps/buffered durations are pushed into the governor's queue window
//!   before one `check_and_adjust` step so the residual is computed from
//!   actual queue data.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::audio_meter::AudioMeter;

pub const DEFAULT_BLOCK_MS: f64 = 10.0;
/// Maximum number of timeline entries returned per channel.
pub const MAX_TIMELINE_BLOCKS: usize = 4000;

fn ffmpeg_bin() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
}

fn ffprobe_bin() -> String {
    std::env::var("FFPROBE_BIN").unwrap_or_else(|_| "ffprobe".to_string())
}

/// Decoded, de-interleaved audio in the range roughly `[-1, 1]`.
#[derive(Debug, Clone)]
pub struct DecodedAudio {
    /// `"wav"` for the native parser, `"ffmpeg"` for the external decoder.
    pub format: &'static str,
    pub sample_rate: u32,
    pub channels: usize,
    /// One `Vec<f32>` per channel (all channels share the same length).
    pub samples: Vec<Vec<f32>>,
}

impl DecodedAudio {
    pub fn frames(&self) -> usize {
        self.samples.first().map(Vec::len).unwrap_or(0)
    }

    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames() as f64 / self.sample_rate as f64
        }
    }

    pub fn duration_ms(&self) -> i64 {
        if self.sample_rate == 0 {
            0
        } else {
            (self.frames() as i64 * 1000) / self.sample_rate as i64
        }
    }
}

fn le_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn le_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Parse a RIFF/WAVE file into per-channel `f32` samples (pure Rust).
pub fn parse_wav(bytes: &[u8]) -> Result<DecodedAudio, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("invalid WAV: missing RIFF/WAVE header".into());
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, usize, u32, u16)> = None; // (format tag, channels, sample rate, bits)
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = le_u32(bytes, pos + 4) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err("invalid WAV: fmt chunk too short".into());
            }
            let mut tag = le_u16(body, 0);
            let channels = le_u16(body, 2) as usize;
            let sample_rate = le_u32(body, 4);
            let bits = le_u16(body, 14);
            // WAVE_FORMAT_EXTENSIBLE carries the real format tag in the GUID prefix.
            if tag == 0xFFFE && body.len() >= 26 {
                tag = le_u16(body, 24);
            }
            fmt = Some((tag, channels, sample_rate, bits));
        } else if id == b"data" {
            data = Some(body);
        }
        pos = body_start.saturating_add(size).saturating_add(size & 1);
    }
    let (tag, channels, sample_rate, bits) = fmt.ok_or("invalid WAV: missing fmt chunk")?;
    let data = data.ok_or("invalid WAV: missing data chunk")?;
    if channels == 0 || channels > 64 {
        return Err(format!("invalid WAV: unsupported channel count {channels}"));
    }
    if sample_rate == 0 || sample_rate > 768_000 {
        return Err(format!("invalid WAV: unsupported sample rate {sample_rate}"));
    }
    let bytes_per_sample = match (tag, bits) {
        (1, 8) => 1usize,
        (1, 16) => 2,
        (1, 24) => 3,
        (1, 32) => 4,
        (3, 32) => 4,
        (3, 64) => 8,
        _ => return Err(format!("invalid WAV: unsupported format tag {tag} / {bits} bits")),
    };
    let frame_bytes = bytes_per_sample * channels;
    let frames = data.len() / frame_bytes;
    let mut samples: Vec<Vec<f32>> = (0..channels).map(|_| Vec::with_capacity(frames)).collect();
    for f in 0..frames {
        for (c, ch) in samples.iter_mut().enumerate() {
            let off = f * frame_bytes + c * bytes_per_sample;
            let s = &data[off..off + bytes_per_sample];
            let v = match (tag, bits) {
                (1, 8) => (s[0] as f32 - 128.0) / 128.0,
                (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
                (1, 24) => {
                    let raw = ((s[2] as i32) << 24 | (s[1] as i32) << 16 | (s[0] as i32) << 8) >> 8;
                    raw as f32 / 8_388_608.0
                }
                (1, 32) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
                (3, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                (3, 64) => f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as f32,
                _ => 0.0,
            };
            ch.push(v);
        }
    }
    Ok(DecodedAudio { format: "wav", sample_rate, channels, samples })
}

fn is_wav_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("wav"))
        .unwrap_or(false)
}

fn wav_magic(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut head = [0u8; 12];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE"
}

/// Probe `(channels, sample_rate)` of the first audio stream with ffprobe.
fn probe_audio_params(path: &Path) -> Option<(u32, u32)> {
    let out = Command::new(ffprobe_bin())
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=channels,sample_rate", "-of", "csv=p=0:s=,", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    let mut parts = line.trim().split(',');
    let channels: u32 = parts.next()?.trim().parse().ok()?;
    let rate: u32 = parts.next()?.trim().parse().ok()?;
    if channels == 0 || rate == 0 {
        None
    } else {
        Some((channels, rate))
    }
}

/// Probe the duration in seconds of a media file with ffprobe.
pub fn probe_media_duration(path: &Path) -> Option<f64> {
    let out = Command::new(ffprobe_bin())
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let value: f64 = text.trim().parse().ok()?;
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

/// Decode any ffmpeg-readable media file to PCM `s16le` over a pipe.
/// `channels`/`sample_rate` override the probed/first-stream values.
pub fn decode_with_ffmpeg(
    path: &Path,
    channels: Option<u32>,
    sample_rate: Option<u32>,
) -> Result<DecodedAudio, String> {
    let probed = if channels.is_none() || sample_rate.is_none() {
        probe_audio_params(path)
    } else {
        None
    };
    let ch = channels
        .or_else(|| probed.map(|p| p.0))
        .unwrap_or(2)
        .clamp(1, 64);
    let sr = sample_rate
        .or_else(|| probed.map(|p| p.1))
        .unwrap_or(48_000)
        .clamp(1, 768_000);
    let output = Command::new(ffmpeg_bin())
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-vn",
            "-f",
            "s16le",
            "-acodec",
            "pcm_s16le",
            "-ac",
            &ch.to_string(),
            "-ar",
            &sr.to_string(),
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            format!(
                "ffmpeg is not available ({e}); install ffmpeg or set FFMPEG_BIN, or analyze a .wav file"
            )
        })?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg decode failed: {}", err.trim()));
    }
    if output.stdout.len() < 2 {
        return Err("ffmpeg decode produced no audio samples".into());
    }
    let channels_usize = ch as usize;
    let mut samples: Vec<Vec<f32>> = (0..channels_usize).map(|_| Vec::new()).collect();
    let frames = output.stdout.len() / 2 / channels_usize;
    for v in samples.iter_mut() {
        v.reserve(frames);
    }
    for (i, pair) in output.stdout.chunks_exact(2).enumerate() {
        let s = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
        samples[i % channels_usize].push(s);
    }
    Ok(DecodedAudio { format: "ffmpeg", sample_rate: sr, channels: channels_usize, samples })
}

/// Load audio from `path`: native WAV parser first (by extension or magic),
/// ffmpeg decode otherwise.
pub fn load_audio(
    path: &Path,
    channels: Option<u32>,
    sample_rate: Option<u32>,
) -> Result<DecodedAudio, String> {
    if !path.is_file() {
        return Err(format!("audio file not found: {}", path.display()));
    }
    if is_wav_path(path) || wav_magic(path) {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        return parse_wav(&bytes);
    }
    decode_with_ffmpeg(path, channels, sample_rate)
}

/// Per-block meter state captured for a channel.
#[derive(Debug, Clone)]
pub struct BlockLevel {
    pub ts_ns: i64,
    pub amplitude: f64,
    pub clamped_db: f64,
    pub smoothed: f64,
    pub peak: f64,
    pub dirty: bool,
}

/// Analysis result for one channel.
#[derive(Debug, Clone)]
pub struct ChannelAnalysis {
    pub channel: usize,
    pub meter: AudioMeter,
    pub blocks: usize,
    pub max_linear: f64,
    pub rms_linear: f64,
    pub max_clamped_db: f64,
    pub timeline: Vec<BlockLevel>,
    pub timeline_truncated: bool,
    /// Peak amplitude of the last block (final input level).
    pub last_amplitude: f64,
}

impl ChannelAnalysis {
    pub fn to_json(&self, include_timeline: bool) -> Value {
        let timeline: Vec<Value> = self
            .timeline
            .iter()
            .map(|b| {
                json!({
                    "ts_ns": b.ts_ns,
                    "amplitude": b.amplitude,
                    "clamped_db": b.clamped_db,
                    "smoothed": b.smoothed,
                    "peak": b.peak,
                    "dirty": b.dirty,
                })
            })
            .collect();
        let mut v = json!({
            "channel": self.channel,
            "blocks": self.blocks,
            "max_linear": self.max_linear,
            "rms_linear": self.rms_linear,
            "max_clamped_db": self.max_clamped_db,
            "last_amplitude": self.last_amplitude,
            "clamped_db": self.meter.clamped_db,
            "smoothed": self.meter.smoothed,
            "peak": self.meter.peak,
            "peak_db": self.meter.peak_db,
            "format_db": AudioMeter::format_db(self.meter.peak_db),
            "anchor_ts_ns": self.meter.anchor_ts_ns,
            "peak_ts_ns": self.meter.peak_ts_ns,
            "dirty_min": self.meter.dirty_min,
            "dirty_max": self.meter.dirty_max,
        });
        if include_timeline {
            if let Some(o) = v.as_object_mut() {
                o.insert("timeline".into(), Value::Array(timeline));
                o.insert("timeline_truncated".into(), json!(self.timeline_truncated));
            }
        }
        v
    }
}

/// Result of analyzing a decoded audio file.
#[derive(Debug, Clone)]
pub struct AudioAnalysis {
    pub format: &'static str,
    pub sample_rate: u32,
    pub channels: usize,
    pub frames: usize,
    pub duration_secs: f64,
    pub block_ms: f64,
    pub block_frames: usize,
    pub blocks: usize,
    /// Per-block timestamp deltas in microseconds pushed into the governor queue.
    pub queue_samples_us: Vec<i64>,
    pub start_ns: i64,
    pub end_ns: i64,
    pub per_channel: Vec<ChannelAnalysis>,
}

impl AudioAnalysis {
    /// Average buffered block duration (µs) = governor `queued_us` input.
    pub fn queued_avg_us(&self) -> i64 {
        if self.queue_samples_us.is_empty() {
            0
        } else {
            self.queue_samples_us.iter().sum::<i64>() / self.queue_samples_us.len() as i64
        }
    }

    pub fn to_json(&self, include_timeline: bool) -> Value {
        json!({
            "format": self.format,
            "sample_rate": self.sample_rate,
            "channels": self.channels,
            "frames": self.frames,
            "duration_secs": self.duration_secs,
            "duration_ms": (self.duration_secs * 1000.0).round() as i64,
            "block_ms": self.block_ms,
            "block_frames": self.block_frames,
            "blocks": self.blocks,
            "start_ns": self.start_ns,
            "end_ns": self.end_ns,
            "queue_samples": self.queue_samples_us.len(),
            "queued_avg_us": self.queued_avg_us(),
            "meters": self.per_channel.iter().map(|c| c.to_json(include_timeline)).collect::<Vec<_>>(),
        })
    }
}

/// Analyze decoded audio: run one [`AudioMeter`] per channel over the
/// per-block peak amplitude and collect the real block timestamps.
pub fn analyze_decoded(
    decoded: &DecodedAudio,
    start_ns: i64,
    block_ms: f64,
    min_db: f64,
    max_db: f64,
) -> Result<AudioAnalysis, String> {
    if !(block_ms.is_finite() && block_ms > 0.0 && block_ms <= 1000.0) {
        return Err("block_ms must be > 0 and <= 1000".into());
    }
    if !min_db.is_finite() || !max_db.is_finite() || max_db <= min_db {
        return Err("max_db must be greater than min_db".into());
    }
    if decoded.frames() == 0 || decoded.channels == 0 {
        return Err("audio has no samples".into());
    }
    let sr = decoded.sample_rate as f64;
    let block_frames = ((sr * block_ms / 1000.0).round() as usize).max(1);
    let frames = decoded.frames();
    let blocks = frames.div_ceil(block_frames);
    let ts_for_block = |b: usize| -> i64 {
        let sample_index = (b * block_frames) as i128;
        start_ns.saturating_add((sample_index * 1_000_000_000i128 / decoded.sample_rate as i128) as i64)
    };
    let end_ns = start_ns.saturating_add((frames as i128 * 1_000_000_000i128 / decoded.sample_rate as i128) as i64);

    let mut queue_samples_us: Vec<i64> = Vec::new();
    for b in 1..blocks {
        let delta_ns = ts_for_block(b).saturating_sub(ts_for_block(b - 1));
        queue_samples_us.push(delta_ns / 1000);
    }

    let mut per_channel = Vec::with_capacity(decoded.channels);
    for (c, samples) in decoded.samples.iter().enumerate() {
        let mut meter = AudioMeter::new(min_db, max_db);
        let mut max_linear = 0.0f64;
        let mut sum_sq = 0.0f64;
        let mut max_clamped_db = f64::NEG_INFINITY;
        let mut timeline: Vec<BlockLevel> = Vec::new();
        let mut timeline_truncated = false;
        let mut last_amplitude = 0.0;
        for b in 0..blocks {
            let start = b * block_frames;
            let end = (start + block_frames).min(frames);
            let mut peak = 0.0f64;
            for &s in &samples[start..end] {
                let a = (s as f64).abs();
                if a > peak {
                    peak = a;
                }
                sum_sq += (s as f64) * (s as f64);
            }
            if peak > max_linear {
                max_linear = peak;
            }
            last_amplitude = peak;
            let ts = ts_for_block(b);
            let dirty = meter.update(peak, ts);
            if meter.clamped_db > max_clamped_db {
                max_clamped_db = meter.clamped_db;
            }
            if timeline.len() < MAX_TIMELINE_BLOCKS {
                timeline.push(BlockLevel {
                    ts_ns: ts,
                    amplitude: peak,
                    clamped_db: meter.clamped_db,
                    smoothed: meter.smoothed,
                    peak: meter.peak,
                    dirty,
                });
            } else if dirty {
                timeline_truncated = true;
            }
        }
        if !max_clamped_db.is_finite() {
            max_clamped_db = min_db;
        }
        let rms = (sum_sq / frames as f64).sqrt();
        per_channel.push(ChannelAnalysis {
            channel: c,
            meter,
            blocks,
            max_linear,
            rms_linear: rms,
            max_clamped_db,
            timeline,
            timeline_truncated,
            last_amplitude,
        });
    }
    Ok(AudioAnalysis {
        format: decoded.format,
        sample_rate: decoded.sample_rate,
        channels: decoded.channels,
        frames,
        duration_secs: decoded.duration_secs(),
        block_ms,
        block_frames,
        blocks,
        queue_samples_us,
        start_ns,
        end_ns,
        per_channel,
    })
}

/// Convenience: load and analyze a file.
pub fn analyze_file(
    path: &Path,
    start_ns: i64,
    block_ms: f64,
    min_db: f64,
    max_db: f64,
    channels: Option<u32>,
    sample_rate: Option<u32>,
) -> Result<AudioAnalysis, String> {
    let decoded = load_audio(path, channels, sample_rate)?;
    analyze_decoded(&decoded, start_ns, block_ms, min_db, max_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(channels: u16, rate: u32, samples: &[Vec<f32>]) -> Vec<u8> {
        let frames = samples[0].len();
        let data_len = frames * channels as usize * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());
        for f in 0..frames {
            for ch in samples {
                let v = (ch[f].clamp(-1.0, 1.0) * 32767.0).round() as i16;
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    fn tone(rate: u32, secs: f64, freq: f64, amp: f32) -> Vec<f32> {
        let n = (rate as f64 * secs) as usize;
        (0..n)
            .map(|i| amp * (2.0 * std::f64::consts::PI * freq * i as f64 / rate as f64).sin() as f32)
            .collect()
    }

    #[test]
    fn parses_pcm_wav_and_analysis_ballistics() {
        let rate = 48_000u32;
        let mut mono = tone(rate, 0.3, 1000.0, 0.5);
        mono.extend(std::iter::repeat(0.0f32).take((rate as f64 * 0.5) as usize));
        let wav = write_wav(1, rate, &[mono]);
        let decoded = parse_wav(&wav).unwrap();
        assert_eq!(decoded.sample_rate, rate);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.frames(), 38_400);
        let a = analyze_decoded(&decoded, 0, 10.0, -60.0, 0.0).unwrap();
        assert_eq!(a.blocks, 80);
        assert_eq!(a.queued_avg_us(), 10_000);
        let ch = &a.per_channel[0];
        assert!((ch.max_linear - 0.5).abs() < 0.01, "{}", ch.max_linear);
        let expected_db = 20.0 * 0.5f64.log10();
        assert!((ch.max_clamped_db - expected_db).abs() < 0.05, "{}", ch.max_clamped_db);
        // Final silence block: smoothed decayed to 0, peak still held above 0.89.
        assert_eq!(ch.meter.smoothed, 0.0);
        assert!(ch.meter.peak > 0.89, "{}", ch.meter.peak);
        // Timeline: 100 ms after the tone ends the level fell by 0.2 (2.0/s).
        let tone_end = ch.timeline[29].smoothed;
        let after_100ms = ch.timeline[39].smoothed;
        assert!((tone_end - 0.2 - after_100ms).abs() < 1e-6, "{tone_end} {after_100ms}");
    }

    #[test]
    fn stereo_channels_are_independent_and_errors_are_reported() {
        let rate = 44_100u32;
        let left = tone(rate, 0.2, 440.0, 0.5);
        let right = vec![0.0f32; left.len()];
        let wav = write_wav(2, rate, &[left, right]);
        let decoded = parse_wav(&wav).unwrap();
        let a = analyze_decoded(&decoded, 1_000_000_000, 10.0, -60.0, 0.0).unwrap();
        assert_eq!(a.per_channel.len(), 2);
        assert!(a.per_channel[0].meter.peak > 0.85);
        assert_eq!(a.per_channel[1].meter.peak, 0.0);
        assert_eq!(a.per_channel[1].meter.clamped_db, -60.0);
        assert!(parse_wav(b"not a wav").is_err());
        let bad_fmt = {
            let mut b = wav.clone();
            // corrupt the data chunk id so no data chunk is found
            let pos = b.windows(4).position(|w| w == b"data").unwrap();
            b[pos..pos + 4].copy_from_slice(b"junk");
            b
        };
        assert!(parse_wav(&bad_fmt).is_err());
        assert!(analyze_decoded(&decoded, 0, 0.0, -60.0, 0.0).is_err());
    }
}
