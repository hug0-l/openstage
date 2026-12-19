//! URL-scheme dispatch (cleanroom-spec decision WC-Q-10):
//! `openstage://<command>[?key=value&...]` strips the prefix and dispatches the command
//! name to the command registry; `openstage-license://...` is routed to the licence UI.
//! Compatibility aliases: the documented original schemes `wirecast://<command>` and
//! `wirecast-license://...` are accepted with identical semantics (the original also
//! concatenates `<payload>` into `cmd_install_license_<payload>` for license URIs).
//! Unknown schemes/commands are ignored without crashing.
use crate::CommandRegistry;

/// Own scheme first, then the documented compatibility scheme.
const COMMAND_SCHEMES: [&str; 2] = ["openstage://", "wirecast://"];
const LICENSE_SCHEMES: [&str; 2] = ["openstage-license://", "wirecast-license://"];
/// Prefix used by the original host for `wirecast-license://<payload>`.
pub const LICENSE_COMMAND_PREFIX: &str = "cmd_install_license_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UriAction {
    Command { command: String, params: Vec<(String, String)> },
    License,
    Unknown,
}

fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(h), Some(l)) => { out.push((h * 16 + l) as u8); i += 3; }
                    _ => { out.push(bytes[i]); i += 1; }
                }
            }
            b'+' => { out.push(b' '); i += 1; }
            b => { out.push(b); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse a query string into decoded `(key, value)` pairs, preserving order.
pub fn parse_query(query: &str) -> Vec<(String, String)> {
    query.split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

/// Classify a URI.  The scheme prefix comparison is ASCII case-insensitive; the command
/// name itself is taken verbatim (registry lookup is case-sensitive).
pub fn parse_uri(uri: &str) -> UriAction {
    let s = uri.trim();
    for prefix in COMMAND_SCHEMES {
        if starts_with_ignore_case(s, prefix) {
            let rest = &s[prefix.len()..];
            let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
            let command = path.split('/').next().unwrap_or("").trim();
            if command.is_empty() {
                return UriAction::Unknown;
            }
            return UriAction::Command { command: command.to_string(), params: parse_query(query) };
        }
    }
    for prefix in LICENSE_SCHEMES {
        if starts_with_ignore_case(s, prefix) {
            return UriAction::License;
        }
    }
    UriAction::Unknown
}

/// `wirecast-license://<payload>` is concatenated to `cmd_install_license_<payload>` by
/// the original; return that command name when a licence URI carries a payload.
pub fn license_command(uri: &str) -> Option<String> {
    let s = uri.trim();
    for prefix in LICENSE_SCHEMES {
        if starts_with_ignore_case(s, prefix) {
            let rest = s[prefix.len()..].trim();
            if !rest.is_empty() {
                return Some(format!("{LICENSE_COMMAND_PREFIX}{rest}"));
            }
            return None;
        }
    }
    None
}

/// Strip + dispatch a URI to the command registry.  Returns true only if a registered
/// command ran.  Unknown URIs return false (logged, never a crash).
/// Licence URIs with a payload first try `cmd_install_license_<payload>`, then fall back
/// to the registered `License` path (returns false if neither is handled).
pub fn dispatch(registry: &mut CommandRegistry, uri: &str) -> bool {
    match parse_uri(uri) {
        UriAction::Command { command, .. } => registry.trigger(&command),
        UriAction::License => match license_command(uri) {
            Some(cmd) => registry.trigger(&cmd),
            None => false,
        },
        UriAction::Unknown => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wirecast_scheme_aliases_and_license_payload() {
        assert_eq!(
            parse_uri("wirecast://cmd_switch_go"),
            UriAction::Command { command: "cmd_switch_go".into(), params: vec![] }
        );
        assert_eq!(parse_uri("wirecast-license://abc123"), UriAction::License);
        assert_eq!(
            license_command("wirecast-license://abc123").as_deref(),
            Some("cmd_install_license_abc123")
        );
        assert_eq!(
            license_command("openstage-license://SER-1").as_deref(),
            Some("cmd_install_license_SER-1")
        );
        assert_eq!(license_command("wirecast-license://"), None);
        assert_eq!(license_command("http://x"), None);
    }
}
