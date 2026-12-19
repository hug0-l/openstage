//! Multipart MJPEG keyed monitor stream tests over a real loopback TCP
//! connection: multiple frames, pixel verification, parameter validation and
//! proof that a streaming connection does not block other requests.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use openstage_core::http_server::{HttpServer, ServerConfig};
use openstage_core::settings::Settings;
use serde_json::{json, Value};

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .args(["-version"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn tmp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("openstage_keyed_stream_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_status_head(raw: &[u8]) -> (u16, String, Vec<u8>) {
    let split = find_subslice(raw, b"\r\n\r\n").unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body = if split + 4 <= raw.len() { raw[split + 4..].to_vec() } else { Vec::new() };
    (status, head, body)
}

fn http_request(addr: SocketAddr, method: &str, path: &str, body: Option<&Value>) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).unwrap();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let payload = body.map(|b| b.to_string()).unwrap_or_default();
    let req = if body.is_some() {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        )
    } else {
        format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
    };
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    parse_status_head(&raw)
}

fn http_post(addr: SocketAddr, path: &str, body: &Value) -> (u16, Value) {
    let (status, _, body) = http_request(addr, "POST", path, Some(body));
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, v)
}

fn http_get(addr: SocketAddr, path: &str) -> (u16, String, Vec<u8>) {
    http_request(addr, "GET", path, None)
}

#[test]
fn keyed_stream_mjpeg_sends_multiple_frames_and_does_not_block_server() {
    if !ffmpeg_available() {
        return;
    }
    let dir = tmp_dir("mjpeg");
    let green = dir.join("green_redbox.png");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x00FF00:s=160x90"])
        .args(["-vf", "drawbox=x=40:y=20:w=40:h=40:color=red:t=fill", "-frames:v", "1"])
        .arg(&green)
        .status()
        .expect("ffmpeg available");
    assert!(status.success());

    let mut server = HttpServer::bind("127.0.0.1:0", &Settings::default(), ServerConfig::default()).unwrap();
    let addr = server.local_addr();
    let (st, v) = http_post(
        addr,
        "/api/v1/actions/output",
        &json!({
            "action": "configure-program",
            "inputs": [{"path": green.to_string_lossy(), "x": 0, "y": 0, "width": 160, "height": 90}],
            "width": 160, "height": 90, "fps": 25, "duration_secs": 0.4
        }),
    );
    assert_eq!(st, 200, "{v}");
    let (st, v) = http_post(
        addr,
        "/api/v1/actions/output",
        &json!({
            "action": "configure-keying", "layer": 0,
            "chroma_key": {"color": "green", "similarity": 0.35, "blend": 0.1, "despill": true}
        }),
    );
    assert_eq!(st, 200, "{v}");

    let mut client = TcpStream::connect(addr).unwrap();
    client.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    let req = format!(
        "GET /api/v1/program/keyed-stream?layer=0&width=320&height=180&fps=8 HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    );
    client.write_all(req.as_bytes()).unwrap();
    client.flush().unwrap();

    let mut raw: Vec<u8> = Vec::new();
    let mut header_checked = false;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut frames: Vec<Vec<u8>> = Vec::new();
    while Instant::now() < deadline && frames.len() < 2 {
        let mut buf = [0u8; 8192];
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if !header_checked {
                    if let Some(pos) = find_subslice(&raw, b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..pos]).to_ascii_lowercase();
                        assert!(head.contains("200 ok"), "unexpected stream status: {head}");
                        assert!(head.contains("multipart/x-mixed-replace"), "missing MJPEG content type: {head}");
                        assert!(head.contains("boundary=openstageframe"), "missing boundary: {head}");
                        header_checked = true;
                    }
                }
                if header_checked {
                    // Parse complete JPEG frames out of the multipart payload.
                    let payload = &raw[find_subslice(&raw, b"\r\n\r\n").unwrap() + 4..];
                    let mut pos = 0usize;
                    let mut parsed: Vec<Vec<u8>> = Vec::new();
                    while let Some(start) = find_subslice(&payload[pos..], b"\xff\xd8").map(|i| pos + i) {
                        if let Some(end) = find_subslice(&payload[start..], b"\xff\xd9").map(|i| start + i + 2) {
                            parsed.push(payload[start..end].to_vec());
                            pos = end;
                        } else {
                            break;
                        }
                    }
                    frames = parsed;
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
    assert!(header_checked, "stream headers were not received");
    assert!(frames.len() >= 2, "expected at least two JPEG frames, got {}", frames.len());
    for (i, frame) in frames.iter().enumerate() {
        assert!(frame.len() > 500, "frame {i} too small: {}", frame.len());
        assert_eq!(&frame[..2], &[0xFF, 0xD8], "frame {i} missing JPEG SOI");
        assert_eq!(&frame[frame.len() - 2..], &[0xFF, 0xD9], "frame {i} missing JPEG EOI");
    }
    // Multipart boundary parts exist per frame.
    let boundary_count = raw.windows(b"--openstageframe".len()).filter(|w| *w == b"--openstageframe").count();
    assert!(boundary_count >= 2, "expected multipart boundary per frame, got {boundary_count}");

    // While the streaming connection is still open, another request must be
    // served promptly (the state mutex is not held by the stream worker).
    let t0 = Instant::now();
    let (st, _, body) = http_get(addr, "/api/v1/program");
    let elapsed = t0.elapsed();
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&body));
    assert!(elapsed < Duration::from_secs(3), "concurrent request blocked for {elapsed:?}");
    let (st, _, _) = http_get(addr, "/api/v1/state/latency");
    assert_eq!(st, 200);

    // Pixel-verify the first streamed frame (decoded by ffmpeg).
    let first = dir.join("first.jpg");
    std::fs::write(&first, &frames[0]).unwrap();
    let raw_rgb = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(&first)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
        .output()
        .unwrap();
    assert!(raw_rgb.status.success(), "{}", String::from_utf8_lossy(&raw_rgb.stderr));
    let w = 320usize;
    let h = 180usize;
    assert_eq!(raw_rgb.stdout.len(), w * h * 3);
    let px = |x: usize, y: usize| -> (u8, u8, u8) {
        let o = (y * w + x) * 3;
        (raw_rgb.stdout[o], raw_rgb.stdout[o + 1], raw_rgb.stdout[o + 2])
    };
    let bg = px(10, 10);
    assert!(bg.0 < 45 && bg.1 < 45 && bg.2 < 45, "keyed-out green should composite to black, got {bg:?}");
    let box_px = px(120, 80);
    assert!(box_px.0 > 150 && box_px.1 < 110, "red box should remain visible, got {box_px:?}");

    // Client disconnect: drop the stream and confirm the server remains healthy.
    drop(client);
    std::thread::sleep(Duration::from_millis(250));
    let (st, _, _) = http_get(addr, "/api/v1/state/outputs");
    assert_eq!(st, 200);

    // Parameter validation over TCP returns JSON errors before streaming.
    for (path, wanted) in [
        ("/api/v1/program/keyed-stream?layer=9", 404),
        ("/api/v1/program/keyed-stream?layer=bad", 400),
        ("/api/v1/program/keyed-stream?layer=0&fps=99", 400),
        ("/api/v1/program/keyed-stream?layer=0&width=9999", 400),
        ("/api/v1/program/keyed-stream?layer=0&height=1", 400),
        ("/api/v1/program/keyed-stream?layer=0&path=C:/definitely/missing-stream.png", 404),
    ] {
        let (st, _head, body) = http_get(addr, path);
        assert_eq!(st, wanted, "{path}: {}", String::from_utf8_lossy(&body));
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        assert!(v["error"].is_string(), "{path}: {body:?}");
    }
    let (st, _head, body) = http_get(addr, "/api/v1/program/keyed-frame?layer=0");
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&body));
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
