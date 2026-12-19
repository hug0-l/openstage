use openstage_core::automation::App;
use openstage_core::http;
use openstage_core::latency::LatencyGovernor;
use openstage_core::{Document, fnv1a64};

const SAMPLE: &str = r#"<document version="4">
  <assets><asset name="Logo" unique_id="s1" type="shot" media-type="9" created_for_layer="1" /></assets>
  <shots><shot unique_id="s1" /></shots>
</document>"#;

#[test]
fn state_routes_return_own_schema() {
    let mut app = App::new();
    assert_eq!(http::route(&app, &LatencyGovernor::new(100.0), "GET", "/api/v1/state/latency", "s", "k", 1, false, None).0, 409);
    let doc = Document::from_wcst_str(SAMPLE).unwrap();
    app.open_document("demo", doc);
    let gov = LatencyGovernor::new(100.0);

    let (st, body) = http::route(&app, &gov, "GET", "/api/v1/state/latency?x=1", "sid-1", "key-1", 12345, false, None);
    assert_eq!(st, 200);
    assert_eq!(body["sessionId"], "sid-1");
    assert_eq!(body["sessionKey"], "key-1");
    assert_eq!(body["qpcTimestamp"], 12345);
    assert_eq!(body["targetLatencyMs"], 100.0);
    assert!(body["liveShots"].is_array());

    let (st, body) = http::route(&app, &gov, "GET", "/api/v1/state/streaming", "sid-1", "key-1", 0, true, None);
    assert_eq!(st, 200);
    assert_eq!(body["streaming"], true);
    assert_eq!(body["sessionId"], "sid-1");

    let (st, body) = http::route(&app, &gov, "GET", "/api/v1/state/speedtest", "sid-1", "key-1", 0, false, None);
    assert_eq!(st, 200);
    assert_eq!(body["state"], "unconfigured");
    let (_, body) = http::route(&app, &gov, "GET", "/api/v1/state/speedtest", "sid-1", "key-1", 0, false, Some("rtmp://127.0.0.1/live"));
    assert_eq!(body["state"], "idle");
    assert_eq!(body["relayEndpoint"], "rtmp://127.0.0.1/live");

    // outputs state (own member set): defaults -> idle, then reflect broadcast/record toggles
    let (st, body) = http::route(&app, &gov, "GET", "/api/v1/state/outputs", "s", "k", 0, false, None);
    assert_eq!(st, 200);
    assert_eq!(body["broadcast"], false);
    assert_eq!(body["recordToDisk"], false);
    assert_eq!(body["recordingCount"], 0);
    app.outputs.add_destination("rtmp://127.0.0.1/live");
    app.outputs.start_broadcast("rtmp://127.0.0.1/live").unwrap();
    app.outputs.set_recording_path("/tmp/rec.mp4");
    assert_eq!(app.outputs.toggle_record(1000), true);
    let (_, body) = http::route(&app, &gov, "GET", "/api/v1/state/outputs", "s", "k", 0, false, None);
    assert_eq!(body["broadcast"], true);
    assert_eq!(body["activeDestination"], "rtmp://127.0.0.1/live");
    assert_eq!(body["recordToDisk"], true);
    assert_eq!(body["activeRecording"]["path"], "/tmp/rec.mp4");
    assert_eq!(body["activeRecording"]["startedMs"], 1000);
    assert_eq!(body["recordingCount"], 1);

    let (st, body) = http::route(&app, &gov, "GET", "/api/v1/stats.json", "s", "k", 0, false, None);
    assert_eq!(st, 200);
    assert_eq!(body["document"]["shots"], 1);
    assert_eq!(body["layers"].as_array().unwrap().len(), 5);

    assert_eq!(http::route(&app, &gov, "GET", "/api/v1/nope", "s", "k", 0, false, None).0, 404);
    assert_eq!(http::route(&app, &gov, "POST", "/api/v1/stats.json", "s", "k", 0, false, None).0, 405);
}

#[test]
fn fnv_vectors() {
    assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
    assert_eq!(fnv1a64(b"foobar"), 0x85944171f73967e8);
}
