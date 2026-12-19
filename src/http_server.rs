//! Loopback-only HTTP server (std-only TCP) for the state feed, action
//! endpoints and the embedded OpenStage Web GUI.
//!
//! Serves on `127.0.0.1:<port>`:
//! - `GET /` (and `/index.html`) -> embedded `ui/index.html`
//! - `GET /ui/app.js`, `GET /ui/style.css` -> embedded Web GUI assets
//! - `GET /api/v1/state/{latency,streaming,speedtest,outputs}`, `GET /api/v1/commands`
//! - `GET /api/v1/stats.json` (object without `args`, curve array with `args`),
//!   `GET /api/v1/stats/legend.json`
//! - `POST /api/v1/actions/{open,switch,auto-live,transition-speed,output,command,...}`
//!
//! The shared [`ServerState`] lives behind a `Mutex` and each connection is
//! handled on its own short-lived thread, so concurrent GUI polling and
//! action requests are serialised safely. The server keeps a fresh [`App`]
//! with one default [`Document`] titled `"OpenStage"` and a
//! [`LatencyGovernor`] configured from `settings.fixed_latency_ms`.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::actions;
use crate::automation::App;
use crate::commands::{self, PlaybackState};
use crate::document::Document;
use crate::http::{self, stats_json};
use crate::latency::LatencyGovernor;
use crate::playlists::{default_playlists, Playlist};
use crate::settings::Settings;
use crate::stats::{self, MetricsRing};
use crate::ui;
use crate::{CommandContext, CommandRegistry};

/// Default app title used by the state server's single document.
pub const DEFAULT_DOCUMENT_TITLE: &str = "OpenStage";
/// Maximum bytes read for a request head (request line + headers).
const MAX_REQUEST_HEAD: usize = 16 * 1024;
/// Maximum request body accepted for POST actions.
const MAX_REQUEST_BODY: usize = 64 * 1024;
/// Socket read/write timeout for a single connection.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(3);

/// Per-server session parameters exposed by the state routes.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    /// Session identifier echoed as `sessionId`.
    pub session_id: String,
    /// Session key echoed as `sessionKey`.
    pub session_key: String,
    /// Whether the streaming state is reported active.
    pub streaming: bool,
    /// Locally configured relay endpoint for `/api/v1/state/speedtest`
    /// (`None` reports `"unconfigured"`).
    pub relay_endpoint: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            session_id: "openstage-local".to_string(),
            session_key: String::new(),
            streaming: false,
            relay_endpoint: None,
        }
    }
}

/// Build the fresh [`App`] served by the state server: one default document
/// titled [`DEFAULT_DOCUMENT_TITLE`].
pub fn default_app() -> App {
    let mut app = App::new();
    app.open_document(DEFAULT_DOCUMENT_TITLE, Document::new());
    app
}

/// Routing state: document model + latency governor + session parameters.
/// `qpcTimestamp` is a monotonic nanosecond counter since the state was created
/// (the platform QPC clock normalised to nanoseconds, as in the verified handlers).
pub struct ServerState {
    pub app: App,
    pub governor: LatencyGovernor,
    pub config: ServerConfig,
    /// Source/task worker lifecycle state (`GET /api/v1/state/tasks`, `POST /api/v1/actions/task`).
    pub tasks: crate::tasks::TaskManager,
    /// Live preferences (initialised from the settings file; editable through
    /// `POST /api/v1/actions/settings`, effective immediately).
    pub settings: Settings,
    /// Playlists for the open document (`Playlist 1`, `Playlist 2` by default).
    pub playlists: Vec<Playlist>,
    /// Filesystem path the current document was opened from / last saved to.
    pub doc_path: Option<String>,
    /// Preloaded command registry: all 679 evidence identifiers, with real
    /// handlers for the mapped core transport/UI commands.
    pub commands: CommandRegistry,
    /// Playback/transport state mutated by command handlers and exposed in state JSON.
    pub playback: PlaybackState,
    /// Last dispatched command name and server-clock timestamp (ms).
    pub last_command: Option<String>,
    pub last_invoked_ms: Option<u64>,
    /// Ring buffer of real server metric samples (`/api/v1/stats.json?args=...`).
    pub metrics: MetricsRing,
    /// Audio meter ballistics state per channel (`/api/v1/audio/meters`).
    pub meters: Vec<crate::audio_meter::AudioMeter>,
    /// Recovered latency governor state (`/api/v1/av-sync`).
    pub av_sync: crate::av_sync::LatencyGovernorState,
    /// Recovered transition bank (`/api/v1/transition-bank`).
    pub transition_bank: crate::transition_bank::TransitionBank,
    /// Multistream destination controller (`/api/v1/multistream`).
    pub multistream: crate::multistream::MultistreamController,
    /// When set, settings updates are persisted to this JSON file.
    settings_path: Option<PathBuf>,
    started: Instant,
}

impl ServerState {
    pub fn new(settings: &Settings, config: ServerConfig) -> Self {
        Self::with_settings_path(settings, config, None)
    }

    /// Build state that also persists settings updates to `settings_path`.
    pub fn with_settings_path(settings: &Settings, config: ServerConfig, settings_path: Option<PathBuf>) -> Self {
        let mut state = Self {
            app: default_app(),
            governor: LatencyGovernor::new(settings.fixed_latency_ms),
            config,
            tasks: crate::tasks::TaskManager::new(5_000),
            settings: settings.clone(),
            playlists: default_playlists(),
            doc_path: None,
            commands: commands::preloaded_registry(),
            playback: PlaybackState::new(),
            last_command: None,
            last_invoked_ms: None,
            metrics: MetricsRing::new(stats::METRICS_RING_CAPACITY),
            meters: vec![crate::audio_meter::AudioMeter::default()],
            av_sync: crate::av_sync::LatencyGovernorState::new(),
            transition_bank: crate::transition_bank::TransitionBank::default(),
            multistream: crate::multistream::MultistreamController::new(Default::default()),
            settings_path,
            started: Instant::now(),
        };
        let footprint = state.state_footprint_bytes();
        state.metrics.push_initial(footprint);
        state
    }

    /// Microseconds since this state was created (server clock).
    pub fn now_usec(&self) -> u64 {
        self.started.elapsed().as_micros().min(u64::MAX as u128) as u64
    }

    /// Own state-footprint gauge in bytes (document XML + outputs JSON + settings JSON
    /// + playlist overhead). Used for the `memory` stat sample; not OS RSS.
    fn state_footprint_bytes(&self) -> u64 {
        let doc_bytes = self
            .app
            .documents
            .first()
            .map(|d| d.to_wcst_string().len() as u64)
            .unwrap_or(0);
        let outputs_bytes = serde_json::to_string(&http::state_outputs(&self.app.outputs))
            .map(|s| s.len() as u64)
            .unwrap_or(0);
        let settings_bytes = serde_json::to_string(&self.settings.to_json())
            .map(|s| s.len() as u64)
            .unwrap_or(0);
        64 + doc_bytes + outputs_bytes + settings_bytes + (self.playlists.len() as u64) * 64
    }

    /// Sample the real server counters into the metric ring (called once per request).
    pub fn sample_metrics(&mut self) {
        let t_usec = self.now_usec();
        let bytes = self.state_footprint_bytes();
        self.metrics.record(t_usec, bytes);
    }

    /// `/api/v1/settings` document: the full settings JSON plus read-only
    /// information for the Preferences pages (version, update source,
    /// settings-file location, live governor values and document path).
    pub fn settings_json(&self) -> Value {
        let mut value = self.settings.to_json();
        if let Value::Object(map) = &mut value {
            map.insert("version".into(), json!(env!("CARGO_PKG_VERSION")));
            map.insert("update_source".into(), Value::Null);
            map.insert(
                "settings_file".into(),
                json!(self.settings_path.as_ref().map(|p| p.to_string_lossy().into_owned())),
            );
            map.insert(
                "latency".into(),
                json!({
                    "targetLatencyMs": self.governor.target_ms,
                    "audioDelayMs": self.governor.audio_delay_ms,
                    "maxStepMs": self.governor.max_step_ms,
                    "videoLeadsAudioMs": self.governor.drift_ms(self.governor.target_ms, 0.0),
                }),
            );
            map.insert("documentPath".into(), json!(self.doc_path));
        }
        value
    }

    /// Execute a command through the preloaded registry and record the invocation.
    /// Returns `false` (unknown command) without side effects when the name is not
    /// registered.  `cmd_main_go_<speed>` is accepted as a prefix-resolved transition
    /// speed command (`slowest|slow|normal|fast|faster|fastest`) because the evidence
    /// inventory carries the `cmd_main_go_` prefix token.
    pub fn execute_command(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let now_ms = self.now_ms();
        if !self.commands.contains(name) {
            let speed = match name.strip_prefix("cmd_main_go_") {
                Some("slowest") => Some("slowest"),
                Some("slow") => Some("slow"),
                Some("normal") => Some("normal"),
                Some("fast") | Some("faster") => Some("fast"),
                Some("fastest") => Some("fastest"),
                _ => None,
            };
            return match speed {
                Some(speed) if self.commands.contains("cmd_main_go_") => {
                    if let Some(doc) = self.app.documents.first_mut() {
                        let _ = doc.set_transition_speed(speed);
                    }
                    self.last_command = Some(name.to_string());
                    self.last_invoked_ms = Some(now_ms);
                    true
                }
                _ => false,
            };
        }
        let executed = {
            let App { documents, outputs } = &mut self.app;
            let mut ctx = CommandContext {
                doc: documents.first_mut(),
                playback: &mut self.playback,
                outputs,
                now_ms,
            };
            self.commands.trigger_with(name, &mut ctx)
        };
        if executed {
            self.last_command = Some(name.to_string());
            self.last_invoked_ms = Some(now_ms);
        }
        executed
    }

    /// Dispatch a `openstage://` or `wirecast://` URI through the preloaded
    /// command registry.  Returns true only when a registered command executed.
    pub fn dispatch_uri(&mut self, uri: &str) -> bool {
        match crate::uri::parse_uri(uri) {
            crate::uri::UriAction::Command { command, .. } => self.execute_command(&command),
            crate::uri::UriAction::Unknown => false,
        }
    }

    /// Command summary included in the state JSON.
    pub fn command_state_json(&self) -> Value {
        json!({
            "registered": self.commands.len(),
            "lastCommand": self.last_command,
            "lastInvokedMs": self.last_invoked_ms,
        })
    }

    /// `/api/v1/stats.json` object response (no `args` query): the OpenStage
    /// document/layer/playlist document plus runtime `playback` and `commands`.
    pub fn stats_object(&self) -> Value {
        let Some(doc) = self.app.documents.first() else {
            return Value::Null;
        };
        let mut value = stats_json(doc, &self.playlists);
        if let Value::Object(map) = &mut value {
            map.insert("playback".into(), self.playback.to_json());
            map.insert("commands".into(), self.command_state_json());
        }
        value
    }

    /// `/api/v1/commands` — registered command count and names.
    pub fn commands_json(&self) -> Value {
        json!({
            "count": self.commands.len(),
            "names": self.commands.names(),
            "lastCommand": self.last_command,
            "lastInvokedMs": self.last_invoked_ms,
        })
    }

    /// `/api/v1/stats.json?args=<JSON>` — specimen-shaped curve array from real samples.
    fn handle_stats_query(&self, raw_args: &str) -> (u16, Value) {
        let query = match stats::parse_args(raw_args) {
            Ok(q) => q,
            Err(e) => return (400, json!({ "error": e })),
        };
        let now_usec = self.now_usec();
        let now_unix_usec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        match stats::query_response(
            &self.metrics,
            &self.app.outputs,
            &query,
            now_usec,
            now_unix_usec,
            self.settings.canvas.fps as f64,
        ) {
            Ok(v) => (200, v),
            Err(e) => (400, json!({ "error": e })),
        }
    }

    /// Let the governor and open document reflect the live settings (called
    /// after any settings update and before state requests).
    fn sync_live_settings(&mut self) {
        self.governor.target_ms = self.settings.fixed_latency_ms;
    }

    /// Combine the HTTP method/path with the state and delegate to [`http::route`].
    /// Read-only view of the JSON state routes (kept for callers that hold `&ServerState`).
    pub fn handle(&self, method: &str, path: &str) -> (u16, Value) {
        let clean = path.split('?').next().unwrap_or(path);
        if clean == "/api/v1/state/tasks" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.tasks.to_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/settings" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.settings_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/commands" {
            if !method.eq_ignore_ascii_case("GET") {
                return (405, json!({ "error": "method not allowed" }));
            }
            return (200, self.commands_json());
        }
        if clean == "/api/v1/stats.json" {
            if !method.eq_ignore_ascii_case("GET") {
                return (405, json!({ "error": "method not allowed" }));
            }
            // Specimen-compatible curve array when `args` is supplied; the
            // OpenStage object document is kept for requests without `args`.
            if let Some(raw_args) = query_param(path, "args") {
                return self.handle_stats_query(&raw_args);
            }
            return match self.app.documents.first() {
                Some(_) => (200, self.stats_object()),
                None => (409, json!({ "error": "no document open" })),
            };
        }
        if clean == "/api/v1/stats/legend.json" {
            if !method.eq_ignore_ascii_case("GET") {
                return (405, json!({ "error": "method not allowed" }));
            }
            if let Some(raw_args) = query_param(path, "args") {
                if let Err(e) = stats::parse_legend_args(&raw_args) {
                    return (400, json!({ "error": e }));
                }
            }
            return (200, stats::legend_json(&self.app.outputs));
        }
        if clean == "/api/v1/audio/meters" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.meters_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/av-sync" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.av_sync_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/transition-bank" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.transition_bank_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/multistream" {
            if method.eq_ignore_ascii_case("GET") {
                return (
                    200,
                    json!({
                        "keys": crate::multistream::API_KEYS.to_vec(),
                        "licenseLimits": crate::multistream::LICENSE_LIMITS.to_vec(),
                        "state": self.multistream.to_json(),
                    }),
                );
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/pm/commands" {
            if !method.eq_ignore_ascii_case("GET") {
                return (405, json!({ "error": "method not allowed" }));
            }
            return (
                200,
                json!({
                    "control": crate::pm_rpc::CONTROL_COMMANDS.to_vec(),
                    "tsrc": crate::pm_rpc::TSRC_COMMANDS.to_vec(),
                    "launchArgsExample": crate::pm_rpc::launch_args("Source1", 19000, "Source", "guid"),
                    "maxPayload": crate::pm_rpc::MAX_PAYLOAD,
                }),
            );
        }
        let ns = self.started.elapsed().as_nanos();
        let qpc = ns.min(u64::MAX as u128) as u64;
        // The live governor target always mirrors the current settings.
        let mut governor = self.governor.clone();
        governor.target_ms = self.settings.fixed_latency_ms;
        http::route(
            &self.app,
            &governor,
            method,
            path,
            &self.config.session_id,
            &self.config.session_key,
            qpc,
            self.config.streaming,
            self.config.relay_endpoint.as_deref(),
        )
    }

    fn post_multistream(&mut self, body: &[u8]) -> (u16, Value) {
        let v: Value = if body.iter().all(|b| b.is_ascii_whitespace()) {
            json!({})
        } else {
            match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            }
        };
        let Some(o) = v.as_object() else {
            return (400, json!({ "error": "body must be a JSON object" }));
        };
        let action = o.get("action").and_then(Value::as_str).unwrap_or("");
        let result = match action {
            "create_session" => {
                let Some(session) = o.get("session_id").and_then(Value::as_str) else {
                    return (400, json!({ "error": "session_id is required" }));
                };
                let region = o.get("region").and_then(Value::as_str).unwrap_or("default");
                let url = o.get("url").and_then(Value::as_str).unwrap_or("");
                self.multistream.create_session(session, region, url).map(|_| json!({}))
            }
            "add_destination" => {
                let Some(id) = o.get("destination_id").and_then(Value::as_str) else {
                    return (400, json!({ "error": "destination_id is required" }));
                };
                let url = o.get("rtmp_url").and_then(Value::as_str).unwrap_or("");
                let key = o.get("rtmp_key").and_then(Value::as_str).unwrap_or("");
                self.multistream.add_destination(id, url, key).map(|_| json!({}))
            }
            "start" => self.multistream.start().map(|_| json!({})),
            "check" => Ok(json!({ "events": self.multistream.check_destinations() })),
            "fail" => {
                let Some(id) = o.get("destination_id").and_then(Value::as_str) else {
                    return (400, json!({ "error": "destination_id is required" }));
                };
                let error = o.get("error").and_then(Value::as_str).unwrap_or("connection failed");
                self.multistream.destination_failed(id, error);
                Ok(json!({}))
            }
            "delete" => {
                self.multistream.delete_session();
                Ok(json!({}))
            }
            "set_limits" => {
                let l = &mut self.multistream.limits;
                if let Some(n) = o.get("max_active_sessions").and_then(Value::as_u64) { l.max_active_sessions = n as u32; }
                if let Some(n) = o.get("max_active_destinations").and_then(Value::as_u64) { l.max_active_destinations = n as u32; }
                if let Some(n) = o.get("max_input_bitrate_kbps").and_then(Value::as_u64) { l.max_input_bitrate_kbps = n as u32; }
                if let Some(n) = o.get("max_session_duration_minutes").and_then(Value::as_u64) { l.max_session_duration_minutes = n as u32; }
                if let Some(n) = o.get("max_outputs").and_then(Value::as_u64) { l.max_outputs = n as u32; }
                Ok(json!({}))
            }
            other => Err(format!("unknown multistream action '{other}'")),
        };
        match result {
            Ok(extra) => {
                let mut out = json!({ "ok": true, "state": self.multistream.to_json() });
                if let (Some(obj), Some(extra_obj)) = (out.as_object_mut(), extra.as_object()) {
                    for (k, v) in extra_obj {
                        obj.insert(k.clone(), v.clone());
                    }
                }
                (200, out)
            }
            Err(e) => (400, json!({ "error": e })),
        }
    }

    /// `GET /api/v1/audio/meters` — current per-channel meter ballistics state.
    pub fn meters_json(&self) -> Value {
        let channels: Vec<Value> = self
            .meters
            .iter()
            .enumerate()
            .map(|(i, m)| {
                json!({
                    "channel": i,
                    "min_db": m.min_db,
                    "max_db": m.max_db,
                    "clamped_db": m.clamped_db,
                    "smoothed": m.smoothed,
                    "peak": m.peak,
                    "peak_db": m.peak_db,
                    "anchor_ts_ns": m.anchor_ts_ns,
                    "peak_ts_ns": m.peak_ts_ns,
                    "dirty_min": m.dirty_min,
                    "dirty_max": m.dirty_max,
                })
            })
            .collect();
        json!({ "channelCount": self.meters.len(), "channels": channels })
    }

    fn post_audio_meters(&mut self, body: &[u8]) -> (u16, Value) {
        let v: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
        };
        let Some(amplitude) = v.get("amplitude").and_then(Value::as_f64) else {
            return (400, json!({ "error": "'amplitude' must be a number" }));
        };
        let channel = v.get("channel").and_then(Value::as_u64).unwrap_or(0) as usize;
        let now_ns = match v.get("now_ns").and_then(Value::as_i64) {
            Some(ns) => ns,
            None => self.now_ms() as i64 * 1_000_000,
        };
        while self.meters.len() <= channel {
            self.meters.push(crate::audio_meter::AudioMeter::default());
        }
        let m = &mut self.meters[channel];
        let changed = m.update(amplitude, now_ns);
        (
            200,
            json!({
                "changed": changed,
                "channel": channel,
                "clamped_db": m.clamped_db,
                "smoothed": m.smoothed,
                "peak": m.peak,
                "peak_db": m.peak_db,
                "dirty_min": m.dirty_min,
                "dirty_max": m.dirty_max,
                "now_ns": now_ns,
            }),
        )
    }

    /// `GET /api/v1/av-sync` — recovered latency governor state.
    pub fn av_sync_json(&self) -> Value {
        let g = &self.av_sync;
        json!({
            "adjustments": g.adjustments,
            "extra_audio_delay_us": g.extra_audio_delay_us,
            "video_leads_us": g.video_leads_us,
            "applied_latency_us": g.applied_latency_us,
            "max_latency_us": g.max_latency_us,
            "max_delay_us": g.max_delay_us,
            "audio_running": g.audio_running,
            "warning_latched": g.warning_latched,
            "flags": g.flags,
            "nodes": g.nodes,
            "primary_node": g.primary_node,
            "primary_accumulator": g.primary_accumulator,
            "video_sum": g.video_sum,
            "video_count": g.video_count,
            "audio_sum": g.audio_sum,
            "audio_count": g.audio_count,
            "queued_avg_us": g.queue.queued_avg_us(),
            "events": g.events,
        })
    }

    fn post_av_sync(&mut self, body: &[u8]) -> (u16, Value) {
        let v: Value = if body.iter().all(|b| b.is_ascii_whitespace()) {
            json!({})
        } else {
            match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            }
        };
        let Some(o) = v.as_object() else {
            return (400, json!({ "error": "body must be a JSON object" }));
        };
        let g = &mut self.av_sync;
        if let Some(val) = o.get("applied_latency_us").and_then(Value::as_i64) {
            g.applied_latency_us = val;
        }
        if let Some(val) = o.get("max_delay_us").and_then(Value::as_i64) {
            g.max_delay_us = val;
        }
        if let Some(val) = o.get("audio_running").and_then(Value::as_bool) {
            g.audio_running = val;
        }
        if let Some(val) = o.get("extra_audio_delay_us").and_then(Value::as_i64) {
            g.extra_audio_delay_us = val;
        }
        if let Some(val) = o.get("max_latency_us").and_then(Value::as_i64) {
            g.max_latency_us = val;
        }
        if let Some(primary) = o.get("primary_node").and_then(Value::as_str) {
            g.primary_node = Some(primary.to_string());
            g.nodes.entry(primary.to_string()).or_insert(0);
        }
        if let Some(queue_us) = o.get("queue_us").and_then(Value::as_i64) {
            let frame_t = o.get("frame_t").and_then(Value::as_i64).unwrap_or(g.last_processed_ts);
            g.queue.push(frame_t, queue_us);
        }
        if let Some(map) = o.get("nodes").and_then(Value::as_object) {
            for (k, val) in map {
                if let Some(n) = val.as_i64() {
                    g.nodes.insert(k.clone(), n);
                }
            }
        }
        // Optional apply_latency_config helper.
        let mut applied = Value::Null;
        if let (Some(max_s), Some(fix_s)) = (
            o.get("maximum_latency_seconds").and_then(Value::as_f64),
            o.get("fixed_latency_seconds").and_then(Value::as_f64),
        ) {
            let use_fixed = o.get("use_fixed").and_then(Value::as_bool).unwrap_or(true);
            let global = o.get("global_latency_us").and_then(Value::as_i64).unwrap_or(0);
            let cfg = crate::av_sync::apply_latency_config(max_s, fix_s, use_fixed, global);
            g.max_latency_us = cfg.max_latency_us;
            g.applied_latency_us = cfg.applied_latency_us;
            applied = json!({
                "max_latency_us": cfg.max_latency_us,
                "target_us": cfg.target_us,
                "request_us": cfg.request_us,
                "applied_latency_us": cfg.applied_latency_us,
                "clamped_to_max": cfg.clamped_to_max,
            });
        }
        let mut outcome = Value::Null;
        if o.contains_key("delta_us") || o.contains_key("video_sum") {
            if let Some(avg) = o.get("sync_averages").and_then(Value::as_object) {
                g.set_sync_averages(
                    avg.get("video_sum").and_then(Value::as_i64).unwrap_or(g.video_sum),
                    avg.get("video_count").and_then(Value::as_i64).unwrap_or(g.video_count),
                    avg.get("audio_sum").and_then(Value::as_i64).unwrap_or(g.audio_sum),
                    avg.get("audio_count").and_then(Value::as_i64).unwrap_or(g.audio_count),
                );
            }
            if let Some(val) = o.get("video_sum").and_then(Value::as_i64) {
                g.video_sum = val;
            }
            if let Some(val) = o.get("video_count").and_then(Value::as_i64) {
                g.video_count = val;
            }
            if let Some(val) = o.get("audio_sum").and_then(Value::as_i64) {
                g.audio_sum = val;
            }
            if let Some(val) = o.get("audio_count").and_then(Value::as_i64) {
                g.audio_count = val;
            }
            let frame_t = o.get("frame_t").and_then(Value::as_i64).unwrap_or(0);
            let frame_count = o.get("frame_count").and_then(Value::as_i64).unwrap_or(0);
            let res = match o.get("delta_us").and_then(Value::as_i64) {
                Some(delta) => g.check_and_adjust_delta(delta, frame_t, frame_count),
                None => g.check_and_adjust(frame_t, frame_count),
            };
            outcome = match res {
                crate::av_sync::AdjustOutcome::NoAverages => json!({ "result": "no_averages" }),
                crate::av_sync::AdjustOutcome::Adjusted { total_us } => {
                    json!({ "result": "adjusted", "total_us": total_us })
                }
                crate::av_sync::AdjustOutcome::WithinTolerance { total_us } => {
                    json!({ "result": "within_tolerance", "total_us": total_us })
                }
                crate::av_sync::AdjustOutcome::AudioNotRunning => json!({ "result": "audio_not_running" }),
            };
        }
        (200, json!({ "ok": true, "state": self.av_sync_json(), "applied": applied, "outcome": outcome }))
    }

    /// `GET /api/v1/transition-bank` — slots, selection and resolved defaults.
    pub fn transition_bank_json(&self) -> Value {
        let bank = &self.transition_bank;
        let selected_id = bank.selected_id();
        json!({
            "unique_ids": bank.unique_ids,
            "selected": bank.selected,
            "selected_id": selected_id,
            "duration_us": crate::transition_bank::transition_duration_us(selected_id, None),
            "interpolator": crate::transition_bank::transition_interpolator(selected_id, None),
            "playlist_default": crate::transition_bank::playlist_transition_default(),
            "document_fields": Value::Object(bank.to_document_fields()),
        })
    }

    fn post_transition_bank(&mut self, body: &[u8]) -> (u16, Value) {
        let v: Value = if body.iter().all(|b| b.is_ascii_whitespace()) {
            json!({})
        } else {
            match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            }
        };
        let Some(o) = v.as_object() else {
            return (400, json!({ "error": "body must be a JSON object" }));
        };
        if let Some(sel) = o.get("selected").and_then(Value::as_u64) {
            if sel > 2 {
                return (400, json!({ "error": "selected must be 0, 1 or 2" }));
            }
            self.transition_bank.selected = sel as u8;
        }
        if let Some(ids) = o.get("unique_ids").and_then(Value::as_array) {
            if ids.len() != 3 || ids.iter().any(|v| !v.is_string()) {
                return (400, json!({ "error": "unique_ids must be an array of three strings" }));
            }
            for (i, v) in ids.iter().enumerate() {
                self.transition_bank.unique_ids[i] = v.as_str().unwrap().to_string();
            }
        }
        if let Some(slot) = o.get("select_slot").and_then(Value::as_u64) {
            if slot > 2 {
                return (400, json!({ "error": "select_slot must be 0, 1 or 2" }));
            }
            self.transition_bank.selected = slot as u8;
        }
        (200, json!({ "ok": true, "bank": self.transition_bank_json() }))
    }

    /// Server clock in whole milliseconds since this state was created.
    /// Used as the default `time_ms` for recording toggles.
    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    /// Route a `POST /api/v1/actions/*` request (body already read).
    /// Returns `(status, json_body)`. Non-action paths return `404`.
    pub fn handle_post(&mut self, path: &str, body: &[u8]) -> (u16, Value) {
        let clean = path.split('?').next().unwrap_or(path);
        if clean == "/api/v1/audio/meters" {
            return self.post_audio_meters(body);
        }
        if clean == "/api/v1/av-sync" {
            return self.post_av_sync(body);
        }
        if clean == "/api/v1/transition-bank" {
            return self.post_transition_bank(body);
        }
        if clean == "/api/v1/pm/rpc" {
            let parsed: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            };
            return (200, crate::pm_rpc::dispatch(&parsed));
        }
        if clean == "/api/v1/multistream" {
            return self.post_multistream(body);
        }
        if clean == "/api/v1/program/render" {
            let parsed: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            };
            let Some(o) = parsed.as_object() else {
                return (400, json!({ "error": "body must be a JSON object" }));
            };
            let (Some(out), Some(layers_v)) = (
                o.get("out").and_then(Value::as_str).filter(|s| !s.trim().is_empty()),
                o.get("inputs").and_then(Value::as_array),
            ) else {
                return (400, json!({ "error": "out and inputs are required" }));
            };
            let width = o.get("width").and_then(Value::as_u64).unwrap_or(1920) as u32;
            let height = o.get("height").and_then(Value::as_u64).unwrap_or(1080) as u32;
            let duration = o.get("duration_secs").and_then(Value::as_f64).unwrap_or(1.0);
            let fps = o.get("fps").and_then(Value::as_u64).unwrap_or(25) as u32;
            let mut inputs = Vec::new();
            for (i, layer) in layers_v.iter().enumerate() {
                let Some(l) = layer.as_object() else {
                    return (400, json!({ "error": format!("inputs[{i}] must be an object") }));
                };
                let Some(path) = l.get("path").and_then(Value::as_str) else {
                    return (400, json!({ "error": format!("inputs[{i}].path is required") }));
                };
                inputs.push(crate::program::LayerInput {
                    path: path.to_string(),
                    x: l.get("x").and_then(Value::as_i64).unwrap_or(0) as i32,
                    y: l.get("y").and_then(Value::as_i64).unwrap_or(0) as i32,
                    width: l.get("width").and_then(Value::as_u64).map(|v| v as u32),
                    height: l.get("height").and_then(Value::as_u64).map(|v| v as u32),
                });
            }
            return match crate::program::render_composite(
                width,
                height,
                duration,
                fps,
                &inputs,
                std::path::Path::new(out),
            ) {
                Ok(report) => (200, report),
                Err(e) => (400, json!({ "error": e })),
            };
        }
        if clean == "/api/v1/stinger/render" {
            let parsed: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            };
            let Some(o) = parsed.as_object() else {
                return (400, json!({ "error": "body must be a JSON object" }));
            };
            let get_path = |key: &str| o.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
            let (Some(a), Some(b), Some(out)) = (get_path("clip_a"), get_path("clip_b"), get_path("out")) else {
                return (400, json!({ "error": "clip_a, clip_b and out are required" }));
            };
            let offset = o.get("offset_secs").and_then(Value::as_f64).unwrap_or(1.0);
            let duration = o.get("duration_secs").and_then(Value::as_f64).unwrap_or(1.0);
            let stinger = get_path("stinger_movie");
            let use_audio = o.get("use_audio").and_then(Value::as_bool).unwrap_or(false);
            return match crate::stinger::render_transition(
                std::path::Path::new(a),
                std::path::Path::new(b),
                std::path::Path::new(out),
                offset,
                duration,
                stinger.map(std::path::Path::new),
                use_audio,
            ) {
                Ok(report) => (200, report),
                Err(e) => (400, json!({ "error": e })),
            };
        }
        if !actions::is_action_path(clean) {
            return (404, json!({ "error": "not found" }));
        }
        if clean == "/api/v1/actions/command" {
            let parsed: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            };
            let Some(name) = parsed
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return (400, json!({ "error": "'name' must be a non-empty string" }));
            };
            if self.execute_command(name) {
                return (
                    200,
                    json!({
                        "executed": true,
                        "registered": true,
                        "command": name,
                        "lastInvokedMs": self.last_invoked_ms,
                    }),
                );
            }
            return (
                404,
                json!({
                    "error": format!("unknown command '{name}'"),
                    "executed": false,
                    "registered": false,
                    "command": name,
                }),
            );
        }
        let now_ms = self.now_ms();
        let result = {
            let mut session = actions::Session {
                app: &mut self.app,
                settings: &mut self.settings,
                playlists: &mut self.playlists,
                doc_path: &mut self.doc_path,
                persist_settings: self.settings_path.as_deref(),
                now_ms,
            };
            actions::route_session(&mut session, clean, body)
        };
        self.sync_live_settings();
        result
    }

    /// Full request dispatch used by the TCP server: embedded GUI assets on
    /// GET, state JSON routes, and POST action endpoints.
    /// `POST /api/v1/actions/task` — mutate the task worker model (own schema).
    fn handle_task_action(&mut self, body: &[u8]) -> (u16, Value) {
        let v: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => return (400, json!({ "error": format!("invalid JSON: {e}") })),
        };
        let action = v.get("action").and_then(Value::as_str).unwrap_or("");
        let name = v.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let now = self.now_ms();
        let res: Result<Value, String> = match action {
            "list" => Ok(self.tasks.to_json()),
            "add" => {
                if name.is_empty() {
                    Err("name is required".into())
                } else {
                    let max = v.get("max_restarts").and_then(Value::as_u64).unwrap_or(2) as u32;
                    let queue = v
                        .get("queue")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("::{name}_queue"));
                    if self.tasks.add_task(crate::tasks::TaskSpec { name: name.clone(), queue, max_restarts: max }) {
                        Ok(json!({ "worker": self.tasks.worker(&name).map(|w| w.to_json()) }))
                    } else {
                        Err("duplicate or invalid task".into())
                    }
                }
            }
            "start" | "stop" | "heartbeat" | "crash" => {
                if name.is_empty() {
                    Err("name is required".into())
                } else {
                    let r = match action {
                        "start" => {
                            let pid = v.get("pid").and_then(Value::as_u64).unwrap_or(1) as u32;
                            self.tasks.start(&name, pid, now)
                        }
                        "stop" => self.tasks.stop(&name),
                        "heartbeat" => self.tasks.heartbeat(&name, now),
                        _ => self.tasks.on_crash(&name, now).map(|_| ()),
                    };
                    match r {
                        Ok(()) => Ok(json!({
                            "worker": self.tasks.worker(&name).map(|w| w.to_json()),
                        })),
                        Err(e) => Err(e),
                    }
                }
            }
            "check-timeouts" => Ok(json!({
                "affected": self.tasks.check_timeouts(now),
                "tasks": self.tasks.to_json(),
            })),
            _ => Err(format!("unknown task action '{action}'")),
        };
        match res {
            Ok(v) => (200, v),
            Err(e) => (400, json!({ "error": e })),
        }
    }

    /// Route a GET `/api/v1/media?path=<file>` (or `?shot=<1-based id>`) request.
    /// Serves local image/video/audio files referenced by shots with `GET`/`206`
    /// byte-range support; unknown types or unreadable files return `404`.
    fn handle_media(&self, target: &str, range_header: Option<&str>) -> ServerResponse {
        let error = |status: u16, msg: String| ServerResponse::json(status, &json!({ "error": msg }), None);
        let path = if let Some(raw) = query_param(target, "path") {
            let p = raw.trim().to_string();
            if p.is_empty() {
                return error(400, "'path' must not be empty".into());
            }
            p
        } else if let Some(shot_raw) = query_param(target, "shot") {
            let shot_id = match shot_raw.trim().parse::<u32>() {
                Ok(n) if n >= 1 => n,
                _ => return error(400, "'shot' must be a positive 1-based shot id".into()),
            };
            let Some(doc) = self.app.documents.first() else {
                return error(404, "no document open".into());
            };
            match doc.shot_media_path(shot_id) {
                Some(p) => p,
                None => return error(404, format!("shot {shot_id} has no media path")),
            }
        } else {
            return error(400, "query parameter 'path' or 'shot' is required".into());
        };

        let Some(content_type) = media_content_type(&path) else {
            return error(404, format!("unsupported media type for '{path}'"));
        };
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => return error(404, format!("cannot read media '{path}': {e}")),
        };
        let total = bytes.len() as u64;
        if let Some(header) = range_header {
            match parse_range(header, total) {
                Ok(Some((start, end))) => {
                    let slice = bytes[start as usize..=end as usize].to_vec();
                    return ServerResponse::new(206, content_type, slice, None)
                        .with_header("Accept-Ranges", "bytes")
                        .with_header("Content-Range", format!("bytes {start}-{end}/{total}"));
                }
                Ok(None) => {}
                Err(()) => {
                    return ServerResponse::json(416, &json!({ "error": "range not satisfiable" }), None)
                        .with_header("Content-Range", format!("bytes */{total}"));
                }
            }
        }
        ServerResponse::new(200, content_type, bytes, None).with_header("Accept-Ranges", "bytes")
    }

    pub fn handle_request(&mut self, method: &str, target: &str, body: &[u8]) -> ServerResponse {
        self.handle_request_with_range(method, target, None, body)
    }

    /// Full request dispatch with an optional HTTP `Range` header value.
    pub fn handle_request_with_range(
        &mut self,
        method: &str,
        target: &str,
        range_header: Option<&str>,
        body: &[u8],
    ) -> ServerResponse {
        let clean = target.split('?').next().unwrap_or(target);
        let method = method.to_ascii_uppercase();
        // One real metric sample per served request.
        self.sample_metrics();
        match method.as_str() {
            "GET" => {
                if actions::is_action_path(clean) {
                    return ServerResponse::json(
                        405,
                        &json!({ "error": "method not allowed" }),
                        Some("POST"),
                    );
                }
                if clean == "/api/v1/media" {
                    return self.handle_media(target, range_header);
                }
                if let Some(asset) = ui::asset(clean) {
                    return ServerResponse::new(200, asset.content_type, asset.body.into_bytes(), None);
                }
                let (status, value) = self.handle("GET", target);
                ServerResponse::json(status, &value, None)
            }
            "POST" => {
                if clean == "/api/v1/actions/task" {
                    let (status, value) = self.handle_task_action(body);
                    return ServerResponse::json(status, &value, None);
                }
                let study_route = matches!(
                    clean,
                    "/api/v1/audio/meters"
                        | "/api/v1/av-sync"
                        | "/api/v1/transition-bank"
                        | "/api/v1/pm/rpc"
                        | "/api/v1/multistream"
                        | "/api/v1/program/render"
                        | "/api/v1/stinger/render"
                );
                if study_route || actions::is_action_path(clean) {
                    let (status, value) = self.handle_post(target, body);
                    return ServerResponse::json(status, &value, None);
                }
                // POST on state routes keeps the historical 405 + `Allow: GET`.
                let (status, value) = self.handle("POST", target);
                let allow = if status == 405 { Some("GET") } else { None };
                ServerResponse::json(status, &value, allow)
            }
            other => {
                let (status, value) = self.handle(other, target);
                let allow = if status == 405 { Some("GET") } else { None };
                ServerResponse::json(status, &value, allow)
            }
        }
    }
}

/// Content type for a local media file by extension (`None` = not a supported
/// image / video / audio type). Used by `GET /api/v1/media`.
pub fn media_content_type(path: &str) -> Option<&'static str> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (_, ext) = file.rsplit_once('.')?;
    Some(match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        _ => return None,
    })
}

/// Percent-decode a query-string component (`+` becomes a space).
fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(h), Some(l)) = (hi, lo) {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// First value of query parameter `key` in `target` (decoded), if present.
pub fn query_param(target: &str, key: &str) -> Option<String> {
    let (_, query) = target.split_once('?')?;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(k) == key {
            return Some(percent_decode(v));
        }
    }
    None
}

/// Parse a single-range `Range: bytes=<start>-<end>` header against a resource
/// of `total` bytes. `Ok(None)` = unit is not `bytes` (serve the full body);
/// `Err(())` = malformed or unsatisfiable range (respond `416`).
pub fn parse_range(header: &str, total: u64) -> Result<Option<(u64, u64)>, ()> {
    let header = header.trim();
    let (unit, specs) = header.split_once('=').ok_or(())?;
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return Ok(None);
    }
    let spec = specs.split(',').next().unwrap_or("").trim();
    let (start_raw, end_raw) = spec.split_once('-').ok_or(())?;
    let start_raw = start_raw.trim();
    let end_raw = end_raw.trim();
    if total == 0 {
        return Err(());
    }
    if start_raw.is_empty() {
        let suffix: u64 = end_raw.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = total.saturating_sub(suffix);
        return Ok(Some((start, total - 1)));
    }
    let start: u64 = start_raw.parse().map_err(|_| ())?;
    if start >= total {
        return Err(());
    }
    let end = if end_raw.is_empty() {
        total - 1
    } else {
        end_raw.parse::<u64>().map_err(|_| ())?.min(total - 1)
    };
    if start > end {
        return Err(());
    }
    Ok(Some((start, end)))
}

/// One HTTP response produced by [`ServerState::handle_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Value of the `Allow` header (only written for `405`).
    pub allow: Option<&'static str>,
    /// Additional response headers (e.g. `Accept-Ranges`, `Content-Range`).
    pub headers: Vec<(String, String)>,
}

impl ServerResponse {
    pub fn new(status: u16, content_type: &'static str, body: Vec<u8>, allow: Option<&'static str>) -> Self {
        Self { status, content_type, body, allow, headers: Vec::new() }
    }

    /// Attach an extra response header (builder style).
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn json(status: u16, value: &Value, allow: Option<&'static str>) -> Self {
        let payload = serde_json::to_string(value)
            .unwrap_or_else(|_| "{\"error\":\"serialisation\"}".to_string());
        Self::new(status, "application/json", payload.into_bytes(), allow)
    }

    /// Body interpreted as UTF-8 text (lossy).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Running loopback HTTP server. Stops its accept loop and joins the thread on
/// [`HttpServer::stop`] or drop.
pub struct HttpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl HttpServer {
    /// Bind `addr` (e.g. `"127.0.0.1:8789"` or `"127.0.0.1:0"` for an ephemeral
    /// port) and start the accept-loop thread.
    pub fn bind(addr: &str, settings: &Settings, config: ServerConfig) -> std::io::Result<HttpServer> {
        let listener = TcpListener::bind(addr)?;
        Ok(Self::from_listener(listener, settings, config))
    }

    /// Start from an already-bound listener (use `127.0.0.1:0` and
    /// [`HttpServer::local_addr`] to discover the port).
    pub fn from_listener(listener: TcpListener, settings: &Settings, config: ServerConfig) -> HttpServer {
        let addr = listener.local_addr().unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)));
        let _ = listener.set_nonblocking(true);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        // Only persist settings updates when an explicit settings path is
        // configured (portable installs / tests); otherwise the operator-owned
        // settings file is read-only for the running server.
        let persist = std::env::var_os(crate::settings::SETTINGS_PATH_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let state = Arc::new(Mutex::new(ServerState::with_settings_path(settings, config, persist)));
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let st = Arc::clone(&state);
                        thread::spawn(move || handle_connection(stream, &st));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        HttpServer { addr, stop, handle: Some(handle) }
    }

    pub fn local_addr(&self) -> SocketAddr { self.addr }

    /// Signal the accept loop to stop and wait for the thread to exit.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) { self.stop(); }
}

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<ServerState>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(CONNECTION_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECTION_TIMEOUT));

    let request = match read_request(&mut stream) {
        ReadOutcome::Request(r) => r,
        ReadOutcome::Closed => return,
        ReadOutcome::BadRequest => {
            let resp = ServerResponse::json(400, &json!({ "error": "bad request" }), None);
            let _ = write_response(&mut stream, &resp);
            return;
        }
        ReadOutcome::TooLarge => {
            let resp = ServerResponse::json(413, &json!({ "error": "request too large" }), None);
            let _ = write_response(&mut stream, &resp);
            return;
        }
    };
    let response = {
        let mut guard = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.handle_request_with_range(&request.method, &request.target, request.range.as_deref(), &request.body)
    };
    let _ = write_response(&mut stream, &response);
}

/// A parsed HTTP request (request line, `Range` header and body; headers other
/// than `Content-Length` / `Range` are ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawRequest {
    method: String,
    target: String,
    range: Option<String>,
    body: Vec<u8>,
}

enum ReadOutcome {
    Request(RawRequest),
    Closed,
    BadRequest,
    TooLarge,
}

/// Read one HTTP request: head up to `\r\n\r\n` (or `\n\n`) and then exactly
/// `Content-Length` body bytes (capped at [`MAX_REQUEST_BODY`]).
fn read_request(stream: &mut TcpStream) -> ReadOutcome {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 2048];
    let mut head_len: Option<usize> = None;
    let mut content_length: usize = 0;

    loop {
        if let Some(hl) = head_len {
            if buf.len() >= hl + content_length {
                break;
            }
        } else if buf.len() > MAX_REQUEST_HEAD {
            return ReadOutcome::TooLarge;
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return ReadOutcome::Closed,
        }
        if head_len.is_none() {
            if let Some(pos) = find_head_end(&buf) {
                if pos > MAX_REQUEST_HEAD {
                    return ReadOutcome::TooLarge;
                }
                let sep_len = if buf[pos..].starts_with(b"\r\n\r\n") { 4 } else { 2 };
                let head_text = String::from_utf8_lossy(&buf[..pos]);
                match parse_content_length(&head_text) {
                    Ok(n) if n <= MAX_REQUEST_BODY => content_length = n,
                    Ok(_) => return ReadOutcome::TooLarge,
                    Err(()) => return ReadOutcome::BadRequest,
                }
                head_len = Some(pos + sep_len);
            }
        }
    }

    let Some(hl) = head_len else {
        return if buf.is_empty() { ReadOutcome::Closed } else { ReadOutcome::BadRequest };
    };
    if buf.len() < hl {
        return ReadOutcome::BadRequest;
    }
    let head_text = String::from_utf8_lossy(&buf[..hl]).into_owned();
    let Some((method, target)) = parse_request_line(&head_text) else {
        return ReadOutcome::BadRequest;
    };
    let body_end = (hl + content_length).min(buf.len());
    let range = parse_range_header(&head_text);
    ReadOutcome::Request(RawRequest { method, target, range, body: buf[hl..body_end].to_vec() })
}

/// Extract the `Range` request header value, if present.
fn parse_range_header(head: &str) -> Option<String> {
    for line in head.lines().skip(1) {
        let line = line.trim_end_matches('\r');
        let Some((name, value)) = line.split_once(':') else { continue };
        if name.trim().eq_ignore_ascii_case("range") {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
        .or_else(|| buf.windows(2).position(|w| w == b"\n\n"))
}

/// Parse `Content-Length` from a request head. Missing means `0`; a negative,
/// non-numeric or overflowing value is rejected.
fn parse_content_length(head: &str) -> Result<usize, ()> {
    let mut value: Option<usize> = None;
    for line in head.lines().skip(1) {
        let line = line.trim_end_matches('\r');
        let Some((name, raw)) = line.split_once(':') else { continue };
        if name.trim().eq_ignore_ascii_case("content-length") {
            let raw = raw.trim();
            if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return Err(());
            }
            let n: usize = raw.parse().map_err(|_| ())?;
            if let Some(prev) = value {
                if prev != n {
                    return Err(());
                }
            }
            value = Some(n);
        }
    }
    Ok(value.unwrap_or(0))
}

/// Parse `METHOD target HTTP/1.x` from the request head. `None` when malformed.
pub fn parse_request_line(head: &str) -> Option<(String, String)> {
    let line = head.lines().next()?.trim_end_matches('\r');
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next()?;
    if method.is_empty() || target.is_empty() || !version.starts_with("HTTP/") {
        return None;
    }
    Some((method.to_ascii_uppercase(), target.to_string()))
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

fn write_response(stream: &mut TcpStream, resp: &ServerResponse) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ct}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n",
        status = resp.status,
        reason = reason_phrase(resp.status),
        ct = resp.content_type,
        len = resp.body.len(),
    );
    if resp.status == 405 {
        head.push_str(&format!("Allow: {}\r\n", resp.allow.unwrap_or("GET")));
    }
    for (name, value) in &resp.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_line_parsing() {
        assert_eq!(
            parse_request_line("GET /api/v1/stats.json HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some(("GET".into(), "/api/v1/stats.json".into()))
        );
        assert_eq!(
            parse_request_line("post /api/v1/stats.json HTTP/1.0\n\n"),
            Some(("POST".into(), "/api/v1/stats.json".into()))
        );
        assert_eq!(parse_request_line("garbage"), None);
        assert_eq!(parse_request_line("GET /only-two-parts"), None);
    }

    #[test]
    fn content_length_parsing() {
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\nHost: x"), Ok(0));
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\ncontent-length: 42\r\n"), Ok(42));
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 5\r\n"), Ok(5));
        assert!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: -1\r\n").is_err());
        assert!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: abc\r\n").is_err());
        assert!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n").is_err());
    }

    #[test]
    fn state_routes_use_settings_latency_and_default_document() {
        let settings = Settings { fixed_latency_ms: 140.0, ..Settings::default() };
        let state = ServerState::new(&settings, ServerConfig { session_id: "sid".into(), session_key: "key".into(), streaming: true, relay_endpoint: None });
        let (st, body) = state.handle("GET", "/api/v1/state/latency");
        assert_eq!(st, 200);
        assert_eq!(body["targetLatencyMs"], 140.0);
        assert_eq!(body["sessionId"], "sid");
        assert!(body["qpcTimestamp"].as_u64().is_some());
        let (st, body) = state.handle("GET", "/api/v1/stats.json");
        assert_eq!(st, 200);
        assert_eq!(body["document"]["title"], "OpenStage");
        assert_eq!(state.handle("POST", "/api/v1/stats.json").0, 405);
        assert_eq!(state.handle("GET", "/nope").0, 404);
    }

    #[test]
    fn handle_request_serves_ui_assets_and_actions() {
        let settings = Settings::default();
        let mut state = ServerState::new(&settings, ServerConfig::default());

        let resp = state.handle_request("GET", "/", &[]);
        assert_eq!(resp.status, 200);
        assert_eq!(resp.content_type, "text/html; charset=utf-8");
        let html = resp.text();
        assert!(html.contains("OpenStage"));
        assert!(html.contains("/ui/app.js"));
        assert!(html.contains("/ui/style.css"));

        let resp = state.handle_request("GET", "/ui/app.js", &[]);
        assert_eq!(resp.status, 200);
        assert!(resp.content_type.starts_with("text/javascript"));
        let resp = state.handle_request("GET", "/ui/style.css", &[]);
        assert_eq!(resp.status, 200);
        assert!(resp.content_type.starts_with("text/css"));

        // state route + unknown asset
        let resp = state.handle_request("GET", "/api/v1/state/outputs", &[]);
        assert_eq!(resp.status, 200);
        assert_eq!(resp.content_type, "application/json");
        assert_eq!(state.handle_request("GET", "/ui/nope.js", &[]).status, 404);

        // action endpoints mutate the shared state
        let resp = state.handle_request("POST", "/api/v1/actions/auto-live", br#"{"on":true}"#);
        assert_eq!(resp.status, 200, "{}", resp.text());
        let resp = state.handle_request("POST", "/api/v1/actions/output", br#"{"action":"add-destination","destination":"rtmp://studio"}"#);
        assert_eq!(resp.status, 200, "{}", resp.text());
        let resp = state.handle_request("POST", "/api/v1/actions/output", br#"{"action":"start-broadcast","destination":"rtmp://studio"}"#);
        assert_eq!(resp.status, 200, "{}", resp.text());
        let resp = state.handle_request("GET", "/api/v1/state/outputs", &[]);
        let v: Value = serde_json::from_str(&resp.text()).unwrap();
        assert_eq!(v["broadcast"], true);
        assert_eq!(v["activeDestination"], "rtmp://studio");

        // method mismatches
        let resp = state.handle_request("POST", "/api/v1/stats.json", &[]);
        assert_eq!(resp.status, 405);
        assert_eq!(resp.allow, Some("GET"));
        let resp = state.handle_request("GET", "/api/v1/actions/open", &[]);
        assert_eq!(resp.status, 405);
        assert_eq!(resp.allow, Some("POST"));
        assert_eq!(state.handle_request("POST", "/api/v1/actions/open", b"{bad").status, 400);
    }
}
