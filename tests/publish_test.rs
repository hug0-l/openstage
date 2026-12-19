//! End-to-end outbound publish tests: real local HLS output, a mock TCP
//! MPEG-TS receiver, start-broadcast integration, validation and status APIs.
use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use openstage_core::http_server::{ServerConfig, ServerState};
use openstage_core::settings::Settings;
use serde_json::{json, Value};

static PUBLISH_TEST_LOCK: Mutex<()> = Mutex::new(());

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .args(["-version"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn tmp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("openstage_publish_{name}_{}", std::process::id()));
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

fn make_png(path: &Path, color: &str) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c={color}:s=320x180"))
        .args(["-frames:v", "1"])
        .arg(path)
        .status()
        .expect("ffmpeg available");
    assert!(status.success(), "ffmpeg should generate test PNG");
}

fn count_caption_temp_files() -> usize {
    std::fs::read_dir(std::env::temp_dir())
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("openstage_captions_")
                })
                .count()
        })
        .unwrap_or(0)
}

fn wait_for<F: FnMut() -> bool>(timeout: Duration, mut check: F) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

#[test]
fn publish_validation_status_and_unsupported_protocols() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmp_dir("validation");
    let src = dir.join("source.png");
    std::fs::write(&src, b"not-a-real-png").unwrap();
    let src_s = src.to_string_lossy().into_owned();
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());

    // Status endpoint shape before anything publishes.
    let (st, status) = get(&mut state, "/api/v1/publish");
    assert_eq!(st, 200, "{status}");
    assert_eq!(status["activeCount"], 0);
    assert_eq!(status["activeDestination"], Value::Null);
    assert_eq!(status["publishers"], json!([]));
    for proto in ["rtmp", "rtmps", "srt", "rist", "mpegts", "udp", "rtp", "tcp", "hls"] {
        assert!(status["supportedProtocols"].as_array().unwrap().contains(&json!(proto)));
    }
    for proto in ["rtsp", "dash", "webrtc"] {
        assert!(status["unsupportedLivePublish"].as_array().unwrap().contains(&json!(proto)));
    }
    let (st, status) = post(&mut state, "/api/v1/publish", json!({"action": "status"}));
    assert_eq!(st, 200, "{status}");
    let (st, _) = post(&mut state, "/api/v1/publish", json!({"action": "explode"}));
    assert_eq!(st, 400);
    assert_eq!(state.handle_request("POST", "/api/v1/publish", b"{bad").status, 400);
    assert_eq!(state.handle_request("POST", "/api/v1/publish", b"[]").status, 400);
    assert_eq!(state.handle_request("DELETE", "/api/v1/publish", b"{}").status, 405);

    // publish without destination/source
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "publish"}));
    assert_eq!(st, 400, "{v}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": "rtmp://nope/live", "source": src_s}),
    );
    assert_eq!(st, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("unknown destination"));

    // legacy destination add registers rtmp://studio (no source -> no publisher)
    let (st, _) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "destination": "rtmp://studio/live"}),
    );
    assert_eq!(st, 200);
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": "rtmp://studio/live"}),
    );
    assert_eq!(st, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("'source' is required"), "{v}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": "rtmp://studio/live", "source": "C:/definitely/missing.mp4"}),
    );
    assert_eq!(st, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("publish source not found"), "{v}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": "rtmp://studio/live", "source": 7}),
    );
    assert_eq!(st, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("'source' must be a string"), "{v}");

    // start-broadcast with no source keeps legacy broadcast-state-only behavior.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "start-broadcast", "destination": "rtmp://studio/live"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["publisherStarted"], false);
    assert_eq!(v["outputs"]["broadcast"], true);
    assert_eq!(v["publishStatus"]["activeCount"], 0);
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "stop-broadcast"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);

    // Unsupported live publish protocols are rejected when a source is present.
    let cases = [
        (json!({"action": "add-destination", "destination": "rtsp://cam/stream"}), "rtsp"),
        (json!({"action": "add-destination", "target": "whip://studio/app", "protocol": "webrtc"}), "webrtc"),
        (json!({"action": "add-destination", "destination": "https://cdn.example/live/manifest.mpd"}), "dash"),
        (json!({"action": "add-destination", "destination": "https://cdn.example/live.m3u8"}), "hls"),
    ];
    for (body, proto) in cases {
        let (st, v) = post(&mut state, "/api/v1/actions/output", body);
        assert_eq!(st, 200, "{v}");
        let dest = v["destination"].as_str().unwrap().to_string();
        let (st, v) = post(
            &mut state,
            "/api/v1/actions/output",
            json!({"action": "publish", "destination": dest, "source": src_s}),
        );
        assert_eq!(st, 400, "{proto}: {v}");
        let err = v["error"].as_str().unwrap();
        if proto == "hls" {
            assert!(err.contains("remote HLS URL"), "{proto}: {err}");
        } else {
            assert!(err.contains("live publish is not supported for protocol"), "{proto}: {err}");
            assert!(err.contains(proto), "{proto}: {err}");
        }
        // start-broadcast with explicit source also fails validation.
        let (st, v) = post(
            &mut state,
            "/api/v1/actions/output",
            json!({"action": "start-broadcast", "destination": dest, "source": src_s}),
        );
        assert_eq!(st, 400, "{proto}: {v}");
        // state unchanged
        let (_, outs) = get(&mut state, "/api/v1/state/outputs");
        assert_eq!(outs["broadcast"], false);
    }

    // VP9 (WebRTC) preset cannot be used for a live RTMP publish.
    let (st, _) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "destination": "rtmp://studio/vp9", "encoding_preset": "webrtc-720p30-2500"}),
    );
    assert_eq!(st, 200);
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": "rtmp://studio/vp9", "source": src_s}),
    );
    assert_eq!(st, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("H.264 video only"), "{v}");

    // unpublish when idle is harmless.
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "unpublish"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["stopped"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_local_hls_via_start_broadcast_stop_and_status() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("hls");
    let src = dir.join("source.png");
    make_png(&src, "red");
    let src_s = src.to_string_lossy().into_owned();
    let hls_dir = dir.join("hls_out");
    let hls_dir_s = hls_dir.to_string_lossy().into_owned();
    let manifest = hls_dir.join("index.m3u8");

    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": hls_dir_s,
            "protocol": "hls",
            "encoding_preset": "h264-480p30-1500",
            "location": src_s,
            "stream_delay_ms": 300,
            "captions_cea608": true
        }),
    );
    assert_eq!(st, 200, "{v}");
    let dest = v["destination"].as_str().unwrap().to_string();
    assert_eq!(dest, hls_dir_s);
    assert_eq!(v["outputs"]["destinationEntries"][0]["protocol"], "hls");

    // start-broadcast uses destination.location as the media source.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "start-broadcast", "destination": dest}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["publisherStarted"], true, "{v}");
    assert_eq!(v["outputs"]["broadcast"], true);
    let pubrec = &v["publish"];
    assert_eq!(pubrec["status"], "publishing", "{pubrec}");
    assert_eq!(pubrec["outputFormat"], "hls", "{pubrec}");
    assert_eq!(pubrec["protocol"], "hls", "{pubrec}");
    assert_eq!(pubrec["outputTarget"], manifest.to_string_lossy().as_ref(), "{pubrec}");
    assert!(pubrec["pid"].as_u64().unwrap() > 0, "{pubrec}");
    let args = pubrec["commandArgs"].as_array().unwrap();
    assert!(args.iter().any(|a| a == "hls"));
    assert!(args.iter().any(|a| a == "libx264"));
    assert!(args.iter().any(|a| a.as_str().unwrap().contains("segment_%03d.ts")));
    // Stream delay filters and A/53 caption option are real ffmpeg args.
    assert!(args.iter().any(|a| a.as_str().unwrap().contains("tpad=start_duration=0.300")), "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "-a53cc" && w[1] == "1"), "{args:?}");
    assert_eq!(v["publishStatus"]["activeCount"], 1);
    assert_eq!(v["publishStatus"]["activeDestination"], dest);

    // GET status reports the live publisher and pid.
    let (st, status) = get(&mut state, "/api/v1/publish");
    assert_eq!(st, 200, "{status}");
    assert_eq!(status["activeCount"], 1);
    assert_eq!(status["activeDestination"], dest);
    let pubs = status["publishers"].as_array().unwrap();
    assert_eq!(pubs.len(), 1);
    assert_eq!(pubs[0]["status"], "publishing");
    assert_eq!(pubs[0]["pid"], pubrec["pid"]);
    assert_eq!(pubs[0]["destination"], dest);

    // The manifest and at least one non-empty MPEG-TS segment appear on disk.
    let ready = wait_for(Duration::from_secs(12), || {
        manifest.is_file()
            && std::fs::read_to_string(&manifest)
                .map(|t| t.contains("#EXTM3U") && t.contains(".ts"))
                .unwrap_or(false)
    });
    let manifest_text = std::fs::read_to_string(&manifest).unwrap_or_default();
    assert!(ready, "HLS manifest should be written: {:?}", manifest_text);
    let has_segment = std::fs::read_dir(&hls_dir)
        .map(|rd| {
            rd.filter_map(Result::ok).any(|e| {
                e.path().extension().and_then(|x| x.to_str()) == Some("ts")
                    && e.metadata().map(|m| m.len() > 100).unwrap_or(false)
            })
        })
        .unwrap_or(false);
    assert!(has_segment, "expected a non-empty .ts segment in {}", hls_dir.display());

    // Stop broadcast -> graceful stop, status updated, broadcast cleared.
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "stop-broadcast"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);
    assert_eq!(v["publish"]["status"], "stopped", "{v}");
    assert!(v["publish"]["stoppedMs"].is_number(), "{v}");
    assert_eq!(v["publishStatus"]["activeCount"], 0);
    assert_eq!(v["publishStatus"]["activeDestination"], Value::Null);
    let (st, status) = get(&mut state, "/api/v1/publish");
    assert_eq!(st, 200);
    assert_eq!(status["activeCount"], 0);
    let rec = &status["publishers"][0];
    assert_eq!(rec["status"], "stopped");
    assert!(status["history"].as_array().unwrap().iter().any(|h| h["status"] == "stopped"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_program_out_fallback_via_program_config_and_explicit_stop() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("program_out");
    let media = dir.join("program_out.mp4");
    // Program out file used as the publisher source when no source/location is given.
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=blue:s=160x90:r=25:d=1.0"])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&media)
        .status()
        .expect("ffmpeg available");
    assert!(status.success());
    let media_s = media.to_string_lossy().into_owned();
    let hls_dir = dir.join("out");
    let hls_dir_s = hls_dir.to_string_lossy().into_owned();
    let captions_before = count_caption_temp_files();
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, _) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "configure-program", "out": media_s}),
    );
    assert_eq!(st, 200);
    let (st, _) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "target": hls_dir_s, "protocol": "hls", "encoding_preset": "h264-480p30-1500"}),
    );
    assert_eq!(st, 200);
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "start-broadcast",
            "destination": hls_dir_s,
            "captions_text": "Program out captions"
        }),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["publisherStarted"], true, "{v}");
    assert_eq!(v["publish"]["source"], media_s);
    assert_eq!(v["publish"]["captionsMode"], "burn-in", "{v}");
    let args = v["publish"]["commandArgs"].as_array().unwrap();
    assert!(
        args.iter().any(|a| a.as_str().unwrap().contains("subtitles=")
            && a.as_str().unwrap().contains("openstage_captions_")),
        "burn-in args expected: {args:?}"
    );
    assert!(!args.iter().any(|a| a == "-a53cc"), "{args:?}");
    assert!(
        wait_for(Duration::from_secs(10), || hls_dir.join("index.m3u8").is_file()),
        "HLS manifest should be produced with caption burn-in active"
    );
    // stop via unpublish (dedicated action)
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "unpublish", "destination": hls_dir_s}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["stopped"], true, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);
    assert_eq!(v["publish"]["status"], "stopped");
    assert_eq!(v["publishStatus"]["activeCount"], 0);
    // Generated caption temp file should be cleaned up after stop.
    assert_eq!(
        count_caption_temp_files(),
        captions_before,
        "generated caption SRT temp file should be removed when the publisher stops"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_mock_tcp_receives_real_mpegts_and_dedicated_publish_action() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("tcp");
    let src = dir.join("source.png");
    make_png(&src, "green");
    let src_s = src.to_string_lossy().into_owned();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop_accept = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop_accept);
    let handle = std::thread::spawn(move || {
        let mut received: Vec<u8> = Vec::new();
        let accept_deadline = Instant::now() + Duration::from_secs(8);
        let mut stream = loop {
            match listener.accept() {
                Ok((s, _)) => break Some(s),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if stop_flag.load(Ordering::SeqCst) || Instant::now() >= accept_deadline {
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break None,
            }
        };
        let Some(mut stream) = stream.take() else {
            return received;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        loop {
            let mut buf = [0u8; 8192];
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if received.len() < 512 * 1024 {
                        received.extend_from_slice(&buf[..n]);
                    }
                    if stop_flag.load(Ordering::SeqCst) && received.len() > 1000 {
                        break;
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        received
    });

    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let target = format!("tcp://127.0.0.1:{port}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": target,
            "protocol": "tcp",
            "encoding_preset": "h264-480p30-1500"
        }),
    );
    assert_eq!(st, 200, "{v}");
    let dest = v["destination"].as_str().unwrap().to_string();
    assert_eq!(dest, target);
    assert_eq!(v["outputs"]["destinationEntries"][0]["protocol"], "tcp");

    // Dedicated publish action with explicit media source.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": dest, "source": src_s}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["action"], "publish");
    assert_eq!(v["publish"]["status"], "publishing", "{v}");
    assert_eq!(v["publish"]["outputFormat"], "mpegts");
    assert_eq!(v["publish"]["protocol"], "tcp");
    assert!(v["publish"]["pid"].as_u64().unwrap() > 0);
    let args = v["publish"]["commandArgs"].as_array().unwrap();
    assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "mpegts"));
    assert_eq!(v["outputs"]["broadcast"], true);
    assert_eq!(v["outputs"]["activeDestination"], dest);
    assert_eq!(v["publishStatus"]["activeCount"], 1);

    // Wait until the publisher has had time to connect and push packets.
    std::thread::sleep(Duration::from_millis(1000));

    // Stop via unpublish all.
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "unpublish"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["stopped"], true, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);
    assert_eq!(v["publishStatus"]["activeCount"], 0);
    stop_accept.store(true, Ordering::SeqCst);
    let received = handle.join().unwrap();
    assert!(received.len() > 376, "mock TCP receiver should get MPEG-TS bytes, got {}", received.len());
    assert_eq!(received[0], 0x47, "MPEG-TS sync byte expected at start");
    assert!(received.iter().take(188 * 3).any(|b| *b == 0x47));

    // Final status shows the stopped record with exit code / stoppedMs.
    let (st, status) = get(&mut state, "/api/v1/publish");
    assert_eq!(st, 200);
    assert_eq!(status["activeCount"], 0);
    let rec = status["publishers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["destination"] == dest)
        .expect("publish record");
    assert_eq!(rec["status"], "stopped");
    assert!(rec["stoppedMs"].is_number());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_lavfi_source_and_vp9_hls_fmp4() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("lavfi_vp9");
    let hls_dir = dir.join("vp9_hls");
    let hls_dir_s = hls_dir.to_string_lossy().into_owned();
    let manifest = hls_dir.join("index.m3u8");
    let init = hls_dir.join("init.mp4");
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": hls_dir_s,
            "protocol": "hls",
            "encoding_preset": "webrtc-720p30-2500"
        }),
    );
    assert_eq!(st, 200, "{v}");
    let dest = v["destination"].as_str().unwrap().to_string();
    let source = "lavfi:testsrc=size=320x180:rate=25";
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": dest, "source": source}),
    );
    assert_eq!(st, 200, "{v}");
    let pubrec = &v["publish"];
    assert_eq!(pubrec["status"], "publishing", "{pubrec}");
    assert_eq!(pubrec["inputKind"], "lavfi", "{pubrec}");
    assert_eq!(pubrec["outputFormat"], "hls", "{pubrec}");
    assert_eq!(pubrec["videoCodec"], "vp9", "{pubrec}");
    assert_eq!(pubrec["encoder"], "libvpx-vp9", "{pubrec}");
    let args = pubrec["commandArgs"].as_array().unwrap();
    assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "lavfi"), "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "-i" && w[1] == "testsrc=size=320x180:rate=25"), "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "-c:v" && w[1] == "libvpx-vp9"), "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "-hls_segment_type" && w[1] == "fmp4"), "{args:?}");
    assert!(args.iter().any(|a| a.as_str().unwrap().contains("init.mp4")), "{args:?}");
    assert!(args.iter().any(|a| a.as_str().unwrap().contains("segment_%03d.m4s")), "{args:?}");

    let ready = wait_for(Duration::from_secs(20), || {
        manifest.is_file()
            && init.is_file()
            && std::fs::read_to_string(&manifest)
                .map(|t| t.contains("#EXTM3U") && t.contains(".m4s"))
                .unwrap_or(false)
    });
    assert!(ready, "VP9 fMP4 HLS manifest should be written: {:?}", std::fs::read_to_string(&manifest).ok());
    let has_segment = std::fs::read_dir(&hls_dir)
        .map(|rd| {
            rd.filter_map(Result::ok).any(|e| {
                e.path().extension().and_then(|x| x.to_str()) == Some("m4s")
                    && e.metadata().map(|m| m.len() > 100).unwrap_or(false)
            })
        })
        .unwrap_or(false);
    assert!(has_segment, "expected non-empty .m4s segment in {}", hls_dir.display());
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "stop-broadcast"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_http_url_source_from_local_mock_server() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("http_source");
    let media = dir.join("source.mp4");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=160x90:rate=25"])
        .args(["-t", "1.0", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-movflags", "+faststart"])
        .arg(&media)
        .status()
        .expect("ffmpeg available");
    assert!(status.success());
    let data = std::fs::read(&media).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        let mut served = 0u32;
        let deadline = Instant::now() + Duration::from_secs(35);
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 2048];
                    loop {
                        match stream.read(&mut tmp) {
                            Ok(0) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&tmp[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).into_owned();
                    let req_low = req.to_ascii_lowercase();
                    let mut start = 0usize;
                    let mut end = data.len().saturating_sub(1);
                    if let Some(pos) = req_low.find("range: bytes=") {
                        let range = &req_low[pos + "range: bytes=".len()..];
                        let range = range.split(['\r', '\n']).next().unwrap_or("");
                        if let Some((a, b)) = range.split_once('-') {
                            if let Ok(s) = a.trim().parse::<usize>() {
                                start = s.min(data.len().saturating_sub(1));
                            }
                            let b = b.trim().trim_end_matches(',');
                            if let Ok(e) = b.parse::<usize>() {
                                end = e.min(data.len().saturating_sub(1));
                            }
                        }
                    }
                    if end < start {
                        end = data.len().saturating_sub(1);
                    }
                    let body = &data[start..=end];
                    let has_range = req_low.contains("range:");
                    let status_line = if has_range { "206 Partial Content" } else { "200 OK" };
                    let head = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                    let _ = stream.flush();
                    served += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if stop_flag.load(Ordering::SeqCst) || Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
        served
    });

    let hls_dir = dir.join("hls");
    let hls_dir_s = hls_dir.to_string_lossy().into_owned();
    let manifest = hls_dir.join("index.m3u8");
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "add-destination", "target": hls_dir_s, "protocol": "hls", "encoding_preset": "h264-480p30-1500"}),
    );
    assert_eq!(st, 200, "{v}");
    let dest = v["destination"].as_str().unwrap().to_string();
    let url = format!("http://127.0.0.1:{port}/source.mp4");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": dest, "source": url}),
    );
    assert_eq!(st, 200, "{v}");
    let pubrec = &v["publish"];
    assert_eq!(pubrec["inputKind"], "url", "{pubrec}");
    let args = pubrec["commandArgs"].as_array().unwrap();
    assert!(args.windows(2).any(|w| w[0] == "-i" && w[1] == url.as_str()), "{args:?}");
    assert!(!args.iter().any(|a| a == "-stream_loop" || a == "-loop"), "{args:?}");

    let ready = wait_for(Duration::from_secs(25), || {
        manifest.is_file()
            && std::fs::read_to_string(&manifest)
                .map(|t| t.contains("#EXTM3U") && t.contains(".ts"))
                .unwrap_or(false)
    });
    assert!(ready, "HTTP-source HLS manifest should be written: {:?}", std::fs::read_to_string(&manifest).ok());
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "stop-broadcast"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);
    stop.store(true, Ordering::SeqCst);
    let served = server.join().unwrap();
    assert!(served >= 1, "mock HTTP media server should have served at least one request");
    let _ = std::fs::remove_dir_all(&dir);
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn wait_timeout(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(child) = self.0.as_mut() {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        self.0 = None;
                        return Some(status);
                    }
                    Ok(None) => {}
                    Err(_) => {
                        self.0 = None;
                        return None;
                    }
                }
            } else {
                return None;
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn free_udp_port() -> u16 {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.local_addr().unwrap().port()
}

fn amf_h264_available() -> bool {
    ffmpeg_available() && openstage_core::hwaccel::probe_encoder("h264_amf")
}

#[test]
fn publish_hardware_amf_hls_cpu_fallback_and_forced_gpu_validation() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("hw_amf_hls");
    let source = "lavfi:testsrc=size=320x180:rate=25";
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());

    // CPU path: prefer cpu -> libx264 hardware=false vendor=cpu.
    let cpu_dir = dir.join("cpu_hls");
    let cpu_dir_s = cpu_dir.to_string_lossy().into_owned();
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": cpu_dir_s,
            "protocol": "hls",
            "encoding_preset": "h264-480p30-1500"
        }),
    );
    assert_eq!(st, 200, "{v}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": cpu_dir_s, "source": source, "prefer": "cpu"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["publish"]["encoder"], "libx264", "{v}");
    assert_eq!(v["publish"]["hardware"], false, "{v}");
    assert_eq!(v["publish"]["vendor"], "cpu", "{v}");
    assert_eq!(v["publish"]["encodePrefer"], "cpu", "{v}");
    let args = v["publish"]["commandArgs"].as_array().unwrap();
    assert!(args.windows(2).any(|w| w[0] == "-c:v" && w[1] == "libx264"), "{args:?}");
    assert!(
        wait_for(Duration::from_secs(12), || cpu_dir.join("index.m3u8").is_file()),
        "CPU publisher should write the HLS manifest"
    );
    let (st, _) = post(&mut state, "/api/v1/actions/output", json!({"action": "unpublish", "destination": cpu_dir_s}));
    assert_eq!(st, 200);

    // Explicit CPU encoder disables hardware even when prefer names a vendor.
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": cpu_dir_s, "source": source, "prefer": "amd", "encoder": "libx264"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["publish"]["encoder"], "libx264", "{v}");
    assert_eq!(v["publish"]["hardware"], false, "{v}");
    assert_eq!(v["publish"]["vendor"], "cpu", "{v}");
    let (st, _) = post(&mut state, "/api/v1/actions/output", json!({"action": "unpublish", "destination": cpu_dir_s}));
    assert_eq!(st, 200);

    // force_gpu with prefer cpu is a clear validation error (hardware-disabled).
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "publish",
            "destination": cpu_dir_s,
            "source": source,
            "prefer": "cpu",
            "force_gpu": true
        }),
    );
    assert_eq!(st, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("force_gpu is set but prefer is cpu"), "{v}");

    // Destination-level encode fields are honored too (prefer=cpu stored on destination).
    let dest_cpu_dir = dir.join("dest_cpu_hls");
    let dest_cpu_s = dest_cpu_dir.to_string_lossy().into_owned();
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": dest_cpu_s,
            "protocol": "hls",
            "encoding_preset": "h264-480p30-1500",
            "prefer": "cpu",
            "encode_force_gpu": true
        }),
    );
    assert_eq!(st, 200, "{v}");
    let entries = v["outputs"]["destinationEntries"].as_array().unwrap();
    let dest_entry = entries
        .iter()
        .find(|e| e["destination"] == dest_cpu_s)
        .expect("destination entry");
    assert_eq!(dest_entry["encodePrefer"], "cpu");
    assert_eq!(dest_entry["encodeForceGpu"], true);
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": dest_cpu_s, "source": source}),
    );
    assert_eq!(st, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("force_gpu is set but prefer is cpu"), "{v}");

    if amf_h264_available() {
        let hw_dir = dir.join("hw_hls");
        let hw_dir_s = hw_dir.to_string_lossy().into_owned();
        let (st, v) = post(
            &mut state,
            "/api/v1/actions/output",
            json!({
                "action": "add-destination",
                "target": hw_dir_s,
                "protocol": "hls",
                "encoding_preset": "h264-480p30-1500"
            }),
        );
        assert_eq!(st, 200, "{v}");
        let (st, v) = post(
            &mut state,
            "/api/v1/actions/output",
            json!({"action": "publish", "destination": hw_dir_s, "source": source, "prefer": "amd"}),
        );
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["publish"]["encoder"], "h264_amf", "{v}");
        assert_eq!(v["publish"]["hardware"], true, "{v}");
        assert_eq!(v["publish"]["vendor"], "amd", "{v}");
        assert_eq!(v["publish"]["encodePrefer"], "amd", "{v}");
        let args = v["publish"]["commandArgs"].as_array().unwrap();
        assert!(args.windows(2).any(|w| w[0] == "-c:v" && w[1] == "h264_amf"), "{args:?}");
        // No software-only flags should be passed to AMF.
        assert!(!args.iter().any(|a| a == "-tune"), "{args:?}");
        assert!(
            wait_for(Duration::from_secs(12), || hw_dir.join("index.m3u8").is_file()),
            "h264_amf publisher should write the HLS manifest"
        );
        let (st, status) = get(&mut state, "/api/v1/publish");
        assert_eq!(st, 200, "{status}");
        let rec = status["publishers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["destination"] == hw_dir_s)
            .expect("publisher record");
        assert_eq!(rec["encoder"], "h264_amf", "hardware encode should not have fallen back: {rec}");
        assert_eq!(rec["hardware"], true, "{rec}");
        assert_eq!(rec["vendor"], "amd", "{rec}");
        assert_eq!(rec["status"], "publishing", "{rec}");
        let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "unpublish", "destination": hw_dir_s}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["publish"]["encoder"], "h264_amf", "{v}");
        assert_eq!(v["publish"]["hardware"], true, "{v}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_hardware_amf_to_local_srt_listener_and_ffprobe() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !amf_h264_available() {
        return;
    }
    let dir = tmp_dir("srt_amf");
    let capture = dir.join("capture.ts");
    let port = free_udp_port();
    let listener_url = format!("srt://127.0.0.1:{port}?mode=listener&timeout=6000000");
    let child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&listener_url)
        .args(["-t", "5.0", "-c", "copy"])
        .arg(&capture)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn local SRT listener");
    let mut listener = ChildGuard::new(child);
    std::thread::sleep(Duration::from_millis(350));

    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let target_url = format!("srt://127.0.0.1:{port}?mode=caller");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": target_url,
            "protocol": "srt",
            "encoding_preset": "h264-480p30-1500"
        }),
    );
    assert_eq!(st, 200, "{v}");
    let dest = v["destination"].as_str().unwrap().to_string();
    let source = "lavfi:testsrc=size=320x180:rate=25";
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": dest, "source": source, "prefer": "amd"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["publish"]["encoder"], "h264_amf", "{v}");
    assert_eq!(v["publish"]["hardware"], true, "{v}");
    assert_eq!(v["publish"]["vendor"], "amd", "{v}");
    assert_eq!(v["publish"]["outputFormat"], "mpegts", "{v}");
    let args = v["publish"]["commandArgs"].as_array().unwrap();
    assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "mpegts"), "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "-c:v" && w[1] == "h264_amf"), "{args:?}");
    assert_eq!(args.last().and_then(|v| v.as_str()), Some(target_url.as_str()));

    let got = wait_for(Duration::from_secs(8), || {
        std::fs::metadata(&capture).map(|m| m.len() > 2000).unwrap_or(false)
    });
    assert!(got, "local SRT listener should receive MPEG-TS bytes");
    let (st, status) = get(&mut state, "/api/v1/publish");
    assert_eq!(st, 200, "{status}");
    let rec = status["publishers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["destination"] == dest)
        .expect("publisher record");
    assert_eq!(rec["encoder"], "h264_amf", "expected real AMF publish: {rec}");
    assert_eq!(rec["hardware"], true, "{rec}");
    assert_eq!(rec["status"], "publishing", "{rec}");

    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "unpublish", "destination": dest}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);
    // Closing the publisher ends the SRT stream; listener should exit (or be stopped in drop).
    let exited = listener.wait_timeout(Duration::from_secs(4));
    if exited.is_none() {
        // Keep test bounded if the listener lingers after the connection closes.
        drop(listener);
    }
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name", "-of", "json"])
        .arg(&capture)
        .output()
        .expect("ffprobe available");
    assert!(probe.status.success(), "{}", String::from_utf8_lossy(&probe.stderr));
    let probe_json: Value = serde_json::from_slice(&probe.stdout).unwrap();
    assert_eq!(probe_json["streams"][0]["codec_name"], "h264", "{probe_json}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_multi_audio_track_map_end_to_end_ffprobe() {
    let _test_lock = PUBLISH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("multi_audio");
    let media = dir.join("multi_audio.mp4");
    let gen = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc=size=160x90:rate=25"])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000"])
        .args(["-t", "1.0", "-map", "0:v:0", "-map", "1:a:0", "-map", "2:a:0"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"])
        .args(["-c:a", "aac", "-b:a", "96k"])
        .arg(&media)
        .status()
        .expect("ffmpeg available");
    assert!(gen.success(), "two-audio-track source generation failed");
    let media_s = media.to_string_lossy().into_owned();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let received: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let rec_shared = Arc::clone(&received);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let receiver = std::thread::spawn(move || {
        let accept_deadline = Instant::now() + Duration::from_secs(8);
        let mut stream = loop {
            match listener.accept() {
                Ok((s, _)) => break Some(s),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if stop_flag.load(Ordering::SeqCst) || Instant::now() >= accept_deadline {
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break None,
            }
        };
        let Some(mut stream) = stream.take() else { return };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        loop {
            let mut buf = [0u8; 8192];
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut guard) = rec_shared.lock() {
                        if guard.len() < 1024 * 1024 {
                            guard.extend_from_slice(&buf[..n]);
                        }
                    }
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let target = format!("tcp://127.0.0.1:{port}");
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({
            "action": "add-destination",
            "target": target,
            "protocol": "tcp",
            "encoding_preset": "h264-480p30-1500",
            "audio_track_map": "1:0,0:1",
            "stream_delay_ms": 150
        }),
    );
    assert_eq!(st, 200, "{v}");
    let dest = v["destination"].as_str().unwrap().to_string();
    let (st, v) = post(
        &mut state,
        "/api/v1/actions/output",
        json!({"action": "publish", "destination": dest, "source": media_s, "prefer": "cpu"}),
    );
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["publish"]["audioTrackSources"], json!([1, 0]), "{v}");
    assert_eq!(v["publish"]["streamDelayMs"], 150, "{v}");
    let args = v["publish"]["commandArgs"].as_array().unwrap();
    // Map order follows destination index: 1 -> dest 0, 0 -> dest 1.
    let map_positions: Vec<usize> = args
        .iter()
        .enumerate()
        .filter(|(_, a)| a.as_str() == Some("-map"))
        .map(|(i, _)| i)
        .collect();
    let maps: Vec<&str> = map_positions.iter().map(|i| args[i + 1].as_str().unwrap()).collect();
    assert_eq!(maps, vec!["0:v:0", "0:a:1?", "0:a:0?"], "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "-filter:a:0" && w[1] == "adelay=150:all=1"), "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "-filter:a:1" && w[1] == "adelay=150:all=1"), "{args:?}");

    let got = wait_for(Duration::from_secs(8), || {
        received.lock().map(|g| g.len() > 40_000).unwrap_or(false)
    });
    assert!(got, "multi-audio publisher should stream MPEG-TS bytes");
    let (st, v) = post(&mut state, "/api/v1/actions/output", json!({"action": "unpublish", "destination": dest}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["outputs"]["broadcast"], false);
    stop.store(true, Ordering::SeqCst);
    let _ = receiver.join();
    let bytes = received.lock().unwrap().clone();
    assert!(bytes.len() > 376, "received {} bytes", bytes.len());
    let capture = dir.join("multi_capture.ts");
    std::fs::write(&capture, &bytes).unwrap();
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "json"])
        .arg(&capture)
        .output()
        .expect("ffprobe available");
    assert!(probe.status.success(), "{}", String::from_utf8_lossy(&probe.stderr));
    let probe_json: Value = serde_json::from_slice(&probe.stdout).unwrap();
    let kinds: Vec<&str> = probe_json["streams"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["codec_type"].as_str())
        .collect();
    let videos = kinds.iter().filter(|k| **k == "video").count();
    let audios = kinds.iter().filter(|k| **k == "audio").count();
    assert_eq!(videos, 1, "expected 1 video stream, got {kinds:?}");
    assert_eq!(audios, 2, "expected 2 mapped audio streams, got {kinds:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
