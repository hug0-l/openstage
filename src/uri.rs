//! URL-scheme dispatch (cleanroom-spec decision WC-Q-10, OSS scope):
//! `openstage://<command>[?key=value&...]` strips the prefix and dispatches the
//! command name to the command registry.  The documented original scripting
//! scheme `wirecast://<command>` is accepted with identical semantics.
//! Unknown schemes/commands are ignored without crashing.
//!
//! Product licensing is out of scope for OpenStage (OSS); there is no licence
//! URI scheme or licence command handling.
use crate::CommandRegistry;

/// Own scheme first, then the documented compatibility scheme.
const COMMAND_SCHEMES: [&str; 2] = ["openstage://", "wirecast://"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UriAction {
    Command { command: String, params: Vec<(String, String)> },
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
    UriAction::Unknown
}

/// Strip + dispatch a URI to the command registry.  Returns true only if a registered
/// command ran.  Unknown URIs return false (logged, never a crash).
pub fn dispatch(registry: &mut CommandRegistry, uri: &str) -> bool {
    match parse_uri(uri) {
        UriAction::Command { command, .. } => registry.trigger(&command),
        UriAction::Unknown => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wirecast_scheme_alias_and_no_licence_schemes() {
        assert_eq!(
            parse_uri("wirecast://cmd_switch_go"),
            UriAction::Command { command: "cmd_switch_go".into(), params: vec![] }
        );
        assert_eq!(parse_uri("openstage://cmd_switch_go"), UriAction::Command { command: "cmd_switch_go".into(), params: vec![] });
        // Licence schemes are not handled.
        assert_eq!(parse_uri("wirecast-license://abc123"), UriAction::Unknown);
        assert_eq!(parse_uri("openstage-license://SER-1"), UriAction::Unknown);
        assert_eq!(parse_uri("wirecast://"), UriAction::Unknown);
        assert_eq!(parse_uri("http://x"), UriAction::Unknown);
    }
}
