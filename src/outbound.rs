//! Shared outbound HTTP(S) client used by the multistream controller transport
//! (`src/multistream.rs`) and outbound webhook delivery (`src/webhook.rs`).
//!
//! Built on `ureq` + `rustls` (ring crypto provider) with real X.509 chain and
//! hostname verification. Trust anchors:
//!
//! - by default the Mozilla public root store compiled into `webpki-roots`;
//! - when `OCSTAGE_TLS_CA_FILE` is set, the PEM-encoded certificate(s) in that
//!   file are trusted **in addition** to the public roots (useful for local or
//!   lab endpoints signed by a private CA). The variable is read on every
//!   request; an unreadable file, invalid PEM or a file without any certificate
//!   is a clear error.
//!
//! Redirects are never followed (`max_redirects(0)`), proxies are not
//! configured, and non-2xx responses are returned to the caller as normal
//! responses (HTTP status handling is left to the caller).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ureq::http::{Request, Uri};
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig, TlsProvider};
use ureq::AsSendBody;

/// Environment variable naming a PEM file with extra trusted CA certificate(s).
pub const TLS_CA_FILE_ENV: &str = "OCSTAGE_TLS_CA_FILE";

/// Default `User-Agent` sent by OpenStage outbound requests.
pub const USER_AGENT: &str = "OpenStage/0.1";

/// Maximum accepted URL length for outbound requests.
pub const MAX_URL_LEN: usize = 2048;

/// Read `OCSTAGE_TLS_CA_FILE` (trimmed, empty values ignored).
pub fn env_ca_file() -> Option<PathBuf> {
    std::env::var_os(TLS_CA_FILE_ENV)
        .map(|v| v.to_string_lossy().trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Validate and normalise an `http://` or `https://` URL.
///
/// The scheme is lower-cased, surrounding whitespace is trimmed, and the URL
/// is parsed with the `http` URI parser. Rejected: other schemes, missing or
/// empty host, embedded userinfo (`user:pass@host`), fragments, whitespace or
/// control characters, over-long URLs and malformed ports.
pub fn normalize_http_url(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("invalid URL: empty".into());
    }
    if s.len() > MAX_URL_LEN {
        return Err(format!("invalid URL: longer than {MAX_URL_LEN} bytes"));
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("invalid URL: whitespace and control characters are not allowed".into());
    }
    let lower = s.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("http://") {
        ("http", &s[7..])
    } else if lower.starts_with("https://") {
        ("https", &s[8..])
    } else {
        let shown = s.split_once("://").map(|(sc, _)| sc).unwrap_or(s);
        return Err(format!(
            "unsupported URL scheme '{shown}': only http:// and https:// are supported"
        ));
    };
    if rest.is_empty() || rest.starts_with('/') {
        return Err(format!("invalid URL '{s}': missing host"));
    }
    if rest.contains('#') {
        return Err(format!("invalid URL '{s}': fragments are not allowed"));
    }
    if rest.contains('\\') {
        return Err(format!("invalid URL '{s}': backslashes are not allowed"));
    }
    let normalized = format!("{scheme}://{rest}");
    let uri: Uri = normalized
        .parse()
        .map_err(|e| format!("invalid URL '{s}': {e}"))?;
    if uri.scheme_str() != Some(scheme) {
        return Err(format!("invalid URL '{s}': bad scheme"));
    }
    let Some(authority) = uri.authority() else {
        return Err(format!("invalid URL '{s}': missing host"));
    };
    if authority.as_str().contains('@') {
        return Err(format!(
            "invalid URL '{s}': userinfo/credentials in URLs are not allowed"
        ));
    }
    validate_authority(authority.as_str(), s)?;
    match uri.host() {
        Some(h) if !h.is_empty() && h != "[]" => {}
        _ => return Err(format!("invalid URL '{s}': missing host")),
    }
    Ok(normalized)
}

/// Check the authority's host presence and numeric port range explicitly
/// (the `http` URI parser accepts non-numeric ports as part of the authority).
fn validate_authority(authority: &str, raw: &str) -> Result<(), String> {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(format!("invalid URL '{raw}': malformed IPv6 host"));
        };
        let host = &rest[..end];
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            None
        } else if let Some(p) = after.strip_prefix(':') {
            Some(p)
        } else {
            return Err(format!("invalid URL '{raw}': malformed authority"));
        };
        (host, port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    if host.is_empty() {
        return Err(format!("invalid URL '{raw}': missing host"));
    }
    if let Some(p) = port {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid URL '{raw}': invalid port"));
        }
        match p.parse::<u32>() {
            Ok(n) if n <= 65535 => {}
            _ => return Err(format!("invalid URL '{raw}': port out of range")),
        }
    }
    Ok(())
}

/// Build the rustls TLS configuration for outbound requests.
#[allow(deprecated)] // rustls deprecates ring's provider (no post-quantum KEX); ring avoids an aws-lc native build
fn build_tls_config(ca_file: Option<&Path>) -> Result<TlsConfig, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(provider)
        // Certificate and hostname verification stay enabled.
        .disable_verification(false);
    let Some(path) = ca_file else {
        return Ok(builder.root_certs(RootCerts::WebPki).build());
    };
    let pem = std::fs::read(path)
        .map_err(|e| format!("TLS CA file {}: {e}", path.display()))?;
    let mut certs: Vec<Certificate<'static>> = webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .map(|der| Certificate::from_der(der.as_ref()))
        .collect();
    let public_count = certs.len();
    for item in ureq::tls::parse_pem(&pem) {
        match item {
            Ok(PemItem::Certificate(cert)) => certs.push(cert),
            Ok(_) => {}
            Err(e) => {
                return Err(format!(
                    "TLS CA file {}: invalid PEM: {e}",
                    path.display()
                ))
            }
        }
    }
    if certs.len() == public_count {
        return Err(format!(
            "TLS CA file {}: no CERTIFICATE PEM block found",
            path.display()
        ));
    }
    Ok(builder
        .root_certs(RootCerts::new_with_certs(&certs))
        .build())
}

/// Build an agent with TLS verification, no redirects, no proxy and a total
/// request timeout.
fn build_agent(timeout: Duration, ca_file: Option<&Path>) -> Result<ureq::Agent, String> {
    let tls = build_tls_config(ca_file)?;
    let config = ureq::config::Config::builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(timeout.min(Duration::from_secs(5))))
        .user_agent(USER_AGENT)
        .proxy(None)
        .build();
    Ok(config.new_agent())
}

/// Parameters for one outbound HTTP(S) request.
#[derive(Debug, Clone)]
pub struct OutboundRequest<'a> {
    pub method: &'a str,
    pub url: &'a str,
    /// `Some` sends a request body (even if empty); `None` sends no body.
    pub body: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub accept: Option<&'a str>,
    /// Additional request headers (names and values must already be valid).
    pub headers: &'a [(&'a str, &'a str)],
    /// Total budget for resolve + connect + TLS handshake + send + receive.
    pub timeout: Duration,
    /// Optional extra trusted CA PEM file (in addition to public roots).
    pub ca_file: Option<&'a Path>,
    /// Maximum response body size in bytes.
    pub max_response_bytes: u64,
}

/// Raw response from an outbound request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundResponse {
    pub status: u16,
    pub body: String,
    pub content_type: Option<String>,
    /// All response headers; names are lower-cased, repeated headers joined
    /// with `", "`.
    pub headers: BTreeMap<String, String>,
}

fn rustls_error_of<'a>(err: &'a (dyn std::error::Error + 'static)) -> Option<&'a rustls::Error> {
    if let Some(e) = err.downcast_ref::<rustls::Error>() {
        return Some(e);
    }
    // `io::Error::source()` delegates to the inner error instead of returning
    // it, so inspect the wrapped custom error explicitly (rustls wraps
    // handshake/certificate errors in `io::ErrorKind::InvalidData`).
    if let Some(io) = err.downcast_ref::<std::io::Error>() {
        if let Some(inner) = io.get_ref() {
            if let Some(e) = rustls_error_of(inner) {
                return Some(e);
            }
        }
    }
    None
}

fn find_rustls_error<'a>(
    err: &'a (dyn std::error::Error + 'static),
) -> Option<&'a rustls::Error> {
    if let Some(e) = rustls_error_of(err) {
        return Some(e);
    }
    let mut source = err.source();
    while let Some(s) = source {
        if let Some(e) = rustls_error_of(s) {
            return Some(e);
        }
        source = s.source();
    }
    None
}

fn describe_rustls_error(err: &rustls::Error, host: &str) -> String {
    use rustls::CertificateError;
    match err {
        rustls::Error::InvalidCertificate(cert_err) => match cert_err {
            CertificateError::UnknownIssuer => format!(
                "TLS certificate verification failed for '{host}': unknown certificate issuer \
                 (certificate is self-signed or not trusted by the configured CA roots; \
                 set {TLS_CA_FILE_ENV} to trust a private CA)"
            ),
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                format!(
                    "TLS certificate verification failed: hostname mismatch (certificate is not valid for '{host}')"
                )
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                format!("TLS certificate verification failed for '{host}': certificate has expired")
            }
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                format!(
                    "TLS certificate verification failed for '{host}': certificate is not yet valid"
                )
            }
            CertificateError::Revoked => {
                format!("TLS certificate verification failed for '{host}': certificate was revoked")
            }
            CertificateError::BadEncoding => {
                format!("TLS certificate verification failed for '{host}': bad certificate encoding")
            }
            CertificateError::Other(inner) => {
                format!("TLS certificate verification failed for '{host}': {inner}")
            }
            other => format!("TLS certificate verification failed for '{host}': {other:?}"),
        },
        rustls::Error::AlertReceived(alert) => match alert {
            rustls::AlertDescription::UnknownCA => format!(
                "TLS certificate verification failed for '{host}': peer reported unknown CA"
            ),
            rustls::AlertDescription::BadCertificate => format!(
                "TLS handshake failed for '{host}': peer rejected the certificate (bad certificate)"
            ),
            other => format!("TLS handshake failed for '{host}': alert received: {other:?}"),
        },
        other => format!("TLS error for '{host}': {other}"),
    }
}

/// Translate a `ureq` error into a clear, host-aware message, preferring the
/// underlying rustls certificate error when one is present.
pub fn describe_error(err: ureq::Error, host: &str) -> String {
    match &err {
        ureq::Error::Rustls(e) => describe_rustls_error(e, host),
        ureq::Error::Io(io) => {
            if let Some(e) = find_rustls_error(io) {
                describe_rustls_error(e, host)
            } else {
                format!("network error for '{host}': {io}")
            }
        }
        ureq::Error::Timeout(t) => format!("request to '{host}' timed out ({t})"),
        ureq::Error::HostNotFound => format!("resolve '{host}': host not found"),
        ureq::Error::ConnectionFailed => format!("connect '{host}': connection failed"),
        ureq::Error::BadUri(e) => format!("invalid URL: {e}"),
        ureq::Error::Http(e) => format!("invalid HTTP request: {e}"),
        ureq::Error::Protocol(e) => format!("HTTP protocol error for '{host}': {e}"),
        ureq::Error::BodyExceedsLimit(limit) => {
            format!("response body from '{host}' exceeds the {limit}-byte limit")
        }
        ureq::Error::Tls(msg) => format!("TLS error for '{host}': {msg}"),
        other => {
            if let Some(e) = find_rustls_error(other) {
                describe_rustls_error(e, host)
            } else {
                format!("request to '{host}' failed: {other}")
            }
        }
    }
}

/// Validate the method token before passing it to the HTTP client.
fn validate_method(method: &str) -> Result<String, String> {
    let m = method.to_ascii_uppercase();
    if m.is_empty()
        || !m
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b == b'_' || b == b'-')
    {
        return Err(format!("invalid HTTP method '{method}'"));
    }
    Ok(m)
}

fn run_request<B: AsSendBody>(
    agent: &ureq::Agent,
    request: Result<Request<B>, ureq::http::Error>,
    host: &str,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let request = request.map_err(|e| format!("invalid request for '{host}': {e}"))?;
    agent.run(request).map_err(|e| describe_error(e, host))
}

/// Perform one outbound HTTP(S) request with real TLS verification.
pub fn send(req: &OutboundRequest<'_>) -> Result<OutboundResponse, String> {
    let method = validate_method(req.method)?;
    let url = normalize_http_url(req.url)?;
    let uri: Uri = url
        .parse()
        .map_err(|e| format!("invalid URL '{url}': {e}"))?;
    let host = uri.host().unwrap_or("").trim_matches(['[', ']']).to_string();
    let agent = build_agent(req.timeout, req.ca_file)?;

    let mut builder = Request::builder().method(method.as_str()).uri(&uri);
    if let Some(accept) = req.accept {
        builder = builder.header("Accept", accept);
    }
    if let Some(ct) = req.content_type {
        builder = builder.header("Content-Type", ct);
    }
    for (name, value) in req.headers {
        builder = builder.header(*name, *value);
    }

    let response = match req.body {
        Some(body) => run_request(&agent, builder.body(body.to_string()), &host)?,
        None => run_request(&agent, builder.body(()), &host)?,
    };
    let status = response.status().as_u16();
    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in response.headers() {
        let key = name.as_str().to_ascii_lowercase();
        let val = String::from_utf8_lossy(value.as_bytes()).into_owned();
        headers
            .entry(key)
            .and_modify(|existing| {
                existing.push_str(", ");
                existing.push_str(&val);
            })
            .or_insert(val);
    }
    let content_type = headers.get("content-type").cloned();
    let mut body = response.into_body();
    let text = body
        .with_config()
        .limit(req.max_response_bytes)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|e| describe_error(e, &host))?;
    Ok(OutboundResponse {
        status,
        body: text,
        content_type,
        headers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_url_accepts_http_https_and_rejects_bad_input() {
        assert_eq!(
            normalize_http_url("  HTTP://Example.COM:8080/a?b=1  ").unwrap(),
            "http://Example.COM:8080/a?b=1"
        );
        assert_eq!(
            normalize_http_url("https://localhost:4443/base").unwrap(),
            "https://localhost:4443/base"
        );
        assert_eq!(
            normalize_http_url("https://[::1]:8443/hook").unwrap(),
            "https://[::1]:8443/hook"
        );
        for bad in [
            "",
            "ftp://example.com/x",
            "ws://example.com/x",
            "example.com/x",
            "http://",
            "https:///path",
            "http:///path",
            "http://user:pass@example.com/",
            "http://example.com:abc/",
            "http://example.com:/",
            "http://example.com:99999/",
            "http://[::1]:abc/",
            "http://[::1/",
            "http://example.com/a#frag",
            "http://example.com/a b",
            "http://example.com/\r\nX: y",
            "http://example.com\\@evil/",
        ] {
            assert!(normalize_http_url(bad).is_err(), "expected rejection: {bad:?}");
        }
        let err = normalize_http_url("ftp://example.com/x").unwrap_err();
        assert!(err.contains("unsupported URL scheme 'ftp'"), "{err}");
        let err = normalize_http_url("http://user:pass@example.com/").unwrap_err();
        assert!(err.contains("userinfo"), "{err}");
        let long = format!("http://example.com/{}", "a".repeat(MAX_URL_LEN));
        assert!(normalize_http_url(&long).unwrap_err().contains("longer than"));
    }

    #[test]
    fn missing_ca_file_is_a_clear_error() {
        let missing = std::env::temp_dir().join("openstage-missing-ca-does-not-exist.pem");
        let err = build_tls_config(Some(&missing)).unwrap_err();
        assert!(err.contains("TLS CA file"), "{err}");
        let lower = err.to_ascii_lowercase();
        assert!(
            lower.contains("no such file") || lower.contains("cannot find") || lower.contains("os error 2"),
            "{err}"
        );
    }

    #[test]
    fn invalid_method_is_rejected() {
        assert_eq!(validate_method("get").unwrap(), "GET");
        assert_eq!(validate_method("DELETE").unwrap(), "DELETE");
        assert!(validate_method("").is_err());
        assert!(validate_method("GET ").is_err());
        assert!(validate_method("GE T").is_err());
        assert!(validate_method("GET\r\n").is_err());
    }
}
