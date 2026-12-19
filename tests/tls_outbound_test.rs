//! Loopback TLS tests for the outbound HTTP(S) client, the multistream
//! controller transport and webhook delivery.
//!
//! Certificates are generated at test time with `rcgen`; the TLS servers run
//! on ephemeral loopback ports with `rustls`. No external network is used.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use openstage_core::http_server::{ServerConfig, ServerState};
use openstage_core::multistream::{
    http_request, http_request_with_ca_file, LicenseLimits, MultistreamController, StreamingState,
};
use openstage_core::settings::Settings;
use openstage_core::webhook::{self, WebhookOptions};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig as RustlsServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// shared helpers
// ---------------------------------------------------------------------------

static ENV_LOCK: Mutex<()> = Mutex::new(());
static TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Serialize tests that read/modify `OCSTAGE_TLS_CA_FILE` and restore the
/// previous value on drop.
struct EnvGuard {
    key: &'static str,
    prev: Option<OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &std::path::Path) -> Self {
        let prev = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, prev }
    }

    fn remove(key: &'static str) -> Self {
        let prev = std::env::var_os(key);
        std::env::remove_var(key);
        Self { key, prev }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_tmp(name: &str, contents: &str) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "openstage-m2-test-{}-{}-{}.pem",
        std::process::id(),
        name,
        n
    ));
    std::fs::write(&path, contents).unwrap();
    path
}

/// Bind a listener on the same address family that `localhost` resolves to
/// first, so clients connecting to `https://localhost:<port>` reach it.
fn bind_for_localhost() -> TcpListener {
    let first = ("localhost", 0)
        .to_socket_addrs()
        .ok()
        .and_then(|mut it| it.next());
    let addr = match first {
        Some(a) if a.is_ipv6() => SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 0),
        _ => SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0),
    };
    TcpListener::bind(addr).unwrap()
}

fn bind_v4() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").unwrap()
}

/// Trusted test CA: returns the CA certificate (PEM) and an issuer that can
/// sign leaf certificates.
fn make_ca() -> (String, Issuer<'static, KeyPair>) {
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(DnType::CommonName, "OpenStage Test Root CA");
    params.key_usages.push(KeyUsagePurpose::KeyCertSign);
    params.key_usages.push(KeyUsagePurpose::CrlSign);
    params.key_usages.push(KeyUsagePurpose::DigitalSignature);
    let key = KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    let pem = cert.pem();
    (pem, Issuer::new(params, key))
}

/// Leaf certificate/key for `san`. When `issuer` is `Some`, the leaf is signed
/// by that CA; otherwise it is self-signed.
fn make_leaf(
    san: &str,
    issuer: Option<&Issuer<'static, KeyPair>>,
) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let mut params = CertificateParams::new(vec![san.to_string()]).unwrap();
    params
        .distinguished_name
        .push(DnType::CommonName, san);
    params.extended_key_usages.push(ExtendedKeyUsagePurpose::ServerAuth);
    params.key_usages.push(KeyUsagePurpose::DigitalSignature);
    params.use_authority_key_identifier_extension = true;
    let key = KeyPair::generate().unwrap();
    let cert = match issuer {
        Some(ca) => params.signed_by(&key, ca).unwrap(),
        None => params.self_signed(&key).unwrap(),
    };
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    (cert.der().clone(), key_der)
}

#[allow(deprecated)] // ring provider is used instead of the aws-lc-rs default
fn server_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) -> Arc<RustlsServerConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = RustlsServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    Arc::new(cfg)
}

#[derive(Debug, Clone)]
struct SeenRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

struct MockReply {
    status: u16,
    body: &'static str,
    content_type: &'static str,
    headers: Vec<(&'static str, &'static str)>,
}

impl MockReply {
    fn json(status: u16, body: &'static str) -> Self {
        Self {
            status,
            body,
            content_type: "application/json",
            headers: Vec::new(),
        }
    }

    fn with_header(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((name, value));
        self
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        302 => "Found",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

/// Spawn a one-thread HTTPS mock server answering one reply per successfully
/// parsed request. Failed TLS handshakes (rejected certificates) consume one
/// accept slot but produce no recorded request and no response.
fn spawn_tls_server(
    listener: TcpListener,
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    replies: Vec<MockReply>,
) -> JoinHandle<Vec<SeenRequest>> {
    let cfg = server_config(cert, key);
    thread::spawn(move || {
        let mut seen = Vec::new();
        for reply in replies {
            let Ok((tcp, _)) = listener.accept() else {
                break;
            };
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
            let Ok(conn) = ServerConnection::new(cfg.clone()) else {
                continue;
            };
            let mut tls = StreamOwned::new(conn, tcp);
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut head_end: Option<usize> = None;
            let mut content_len = 0usize;
            loop {
                let n = match tls.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(_) => break,
                };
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
            let Some(pos) = head_end else {
                // TLS handshake or read failed before a complete HTTP head.
                continue;
            };
            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
            let mut lines = head.lines();
            let first = lines.next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let mut headers = BTreeMap::new();
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            let body = String::from_utf8_lossy(&buf[(pos + 4).min(buf.len())..]).to_string();
            seen.push(SeenRequest {
                method,
                path,
                headers,
                body,
            });

            let mut resp = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                reply.status,
                reason_phrase(reply.status),
                reply.content_type,
                reply.body.len()
            );
            for (name, value) in &reply.headers {
                resp.push_str(&format!("{name}: {value}\r\n"));
            }
            resp.push_str("\r\n");
            resp.push_str(reply.body);
            let _ = tls.write_all(resp.as_bytes());
            let _ = tls.flush();
        }
        seen
    })
}

fn controller_responses() -> Vec<MockReply> {
    vec![
        MockReply::json(200, r#"{"ok":true,"sessionId":"s1"}"#),
        MockReply::json(200, r#"{"ok":true,"destinationId":"d1"}"#),
        MockReply::json(200, r#"{"ok":true,"started":true}"#),
        MockReply::json(200, r#"{"ok":true,"stopped":true}"#),
        MockReply::json(200, r#"{"ok":true,"deleted":true}"#),
    ]
}

// ---------------------------------------------------------------------------
// multistream HTTP(S) transport (`http_request`)
// ---------------------------------------------------------------------------

#[test]
fn https_request_with_trusted_ca_succeeds_and_sends_method_body_headers() {
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(
        listener,
        cert,
        key,
        vec![MockReply::json(200, r#"{"ok":true}"#).with_header("X-Reply", "yes")],
    );
    let ca_path = write_tmp("ca-trusted-request", &ca_pem);

    let url = format!("https://localhost:{port}/echo/thing?x=1");
    let resp = http_request_with_ca_file("POST", &url, Some(r#"{"hello":"tls"}"#), Some(&ca_path))
        .expect("trusted-CA HTTPS request should succeed");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, r#"{"ok":true}"#);
    assert_eq!(resp.content_type.as_deref(), Some("application/json"));

    let seen = handle.join().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].path, "/echo/thing?x=1");
    assert_eq!(seen[0].body, r#"{"hello":"tls"}"#);
    assert_eq!(
        seen[0].headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        seen[0].headers.get("accept").map(String::as_str),
        Some("application/json")
    );
    let expected_host = format!("localhost:{port}");
    assert_eq!(
        seen[0].headers.get("host").map(String::as_str),
        Some(expected_host.as_str())
    );
    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn https_request_uses_ocstage_tls_ca_file_environment_variable() {
    let _env_guard = lock_env();
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(
        listener,
        cert,
        key,
        vec![MockReply::json(200, r#"{"env":true}"#)],
    );
    let ca_path = write_tmp("ca-env", &ca_pem);
    let _guard = EnvGuard::set("OCSTAGE_TLS_CA_FILE", &ca_path);

    let url = format!("https://localhost:{port}/env");
    let resp = http_request("GET", &url, None).expect("env CA should be trusted");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, r#"{"env":true}"#);

    let seen = handle.join().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "GET");
    assert_eq!(seen[0].path, "/env");
    assert_eq!(seen[0].body, "");
    assert!(!seen[0].headers.contains_key("content-type"));

    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn https_request_rejects_self_signed_certificate() {
    let (cert, key) = make_leaf("localhost", None);
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, vec![MockReply::json(200, "{}")]);

    let url = format!("https://localhost:{port}/untrusted");
    let err = http_request_with_ca_file("GET", &url, None, None)
        .expect_err("self-signed certificate must be rejected");
    assert!(err.starts_with("multistream transport: "), "{err}");
    assert!(err.contains("TLS certificate verification failed"), "{err}");
    assert!(
        err.contains("unknown certificate issuer") || err.contains("not trusted"),
        "{err}"
    );
    let seen = handle.join().unwrap();
    assert!(seen.is_empty(), "no HTTP request may be sent to an untrusted peer");
}

#[test]
fn https_request_rejects_certificate_from_other_ca() {
    // Server certificate is signed by `server_ca`...
    let (_server_ca_pem, server_ca) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&server_ca));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, vec![MockReply::json(200, "{}")]);

    // ...but the client trusts a different CA file.
    let (unrelated_pem, _unrelated_ca) = make_ca();
    let trusted_ca_path = write_tmp("ca-other", &unrelated_pem);

    let url = format!("https://localhost:{port}/wrong-ca");
    let err = http_request_with_ca_file("GET", &url, None, Some(&trusted_ca_path))
        .expect_err("certificate signed by an untrusted CA must be rejected");
    assert!(err.contains("TLS certificate verification failed"), "{err}");
    assert!(handle.join().unwrap().is_empty());
    let _ = std::fs::remove_file(&trusted_ca_path);
}

#[test]
fn https_request_rejects_hostname_mismatch() {
    let (ca_pem, issuer) = make_ca();
    // Certificate is valid for DNS name `localhost` only.
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_v4();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, vec![MockReply::json(200, "{}")]);
    let ca_path = write_tmp("ca-mismatch", &ca_pem);

    let url = format!("https://127.0.0.1:{port}/mismatch");
    let err = http_request_with_ca_file("GET", &url, None, Some(&ca_path))
        .expect_err("hostname mismatch must be rejected");
    assert!(err.contains("hostname mismatch"), "{err}");
    assert!(err.contains("127.0.0.1"), "{err}");
    assert!(handle.join().unwrap().is_empty());
    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn https_request_reports_invalid_ca_file_clearly() {
    let ca_path = write_tmp("ca-empty", "not a pem file\n");
    let err = http_request_with_ca_file(
        "GET",
        "https://localhost:1/never",
        None,
        Some(&ca_path),
    )
    .expect_err("invalid CA file must be rejected before connecting");
    assert!(err.starts_with("multistream transport: "), "{err}");
    assert!(err.contains("TLS CA file"), "{err}");
    assert!(err.contains("no CERTIFICATE PEM block found"), "{err}");
    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn https_request_rejects_unsupported_schemes_and_invalid_urls() {
    for (url, needle) in [
        ("ftp://127.0.0.1/x", "unsupported URL scheme 'ftp'"),
        ("file:///etc/passwd", "unsupported URL scheme 'file'"),
        ("http://", "missing host"),
        ("https://user:pass@localhost/x", "userinfo"),
        ("notaurl", "unsupported URL scheme"),
        ("not a url", "invalid URL"),
    ] {
        let err = http_request_with_ca_file("GET", url, None, None).unwrap_err();
        assert!(err.starts_with("multistream transport: "), "{err}");
        assert!(err.contains(needle), "{url}: {err}");
    }
}

#[test]
fn plain_http_request_still_works_and_decodes_chunked_bodies() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf = Vec::new();
            let mut tmp = [0u8; 2048];
            loop {
                let n = stream.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]);
                    let content_len = head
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
                    if buf.len() >= pos + 4 + content_len {
                        let line = head.lines().next().unwrap_or("").to_string();
                        let body =
                            String::from_utf8_lossy(&buf[pos + 4..pos + 4 + content_len]).to_string();
                        seen.push((line, body));
                        break;
                    }
                }
            }
            let resp = if seen.len() == 1 {
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"
            } else {
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
            };
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
        seen
    });

    let base = format!("http://{addr}");
    let chunked = http_request_with_ca_file("GET", &format!("{base}/chunked"), None, None).unwrap();
    assert_eq!(chunked.status, 200);
    assert_eq!(chunked.body, "hello world");
    assert_eq!(chunked.content_type.as_deref(), Some("text/plain"));

    let deleted =
        http_request_with_ca_file("DELETE", &format!("{base}/session/s1"), None, None).unwrap();
    assert_eq!(deleted.status, 200);
    assert_eq!(deleted.body, r#"{"ok":true}"#);
    assert_eq!(deleted.content_type.as_deref(), Some("application/json"));

    let seen = handle.join().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].0.starts_with("GET /chunked HTTP/1.1"), "{}", seen[0].0);
    assert!(seen[1].0.starts_with("DELETE /session/s1 HTTP/1.1"), "{}", seen[1].0);
    assert_eq!(seen[1].1, "");
}

// ---------------------------------------------------------------------------
// multistream controller over HTTPS
// ---------------------------------------------------------------------------

#[test]
fn https_controller_create_add_start_stop_delete_lifecycle() {
    let _env_guard = lock_env();
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, controller_responses());
    let ca_path = write_tmp("ca-controller", &ca_pem);
    let _guard = EnvGuard::set("OCSTAGE_TLS_CA_FILE", &ca_path);

    let base = format!("https://localhost:{port}/");
    let mut c = MultistreamController::new(LicenseLimits::default());
    c.set_base_url(Some(&base)).unwrap();
    let expected_base = format!("https://localhost:{port}");
    assert_eq!(c.base_url.as_deref(), Some(expected_base.as_str()));

    let r = c.remote_create_session("s1", "us-west", "session-url").unwrap();
    assert_eq!(r["transport"], "http");
    assert_eq!(r["status"], 200);
    assert_eq!(r["response"]["sessionId"], "s1");
    let r = c.remote_add_destination("d1", "rtmp://a/live", "k1").unwrap();
    assert_eq!(r["transport"], "http");
    assert_eq!(r["response"]["destinationId"], "d1");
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
    assert_eq!((seen[0].method.as_str(), seen[0].path.as_str()), ("PUT", "/session/s1"));
    let put_body: Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(put_body["sessionId"], "s1");
    assert_eq!(put_body["region"], "us-west");
    assert_eq!(put_body["url"], "session-url");
    assert_eq!(
        (seen[1].method.as_str(), seen[1].path.as_str()),
        ("POST", "/session/s1/destination")
    );
    let dest_body: Value = serde_json::from_str(&seen[1].body).unwrap();
    assert_eq!(dest_body["destinationId"], "d1");
    assert_eq!(dest_body["rtmpUrl"], "rtmp://a/live");
    assert_eq!(dest_body["rtmpKey"], "k1");
    assert_eq!((seen[2].method.as_str(), seen[2].path.as_str()), ("POST", "/session/s1/start"));
    let start_body: Value = serde_json::from_str(&seen[2].body).unwrap();
    assert_eq!(start_body, json!({}));
    assert_eq!((seen[3].method.as_str(), seen[3].path.as_str()), ("POST", "/session/s1/stop"));
    assert_eq!((seen[4].method.as_str(), seen[4].path.as_str()), ("DELETE", "/session/s1"));
    assert_eq!(seen[4].body, "");
    assert!(seen.iter().all(|r| r.headers.get("content-type").map(String::as_str) == Some("application/json")
        || r.method == "DELETE"));

    assert_eq!(c.transport_log.len(), 5);
    assert!(c.transport_log.iter().all(|e| e.ok && e.status == Some(200)));
    assert!(c.transport_log.iter().all(|e| e.url.starts_with("https://localhost:")));
    assert_eq!(c.to_json()["transport"], "http");
    assert_eq!(c.to_json()["transportLog"].as_array().unwrap().len(), 5);

    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn https_controller_rejects_untrusted_controller_and_keeps_state() {
    let _env_guard = lock_env();
    let _no_ca = EnvGuard::remove("OCSTAGE_TLS_CA_FILE");
    let (cert, key) = make_leaf("localhost", None);
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, vec![MockReply::json(200, "{}")]);

    let mut c = MultistreamController::new(LicenseLimits::default());
    c.set_base_url(Some(&format!("https://localhost:{port}"))).unwrap();
    let err = c
        .remote_create_session("s1", "eu", "url")
        .expect_err("self-signed controller certificate must be rejected");
    assert!(err.starts_with("multistream transport: "), "{err}");
    assert!(err.contains("TLS certificate verification failed"), "{err}");
    assert!(c.session_id.is_none(), "failed TLS must leave controller state unchanged");
    assert!(c.destinations.is_empty());
    assert_eq!(c.transport_log.len(), 1);
    let entry = &c.transport_log[0];
    assert!(!entry.ok);
    assert_eq!(entry.status, None);
    assert_eq!(entry.method, "PUT");
    assert!(entry.url.starts_with("https://localhost:"));
    assert!(entry.error.as_deref().unwrap_or("").contains("TLS certificate verification failed"));
    assert!(c.logs.iter().any(|l| l.contains("TLS certificate verification failed")));
    assert!(handle.join().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// webhook delivery
// ---------------------------------------------------------------------------

#[test]
fn webhook_delivery_succeeds_over_tls_with_trusted_ca() {
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(
        listener,
        cert,
        key,
        vec![MockReply::json(201, r#"{"received":true}"#).with_header("X-Webhook-Reply", "ok")],
    );
    let ca_path = write_tmp("ca-webhook-ok", &ca_pem);

    let url = format!("https://localhost:{port}/hook?token=abc");
    let opts = WebhookOptions {
        ca_file: Some(ca_path.clone()),
        ..Default::default()
    };
    let delivery = webhook::deliver(
        &url,
        Some("stream.started"),
        Some(&json!({"streamId": 7, "nested": {"x": [1, 2]}})),
        &opts,
    )
    .expect("trusted-CA webhook delivery should be attempted");
    assert!(delivery.delivered, "{:?}", delivery.error);
    assert_eq!(delivery.status, Some(201));
    assert_eq!(delivery.url, url);
    assert_eq!(delivery.event, "stream.started");
    assert_eq!(delivery.content_type.as_deref(), Some("application/json"));
    assert_eq!(
        delivery.headers.get("x-webhook-reply").map(String::as_str),
        Some("ok")
    );
    assert_eq!(delivery.response_body, r#"{"received":true}"#);
    assert_eq!(delivery.error, None);
    let json = delivery.to_json();
    assert_eq!(json["delivered"], true);
    assert_eq!(json["status"], 201);
    assert_eq!(json["redirectsFollowed"], false);

    let seen = handle.join().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].path, "/hook?token=abc");
    assert_eq!(
        seen[0].headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        seen[0].headers.get("x-openstage-event").map(String::as_str),
        Some("stream.started")
    );
    let body: Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(body["event"], "stream.started");
    assert_eq!(body["service"], "openstage");
    assert!(body["timestampMs"].as_u64().unwrap() > 0);
    assert_eq!(body["payload"]["streamId"], 7);
    assert_eq!(body["payload"]["nested"]["x"], json!([1, 2]));

    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn webhook_rejects_untrusted_self_signed_endpoint() {
    let (cert, key) = make_leaf("localhost", None);
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, vec![MockReply::json(200, "{}")]);

    let url = format!("https://localhost:{port}/self-signed");
    let delivery =
        webhook::deliver(&url, None, None, &WebhookOptions::default()).unwrap();
    assert!(!delivery.delivered);
    assert_eq!(delivery.status, None);
    assert_eq!(delivery.event, "webhook.test");
    assert!(delivery.headers.is_empty());
    assert_eq!(delivery.response_body, "");
    let err = delivery.error.unwrap();
    assert!(err.starts_with("webhook: "), "{err}");
    assert!(err.contains("TLS certificate verification failed"), "{err}");
    assert!(handle.join().unwrap().is_empty());
}

#[test]
fn webhook_rejects_hostname_mismatch() {
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_v4();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, vec![MockReply::json(200, "{}")]);
    let ca_path = write_tmp("ca-webhook-mismatch", &ca_pem);

    let url = format!("https://127.0.0.1:{port}/hook");
    let opts = WebhookOptions {
        ca_file: Some(ca_path.clone()),
        ..Default::default()
    };
    let delivery = webhook::deliver(&url, None, None, &opts).unwrap();
    assert!(!delivery.delivered);
    assert_eq!(delivery.status, None);
    let err = delivery.error.unwrap();
    assert!(err.contains("hostname mismatch"), "{err}");
    assert!(err.contains("127.0.0.1"), "{err}");
    assert!(handle.join().unwrap().is_empty());
    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn webhook_does_not_follow_redirects() {
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(
        listener,
        cert,
        key,
        vec![
            MockReply::json(302, r#"{"redirect":true}"#)
                .with_header("Location", "https://example.invalid/elsewhere"),
        ],
    );
    let ca_path = write_tmp("ca-webhook-redirect", &ca_pem);

    let url = format!("https://localhost:{port}/redirect");
    let opts = WebhookOptions {
        ca_file: Some(ca_path.clone()),
        ..Default::default()
    };
    let delivery = webhook::deliver(&url, None, None, &opts).unwrap();
    assert!(!delivery.delivered);
    assert_eq!(delivery.status, Some(302));
    assert_eq!(delivery.response_body, r#"{"redirect":true}"#);
    assert_eq!(
        delivery.headers.get("location").map(String::as_str),
        Some("https://example.invalid/elsewhere")
    );
    let err = delivery.error.unwrap();
    assert!(err.contains("redirect HTTP 302"), "{err}");
    assert!(err.contains("redirects are not followed"), "{err}");
    let seen = handle.join().unwrap();
    assert_eq!(seen.len(), 1, "the redirect target must not be contacted");

    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn webhook_reports_non_2xx_status_headers_and_body() {
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(
        listener,
        cert,
        key,
        vec![MockReply::json(500, r#"{"error":"nope"}"#).with_header("X-Trace", "t-1")],
    );
    let ca_path = write_tmp("ca-webhook-500", &ca_pem);

    let url = format!("https://localhost:{port}/fail");
    let opts = WebhookOptions {
        ca_file: Some(ca_path.clone()),
        ..Default::default()
    };
    let delivery = webhook::deliver(&url, Some("test"), Some(&json!({"k": 1})), &opts).unwrap();
    assert!(!delivery.delivered);
    assert_eq!(delivery.status, Some(500));
    assert_eq!(delivery.content_type.as_deref(), Some("application/json"));
    assert_eq!(delivery.headers.get("x-trace").map(String::as_str), Some("t-1"));
    assert_eq!(delivery.response_body, r#"{"error":"nope"}"#);
    assert!(delivery.error.as_deref().unwrap_or("").contains("HTTP 500"));
    assert_eq!(handle.join().unwrap().len(), 1);
    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn webhook_times_out_against_unresponsive_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        // Hold the connection open without sending any response.
        thread::sleep(Duration::from_millis(1200));
        drop(stream);
    });
    let opts = WebhookOptions {
        timeout: Duration::from_millis(250),
        ..Default::default()
    };
    let delivery = webhook::deliver(
        &format!("http://{addr}/slow"),
        None,
        None,
        &opts,
    )
    .unwrap();
    assert!(!delivery.delivered);
    assert_eq!(delivery.status, None);
    let err = delivery.error.unwrap();
    assert!(err.contains("timed out"), "{err}");
    handle.join().unwrap();
}

// ---------------------------------------------------------------------------
// `POST /api/v1/webhooks/test` routing
// ---------------------------------------------------------------------------

fn post_webhook(state: &mut ServerState, body: Value) -> (u16, Value) {
    let resp = state.handle_request(
        "POST",
        "/api/v1/webhooks/test",
        body.to_string().as_bytes(),
    );
    assert_eq!(resp.content_type, "application/json");
    (resp.status, serde_json::from_slice(&resp.body).unwrap())
}

#[test]
fn webhooks_test_endpoint_delivers_over_tls_and_advertises_capabilities() {
    let _env_guard = lock_env();
    let (ca_pem, issuer) = make_ca();
    let (cert, key) = make_leaf("localhost", Some(&issuer));
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(
        listener,
        cert,
        key,
        vec![MockReply::json(200, r#"{"accepted":true}"#).with_header("X-Hook", "done")],
    );
    let ca_path = write_tmp("ca-api-webhook", &ca_pem);
    let _guard = EnvGuard::set("OCSTAGE_TLS_CA_FILE", &ca_path);

    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (status, v) = post_webhook(
        &mut state,
        json!({
            "url": format!("https://localhost:{port}/api-hook"),
            "event": "api.test",
            "payload": {"answer": 42},
        }),
    );
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["ok"], true);
    assert_eq!(v["delivered"], true);
    assert_eq!(v["status"], 200);
    assert_eq!(v["event"], "api.test");
    assert_eq!(v["responseBody"], r#"{"accepted":true}"#);
    assert_eq!(v["responseHeaders"]["x-hook"], "done");
    assert_eq!(v["redirectsFollowed"], false);
    assert!(v["durationMs"].is_u64());

    let seen = handle.join().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].path, "/api-hook");
    let body: Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(body["event"], "api.test");
    assert_eq!(body["payload"]["answer"], 42);

    // Capability document for the webhook surface.
    let info = state.handle_request("GET", "/api/v1/webhooks", &[]);
    assert_eq!(info.status, 200);
    assert_eq!(info.content_type, "application/json");
    let info: Value = serde_json::from_slice(&info.body).unwrap();
    assert_eq!(info["endpoints"][0], "/api/v1/webhooks/test");
    assert_eq!(info["tlsCaFileEnv"], "OCSTAGE_TLS_CA_FILE");
    assert_eq!(info["redirects"], "not-followed");

    let _ = std::fs::remove_file(&ca_path);
}

#[test]
fn webhooks_test_endpoint_reports_tls_rejection_as_502() {
    let _env_guard = lock_env();
    let _no_ca = EnvGuard::remove("OCSTAGE_TLS_CA_FILE");
    let (cert, key) = make_leaf("localhost", None);
    let listener = bind_for_localhost();
    let port = listener.local_addr().unwrap().port();
    let handle = spawn_tls_server(listener, cert, key, vec![MockReply::json(200, "{}")]);

    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let (status, v) = post_webhook(
        &mut state,
        json!({"url": format!("https://localhost:{port}/self-signed")}),
    );
    assert_eq!(status, 502, "{v}");
    assert_eq!(v["ok"], false);
    assert_eq!(v["delivered"], false);
    assert!(v["status"].is_null());
    let err = v["error"].as_str().unwrap();
    assert!(err.contains("TLS certificate verification failed"), "{err}");
    assert!(handle.join().unwrap().is_empty());
}

#[test]
fn webhooks_test_endpoint_rejects_invalid_requests_without_network() {
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());
    let check = |state: &mut ServerState, body: &str, needle: &str| {
        let resp = state.handle_request("POST", "/api/v1/webhooks/test", body.as_bytes());
        assert_eq!(resp.content_type, "application/json");
        let v: Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(resp.status, 400, "{v}");
        assert_eq!(v["ok"], false);
        assert_eq!(v["delivered"], false);
        let err = v["error"].as_str().unwrap();
        assert!(err.contains(needle), "{err}");
    };
    check(&mut state, "{not json", "invalid JSON body");
    check(&mut state, "[]", "JSON object");
    check(&mut state, "{}", "'url' is required");
    check(&mut state, r#"{"url": 5}"#, "'url' must be a string");
    check(&mut state, r#"{"url":"ftp://example.invalid/hook"}"#, "unsupported URL scheme");
    check(&mut state, r#"{"url":"http://user:pass@example.invalid/"}"#, "userinfo");
    check(&mut state, r#"{"url":"http://127.0.0.1:1/","event":5}"#, "'event' must be a string");
    check(
        &mut state,
        r#"{"url":"http://127.0.0.1:1/","event":"bad event"}"#,
        "'event'",
    );

    // GET on the test route is not allowed; POST on the info route is not allowed.
    let get_test = state.handle_request("GET", "/api/v1/webhooks/test", &[]);
    assert_eq!(get_test.status, 405);
    let post_info = state.handle_request("POST", "/api/v1/webhooks", b"{}");
    assert_eq!(post_info.status, 405);
    let allow = post_info.allow.unwrap_or("");
    assert_eq!(allow, "GET");
}
