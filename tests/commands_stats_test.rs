use openstage_core::http_server::{ServerConfig, ServerState};
use openstage_core::settings::Settings;
use openstage_core::stats::effective_point_count;
use serde_json::{json, Value};

fn new_state() -> ServerState {
    ServerState::new(&Settings::default(), ServerConfig::default())
}

fn percent_encode_all(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn post_json(state: &mut ServerState, path: &str, body: Value) -> (u16, Value) {
    let resp = state.handle_request("POST", path, body.to_string().as_bytes());
    let v: Value = serde_json::from_str(&resp.text()).unwrap_or(Value::Null);
    (resp.status, v)
}

#[test]
fn command_registry_preloaded_and_commands_endpoint() {
    let mut state = new_state();
    assert_eq!(state.commands.len(), 679);
    let resp = state.handle_request("GET", "/api/v1/commands", &[]);
    assert_eq!(resp.status, 200);
    let v: Value = serde_json::from_str(&resp.text()).unwrap();
    assert_eq!(v["count"], 679);
    let names = v["names"].as_array().unwrap();
    assert_eq!(names.len(), 679);
    assert!(names.iter().any(|n| n == "cmd_switch_go"));
    assert!(names.iter().any(|n| n == "cmd_toggle_autolive"));
    assert!(names.iter().any(|n| n == "cmd_main_go_"));
    assert!(names.iter().any(|n| n == "cmd_playlist_loop"));
    assert_eq!(state.handle_request("POST", "/api/v1/commands", &[]).status, 405);
    assert_eq!(state.handle_request("GET", "/api/v1/commands", &[]).status, 200);
}

#[test]
fn command_action_mutates_document_and_playback() {
    let mut state = new_state();
    {
        let doc = &mut state.app.documents[0];
        let idx = doc.add_shot_with_media(3, "clip.png");
        doc.preview[2] = Some(idx);
    }
    // switch go -> go on the active/preview layer (Normal = layer index 2)
    let (st, v) = post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_go_normal_layer"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["executed"], true);
    assert_eq!(v["registered"], true);
    assert_eq!(v["command"], "cmd_go_normal_layer");
    let (st, v) = post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_switch_go"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(state.app.documents[0].live[2], Some(0));

    // autolive toggle
    assert_eq!(state.app.documents[0].auto_live, false);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_toggle_autolive"}));
    assert_eq!(state.app.documents[0].auto_live, true);
    assert_eq!(state.last_command.as_deref(), Some("cmd_toggle_autolive"));
    assert!(state.last_invoked_ms.is_some());

    // transition speed commands (prefix-resolved specimen command names)
    let (st, v) = post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_main_go_fast"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(state.app.documents[0].transition_speed, "fast");
    let (st, _) = post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_main_go_slowest"}));
    assert_eq!(st, 200);
    assert_eq!(state.app.documents[0].transition_speed, "slowest");
    assert_eq!(post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_main_go_warp"})).0, 404);

    // transport / loop / captions / step
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_play_all"}));
    assert!(state.playback.playing && !state.playback.paused);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_playpause_toggle"}));
    assert!(!state.playback.playing && state.playback.paused);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_playpause_toggle"}));
    assert!(state.playback.playing && !state.playback.paused);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_pause_all"}));
    assert!(!state.playback.playing && state.playback.paused);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_playlist_next"}));
    assert_eq!(state.playback.step, 1);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_playlist_previous"}));
    assert_eq!(state.playback.step, 0);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_playlist_loop"}));
    assert!(state.playback.loop_playlist);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_playlist_loop_shot_"}));
    assert!(state.playback.loop_shot);
    post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_live_captions_help"}));
    assert!(state.playback.captions);

    // state JSON (object form) exposes playback + command state
    let resp = state.handle_request("GET", "/api/v1/stats.json", &[]);
    assert_eq!(resp.status, 200);
    let stats: Value = serde_json::from_str(&resp.text()).unwrap();
    assert_eq!(stats["document"]["title"], "OpenStage");
    assert_eq!(stats["playback"]["paused"], true);
    assert_eq!(stats["playback"]["loop"], true);
    assert_eq!(stats["playback"]["loopShot"], true);
    assert_eq!(stats["playback"]["captions"], true);
    assert_eq!(stats["playback"]["step"], 0);
    assert_eq!(stats["playback"]["activeLayer"], 2);
    assert_eq!(stats["commands"]["registered"], 679);
    assert_eq!(stats["commands"]["lastCommand"], "cmd_live_captions_help");

    // unknown / malformed commands
    let (st, v) = post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_does_not_exist"}));
    assert_eq!(st, 404, "{v}");
    assert_eq!(v["registered"], false);
    assert_eq!(v["executed"], false);
    assert_eq!(post_json(&mut state, "/api/v1/actions/command", json!({})).0, 400);
    assert_eq!(post_json(&mut state, "/api/v1/actions/command", json!({"name": ""})).0, 400);
    assert_eq!(state.handle_request("POST", "/api/v1/actions/command", b"{bad").status, 400);

    // unmapped registered command is still accepted and recorded
    let (st, v) = post_json(&mut state, "/api/v1/actions/command", json!({"name": "cmd_about_box"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(state.last_command.as_deref(), Some("cmd_about_box"));
}

#[test]
fn uri_dispatch_uses_preloaded_registry() {
    let mut state = new_state();
    assert!(state.dispatch_uri("openstage://cmd_toggle_autolive"));
    assert!(state.app.documents[0].auto_live);
    assert!(state.dispatch_uri("wirecast://cmd_toggle_autolive?ignored=1"));
    assert!(!state.app.documents[0].auto_live);
    assert!(state.dispatch_uri("wirecast://cmd_playlist_loop"));
    assert!(state.playback.loop_playlist);
    assert!(state.dispatch_uri("openstage://cmd_main_go_fastest"));
    assert_eq!(state.app.documents[0].transition_speed, "fastest");
    assert!(!state.dispatch_uri("openstage://cmd_not_in_inventory"));
    assert!(!state.dispatch_uri("wirecast-license://SER123"));
    assert!(!state.dispatch_uri("openstage-license://anything"));
    assert_eq!(state.last_command.as_deref(), Some("cmd_main_go_fastest"));
}

#[test]
fn legend_endpoint_lists_system_and_outputs() {
    let mut state = new_state();
    let resp = state.handle_request("GET", "/api/v1/stats/legend.json", &[]);
    assert_eq!(resp.status, 200);
    let v: Value = serde_json::from_str(&resp.text()).unwrap();
    assert_eq!(v["system"], json!(["cpu", "memory"]));
    assert_eq!(v["outputs"], json!([]));
    assert!(v["names"]["cpu"].is_string());
    assert!(v["names"]["memory"].is_string());

    // adding a destination exposes a live output with its 20 stats
    post_json(&mut state, "/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://studio/primary"}));
    post_json(&mut state, "/api/v1/actions/output", json!({"action": "iso-toggle"}));
    let args = percent_encode_all(&json!({"doc_id": 1}).to_string());
    let resp = state.handle_request("GET", &format!("/api/v1/stats/legend.json?args={args}"), &[]);
    assert_eq!(resp.status, 200);
    let v: Value = serde_json::from_str(&resp.text()).unwrap();
    let outs = v["outputs"].as_array().unwrap();
    assert_eq!(outs.len(), 2);
    assert_eq!(outs[0]["id"], "1");
    assert_eq!(outs[0]["stats"].as_array().unwrap().len(), 20);
    assert_eq!(outs[0]["stats"][0], "o1_document_fps");
    assert_eq!(outs[1]["id"], "iso");
    assert_eq!(outs[1]["stats"].as_array().unwrap().len(), 4);
    assert_eq!(v["names"]["1"], "rtmp://studio/primary");
    assert_eq!(v["names"]["o1_document_fps"], "FPS");

    // invalid args -> 400
    assert_eq!(state.handle_request("GET", "/api/v1/stats/legend.json?args=notjson", &[]).status, 400);
    assert_eq!(state.handle_request("POST", "/api/v1/stats/legend.json", &[]).status, 405);
}

#[test]
fn stats_args_returns_specimen_curve_array_and_plain_keeps_object() {
    let mut state = new_state();
    post_json(&mut state, "/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://studio/primary"}));
    post_json(&mut state, "/api/v1/actions/output", json!({"action": "start-broadcast", "destination": "rtmp://studio/primary"}));
    // several requests so the ring has real samples
    for _ in 0..3 {
        let _ = state.handle_request("GET", "/api/v1/state/latency", &[]);
    }
    let args = json!({
        "requested_stats_ids": ["cpu", "memory", "o1_document_fps", "o1_packets_sent", "not_a_stat"],
        "time_utc_sec": 0,
        "duration_sec": 5,
        "resample": 100,
        "doc_id": 0
    })
    .to_string();
    let resp = state.handle_request("GET", &format!("/api/v1/stats.json?args={}", percent_encode_all(&args)), &[]);
    assert_eq!(resp.status, 200, "{}", resp.text());
    let arr: Value = serde_json::from_str(&resp.text()).unwrap();
    let arr = arr.as_array().expect("args response is a JSON array");
    assert_eq!(arr.len(), 4, "unknown stat id skipped: {arr:?}");
    assert_eq!(effective_point_count(5, 100).unwrap(), 5);
    for curve in arr {
        for key in ["id", "time_span_usec", "points", "units", "range_max"] {
            assert!(curve.get(key).is_some(), "curve missing {key}: {curve}");
        }
        let span = curve["time_span_usec"].as_array().unwrap();
        assert_eq!(span.len(), 3);
        assert_eq!(span[2], 1_000_000);
        assert_eq!(span[1].as_i64().unwrap() - span[0].as_i64().unwrap(), 5_000_000);
        let points = curve["points"].as_array().unwrap();
        assert_eq!(points.len(), 5);
        for p in points {
            assert_eq!(p.as_array().unwrap().len(), 2);
            assert!(p[0].as_i64().is_some());
            assert!(p[1].as_f64().is_some());
        }
        assert!(curve["range_max"].as_i64().unwrap() >= 1);
    }
    let cpu = &arr[0];
    assert_eq!(cpu["id"], "cpu");
    assert_eq!(cpu["units"], "%");
    assert_eq!(cpu["range_max"], 100);
    let cpu_last = cpu["points"][4][1].as_f64().unwrap();
    assert!(cpu_last > 0.0, "real request workload sample expected, got {cpu_last}");
    let mem = &arr[1];
    assert_eq!(mem["units"], "GB");
    assert!(mem["points"][4][1].as_f64().unwrap() > 0.0);
    let fps = &arr[2];
    assert_eq!(fps["units"], "fps");
    assert_eq!(fps["range_max"], 60);
    // Samples fall into the latest 1 s bucket of the 5 s window.
    assert_eq!(fps["points"][4][1], 30.0);
    let packets = &arr[3];
    assert_eq!(packets["units"], "packets");
    assert!(packets["points"][4][1].as_f64().unwrap() > 0.0);

    // invalid duration / resample -> 400
    for bad in [
        json!({"requested_stats_ids": ["cpu"], "duration_sec": 0}),
        json!({"requested_stats_ids": ["cpu"], "duration_sec": 86401}),
        json!({"requested_stats_ids": ["cpu"], "resample": 0}),
    ] {
        let args = percent_encode_all(&bad.to_string());
        assert_eq!(state.handle_request("GET", &format!("/api/v1/stats.json?args={args}"), &[]).status, 400);
    }
    assert_eq!(state.handle_request("GET", "/api/v1/stats.json?args=notjson", &[]).status, 400);

    // Without args the existing OpenStage object document is preserved.
    let resp = state.handle_request("GET", "/api/v1/stats.json", &[]);
    assert_eq!(resp.status, 200);
    let obj: Value = serde_json::from_str(&resp.text()).unwrap();
    assert!(obj.is_object());
    assert_eq!(obj["document"]["title"], "OpenStage");
    assert_eq!(obj["layers"][0], "Title");
    assert!(obj["playback"].is_object());
    assert_eq!(obj["commands"]["registered"], 679);
    assert_eq!(state.handle_request("POST", "/api/v1/stats.json", &[]).status, 405);
}
