//! Web GUI action endpoints (`POST /api/v1/actions/*`).
//!
//! OpenStage-owned request/response schema (see `docs/http-api.md`). Every
//! successful response is a JSON object with `"ok": true`, `"action"` and the
//! resulting state (`stats` and/or `outputs`). Errors are `{"error": "..."}`
//! with a 4xx/5xx status: `400` malformed request / invalid field / invalid
//! `.wcst`, `404` unknown endpoint / file / layer / playlist entry, `409` state
//! conflict (e.g. starting a broadcast to an unknown destination, a duplicate
//! destination, saving an unopened document), `500` filesystem write failure.
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::automation::App;
use crate::document::{Document, TRANSITION_SPEEDS};
use crate::http::{stats_json, state_outputs};
use crate::outputs::OutputState;
use crate::playlists::{default_playlists, playlists_json, Playlist};
use crate::settings::Settings;
use crate::snapshot;
use crate::transition::speed_duration_ms;

/// Common prefix of the action endpoints.
pub const ACTIONS_PREFIX: &str = "/api/v1/actions/";

/// Runtime session passed to the action handlers: the loaded document plus the
/// live settings, playlists, loaded-document path and server clock.
pub struct Session<'a> {
    pub app: &'a mut App,
    pub settings: &'a mut Settings,
    pub playlists: &'a mut Vec<Playlist>,
    /// Filesystem path the current document was opened from / last saved to.
    pub doc_path: &'a mut Option<String>,
    /// When set, `settings` updates are persisted to this JSON file.
    pub persist_settings: Option<&'a Path>,
    /// Server clock in milliseconds (default `time_ms` for record toggles).
    pub now_ms: u64,
}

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

fn server_error(message: impl Into<String>) -> (u16, Value) {
    (500, json!({ "error": message.into() }))
}

/// Route one POST body to an action endpoint. Returns `(status, json_body)`.
///
/// Compatibility wrapper around [`route_session`] for callers that only hold
/// an [`App`] (unit tests, embedders). It uses default settings with a
/// temporary snapshots directory, fresh default playlists and no loaded path.
pub fn route(
    app: &mut App,
    path: &str,
    body: &[u8],
    now_ms: u64,
    auto_live_on_open: bool,
) -> (u16, Value) {
    let mut settings = Settings {
        snapshots_dir: std::env::temp_dir()
            .join(format!("openstage_snapshots_{}", std::process::id()))
            .to_string_lossy()
            .into_owned(),
        auto_live_on_by_default: auto_live_on_open,
        ..Settings::default()
    };
    let mut playlists = default_playlists();
    let mut doc_path: Option<String> = None;
    let mut session = Session {
        app,
        settings: &mut settings,
        playlists: &mut playlists,
        doc_path: &mut doc_path,
        persist_settings: None,
        now_ms,
    };
    route_session(&mut session, path, body)
}

/// Route one POST body against a full session. Returns `(status, json_body)`.
pub fn route_session(s: &mut Session, path: &str, body: &[u8]) -> (u16, Value) {
    let path = path.split('?').next().unwrap_or(path);
    let Some(action) = path.strip_prefix(ACTIONS_PREFIX) else {
        return (404, json!({ "error": "not found" }));
    };
    let action = action.trim_matches('/');
    if !matches!(
        action,
        "open"
            | "save"
            | "switch"
            | "auto-live"
            | "transition-speed"
            | "transition-slot"
            | "output"
            | "settings"
            | "playlist-add-shot"
            | "playlist-remove-shot"
            | "playlist-clear"
    ) {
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
        "open" => action_open(s, obj),
        "save" => action_save(s, obj),
        "switch" => action_switch(s, obj),
        "auto-live" => action_auto_live(s, obj),
        "transition-speed" => action_transition_speed(s, obj),
        "transition-slot" => action_transition_slot(s, obj),
        "output" => action_output(s, obj),
        "settings" => action_settings(s, obj),
        "playlist-add-shot" => action_playlist_add_shot(s, obj),
        "playlist-remove-shot" => action_playlist_remove_shot(s, obj),
        "playlist-clear" => action_playlist_clear(s, obj),
        _ => unreachable!(),
    }
}

fn stats_or_null(s: &Session) -> Value {
    match s.app.documents.first() {
        Some(doc) => stats_json(doc, s.playlists),
        None => Value::Null,
    }
}

/// `POST /api/v1/actions/open` — body `{"path": "<file.wcst>"}`.
/// Parses the `.wcst` document and replaces the current document in the
/// server state. The document title becomes the file stem and the path is
/// remembered for `save`. Playlists reset to the two defaults. On a parse/read
/// failure the previously loaded document is left untouched.
fn action_open(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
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
    if s.settings.auto_live_on_by_default {
        doc.set_auto_live(true);
    }
    let title = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("OpenStage")
        .to_string();
    s.app.documents.clear();
    s.app.open_document(&title, doc);
    *s.playlists = default_playlists();
    *s.doc_path = Some(path.to_string());
    let stats = stats_json(&s.app.documents[0], s.playlists);
    (
        200,
        json!({
            "ok": true,
            "action": "open",
            "path": path,
            "title": title,
            "stats": stats,
            "outputs": state_outputs(&s.app.outputs),
        }),
    )
}

/// `POST /api/v1/actions/save` — body `{}` or `{"path": "<file.wcst>"}`.
/// Serialises the current document (`Document::to_wcst_string`) and writes it
/// to the loaded path (or the explicit `path`, which then becomes the loaded
/// path). Fails with `409` when no path is known.
fn action_save(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let explicit = match obj.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let text = raw.trim();
            if text.is_empty() {
                return bad("'path' must not be empty");
            }
            Some(text.to_string())
        }
        Some(_) => return bad("'path' must be a string"),
    };
    let target = match explicit.or_else(|| s.doc_path.clone()) {
        Some(p) => p,
        None => return conflict("document has no loaded path; open a .wcst file or pass 'path'"),
    };
    let Some(doc) = s.app.documents.first() else {
        return conflict("no document open");
    };
    let text = doc.to_wcst_string();
    if let Some(parent) = Path::new(&target).parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                return server_error(format!("cannot create {}: {e}", parent.display()));
            }
        }
    }
    if let Err(e) = std::fs::write(&target, &text) {
        return server_error(format!("cannot write {target}: {e}"));
    }
    *s.doc_path = Some(target.clone());
    let stats = stats_json(doc, s.playlists);
    let bytes = text.len();
    let outputs = state_outputs(&s.app.outputs);
    (
        200,
        json!({
            "ok": true,
            "action": "save",
            "path": target,
            "bytes": bytes,
            "stats": stats,
            "outputs": outputs,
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
fn action_switch(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    if s.app.documents.is_empty() {
        return conflict("no document open");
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
        let doc = match s.app.documents.first_mut() {
            Some(d) => d,
            None => return conflict("no document open"),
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
        Ok((li, preview, live, speed, stats_json(doc, s.playlists)))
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
            "outputs": state_outputs(&s.app.outputs),
        }),
    )
}

/// `POST /api/v1/actions/auto-live` — body `{"on": bool}`.
/// Turning AutoLive on pushes the current preview selection(s) live.
fn action_auto_live(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let on = match obj.get("on") {
        Some(Value::Bool(b)) => *b,
        Some(_) => return bad("'on' must be a boolean"),
        None => return bad("'on' is required"),
    };
    let stats = {
        let Some(doc) = s.app.documents.first_mut() else {
            return conflict("no document open");
        };
        doc.set_auto_live(on);
        stats_json(doc, s.playlists)
    };
    (
        200,
        json!({
            "ok": true,
            "action": "auto-live",
            "on": on,
            "stats": stats,
            "outputs": state_outputs(&s.app.outputs),
        }),
    )
}

/// `POST /api/v1/actions/transition-speed` — body `{"speed": "<token>"}` with
/// token one of `slowest|slow|normal|fast|fastest`.
fn action_transition_speed(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let speed = match obj.get("speed") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return bad("'speed' must be a string"),
        None => return bad("'speed' is required"),
    };
    let stats = {
        let Some(doc) = s.app.documents.first_mut() else {
            return conflict("no document open");
        };
        if let Err(e) = doc.set_transition_speed(&speed) {
            return bad(format!("{e}; expected one of {}", TRANSITION_SPEEDS.join(", ")));
        }
        stats_json(doc, s.playlists)
    };
    let duration_ms = speed_duration_ms(&speed);
    (
        200,
        json!({
            "ok": true,
            "action": "transition-speed",
            "speed": speed,
            "durationMs": duration_ms,
            "stats": stats,
            "outputs": state_outputs(&s.app.outputs),
        }),
    )
}

/// `POST /api/v1/actions/transition-slot` — body `{"index": 1|2}`.
/// Sets `Document::active_transition_index` (persisted in `stats.json`
/// `activeTransition` and listed in `transitionSlots`).
fn action_transition_slot(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let idx = match obj.get("index") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v) if v == 1 || v == 2 => v as u8,
            _ => return bad("'index' must be 1 or 2"),
        },
        Some(_) => return bad("'index' must be 1 or 2"),
        None => return bad("'index' is required (1 or 2)"),
    };
    let stats = {
        let Some(doc) = s.app.documents.first_mut() else {
            return conflict("no document open");
        };
        if let Err(e) = doc.set_active_transition_index(idx) {
            return bad(e);
        }
        stats_json(doc, s.playlists)
    };
    (
        200,
        json!({
            "ok": true,
            "action": "transition-slot",
            "index": idx,
            "activeTransition": idx,
            "stats": stats,
            "outputs": state_outputs(&s.app.outputs),
        }),
    )
}

/// `POST /api/v1/actions/settings` — partial settings update.
/// Body: any subset of `fixed_latency_ms`, `snapshots_dir`,
/// `auto_live_on_by_default`, `canvas`,
/// `shot_display`, `private`. Validated as a whole; on error nothing changes.
fn action_settings(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let patch = Value::Object(obj.clone());
    let (next, applied) = match s.settings.apply_patch(&patch) {
        Ok(v) => v,
        Err(e) => return bad(e),
    };
    let previous = s.settings.clone();
    *s.settings = next;
    if let Some(path) = s.persist_settings {
        if let Err(e) = s.settings.save(path) {
            *s.settings = previous;
            return server_error(e);
        }
    }
    (
        200,
        json!({
            "ok": true,
            "action": "settings",
            "applied": applied,
            "settings": s.settings.to_json(),
            "outputs": state_outputs(&s.app.outputs),
        }),
    )
}

fn parse_playlist_index(s: &Session, obj: &Map<String, Value>) -> Result<usize, (u16, Value)> {
    let Some(value) = obj.get("playlist") else {
        return Err(bad("'playlist' is required (1-based index or playlist name)"));
    };
    let count = s.playlists.len();
    let index = match value {
        Value::Number(n) => match n.as_u64() {
            Some(v) if v >= 1 => v as usize,
            _ => return Err(bad("'playlist' must be a positive 1-based index or a playlist name")),
        },
        Value::String(raw) => {
            let text = raw.trim();
            if text.is_empty() {
                return Err(bad("'playlist' must not be empty"));
            }
            if let Ok(n) = text.parse::<usize>() {
                if n >= 1 {
                    n
                } else {
                    return Err(bad("'playlist' must be a positive 1-based index or a playlist name"));
                }
            } else {
                match s.playlists.iter().position(|p| p.name.eq_ignore_ascii_case(text)) {
                    Some(i) => i + 1,
                    None => return Err((404, json!({ "error": format!("no playlist named '{text}'") }))),
                }
            }
        }
        _ => return Err(bad("'playlist' must be a 1-based index or playlist name")),
    };
    if index > count {
        return Err((404, json!({ "error": format!("playlist {index} not found (valid 1..={count})") })));
    }
    Ok(index - 1)
}

fn parse_shot_id(s: &Session, obj: &Map<String, Value>) -> Result<u32, (u16, Value)> {
    let shot = match obj.get("shot") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v) if v >= 1 => v,
            _ => return Err(bad("'shot' must be a positive 1-based shot id")),
        },
        Some(_) => return Err(bad("'shot' must be a positive 1-based shot id")),
        None => return Err(bad("'shot' is required")),
    };
    let shot_count = s.app.documents.first().map(|d| d.shots.len()).unwrap_or(0);
    if shot as usize > shot_count {
        return Err(bad(format!(
            "shot {shot} out of range (document has {shot_count} shot(s))"
        )));
    }
    Ok(shot as u32)
}

fn playlist_response(s: &Session, action: &str, playlist_idx: usize) -> (u16, Value) {
    let stats = stats_or_null(s);
    let outputs = state_outputs(&s.app.outputs);
    (
        200,
        json!({
            "ok": true,
            "action": action,
            "playlist": s.playlists[playlist_idx].to_json(playlist_idx + 1),
            "playlists": playlists_json(s.playlists),
            "stats": stats,
            "outputs": outputs,
        }),
    )
}

/// `POST /api/v1/actions/playlist-add-shot` — body `{"playlist": <1-based index|name>, "shot": <1-based shot id>}`.
fn action_playlist_add_shot(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let idx = match parse_playlist_index(s, obj) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let shot = match parse_shot_id(s, obj) {
        Ok(v) => v,
        Err(e) => return e,
    };
    s.playlists[idx].add(shot);
    playlist_response(s, "playlist-add-shot", idx)
}

/// `POST /api/v1/actions/playlist-remove-shot` — body like add; removes the
/// first occurrence of the shot (`404` when it is not in the playlist).
fn action_playlist_remove_shot(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let idx = match parse_playlist_index(s, obj) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let shot = match parse_shot_id(s, obj) {
        Ok(v) => v,
        Err(e) => return e,
    };
    if !s.playlists[idx].remove(shot) {
        return (
            404,
            json!({ "error": format!("shot {shot} is not in playlist '{}'", s.playlists[idx].name) }),
        );
    }
    playlist_response(s, "playlist-remove-shot", idx)
}

/// `POST /api/v1/actions/playlist-clear` — body `{"playlist": <1-based index|name>}`.
fn action_playlist_clear(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
    let idx = match parse_playlist_index(s, obj) {
        Ok(i) => i,
        Err(e) => return e,
    };
    s.playlists[idx].clear();
    playlist_response(s, "playlist-clear", idx)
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

/// Write a JSON marker manifest for a metadata-only recording run started with
/// a configured `recording_path`. A path with an extension gets a sibling
/// `<path>.openstage.json`; a directory-like path gets
/// `<path>/recording_<NNN>.openstage.json`. Returns the marker path.
fn write_recording_marker(
    recording_path: &str,
    index: usize,
    started_ms: u64,
    doc_title: &str,
) -> Result<String, String> {
    let configured = recording_path.trim();
    if configured.is_empty() {
        return Err("recording_path is empty".into());
    }
    let p = Path::new(configured);
    let has_ext = p.extension().and_then(|e| e.to_str()).map(|e| !e.is_empty()).unwrap_or(false);
    let marker: PathBuf = if has_ext {
        PathBuf::from(format!("{configured}.openstage.json"))
    } else {
        std::fs::create_dir_all(p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
        p.join(format!("recording_{index:03}.openstage.json"))
    };
    if let Some(parent) = marker.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    let manifest = json!({
        "kind": "openstage.recording.marker",
        "version": 1,
        "index": index,
        "configuredPath": configured,
        "document": doc_title,
        "startedMs": started_ms,
        "mediaWritten": false,
        "note": "OpenStage has no media encoder; this marker records the session metadata for the configured recording path.",
    });
    let mut text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&marker, text).map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
    Ok(marker.to_string_lossy().into_owned())
}

/// Parse a streaming destination request that may carry a separate `target` +
/// `stream_key` (+ optional `protocol`) instead of a combined `destination`.
pub(crate) fn parse_stream_target_request(
    obj: &Map<String, Value>,
) -> Result<Option<crate::outputs::DestinationEntry>, (u16, Value)> {
    let target_value = obj
        .get("target")
        .or_else(|| obj.get("stream_target"))
        .or_else(|| obj.get("streamTarget"));
    let Some(tv) = target_value else { return Ok(None) };
    let target = match tv {
        Value::String(s) if !s.trim().is_empty() => s.trim().to_string(),
        Value::String(_) => return Err(bad("'target' (stream target) must not be empty")),
        _ => return Err(bad("'target' (stream target) must be a string")),
    };
    let mut key = String::new();
    if let Some(kv) = obj
        .get("stream_key")
        .or_else(|| obj.get("streamKey"))
        .or_else(|| obj.get("key"))
    {
        match kv {
            Value::Null => {}
            Value::String(s) => key = s.trim().to_string(),
            _ => return Err(bad("'stream_key' must be a string")),
        }
    }
    let protocol = match obj.get("protocol") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() || s.trim().eq_ignore_ascii_case("auto") => None,
        Some(Value::String(s)) => Some(s.trim().to_string()),
        Some(_) => return Err(bad("'protocol' must be a string")),
    };
    crate::outputs::compose_stream_destination(&target, &key, protocol.as_deref())
        .map(Some)
        .map_err(bad)
}

fn destination_response(
    out: &crate::outputs::OutputState,
    dest: &str,
    entry: Option<&crate::outputs::DestinationEntry>,
) -> Value {
    let e = entry.or_else(|| out.destination_entry(dest));
    match e {
        Some(e) => json!({
            "destination": dest,
            "target": e.target,
            "stream_key": e.stream_key,
            "protocol": e.protocol,
            "hasStreamKey": !e.stream_key.is_empty(),
            "destinationEntry": e.to_json(),
        }),
        None => json!({ "destination": dest }),
    }
}

/// `POST /api/v1/actions/output` — body
/// `{"action": "add-destination"|"update-destination"|"remove-destination"|
///   "start-broadcast"|"stop-broadcast"|"toggle-record"|"iso-toggle"|"snapshot",
///   "target"?: string, "stream_key"?: string, "protocol"?: string,
///   "destination"?: string, "time_ms"?: u64, "name"?: string}` plus optional
/// per-destination metadata fields (`encoding_preset`, `audio_track`,
/// `audio_track_map`, `bitrate_kbps`, `location`, `stream_delay_ms`,
/// `captions_cea608`, `add_to_multistream`).
fn action_output(s: &mut Session, obj: &Map<String, Value>) -> (u16, Value) {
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
            None => Err(bad("'destination' or 'target' is required for this action")),
        }
    };
    match action {
        "add-destination" => {
            let options = match crate::outputs::DestinationOptions::parse(obj) {
                Ok(o) => o,
                Err(e) => return bad(e),
            };
            if let Some(entry) = match parse_stream_target_request(obj) {
                Ok(v) => v,
                Err(e) => return e,
            } {
                match s.app.outputs.add_stream_destination_with_options(
                    &entry.target,
                    &entry.stream_key,
                    Some(&entry.protocol),
                    &options,
                ) {
                    Ok(dest) => {
                        let extra = destination_response(&s.app.outputs, &dest, None);
                        return output_ok(s.app, action, extra);
                    }
                    Err(e) => {
                        return if e.contains("already registered") {
                            conflict(e)
                        } else {
                            bad(e)
                        };
                    }
                }
            }
            let dest = match destination(obj) {
                Ok(d) => d,
                Err(e) => return e,
            };
            if !s.app.outputs.add_destination_with_options(&dest, &options) {
                return conflict(format!("destination '{dest}' was not added (already registered)"));
            }
            let extra = destination_response(&s.app.outputs, &dest, None);
            output_ok(s.app, action, extra)
        }
        "update-destination" => {
            let dest = match destination(obj) {
                Ok(d) => d,
                Err(e) => return e,
            };
            let options = match crate::outputs::DestinationOptions::parse(obj) {
                Ok(o) => o,
                Err(e) => return bad(e),
            };
            if options.is_empty() {
                return bad("no updatable destination fields were provided");
            }
            match s.app.outputs.update_destination(&dest, &options) {
                Ok(entry) => {
                    let extra = destination_response(&s.app.outputs, &dest, Some(&entry));
                    output_ok(s.app, action, extra)
                }
                Err(e) if e.starts_with("unknown destination") => (404, json!({ "error": e })),
                Err(e) => bad(e),
            }
        }
        "remove-destination" => {
            let dest = match destination(obj) {
                Ok(d) => d,
                Err(e) => return e,
            };
            match s.app.outputs.remove_destination(&dest) {
                Ok(()) => output_ok(
                    s.app,
                    action,
                    json!({ "destination": dest, "removed": true }),
                ),
                Err(e) if e.starts_with("unknown destination") => (404, json!({ "error": e })),
                Err(e) => bad(e),
            }
        }
        "start-broadcast" => {
            let dest = if let Some(entry) = match parse_stream_target_request(obj) {
                Ok(v) => v,
                Err(e) => return e,
            } {
                entry.destination
            } else {
                match destination(obj) {
                    Ok(d) => d,
                    Err(e) => return e,
                }
            };
            if let Err(e) = s.app.outputs.start_broadcast(&dest) {
                return conflict(e);
            }
            let extra = destination_response(&s.app.outputs, &dest, None);
            output_ok(s.app, action, extra)
        }
        "stop-broadcast" => {
            s.app.outputs.stop_broadcast();
            output_ok(s.app, action, json!({}))
        }
        "toggle-record" => {
            let time_ms = match parse_time_ms(obj, s.now_ms) {
                Ok(t) => t,
                Err(e) => return e,
            };
            let mut marker: Option<String> = None;
            if !s.app.outputs.record_to_disk {
                if let Some(path) = s.app.outputs.recording_path.clone() {
                    let index = s.app.outputs.recordings.len() + 1;
                    let doc_title = s.app.documents.first().map(|d| d.title.clone()).unwrap_or_default();
                    match write_recording_marker(&path, index, time_ms, &doc_title) {
                        Ok(p) => {
                            s.app.outputs.recording_markers.push(p.clone());
                            marker = Some(p);
                        }
                        Err(e) => return server_error(format!("cannot write recording marker: {e}")),
                    }
                }
            }
            let record_to_disk = s.app.outputs.toggle_record(time_ms);
            output_ok(s.app, action, json!({ "recordToDisk": record_to_disk, "timeMs": time_ms, "marker": marker }))
        }
        "iso-toggle" => {
            let iso_record = s.app.outputs.toggle_iso();
            output_ok(s.app, action, json!({ "isoRecord": iso_record }))
        }
        "snapshot" => {
            let name = match obj.get("name") {
                None | Some(Value::Null) => format!("snapshot_{}", s.app.outputs.snapshots.len() + 1),
                Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                Some(Value::String(_)) => return bad("'name' must not be empty"),
                Some(_) => return bad("'name' must be a string"),
            };
            let file = OutputState::snapshot_file_name(&name);
            let dir = s.settings.snapshots_dir.clone();
            let (doc_title, live_names): (String, Vec<String>) = match s.app.documents.first() {
                Some(d) => (
                    if d.title.trim().is_empty() { "OpenStage".to_string() } else { d.title.clone() },
                    d.live
                        .iter()
                        .filter_map(|o| *o)
                        .filter_map(|i| d.shots.get(i))
                        .map(|sh| sh.name.clone())
                        .collect(),
                ),
                None => ("OpenStage".to_string(), Vec::new()),
            };
            let live_text = if live_names.is_empty() {
                "NO LIVE SHOT".to_string()
            } else {
                format!("LIVE: {}", live_names.join(" + "))
            };
            let subtitle = format!("T={}.{:03}S  {}", s.now_ms / 1000, s.now_ms % 1000, live_text);
            let seed = crate::fnv1a64(format!("{}|{}|{}", doc_title, name, s.now_ms).as_bytes());
            let (rw, rh) = snapshot::fit_snapshot_size(s.settings.canvas.width, s.settings.canvas.height, 640);
            match snapshot::write_snapshot(&dir, &file, &doc_title, &subtitle, seed, rw, rh) {
                Ok((path, bytes)) => {
                    let recorded = path.to_string_lossy().into_owned();
                    s.app.outputs.snapshots.push(recorded.clone());
                    output_ok(
                        s.app,
                        action,
                        json!({
                            "snapshot": recorded,
                            "file": file,
                            "dir": dir,
                            "bytes": bytes,
                            "width": rw,
                            "height": rh,
                        }),
                    )
                }
                Err(e) => server_error(format!("cannot write snapshot: {e}")),
            }
        }
        other => bad(format!(
            "unknown output action '{other}' (expected add-destination, update-destination, remove-destination, start-broadcast, stop-broadcast, toggle-record, iso-toggle, snapshot)"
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

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> TempDir {
            let p = std::env::temp_dir().join(format!("openstage_actions_{}_{}", name, std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
        fn path(&self) -> &Path { &self.0 }
    }
    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    struct Harness {
        app: App,
        settings: Settings,
        playlists: Vec<Playlist>,
        doc_path: Option<String>,
        _dir: TempDir,
    }

    impl Harness {
        fn new(name: &str, app: App) -> Harness {
            let dir = TempDir::new(name);
            let settings = Settings { snapshots_dir: dir.path().join("snaps").to_string_lossy().into_owned(), ..Settings::default() };
            Harness { app, settings, playlists: default_playlists(), doc_path: None, _dir: dir }
        }
        fn post(&mut self, path: &str, body: Value) -> (u16, Value) {
            self.post_at(path, body, 5_000)
        }
        fn post_at(&mut self, path: &str, body: Value, now_ms: u64) -> (u16, Value) {
            let mut session = Session {
                app: &mut self.app,
                settings: &mut self.settings,
                playlists: &mut self.playlists,
                doc_path: &mut self.doc_path,
                persist_settings: None,
                now_ms,
            };
            route_session(&mut session, path, body.to_string().as_bytes())
        }
    }

    #[test]
    fn switch_and_auto_live_semantics() {
        let mut h = Harness::new("switch", app_with_sample());
        // layer by name, 1-based shot id -> preview + live via Go
        let (st, v) = h.post("/api/v1/actions/switch", json!({"layer": "normal", "shot": 2}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["layer"], "Normal");
        assert_eq!(v["layerIndex"], 3);
        assert_eq!(v["preview"], 2);
        assert_eq!(v["live"], 2);
        assert_eq!(v["durationMs"], 1000);
        // layer by 1-based index
        let (st, v) = h.post("/api/v1/actions/switch?x=1", json!({"layer": 1, "shot": 1}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["live"], 1);
        assert_eq!(h.app.documents[0].live_shot_id(0), Some(0));
        // AutoLive on pushes preview live without Go
        let (st, v) = h.post("/api/v1/actions/auto-live", json!({"on": true}));
        assert_eq!(st, 200);
        assert_eq!(v["on"], true);
        assert_eq!(h.app.documents[0].auto_live, true);
        // unseen preview selection while the flag was off: layer 3 shot 3
        h.app.documents[0].set_auto_live(false);
        h.app.documents[0].preview[2] = Some(2);
        let (st, _) = h.post("/api/v1/actions/auto-live", json!({"on": true}));
        assert_eq!(st, 200);
        assert_eq!(h.app.documents[0].live_shot_id(2), Some(2));
        // invalid inputs
        assert_eq!(h.post("/api/v1/actions/switch", json!({"layer": "nope", "shot": 1})).0, 404);
        assert_eq!(h.post("/api/v1/actions/switch", json!({"layer": "Title", "shot": 9})).0, 400);
        assert_eq!(h.post("/api/v1/actions/switch", json!({"layer": 9, "shot": 1})).0, 404);
        assert_eq!(h.post("/api/v1/actions/switch", json!({"layer": "Title", "shot": 0})).0, 400);
        assert_eq!(h.post("/api/v1/actions/auto-live", json!({"on": "yes"})).0, 400);
    }

    #[test]
    fn transition_speed_and_outputs() {
        let mut h = Harness::new("outputs", App::new());
        h.app.documents.push(Document::new());
        let (st, v) = h.post("/api/v1/actions/transition-speed", json!({"speed": "fastest"}));
        assert_eq!(st, 200);
        assert_eq!(v["durationMs"], 167);
        assert_eq!(h.app.documents[0].transition_speed, "fastest");
        assert_eq!(h.post("/api/v1/actions/transition-speed", json!({"speed": "warp"})).0, 400);

        // start-broadcast requires a registered destination
        assert_eq!(h.post("/api/v1/actions/output", json!({"action": "start-broadcast", "destination": "rtmp://a"})).0, 409);
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://a"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["destinations"], json!(["rtmp://a"]));
        assert_eq!(h.post("/api/v1/actions/output", json!({"action": "add-destination", "destination": "rtmp://a"})).0, 409);
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "start-broadcast", "destination": "rtmp://a"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["broadcast"], true);
        assert_eq!(v["outputs"]["activeDestination"], "rtmp://a");

        // record toggle: explicit time_ms, then default server clock
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 1000}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["recordToDisk"], true);
        assert_eq!(v["outputs"]["activeRecording"]["startedMs"], 1000);
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 2500}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["recordToDisk"], false);
        assert_eq!(v["outputs"]["recordingCount"], 1);
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "toggle-record"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["activeRecording"]["startedMs"], 5000);
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "iso-toggle"}));
        assert_eq!(st, 200);
        assert_eq!(v["outputs"]["isoRecord"], true);

        // snapshot writes a real PNG into snapshots_dir and records its path
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "snapshot", "name": "live_001"}));
        assert_eq!(st, 200, "{v}");
        let recorded = v["snapshot"].as_str().unwrap().to_string();
        assert!(recorded.ends_with("live_001.png"), "{recorded}");
        assert_eq!(v["outputs"]["snapshots"], json!([recorded]));
        let bytes = std::fs::read(&recorded).unwrap();
        assert_eq!(&bytes[..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(bytes.len() as u64, v["bytes"].as_u64().unwrap());
        let (_, v) = h.post("/api/v1/actions/output", json!({"action": "snapshot"}));
        let second = v["snapshot"].as_str().unwrap().to_string();
        assert!(second.ends_with("snapshot_2.png"), "{second}");
        assert!(Path::new(&second).is_file());

        let (_, v) = h.post("/api/v1/actions/output", json!({"action": "stop-broadcast"}));
        assert_eq!(v["outputs"]["broadcast"], false);
        assert_eq!(v["outputs"]["activeDestination"], Value::Null);
        assert_eq!(v["outputs"]["recordToDisk"], true);
        assert_eq!(h.post("/api/v1/actions/output", json!({"action": "nope"})).0, 400);
        assert_eq!(h.post("/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": -1})).0, 400);
        assert_eq!(OutputState::new().destinations.len(), 0);
    }

    #[test]
    fn snapshot_failure_is_reported_without_recording_a_path() {
        let mut h = Harness::new("snapfail", App::new());
        h.app.documents.push(Document::new());
        // snapshots_dir points at an existing regular file -> create_dir_all fails
        let blocker = h._dir.path().join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        h.settings.snapshots_dir = blocker.to_string_lossy().into_owned();
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "snapshot", "name": "x"}));
        assert_eq!(st, 500, "{v}");
        assert!(v["error"].as_str().unwrap().contains("cannot write snapshot"));
        let (_, outs) = h.post("/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 10}));
        assert_eq!(outs["outputs"]["snapshots"], json!([]));
    }

    #[test]
    fn transition_slot_playlists_and_settings() {
        let mut h = Harness::new("stateful", app_with_sample());

        // transition slot 1 -> 2 -> 1; invalid values rejected
        let (st, v) = h.post("/api/v1/actions/transition-slot", json!({"index": 2}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["index"], 2);
        assert_eq!(v["stats"]["activeTransition"], 2);
        assert_eq!(v["stats"]["transitionSlots"][1]["active"], true);
        assert_eq!(v["stats"]["transitionSlots"][0]["active"], false);
        h.post("/api/v1/actions/transition-slot", json!({"index": 1}));
        assert_eq!(h.app.documents[0].active_transition_index, 1);
        for bad in [json!({}), json!({"index": 0}), json!({"index": 3}), json!({"index": "2"})] {
            assert_eq!(h.post("/api/v1/actions/transition-slot", bad).0, 400);
        }

        // playlists: default two empty lists
        assert_eq!(h.playlists.len(), 2);
        let (st, v) = h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": 1, "shot": 2}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["playlist"]["shotIds"], json!([2]));
        assert_eq!(v["stats"]["playlists"][0]["shotIds"], json!([2]));
        // by name
        let (st, v) = h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": "Playlist 1", "shot": 3}));
        assert_eq!(st, 200);
        assert_eq!(v["playlist"]["shotIds"], json!([2, 3]));
        let (st, v) = h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": 2, "shot": 1}));
        assert_eq!(st, 200);
        assert_eq!(v["playlists"][1]["shotIds"], json!([1]));
        let (st, v) = h.post("/api/v1/actions/playlist-remove-shot", json!({"playlist": 1, "shot": 2}));
        assert_eq!(st, 200);
        assert_eq!(v["playlist"]["shotIds"], json!([3]));
        assert_eq!(h.post("/api/v1/actions/playlist-remove-shot", json!({"playlist": 1, "shot": 2})).0, 404);
        let (st, v) = h.post("/api/v1/actions/playlist-clear", json!({"playlist": 2}));
        assert_eq!(st, 200);
        assert_eq!(v["playlist"]["shotIds"], json!([]));
        assert_eq!(v["playlists"][0]["shotIds"], json!([3]));
        for bad in [
            json!({"playlist": 0, "shot": 1}),
            json!({"playlist": 1, "shot": 0}),
            json!({"playlist": 1, "shot": "1"}),
            json!({"playlist": 1}),
        ] {
            assert_eq!(h.post("/api/v1/actions/playlist-add-shot", bad).0, 400);
        }
        assert_eq!(h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": "Nope", "shot": 1})).0, 404);
        assert_eq!(h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": 1, "shot": 9})).0, 400);
        assert_eq!(h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": 3, "shot": 1})).0, 404);
        assert_eq!(h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": 1})).0, 400);

        // settings partial update
        let (st, v) = h.post("/api/v1/actions/settings", json!({"fixed_latency_ms": 220.0, "auto_live_on_by_default": true, "snapshots_dir": "D:/snaps"}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["applied"], json!(["auto_live_on_by_default", "fixed_latency_ms", "snapshots_dir"]));
        assert_eq!(v["settings"]["fixed_latency_ms"], 220.0);
        assert_eq!(h.settings.fixed_latency_ms, 220.0);
        assert!(h.settings.auto_live_on_by_default);
        assert_eq!(h.settings.snapshots_dir, "D:/snaps");
        // invalid patch leaves everything untouched
        let before = h.settings.clone();
        let (st, v) = h.post("/api/v1/actions/settings", json!({"fixed_latency_ms": 50, "canvas": {"width": 0}}));
        assert_eq!(st, 400, "{v}");
        assert!(v["error"].is_string());
        assert_eq!(h.settings, before);
        assert_eq!(h.post("/api/v1/actions/settings", json!({})).0, 400);
        assert_eq!(h.post("/api/v1/actions/settings", json!({"bogus": 1})).0, 400);

        // settings persist when a settings file path is attached
        let settings_file = h._dir.path().join("prefs").join("settings.json");
        let mut session = Session {
            app: &mut h.app,
            settings: &mut h.settings,
            playlists: &mut h.playlists,
            doc_path: &mut h.doc_path,
            persist_settings: Some(&settings_file),
            now_ms: 0,
        };
        let (st, _) = route_session(&mut session, "/api/v1/actions/settings", br#"{"canvas":{"width":1920,"height":1080,"fps":60},"private":{"remember_selection":true}}"#);
        assert_eq!(st, 200);
        drop(session);
        let on_disk = Settings::load(&settings_file).unwrap();
        assert_eq!(on_disk.canvas.width, 1920);
        assert_eq!(on_disk.canvas.height, 1080);
        assert_eq!(on_disk.canvas.fps, 60);
        assert!(on_disk.private.remember_selection);
    }

    #[test]
    fn save_writes_document_and_recall_path_on_reopen() {
        let mut h = Harness::new("save", App::new());
        h.app.open_document("OpenStage", Document::new());
        // no loaded path yet -> 409; explicit path works and becomes the loaded path
        assert_eq!(h.post("/api/v1/actions/save", json!({})).0, 409);
        let saved = h._dir.path().join("nested").join("show.wcst");
        let saved_str = saved.to_string_lossy().into_owned();
        let (st, v) = h.post("/api/v1/actions/save", json!({"path": saved_str}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["path"], saved_str);
        assert!(saved.is_file());
        assert_eq!(h.doc_path.as_deref(), Some(saved_str.as_str()));
        let text = std::fs::read_to_string(&saved).unwrap();
        assert!(text.contains("<document"));
        assert!(Document::from_wcst_str(&text).is_ok());
        // plain save reuses the stored path
        let (st, _) = h.post("/api/v1/actions/save", json!({}));
        assert_eq!(st, 200);
        // open sets the path, mutating state is reflected only when saved again
        let src = h._dir.path().join("in.wcst");
        std::fs::write(&src, SAMPLE).unwrap();
        let (st, _) = h.post("/api/v1/actions/open", json!({"path": src.to_string_lossy()}));
        assert_eq!(st, 200);
        assert_eq!(h.doc_path.as_deref(), Some(src.to_string_lossy().as_ref()));
        let (st, v) = h.post("/api/v1/actions/save", json!({}));
        assert_eq!(st, 200, "{v}");
        let reread = std::fs::read_to_string(&src).unwrap();
        let parsed = Document::from_wcst_str(&reread).unwrap();
        assert_eq!(parsed.shots.len(), 3);
        assert_eq!(parsed.assets.len(), 3);
        assert_eq!(h.post("/api/v1/actions/save", json!({"path": "  "})).0, 400);
    }

    #[test]
    fn recording_marker_written_when_recording_path_set() {
        let mut h = Harness::new("marker", App::new());
        h.app.open_document("Marker Show", Document::new());
        // configured file-style path -> sibling sidecar marker
        let rec_file = h._dir.path().join("rec").join("show.mov");
        h.app.outputs.set_recording_path(rec_file.to_str().unwrap());
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 1000}));
        assert_eq!(st, 200, "{v}");
        let marker = v["marker"].as_str().unwrap().to_string();
        assert!(marker.ends_with("show.mov.openstage.json"), "{marker}");
        let manifest: Value = serde_json::from_str(&std::fs::read_to_string(&marker).unwrap()).unwrap();
        assert_eq!(manifest["kind"], "openstage.recording.marker");
        assert_eq!(manifest["document"], "Marker Show");
        assert_eq!(manifest["startedMs"], 1000);
        assert_eq!(v["outputs"]["recordingMarkers"], json!([marker]));
        assert_eq!(v["outputs"]["recordings"][0]["path"], rec_file.to_str().unwrap());
        // stopping writes no marker
        let (_, v) = h.post("/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 1500}));
        assert_eq!(v["marker"], Value::Null);
        assert_eq!(v["outputs"]["recordingMarkers"].as_array().unwrap().len(), 1);
        assert_eq!(v["outputs"]["recordings"][0]["stoppedMs"], 1500);
        assert_eq!(v["outputs"]["recordings"][0]["durationMs"], 500);
        // directory-style path -> recording_NNN.openstage.json inside the directory
        let rec_dir = h._dir.path().join("rec_dir");
        h.app.outputs.set_recording_path(rec_dir.to_str().unwrap());
        let (st, v) = h.post("/api/v1/actions/output", json!({"action": "toggle-record", "time_ms": 2000}));
        assert_eq!(st, 200, "{v}");
        let marker2 = v["marker"].as_str().unwrap().to_string();
        assert!(marker2.ends_with("recording_002.openstage.json"), "{marker2}");
        assert!(Path::new(&marker2).is_file());
    }

    #[test]
    fn open_replaces_document_and_errors_leave_it_intact() {
        let mut h = Harness::new("open", App::new());
        h.app.open_document("OpenStage", Document::new());
        let path = h._dir.path().join("sample.wcst");
        std::fs::write(&path, SAMPLE).unwrap();
        let path_str = path.to_string_lossy().into_owned();
        let state = h.post("/api/v1/actions/playlist-add-shot", json!({"playlist": 2, "shot": 1}));
        assert_eq!(state.0, 400, "no shots yet");

        let (st, v) = h.post("/api/v1/actions/open", json!({"path": path_str}));
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["ok"], true);
        assert_eq!(v["title"], "sample");
        assert_eq!(v["stats"]["document"]["shots"], 3);
        assert_eq!(v["stats"]["document"]["assets"], 3);
        assert_eq!(h.app.documents.len(), 1);
        assert_eq!(h.app.documents[0].title, "sample");
        assert_eq!(h.doc_path.as_deref(), Some(path_str.as_str()));

        // auto_live_on_by_default applies when opening
        h.settings.auto_live_on_by_default = true;
        let (_, v) = h.post("/api/v1/actions/open", json!({"path": path_str}));
        assert_eq!(v["stats"]["autoLive"], true);

        // failed open (invalid XML) keeps the previous document
        let bad_path = h._dir.path().join("bad.wcst");
        std::fs::write(&bad_path, "<notdocument/>").unwrap();
        let (st, _) = h.post("/api/v1/actions/open", json!({"path": bad_path.to_string_lossy()}));
        assert_eq!(st, 400);
        assert_eq!(h.app.documents.len(), 1);
        assert_eq!(h.app.documents[0].shots.len(), 3);

        let missing = h._dir.path().join("missing.wcst");
        let (st, _) = h.post("/api/v1/actions/open", json!({"path": missing.to_string_lossy()}));
        assert_eq!(st, 404);
        assert_eq!(h.post("/api/v1/actions/open", json!({"path": ""})).0, 400);
        assert_eq!(h.post("/api/v1/actions/open", json!({})).0, 400);
        let mut session = Session {
            app: &mut h.app,
            settings: &mut h.settings,
            playlists: &mut h.playlists,
            doc_path: &mut h.doc_path,
            persist_settings: None,
            now_ms: 0,
        };
        assert_eq!(route_session(&mut session, "/api/v1/actions/open", b"{not json").0, 400);
        assert_eq!(route_session(&mut session, "/api/v1/actions/open", b"[]").0, 400);
        assert_eq!(route_session(&mut session, "/api/v1/actions/unknown", b"{}").0, 404);
    }

    #[test]
    fn route_wrapper_keeps_legacy_signature_and_validates_json() {
        let mut app = app_with_sample();
        assert_eq!(route(&mut app, "/api/v1/actions/open", b"{not json", 0, false).0, 400);
        assert_eq!(route(&mut app, "/api/v1/actions/open", b"[]", 0, false).0, 400);
        assert_eq!(route(&mut app, "/api/v1/actions/unknown", b"{}", 0, false).0, 404);
        assert_eq!(route(&mut app, "/elsewhere", b"{}", 0, false).0, 404);
    }
}
