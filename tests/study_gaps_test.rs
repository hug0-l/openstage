//! Wiring tests for the remaining OpenStage specimen gaps:
//! real audio analysis -> meter ballistics + latency governor, stinger timing
//! semantics, transition-bank document save/load, program compositor wired to
//! output actions, multistream HTTP transport/persistence, and GUI hooks.
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use openstage_core::http_server::{ServerConfig, ServerState};
use openstage_core::settings::Settings;
use openstage_core::Document;
use serde_json::{json, Value};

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
