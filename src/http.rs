//! State JSON builders and a router for OpenStage's own local state feed
//! (paths kept from the documented handler set: `/api/v1/state/{latency,streaming,speedtest}`
//! and `/api/v1/stats.json`; member lists are OpenStage-owned per WC-Q-02 / WC-Q-09).
use serde_json::{json, Value};

use crate::automation::App;
use crate::document::Document;
use crate::latency::LatencyGovernor;
use crate::outputs::OutputState;
use crate::playlists::{default_playlists, playlists_json, Playlist};
use crate::transition::SPEED_DURATIONS_MS;

fn live_shot_ids(doc: &Document) -> Vec<Value> {
    doc.live.iter().map(|s| match s {
        Some(i) => json!(i + 1),
        None => Value::Null,
    }).collect()
}

fn attrs_object(attrs: &[(String, String)]) -> Value {
    let mut map = serde_json::Map::new();
    for (k, v) in attrs {
        map.insert(k.clone(), Value::String(v.clone()));
    }
    Value::Object(map)
}

/// `/api/v1/state/latency` — session credentials + governor state + current live layout.
pub fn state_latency(doc: &Document, gov: &LatencyGovernor, session_id: &str, session_key: &str, qpc_timestamp: u64) -> Value {
    json!({
        "sessionId": session_id,
        "sessionKey": session_key,
        "qpcTimestamp": qpc_timestamp,
        "targetLatencyMs": gov.target_ms,
        "audioDelayMs": gov.audio_delay_ms,
        "maxStepMs": gov.max_step_ms,
        "videoLeadsAudioMs": gov.drift_ms(gov.target_ms, 0.0),
        "autoLive": doc.auto_live,
        "liveShots": live_shot_ids(doc),
    })
}

/// `/api/v1/state/streaming` — active streaming session (no cloud endpoints; local only).
pub fn state_streaming(doc: &Document, session_id: &str, session_key: &str, streaming: bool) -> Value {
    json!({
        "sessionId": session_id,
        "sessionKey": session_key,
        "streaming": streaming,
        "autoLive": doc.auto_live,
        "liveShots": live_shot_ids(doc),
    })
}

/// `/api/v1/state/speedtest` — idle unless the user configured a relay endpoint.
pub fn state_speedtest(session_id: &str, session_key: &str, relay_endpoint: Option<&str>) -> Value {
    json!({
        "sessionId": session_id,
        "sessionKey": session_key,
        "state": if relay_endpoint.is_some() { "idle" } else { "unconfigured" },
        "relayEndpoint": relay_endpoint,
    })
}

/// `/api/v1/state/outputs` — broadcast/record/archive/ISO/snapshot state (own member set).
pub fn state_outputs(out: &OutputState) -> Value {
    json!({
        "broadcast": out.broadcast,
        "recordToDisk": out.record_to_disk,
        "archive": out.archive,
        "isoRecord": out.iso_record,
        "recordingPath": out.recording_path,
        "activeDestination": out.active_stream_destination,
        "destinations": out.destinations,
        "destinationEntries": out.destination_entries.iter().map(|e| e.to_json()).collect::<Vec<_>>(),
        "activeRecording": out.active_recording().map(|r| json!({
            "path": r.path, "startedMs": r.started_ms
        })),
        "recordingCount": out.recordings.len(),
        "recordings": out.recordings.iter().map(|r| json!({
            "path": r.path,
            "startedMs": r.started_ms,
            "stoppedMs": r.stopped_ms,
            "active": r.is_active(),
            "durationMs": r.duration_ms(),
        })).collect::<Vec<_>>(),
        "recordingMarkers": out.recording_markers,
        "snapshots": out.snapshots,
    })
}

/// `/api/v1/stats.json` — OpenStage-owned stats document. Besides the layer
/// layout, shots carry their media path (`media`, from the asset `url`),
/// asset attributes and raw shot node attributes for the Inspector tabs.
/// `playlists` lists the server's playlists (1-based shot IDs).
pub fn stats_json(doc: &Document, playlists: &[Playlist]) -> Value {
    let slots: Vec<Value> = (1..=2u8).map(|i| json!({
        "index": i,
        "name": format!("Transition {i}"),
        "active": doc.active_transition_index == i,
    })).collect();
    json!({
        "document": {
            "title": doc.title,
            "assets": doc.assets.len(),
            "shots": doc.shots.len(),
            "otherChildren": doc.others.len(),
            "rootAttrs": attrs_object(&doc.root_attrs),
        },
        "layers": doc.layer_names,
        "shots": doc.shots.iter().enumerate().map(|(i, s)| {
            let asset = doc.asset_for_shot(i);
            json!({
                "id": i + 1,
                "name": s.name,
                "kind": s.kind,
                "layer": s.layer,
                "uniqueId": s.unique_id,
                "media": doc.shot_media_path((i + 1) as u32),
                "mediaType": asset.map(|a| a.media_type.clone()),
                "assetAttrs": asset.map(|a| attrs_object(&a.attrs)).unwrap_or_else(|| json!({})),
                "shotAttrs": attrs_object(&s.node.attrs),
            })
        }).collect::<Vec<_>>(),
        "preview": doc.preview.iter().map(|s| s.map(|i| i + 1)).collect::<Vec<_>>(),
        "live": doc.live.iter().map(|s| s.map(|i| i + 1)).collect::<Vec<_>>(),
        "autoLive": doc.auto_live,
        "transitionSpeed": doc.transition_speed,
        "transitionSpeeds": SPEED_DURATIONS_MS.iter().map(|(speed, ms)| json!({
            "speed": speed,
            "durationMs": ms,
        })).collect::<Vec<_>>(),
        "activeTransition": doc.active_transition_index,
        "transitionSlots": slots,
        "audioMutedToSpeaker": doc.audio_muted_to_speaker,
        "playlists": playlists_json(playlists),
        "visibleLayers": doc.visible,
    })
}

/// Route a GET against the state feed.  Returns `(status, body)`.
pub fn route(
    app: &App,
    gov: &LatencyGovernor,
    method: &str,
    path: &str,
    session_id: &str,
    session_key: &str,
    qpc_timestamp: u64,
    streaming: bool,
    relay_endpoint: Option<&str>,
) -> (u16, Value) {
    let path = path.split('?').next().unwrap_or(path);
    if method != "GET" {
        return (405, json!({"error": "method not allowed"}));
    }
    let doc = match app.documents.first() {
        Some(d) => d,
        None => return (409, json!({"error": "no document open"})),
    };
    match path {
        "/api/v1/state/latency" => (200, state_latency(doc, gov, session_id, session_key, qpc_timestamp)),
        "/api/v1/state/streaming" => (200, state_streaming(doc, session_id, session_key, streaming)),
        "/api/v1/state/outputs" => (200, state_outputs(&app.outputs)),
        "/api/v1/state/speedtest" => (200, state_speedtest(session_id, session_key, relay_endpoint)),
        "/api/v1/stats.json" => (200, stats_json(doc, &default_playlists())),
        "/api/v1/stats/legend.json" => (200, crate::stats::legend_json(&app.outputs)),
        _ => (404, json!({"error": "not found"})),
    }
}
