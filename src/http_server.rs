//! Loopback-only HTTP state server (std-only TCP).
//!
//! Serves the OpenStage-owned state routes built by [`crate::http::route`] on
//! `127.0.0.1:<port>`: `GET /api/v1/state/{latency,streaming,speedtest}` and
//! `GET /api/v1/stats.json`. Other methods get `405`, unknown paths `404`.
//! The server keeps a fresh [`App`] with one default [`Document`] titled
//! `"OpenStage"` and a [`LatencyGovernor`] configured from
//! `settings.fixed_latency_ms`.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::automation::App;
use crate::document::Document;
use crate::http;
use crate::latency::LatencyGovernor;
use crate::settings::Settings;

/// Default app title used by the state server's single document.
pub const DEFAULT_DOCUMENT_TITLE: &str = "OpenStage";
/// Maximum bytes read for a request head (request line + headers).
const MAX_REQUEST_HEAD: usize = 16 * 1024;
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
    started: Instant,
}

impl ServerState {
    pub fn new(settings: &Settings, config: ServerConfig) -> Self {
        Self {
            app: default_app(),
            governor: LatencyGovernor::new(settings.fixed_latency_ms),
            config,
            started: Instant::now(),
        }
    }

    /// Combine the HTTP method/path with the state and delegate to [`http::route`].
    pub fn handle(&self, method: &str, path: &str) -> (u16, Value) {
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
        let state = ServerState::new(settings, config);
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _peer)) => handle_connection(stream, &state),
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

fn handle_connection(mut stream: TcpStream, state: &ServerState) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(CONNECTION_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECTION_TIMEOUT));

    let head = match read_request_head(&mut stream) {
        Ok(Some(h)) => h,
        _ => return,
    };
    let (status, body) = match parse_request_line(&head) {
        Some((method, target)) => state.handle(&method, &target),
        None => (400, json!({"error": "bad request"})),
    };
    let _ = write_response(&mut stream, status, &body);
}

/// Read bytes until the end of the HTTP request head (`\r\n\r\n` or `\n\n`) or
/// the head size cap. Returns `None` for an empty connection.
fn read_request_head(stream: &mut TcpStream) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if find_head_end(&buf).is_some() || buf.len() >= MAX_REQUEST_HEAD {
            break;
        }
    }
    if buf.is_empty() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
        .or_else(|| buf.windows(2).position(|w| w == b"\n\n"))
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
        _ => "OK",
    }
}

fn write_response(stream: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let payload = serde_json::to_string(body).unwrap_or_else(|_| "{\"error\":\"serialisation\"}".to_string());
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        reason_phrase(status),
        payload.len()
    );
    if status == 405 {
        head.push_str("Allow: GET\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(payload.as_bytes())?;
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
}
