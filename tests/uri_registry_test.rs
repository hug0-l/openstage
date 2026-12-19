use openstage_core::uri::{dispatch, parse_query, parse_uri, UriAction};
use openstage_core::CommandRegistry;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[test]
fn uri_parsing() {
    assert_eq!(
        parse_uri("openstage://cmd_switch_go"),
        UriAction::Command { command: "cmd_switch_go".into(), params: vec![] }
    );
    assert_eq!(
        parse_uri("OPENSTAGE://cmd_switch_go?layer=2&name=Hello+World%21&flag"),
        UriAction::Command {
            command: "cmd_switch_go".into(),
            params: vec![
                ("layer".into(), "2".into()),
                ("name".into(), "Hello World!".into()),
                ("flag".into(), "".into()),
            ],
        }
    );
    // documented original scripting scheme is accepted as a compatibility alias
    assert_eq!(
        parse_uri("wirecast://cmd_switch_go"),
        UriAction::Command { command: "cmd_switch_go".into(), params: vec![] }
    );
    // licence schemes were removed from the OSS build: they are unknown, not dispatched
    assert_eq!(parse_uri("openstage-license://status"), UriAction::Unknown);
    assert_eq!(parse_uri("wirecast-license://abc"), UriAction::Unknown);
    assert_eq!(parse_uri("openstage://"), UriAction::Unknown);
    assert_eq!(parse_uri("http://example.invalid/cmd"), UriAction::Unknown);
    assert_eq!(parse_query("a=1&b=two+words"), vec![("a".into(), "1".into()), ("b".into(), "two words".into())]);
}

#[test]
fn uri_dispatch_unknown_is_noop() {
    let mut reg = CommandRegistry::new();
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    reg.register("cmd_switch_go", move || { n2.fetch_add(1, Ordering::SeqCst); });
    assert!(dispatch(&mut reg, "openstage://cmd_switch_go"));
    assert!(!dispatch(&mut reg, "openstage://cmd_missing"));
    assert!(dispatch(&mut reg, "wirecast://cmd_switch_go"));
    assert_eq!(n.load(Ordering::SeqCst), 2);

    // No licensing URI behaviour: even a registered prefix name is not reached via
    // the old licence schemes.
    let m = Arc::new(AtomicUsize::new(0));
    let m2 = m.clone();
    reg.register("cmd_install_license_SER123", move || { m2.fetch_add(1, Ordering::SeqCst); });
    assert!(!dispatch(&mut reg, "wirecast-license://SER123"));
    assert!(!dispatch(&mut reg, "openstage-license://SER123"));
    assert_eq!(m.load(Ordering::SeqCst), 0);
}
