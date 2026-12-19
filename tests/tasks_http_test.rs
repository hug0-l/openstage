use openstage_core::http_server::{ServerConfig, ServerState};
use openstage_core::settings::Settings;
use serde_json::{json, Value};

fn body(resp: &openstage_core::http_server::ServerResponse) -> Value {
    serde_json::from_str(&resp.text()).unwrap_or(Value::Null)
}

#[test]
fn tasks_state_and_action_endpoints() {
    let mut state = ServerState::new(&Settings::default(), ServerConfig::default());

    // empty state
    let r = state.handle_request("GET", "/api/v1/state/tasks", &[]);
    assert_eq!(r.status, 200);
    assert_eq!(body(&r)["workers"].as_array().unwrap().len(), 0);

    // add a task
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/task",
        br#"{"action":"add","name":"TaskSRTSource","max_restarts":1}"#,
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(body(&r)["worker"]["state"], "Stopped");
    assert_eq!(body(&r)["worker"]["queue"], "::TaskSRTSource_queue");

    // duplicate rejected
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/task",
        br#"{"action":"add","name":"TaskSRTSource"}"#,
    );
    assert_eq!(r.status, 400);

    // start + heartbeat
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/task",
        br#"{"action":"start","name":"TaskSRTSource","pid":77}"#,
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(body(&r)["worker"]["state"], "Running");
    assert_eq!(body(&r)["worker"]["pid"], 77);
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/task",
        br#"{"action":"heartbeat","name":"TaskSRTSource"}"#,
    );
    assert_eq!(r.status, 200);

    // crash: auto-restart once (max_restarts=1), second crash is dead
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/task",
        br#"{"action":"crash","name":"TaskSRTSource"}"#,
    );
    assert_eq!(r.status, 200);
    assert_eq!(body(&r)["worker"]["restarts"], 1);
    assert_eq!(body(&r)["worker"]["state"], "Running");
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/task",
        br#"{"action":"crash","name":"TaskSRTSource"}"#,
    );
    assert_eq!(r.status, 200);
    assert_eq!(body(&r)["worker"]["state"], "Crashed");

    // state route reflects it
    let r = state.handle_request("GET", "/api/v1/state/tasks", &[]);
    assert_eq!(body(&r)["workers"][0]["state"], "Crashed");
    assert_eq!(body(&r)["running"], 0);

    // errors / method rules
    let r = state.handle_request("POST", "/api/v1/actions/task", br#"{"action":"nope","name":"x"}"#);
    assert_eq!(r.status, 400);
    let r = state.handle_request("POST", "/api/v1/actions/task", b"{bad");
    assert_eq!(r.status, 400);
    let r = state.handle_request("GET", "/api/v1/actions/task", &[]);
    assert_eq!(r.status, 405);
    assert_eq!(r.allow, Some("POST"));
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/task",
        br#"{"action":"check-timeouts"}"#,
    );
    assert_eq!(r.status, 200);
    assert_eq!(body(&r)["affected"], json!([]));
}
