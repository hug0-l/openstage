//! End-to-end tests for the embedded Web GUI assets and POST action endpoints.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use openstage_core::http_server::{HttpServer, ServerConfig};
use openstage_core::settings::Settings;
use serde_json::{json, Value};

const SHOW: &str = r#"<document version="4" title="Demo Night">
  <assets>
    <asset name="Stage Logo" unique_id="s1" type="shot" media-type="9" created_for_layer="1" />
    <asset name="Ripples" unique_id="s2" type="shot" media-type="9" created_for_layer="3" />
    <asset name="River Cam" unique_id="s3" type="shot" media-type="9" created_for_layer="3" />
    <asset name="House Bed" unique_id="s4" type="shot" media-type="1" created_for_layer="5" />
  </assets>
  <shots>
    <shot unique_id="s1" event_type="2" />
    <shot unique_id="s2" event_type="2" />
    <shot unique_id="s3" event_type="2" />
    <shot unique_id="s4" event_type="2" />
  </shots>
  <extra helper="kept" />
</document>"#;

fn request(port: u16, method: &str, target: &str, body: Option<&str>) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to loopback server");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let payload = body.unwrap_or("").as_bytes();
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    if !payload.is_empty() {
        stream.write_all(payload).unwrap();
    }
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).unwrap();
    let split = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("missing response head terminator in {:?}", String::from_utf8_lossy(&resp)));
    let head = String::from_utf8_lossy(&resp[..split]).into_owned();
    let body = resp[split + 4..].to_vec();
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad status line: {head:?}"));
    (status, head, body)
}

fn get(port: u16, target: &str) -> (u16, String, Vec<u8>) { request(port, "GET", target, None) }
fn post(port: u16, target: &str, body: &str) -> (u16, String, Vec<u8>) { request(port, "POST", target, Some(body)) }

fn json_body(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or_else(|e| panic!("invalid JSON body ({e}): {}", String::from_utf8_lossy(body)))
}

fn text(body: &[u8]) -> String { String::from_utf8_lossy(body).into_owned() }

fn temp_path(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("openstage_webui_{name}_{}.wcst", std::process::id()));
    p
}

fn start_server() -> (HttpServer, u16) {
    let server = HttpServer::bind("127.0.0.1:0", &Settings::default(), ServerConfig::default()).unwrap();
    let port = server.local_addr().port();
    (server, port)
}

#[test]
fn serves_html_js_css_with_own_branding_and_no_external_resources() {
    let (mut server, port) = start_server();

    let (status, head, body) = get(port, "/");
    assert_eq!(status, 200);
    let lower_head = head.to_ascii_lowercase();
    assert!(lower_head.contains("content-type: text/html"), "head: {head}");
    let html = text(&body);
    assert!(html.contains("OpenStage"));
    assert!(html.contains(env!("CARGO_PKG_VERSION")), "version should be substituted");
    assert!(!html.contains("{{VERSION}}"));
    assert!(html.contains("/ui/app.js"));
    assert!(html.contains("/ui/style.css"));
    assert!(html.contains("<svg"), "inline own SVG logo expected");

    let (status, head, body) = get(port, "/ui/app.js");
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: text/javascript"), "head: {head}");
    let js = text(&body);
    assert!(js.contains("fetch("));
    assert!(js.contains("/api/v1/actions/"));
    assert!(js.contains("setInterval(poll, POLL_MS)"));
    assert!(js.contains("requestAnimationFrame"));

    let (status, head, body) = get(port, "/ui/style.css");
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: text/css"), "head: {head}");
    let css = text(&body);
    assert!(css.contains("--live"));
    assert!(css.contains("prefers-reduced-motion"));

    // Own branding only; no vendor names or external network references anywhere in the assets.
    for (name, asset) in [("index.html", &html), ("app.js", &js), ("style.css", &css)] {
        let lower = asset.to_ascii_lowercase();
        for banned in ["wirecast", "telestream", "http://", "https://", "cdn.", "@import"] {
            assert!(!lower.contains(banned), "{name} must not contain {banned:?}");
        }
    }

    // Existing state routes stay intact next to the UI routes.
    let (status, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(status, 200);
    assert_eq!(json_body(&body)["document"]["title"], "OpenStage");
    let (status, _, _) = get(port, "/api/v1/state/latency");
    assert_eq!(status, 200);
    let (status, _, _) = get(port, "/api/v1/state/outputs");
    assert_eq!(status, 200);
    let (status, _, _) = get(port, "/api/v1/state/streaming");
    assert_eq!(status, 200);
    let (status, _, _) = get(port, "/api/v1/state/speedtest");
    assert_eq!(status, 200);

    // Unknown UI asset and unknown paths stay JSON 404s; method mismatches keep 405 + Allow.
    let (status, head, body) = get(port, "/ui/missing.js");
    assert_eq!(status, 404);
    assert!(head.to_ascii_lowercase().contains("content-type: application/json"));
    assert!(json_body(&body)["error"].is_string());
    let (status, head, body) = get(port, "/api/v1/actions/open");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: post"), "head: {head}");
    assert!(json_body(&body)["error"].is_string());
    let (status, head, _) = post(port, "/api/v1/stats.json", "{}");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: get"), "head: {head}");
    server.stop();
}

#[test]
fn action_open_loads_document_and_stats_expose_layers_shots_and_speeds() {
    let (mut server, port) = start_server();
    let path = temp_path("show");
    std::fs::write(&path, SHOW).unwrap();
    let path_str = path.to_str().unwrap();

    // Before open: fresh default document.
    let (_, _, body) = get(port, "/api/v1/stats.json");
    let before = json_body(&body);
    assert_eq!(before["document"]["assets"], 0);
    assert_eq!(before["document"]["shots"], 0);
    assert_eq!(before["shots"], json!([]));

    let req = json!({"path": path_str});
    let (status, head, body) = post(port, "/api/v1/actions/open", &req.to_string());
    assert_eq!(status, 200, "{}", text(&body));
    assert!(head.to_ascii_lowercase().contains("content-type: application/json"));
    let v = json_body(&body);
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "open");
    assert_eq!(v["path"], path_str);
    assert_eq!(v["title"], temp_path("show").file_stem().unwrap().to_str().unwrap());
    assert_eq!(v["stats"]["document"]["assets"], 4);
    assert_eq!(v["stats"]["document"]["shots"], 4);
    assert_eq!(v["stats"]["document"]["otherChildren"], 1);

    // GET state routes reflect the loaded document.
    let (status, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(status, 200);
    let stats = json_body(&body);
    assert_eq!(stats["document"]["title"], v["title"]);
    assert_eq!(
        stats["layers"],
        json!(["Title", "Foreground", "Normal", "Background", "Audio"])
    );
    assert_eq!(stats["shots"].as_array().unwrap().len(), 4);
    assert_eq!(stats["shots"][0], json!({"id": 1, "name": "Stage Logo", "kind": "shot", "layer": 1}));
    assert_eq!(stats["shots"][1]["name"], "Ripples");
    assert_eq!(stats["shots"][1]["layer"], 3);
    assert_eq!(stats["shots"][2]["name"], "River Cam");
    assert_eq!(stats["shots"][3]["layer"], 5);
    assert_eq!(stats["preview"], json!([null, null, null, null, null]));
    assert_eq!(stats["live"], json!([null, null, null, null, null]));
    assert_eq!(stats["autoLive"], false);
    assert_eq!(stats["transitionSpeed"], "normal");
    assert_eq!(stats["transitionSpeeds"].as_array().unwrap().len(), 5);
    assert_eq!(stats["transitionSpeeds"][0], json!({"speed": "slowest", "durationMs": 2000}));
    assert_eq!(stats["transitionSpeeds"][2], json!({"speed": "normal", "durationMs": 800}));
    assert_eq!(stats["transitionSpeeds"][4], json!({"speed": "fastest", "durationMs": 150}));

    // Failed opens leave the loaded document untouched.
    let (status, _, body) = post(port, "/api/v1/actions/open", &json!({"path": "C:/definitely/not/here.wcst"}).to_string());
    assert_eq!(status, 404);
    assert!(json_body(&body)["error"].is_string());
    let bad = temp_path("bad");
    std::fs::write(&bad, "<notdocument/>").unwrap();
    let (status, _, body) = post(port, "/api/v1/actions/open", &json!({"path": bad.to_str().unwrap()}).to_string());
    assert_eq!(status, 400);
    assert!(json_body(&body)["error"].is_string());
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["document"]["shots"], 4);
    assert_eq!(json_body(&body)["document"]["title"], v["title"]);

    // Malformed requests.
    let (status, _, body) = post(port, "/api/v1/actions/open", "{not json");
    assert_eq!(status, 400);
    assert!(json_body(&body)["error"].is_string());
    let (status, _, _) = post(port, "/api/v1/actions/open", "[]");
    assert_eq!(status, 400);
    let (status, _, _) = post(port, "/api/v1/actions/open", &json!({"path": "   "}).to_string());
    assert_eq!(status, 400);
    let (status, _, body) = post(port, "/api/v1/actions/does-not-exist", "{}");
    assert_eq!(status, 404);
    assert!(json_body(&body)["error"].is_string());

    server.stop();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&bad);
}

#[test]
fn action_switch_auto_live_and_transition_speed_control_the_document() {
    let (mut server, port) = start_server();
    let path = temp_path("switch");
    std::fs::write(&path, SHOW).unwrap();
    let (status, _, body) = post(port, "/api/v1/actions/open", &json!({"path": path.to_str().unwrap()}).to_string());
    assert_eq!(status, 200, "{}", text(&body));

    // Switch by layer name with a 1-based shot id: set_active_shot + go.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/switch",
        &json!({"layer": "Normal", "shot": 2}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "switch");
    assert_eq!(v["layer"], "Normal");
    assert_eq!(v["layerIndex"], 3);
    assert_eq!(v["shot"], 2);
    assert_eq!(v["preview"], 2);
    assert_eq!(v["live"], 2);
    assert_eq!(v["autoLive"], false);
    assert_eq!(v["transitionSpeed"], "normal");
    assert_eq!(v["durationMs"], 800);

    let (_, _, body) = get(port, "/api/v1/stats.json");
    let stats = json_body(&body);
    assert_eq!(stats["preview"], json!([null, null, 2, null, null]));
    assert_eq!(stats["live"], json!([null, null, 2, null, null]));

    // Switch by 1-based integer layer index.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/switch",
        &json!({"layer": 1, "shot": 1}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    assert_eq!(json_body(&body)["layer"], "Title");
    let (_, _, body) = get(port, "/api/v1/stats.json");
    let stats = json_body(&body);
    assert_eq!(stats["preview"], json!([1, null, 2, null, null]));
    assert_eq!(stats["live"], json!([1, null, 2, null, null]));

    // AutoLive on; selecting another shot on Normal goes live immediately.
    let (status, _, body) = post(port, "/api/v1/actions/auto-live", &json!({"on": true}).to_string());
    assert_eq!(status, 200, "{}", text(&body));
    assert_eq!(json_body(&body)["on"], true);
    let (status, _, body) = post(
        port,
        "/api/v1/actions/switch",
        &json!({"layer": "Normal", "shot": 3}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["preview"], 3);
    assert_eq!(v["live"], 3);
    assert_eq!(v["autoLive"], true);
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["autoLive"], true);
    assert_eq!(json_body(&body)["live"], json!([1, null, 3, null, null]));
    assert_eq!(json_body(&body)["preview"], json!([1, null, 3, null, null]));
    // /api/v1/state/latency also reflects AutoLive + live layout.
    let (_, _, body) = get(port, "/api/v1/state/latency");
    let latency = json_body(&body);
    assert_eq!(latency["autoLive"], true);
    assert_eq!(latency["liveShots"], json!([1, null, 3, null, null]));

    // AutoLive off: selection no longer auto-goes live until Go/switch runs.
    let (status, _, body) = post(port, "/api/v1/actions/auto-live", &json!({"on": false}).to_string());
    assert_eq!(status, 200);
    assert_eq!(json_body(&body)["on"], false);

    // Transition speed tokens + durations (from transition::speed_duration_ms).
    for (speed, ms) in [("slowest", 2000), ("slow", 1200), ("fast", 400), ("fastest", 150), ("normal", 800)] {
        let (status, _, body) = post(port, "/api/v1/actions/transition-speed", &json!({"speed": speed}).to_string());
        assert_eq!(status, 200, "speed {speed}: {}", text(&body));
        let v = json_body(&body);
        assert_eq!(v["speed"], speed);
        assert_eq!(v["durationMs"], ms);
        let (_, _, body) = get(port, "/api/v1/stats.json");
        assert_eq!(json_body(&body)["transitionSpeed"], speed);
    }
    let (status, _, body) = post(port, "/api/v1/actions/transition-speed", &json!({"speed": "ludicrous"}).to_string());
    assert_eq!(status, 400);
    assert!(json_body(&body)["error"].is_string());
    let (status, _, _) = post(port, "/api/v1/actions/transition-speed", &json!({"speed": 3}).to_string());
    assert_eq!(status, 400);

    // switch responses carry the duration of the current speed for UI animation.
    let (_, _, body) = post(port, "/api/v1/actions/switch", &json!({"layer": "Audio", "shot": 4}).to_string());
    let v = json_body(&body);
    assert_eq!(v["layer"], "Audio");
    assert_eq!(v["durationMs"], 800);
    assert_eq!(v["preview"], 4);
    assert_eq!(v["live"], 4);

    // Invalid switch requests are rejected without changing the layout.
    let cases = [
        (json!({"layer": "NoSuchLayer", "shot": 1}), 404),
        (json!({"layer": 99, "shot": 1}), 404),
        (json!({"layer": "Title", "shot": 99}), 400),
        (json!({"layer": "Title", "shot": 0}), 400),
        (json!({"layer": "Title", "shot": "1"}), 400),
        (json!({"shot": 1}), 400),
        (json!({"layer": "Title"}), 400),
        (json!({"layer": true, "shot": 1}), 400),
        (json!({"layer": "Title", "shot": 1, "autoLive": "yes"}), 400),
    ];
    for (body, expected) in cases {
        let (status, _, resp) = post(port, "/api/v1/actions/switch", &body.to_string());
        assert_eq!(status, expected, "body {body} -> {}", text(&resp));
        assert!(json_body(&resp)["error"].is_string());
    }
    let (_, _, body) = get(port, "/api/v1/stats.json");
    let stats = json_body(&body);
    assert_eq!(stats["live"], json!([1, null, 3, null, 4]));
    assert_eq!(stats["preview"], json!([1, null, 3, null, 4]));

    // Invalid auto-live requests.
    let (status, _, _) = post(port, "/api/v1/actions/auto-live", &json!({}).to_string());
    assert_eq!(status, 400);
    let (status, _, _) = post(port, "/api/v1/actions/auto-live", &json!({"on": "true"}).to_string());
    assert_eq!(status, 400);

    server.stop();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn action_output_controls_broadcast_record_iso_snapshot() {
    let (mut server, port) = start_server();

    // Broadcast requires a destination that was added first.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "rtmp://studio/live"}).to_string(),
    );
    assert_eq!(status, 409);
    assert!(json_body(&body)["error"].is_string());
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    assert_eq!(json_body(&body)["broadcast"], false);

    // add-destination (empty / duplicate / wrong type rejected).
    for dest in ["rtmp://studio/primary", "srt://studio:9000"] {
        let (status, _, body) = post(
            port,
            "/api/v1/actions/output",
            &json!({"action": "add-destination", "destination": dest}).to_string(),
        );
        assert_eq!(status, 200, "{}", text(&body));
        let v = json_body(&body);
        assert_eq!(v["ok"], true);
        assert_eq!(v["action"], "add-destination");
        assert_eq!(v["destination"], dest);
        let list = v["outputs"]["destinations"].as_array().unwrap();
        assert_eq!(list.last(), Some(&json!(dest)));
        assert!(list.len() <= 2 && list.contains(&json!(dest)));
    }
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    assert_eq!(json_body(&body)["destinations"], json!(["rtmp://studio/primary", "srt://studio:9000"]));
    let (status, _, _) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "add-destination", "destination": "rtmp://studio/primary"}).to_string(),
    );
    assert_eq!(status, 409);
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "add-destination", "destination": ""}).to_string());
    assert_eq!(status, 400);
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "add-destination"}).to_string());
    assert_eq!(status, 400);

    // Unknown destination still rejected.
    let (status, _, _) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "rtmp://nope"}).to_string(),
    );
    assert_eq!(status, 409);

    // Start broadcast; single active destination; restart replaces it.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "rtmp://studio/primary"}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["outputs"]["broadcast"], true);
    assert_eq!(v["outputs"]["activeDestination"], "rtmp://studio/primary");
    let (_, _, body) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "srt://studio:9000"}).to_string(),
    );
    assert_eq!(json_body(&body)["outputs"]["activeDestination"], "srt://studio:9000");
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    let outs = json_body(&body);
    assert_eq!(outs["broadcast"], true);
    assert_eq!(outs["activeDestination"], "srt://studio:9000");
    assert_eq!(outs["destinations"], json!(["rtmp://studio/primary", "srt://studio:9000"]));

    // Record toggle with explicit time_ms -> deterministic start/stop/duration.
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record", "time_ms": 1000}).to_string());
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["recordToDisk"], true);
    assert_eq!(v["timeMs"], 1000);
    assert_eq!(v["outputs"]["recordToDisk"], true);
    assert_eq!(v["outputs"]["activeRecording"]["startedMs"], 1000);
    assert_eq!(v["outputs"]["activeRecording"]["path"], Value::Null);
    assert_eq!(v["outputs"]["recordingCount"], 1);
    assert_eq!(v["outputs"]["broadcast"], true, "record toggle must not disturb broadcast");

    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record", "time_ms": 3500}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["recordToDisk"], false);
    assert_eq!(v["outputs"]["recordToDisk"], false);
    assert_eq!(v["outputs"]["activeRecording"], Value::Null);
    assert_eq!(v["outputs"]["recordingCount"], 1);

    // Record toggle without time_ms uses the server clock.
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record"}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["outputs"]["recordToDisk"], true);
    assert_eq!(v["outputs"]["recordingCount"], 2);
    assert!(v["outputs"]["activeRecording"]["startedMs"].as_u64().is_some());
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record", "time_ms": "soon"}).to_string());
    assert_eq!(status, 400);

    // ISO toggle and snapshot.
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "iso-toggle"}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["isoRecord"], true);
    assert_eq!(v["outputs"]["isoRecord"], true);
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "snapshot", "name": "live_001"}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["snapshot"], "live_001.png");
    assert_eq!(v["outputs"]["snapshots"], json!(["live_001.png"]));
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "snapshot"}).to_string());
    assert_eq!(status, 200);
    assert_eq!(json_body(&body)["snapshot"], "snapshot_2.png");
    let (_, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "snapshot", "name": "Upper.PNG"}).to_string());
    assert_eq!(json_body(&body)["outputs"]["snapshots"], json!(["live_001.png", "snapshot_2.png", "Upper.PNG"]));

    // ISO toggles back off, stop-broadcast leaves recording untouched.
    let (_, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "iso-toggle"}).to_string());
    assert_eq!(json_body(&body)["isoRecord"], false);
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "stop-broadcast"}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["outputs"]["broadcast"], false);
    assert_eq!(v["outputs"]["activeDestination"], Value::Null);
    assert_eq!(v["outputs"]["recordToDisk"], true);
    assert_eq!(v["outputs"]["recordingCount"], 2);
    // Stopping again is harmless.
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "stop-broadcast"}).to_string());
    assert_eq!(status, 200);

    // Unknown/invalid output actions.
    for bad in [json!({}), json!({"action": ""}), json!({"action": 7}), json!({"action": "explode"})] {
        let (status, _, body) = post(port, "/api/v1/actions/output", &bad.to_string());
        assert_eq!(status, 400, "body {bad}: {}", text(&body));
        assert!(json_body(&body)["error"].is_string());
    }

    // GET /api/v1/state/outputs reflects everything persisted in the state model.
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    let outs = json_body(&body);
    assert_eq!(outs["broadcast"], false);
    assert_eq!(outs["recordToDisk"], true);
    assert_eq!(outs["recordingCount"], 2);
    assert_eq!(outs["snapshots"], json!(["live_001.png", "snapshot_2.png", "Upper.PNG"]));
    let (status, _, _) = post(port, "/api/v1/state/outputs", "{}");
    assert_eq!(status, 405);

    server.stop();
}

#[test]
fn concurrent_polling_and_actions_share_state_safely() {
    let (mut server, port) = start_server();
    let path = temp_path("concurrent");
    std::fs::write(&path, SHOW).unwrap();
    let (status, _, _) = post(port, "/api/v1/actions/open", &json!({"path": path.to_str().unwrap()}).to_string());
    assert_eq!(status, 200);
    let (status, _, _) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "add-destination", "destination": "rtmp://studio/live"}).to_string(),
    );
    assert_eq!(status, 200);

    let mut handles = Vec::new();
    for worker in 0..8 {
        handles.push(std::thread::spawn(move || {
            for round in 0..12 {
                if worker % 2 == 0 {
                    // Poller: existing GUI poll set.
                    for target in [
                        "/api/v1/stats.json",
                        "/api/v1/state/latency",
                        "/api/v1/state/outputs",
                        "/api/v1/state/streaming",
                        "/api/v1/state/speedtest",
                    ] {
                        let (status, _, body) = get(port, target);
                        assert_eq!(status, 200, "{target}");
                        assert!(json_body(&body).is_object());
                    }
                } else {
                    // Mutator: alternate broadcast on/off and snapshot/ISO toggles.
                    let body = if round % 2 == 0 {
                        json!({"action": "start-broadcast", "destination": "rtmp://studio/live"}).to_string()
                    } else {
                        json!({"action": "stop-broadcast"}).to_string()
                    };
                    let (status, _, resp) = post(port, "/api/v1/actions/output", &body);
                    assert_eq!(status, 200, "{}", text(&resp));
                    let (status, _, resp) = post(port, "/api/v1/actions/output", &json!({"action": "iso-toggle"}).to_string());
                    assert_eq!(status, 200, "{}", text(&resp));
                    assert!(json_body(&resp)["outputs"].is_object());
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("worker thread must not panic");
    }
    // State remains consistent and the server still serves after the concurrent load.
    let (status, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(status, 200);
    assert_eq!(json_body(&body)["document"]["shots"], 4);
    let (status, _, body) = get(port, "/api/v1/state/outputs");
    assert_eq!(status, 200);
    let outs = json_body(&body);
    assert_eq!(outs["destinations"], json!(["rtmp://studio/live"]));
    assert_eq!(outs["recordToDisk"], false);
    assert!(outs["isoRecord"].is_boolean());
    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200);
    assert!(text(&body).contains("OpenStage"));

    server.stop();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn cli_ui_alias_serves_the_web_gui_on_an_ephemeral_port() {
    let settings_file = temp_path("settings");
    let _ = std::fs::remove_file(&settings_file);
    let mut child = Command::new(env!("CARGO_BIN_EXE_openstage"))
        .args(["ui", "0"])
        .env("OPENSTAGE_SETTINGS_PATH", &settings_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let v: Value = serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("bad startup line {line:?}: {e}"));
    assert_eq!(v["kind"], "serve");
    assert_eq!(v["host"], "127.0.0.1");
    let port = v["port"].as_u64().unwrap() as u16;
    assert_ne!(port, 0);

    let (status, head, body) = get(port, "/");
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: text/html"));
    assert!(text(&body).contains("OpenStage"));
    let (status, _, body) = post(port, "/api/v1/actions/auto-live", &json!({"on": true}).to_string());
    assert_eq!(status, 200, "{}", text(&body));
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["autoLive"], true);

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&settings_file);
}
