use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use openstage_core::http_server::{HttpServer, ServerConfig};
use openstage_core::settings::Settings;
use serde_json::Value;

fn raw_request(port: u16, method: &str, target: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to loopback server");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).unwrap();
    let text = String::from_utf8(resp).expect("utf-8 response");
    let split = text.find("\r\n\r\n").expect("response head terminator");
    let head = text[..split].to_string();
    let body = text[split + 4..].to_string();
    let status_line = head.lines().next().unwrap_or("");
    let status: u16 = status_line.split_whitespace().nth(1).and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad status line: {status_line:?}"));
    (status, head, body)
}

#[test]
fn serves_stats_json_on_ephemeral_loopback_port_and_shuts_down() {
    let settings = Settings::default();
    let mut server = HttpServer::bind("127.0.0.1:0", &settings, ServerConfig::default()).unwrap();
    let addr = server.local_addr();
    assert!(addr.ip().is_loopback());
    assert_eq!(addr.ip().to_string(), "127.0.0.1");
    assert_ne!(addr.port(), 0);

    let (status, head, body) = raw_request(addr.port(), "GET", "/api/v1/stats.json");
    assert_eq!(status, 200);
    assert!(head.starts_with("HTTP/1.1 200 "), "head: {head}");
    assert!(head.to_ascii_lowercase().contains("content-type: application/json"));
    let v: Value = serde_json::from_str(&body).expect("stats.json body is JSON");
    assert_eq!(v["document"]["title"], "OpenStage");
    assert_eq!(v["document"]["shots"], 0);
    assert_eq!(v["document"]["assets"], 0);
    assert_eq!(v["layers"].as_array().unwrap().len(), 5);
    assert_eq!(v["layers"][0], "Title");
    assert_eq!(v["preview"].as_array().unwrap().len(), 5);
    assert_eq!(v["live"].as_array().unwrap().len(), 5);
    assert_eq!(v["autoLive"], false);

    // shutdown joins the accept-loop thread and releases the port
    server.stop();
    let closed = TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_err();
    assert!(closed, "listener should be closed after stop");
}

#[test]
fn serves_state_routes_and_status_errors() {
    let settings = Settings { fixed_latency_ms: 175.0, ..Settings::default() };
    let config = ServerConfig {
        session_id: "sid-42".into(),
        session_key: "key-99".into(),
        streaming: true,
        relay_endpoint: Some("srt://127.0.0.1:9000".into()),
    };
    let mut server = HttpServer::bind("127.0.0.1:0", &settings, config).unwrap();
    let port = server.local_addr().port();

    let (status, _, body) = raw_request(port, "GET", "/api/v1/state/latency?probe=1");
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["sessionId"], "sid-42");
    assert_eq!(v["sessionKey"], "key-99");
    assert_eq!(v["targetLatencyMs"], 175.0);
    assert!(v["qpcTimestamp"].as_u64().is_some());
    assert_eq!(v["liveShots"].as_array().unwrap().len(), 5);

    let (status, _, body) = raw_request(port, "GET", "/api/v1/state/streaming");
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["streaming"], true);
    assert_eq!(v["sessionId"], "sid-42");
    assert_eq!(v["sessionKey"], "key-99");

    let (status, _, body) = raw_request(port, "GET", "/api/v1/state/speedtest");
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["state"], "idle");
    assert_eq!(v["relayEndpoint"], "srt://127.0.0.1:9000");

    let (status, head, body) = raw_request(port, "POST", "/api/v1/stats.json");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: get"));
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(v["error"].is_string());

    let (status, _, body) = raw_request(port, "GET", "/api/v1/unknown");
    assert_eq!(status, 404);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(v["error"].is_string());

    server.stop();

    // relay endpoint unset -> "unconfigured"
    let settings = Settings::default();
    let mut server = HttpServer::bind("127.0.0.1:0", &settings, ServerConfig::default()).unwrap();
    let port = server.local_addr().port();
    let (status, _, body) = raw_request(port, "GET", "/api/v1/state/speedtest");
    assert_eq!(status, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["state"], "unconfigured");
    let (status, _, body) = raw_request(port, "GET", "/api/v1/state/latency");
    assert_eq!(status, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["targetLatencyMs"], 100.0);
    server.stop();
}
