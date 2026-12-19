//! Loopback-only HTTP server (std-only TCP) for the state feed, action
//! endpoints and the embedded OpenStage Web GUI.
//!
//! Serves on `127.0.0.1:<port>`:
//! - `GET /` (and `/index.html`) -> embedded `ui/index.html`
//! - `GET /ui/app.js`, `GET /ui/style.css` -> embedded Web GUI assets
//! - `GET /api/v1/state/{latency,streaming,speedtest,outputs}`, `GET /api/v1/stats.json`
//! - `POST /api/v1/actions/{open,switch,auto-live,transition-speed,output}`
//!
//! The shared [`ServerState`] lives behind a `Mutex` and each connection is
//! handled on its own short-lived thread, so concurrent GUI polling and
//! action requests are serialised safely. The server keeps a fresh [`App`]
//! with one default [`Document`] titled `"OpenStage"` and a
//! [`LatencyGovernor`] configured from `settings.fixed_latency_ms`.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::actions;
use crate::automation::App;
use crate::document::Document;
use crate::http;
use crate::latency::LatencyGovernor;
use crate::settings::Settings;
use crate::ui;

/// Default app title used by the state server's single document.
pub const DEFAULT_DOCUMENT_TITLE: &str = "OpenStage";
/// Maximum bytes read for a request head (request line + headers).
const MAX_REQUEST_HEAD: usize = 16 * 1024;
/// Maximum request body accepted for POST actions.
const MAX_REQUEST_BODY: usize = 64 * 1024;
/// Socket read/write timeout for a single connection.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(3);

/// Per-server session parameters exposed by the state routes.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    /// Session identifier echoed as `sessionId`.
    pub session_id: String,
    /// Session key echoed as `sessionKey`.
    pub session_key: String,
    /// Whether the streaming state is reported active.
    pub streaming: bool,
    /// Locally configured relay endpoint for `/api/v1/state/speedtest`
    /// (`None` reports `"unconfigured"`).
    pub relay_endpoint: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            session_id: "openstage-local".to_string(),
            session_key: String::new(),
            streaming: false,
            relay_endpoint: None,
        }
    }
}

/// Build the fresh [`App`] served by the state server: one default document
/// titled [`DEFAULT_DOCUMENT_TITLE`].
pub fn default_app() -> App {
    let mut app = App::new();
    app.open_document(DEFAULT_DOCUMENT_TITLE, Document::new());
    app
}

/// Routing state: document model + latency governor + session parameters.
/// `qpcTimestamp` is a monotonic nanosecond counter since the state was created
/// (the platform QPC clock normalised to nanoseconds, as in the verified handlers).
pub struct ServerState {
    pub app: App,
    pub governor: LatencyGovernor,
    pub config: ServerConfig,
    /// Source/task worker lifecycle state (`GET /api/v1/state/tasks`, `POST /api/v1/actions/task`).
    pub tasks: crate::tasks::TaskManager,
    started: Instant,
    /// `settings.auto_live_on_by_default`, applied when `open` loads a document.
    auto_live_on_open: bool,
}

impl ServerState {
    pub fn new(settings: &Settings, config: ServerConfig) -> Self {
        Self {
            app: default_app(),
            governor: LatencyGovernor::new(settings.fixed_latency_ms),
            config,
            tasks: crate::tasks::TaskManager::new(5_000),
            started: Instant::now(),
            auto_live_on_open: settings.auto_live_on_by_default,
        }
    }

    /// Combine the HTTP method/path with the state and delegate to [`http::route`].
    /// Read-only view of the JSON state routes (kept for callers that hold `&ServerState`).
    pub fn handle(&self, method: &str, path: &str) -> (u16, Value) {
        let clean = path.split('?').next().unwrap_or(path);
        if clean == "/api/v1/state/tasks" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.tasks.to_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        let ns = self.started.elapsed().as_nanos();
        let qpc = ns.min(u64::MAX as u128) as u64;
        http::route(
            &self.app,
            &self.governor,
            method,
            path,
            &self.config.session_id,
            &self.config.session_key,
            qpc,
            self.config.streaming,
            self.config.relay_endpoint.as_deref(),
        )
    }

    /// Server clock in whole milliseconds since this state was created.
    /// Used as the default `time_ms` for recording toggles.
    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    /// Route a `POST /api/v1/actions/*` request (body already read).
    /// Returns `(status, json_body)`. Non-action paths return `405` when they
    /// look like action paths, `404` otherwise.
    pub fn handle_post(&mut self, path: &str, body: &[u8]) -> (u16, Value) {
        let clean = path.split('?').next().unwrap_or(path);
        if !actions::is_action_path(clean) {
            return (404, json!({ "error": "not found" }));
        }
        let now_ms = self.now_ms();
        actions::route(&mut self.app, clean, body, now_ms, self.auto_live_on_open)
    }

    /// Full request dispatch used by the TCP server: embedded GUI assets on
    /// GET, state JSON routes, and POST action endpoints.
    /// `POST /api/v1/actions/task` — mutate the task worker model (own schema).
    fn handle_task_action(&mut self, body: &[u8]) -> (u16, Value) {
        let v: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => return (400, json!({ "error": format!("invalid JSON: {e}") })),
        };
        let action = v.get("action").and_then(Value::as_str).unwrap_or("");
        let name = v.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let now = self.now_ms();
        let res: Result<Value, String> = match action {
            "list" => Ok(self.tasks.to_json()),
            "add" => {
                if name.is_empty() {
                    Err("name is required".into())
                } else {
                    let max = v.get("max_restarts").and_then(Value::as_u64).unwrap_or(2) as u32;
                    let queue = v
                        .get("queue")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("::{name}_queue"));
                    if self.tasks.add_task(crate::tasks::TaskSpec { name: name.clone(), queue, max_restarts: max }) {
                        Ok(json!({ "worker": self.tasks.worker(&name).map(|w| w.to_json()) }))
                    } else {
                        Err("duplicate or invalid task".into())
                    }
                }
            }
            "start" | "stop" | "heartbeat" | "crash" => {
                if name.is_empty() {
                    Err("name is required".into())
                } else {
                    let r = match action {
                        "start" => {
                            let pid = v.get("pid").and_then(Value::as_u64).unwrap_or(1) as u32;
                            self.tasks.start(&name, pid, now)
                        }
                        "stop" => self.tasks.stop(&name),
                        "heartbeat" => self.tasks.heartbeat(&name, now),
                        _ => self.tasks.on_crash(&name, now).map(|_| ()),
                    };
                    match r {
                        Ok(()) => Ok(json!({
                            "worker": self.tasks.worker(&name).map(|w| w.to_json()),
                        })),
                        Err(e) => Err(e),
                    }
                }
            }
            "check-timeouts" => Ok(json!({
                "affected": self.tasks.check_timeouts(now),
                "tasks": self.tasks.to_json(),
            })),
            _ => Err(format!("unknown task action '{action}'")),
        };
        match res {
            Ok(v) => (200, v),
            Err(e) => (400, json!({ "error": e })),
        }
    }

    pub fn handle_request(&mut self, method: &str, target: &str, body: &[u8]) -> ServerResponse {
        let clean = target.split('?').next().unwrap_or(target);
        let method = method.to_ascii_uppercase();
        match method.as_str() {
            "GET" => {
                if clean == "/api/v1/actions/task" {
                    return ServerResponse::json(
                        405,
                        &json!({ "error": "method not allowed" }),
                        Some("POST"),
                    );
                }
                if actions::is_action_path(clean) {
                    return ServerResponse::json(
                        405,
                        &json!({ "error": "method not allowed" }),
                        Some("POST"),
                    );
                }
                if let Some(asset) = ui::asset(clean) {
                    return ServerResponse::new(200, asset.content_type, asset.body.into_bytes(), None);
                }
                let (status, value) = self.handle("GET", target);
                ServerResponse::json(status, &value, None)
            }
            "POST" => {
                if clean == "/api/v1/actions/task" {
                    let (status, value) = self.handle_task_action(body);
                    return ServerResponse::json(status, &value, None);
                }
                if actions::is_action_path(clean) {
                    let (status, value) = self.handle_post(target, body);
                    return ServerResponse::json(status, &value, None);
                }
                // POST on state routes keeps the historical 405 + `Allow: GET`.
                let (status, value) = self.handle("POST", target);
                let allow = if status == 405 { Some("GET") } else { None };
                ServerResponse::json(status, &value, allow)
            }
            other => {
                let (status, value) = self.handle(other, target);
                let allow = if status == 405 { Some("GET") } else { None };
                ServerResponse::json(status, &value, allow)
            }
        }
    }
}

/// One HTTP response produced by [`ServerState::handle_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Value of the `Allow` header (only written for `405`).
    pub allow: Option<&'static str>,
}

impl ServerResponse {
    pub fn new(status: u16, content_type: &'static str, body: Vec<u8>, allow: Option<&'static str>) -> Self {
        Self { status, content_type, body, allow }
    }

    fn json(status: u16, value: &Value, allow: Option<&'static str>) -> Self {
        let payload = serde_json::to_string(value)
            .unwrap_or_else(|_| "{\"error\":\"serialisation\"}".to_string());
        Self::new(status, "application/json", payload.into_bytes(), allow)
    }

    /// Body interpreted as UTF-8 text (lossy).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Running loopback HTTP server. Stops its accept loop and joins the thread on
/// [`HttpServer::stop`] or drop.
pub struct HttpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl HttpServer {
    /// Bind `addr` (e.g. `"127.0.0.1:8789"` or `"127.0.0.1:0"` for an ephemeral
    /// port) and start the accept-loop thread.
    pub fn bind(addr: &str, settings: &Settings, config: ServerConfig) -> std::io::Result<HttpServer> {
        let listener = TcpListener::bind(addr)?;
        Ok(Self::from_listener(listener, settings, config))
    }

    /// Start from an already-bound listener (use `127.0.0.1:0` and
    /// [`HttpServer::local_addr`] to discover the port).
    pub fn from_listener(listener: TcpListener, settings: &Settings, config: ServerConfig) -> HttpServer {
        let addr = listener.local_addr().unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)));
        let _ = listener.set_nonblocking(true);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let state = Arc::new(Mutex::new(ServerState::new(settings, config)));
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let st = Arc::clone(&state);
                        thread::spawn(move || handle_connection(stream, &st));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        HttpServer { addr, stop, handle: Some(handle) }
    }

    pub fn local_addr(&self) -> SocketAddr { self.addr }

    /// Signal the accept loop to stop and wait for the thread to exit.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) { self.stop(); }
}

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<ServerState>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(CONNECTION_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECTION_TIMEOUT));

    let request = match read_request(&mut stream) {
        ReadOutcome::Request(r) => r,
        ReadOutcome::Closed => return,
        ReadOutcome::BadRequest => {
            let resp = ServerResponse::json(400, &json!({ "error": "bad request" }), None);
            let _ = write_response(&mut stream, &resp);
            return;
        }
        ReadOutcome::TooLarge => {
            let resp = ServerResponse::json(413, &json!({ "error": "request too large" }), None);
            let _ = write_response(&mut stream, &resp);
            return;
        }
    };
    let response = {
        let mut guard = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.handle_request(&request.method, &request.target, &request.body)
    };
    let _ = write_response(&mut stream, &response);
}

/// A parsed HTTP request (request line + body; headers other than
/// `Content-Length` are ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawRequest {
    method: String,
    target: String,
    body: Vec<u8>,
}

enum ReadOutcome {
    Request(RawRequest),
    Closed,
    BadRequest,
    TooLarge,
}

/// Read one HTTP request: head up to `\r\n\r\n` (or `\n\n`) and then exactly
/// `Content-Length` body bytes (capped at [`MAX_REQUEST_BODY`]).
fn read_request(stream: &mut TcpStream) -> ReadOutcome {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 2048];
    let mut head_len: Option<usize> = None;
    let mut content_length: usize = 0;

    loop {
        if let Some(hl) = head_len {
            if buf.len() >= hl + content_length {
                break;
            }
        } else if buf.len() > MAX_REQUEST_HEAD {
            return ReadOutcome::TooLarge;
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return ReadOutcome::Closed,
        }
        if head_len.is_none() {
            if let Some(pos) = find_head_end(&buf) {
                if pos > MAX_REQUEST_HEAD {
                    return ReadOutcome::TooLarge;
                }
                let sep_len = if buf[pos..].starts_with(b"\r\n\r\n") { 4 } else { 2 };
                let head_text = String::from_utf8_lossy(&buf[..pos]);
                match parse_content_length(&head_text) {
                    Ok(n) if n <= MAX_REQUEST_BODY => content_length = n,
                    Ok(_) => return ReadOutcome::TooLarge,
                    Err(()) => return ReadOutcome::BadRequest,
                }
                head_len = Some(pos + sep_len);
            }
        }
    }

    let Some(hl) = head_len else {
        return if buf.is_empty() { ReadOutcome::Closed } else { ReadOutcome::BadRequest };
    };
    if buf.len() < hl {
        return ReadOutcome::BadRequest;
    }
    let head_text = String::from_utf8_lossy(&buf[..hl]).into_owned();
    let Some((method, target)) = parse_request_line(&head_text) else {
        return ReadOutcome::BadRequest;
    };
    let body_end = (hl + content_length).min(buf.len());
    ReadOutcome::Request(RawRequest { method, target, body: buf[hl..body_end].to_vec() })
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
        .or_else(|| buf.windows(2).position(|w| w == b"\n\n"))
}

/// Parse `Content-Length` from a request head. Missing means `0`; a negative,
/// non-numeric or overflowing value is rejected.
fn parse_content_length(head: &str) -> Result<usize, ()> {
    let mut value: Option<usize> = None;
    for line in head.lines().skip(1) {
        let line = line.trim_end_matches('\r');
        let Some((name, raw)) = line.split_once(':') else { continue };
        if name.trim().eq_ignore_ascii_case("content-length") {
            let raw = raw.trim();
            if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return Err(());
            }
            let n: usize = raw.parse().map_err(|_| ())?;
            if let Some(prev) = value {
                if prev != n {
                    return Err(());
                }
            }
            value = Some(n);
        }
    }
    Ok(value.unwrap_or(0))
}

/// Parse `METHOD target HTTP/1.x` from the request head. `None` when malformed.
pub fn parse_request_line(head: &str) -> Option<(String, String)> {
    let line = head.lines().next()?.trim_end_matches('\r');
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next()?;
    if method.is_empty() || target.is_empty() || !version.starts_with("HTTP/") {
        return None;
    }
    Some((method.to_ascii_uppercase(), target.to_string()))
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        _ => "OK",
    }
}

fn write_response(stream: &mut TcpStream, resp: &ServerResponse) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ct}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n",
        status = resp.status,
        reason = reason_phrase(resp.status),
        ct = resp.content_type,
        len = resp.body.len(),
    );
    if resp.status == 405 {
        head.push_str(&format!("Allow: {}\r\n", resp.allow.unwrap_or("GET")));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_line_parsing() {
        assert_eq!(
            parse_request_line("GET /api/v1/stats.json HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some(("GET".into(), "/api/v1/stats.json".into()))
        );
        assert_eq!(
            parse_request_line("post /api/v1/stats.json HTTP/1.0\n\n"),
            Some(("POST".into(), "/api/v1/stats.json".into()))
        );
        assert_eq!(parse_request_line("garbage"), None);
        assert_eq!(parse_request_line("GET /only-two-parts"), None);
    }

    #[test]
    fn content_length_parsing() {
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\nHost: x"), Ok(0));
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\ncontent-length: 42\r\n"), Ok(42));
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 5\r\n"), Ok(5));
        assert!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: -1\r\n").is_err());
        assert!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: abc\r\n").is_err());
        assert!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n").is_err());
    }

    #[test]
    fn state_routes_use_settings_latency_and_default_document() {
        let settings = Settings { fixed_latency_ms: 140.0, ..Settings::default() };
        let state = ServerState::new(&settings, ServerConfig { session_id: "sid".into(), session_key: "key".into(), streaming: true, relay_endpoint: None });
        let (st, body) = state.handle("GET", "/api/v1/state/latency");
        assert_eq!(st, 200);
        assert_eq!(body["targetLatencyMs"], 140.0);
        assert_eq!(body["sessionId"], "sid");
        assert!(body["qpcTimestamp"].as_u64().is_some());
        let (st, body) = state.handle("GET", "/api/v1/stats.json");
        assert_eq!(st, 200);
        assert_eq!(body["document"]["title"], "OpenStage");
        assert_eq!(state.handle("POST", "/api/v1/stats.json").0, 405);
        assert_eq!(state.handle("GET", "/nope").0, 404);
    }

    #[test]
    fn handle_request_serves_ui_assets_and_actions() {
        let settings = Settings::default();
        let mut state = ServerState::new(&settings, ServerConfig::default());

        let resp = state.handle_request("GET", "/", &[]);
        assert_eq!(resp.status, 200);
        assert_eq!(resp.content_type, "text/html; charset=utf-8");
        let html = resp.text();
        assert!(html.contains("OpenStage"));
        assert!(html.contains("/ui/app.js"));
        assert!(html.contains("/ui/style.css"));

        let resp = state.handle_request("GET", "/ui/app.js", &[]);
        assert_eq!(resp.status, 200);
        assert!(resp.content_type.starts_with("text/javascript"));
        let resp = state.handle_request("GET", "/ui/style.css", &[]);
        assert_eq!(resp.status, 200);
        assert!(resp.content_type.starts_with("text/css"));

        // state route + unknown asset
        let resp = state.handle_request("GET", "/api/v1/state/outputs", &[]);
        assert_eq!(resp.status, 200);
        assert_eq!(resp.content_type, "application/json");
        assert_eq!(state.handle_request("GET", "/ui/nope.js", &[]).status, 404);

        // action endpoints mutate the shared state
        let resp = state.handle_request("POST", "/api/v1/actions/auto-live", br#"{"on":true}"#);
        assert_eq!(resp.status, 200, "{}", resp.text());
        let resp = state.handle_request("POST", "/api/v1/actions/output", br#"{"action":"add-destination","destination":"rtmp://studio"}"#);
        assert_eq!(resp.status, 200, "{}", resp.text());
        let resp = state.handle_request("POST", "/api/v1/actions/output", br#"{"action":"start-broadcast","destination":"rtmp://studio"}"#);
        assert_eq!(resp.status, 200, "{}", resp.text());
        let resp = state.handle_request("GET", "/api/v1/state/outputs", &[]);
        let v: Value = serde_json::from_str(&resp.text()).unwrap();
        assert_eq!(v["broadcast"], true);
        assert_eq!(v["activeDestination"], "rtmp://studio");

        // method mismatches
        let resp = state.handle_request("POST", "/api/v1/stats.json", &[]);
        assert_eq!(resp.status, 405);
        assert_eq!(resp.allow, Some("GET"));
        let resp = state.handle_request("GET", "/api/v1/actions/open", &[]);
        assert_eq!(resp.status, 405);
        assert_eq!(resp.allow, Some("POST"));
        assert_eq!(state.handle_request("POST", "/api/v1/actions/open", b"{bad").status, 400);
    }
}
