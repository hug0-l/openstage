//! Recovered task/source worker RPC transport over loopback TCP.
//!
//! Framing is a 4-byte little-endian payload length followed by UTF-8 JSON; payloads
//! of `0x80000` bytes or more are refused. Requests use the three reserved keys
//! `pm::unique_id`, `pm::command` and `pm::request`. Responses echo `pm::unique_id`
//! and (for dispatched handlers) `pm::command`. `pm::ping` is answered without a
//! handler; an empty/missing command yields error code `-3` ("No command : "), and
//! an unknown command yields error code `-2` ("No handler for cmd '<name>'").
//!
//! The 33 `pm::tsrc::*` methods are accepted as canonical source-task RPC names.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

pub const MAX_PAYLOAD: usize = 0x80000;
pub const LAUNCH_WAIT_POLLS: u32 = 40;
pub const LAUNCH_WAIT_INTERVAL_MS: u64 = 250;

pub const CONTROL_COMMANDS: [&str; 6] = [
    "pm::alive",
    "pm::quit",
    "pm::exit",
    "pm::log",
    "pm::task-load-failure",
    "pm::ping",
];

/// The 33 recovered `pm::tsrc::*` source-task RPC method names.
pub const TSRC_COMMANDS: [&str; 33] = [
    "configuration_to_gui",
    "discovery_hotplug_event",
    "execute_custom_action_command",
    "execute_ptz_command",
    "generic_message",
    "gui_to_configuration",
    "handle_shot_event",
    "launch_skottie_title_browser",
    "log",
    "notify_canvas_settings",
    "send_api_event",
    "set_configuration",
    "set_fixed_latency_seconds",
    "set_runtime_settings",
    "source_available",
    "source_hotplug_event",
    "source_unavailable",
    "start_discovery",
    "start_source",
    "stop_discovery",
    "stop_source",
    "suspend_discovery",
    "test_patois",
    "trigger_shutdown",
    "update_build_out_duration",
    "update_configuration",
    "update_connection_state",
    "update_gui",
    "update_maximum_latency_seconds",
    "update_production",
    "update_ptz_command_suite",
    "validate_gui",
    "zoom_sdk_join_meeting",
];

/// Worker launch argument vector: `-name <name> -port <port> -task <task> -guid <guid>`.
pub fn launch_args(name: &str, port: u16, task: &str, guid: &str) -> Vec<String> {
    vec![
        "-name".to_string(),
        name.to_string(),
        "-port".to_string(),
        port.to_string(),
        "-task".to_string(),
        task.to_string(),
        "-guid".to_string(),
        guid.to_string(),
    ]
}

/// Encode one JSON message as `u32 LE length || JSON UTF-8`.
pub fn encode_frame(value: &serde_json::Value) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| format!("serialize: {e}"))?;
    if bytes.len() > MAX_PAYLOAD {
        return Err(format!(
            "payload too large: {} bytes exceeds max {}",
            bytes.len(),
            MAX_PAYLOAD
        ));
    }
    let mut out = Vec::with_capacity(4 + bytes.len());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&bytes);
    Ok(out)
}

pub fn write_frame<W: Write>(w: &mut W, value: &serde_json::Value) -> io::Result<()> {
    let frame = encode_frame(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    w.write_all(&frame)?;
    w.flush()
}

/// Read one framed JSON message. Returns `Ok(None)` on clean EOF before the prefix.
pub fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<serde_json::Value>> {
    let mut len_buf = [0u8; 4];
    match r.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("payload length {len} exceeds max {MAX_PAYLOAD}"),
        ));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    let value = serde_json::from_slice(&payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("invalid JSON: {e}")))?;
    Ok(Some(value))
}

fn error_reply(unique_id: &serde_json::Value, code: i64, message: String) -> serde_json::Value {
    serde_json::json!({
        "pm::unique_id": unique_id,
        "pm::error": { "code": code, "message": message },
    })
}

fn shared_queues() -> &'static std::sync::Mutex<std::collections::HashMap<String, crate::shm_queue::SharedQueue>> {
    static QUEUES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, crate::shm_queue::SharedQueue>>> =
        std::sync::OnceLock::new();
    QUEUES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Handle `<token>::start_queue` / `<token>::delete_memory` control commands by
/// creating or dropping an in-memory named shared queue and returning its
/// `memoryBase` resource name.
fn shared_queue_control(unique_id: &serde_json::Value, command: &str) -> Option<serde_json::Value> {
    let (token, action) = match command.rsplit_once("::") {
        Some((token, action @ ("start_queue" | "delete_memory"))) => (token, action),
        _ => return None,
    };
    if token.is_empty() {
        return None;
    }
    let mut guard = shared_queues().lock().unwrap_or_else(|e| e.into_inner());
    match action {
        "start_queue" => {
            guard
                .entry(token.to_string())
                .or_insert_with(|| crate::shm_queue::SharedQueue::create(token, token, 64));
            let resource = crate::shm_queue::queue_resource_name(token);
            Some(serde_json::json!({
                "pm::unique_id": unique_id,
                "pm::command": command,
                "memoryBase": resource,
                "queue": { "token": token, "capacity": 64 },
            }))
        }
        _ => {
            let removed = guard.remove(token).is_some();
            Some(serde_json::json!({
                "pm::unique_id": unique_id,
                "pm::command": command,
                "deleted": removed,
            }))
        }
    }
}

/// Handle one request value according to the recovered dispatch rules.
pub fn dispatch(request: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    let unique_id = request.get("pm::unique_id").cloned().unwrap_or(Value::Null);
    let command = request
        .get("pm::command")
        .and_then(Value::as_str)
        .unwrap_or("");
    let payload = request.get("pm::request").cloned().unwrap_or(Value::Null);
    if command.is_empty() {
        return error_reply(&unique_id, -3, "No command : ".to_string());
    }
    if let Some(reply) = shared_queue_control(&unique_id, command) {
        return reply;
    }
    if command == "pm::ping" {
        return serde_json::json!({ "pm::unique_id": unique_id });
    }
    let known_control = CONTROL_COMMANDS.contains(&command);
    let known_tsrc = command
        .strip_prefix("pm::tsrc::")
        .map(|m| TSRC_COMMANDS.contains(&m))
        .unwrap_or(false);
    if !known_control && !known_tsrc {
        return error_reply(&unique_id, -2, format!("No handler for cmd '{command}'"));
    }
    let mut reply = match command {
        "pm::alive" => serde_json::json!({ "pm::alive": true, "alive": true }),
        "pm::quit" | "pm::exit" => serde_json::json!({ "pm::exiting": true }),
        "pm::log" => serde_json::json!({ "pm::log": "ok" }),
        "pm::task-load-failure" => serde_json::json!({ "pm::task-load-failure": "ok" }),
        _ => serde_json::json!({ "pm::handled": command, "pm::request": payload }),
    };
    if let Some(obj) = reply.as_object_mut() {
        obj.insert("pm::unique_id".into(), unique_id);
        obj.insert("pm::command".into(), command.into());
    }
    reply
}

/// Accept one connection within `polls * interval_ms` (default 40 x 250 ms).
pub fn wait_for_accept(listener: &TcpListener, polls: u32, interval_ms: u64) -> io::Result<TcpStream> {
    let deadline = std::time::Instant::now() + Duration::from_millis(interval_ms.saturating_mul(polls as u64));
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "No connection received after launch for {} polls : {} ms",
                            polls, interval_ms
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_millis(interval_ms));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Serve requests on one stream until EOF or `pm::quit`/`pm::exit`.
pub fn serve_stream(stream: &mut TcpStream) -> io::Result<()> {
    loop {
        let Some(request) = read_frame(stream)? else { break };
        let quit = request
            .get("pm::command")
            .and_then(|v| v.as_str())
            .map(|c| c == "pm::quit" || c == "pm::exit")
            .unwrap_or(false);
        let reply = dispatch(&request);
        write_frame(stream, &reply)?;
        if quit {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn launch_args_and_command_catalog() {
        assert_eq!(
            launch_args("Src1", 12345, "Source", "guid-1"),
            vec!["-name", "Src1", "-port", "12345", "-task", "Source", "-guid", "guid-1"]
        );
        assert_eq!(TSRC_COMMANDS.len(), 33);
        assert!(TSRC_COMMANDS.contains(&"start_source"));
        assert!(TSRC_COMMANDS.contains(&"set_fixed_latency_seconds"));
        assert_eq!(MAX_PAYLOAD, 524_288);
    }

    #[test]
    fn framing_is_le_length_prefixed_and_rejects_oversize() {
        let value = json!({"pm::unique_id": 1, "pm::command": "pm::ping"});
        let frame = encode_frame(&value).unwrap();
        let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
        assert_eq!(len, frame.len() - 4);
        let mut cursor = std::io::Cursor::new(frame);
        let decoded = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(decoded, value);
        assert!(read_frame(&mut cursor).unwrap().is_none());
        // Oversize payload is refused by the encoder.
        let big = json!({ "x": "a".repeat(MAX_PAYLOAD) });
        assert!(encode_frame(&big).is_err());
        // Oversize length prefix is refused by the decoder.
        let mut bad = std::io::Cursor::new(vec![0xff, 0xff, 0xff, 0xff, b'{', b'}']);
        assert!(read_frame(&mut bad).is_err());
    }

    #[test]
    fn dispatch_matches_control_and_error_semantics() {
        let pong = dispatch(&json!({"pm::unique_id": 7, "pm::command": "pm::ping", "pm::request": true}));
        assert_eq!(pong, json!({"pm::unique_id": 7}));
        let alive = dispatch(&json!({"pm::unique_id": 8, "pm::command": "pm::alive"}));
        assert_eq!(alive["pm::alive"], true);
        assert_eq!(alive["pm::unique_id"], 8);
        assert_eq!(alive["pm::command"], "pm::alive");
        let tsrc = dispatch(&json!({"pm::unique_id": 9, "pm::command": "pm::tsrc::start_source", "pm::request": {"source": 1}}));
        assert_eq!(tsrc["pm::handled"], "pm::tsrc::start_source");
        assert_eq!(tsrc["pm::command"], "pm::tsrc::start_source");
        let empty = dispatch(&json!({"pm::unique_id": 10, "pm::command": ""}));
        assert_eq!(empty["pm::error"]["code"], -3);
        assert_eq!(empty["pm::error"]["message"], "No command : ");
        let unknown = dispatch(&json!({"pm::unique_id": 11, "pm::command": "pm::tsrc::nope"}));
        assert_eq!(unknown["pm::error"]["code"], -2);
        assert_eq!(unknown["pm::error"]["message"], "No handler for cmd 'pm::tsrc::nope'");
        // Shared-memory queue control commands.
        let started = dispatch(&json!({"pm::unique_id": 12, "pm::command": "tokA::start_queue"}));
        assert_eq!(started["memoryBase"], "tokA.net.telestream.pm");
        assert_eq!(started["queue"]["capacity"], 64);
        let deleted = dispatch(&json!({"pm::unique_id": 13, "pm::command": "tokA::delete_memory"}));
        assert_eq!(deleted["deleted"], true);
        let again = dispatch(&json!({"pm::unique_id": 14, "pm::command": "tokA::delete_memory"}));
        assert_eq!(again["deleted"], false);
    }

    #[test]
    fn loopback_server_roundtrip_accept_and_quit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut stream = wait_for_accept(&listener, 40, 20).unwrap();
            stream.set_nonblocking(false).unwrap();
            serve_stream(&mut stream).unwrap();
        });
        let mut client = TcpStream::connect(addr).unwrap();
        write_frame(&mut client, &json!({"pm::unique_id": 1, "pm::command": "pm::ping"})).unwrap();
        let reply = read_frame(&mut client).unwrap().unwrap();
        assert_eq!(reply["pm::unique_id"], 1);
        write_frame(&mut client, &json!({"pm::unique_id": 2, "pm::command": "pm::tsrc::update_production", "pm::request": {}})).unwrap();
        let reply = read_frame(&mut client).unwrap().unwrap();
        assert_eq!(reply["pm::command"], "pm::tsrc::update_production");
        write_frame(&mut client, &json!({"pm::unique_id": 3, "pm::command": "pm::quit"})).unwrap();
        let reply = read_frame(&mut client).unwrap().unwrap();
        assert_eq!(reply["pm::exiting"], true);
        server.join().unwrap();
    }

    #[test]
    fn wait_for_accept_times_out_with_recovered_message() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let err = wait_for_accept(&listener, 2, 5).unwrap_err();
        assert!(err.to_string().contains("No connection received after launch"));
    }
}
