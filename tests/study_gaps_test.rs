//! Wiring tests for the remaining OpenStage specimen gaps:
//! real audio analysis -> meter ballistics + latency governor, stinger timing
//! semantics, transition-bank document save/load, program compositor wired to
//! output actions, multistream HTTP transport/persistence, and GUI hooks.
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use openstage_core::http_server::{ServerConfig, ServerState};
use openstage_core::settings::Settings;
use openstage_core::Document;
use serde_json::{json, Value};

/// Serialises tests that temporarily set `OPENSTAGE_ENCODER_PRESETS_PATH`.
static PRESET_ENV_LOCK: Mutex<()> = Mutex::new(());

/// Points custom-preset persistence at a private temp file for one test and
/// restores the previous environment on drop.
struct PresetEnvGuard {
    dir: PathBuf,
    prev: Option<std::ffi::OsString>,
}

impl PresetEnvGuard {
    fn new(name: &str) -> Self {
        let dir = tmp_dir(name);
        let prev = std::env::var_os(openstage_core::encoder_catalog::PRESET_PATH_ENV);
        std::env::set_var(
            openstage_core::encoder_catalog::PRESET_PATH_ENV,
            dir.join("encoder-presets.json"),
        );
        Self { dir, prev }
    }
}

impl Drop for PresetEnvGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(openstage_core::encoder_catalog::PRESET_PATH_ENV, v),
            None => std::env::remove_var(openstage_core::encoder_catalog::PRESET_PATH_ENV),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg").args(["-version"]).output().map(|o| o.status.success()).unwrap_or(false)
}

fn tmp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("openstage_gaps_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn post(state: &mut ServerState, target: &str, body: Value) -> (u16, Value) {
    let resp = state.handle_request("POST", target, body.to_string().as_bytes());
    let v: Value = serde_json::from_str(&resp.text()).unwrap_or(Value::Null);
    (resp.status, v)
}

fn get(state: &mut ServerState, target: &str) -> (u16, Value) {
    let resp = state.handle_request("GET", target, &[]);
    let v: Value = serde_json::from_str(&resp.text()).unwrap_or(Value::Null);
    (resp.status, v)
}

/// Pure-Rust PCM s16le WAV writer used by the audio tests.
fn write_wav(path: &Path, rate: u32, channels: &[Vec<f32>]) {
    let nch = channels.len() as u16;
    let frames = channels[0].len();
    let data_len = frames * channels.len() * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&nch.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * nch as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(nch * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for f in 0..frames {
        for ch in channels {
            let v = (ch[f].clamp(-1.0, 1.0) * 32767.0).round() as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    std::fs::write(path, out).unwrap();
}

fn sine(rate: u32, secs: f64, freq: f64, amp: f32) -> Vec<f32> {
    let n = (rate as f64 * secs) as usize;
    (0..n)
        .map(|i| amp * (2.0 * std::f64::consts::PI * freq * i as f64 / rate as f64).sin() as f32)
        .collect()
}

#[test]
fn wav_analysis_feeds_meter_ballistics_and_latency_governor() {
    let dir = tmp_dir("audio_wav");
    let wav = dir.join("tone_then_silence.wav");
    let rate = 48_000u32;
    let mut mono = sine(rate, 0.3, 1000.0, 0.5);
    mono.extend(std::iter::repeat(0.0f32).take(rate as usize / 2)); // 0.5 s silence
    write_wav(&wav, rate, &[mono]);

    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/audio/analyze",
        json!({
            "path": wav.to_string_lossy(),
            "start_ns": 0,
            "block_ms": 10,
            "include_timeline": true,
            "fixed_latency_seconds": 0.0,
            "maximum_latency_seconds": 1.0
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["ok"], true);
    let a = &v["analysis"];
    assert_eq!(a["format"], "wav");
    assert_eq!(a["sample_rate"], 48_000);
    assert_eq!(a["channels"], 1);
    assert_eq!(a["frames"], 38_400);
    assert_eq!(a["blocks"], 80);
    assert_eq!(a["queued_avg_us"], 10_000);
    let ch = &a["meters"][0];
    // Real tone peak 0.5 -> -6.02 dB; after silence the smoothed level fell to
    // zero while the peak is still held (> 7.5 s hold window not elapsed).
    let expected_db = 20.0 * 0.5f64.log10();
    assert!((ch["max_clamped_db"].as_f64().unwrap() - expected_db).abs() < 0.05, "{ch}");
    assert!((ch["peak_db"].as_f64().unwrap() - expected_db).abs() < 0.05, "{ch}");
    assert!(ch["peak"].as_f64().unwrap() > 0.89, "{ch}");
    assert_eq!(ch["smoothed"].as_f64().unwrap(), 0.0);
    let timeline = ch["timeline"].as_array().unwrap();
    assert_eq!(timeline.len(), 80);
    // Decay is 2.0 normalised units/s measured from the real sample clock:
    // 100 ms after the tone ends the displayed level is exactly 0.2 lower.
    let at_tone_end = timeline[30]["smoothed"].as_f64().unwrap();
    let at_100ms_later = timeline[40]["smoothed"].as_f64().unwrap();
    assert!((at_tone_end - 0.2 - at_100ms_later).abs() < 1e-6, "{at_tone_end} {at_100ms_later}");
    let ts0 = timeline[0]["ts_ns"].as_i64().unwrap();
    let ts10 = timeline[10]["ts_ns"].as_i64().unwrap();
    assert_eq!(ts0, 0);
    assert_eq!(ts10, 100_000_000);

    // Latency governor: first adjustment commits the full residual computed
    // from the real queue data (applied 66,666 us default - queued 10,000 us).
    let av = &v["avSync"];
    assert_eq!(av["fed"], true);
    assert_eq!(av["result"], "adjusted");
    assert_eq!(av["total_us"], 56_666);
    assert_eq!(av["residual_us"], 56_666);
    assert_eq!(av["queued_avg_us"], 10_000);
    assert_eq!(av["queue_sample_count"], 51);
    assert_eq!(av["applied_latency_us"], 66_666);
    assert_eq!(av["adjustments"], 1);
    assert_eq!(av["state"]["nodes"]["main"], 56_666);
    assert_eq!(av["state"]["primary_accumulator"], 56_666);
    assert_eq!(av["state"]["audio_running"], true);

    // State routes expose the analyzed meters and governor state.
    let (st, meters) = get(&mut state, "/api/v1/audio/meters");
    assert_eq!(st, 200);
    assert_eq!(meters["channelCount"], 1);
    assert_eq!(meters["channels"][0]["peak_db"].as_f64().unwrap().round(), -6.0);
    let (_, sync) = get(&mut state, "/api/v1/av-sync");
    assert_eq!(sync["adjustments"], 1);
    assert_eq!(sync["queued_avg_us"], 0); // queue consumed by the commit
    let (_, last) = get(&mut state, "/api/v1/audio/analysis");
    assert_eq!(last["analysis"]["format"], "wav");

    // Second analysis of the same file: now adjustments=1, the residual is
    // within the 0.1 s tolerance, so no second commit happens.
    let (st, v2) = post(
        &mut state,
        "/api/v1/actions/audio-analyze",
        json!({ "path": wav.to_string_lossy(), "start_ns": 0, "fixed_latency_seconds": 0.0 }),
    );
    assert_eq!(st, 200, "{v2}");
    assert_eq!(v2["avSync"]["result"], "within_tolerance");
    assert_eq!(v2["avSync"]["total_us"], 56_666);
    assert_eq!(v2["avSync"]["adjustments"], 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stereo_wav_and_video_timestamp_warning_and_errors() {
    let dir = tmp_dir("audio_stereo");
    let rate = 44_100u32;
    let left = sine(rate, 0.2, 440.0, 0.5);
    let right = vec![0.0f32; left.len()];
    let wav = dir.join("stereo.wav");
    write_wav(&wav, rate, &[left, right]);

    // Fresh state so the warning latch starts clear; video_timestamp_ms=400
    // vs measured 200 ms audio => delta_us = -200,000 (video leads audio).
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/audio/analyze",
        json!({
            "path": wav.to_string_lossy(),
            "start_ns": 0,
            "video_timestamp_ms": 400,
            "fixed_latency_ms": 100
        }),
    );
    assert_eq!(st, 200, "{v}");
    let a = &v["analysis"];
    assert_eq!(a["channels"], 2);
    assert_eq!(a["meters"].as_array().unwrap().len(), 2);
    let left_peak_db = a["meters"][0]["peak_db"].as_f64().unwrap();
    assert!((left_peak_db - (-6.02)).abs() < 0.1, "{left_peak_db}");
    assert_eq!(a["meters"][1]["peak_db"], -60.0);
    assert_eq!(a["meters"][1]["peak"], 0.0);
    let av = &v["avSync"];
    assert_eq!(av["delta_us"], -200_000);
    assert_eq!(av["video_leads_us"], -200_000);
    assert_eq!(av["state"]["warning_latched"], true);
    assert_eq!(av["applied_latency_us"], 100_000);
    // Residual = applied 100,000 - queued 10,000 = 90,000 us.
    assert_eq!(av["result"], "adjusted");
    assert_eq!(av["total_us"], 90_000);
    assert!(av["events"].as_array().unwrap().iter().any(|e| e == "warning:p_audio_video_timestamp_diff"));
    assert!(av["events"].as_array().unwrap().iter().any(|e| e.as_str().unwrap_or("").contains("Video Leads Audio 0.20")));
    let (_, meters) = get(&mut state, "/api/v1/audio/meters");
    assert_eq!(meters["channelCount"], 2);

    // Malformed WAV: native parser rejects it with a clear message.
    let bad_wav = dir.join("bad.wav");
    std::fs::write(&bad_wav, b"this is not a wave file at all").unwrap();
    let (st, v) = post(&mut state, "/api/v1/audio/analyze", json!({"path": bad_wav.to_string_lossy()}));
    assert_eq!(st, 400);
    assert!(v["error"].as_str().unwrap().contains("invalid WAV"), "{v}");

    // Non-WAV media with undecodable content: graceful ffmpeg/decode error.
    let bad_media = dir.join("not_media.bin");
    std::fs::write(&bad_media, b"\x00\x01\x02definitely not a media file").unwrap();
    let (st, v) = post(&mut state, "/api/v1/audio/analyze", json!({"path": bad_media.to_string_lossy()}));
    assert_eq!(st, 400);
    assert!(v["error"].as_str().unwrap().contains("ffmpeg"), "{v}");

    // Missing file and missing path validation.
    let (st, _) = post(&mut state, "/api/v1/audio/analyze", json!({"path": dir.join("nope.wav").to_string_lossy()}));
    assert_eq!(st, 400);
    let (st, _) = post(&mut state, "/api/v1/audio/analyze", json!({}));
    assert_eq!(st, 400);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ffmpeg_decoded_media_feeds_the_same_pipeline() {
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("audio_ffmpeg");
    let rate = 48_000u32;
    let left = sine(rate, 0.2, 1000.0, 0.5);
    let right = vec![0.0f32; left.len()];
    let wav = dir.join("src.wav");
    write_wav(&wav, rate, &[left, right]);
    let m4a = dir.join("src.m4a");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&wav)
        .args(["-c:a", "aac", "-b:a", "192k"])
        .arg(&m4a)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg could not encode the test clip");
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/audio/analyze",
        json!({"path": m4a.to_string_lossy(), "start_ns": 0, "channels": 2, "sample_rate": 48000, "fixed_latency_seconds": 0.0}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["analysis"]["format"], "ffmpeg");
    assert_eq!(v["analysis"]["channels"], 2);
    let left_peak = v["analysis"]["meters"][0]["peak"].as_f64().unwrap();
    let right_peak = v["analysis"]["meters"][1]["peak"].as_f64().unwrap();
    assert!(left_peak > 0.35, "{left_peak}");
    assert!(left_peak <= 1.0);
    // The lossy codec may add tiny artifacts to the silent channel, but the
    // driven channel must clearly dominate.
    assert!(right_peak < left_peak * 0.25, "left={left_peak} right={right_peak}");
    assert_eq!(v["avSync"]["queued_avg_us"], 10_000);
    assert_eq!(v["avSync"]["result"], "adjusted");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn transition_bank_persists_in_document_save_and_load() {
    let dir = tmp_dir("transition_bank");
    let wcst = dir.join("show.wcst");
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    // Defaults are merged into saved documents: three SMOOTH slots, no
    // transition_selected attribute.
    let default_text = Document::new().to_wcst_string();
    assert!(default_text.contains("transition_0_unique_id=\"-- SMOOTH --\""), "{default_text}");
    assert!(default_text.contains("transition_2_unique_id=\"-- SMOOTH --\""));
    assert!(!default_text.contains("transition_selected"));

    let (st, v) = post(
        &mut state,
        "/api/v1/transition-bank",
        json!({"unique_ids": ["-- SMOOTH --", "-- CUT --", "custom_stinger"], "selected": 2}),
    );
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(&mut state, "/api/v1/actions/save", json!({"path": wcst.to_string_lossy()}));
    assert_eq!(st, 200, "{v}");
    let text = std::fs::read_to_string(&wcst).unwrap();
    assert!(text.contains("transition_0_unique_id=\"-- SMOOTH --\""), "{text}");
    assert!(text.contains("transition_1_unique_id=\"-- CUT --\""), "{text}");
    assert!(text.contains("transition_2_unique_id=\"custom_stinger\""), "{text}");
    assert!(text.contains("transition_selected=\"2\""), "{text}");

    // Fresh server state loads the bank from the reopened document.
    let mut state2 = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(&mut state2, "/api/v1/actions/open", json!({"path": wcst.to_string_lossy()}));
    assert_eq!(st, 200, "{v}");
    let (_, bank) = get(&mut state2, "/api/v1/transition-bank");
    assert_eq!(bank["unique_ids"], json!(["-- SMOOTH --", "-- CUT --", "custom_stinger"]));
    assert_eq!(bank["selected"], 2);
    assert_eq!(bank["selected_id"], "custom_stinger");
    assert_eq!(bank["document_fields"]["transition_1_unique_id"], "-- CUT --");
    assert_eq!(bank["document_fields"]["transition_selected"], 2);

    // Selecting slot 1 (default) omits transition_selected on the next save.
    let (st, _) = post(&mut state2, "/api/v1/transition-bank", json!({"selected": 1}));
    assert_eq!(st, 200);
    let (st, _) = post(&mut state2, "/api/v1/actions/save", json!({}));
    assert_eq!(st, 200);
    let text2 = std::fs::read_to_string(&wcst).unwrap();
    assert!(!text2.contains("transition_selected"), "{text2}");
    assert!(text2.contains("transition_2_unique_id=\"custom_stinger\""));
    let _ = std::fs::remove_dir_all(&dir);
}

fn make_png(path: &Path, color: &str) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c={color}:s=80x80"))
        .args(["-frames:v", "1"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn output_actions_invoke_program_compositor_when_inputs_configured() {
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("program_wired");
    let red = dir.join("red.png");
    let blue = dir.join("blue.png");
    make_png(&red, "red");
    make_png(&blue, "blue");

    // Error path: configured layer missing -> action fails and broadcast stays off.
    let mut bad_state = ServerState::new(&Settings::default(), ServerConfig::default());
    assert_eq!(post(&mut bad_state, "/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://studio"})).0, 200);
    let (st, v) = post(
        &mut bad_state,
        "/api/v1/actions/output",
        json!({"action": "configure-program", "inputs": [{"path": dir.join("missing.png").to_string_lossy()}]}),
    );
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(&mut bad_state, "/api/v1/actions/output", json!({"action": "start-broadcast", "destination": "rtmp://studio"}));
    assert_eq!(st, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("program render failed"), "{v}");
    let (_, outs) = get(&mut bad_state, "/api/v1/state/outputs");
    assert_eq!(outs["broadcast"], false);

    // Success path: configure layers, start broadcast -> mp4 rendered.
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    assert_eq!(post(&mut state, "/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://studio"})).0, 200);
    let out = dir.join("broadcast_program.mp4");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-program",
            "inputs": [
                {"path": red.to_string_lossy(), "x": 0, "y": 0, "width": 160, "height": 90},
                {"path": blue.to_string_lossy(), "x": 100, "y": 50, "width": 100, "height": 100}
            ],
            "width": 320, "height": 180, "fps": 25, "duration_secs": 0.5,
            "out": out.to_string_lossy()
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["program"]["inputs"].as_array().unwrap().len(), 2);
    assert_eq!(v["program"]["width"], 320);
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "start-broadcast", "destination": "rtmp://studio"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["programRender"]["ok"], true, "{v}");
    assert_eq!(v["programRender"]["triggeredBy"], "start-broadcast");
    assert_eq!(v["programRender"]["layers"], 2);
    assert_eq!(v["programRender"]["out"], out.to_string_lossy().as_ref());
    assert!(v["programRender"]["size_bytes"].as_u64().unwrap() > 1000);
    assert!(out.is_file());
    assert_eq!(v["outputs"]["broadcast"], true);
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "320,180");
    let (_, program) = get(&mut state, "/api/v1/program");
    assert_eq!(program["lastRender"]["out"], out.to_string_lossy().as_ref());
    assert_eq!(program["renderCount"], 1);

    // Stop broadcast does not render; toggle-record start renders to its own out.
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "stop-broadcast"}));
    assert_eq!(st, 200, "{v}");
    assert!(v.get("programRender").is_none());
    let rec_out = dir.join("recording_program.mp4");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "toggle-record", "time_ms": 1000, "out": rec_out.to_string_lossy()}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["programRender"]["ok"], true, "{v}");
    assert_eq!(v["programRender"]["triggeredBy"], "toggle-record");
    assert!(rec_out.is_file());
    assert_eq!(v["outputs"]["recordToDisk"], true);
    // Stopping the recording skips the compositor.
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 1500}));
    assert_eq!(st, 200, "{v}");
    assert!(v.get("programRender").is_none());
    assert_eq!(v["outputs"]["recordToDisk"], false);
    let (_, program) = get(&mut state, "/api/v1/program");
    assert_eq!(program["renderCount"], 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stinger_render_endpoint_validates_timing_and_renders_swap_window() {
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("stinger_http");
    let a = dir.join("a.mp4");
    let b = dir.join("b.mp4");
    for (path, color) in [(&a, "red"), (&b, "blue")] {
        let status = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c={color}:s=160x90:r=25:d=1.0"))
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1.0"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let base = |extra: Value| {
        let mut o = json!({
            "clip_a": a.to_string_lossy(),
            "clip_b": b.to_string_lossy(),
            "out": dir.join("out.mp4").to_string_lossy(),
            "offset_secs": 0.1,
            "duration_secs": 0.4
        });
        for (k, v) in extra.as_object().unwrap() {
            o[k] = v.clone();
        }
        o
    };
    // outOffsetTime <= inOffsetTime is rejected.
    let (st, v) = post(&mut state, "/api/v1/stinger/render", base(json!({"inOffsetTime": 0.5, "outOffsetTime": 0.5})));
    assert_eq!(st, 400);
    assert!(v["error"].as_str().unwrap().contains("must be greater than inOffsetTime"), "{v}");
    // Negative inOffsetTime is rejected.
    let (st, _) = post(&mut state, "/api/v1/stinger/render", base(json!({"inOffsetTime": -0.1, "outOffsetTime": 0.5})));
    assert_eq!(st, 400);
    // outOffsetTime beyond the movie duration is rejected.
    let (st, v) = post(
        &mut state,
        "/api/v1/stinger/render",
        base(json!({"inOffsetTime": 0.1, "outOffsetTime": 0.9, "stinger_movie_duration_secs": 0.6})),
    );
    assert_eq!(st, 400);
    assert!(v["error"].as_str().unwrap().contains("exceeds the stinger movie duration"), "{v}");
    // A stinger movie > 5 s resolves with a non-blocking warning.
    let out_warn = dir.join("warn.mp4");
    let (st, v) = post(
        &mut state,
        "/api/v1/stinger/render",
        base(json!({
            "out": out_warn.to_string_lossy(),
            "stinger_movie": a.to_string_lossy(),
            "inOffsetTime": 0.1,
            "outOffsetTime": 0.4,
            "stinger_movie_duration_secs": 6.0,
            "useAudio": false
        })),
    );
    assert_eq!(st, 200, "{v}");
    let warnings = v["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("may not be suitable")), "{v}");
    assert_eq!(v["swap_time_secs"].as_f64().unwrap(), 0.2);
    assert!(out_warn.is_file());
    // No stinger movie: legacy crossfade path still validates offset/duration.
    let out_plain = dir.join("plain.mp4");
    let (st, v) = post(
        &mut state,
        "/api/v1/stinger/render",
        json!({"clip_a": a.to_string_lossy(), "clip_b": b.to_string_lossy(), "out": out_plain.to_string_lossy(), "offset_secs": 0.2, "duration_secs": 0.3, "use_audio": false}),
    );
    assert_eq!(st, 200, "{v}");
    assert!(v.get("swap_time_secs").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Loopback mock HTTP controller for the multistream transport tests.
fn mock_controller(responses: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<(String, String, String)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut content_len = 0usize;
            let mut head_end: Option<usize> = None;
            loop {
                let n = stream.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if head_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        head_end = Some(pos);
                        let head = String::from_utf8_lossy(&buf[..pos]);
                        content_len = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    v.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                    }
                }
                if let Some(pos) = head_end {
                    if buf.len() >= pos + 4 + content_len {
                        break;
                    }
                }
            }
            let pos = head_end.unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
            let first = head.lines().next().unwrap_or("").to_string();
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let body_text = String::from_utf8_lossy(&buf[(pos + 4).min(buf.len())..]).to_string();
            seen.push((method, path, body_text));
            let resp = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
        seen
    });
    (format!("http://{addr}"), handle)
}

#[test]
fn multistream_http_endpoint_remote_transport_and_persistence() {
    let dir = tmp_dir("multistream_http");
    let settings_path = dir.join("settings.json");

    // Offline state machine through the API + persistence across restarts.
    let mut state = ServerState::with_settings_path(&Settings::default(), ServerConfig::default(), Some(settings_path.clone()));
    let (st, v) = post(&mut state, "/api/v1/multistream", json!({"action": "set_limits", "max_active_destinations": 3}));
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(&mut state, "/api/v1/multistream", json!({"action": "create_session", "session_id": "persist-1", "region": "eu", "url": "cloud://s"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["transport"], "offline");
    assert_eq!(post(&mut state, "/api/v1/multistream", json!({"action": "add_destination", "destination_id": "d1", "rtmp_url": "rtmp://a/live", "rtmp_key": "k"})).0, 200);
    let (st, v) = post(&mut state, "/api/v1/multistream", json!({"action": "start"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["state"]["started"], true);
    assert!(dir.join("multistream.json").is_file());

    let mut state2 = ServerState::with_settings_path(&Settings::default(), ServerConfig::default(), Some(settings_path.clone()));
    let (st, v) = get(&mut state2, "/api/v1/multistream");
    assert_eq!(st, 200);
    assert_eq!(v["state"]["session"], "persist-1");
    assert_eq!(v["state"]["started"], true);
    assert_eq!(v["state"]["destinationsList"].as_array().unwrap().len(), 1);
    assert_eq!(v["state"]["destinationsList"][0]["rtmpUrl"], "rtmp://a/live");
    assert_eq!(v["state"]["maxActiveDestinations"], 3);
    assert_eq!(v["state"]["transport"], "offline");
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "stop"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["state"]["started"], false);
    assert_eq!(v["state"]["destinationsList"][0]["state"], "stopped");

    // Remote HTTP transport against a loopback mock controller.
    let (base, handle) = mock_controller(vec![
        (200, r#"{"ok":true,"sessionId":"remote-1"}"#),
        (200, r#"{"ok":true}"#),
        (200, r#"{"ok":true,"started":true}"#),
        (200, r#"{"ok":true,"stopped":true}"#),
        (200, r#"{"ok":true,"deleted":true}"#),
    ]);
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "set_base_url", "base_url": base}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["state"]["transport"], "http");
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "create_session", "session_id": "remote-1", "region": "us", "url": "cloud://r"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["transport"], "http");
    assert_eq!(v["response"]["sessionId"], "remote-1");
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "add_destination", "destination_id": "r1", "rtmp_url": "rtmp://r/live", "rtmp_key": "rk"}));
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "start"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["state"]["started"], true);
    assert_eq!(v["state"]["activeDestinationsIds"], json!(["r1"]));
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "stop"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["state"]["started"], false);
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "delete"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["state"]["session"], Value::Null);
    let seen = handle.join().unwrap();
    assert_eq!(seen.iter().map(|s| (s.0.as_str(), s.1.as_str())).collect::<Vec<_>>(), vec![
        ("PUT", "/session/remote-1"),
        ("POST", "/session/remote-1/destination"),
        ("POST", "/session/remote-1/start"),
        ("POST", "/session/remote-1/stop"),
        ("DELETE", "/session/remote-1"),
    ]);
    assert!(seen[1].2.contains("\"destinationId\":\"r1\""), "{}", seen[1].2);
    // Transport log is exposed in state JSON.
    let (_, v) = get(&mut state2, "/api/v1/multistream");
    assert_eq!(v["state"]["transportLog"].as_array().unwrap().len(), 5);

    // Server error from the controller returns 502 and does not create the session.
    let (base_bad, handle_bad) = mock_controller(vec![(503, r#"{"error":"controller down"}"#)]);
    assert_eq!(post(&mut state2, "/api/v1/multistream", json!({"action": "set_base_url", "base_url": base_bad})).0, 200);
    let (st, v) = post(&mut state2, "/api/v1/multistream", json!({"action": "create_session", "session_id": "remote-2", "region": "us", "url": "cloud://r"}));
    assert_eq!(st, 502, "{v}");
    assert!(v["error"].as_str().unwrap().contains("HTTP 503"), "{v}");
    assert_eq!(v["state"]["session"], Value::Null);
    handle_bad.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn web_gui_exposes_program_stinger_multistream_and_meter_controls() {
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let resp = state.handle_request("GET", "/", &[]);
    assert_eq!(resp.status, 200);
    let html = resp.text();
    let resp = state.handle_request("GET", "/ui/app.js", &[]);
    assert_eq!(resp.status, 200);
    let js = resp.text();
    for id in [
        "open-studio-tools", "studio-tools-dialog",
        "studio-program-inputs", "studio-program-out", "studio-program-width", "studio-program-height",
        "studio-program-fps", "studio-program-duration", "studio-program-render-btn", "studio-program-result",
        "studio-stinger-a", "studio-stinger-b", "studio-stinger-movie", "studio-stinger-out",
        "studio-stinger-offset", "studio-stinger-in", "studio-stinger-out-offset", "studio-stinger-use-audio",
        "studio-stinger-render-btn", "studio-stinger-result",
        "studio-ms-base", "studio-ms-session", "studio-ms-region", "studio-ms-dest-id",
        "studio-ms-dest-url", "studio-ms-dest-key", "studio-ms-create-btn", "studio-ms-add-btn",
        "studio-ms-start-btn", "studio-ms-stop-btn", "studio-ms-check-btn", "studio-ms-delete-btn",
        "studio-ms-state",
        "studio-audio-path", "studio-audio-analyze-btn", "studio-audio-result",
        "studio-meters", "studio-av-sync", "studio-transition-bank",
    ] {
        assert!(html.contains(&format!("id=\"{id}\"")), "index.html missing studio control {id}");
    }
    for hook in [
        "function onProgramRender", "function onStingerRender", "function onMultistreamAction",
        "function onAudioAnalyze", "function renderStudioTools",
        "configure-program", "/api/v1/program/render", "/api/v1/stinger/render",
        "/api/v1/audio/analyze", "/api/v1/audio/meters", "/api/v1/av-sync",
        "/api/v1/transition-bank", "/api/v1/program", "set_base_url",
        "https://", "http://",
    ] {
        // the last two entries are intentionally absent (checked separately)
        if hook == "https://" || hook == "http://" {
            assert!(!js.to_ascii_lowercase().contains(hook), "app.js must not contain external URLs");
            assert!(!html.to_ascii_lowercase().contains(hook), "index.html must not contain external URLs");
        } else {
            assert!(js.contains(hook), "app.js missing studio hook {hook}");
        }
    }
    assert!(!js.to_ascii_lowercase().contains("licen"));
    assert!(!html.to_ascii_lowercase().contains("licen"));
}

#[test]
fn destination_metadata_editor_remove_and_add_modal_api() {
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());

    // Legacy destination add remains compatible and gains default metadata.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "destination": "rtmp://studio/legacy"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["destination"], "rtmp://studio/legacy");
    let legacy = &v["outputs"]["destinationEntries"][0];
    assert_eq!(legacy["encodingPreset"], "h264-1080p30-6000");
    assert_eq!(legacy["audioTrack"], "mix");
    assert_eq!(legacy["audioTrackMap"], "auto");
    assert_eq!(legacy["bitrateKbps"], 6000);
    assert_eq!(legacy["addToMultistream"], true);
    assert_eq!(legacy["captionsCea608"], false);
    assert!(legacy["estimatedMemoryMb"].as_u64().unwrap() > 0);

    // Add with full metadata (modal-style request).
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "destination": "rtmp://studio/primary",
            "name": "Primary",
            "encoding_preset": "h264-720p30-3000",
            "audio_track": "track:2",
            "audio_track_map": "1:0,2:1",
            "bitrate_kbps": 3200,
            "location": "D:/out/main",
            "stream_delay_ms": 1500,
            "captions_cea608": true,
            "add_to_multistream": false
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["destination"], "rtmp://studio/primary");
    let entry = &v["outputs"]["destinationEntries"][1];
    assert_eq!(entry["name"], "Primary");
    assert_eq!(entry["displayName"], "Primary");
    assert_eq!(entry["encodingPreset"], "h264-720p30-3000");
    assert_eq!(entry["encodingPresetName"], "720p30 3 Mbps (H.264/AAC)");
    assert_eq!(entry["outputFormat"], "flv");
    assert_eq!(entry["audioTrack"], "track:2");
    assert_eq!(entry["audioTrackMap"], "1:0,2:1");
    assert_eq!(entry["bitrateKbps"], 3200);
    assert_eq!(entry["location"], "D:/out/main");
    assert_eq!(entry["streamDelayMs"], 1500);
    assert_eq!(entry["captionsCea608"], true);
    assert_eq!(entry["addToMultistream"], false);
    assert_eq!(entry["presetWidth"], 1280);
    assert_eq!(entry["presetHeight"], 720);
    assert_eq!(entry["presetFps"], 30);
    let warnings = entry["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("Stream delay of 1500 ms")));
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("CEA-608/708")));
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("No separate stream key")));

    // /api/v1/state/outputs exposes the same metadata records.
    let (st, outs) = get(&mut state, "/api/v1/state/outputs");
    assert_eq!(st, 200);
    assert_eq!(outs["destinationEntries"][1]["name"], "Primary");
    assert_eq!(outs["destinationEntries"][1]["estimatedMemoryMb"], entry["estimatedMemoryMb"]);
    assert_eq!(outs["destinations"], json!(["rtmp://studio/legacy", "rtmp://studio/primary"]));

    // Separate target + key with metadata.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": "rtmp://studio/live",
            "stream_key": "secret-key",
            "protocol": "rtmp",
            "name": "Backup",
            "encoding_preset": "recording-1080p30-12000"
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["destination"], "rtmp://studio/live/secret-key");
    let backup = &v["outputs"]["destinationEntries"][2];
    assert_eq!(backup["target"], "rtmp://studio/live");
    assert_eq!(backup["streamKey"], "secret-key");
    assert_eq!(backup["name"], "Backup");
    assert_eq!(backup["bitrateKbps"], 12000);
    assert_eq!(backup["outputFormat"], "mp4");
    assert_eq!(backup["addToMultistream"], true);
    assert_eq!(backup["warnings"].as_array().unwrap().len(), 0);

    // Update metadata; explicit bitrate wins over the preset default.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "update-destination",
            "destination": "rtmp://studio/primary",
            "name": "Renamed",
            "encoding_preset": "h264-480p30-1500",
            "audio_track": "mix",
            "audio_track_map": "auto",
            "bitrate_kbps": 2000,
            "location": "",
            "stream_delay_ms": 0,
            "captions_cea608": false,
            "add_to_multistream": true
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["destination"], "rtmp://studio/primary");
    assert_eq!(v["destinationEntry"]["name"], "Renamed");
    assert_eq!(v["destinationEntry"]["encodingPreset"], "h264-480p30-1500");
    assert_eq!(v["destinationEntry"]["encodingPresetName"], "480p30 1.5 Mbps (H.264/AAC)");
    assert_eq!(v["destinationEntry"]["outputFormat"], "flv");
    assert_eq!(v["destinationEntry"]["bitrateKbps"], 2000);
    assert_eq!(v["destinationEntry"]["audioTrack"], "mix");
    assert_eq!(v["destinationEntry"]["audioTrackMap"], "auto");
    assert_eq!(v["destinationEntry"]["audioTrackMap"], "auto");
    assert_eq!(v["destinationEntry"]["streamDelayMs"], 0);
    assert_eq!(v["destinationEntry"]["captionsCea608"], false);
    assert_eq!(v["destinationEntry"]["addToMultistream"], true);
    assert_eq!(v["destinationEntry"]["presetWidth"], 854);
    let renamed_warnings = v["destinationEntry"]["warnings"].as_array().unwrap();
    assert_eq!(renamed_warnings.len(), 1);
    assert!(renamed_warnings[0].as_str().unwrap().contains("No separate stream key"));

    // Preset-only update adopts the preset's default bitrate.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "update-destination", "destination": "rtmp://studio/primary", "encoding_preset": "h264-1080p30-4500"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["destinationEntry"]["bitrateKbps"], 4500);
    assert_eq!(v["destinationEntry"]["presetWidth"], 1920);
    assert_eq!(v["destinationEntry"]["presetHeight"], 1080);

    // Validation failures.
    for (body, wanted) in [
        (json!({"action": "update-destination", "destination": "rtmp://nope", "name": "x"}), 404),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary"}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "audio_track": "track:99"}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "audio_track_map": "bad"}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "audio_track_map": "1:99"}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "stream_delay_ms": 700000}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "bitrate_kbps": 10}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "captions_cea608": "yes"}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "add_to_multistream": 1}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "encoding_preset": "no-such-preset"}), 400),
        (json!({"action": "update-destination", "destination": "rtmp://studio/primary", "location": 7}), 400),
        (json!({"action": "remove-destination", "destination": "rtmp://nope"}), 404),
        (json!({"action": "remove-destination"}), 400),
    ] {
        let (st, v) = post(&mut state, "/api/v1/actions/output", body.clone());
        assert_eq!(st, wanted, "body {body} -> {v}");
        assert!(v["error"].is_string(), "{v}");
    }

    // Removing the active broadcast destination stops the broadcast.
    let (st, _) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "start-broadcast", "destination": "rtmp://studio/primary"}),
    );
    assert_eq!(st, 200);
    let (_st, outs) = get(&mut state, "/api/v1/state/outputs");
    assert_eq!(outs["broadcast"], true);
    assert_eq!(outs["activeDestination"], "rtmp://studio/primary");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "remove-destination", "destination": "rtmp://studio/primary"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["removed"], true);
    assert_eq!(v["outputs"]["broadcast"], false);
    assert_eq!(v["outputs"]["activeDestination"], Value::Null);
    assert_eq!(v["outputs"]["destinations"], json!(["rtmp://studio/legacy", "rtmp://studio/live/secret-key"]));
    assert_eq!(v["outputs"]["destinationEntries"].as_array().unwrap().len(), 2);
    let (st, _) = get(&mut state, "/api/v1/state/outputs");
    assert_eq!(st, 200);
    let _ = outs;
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "start-broadcast", "destination": "rtmp://studio/primary"}),
    );
    assert_eq!(st, 409, "{v}");

    // Remove the remaining destinations; entries stay in sync.
    for dest in ["rtmp://studio/legacy", "rtmp://studio/live/secret-key"] {
        let (st, v) = post(
            &mut state,
            "/api/v1/actions/output",
            json!({"action": "remove-destination", "destination": dest}),
        );
        assert_eq!(st, 200, "{v}");
    }
    let (_, outs) = get(&mut state, "/api/v1/state/outputs");
    assert_eq!(outs["destinations"], json!([]));
    assert_eq!(outs["destinationEntries"], json!([]));
}

#[test]
fn encoder_presets_endpoint_manage_and_destination_sync() {
    let _lock = PRESET_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env = PresetEnvGuard::new("presets_endpoint");
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, cat) = get(&mut state, "/api/v1/encoder-presets");
    assert_eq!(st, 200, "{cat}");
    let builtin_count = cat["builtinCount"].as_u64().unwrap();
    assert!(builtin_count >= 10, "{cat}");
    assert_eq!(cat["customCount"], 0);
    assert_eq!(cat["selected"], "h264-1080p30-6000");
    assert_eq!(cat["count"].as_u64().unwrap(), builtin_count);
    assert!(cat["presets"].as_array().unwrap().iter().all(|p| p["builtin"] == true));
    let p0 = &cat["presets"][0];
    for key in ["id", "name", "group", "format", "videoCodec", "width", "height", "fps", "bitrateKbps", "audioCodec", "audioBitrateKbps", "audioSampleRate", "audioChannels", "estimatedMemoryMb"] {
        assert!(!p0[key].is_null(), "preset missing {key}: {p0}");
    }
    assert_eq!(p0["id"], "h264-1080p30-6000");
    assert_eq!(p0["width"], 1920);
    assert_eq!(p0["height"], 1080);
    assert_eq!(p0["bitrateKbps"], 6000);

    // select built-in / errors
    let (st, v) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "select", "id": "h264-720p30-3000"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["selected"], "h264-720p30-3000");
    assert_eq!(v["preset"]["id"], "h264-720p30-3000");
    let (st, _) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "select", "id": "missing"}));
    assert_eq!(st, 404);
    let (st, _) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "select"}));
    assert_eq!(st, 400);

    // API method and error handling
    let (st, _) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "explode"}));
    assert_eq!(st, 400);
    assert_eq!(state.handle_request("POST", "/api/v1/encoder-presets", b"{bad").status, 400);
    assert_eq!(state.handle_request("POST", "/api/v1/encoder-presets", b"[]").status, 400);
    assert_eq!(state.handle_request("DELETE", "/api/v1/encoder-presets", b"{}").status, 405);

    // save custom preset
    let (st, v) = post(
        &mut state,
        "/api/v1/encoder-presets",
        json!({
            "action": "save",
            "base": "h264-1080p30-6000",
            "name": "My 1080p HEVC",
            "group": "Custom",
            "format": "mp4",
            "video_codec": "hevc",
            "width": 1920, "height": 1080, "fps": 30,
            "bitrate_kbps": 8500,
            "audio_codec": "aac", "audio_bitrate_kbps": 192,
            "audio_sample_rate": 48000, "audio_channels": 2,
            "notes": "user preset"
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["action"], "save");
    assert_eq!(v["preset"]["id"], "custom-1");
    assert_eq!(v["preset"]["builtin"], false);
    assert_eq!(v["preset"]["videoCodec"], "hevc");
    assert_eq!(v["preset"]["bitrateKbps"], 8500);
    assert_eq!(v["preset"]["format"], "mp4");
    assert_eq!(v["customCount"], 1);
    assert_eq!(v["count"].as_u64().unwrap(), builtin_count + 1);
    assert_eq!(v["selected"], "h264-720p30-3000");

    // validation failures
    for bad in [
        json!({"action": "save"}),
        json!({"action": "save", "name": ""}),
        json!({"action": "save", "name": "x", "format": "avi"}),
        json!({"action": "save", "name": "x", "video_codec": "mpeg2"}),
        json!({"action": "save", "name": "x", "fps": 900}),
        json!({"action": "save", "name": "x", "bitrate_kbps": 1}),
        json!({"action": "save", "name": "x", "width": 100, "height": 0}),
        json!({"action": "save", "name": "x", "audio_channels": 20}),
        json!({"action": "save", "id": "h264-1080p30-6000", "name": "edit builtin"}),
        json!({"action": "save", "base": "nope", "name": "x"}),
        json!({"action": "save", "name": "x", "audio_codec": "aac", "audio_bitrate_kbps": 8}),
    ] {
        let (st, v) = post(&mut state, "/api/v1/encoder-presets", bad.clone());
        assert_eq!(st, 400, "body {bad} -> {v}");
        assert!(v["error"].is_string());
    }

    // destination using the custom preset gets its snapshot + default bitrate
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "destination": "rtmp://studio/custom",
            "encoding_preset": "custom-1",
            "audio_track": "track:1"
        }),
    );
    assert_eq!(st, 200, "{v}");
    let entry = &v["outputs"]["destinationEntries"][0];
    assert_eq!(entry["encodingPreset"], "custom-1");
    assert_eq!(entry["encodingPresetName"], "My 1080p HEVC");
    assert_eq!(entry["outputFormat"], "mp4");
    assert_eq!(entry["presetWidth"], 1920);
    assert_eq!(entry["presetHeight"], 1080);
    assert_eq!(entry["presetFps"], 30);
    assert_eq!(entry["bitrateKbps"], 8500);
    assert_eq!(entry["audioTrack"], "track:1");

    // updating the custom preset syncs destination snapshot fields
    let (st, v) = post(
        &mut state,
        "/api/v1/encoder-presets",
        json!({"action": "save", "id": "custom-1", "name": "My 1080p HEVC v2", "bitrate_kbps": 9500}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["preset"]["name"], "My 1080p HEVC v2");
    assert_eq!(v["preset"]["bitrateKbps"], 9500);
    assert_eq!(v["count"].as_u64().unwrap(), builtin_count + 1);
    let synced = &v["outputs"]["destinationEntries"][0];
    assert_eq!(synced["encodingPresetName"], "My 1080p HEVC v2");
    assert_eq!(synced["bitrateKbps"], 8500, "destination bitrate stays per-destination");

    // built-in delete rejected, unknown delete 404, custom delete marks destinations
    let (st, v) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "delete", "id": "h264-1080p30-6000"}));
    assert_eq!(st, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("built-in"));
    let (st, _) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "delete", "id": "missing"}));
    assert_eq!(st, 404);
    let (st, _) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "select", "id": "custom-1"}));
    assert_eq!(st, 200);
    let (st, v) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "delete", "id": "custom-1"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["selected"], "h264-1080p30-6000");
    assert_eq!(v["customCount"], 0);
    assert_eq!(v["action"], "delete");
    let entry = &v["outputs"]["destinationEntries"][0];
    assert_eq!(entry["encodingPreset"], "custom-1");
    assert_eq!(entry["encodingPresetName"], "My 1080p HEVC v2");
    assert!(entry["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("no longer in the catalog")));
    // list action through POST returns the state too
    let (st, v) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "list"}));
    assert_eq!(st, 200);
    assert_eq!(v["action"], "list");
    assert_eq!(v["customCount"], 0);
}

#[test]
fn encoder_presets_persist_with_settings_path() {
    let _lock = PRESET_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmp_dir("preset_persist");
    let settings_path = dir.join("settings.json");
    let mut state = ServerState::with_settings_path(&Settings::default(), ServerConfig::default(), Some(settings_path.clone()));
    let (st, v) = post(
        &mut state,
        "/api/v1/encoder-presets",
        json!({"action": "save", "name": "Persisted preset", "format": "mkv", "video_codec": "av1", "bitrate_kbps": 5000}),
    );
    assert_eq!(st, 200, "{v}");
    let saved_id = v["preset"]["id"].as_str().unwrap().to_string();
    let (st, _) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "select", "id": saved_id}));
    assert_eq!(st, 200);
    assert!(dir.join("encoder-presets.json").is_file());
    let reloaded = ServerState::with_settings_path(&Settings::default(), ServerConfig::default(), Some(settings_path));
    let (st, cat) = {
        let mut s = reloaded;
        get(&mut s, "/api/v1/encoder-presets")
    };
    assert_eq!(st, 200, "{cat}");
    assert_eq!(cat["customCount"], 1);
    assert_eq!(cat["selected"], saved_id);
    assert_eq!(cat["presets"].as_array().unwrap().last().unwrap()["name"], "Persisted preset");
    assert_eq!(cat["presets"].as_array().unwrap().last().unwrap()["videoCodec"], "av1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keying_panel_action_persists_in_program_config_and_renders() {
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-program",
            "inputs": [
                {"path": "C:/media/green.png", "x": 0, "y": 0, "width": 640, "height": 360},
                {"path": "C:/media/logo.png", "x": 10, "y": 10}
            ],
            "width": 320, "height": 180, "fps": 25, "duration_secs": 0.5
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["program"]["inputs"].as_array().unwrap().len(), 2);

    // Configure chroma key on layer 0.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-keying",
            "layer": 0,
            "chroma_key": {"color": "#00FF00", "similarity": 0.32, "blend": 0.12, "despill": true},
            "luma_key": false,
            "preserve_alpha": false
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["action"], "configure-keying");
    assert_eq!(v["layer"], 0);
    let layer0 = &v["program"]["inputs"][0];
    assert_eq!(layer0["keying"]["chroma"]["color"], "0x00FF00");
    assert_eq!(layer0["keying"]["chroma"]["similarity"], 0.32);
    assert_eq!(layer0["keying"]["chroma"]["blend"], 0.12);
    assert_eq!(layer0["keying"]["chroma"]["despill"], true);
    assert_eq!(layer0["keying"]["luma"], Value::Null);
    assert_eq!(layer0["chroma_key"], true);
    assert_eq!(layer0["key_color"], "0x00FF00");
    assert_eq!(layer0["key_similarity"], 0.32);
    assert_eq!(layer0["key_blend"], 0.12);
    assert_eq!(layer0["key_despill"], true);
    assert_eq!(v["program"]["inputs"][1].get("keying"), None);

    // Luma + alpha on layer 1.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-keying",
            "layer": 1,
            "chroma_key": false,
            "luma_key": {"threshold": 0.2, "tolerance": 0.15, "softness": 0.05},
            "preserve_alpha": true
        }),
    );
    assert_eq!(st, 200, "{v}");
    let layer1 = &v["program"]["inputs"][1];
    assert_eq!(layer1["keying"]["luma"]["threshold"], 0.2);
    assert_eq!(layer1["keying"]["luma"]["tolerance"], 0.15);
    assert_eq!(layer1["keying"]["luma"]["softness"], 0.05);
    assert_eq!(layer1["keying"]["preserveAlpha"], true);
    assert_eq!(layer1["luma_key"]["threshold"], 0.2);
    assert_eq!(layer1["preserve_alpha"], true);

    // Append a new layer through the keying panel action.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "configure-keying", "layer": 2, "path": "C:/media/new.png", "chroma_key": "blue", "x": 5, "y": 6}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["program"]["inputs"].as_array().unwrap().len(), 3);
    let layer2 = &v["program"]["inputs"][2];
    assert_eq!(layer2["path"], "C:/media/new.png");
    assert_eq!(layer2["x"], 5);
    assert_eq!(layer2["y"], 6);
    assert_eq!(layer2["keying"]["chroma"]["color"], "blue");

    // GET /api/v1/program reflects the persisted config.
    let (st, prog) = get(&mut state, "/api/v1/program");
    assert_eq!(st, 200);
    assert_eq!(prog["config"]["inputs"][0]["keying"]["chroma"]["color"], "0x00FF00");
    assert_eq!(prog["config"]["inputs"][1]["keying"]["preserveAlpha"], true);
    assert_eq!(prog["config"]["inputs"][2]["keying"]["chroma"]["color"], "blue");

    // Clear keying on layer 0: all disabled -> no keying object.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "configure-keying", "layer": 0, "chroma_key": false, "luma_key": false, "preserve_alpha": false}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["program"]["inputs"][0].get("keying"), None);
    assert_eq!(v["program"]["inputs"][0].get("chroma_key"), None);

    // validation errors
    for bad in [
        json!({"action": "configure-keying"}),
        json!({"action": "configure-keying", "layer": "zero"}),
        json!({"action": "configure-keying", "layer": -1}),
        json!({"action": "configure-keying", "layer": 9}),
        json!({"action": "configure-keying", "layer": 3}),
        json!({"action": "configure-keying", "layer": 0, "chroma_key": {"color": "bad color!"}}),
        json!({"action": "configure-keying", "layer": 0, "chroma_key": {"similarity": 2.0}}),
        json!({"action": "configure-keying", "layer": 0, "chroma_key": "green", "key_similarity": 1.5}),
        json!({"action": "configure-keying", "layer": 0, "luma_key": {"threshold": "x"}}),
        json!({"action": "configure-keying", "layer": 0, "preserve_alpha": "yes"}),
        json!({"action": "configure-keying", "layer": 0, "key_color": 7}),
        json!({"action": "configure-keying", "layer": 3, "chroma_key": "green"}),
        json!({"action": "configure-keying", "layer": 1, "chroma_key": {"color": "green"}, "luma_key": {"softness": -0.1}}),
    ] {
        let (st, v) = post(&mut state, "/api/v1/actions/output", bad.clone());
        assert_eq!(st, 400, "body {bad} -> {v}");
        assert!(v["error"].is_string(), "{v}");
    }

    if !ffmpeg_available() {
        return;
    }
    // Real render: configure a green-screen PNG with a red box and key it via
    // the panel action, then render through /api/v1/program/render using the
    // persisted config inputs.
    let dir = tmp_dir("keying_panel_render");
    let key_png = dir.join("green_redbox.png");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x00FF00:s=160x90"])
        .args(["-vf", "drawbox=x=40:y=20:w=40:h=40:color=red:t=fill", "-frames:v", "1"])
        .arg(&key_png)
        .status()
        .expect("ffmpeg available");
    assert!(status.success());
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-program",
            "inputs": [{"path": key_png.to_string_lossy(), "x": 0, "y": 0, "width": 160, "height": 90}],
            "width": 160, "height": 90, "fps": 25, "duration_secs": 0.4
        }),
    );
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-keying",
            "layer": 0,
            "chroma_key": {"color": "green", "similarity": 0.35, "blend": 0.1, "despill": true}
        }),
    );
    assert_eq!(st, 200, "{v}");
    let inputs = v["program"]["inputs"].clone();
    let out = dir.join("keyed_panel.mp4");
    let (st, report) = post(
        &mut state,
        "/api/v1/program/render",
        json!({
            "inputs": inputs,
            "width": 160, "height": 90, "fps": 25, "duration_secs": 0.4,
            "out": out.to_string_lossy()
        }),
    );
    assert_eq!(st, 200, "{report}");
    assert_eq!(report["ok"], true);
    assert!(out.is_file());
    let raw = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-ss", "0.1", "-i"])
        .arg(&out)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
        .output()
        .unwrap();
    assert!(raw.status.success());
    let px = |x: usize, y: usize| -> (u8, u8, u8) {
        let o = (y * 160 + x) * 3;
        (raw.stdout[o], raw.stdout[o + 1], raw.stdout[o + 2])
    };
    let bg = px(10, 10);
    assert!(bg.0 < 45 && bg.1 < 45 && bg.2 < 45, "green screen keyed out, got {bg:?}");
    let box_px = px(60, 40);
    assert!(box_px.0 > 140 && box_px.1 < 130, "red box remains, got {box_px:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn web_gui_exposes_output_editor_preset_manager_and_keying_panel() {
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let html = state.handle_request("GET", "/", &[]).text();
    let js = state.handle_request("GET", "/ui/app.js", &[]).text();
    for id in [
        "output-settings-dialog", "output-add-focus", "open-add-destination", "open-encoder-presets",
        "dest-edit-form", "dest-edit-name", "dest-edit-preset", "dest-edit-format", "dest-edit-audio-track",
        "dest-edit-audio-map", "dest-edit-bitrate", "dest-edit-location", "dest-edit-source", "dest-edit-delay", "dest-edit-memory",
        "dest-edit-captions", "dest-edit-multistream", "dest-edit-warnings", "dest-edit-save", "dest-edit-remove",
        "dest-edit-manage-presets",
        "add-destination-dialog", "add-destination-form", "add-dest-name", "add-dest-target", "add-dest-key",
        "add-dest-protocol", "add-dest-preset", "add-dest-audio-track", "add-dest-audio-map", "add-dest-bitrate",
        "add-dest-location", "add-dest-source", "add-dest-delay", "add-dest-captions", "add-dest-multistream", "add-dest-submit",
        "encoder-presets-dialog", "preset-filter-input", "preset-list", "preset-selected-label", "preset-count-label",
        "preset-form", "preset-id", "preset-name", "preset-group", "preset-format", "preset-video-codec",
        "preset-width", "preset-height", "preset-fps", "preset-bitrate", "preset-audio-codec",
        "preset-audio-bitrate", "preset-sample-rate", "preset-channels", "preset-notes",
        "preset-save-btn", "preset-save-as-btn", "preset-use-btn", "preset-delete-btn", "preset-help",
        "keying-dialog", "keying-layer-select", "keying-new-path", "keying-chroma-enabled", "keying-chroma-color",
        "keying-chroma-similarity", "keying-chroma-similarity-num", "keying-chroma-blend", "keying-chroma-blend-num",
        "keying-chroma-despill", "keying-luma-enabled", "keying-luma-threshold", "keying-luma-threshold-num",
        "keying-luma-tolerance", "keying-luma-tolerance-num", "keying-luma-softness", "keying-luma-softness-num",
        "keying-alpha-preserve", "keying-summary", "keying-render-out", "keying-save-btn", "keying-clear-btn",
        "keying-render-btn", "keying-result", "insp-open-keying", "studio-open-keying-btn", "studio-keying-summary",
    ] {
        assert!(html.contains(&format!("id=\"{id}\"")), "index.html missing control {id}");
    }
    for hook in [
        "function renderDestinationEditor", "function onUpdateDestination", "function onRemoveDestination",
        "function renderAddDestinationDialog", "function onAddDestinationSubmit",
        "function renderEncoderPresetsDialog", "function renderPresetList", "function fillPresetEditor",
        "function savePresetForm", "function onPresetUse", "function onPresetDelete",
        "function renderKeyingDialog", "function keyingFromInput", "function keyingSummaryText",
        "function saveKeying", "function onKeyingRenderPreview", "function onKeyingClearClick",
        "update-destination", "remove-destination", "configure-keying", "/api/v1/encoder-presets",
        "configure-keying", "chroma_key", "luma_key", "preserve_alpha", "encoding_preset",
        "audio_track_map", "stream_delay_ms", "captions_cea608", "add_to_multistream",
        "estimatedMemoryMb", "Filter visible presets", "Filter visible presets",
        "publish-destination", "function onPublishDestination", "/api/v1/publish", "publishStatusText",
        "function applyMonitorKeying", "function monitorKeyingForLayer",
        "function clearMonitorKeying", "/api/v1/program/keyed-frame", "/api/v1/program/keyed-stream",
        "function keyedStreamUrl", "function keyedFrameUrl",
        "stage-media-keyed",
    ] {
        assert!(js.contains(hook), "app.js missing hook {hook}");
    }
    assert!(html.contains("id=\"ui-language\"") && html.contains("value=\"zh-Hant\""));
    assert!(js.contains("I18N_ZH_HANT"));
    for dict_entry in [
        "'Filter visible presets': '篩選可見預設集'",
        "'Save keying': '儲存去背設定'",
        "'Remove destination': '移除目的地'",
        "'Encoder Presets': '編碼器預設集'",
        "'Add Destination': '新增目的地'",
        "'Audio track map': '音訊軌對應'",
        "'Enable chroma key': '啟用色鍵去背'",
        "'Preset name': '預設集名稱'",
        "'Publish status:': '發佈狀態：'",
        "'Publish media source': '發佈媒體來源'",
        "'Publish now': '立即發佈'",
        "'Keyed server preview': '伺服器去背預覽'",
    ] {
        assert!(js.contains(dict_entry), "app.js missing zh-Hant dictionary entry {dict_entry}");
    }
    for (name, text) in [("index.html", html.as_str()), ("app.js", js.as_str())] {
        let lower = text.to_ascii_lowercase();
        assert!(!lower.contains("http://"), "{name} must not contain external URLs");
        assert!(!lower.contains("https://"), "{name} must not contain external URLs");
        assert!(!lower.contains("licen"), "{name} must not contain product licensing UI");
    }
    let css = state.handle_request("GET", "/ui/style.css", &[]).text();
    assert!(css.contains(".stage-media-keyed"));
}

#[test]
fn encoder_presets_default_path_env_override_save_reload() {
    let _lock = PRESET_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let guard = PresetEnvGuard::new("presets_default_path");
    let preset_file = guard.dir.join("encoder-presets.json");
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, cat) = get(&mut state, "/api/v1/encoder-presets");
    assert_eq!(st, 200, "{cat}");
    assert_eq!(cat["customCount"], 0);
    let (st, v) = post(
        &mut state,
        "/api/v1/encoder-presets",
        json!({"action": "save", "name": "Out of the box preset", "format": "ts", "video_codec": "hevc", "bitrate_kbps": 4200}),
    );
    assert_eq!(st, 200, "{v}");
    let saved_id = v["preset"]["id"].as_str().unwrap().to_string();
    let (st, _) = post(&mut state, "/api/v1/encoder-presets", json!({"action": "select", "id": saved_id}));
    assert_eq!(st, 200);
    assert!(preset_file.is_file(), "default-resolved preset file must exist: {}", preset_file.display());
    drop(state);

    // Reload with no settings path: the env override file is read back.
    let mut reloaded = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, cat) = get(&mut reloaded, "/api/v1/encoder-presets");
    assert_eq!(st, 200, "{cat}");
    assert_eq!(cat["customCount"], 1);
    assert_eq!(cat["selected"], saved_id);
    let p = cat["presets"].as_array().unwrap().last().unwrap();
    assert_eq!(p["name"], "Out of the box preset");
    assert_eq!(p["format"], "ts");
    assert_eq!(p["videoCodec"], "hevc");
    assert_eq!(p["bitrateKbps"], 4200);

    // Env override also wins over an explicit settings path.
    let other_settings = guard.dir.join("other").join("settings.json");
    let mut explicit = ServerState::with_settings_path(
        &Settings::default(),
        ServerConfig::default(),
        Some(other_settings.clone()),
    );
    let (st, cat) = get(&mut explicit, "/api/v1/encoder-presets");
    assert_eq!(st, 200, "{cat}");
    assert_eq!(cat["customCount"], 1);
    assert_eq!(cat["selected"], saved_id);
    assert!(!other_settings.with_file_name("encoder-presets.json").exists());
}

#[test]
fn destination_add_to_multistream_links_and_unlinks_session_and_destination() {
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": "rtmp://studio/live",
            "stream_key": "secret",
            "protocol": "rtmp",
            "name": "Primary"
        }),
    );
    assert_eq!(st, 200, "{v}");
    let dest1 = v["destination"].as_str().unwrap().to_string();
    assert_eq!(v["multistreamSync"]["ok"], true);
    assert_eq!(v["multistreamSync"]["linked"], true);
    let ms_id1 = v["multistreamSync"]["destinationId"].as_str().unwrap().to_string();
    assert!(ms_id1.starts_with("dest-"));
    assert_eq!(v["multistream"]["session"], "openstage-session");
    assert_eq!(v["multistream"]["region"], "default");
    assert_eq!(v["multistream"]["transport"], "offline");
    let list = v["multistream"]["destinationsList"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["destinationId"], ms_id1);
    assert_eq!(list[0]["rtmpUrl"], "rtmp://studio/live");
    assert_eq!(list[0]["rtmpKey"], "secret");

    // /api/v1/multistream reflects the link.
    let (st, ms) = get(&mut state, "/api/v1/multistream");
    assert_eq!(st, 200);
    assert_eq!(ms["state"]["session"], "openstage-session");
    assert_eq!(ms["state"]["destinationsList"].as_array().unwrap().len(), 1);

    // add_to_multistream=false stays out of multistream state.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "destination": "udp://239.0.0.1:5000",
            "add_to_multistream": false
        }),
    );
    assert_eq!(st, 200, "{v}");
    let dest2 = v["destination"].as_str().unwrap().to_string();
    assert_eq!(v["multistreamSync"]["ok"], true);
    assert_eq!(v["multistreamSync"]["linked"], false);
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 1);

    // Updating the flag to true links the destination; updating metadata keeps it linked.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "update-destination", "destination": dest2, "name": "Backup", "add_to_multistream": true}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistreamSync"]["linked"], true);
    let list = v["multistream"]["destinationsList"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|d| d["rtmpUrl"] == "udp://239.0.0.1:5000" && d["rtmpKey"] == ""));
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "update-destination", "destination": dest1, "audio_track": "track:2"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistreamSync"]["linked"], true);
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 2);

    // Toggling add_to_multistream off removes it from the controller state.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "update-destination", "destination": dest1, "add_to_multistream": false}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistreamSync"]["linked"], false);
    assert_eq!(v["multistreamSync"]["removed"], true);
    let list = v["multistream"]["destinationsList"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["rtmpUrl"], "udp://239.0.0.1:5000");

    // Re-link dest1, then remove destinations: multistream state follows.
    let (st, _) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "update-destination", "destination": dest1, "add_to_multistream": true}),
    );
    assert_eq!(st, 200);
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "remove-destination", "destination": dest2}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistreamSync"]["removed"], true);
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 1);
    assert_eq!(v["multistream"]["destinationsList"][0]["rtmpUrl"], "rtmp://studio/live");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "remove-destination", "destination": dest1}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 0);
    // Session itself remains available for later destinations.
    assert_eq!(v["multistream"]["session"], "openstage-session");

    // Existing multistream session is reused instead of auto-creating a default.
    let mut state2 = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, _) = post(
        &mut state2,
        "/api/v1/multistream",
        json!({"action": "create_session", "session_id": "custom-s1", "region": "eu", "url": "local://custom"}),
    );
    assert_eq!(st, 200);
    let (st, v) = post(
        &mut state2,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "destination": "rtmp://studio/custom", "add_to_multistream": true}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistream"]["session"], "custom-s1");
    assert_eq!(v["multistream"]["region"], "eu");
    let list = v["multistream"]["destinationsList"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["rtmpUrl"], "rtmp://studio/custom");
}

#[test]
fn multistream_remote_delete_on_unlink_and_remove_uses_mock_controller() {
    let (base, handle) = mock_controller(vec![
        (200, r#"{"ok":true,"sessionId":"remote-s"}"#),
        (200, r#"{"ok":true,"destinationId":"d"}"#),
        (200, r#"{"ok":true,"deleted":true}"#),
        (200, r#"{"ok":true,"destinationId":"d2"}"#),
        (200, r#"{"ok":true,"deleted":true}"#),
    ]);
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(&mut state, "/api/v1/multistream", json!({"action": "set_base_url", "base_url": base}));
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(
        &mut state,
        "/api/v1/multistream",
        json!({"action": "create_session", "session_id": "remote-s", "region": "us", "url": "local://remote"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["transport"], "http");

    // Adding a destination with add_to_multistream=true POSTs to the remote controller.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "target": "rtmp://studio/live", "stream_key": "secret", "protocol": "rtmp"}),
    );
    assert_eq!(st, 200, "{v}");
    let dest1 = v["destination"].as_str().unwrap().to_string();
    let id1 = v["multistreamSync"]["destinationId"].as_str().unwrap().to_string();
    assert_eq!(v["multistreamSync"]["ok"], true);
    assert_eq!(v["multistreamSync"]["linked"], true);
    assert_eq!(v["multistreamSync"]["transport"], "http");
    assert_eq!(v["multistreamSync"]["status"], 200);
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 1);

    // Updating add_to_multistream=false sends DELETE /session/{sid}/destination/{id}.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "update-destination", "destination": dest1, "add_to_multistream": false}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistreamSync"]["ok"], true);
    assert_eq!(v["multistreamSync"]["linked"], false);
    assert_eq!(v["multistreamSync"]["removed"], true);
    assert_eq!(v["multistreamSync"]["transport"], "http");
    assert_eq!(v["multistreamSync"]["status"], 200);
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 0);

    // Second destination added, then remove-destination sends DELETE too.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "destination": "udp://239.0.0.1:5000", "add_to_multistream": true}),
    );
    assert_eq!(st, 200, "{v}");
    let dest2 = v["destination"].as_str().unwrap().to_string();
    let id2 = v["multistreamSync"]["destinationId"].as_str().unwrap().to_string();
    assert_eq!(v["multistreamSync"]["linked"], true);
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 1);
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "remove-destination", "destination": dest2}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["multistreamSync"]["ok"], true);
    assert_eq!(v["multistreamSync"]["removed"], true);
    assert_eq!(v["multistreamSync"]["transport"], "http");
    assert_eq!(v["multistreamSync"]["status"], 200);
    assert_eq!(v["multistream"]["destinationsList"].as_array().unwrap().len(), 0);

    let seen = handle.join().unwrap();
    assert_eq!(seen.len(), 5, "{seen:?}");
    assert_eq!(seen[0].0, "PUT");
    assert_eq!(seen[0].1, "/session/remote-s");
    assert_eq!(seen[1].0, "POST");
    assert_eq!(seen[1].1, "/session/remote-s/destination");
    assert_eq!(seen[2].0, "DELETE");
    assert_eq!(seen[2].1, format!("/session/remote-s/destination/{id1}"));
    assert_eq!(seen[3].0, "POST");
    assert_eq!(seen[3].1, "/session/remote-s/destination");
    assert_eq!(seen[4].0, "DELETE");
    assert_eq!(seen[4].1, format!("/session/remote-s/destination/{id2}"));
    // Bodies carry the expected destination fields.
    let added1: Value = serde_json::from_str(&seen[1].2).unwrap();
    assert_eq!(added1["rtmpUrl"], "rtmp://studio/live");
    assert_eq!(added1["rtmpKey"], "secret");
}

#[test]
fn program_keyed_frame_endpoint_pixel_verifies_ffmpeg_chroma_key() {
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("keyed_frame");
    let key_png = dir.join("green_redbox.png");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x00FF00:s=160x90"])
        .args(["-vf", "drawbox=x=40:y=20:w=40:h=40:color=red:t=fill", "-frames:v", "1"])
        .arg(&key_png)
        .status()
        .expect("ffmpeg available");
    assert!(status.success());
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-program",
            "inputs": [{"path": key_png.to_string_lossy(), "x": 0, "y": 0, "width": 160, "height": 90}],
            "width": 160, "height": 90, "fps": 25, "duration_secs": 0.4
        }),
    );
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "configure-keying", "layer": 0,
            "chroma_key": {"color": "green", "similarity": 0.35, "blend": 0.1, "despill": true}
        }),
    );
    assert_eq!(st, 200, "{v}");

    // Default path comes from the ProgramConfig layer, keying from the same layer.
    let resp = state.handle_request("GET", "/api/v1/program/keyed-frame?layer=0", &[]);
    assert_eq!(resp.status, 200, "{}", String::from_utf8_lossy(&resp.body));
    assert_eq!(resp.content_type, "image/png");
    assert_eq!(&resp.body[..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
    let keyed_png = dir.join("keyed.png");
    std::fs::write(&keyed_png, &resp.body).unwrap();
    let raw = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(&keyed_png)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .output()
        .unwrap();
    assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
    let w = 640usize;
    let h = 360usize;
    assert_eq!(raw.stdout.len(), w * h * 4, "decoded RGBA frame size");
    let px = |x: usize, y: usize| -> (u8, u8, u8, u8) {
        let o = (y * w + x) * 4;
        (raw.stdout[o], raw.stdout[o + 1], raw.stdout[o + 2], raw.stdout[o + 3])
    };
    let bg = px(20, 20);
    assert_eq!(bg.3, 0, "green background must be keyed transparent: {bg:?}");
    let box_px = px(200, 120);
    assert!(box_px.3 > 200 && box_px.0 > 140 && box_px.1 < 130, "red box must remain opaque red: {box_px:?}");

    // Explicit `path` override keys another media file with the same layer keying.
    let blue_png = dir.join("blue.png");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=blue:s=160x90"])
        .args(["-frames:v", "1"])
        .arg(&blue_png)
        .status()
        .expect("ffmpeg available");
    assert!(status.success());
    let override_url = format!(
        "/api/v1/program/keyed-frame?layer=0&path={}&width=320",
        blue_png.to_string_lossy()
    );
    let resp2 = state.handle_request("GET", &override_url, &[]);
    assert_eq!(resp2.status, 200, "{}", String::from_utf8_lossy(&resp2.body));
    let blue_keyed = dir.join("blue_keyed.png");
    std::fs::write(&blue_keyed, &resp2.body).unwrap();
    let raw2 = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(&blue_keyed)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .output()
        .unwrap();
    assert!(raw2.status.success());
    assert_eq!(raw2.stdout.len(), 320 * 180 * 4);
    let c2 = (80 * 320 + 160) * 4;
    let blue_px = (raw2.stdout[c2], raw2.stdout[c2 + 1], raw2.stdout[c2 + 2], raw2.stdout[c2 + 3]);
    assert_eq!(blue_px.3, 255, "blue source must stay opaque under a green key: {blue_px:?}");
    assert!(blue_px.2 > 140, "blue source pixel should stay blue: {blue_px:?}");

    // Query validation and errors.
    let r = state.handle_request("GET", "/api/v1/program/keyed-frame?layer=9", &[]);
    assert_eq!(r.status, 404);
    let r = state.handle_request("GET", "/api/v1/program/keyed-frame?layer=bad", &[]);
    assert_eq!(r.status, 400);
    let r = state.handle_request("GET", "/api/v1/program/keyed-frame?layer=0&width=9999", &[]);
    assert_eq!(r.status, 400);
    let r = state.handle_request("GET", "/api/v1/program/keyed-frame?layer=0&time=abc", &[]);
    assert_eq!(r.status, 400);
    let r = state.handle_request("GET", "/api/v1/program/keyed-frame?layer=0&path=C:/definitely/missing-frame.png", &[]);
    assert_eq!(r.status, 404);
    let r = state.handle_request("POST", "/api/v1/program/keyed-frame?layer=0", b"{}");
    assert_eq!(r.status, 405);
    let _ = std::fs::remove_dir_all(&dir);
}
