//! Web GUI action endpoints (`POST /api/v1/actions/*`).
//!
//! OpenStage-owned request/response schema (see `docs/http-api.md`). Every
//! successful response is a JSON object with `"ok": true`, `"action"` and the
//! resulting state (`stats` and/or `outputs`). Errors are `{"error": "..."}`
//! with a 4xx status: `400` malformed request, `404` unknown endpoint / file /
//! layer, `409` state conflict (e.g. starting a broadcast to an unknown
//! destination, or a duplicate destination).
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::automation::App;
use crate::document::{Document, TRANSITION_SPEEDS};
use crate::http::{stats_json, state_outputs};
use crate::transition::speed_duration_ms;

/// Common prefix of the action endpoints.
pub const ACTIONS_PREFIX: &str = "/api/v1/actions/";

/// `true` when a request path targets the action endpoints (query ignored).
pub fn is_action_path(path: &str) -> bool {
    path.split('?').next().unwrap_or(path).starts_with(ACTIONS_PREFIX)
}

fn bad(message: impl Into<String>) -> (u16, Value) {
    (400, json!({ "error": message.into() }))
}

fn conflict(message: impl Into<String>) -> (u16, Value) {
    (409, json!({ "error": message.into() }))
}

/// Route one POST body to an action endpoint. Returns `(status, json_body)`.
///
/// `now_ms` is the server clock in milliseconds, used as the default
/// `time_ms` for `toggle-record` when the request omits it.
/// `auto_live_on_open` mirrors `settings.auto_live_on_by_default` and is
/// applied to documents loaded through `open`.
pub fn route(
    app: &mut App,
    path: &str,
    body: &[u8],
    now_ms: u64,
    auto_live_on_open: bool,
) -> (u16, Value) {
    let path = path.split('?').next().unwrap_or(path);
    let Some(action) = path.strip_prefix(ACTIONS_PREFIX) else {
        return (404, json!({ "error": "not found" }));
    };
    let action = action.trim_matches('/');
    if !matches!(action, "open" | "switch" | "auto-live" | "transition-speed" | "output") {
        return (404, json!({ "error": format!("unknown action endpoint: {path}") }));
    }
    let parsed: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => return bad(format!("invalid JSON body: {e}")),
    };
    let Some(obj) = parsed.as_object() else {
        return bad("request body must be a JSON object");
    };
    match action {
        "open" => action_open(app, obj, auto_live_on_open),
        "switch" => action_switch(app, obj),
        "auto-live" => action_auto_live(app, obj),
        "transition-speed" => action_transition_speed(app, obj),
        "output" => action_output(app, obj, now_ms),
        _ => unreachable!(),
    }
}

/// `POST /api/v1/actions/open` — body `{"path": "<file.wcst>"}`.
/// Parses the `.wcst` document and replaces the current document in the
/// server state. The document title becomes the file stem. On a parse/read
/// failure the previously loaded document is left untouched.
fn action_open(app: &mut App, obj: &Map<String, Value>, auto_live_on_open: bool) -> (u16, Value) {
    let Some(raw_path) = obj.get("path").and_then(Value::as_str) else {
        return bad("'path' must be a string");
    };
    let path = raw_path.trim();
    if path.is_empty() {
        return bad("'path' must not be empty");
    }
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => return (404, json!({ "error": format!("cannot read {path}: {e}") })),
    };
    let mut doc = match Document::from_wcst_str(&src) {
        Ok(d) => d,
        Err(e) => return bad(format!("invalid .wcst document: {e}")),
    };
    if auto_live_on_open {
        doc.set_auto_live(true);
    }
    let title = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("OpenStage")
        .to_string();
    app.documents.clear();
    app.open_document(&title, doc);
    let stats = stats_json(&app.documents[0]);
    (
        200,
        json!({
            "ok": true,
            "action": "open",
            "path": path,
            "title": title,
            "stats": stats,
            "outputs": state_outputs(&app.outputs),
        }),
    )
}

/// Resolve a `layer` value: a 1-based integer index or a layer name
/// (case-insensitive, same lookup order as the CLI `switch` command).
fn parse_layer(doc: &Document, value: &Value) -> Result<usize, (u16, String)> {
    let n_layers = doc.layer_names.len();
    match value {
        Value::Number(n) => {
            let idx = n
                .as_i64()
                .ok_or((400, "'layer' must be a layer name or a 1-based integer index".to_string()))?;
            if idx < 1 {
                return Err((404, format!("layer index {idx} not found (valid 1..={n_layers})")));
            }
            doc.layer_by_index((idx - 1) as i32)
                .ok_or((404, format!("layer index {idx} not found (valid 1..={n_layers})")))
        }
        Value::String(raw) => {
            let text = raw.trim();
            if text.is_empty() {
                return Err((400, "'layer' must not be empty".to_string()));
            }
            if let Ok(n) = text.parse::<i64>() {
                if n >= 1 {
                    return doc.layer_by_index((n - 1) as i32).ok_or((
                        404,
                        format!("layer index {n} not found (valid 1..={n_layers})"),
                    ));
                }
            }
            doc.layer_by_name(text).ok_or((404, format!("no layer named '{text}'")))
        }
        _ => Err((400, "'layer' must be a layer name or a 1-based integer index".to_string())),
    }
}

/// `POST /api/v1/actions/switch` — body `{"layer": <name|1-based index>, "shot": <1-based shot id>}`
/// plus optional `"autoLive": true` (mirrors the CLI `switch --auto-live`).
/// Applies `set_active_shot` then `go` for that layer. The shot id is the
/// 1-based id reported by `/api/v1/stats.json` (`shots[].id`).
fn action_switch(app: &mut App, obj: &Map<String, Value>) -> (u16, Value) {
    if app.documents.is_empty() {
        return (409, json!({ "error": "no document open" }));
    }
    let Some(layer_value) = obj.get("layer") else {
        return bad("'layer' is required");
    };
    let shot_no = match obj.get("shot") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v) if v >= 1 => v,
            _ => return bad("'shot' must be a positive 1-based integer"),
        },
        Some(_) => return bad("'shot' must be a positive 1-based integer"),
        None => return bad("'shot' is required"),
    };
    let auto_live = match obj.get("autoLive") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return bad("'autoLive' must be a boolean"),
    };

    let outcome = {
        let doc = match app.documents.first_mut() {
            Some(d) => d,
            None => return (409, json!({ "error": "no document open" })),
        };
        let li = match parse_layer(doc, layer_value) {
            Ok(li) => li,
            Err((status, msg)) => return (status, json!({ "error": msg })),
        };
        let shot_count = doc.shots.len();
        let shot_idx = match usize::try_from(shot_no - 1) {
            Ok(i) if i < shot_count => i,
            _ => {
                return bad(format!(
                    "shot {shot_no} out of range (document has {shot_count} shot(s))"
                ))
            }
        };
        if let Err(e) = doc.set_active_shot(li, Some(shot_idx)) {
            return bad(e);
        }
        if auto_live {
            doc.set_auto_live(true);
        }
        if let Err(e) = doc.go(li) {
            return bad(e);
        }
        let preview = doc.preview_shot_id(li).map(|i| i + 1);
        let live = doc.live_shot_id(li).map(|i| i + 1);
        let speed = doc.transition_speed.clone();
        Ok((li, preview, live, speed, stats_json(doc)))
    };
    let (li, preview, live, speed, stats) = match outcome {
        Ok(v) => v,
        Err(e) => return e,
    };
    let duration_ms = speed_duration_ms(&speed);
    (
        200,
        json!({
            "ok": true,
            "action": "switch",
            "layer": stats["layers"][li],
            "layerIndex": li + 1,
            "shot": shot_no,
            "preview": preview,
            "live": live,
            "autoLive": stats["autoLive"],
            "transitionSpeed": speed,
            "durationMs": duration_ms,
            "stats": stats,
            "outputs": state_outputs(&app.outputs),
        }),
    )
}

/// `POST /api/v1/actions/auto-live` — body `{"on": bool}`.
/// Turning AutoLive on pushes the current preview selection(s) live.
fn action_auto_live(app: &mut App, obj: &Map<String, Value>) -> (u16, Value) {
    let on = match obj.get("on") {
        Some(Value::Bool(b)) => *b,
        Some(_) => return bad("'on' must be a boolean"),
        None => return bad("'on' is required"),
    };
    let stats = {
        let Some(doc) = app.documents.first_mut() else {
            return (409, json!({ "error": "no document open" }));
        };
        doc.set_auto_live(on);
        stats_json(doc)
    };
    (
        200,
        json!({
            "ok": true,
            "action": "auto-live",
            "on": on,
            "stats": stats,
            "outputs": state_outputs(&app.outputs),
        }),
    )
}

/// `POST /api/v1/actions/transition-speed` — body `{"speed": "<token>"}` with
/// token one of `slowest|slow|normal|fast|fastest`.
fn action_transition_speed(app: &mut App, obj: &Map<String, Value>) -> (u16, Value) {
    let speed = match obj.get("speed") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return bad("'speed' must be a string"),
        None => return bad("'speed' is required"),
    };
    let (stats, duration_ms) = {
        let Some(doc) = app.documents.first_mut() else {
            return (409, json!({ "error": "no document open" }));
        };
        if let Err(e) = doc.set_transition_speed(&speed) {
            return bad(format!("{e}; expected one of {}", TRANSITION_SPEEDS.join(", ")));
        }
        (stats_json(doc), speed_duration_ms(&speed))
    };
    (
        200,
        json!({
            "ok": true,
            "action": "transition-speed",
            "speed": speed,
            "durationMs": duration_ms,
            "stats": stats,
            "outputs": state_outputs(&app.outputs),
        }),
    )
}

fn parse_time_ms(obj: &Map<String, Value>, now_ms: u64) -> Result<u64, (u16, Value)> {
    match obj.get("time_ms") {
        None | Some(Value::Null) => Ok(now_ms),
        Some(v) => v
            .as_u64()
            .ok_or_else(|| bad("'time_ms' must be a non-negative integer")),
    }
}

fn output_ok(app: &App, action: &str, extra: Value) -> (u16, Value) {
    let mut map = Map::new();
    map.insert("ok".to_string(), Value::Bool(true));
    map.insert("action".to_string(), Value::String(action.to_string()));
    if let Value::Object(extra) = extra {
        for (k, v) in extra {
            map.insert(k, v);
        }
    }
    map.insert("outputs".to_string(), state_outputs(&app.outputs));
    (200, Value::Object(map))
}

/// `POST /api/v1/actions/output` — body
/// `{"action": "add-destination"|"start-broadcast"|"stop-broadcast"|"toggle-record"|"iso-toggle"|"snapshot",
///   "destination"?: string, "time_ms"?: u64, "name"?: string}`.
fn action_output(app: &mut App, obj: &Map<String, Value>, now_ms: u64) -> (u16, Value) {
    let Some(action) = obj
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return bad("'action' must be a non-empty string");
    };
    let destination = |obj: &Map<String, Value>| -> Result<String, (u16, Value)> {
        match obj.get("destination") {
            Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
            Some(Value::String(_)) => Err(bad("'destination' must not be empty")),
            Some(_) => Err(bad("'destination' must be a string")),
            None => Err(bad("'destination' is required for this action")),
        }
    };
    match action {
        "add-destination" => {
            let dest = match destination(obj) {
                Ok(d) => d,
                Err(e) => return e,
            };
            if !app.outputs.add_destination(&dest) {
                return conflict(format!("destination '{dest}' was not added (already registered)"));
            }
            output_ok(app, action, json!({ "destination": dest }))
        }
        "start-broadcast" => {
            let dest = match destination(obj) {
                Ok(d) => d,
                Err(e) => return e,
            };
            if let Err(e) = app.outputs.start_broadcast(&dest) {
                return conflict(e);
            }
            output_ok(app, action, json!({ "destination": dest }))
        }
        "stop-broadcast" => {
            app.outputs.stop_broadcast();
            output_ok(app, action, json!({}))
        }
        "toggle-record" => {
            let time_ms = match parse_time_ms(obj, now_ms) {
                Ok(t) => t,
                Err(e) => return e,
            };
            let record_to_disk = app.outputs.toggle_record(time_ms);
            output_ok(app, action, json!({ "recordToDisk": record_to_disk, "timeMs": time_ms }))
        }
        "iso-toggle" => {
            let iso_record = app.outputs.toggle_iso();
            output_ok(app, action, json!({ "isoRecord": iso_record }))
        }
        "snapshot" => {
            let name = match obj.get("name") {
                None | Some(Value::Null) => format!("snapshot_{}", app.outputs.snapshots.len() + 1),
                Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                Some(Value::String(_)) => return bad("'name' must not be empty"),
                Some(_) => return bad("'name' must be a string"),
            };
            let snapshot = app.outputs.take_snapshot(&name);
            output_ok(app, action, json!({ "snapshot": snapshot }))
        }
        other => bad(format!(
            "unknown output action '{other}' (expected add-destination, start-broadcast, stop-broadcast, toggle-record, iso-toggle, snapshot)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outputs::OutputState;

    const SAMPLE: &str = r#"<document version="4">
  <assets>
    <asset name="Logo" unique_id="s1" type="shot" media-type="9" created_for_layer="1" />
    <asset name="Ripples" unique_id="s2" type="shot" media-type="9" created_for_layer="3" />
    <asset name="river" unique_id="s3" type="shot" media-type="9" created_for_layer="3" />
  </assets>
  <shots>
    <shot unique_id="s1" event_type="2" />
    <shot unique_id="s2" event_type="2" />
    <shot unique_id="s3" event_type="2" />
  </shots>
</document>"#;

    fn app_with_sample() -> App {
        let mut app = App::new();
        let mut doc = Document::from_wcst_str(SAMPLE).unwrap();
        doc.title = "sample".into();
        app.documents.push(doc);
        app
    }

    fn post(app: &mut App, path: &str, body: Value) -> (u16, Value) {
        route(app, path, body.to_string().as_bytes(), 5_000, false)
    }

    #[test]
    fn switch_and_auto_live_semantics() {
        let mut app = app_with_sample();
        // layer by name, 1-based shot id -> preview + live via Go
        let (st, v) = post(&mut app, "/api/v1/actions/switch", json!({"layer": "normal", "shot": 2}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["layer"], "Normal");
        assert_eq!(v["layerIndex"], 3);
        assert_eq!(v["preview"], 2);
        assert_eq!(v["live"], 2);
        assert_eq!(v["durationMs"], 800);
        // layer by 1-based index
        let (st, v) = post(&mut app, "/api/v1/actions/switch?x=1", json!({"layer": 1, "shot": 1}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["live"], 1);
        assert_eq!(app.documents[0].live_shot_id(0), Some(0));
        // AutoLive on pushes preview live without Go
        let (st, v) = post(&mut app, "/api/v1/actions/auto-live", json!({"on": true}));
        assert_eq!(st, 200);
        assert_eq!(v["on"], true);
        assert_eq!(app.documents[0].auto_live, true);
        // unseen preview selection while the flag was off: layer 2 has no shots; use layer 3 shot 3
        app.documents[0].set_auto_live(false);
        app.documents[0].preview[2] = Some(2);
        let (st, _) = post(&mut app, "/api/v1/actions/auto-live", json!({"on": true}));
        assert_eq!(st, 200);
        assert_eq!(app.documents[0].live_shot_id(2), Some(2));
        // invalid inputs
        assert_eq!(post(&mut app, "/api/v1/actions/switch", json!({"layer": "nope", "shot": 1})).0, 404);
        assert_eq!(post(&mut app, "/api/v1/actions/switch", json!({"layer": "Title", "shot": 9})).0, 400);
        assert_eq!(post(&mut app, "/api/v1/actions/switch", json!({"layer": 9, "shot": 1})).0, 404);
        assert_eq!(post(&mut app, "/api/v1/actions/switch", json!({"layer": "Title", "shot": 0})).0, 400);
        assert_eq!(post(&mut app, "/api/v1/actions/auto-live", json!({"on": "yes"})).0, 400);
    }

    #[test]
    fn transition_speed_and_outputs() {
        let mut app = App::new();
        app.documents.push(Document::new());
        let (st, v) = post(&mut app, "/api/v1/actions/transition-speed", json!({"speed": "fastest"}));
        assert_eq!(st, 200);
        assert_eq!(v["durationMs"], 150);
        assert_eq!(app.documents[0].transition_speed, "fastest");
        assert_eq!(post(&mut app, "/api/v1/actions/transition-speed", json!({"speed": "warp"})).0, 400);

        // start-broadcast requires a registered destination
        assert_eq!(post(&mut app, "/api/v1/actions/output", json!({"action": "start-broadcast", "destination": "rtmp://a"})).0, 409);
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://a"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["destinations"], json!(["rtmp://a"]));
        assert_eq!(post(&mut app, "/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://a"})).0, 409);
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "start-broadcast", "destination": "rtmp://a"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["broadcast"], true);
        assert_eq!(v["outputs"]["activeDestination"], "rtmp://a");

        // record toggle: explicit time_ms, then default server clock
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 1000}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["recordToDisk"], true);
        assert_eq!(v["outputs"]["activeRecording"]["startedMs"], 1000);
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 2500}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["recordToDisk"], false);
        assert_eq!(v["outputs"]["recordingCount"], 1);
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "toggle-record"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["activeRecording"]["startedMs"], 5000);
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "iso-toggle"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["isoRecord"], true);
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "snapshot", "name": "live_001"}));
        assert_eq!(st, 200);
        assert_eq!(v["snapshot"], "live_001.png");
        assert_eq!(v["outputs"]["snapshots"], json!(["live_001.png"]));
        let (_, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "snapshot"}));
        assert_eq!(v["snapshot"], "snapshot_2.png");
        let (st, v) = post(&mut app, "/api/v1/actions/output", json!({"action": "stop-broadcast"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["broadcast"], false);
        assert_eq!(v["outputs"]["activeDestination"], Value::Null);
        // recording is independent of broadcast
        assert_eq!(v["outputs"]["recordToDisk"], true);
        assert_eq!(post(&mut app, "/api/v1/actions/output", json!({"action": "nope"})).0, 400);
        assert_eq!(post(&mut app, "/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": -1})).0, 400);
        assert_eq!(OutputState::new().destinations.len(), 0);
    }

    #[test]
    fn open_replaces_document_and_errors_leave_it_intact() {
        let mut app = App::new();
        app.open_document("OpenStage", Document::new());
        let path = std::env::temp_dir().join(format!("openstage_actions_{}.wcst", std::process::id()));
        std::fs::write(&path, SAMPLE).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let (st, v) = post(&mut app, "/api/v1/actions/open", json!({"path": path_str}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["ok"], true);
        assert_eq!(v["title"], format!("openstage_actions_{}", std::process::id()));
        assert_eq!(v["stats"]["document"]["shots"], 3);
        assert_eq!(v["stats"]["document"]["assets"], 3);
        assert_eq!(app.documents.len(), 1);
        assert_eq!(app.documents[0].title, format!("openstage_actions_{}", std::process::id()));

        // failed open (invalid XML) keeps the previous document
        let bad_path = std::env::temp_dir().join(format!("openstage_actions_bad_{}.wcst", std::process::id()));
        std::fs::write(&bad_path, "<notdocument/>").unwrap();
        let (st, _) = post(&mut app, "/api/v1/actions/open", json!({"path": bad_path.to_str().unwrap()}));
        assert_eq!(st, 400);
        assert_eq!(app.documents.len(), 1);
        assert_eq!(app.documents[0].shots.len(), 3);

        let missing = std::env::temp_dir().join("openstage_actions_missing_zz.wcst");
        let (st, _) = post(&mut app, "/api/v1/actions/open", json!({"path": missing.to_str().unwrap()}));
        assert_eq!(st, 404);
        assert_eq!(post(&mut app, "/api/v1/actions/open", json!({"path": ""})).0, 400);
        assert_eq!(post(&mut app, "/api/v1/actions/open", json!({})).0, 400);
        assert_eq!(route(&mut app, "/api/v1/actions/open", b"{not json", 0, false).0, 400);
        assert_eq!(route(&mut app, "/api/v1/actions/open", b"[]", 0, false).0, 400);
        assert_eq!(post(&mut app, "/api/v1/actions/unknown", json!({})).0, 404);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&bad_path);
    }
}
