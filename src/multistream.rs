//! Multistream destination controller model.
//!
//! Captures the 22 API JSON keys, the seven endpoint path templates, the four
//! license limits and the per-destination session lifecycle (create session ->
//! connect -> check destinations -> start/reconnect -> delete session). The
//! service base URL is runtime configuration; endpoint paths are relative.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::{json, Value};

pub const API_KEYS: [&str; 22] = [
    "controllerUrl",
    "regionalControllerUrl",
    "maxActiveSessions",
    "maxActiveDestinations",
    "maxInputBitrateKbps",
    "maxSessionDurationMinutes",
    "user/plan",
    "rtmpUrl",
    "rtmpKey",
    "session",
    "info",
    "lastConnectionError",
    "failedDestinations",
    "activeDestinationsIds",
    "destinationId",
    "destinationsList",
    "started",
    "destinations",
    "title",
    "description",
    "region",
    "selected",
];

/// Default local session created on demand when an output destination with
/// `addToMultistream` is registered and no session exists yet.
pub const DEFAULT_MULTISTREAM_SESSION_ID: &str = "openstage-session";
pub const DEFAULT_MULTISTREAM_REGION: &str = "default";
pub const DEFAULT_MULTISTREAM_SESSION_URL: &str = "local://openstage";

pub const LICENSE_LIMITS: [&str; 4] = [
    "max_multistream_duration",
    "max_multistream_kbps",
    "max_multistream_destinations",
    "max_multistream_outputs",
];

/// Relative endpoint path templates.
pub fn endpoint_start(session: &str) -> String {
    format!("session/{session}/start")
}
pub fn endpoint_stop(session: &str) -> String {
    format!("session/{session}/stop")
}
pub fn endpoint_destination(session: &str) -> String {
    format!("session/{session}/destination")
}
pub fn endpoint_destination_id(session: &str, dest: &str) -> String {
    format!("session/{session}/destination/{dest}")
}
pub fn endpoint_selection(session: &str, dest: &str) -> String {
    format!("session/{session}/destination/{dest}/selection")
}
pub fn endpoint_details(title: &str) -> String {
    format!("session/details?title={title}")
}
pub fn endpoint_session(session: &str) -> String {
    format!("session/{session}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamingState {
    Idle,
    Starting,
    Streaming,
    Reconnecting,
    Failed,
    Stopped,
}

impl StreamingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::Streaming => "streaming",
            Self::Reconnecting => "reconnecting",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub destination_id: String,
    pub rtmp_url: String,
    pub rtmp_key: String,
    pub state: StreamingState,
    pub last_connection_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseLimits {
    pub max_active_sessions: u32,
    pub max_active_destinations: u32,
    pub max_input_bitrate_kbps: u32,
    pub max_session_duration_minutes: u32,
    pub max_outputs: u32,
}

impl Default for LicenseLimits {
    fn default() -> Self {
        Self {
            max_active_sessions: 1,
            max_active_destinations: 4,
            max_input_bitrate_kbps: 12_000,
            max_session_duration_minutes: 240,
            max_outputs: 4,
        }
    }
}

/// One request performed by the optional built-in HTTP transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpExchange {
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub ok: bool,
    pub error: Option<String>,
}

/// Parsed HTTP response returned by [`http_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
    pub content_type: Option<String>,
}

fn decode_chunked(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    loop {
        let Some(rel) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Err("multistream transport: malformed chunked body".into());
        };
        let line = String::from_utf8_lossy(&raw[pos..pos + rel]);
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| "multistream transport: bad chunk size".to_string())?;
        pos += rel + 2;
        if size == 0 {
            break;
        }
        if pos + size > raw.len() {
            return Err("multistream transport: truncated chunk".into());
        }
        out.extend_from_slice(&raw[pos..pos + size]);
        pos += size;
        if raw.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        }
    }
    Ok(out)
}

/// Minimal std-only HTTP/1.1 client (`http://` only, `Connection: close`).
/// Supports plain responses and `Transfer-Encoding: chunked` bodies.
pub fn http_request(method: &str, url: &str, body: Option<&str>) -> Result<HttpResponse, String> {
    let method = method.to_ascii_uppercase();
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("multistream transport: unsupported URL '{url}' (only http:// is supported)"))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err("multistream transport: empty host in URL".into());
    }
    let addr_str = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let addr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("multistream transport: resolve {addr_str}: {e}"))?
        .next()
        .ok_or_else(|| format!("multistream transport: no address for {addr_str}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("multistream transport: connect {addr_str}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let payload = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {authority}\r\nAccept: application/json\r\nConnection: close\r\n"
    );
    if !payload.is_empty() || method == "POST" || method == "PUT" {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    req.push_str(payload);
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("multistream transport: write request: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("multistream transport: flush request: {e}"))?;
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .map_err(|e| format!("multistream transport: read response: {e}"))?;
    let split = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "multistream transport: malformed HTTP response".to_string())?;
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "multistream transport: missing HTTP status".to_string())?;
    let mut content_type = None;
    let mut chunked = false;
    for line in head.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-type") {
                content_type = Some(value.trim().to_string());
            } else if name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }
    let raw_body = &buf[split + 4..];
    let decoded = if chunked { decode_chunked(raw_body)? } else { raw_body.to_vec() };
    Ok(HttpResponse { status, body: String::from_utf8_lossy(&decoded).into_owned(), content_type })
}

fn parse_body_json(resp: &HttpResponse) -> Value {
    serde_json::from_str(&resp.body).unwrap_or_else(|_| json!({ "raw": resp.body }))
}

#[derive(Debug, Clone, Default)]
pub struct MultistreamController {
    pub session_id: Option<String>,
    pub region: String,
    pub session_url: String,
    pub started: bool,
    pub destinations: BTreeMap<String, Destination>,
    pub limits: LicenseLimits,
    pub logs: Vec<String>,
    pub failed_destinations: Vec<String>,
    /// Optional remote controller base URL (`http://host:port`). `None` keeps
    /// every operation local/offline.
    pub base_url: Option<String>,
    /// Recent transport exchanges (capped at 40 entries).
    pub transport_log: Vec<HttpExchange>,
}

impl MultistreamController {
    pub fn new(limits: LicenseLimits) -> Self {
        Self { limits, ..Self::default() }
    }

    fn log(&mut self, line: String) {
        self.logs.push(line);
    }

    /// Create and connect a new session.
    pub fn create_session(&mut self, session_id: &str, region: &str, url: &str) -> Result<(), String> {
        if self.limits.max_active_sessions == 0 {
            return Err("#multistream: Getting license constraints failed.".into());
        }
        self.log(format!("#multistream {session_id} : Creating Session"));
        self.log(format!("Created Session Region={region} Url={url}"));
        self.log(format!("Connecting to Session Region={region} Url={url}"));
        self.session_id = Some(session_id.to_string());
        self.region = region.to_string();
        self.session_url = url.to_string();
        self.started = false;
        self.destinations.clear();
        self.failed_destinations.clear();
        Ok(())
    }

    /// Add (or update in place) a destination, enforcing the destination/output
    /// limit only for new ids.
    pub fn add_destination(&mut self, id: &str, rtmp_url: &str, rtmp_key: &str) -> Result<(), String> {
        if !self.destinations.contains_key(id)
            && (self.destinations.len() as u32 >= self.limits.max_active_destinations
                || self.destinations.len() as u32 >= self.limits.max_outputs)
        {
            self.log(format!("p_multistream_cannot_enable_destination {id}"));
            return Err("max_multistream_destinations reached".into());
        }
        self.destinations.insert(
            id.to_string(),
            Destination {
                destination_id: id.to_string(),
                rtmp_url: rtmp_url.to_string(),
                rtmp_key: rtmp_key.to_string(),
                state: StreamingState::Idle,
                last_connection_error: None,
            },
        );
        Ok(())
    }

    /// Remove a destination from the local controller state (idempotent).
    pub fn remove_destination(&mut self, id: &str) -> bool {
        let removed = self.destinations.remove(id).is_some();
        self.failed_destinations.retain(|d| d != id);
        if removed {
            self.log(format!("Removed destination {id}"));
        }
        removed
    }

    /// Start the session: requires at least one destination and a started session.
    pub fn start(&mut self) -> Result<(), String> {
        let Some(session) = self.session_id.clone() else {
            return Err("p_multistream_parent_not_started".into());
        };
        if self.destinations.is_empty() {
            self.log("No destinations on server, recreating session".into());
            return Err("No active destinations, recreating session.".into());
        }
        self.started = true;
        let mut lines = Vec::new();
        for dest in self.destinations.values_mut() {
            dest.state = StreamingState::Starting;
            lines.push(format!(
                "session not found {session}. Starting Destination {}",
                dest.destination_id
            ));
        }
        for dest in self.destinations.values_mut() {
            dest.state = StreamingState::Streaming;
        }
        self.logs.extend(lines);
        Ok(())
    }

    /// Periodic destination check: reconnect streaming destinations, retry failed
    /// ones, and log failures with the recovered format.
    pub fn check_destinations(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        let mut lines = Vec::new();
        let mut failed = Vec::new();
        if !self.started {
            self.log("Checking state of destinations".into());
            return events;
        }
        for dest in self.destinations.values_mut() {
            match dest.state {
                StreamingState::Streaming => {
                    lines.push(format!(
                        "Destination {} [{}] is streaming : reconnecting",
                        dest.destination_id, dest.rtmp_url
                    ));
                    dest.state = StreamingState::Reconnecting;
                    events.push(format!("reconnected {} {}", dest.destination_id, dest.rtmp_url));
                    dest.state = StreamingState::Streaming;
                }
                StreamingState::Failed => {
                    let err = dest.last_connection_error.clone().unwrap_or_default();
                    lines.push(format!(
                        "#multistream destination {} [{}] : failed : error: {} ",
                        dest.destination_id, dest.rtmp_url, err
                    ));
                    failed.push(dest.destination_id.clone());
                }
                _ => {}
            }
        }
        self.logs.extend(lines);
        for id in failed {
            if !self.failed_destinations.contains(&id) {
                self.failed_destinations.push(id);
            }
        }
        events
    }

    /// Mark a destination failed (used by the connection callback).
    pub fn destination_failed(&mut self, id: &str, error: &str) {
        if let Some(dest) = self.destinations.get_mut(id) {
            dest.state = StreamingState::Failed;
            dest.last_connection_error = Some(error.to_string());
        }
        if !self.failed_destinations.iter().any(|d| d == id) {
            self.failed_destinations.push(id.to_string());
        }
        self.log(format!(
            "#multistream destination {} : failed : error: {} ",
            id, error
        ));
    }

    /// Stop and delete the session.
    pub fn delete_session(&mut self) {
        if self.session_id.is_some() {
            self.log("Deleting session".into());
            self.log("Deleted session".into());
        }
        self.started = false;
        for dest in self.destinations.values_mut() {
            dest.state = StreamingState::Stopped;
        }
        self.session_id = None;
    }

    /// Stop an active session without deleting it (local state machine).
    pub fn stop(&mut self) -> Result<(), String> {
        if self.session_id.is_none() {
            return Err("p_multistream_parent_not_started".into());
        }
        self.started = false;
        for dest in self.destinations.values_mut() {
            dest.state = StreamingState::Stopped;
        }
        self.log("Stopped session".into());
        Ok(())
    }

    /// Configure (or clear) the remote controller base URL. Only `http://` is
    /// supported by the built-in std transport; an empty value returns to
    /// offline mode.
    pub fn set_base_url(&mut self, base: Option<&str>) -> Result<(), String> {
        match base.map(str::trim).filter(|s| !s.is_empty()) {
            None => {
                self.base_url = None;
                self.log("Transport base URL cleared (offline mode)".into());
                Ok(())
            }
            Some(b) => {
                // Bare `host:port` values are accepted and given the default
                // `http://` scheme; any other explicit scheme is rejected.
                let normalized = if b.contains("://") { b.to_string() } else { format!("http://{b}") };
                let rest = normalized
                    .strip_prefix("http://")
                    .ok_or("base_url must start with http:// and include a host")?;
                if rest.is_empty() || rest.starts_with('/') {
                    return Err("base_url must include a host".into());
                }
                let trimmed = normalized.trim_end_matches('/').to_string();
                self.base_url = Some(trimmed.clone());
                self.log(format!("Transport base URL set: {trimmed}"));
                Ok(())
            }
        }
    }

    fn record_exchange(&mut self, ex: HttpExchange) {
        if self.transport_log.len() >= 40 {
            self.transport_log.remove(0);
        }
        self.transport_log.push(ex);
    }

    fn transport_call(&mut self, method: &str, endpoint: &str, body: Option<Value>) -> Result<HttpResponse, String> {
        let base = self
            .base_url
            .clone()
            .ok_or_else(|| "multistream transport: base URL not configured".to_string())?;
        let url = format!("{}/{}", base.trim_end_matches('/'), endpoint.trim_start_matches('/'));
        let payload = body.map(|b| b.to_string());
        let result = http_request(method, &url, payload.as_deref());
        match &result {
            Ok(resp) => {
                if (200..300).contains(&resp.status) {
                    self.record_exchange(HttpExchange {
                        method: method.to_string(),
                        url: url.clone(),
                        status: Some(resp.status),
                        ok: true,
                        error: None,
                    });
                } else {
                    let msg = format!(
                        "multistream transport: {method} {url} returned HTTP {}: {}",
                        resp.status,
                        resp.body.trim()
                    );
                    self.record_exchange(HttpExchange {
                        method: method.to_string(),
                        url: url.clone(),
                        status: Some(resp.status),
                        ok: false,
                        error: Some(msg.clone()),
                    });
                    self.log(msg.clone());
                    return Err(msg);
                }
            }
            Err(e) => {
                self.record_exchange(HttpExchange {
                    method: method.to_string(),
                    url: url.clone(),
                    status: None,
                    ok: false,
                    error: Some(e.clone()),
                });
                self.log(e.clone());
                return Err(e.clone());
            }
        }
        result
    }

    /// Create a session: performs `PUT {base}/session/{id}` when a base URL is
    /// configured, otherwise runs the local state machine only.
    pub fn remote_create_session(&mut self, session_id: &str, region: &str, url: &str) -> Result<Value, String> {
        if self.base_url.is_none() {
            self.create_session(session_id, region, url)?;
            return Ok(json!({ "transport": "offline", "status": null }));
        }
        if self.limits.max_active_sessions == 0 {
            return Err("#multistream: Getting license constraints failed.".into());
        }
        let resp = self.transport_call(
            "PUT",
            &endpoint_session(session_id),
            Some(json!({ "sessionId": session_id, "region": region, "url": url })),
        )?;
        self.create_session(session_id, region, url)?;
        Ok(json!({ "transport": "http", "status": resp.status, "response": parse_body_json(&resp) }))
    }

    /// Add a destination: performs `POST {base}/session/{sid}/destination`.
    pub fn remote_add_destination(&mut self, id: &str, rtmp_url: &str, rtmp_key: &str) -> Result<Value, String> {
        if self.base_url.is_none() {
            self.add_destination(id, rtmp_url, rtmp_key)?;
            return Ok(json!({ "transport": "offline", "status": null }));
        }
        let Some(session) = self.session_id.clone() else {
            return Err("p_multistream_parent_not_started".into());
        };
        if !self.destinations.contains_key(id)
            && (self.destinations.len() as u32 >= self.limits.max_active_destinations
                || self.destinations.len() as u32 >= self.limits.max_outputs)
        {
            self.log(format!("p_multistream_cannot_enable_destination {id}"));
            return Err("max_multistream_destinations reached".into());
        }
        let resp = self.transport_call(
            "POST",
            &endpoint_destination(&session),
            Some(json!({ "destinationId": id, "rtmpUrl": rtmp_url, "rtmpKey": rtmp_key })),
        )?;
        self.add_destination(id, rtmp_url, rtmp_key)?;
        Ok(json!({ "transport": "http", "status": resp.status, "response": parse_body_json(&resp) }))
    }

    /// Remove a destination: performs
    /// `DELETE {base}/session/{sid}/destination/{id}` when a base URL and a
    /// session are configured, otherwise removes locally. The local entry is
    /// only removed after a successful remote call.
    pub fn remote_remove_destination(&mut self, id: &str) -> Result<Value, String> {
        if self.base_url.is_none() || self.session_id.is_none() {
            let removed = self.remove_destination(id);
            return Ok(json!({ "transport": "offline", "status": null, "removed": removed }));
        }
        let session = self.session_id.clone().unwrap_or_default();
        let resp = self.transport_call(
            "DELETE",
            &endpoint_destination_id(&session, id),
            None,
        )?;
        let removed = self.remove_destination(id);
        Ok(json!({
            "transport": "http",
            "status": resp.status,
            "response": parse_body_json(&resp),
            "removed": removed,
        }))
    }

    /// Start the session: performs `POST {base}/session/{sid}/start`.
    pub fn remote_start(&mut self) -> Result<Value, String> {
        if self.base_url.is_none() {
            self.start()?;
            return Ok(json!({ "transport": "offline", "status": null }));
        }
        let Some(session) = self.session_id.clone() else {
            return Err("p_multistream_parent_not_started".into());
        };
        if self.destinations.is_empty() {
            self.log("No destinations on server, recreating session".into());
            return Err("No active destinations, recreating session.".into());
        }
        let resp = self.transport_call("POST", &endpoint_start(&session), Some(json!({})))?;
        self.start()?;
        Ok(json!({ "transport": "http", "status": resp.status, "response": parse_body_json(&resp) }))
    }

    /// Stop the session: performs `POST {base}/session/{sid}/stop`.
    pub fn remote_stop(&mut self) -> Result<Value, String> {
        if self.base_url.is_none() {
            self.stop()?;
            return Ok(json!({ "transport": "offline", "status": null }));
        }
        let Some(session) = self.session_id.clone() else {
            return Err("p_multistream_parent_not_started".into());
        };
        let resp = self.transport_call("POST", &endpoint_stop(&session), Some(json!({})))?;
        self.stop()?;
        Ok(json!({ "transport": "http", "status": resp.status, "response": parse_body_json(&resp) }))
    }

    /// Delete the session: performs `DELETE {base}/session/{sid}`.
    pub fn remote_delete_session(&mut self) -> Result<Value, String> {
        if self.base_url.is_none() {
            self.delete_session();
            return Ok(json!({ "transport": "offline", "status": null }));
        }
        let Some(session) = self.session_id.clone() else {
            self.delete_session();
            return Ok(json!({ "transport": "offline", "status": null }));
        };
        let resp = self.transport_call("DELETE", &endpoint_session(&session), None)?;
        self.delete_session();
        Ok(json!({ "transport": "http", "status": resp.status, "response": parse_body_json(&resp) }))
    }

    /// Serializable controller snapshot (used for optional JSON persistence).
    pub fn to_persist_json(&self) -> Value {
        let destinations: Vec<Value> = self
            .destinations
            .values()
            .map(|d| {
                json!({
                    "destinationId": d.destination_id,
                    "rtmpUrl": d.rtmp_url,
                    "rtmpKey": d.rtmp_key,
                    "state": d.state.as_str(),
                    "lastConnectionError": d.last_connection_error,
                })
            })
            .collect();
        json!({
            "version": 1,
            "baseUrl": self.base_url,
            "session": self.session_id,
            "region": self.region,
            "sessionUrl": self.session_url,
            "started": self.started,
            "limits": {
                "maxActiveSessions": self.limits.max_active_sessions,
                "maxActiveDestinations": self.limits.max_active_destinations,
                "maxInputBitrateKbps": self.limits.max_input_bitrate_kbps,
                "maxSessionDurationMinutes": self.limits.max_session_duration_minutes,
                "maxOutputs": self.limits.max_outputs,
            },
            "destinations": destinations,
            "failedDestinations": self.failed_destinations,
            "logs": self.logs,
        })
    }

    /// Restore a controller snapshot; missing/invalid members fall back to defaults.
    pub fn from_persist_json(v: &Value) -> Self {
        let mut c = Self::default();
        c.limits = LicenseLimits::default();
        if let Some(base) = v.get("baseUrl").and_then(Value::as_str) {
            let _ = c.set_base_url(Some(base));
        }
        c.session_id = v.get("session").and_then(Value::as_str).map(str::to_string);
        c.region = v.get("region").and_then(Value::as_str).unwrap_or("").to_string();
        c.session_url = v.get("sessionUrl").and_then(Value::as_str).unwrap_or("").to_string();
        c.started = v.get("started").and_then(Value::as_bool).unwrap_or(false);
        if let Some(l) = v.get("limits").and_then(Value::as_object) {
            if let Some(n) = l.get("maxActiveSessions").and_then(Value::as_u64) { c.limits.max_active_sessions = n as u32; }
            if let Some(n) = l.get("maxActiveDestinations").and_then(Value::as_u64) { c.limits.max_active_destinations = n as u32; }
            if let Some(n) = l.get("maxInputBitrateKbps").and_then(Value::as_u64) { c.limits.max_input_bitrate_kbps = n as u32; }
            if let Some(n) = l.get("maxSessionDurationMinutes").and_then(Value::as_u64) { c.limits.max_session_duration_minutes = n as u32; }
            if let Some(n) = l.get("maxOutputs").and_then(Value::as_u64) { c.limits.max_outputs = n as u32; }
        }
        if let Some(list) = v.get("destinations").and_then(Value::as_array) {
            for d in list {
                let Some(id) = d.get("destinationId").and_then(Value::as_str) else { continue };
                let state = match d.get("state").and_then(Value::as_str).unwrap_or("idle") {
                    "starting" => StreamingState::Starting,
                    "streaming" => StreamingState::Streaming,
                    "reconnecting" => StreamingState::Reconnecting,
                    "failed" => StreamingState::Failed,
                    "stopped" => StreamingState::Stopped,
                    _ => StreamingState::Idle,
                };
                c.destinations.insert(
                    id.to_string(),
                    Destination {
                        destination_id: id.to_string(),
                        rtmp_url: d.get("rtmpUrl").and_then(Value::as_str).unwrap_or("").to_string(),
                        rtmp_key: d.get("rtmpKey").and_then(Value::as_str).unwrap_or("").to_string(),
                        state,
                        last_connection_error: d.get("lastConnectionError").and_then(Value::as_str).map(str::to_string),
                    },
                );
            }
        }
        if let Some(list) = v.get("failedDestinations").and_then(Value::as_array) {
            c.failed_destinations = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
        }
        if let Some(list) = v.get("logs").and_then(Value::as_array) {
            c.logs = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
        }
        c
    }

    pub fn active_destination_ids(&self) -> Vec<String> {
        self.destinations
            .values()
            .filter(|d| matches!(d.state, StreamingState::Streaming | StreamingState::Starting | StreamingState::Reconnecting))
            .map(|d| d.destination_id.clone())
            .collect()
    }

    pub fn to_json(&self) -> Value {
        let destinations: Vec<Value> = self
            .destinations
            .values()
            .map(|d| {
                json!({
                    "destinationId": d.destination_id,
                    "rtmpUrl": d.rtmp_url,
                    "rtmpKey": d.rtmp_key,
                    "state": d.state.as_str(),
                    "lastConnectionError": d.last_connection_error,
                })
            })
            .collect();
        json!({
            "session": self.session_id,
            "region": self.region,
            "sessionUrl": self.session_url,
            "started": self.started,
            "maxActiveSessions": self.limits.max_active_sessions,
            "maxActiveDestinations": self.limits.max_active_destinations,
            "maxInputBitrateKbps": self.limits.max_input_bitrate_kbps,
            "maxSessionDurationMinutes": self.limits.max_session_duration_minutes,
            "destinationsList": destinations,
            "activeDestinationsIds": self.active_destination_ids(),
            "failedDestinations": self.failed_destinations,
            "logs": self.logs,
            "baseUrl": self.base_url,
            "transport": if self.base_url.is_some() { "http" } else { "offline" },
            "transportLog": self.transport_log.iter().map(|e| json!({
                "method": e.method,
                "url": e.url,
                "status": e.status,
                "ok": e.ok,
                "error": e.error,
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_templates_and_limits() {
        assert_eq!(API_KEYS.len(), 22);
        assert!(API_KEYS.contains(&"user/plan"));
        assert!(API_KEYS.contains(&"failedDestinations"));
        assert_eq!(LICENSE_LIMITS.len(), 4);
        assert_eq!(endpoint_start("abc"), "session/abc/start");
        assert_eq!(endpoint_stop("abc"), "session/abc/stop");
        assert_eq!(endpoint_destination("abc"), "session/abc/destination");
        assert_eq!(endpoint_destination_id("abc", "d1"), "session/abc/destination/d1");
        assert_eq!(endpoint_selection("abc", "d1"), "session/abc/destination/d1/selection");
        assert_eq!(endpoint_details("My Show"), "session/details?title=My Show");
        assert_eq!(endpoint_session("abc"), "session/abc");
    }

    #[test]
    fn lifecycle_create_add_start_check_delete() {
        let mut c = MultistreamController::new(LicenseLimits { max_active_destinations: 2, ..Default::default() });
        assert!(c.start().is_err());
        c.create_session("s1", "us-west", "https://example.invalid/session/s1").unwrap();
        assert!(c.start().is_err()); // no destinations
        c.add_destination("d1", "rtmp://a/live", "k1").unwrap();
        c.add_destination("d2", "rtmp://b/live", "k2").unwrap();
        assert!(c.add_destination("d3", "rtmp://c/live", "k3").is_err());
        assert!(c.logs.iter().any(|l| l.contains("p_multistream_cannot_enable_destination d3")));
        c.start().unwrap();
        assert!(c.started);
        assert_eq!(c.active_destination_ids(), vec!["d1", "d2"]);
        let events = c.check_destinations();
        assert_eq!(events.len(), 2);
        c.destination_failed("d2", "timeout");
        assert_eq!(c.failed_destinations, vec!["d2"]);
        assert_eq!(c.to_json()["destinationsList"][1]["state"], "failed");
        c.delete_session();
        assert!(!c.started);
        assert!(c.session_id.is_none());
        assert!(c.logs.contains(&"Deleted session".to_string()));
    }

    /// Local loopback mock HTTP server answering one request per `(status, body)`.
    fn mock_server(responses: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<(String, String, String)>>) {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut head_end = None;
                let mut content_len = 0usize;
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
    fn http_transport_drives_session_lifecycle_against_mock_server() {
        let (base, handle) = mock_server(vec![
            (200, r#"{"ok":true,"sessionId":"s1"}"#),
            (200, r#"{"ok":true,"destinationId":"d1"}"#),
            (200, r#"{"ok":true,"started":true}"#),
            (200, r#"{"ok":true,"stopped":true}"#),
            (200, r#"{"ok":true,"deleted":true}"#),
        ]);
        let mut c = MultistreamController::new(LicenseLimits::default());
        c.set_base_url(Some(&base)).unwrap();
        assert_eq!(c.base_url.as_deref(), Some(base.as_str()));
        let r = c.remote_create_session("s1", "us-west", "session-url").unwrap();
        assert_eq!(r["transport"], "http");
        assert_eq!(r["status"], 200);
        assert_eq!(r["response"]["sessionId"], "s1");
        let r = c.remote_add_destination("d1", "rtmp://a/live", "k1").unwrap();
        assert_eq!(r["transport"], "http");
        let r = c.remote_start().unwrap();
        assert_eq!(r["transport"], "http");
        assert!(c.started);
        assert_eq!(c.active_destination_ids(), vec!["d1"]);
        let r = c.remote_stop().unwrap();
        assert_eq!(r["transport"], "http");
        assert!(!c.started);
        assert_eq!(c.destinations["d1"].state, StreamingState::Stopped);
        let r = c.remote_delete_session().unwrap();
        assert_eq!(r["transport"], "http");
        assert!(c.session_id.is_none());
        let seen = handle.join().unwrap();
        assert_eq!(seen.len(), 5);
        assert_eq!(seen[0].0, "PUT");
        assert_eq!(seen[0].1, "/session/s1");
        let put_body: Value = serde_json::from_str(&seen[0].2).unwrap();
        assert_eq!(put_body["sessionId"], "s1");
        assert_eq!(put_body["region"], "us-west");
        assert_eq!(seen[1].0, "POST");
        assert_eq!(seen[1].1, "/session/s1/destination");
        let dest_body: Value = serde_json::from_str(&seen[1].2).unwrap();
        assert_eq!(dest_body["destinationId"], "d1");
        assert_eq!(dest_body["rtmpUrl"], "rtmp://a/live");
        assert_eq!(seen[2].0, "POST");
        assert_eq!(seen[2].1, "/session/s1/start");
        assert_eq!(seen[3].0, "POST");
        assert_eq!(seen[3].1, "/session/s1/stop");
        assert_eq!(seen[4].0, "DELETE");
        assert_eq!(seen[4].1, "/session/s1");
        assert_eq!(c.transport_log.len(), 5);
        assert!(c.transport_log.iter().all(|e| e.ok && e.status == Some(200)));
        assert_eq!(c.to_json()["transport"], "http");
        assert_eq!(c.to_json()["transportLog"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn offline_mode_and_transport_errors_keep_state_machine_consistent() {
        // No base URL: every operation stays local and reports offline transport.
        let mut c = MultistreamController::new(LicenseLimits::default());
        let r = c.remote_create_session("s1", "eu", "url").unwrap();
        assert_eq!(r["transport"], "offline");
        c.remote_add_destination("d1", "rtmp://a/live", "k").unwrap();
        c.remote_start().unwrap();
        assert!(c.started);
        c.remote_stop().unwrap();
        assert!(!c.started);
        assert_eq!(c.to_json()["transport"], "offline");

        // Rejects non-http base URLs.
        assert!(c.set_base_url(Some("https://example.invalid")).is_err());
        assert!(c.set_base_url(Some("http://")).is_err());
        assert!(c.base_url.is_none());

        // Server error (HTTP 500): transport returns an error, local state unchanged.
        let (base, handle) = mock_server(vec![(500, r#"{"error":"boom"}"#)]);
        c.set_base_url(Some(&base)).unwrap();
        let err = c.remote_create_session("s2", "eu", "url").unwrap_err();
        assert!(err.contains("multistream transport:") && err.contains("HTTP 500"), "{err}");
        assert_eq!(c.session_id.as_deref(), Some("s1"));
        assert!(c.transport_log.last().map(|e| !e.ok && e.status == Some(500)).unwrap_or(false));
        handle.join().unwrap();

        // Unreachable controller: clean transport error, state unchanged.
        c.set_base_url(Some("http://127.0.0.1:1")).unwrap();
        let err = c.remote_create_session("s3", "eu", "url").unwrap_err();
        assert!(err.starts_with("multistream transport:"), "{err}");
        assert_eq!(c.session_id.as_deref(), Some("s1"));
    }

    #[test]
    fn persistence_snapshot_roundtrip() {
        let mut c = MultistreamController::new(LicenseLimits { max_active_destinations: 3, max_outputs: 5, ..Default::default() });
        c.set_base_url(Some("http://127.0.0.1:9999")).unwrap();
        c.create_session("persist-1", "ap", "https://example.invalid/p").unwrap();
        c.add_destination("d1", "rtmp://a/live", "secret").unwrap();
        c.start().unwrap();
        c.destination_failed("d1", "timeout");
        let snap = c.to_persist_json();
        let restored = MultistreamController::from_persist_json(&snap);
        assert_eq!(restored.base_url.as_deref(), Some("http://127.0.0.1:9999"));
        assert_eq!(restored.session_id.as_deref(), Some("persist-1"));
        assert_eq!(restored.region, "ap");
        assert_eq!(restored.destinations["d1"].state, StreamingState::Failed);
        assert_eq!(restored.destinations["d1"].last_connection_error.as_deref(), Some("timeout"));
        assert_eq!(restored.failed_destinations, vec!["d1"]);
        assert_eq!(restored.limits.max_active_destinations, 3);
        assert_eq!(restored.limits.max_outputs, 5);
        // Malformed snapshot falls back to defaults without panicking.
        let empty = MultistreamController::from_persist_json(&json!({}));
        assert!(empty.session_id.is_none());
        assert!(empty.base_url.is_none());
    }

    #[test]
    fn upsert_destination_updates_in_place_and_remove_cleans_failed() {
        let mut c = MultistreamController::new(LicenseLimits { max_active_destinations: 1, max_outputs: 1, ..Default::default() });
        c.create_session("s", "default", "local://session").unwrap();
        c.add_destination("d1", "rtmp://a/live", "k1").unwrap();
        assert_eq!(c.destinations.len(), 1);
        // Same id updates fields even at the limit (no limit error).
        c.add_destination("d1", "rtmp://b/live", "k2").unwrap();
        assert_eq!(c.destinations.len(), 1);
        assert_eq!(c.destinations["d1"].rtmp_url, "rtmp://b/live");
        assert_eq!(c.destinations["d1"].rtmp_key, "k2");
        // New id still respects the limit.
        assert!(c.add_destination("d2", "rtmp://c/live", "k3").is_err());
        // Remote offline path also upserts existing ids.
        let r = c.remote_add_destination("d1", "rtmp://c/live", "k3").unwrap();
        assert_eq!(r["transport"], "offline");
        assert_eq!(c.destinations["d1"].rtmp_url, "rtmp://c/live");
        c.destination_failed("d1", "timeout");
        assert!(c.remove_destination("d1"));
        assert!(c.destinations.is_empty());
        assert!(c.failed_destinations.is_empty());
        assert!(!c.remove_destination("d1"));
    }
}
