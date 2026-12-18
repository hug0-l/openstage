use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::Duration;

const SAMPLE: &str = r#"<document version="4">
  <assets>
    <asset name="Logo" unique_id="s1" type="shot" media-type="9" created_for_layer="1" />
    <asset name="Ripples" unique_id="s2" type="shot" media-type="9" created_for_layer="3" />
    <asset name="river" unique_id="s3" type="shot" media-type="9" created_for_layer="3" />
  </assets>
  <shots>
    <shot unique_id="s1" event_type="2" />
    <shot unique_id="s2" event_type="2" />
    <shot unique_id="s3" event_type="2" />
  </shots>
</document>"#;

fn temp(name: &str) -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("openstage_cli_{}_{}.wcst", name, std::process::id()));
    p
}

fn exe() -> &'static str { env!("CARGO_BIN_EXE_openstage") }

#[test]
fn create_then_inspect() {
    let p = temp("create");
    let out = Command::new(exe()).args(["create", p.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["kind"], "wcst document");
    assert_eq!(v["layers"][0], "Title");
    assert_eq!(v["shots"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn switch_layer_by_name_and_index_autolive_save() {
    let p = temp("switch");
    std::fs::write(&p, SAMPLE).unwrap();
    // switch by layer name, AutoLive on
    let out = Command::new(exe())
        .args(["switch", p.to_str().unwrap(), "normal", "1", "--auto-live", "--save"])
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["layer"], "Normal");
    assert_eq!(v["preview"], 1);
    assert_eq!(v["live"], 1);
    assert_eq!(v["auto_live"], true);
    assert_eq!(v["saved"], true);
    // the saved file now has AutoLive persisted through selection semantics
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["shots"].as_array().unwrap().len(), 3);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn addshot_creates_and_saves_shot_on_layer() {
    let p = temp("addshot");
    let out = Command::new(exe()).args(["create", p.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success());
    let out = Command::new(exe())
        .args(["addshot", p.to_str().unwrap(), "normal", "C:/media/clip 1.mov", "--save"])
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["layer"], "Normal");
    assert_eq!(v["shot_id"], 1);
    assert_eq!(v["name"], "clip 1.mov");
    assert_eq!(v["saved"], true);
    // persisted: inspect shows one shot created for layer 3
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["shots"].as_array().unwrap().len(), 1);
    assert_eq!(v["shots"][0]["layer"], 3);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn switch_errors() {
    let p = temp("err");
    std::fs::write(&p, SAMPLE).unwrap();
    let out = Command::new(exe()).args(["switch", p.to_str().unwrap(), "nosuchlayer", "0"]).output().unwrap();
    assert_eq!(out.status.code(), Some(4));
    let out = Command::new(exe()).args(["switch", p.to_str().unwrap(), "Title", "99"]).output().unwrap();
    assert_eq!(out.status.code(), Some(4));
    let out = Command::new(exe()).args(["inspect", "C:/does/not/exist.wcst"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let _ = std::fs::remove_file(&p);
}

#[test]
fn inspect_invalid_wcst_fails() {
    let p = temp("bad");
    std::fs::write(&p, "<notdocument/>").unwrap();
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    let _ = std::fs::remove_file(&p);
}

#[test]
fn serve_starts_loopback_and_serves_state_routes() {
    let settings_file = temp("serve_settings.json");
    let _ = std::fs::remove_file(&settings_file);
    let mut child = Command::new(exe())
        .args(["serve", "0", "--session-id", "sid-cli", "--session-key", "key-cli", "--streaming"])
        .env("OPENSTAGE_SETTINGS_PATH", &settings_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let v: serde_json::Value = serde_json::from_str(line.trim())
        .unwrap_or_else(|e| panic!("bad serve startup line {line:?}: {e}"));
    assert_eq!(v["kind"], "serve");
    assert_eq!(v["host"], "127.0.0.1");
    assert_eq!(v["fixed_latency_ms"], 100.0);
    let port = v["port"].as_u64().unwrap() as u16;
    assert_ne!(port, 0);

    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.write_all(b"GET /api/v1/state/streaming HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "resp: {resp}");
    let body: serde_json::Value = serde_json::from_str(resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["streaming"], true);
    assert_eq!(body["sessionId"], "sid-cli");
    assert_eq!(body["sessionKey"], "key-cli");

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&settings_file);
}

#[test]
fn serve_requires_valid_port() {
    let out = Command::new(exe()).args(["serve", "not-a-port"]).output().unwrap();
    assert_eq!(out.status.code(), Some(64));
    let out = Command::new(exe()).args(["serve"]).output().unwrap();
    assert_eq!(out.status.code(), Some(64));
}
