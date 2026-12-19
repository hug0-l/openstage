//! Outbound webhook delivery (`POST /api/v1/webhooks/test`).
//!
//! Sends one JSON `POST` to a validated `http://` or `https://` endpoint with
//! the shared outbound client in [`crate::outbound`]: real TLS certificate and
//! hostname verification (public Mozilla roots plus optional
//! `OCSTAGE_TLS_CA_FILE`), a bounded total timeout, bounded request/response
//! sizes, and no redirect following. The URL is passed directly to the HTTP
//! client; it is never interpolated into a shell command line.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::outbound::{self, OutboundRequest};

/// HTTP route used to trigger one test webhook delivery.
pub const WEBHOOK_TEST_PATH: &str = "/api/v1/webhooks/test";
/// Total timeout for one webhook delivery attempt.
pub const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum response body retained as delivery metadata (64 KiB).
pub const WEBHOOK_MAX_RESPONSE_BYTES: u64 = 64 * 1024;
/// Maximum serialized request envelope accepted (32 KiB).
pub const WEBHOOK_MAX_REQUEST_BYTES: usize = 32 * 1024;
/// Maximum length of an event name.
pub const WEBHOOK_MAX_EVENT_LEN: usize = 128;
/// Default event name when the caller does not supply one.
pub const WEBHOOK_DEFAULT_EVENT: &str = "webhook.test";

/// Delivery settings for [`deliver`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookOptions {
    pub timeout: Duration,
    /// Optional extra trusted CA PEM file (in addition to public roots).
    pub ca_file: Option<PathBuf>,
    pub max_response_bytes: u64,
}

impl Default for WebhookOptions {
    fn default() -> Self {
        Self {
            timeout: WEBHOOK_TIMEOUT,
            ca_file: None,
            max_response_bytes: WEBHOOK_MAX_RESPONSE_BYTES,
        }
    }
}

impl WebhookOptions {
    /// Production defaults: 10 s timeout, `OCSTAGE_TLS_CA_FILE` if set,
    /// 64 KiB response-body limit.
    pub fn from_env() -> Self {
        Self {
            ca_file: outbound::env_ca_file(),
            ..Self::default()
        }
    }
}

/// Result metadata of one webhook delivery attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDelivery {
    pub url: String,
    pub event: String,
    /// `true` only when the endpoint answered with a 2xx status.
    pub delivered: bool,
    /// Upstream HTTP status (including non-2xx and 3xx); `None` when no
    /// response was received (DNS/TCP/TLS/timeout error).
    pub status: Option<u16>,
    pub content_type: Option<String>,
    /// Response headers, lower-cased names, repeated values joined with `", "`.
    pub headers: BTreeMap<String, String>,
    pub response_body: String,
    pub error: Option<String>,
    pub duration_ms: u64,
}

impl WebhookDelivery {
    pub fn to_json(&self) -> Value {
        json!({
            "delivered": self.delivered,
            "url": self.url,
            "event": self.event,
            "status": self.status,
            "contentType": self.content_type,
            "responseHeaders": self.headers,
            "responseBody": self.response_body,
            "error": self.error,
            "durationMs": self.duration_ms,
            "redirectsFollowed": false,
        })
    }
}

/// Capability description for `GET /api/v1/webhooks`.
pub fn capabilities_json() -> Value {
    json!({
        "endpoints": [WEBHOOK_TEST_PATH],
        "method": "POST",
        "requestFields": {
            "url": "required http:// or https:// URL",
            "event": format!("optional event name ({WEBHOOK_MAX_EVENT_LEN} max chars: A-Z a-z 0-9 . _ : / -); default \"{WEBHOOK_DEFAULT_EVENT}\""),
            "payload": "optional JSON value forwarded inside the envelope",
        },
        "envelope": {
            "event": "event name",
            "service": "openstage",
            "timestampMs": "Unix epoch milliseconds",
            "payload": "caller payload or {}",
        },
        "timeoutSecs": WEBHOOK_TIMEOUT.as_secs(),
        "maxRequestBytes": WEBHOOK_MAX_REQUEST_BYTES,
        "maxResponseBytes": WEBHOOK_MAX_RESPONSE_BYTES,
        "redirects": "not-followed",
        "tlsCaFileEnv": outbound::TLS_CA_FILE_ENV,
        "tlsRoots": "Mozilla public roots (webpki-roots) plus optional extra CA PEM from OCSTAGE_TLS_CA_FILE",
        "persistence": "none (stateless test delivery)",
    })
}

fn validate_event(event: Option<&str>) -> Result<String, String> {
    let Some(raw) = event else {
        return Ok(WEBHOOK_DEFAULT_EVENT.to_string());
    };
    let e = raw.trim();
    if e.is_empty() || e.len() > WEBHOOK_MAX_EVENT_LEN {
        return Err(format!(
            "webhook: 'event' must be 1..={WEBHOOK_MAX_EVENT_LEN} characters"
        ));
    }
    if !e
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'-'))
    {
        return Err(
            "webhook: 'event' may only contain ASCII letters, digits and . _ : / -".into(),
        );
    }
    Ok(e.to_string())
}

/// Build the JSON envelope posted to the endpoint.
pub fn envelope(event: &str, payload: Option<&Value>) -> Value {
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0);
    json!({
        "event": event,
        "service": "openstage",
        "timestampMs": timestamp_ms,
        "payload": payload.cloned().unwrap_or_else(|| json!({})),
    })
}

/// Deliver one JSON webhook `POST`.
///
/// Returns `Err` only for invalid input (URL, event name, oversized envelope).
/// Transport and HTTP failures are reported as `Ok(WebhookDelivery)` with
/// `delivered = false`, the upstream status/headers/body when available and a
/// descriptive `error`. Redirects (3xx) are never followed and count as failed
/// deliveries.
pub fn deliver(
    url: &str,
    event: Option<&str>,
    payload: Option<&Value>,
    options: &WebhookOptions,
) -> Result<WebhookDelivery, String> {
    let url = outbound::normalize_http_url(url).map_err(|e| format!("webhook: {e}"))?;
    let event = validate_event(event)?;
    let body = serde_json::to_string(&envelope(&event, payload))
        .map_err(|e| format!("webhook: serialize payload: {e}"))?;
    if body.len() > WEBHOOK_MAX_REQUEST_BYTES {
        return Err(format!(
            "webhook: serialized payload is {} bytes (max {WEBHOOK_MAX_REQUEST_BYTES})",
            body.len()
        ));
    }
    let extra_headers = [("X-OpenStage-Event", event.as_str())];
    let req = OutboundRequest {
        method: "POST",
        url: &url,
        body: Some(&body),
        content_type: Some("application/json"),
        accept: Some("application/json"),
        headers: &extra_headers,
        timeout: options.timeout,
        ca_file: options.ca_file.as_deref(),
        max_response_bytes: options.max_response_bytes,
    };
    let started = Instant::now();
    let response = outbound::send(&req);
    let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    match response {
        Ok(resp) => {
            let delivered = (200..300).contains(&resp.status);
            let error = if delivered {
                None
            } else if (300..400).contains(&resp.status) {
                Some(format!(
                    "webhook: endpoint returned redirect HTTP {} (redirects are not followed)",
                    resp.status
                ))
            } else {
                Some(format!(
                    "webhook: endpoint returned HTTP {}",
                    resp.status
                ))
            };
            Ok(WebhookDelivery {
                url,
                event,
                delivered,
                status: Some(resp.status),
                content_type: resp.content_type,
                headers: resp.headers,
                response_body: resp.body,
                error,
                duration_ms,
            })
        }
        Err(e) => Ok(WebhookDelivery {
            url,
            event,
            delivered: false,
            status: None,
            content_type: None,
            headers: BTreeMap::new(),
            response_body: String::new(),
            error: Some(format!("webhook: {e}")),
            duration_ms,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_validation_rejects_bad_urls_and_events() {
        let opts = WebhookOptions::default();
        for bad in [
            "",
            "ftp://example.invalid/hook",
            "file:///etc/passwd",
            "not-a-url",
            "http://",
            "http://user:pass@example.invalid/",
        ] {
            let err = deliver(bad, None, None, &opts).unwrap_err();
            assert!(err.starts_with("webhook: "), "{err}");
        }
        for bad_event in ["", "   ", "a b", "evt\r\nX: y", "événement"] {
            let err = deliver("http://127.0.0.1:1/hook", Some(bad_event), None, &opts).unwrap_err();
            assert!(err.contains("'event'"), "{err}");
        }
        let too_long = "a".repeat(WEBHOOK_MAX_EVENT_LEN + 1);
        assert!(deliver("http://127.0.0.1:1/hook", Some(&too_long), None, &opts)
            .unwrap_err()
            .contains("'event'"));
    }

    #[test]
    fn envelope_contains_event_service_timestamp_and_payload() {
        let env = envelope("test.event", Some(&json!({"hello": "world"})));
        assert_eq!(env["event"], "test.event");
        assert_eq!(env["service"], "openstage");
        assert_eq!(env["payload"]["hello"], "world");
        assert!(env["timestampMs"].as_u64().unwrap() > 0);
        let env = envelope("x", None);
        assert_eq!(env["payload"], json!({}));
    }

    #[test]
    fn oversized_payload_is_rejected_before_any_request() {
        let opts = WebhookOptions::default();
        let big = json!({ "blob": "x".repeat(WEBHOOK_MAX_REQUEST_BYTES) });
        let err = deliver("http://127.0.0.1:1/hook", None, Some(&big), &opts).unwrap_err();
        assert!(err.contains("max"), "{err}");
    }

    #[test]
    fn capabilities_advertise_endpoint_limits_and_env() {
        let c = capabilities_json();
        assert_eq!(c["endpoints"][0], WEBHOOK_TEST_PATH);
        assert_eq!(c["timeoutSecs"], 10);
        assert_eq!(c["maxResponseBytes"], 65536);
        assert_eq!(c["redirects"], "not-followed");
        assert_eq!(c["tlsCaFileEnv"], "OCSTAGE_TLS_CA_FILE");
    }
}
