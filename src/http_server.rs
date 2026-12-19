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
//! - `POST /api/v1/webhooks/test` (outbound JSON webhook delivery) and
//!   `GET /api/v1/webhooks` (capabilities)
//!
//! The shared [`ServerState`] lives behind a `Mutex` and each connection is
//! handled on its own short-lived thread, so concurrent GUI polling and
//! action requests are serialised safely. The server keeps a fresh [`App`]
//! with one default [`Document`] titled `"OpenStage"` and a
//! [`LatencyGovernor`] configured from `settings.fixed_latency_ms`.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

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

/// Prepared parameters for one multipart MJPEG keyed monitor stream.
#[derive(Clone)]
pub struct KeyedStreamSpec {
    pub path: String,
    pub keying: Option<crate::program::LayerKeying>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub start_time: f64,
    pub is_still: bool,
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
    /// Program compositor configuration used by output actions.
    pub program: crate::program::ProgramConfig,
    /// Encoder preset catalog (built-in + user-saved custom presets).
    pub encoder_presets: crate::encoder_catalog::EncoderPresetStore,
    /// Outbound ffmpeg live publishers (`/api/v1/publish`).
    pub publish: crate::publish::PublishManager,
    /// Last successful program compositor render report.
    pub last_program_render: Option<Value>,
    /// Last real audio analysis report (`POST /api/v1/audio/analyze`).
    pub last_audio_analysis: Option<Value>,
    /// Counter used to derive deterministic default render output names.
    pub program_render_count: u32,
    /// When set, multistream state is persisted to this JSON file.
    multistream_path: Option<PathBuf>,
    /// When set, custom encoder presets are persisted to this JSON file.
    preset_path: Option<PathBuf>,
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
        let multistream_path = std::env::var_os("OPENSTAGE_MULTISTREAM_PATH")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| settings_path.as_ref().map(|p| p.with_file_name("multistream.json")));
        let multistream = multistream_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|v| crate::multistream::MultistreamController::from_persist_json(&v))
            .unwrap_or_else(|| crate::multistream::MultistreamController::new(Default::default()));
        // Presets always persist: env override > settings sibling > default
        // platform settings directory sibling (`encoder-presets.json`).
        let preset_path = Some(crate::encoder_catalog::default_preset_path(
            settings_path.as_deref(),
        ));
        let encoder_presets = preset_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|v| crate::encoder_catalog::EncoderPresetStore::from_json(&v))
            .unwrap_or_else(crate::encoder_catalog::EncoderPresetStore::new);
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
            multistream,
            program: crate::program::ProgramConfig::default(),
            encoder_presets,
            publish: crate::publish::PublishManager::new(),
            last_program_render: None,
            last_audio_analysis: None,
            program_render_count: 0,
            multistream_path,
            preset_path,
            settings_path,
            started: Instant::now(),
        };
        if let Some(doc) = state.app.documents.first_mut() {
            doc.transition_bank = state.transition_bank.clone();
        }
        let footprint = state.state_footprint_bytes();
        state.metrics.push_initial(footprint);
        state
    }

    fn persist_multistream(&self) {
        let Some(path) = &self.multistream_path else { return };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        if let Ok(mut text) = serde_json::to_string_pretty(&self.multistream.to_persist_json()) {
            text.push('\n');
            let _ = std::fs::write(path, text);
        }
    }

    fn persist_encoder_presets(&self) {
        let Some(path) = &self.preset_path else { return };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        if let Ok(mut text) = serde_json::to_string_pretty(&self.encoder_presets.to_persist_json()) {
            text.push('\n');
            let _ = std::fs::write(path, text);
        }
    }

    /// `GET/POST /api/v1/encoder-presets` — list/select/save/delete presets.
    fn post_encoder_presets(&mut self, body: &[u8]) -> (u16, Value) {
        let parsed: Value = if body.iter().all(|b| b.is_ascii_whitespace()) {
            json!({})
        } else {
            match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            }
        };
        let Some(obj) = parsed.as_object() else {
            return (400, json!({ "error": "body must be a JSON object" }));
        };
        let action = match obj.get("action") {
            None | Some(Value::Null) => "list",
            Some(Value::String(s)) => s.trim(),
            Some(_) => return (400, json!({ "error": "'action' must be a string" })),
        };
        let id_arg = |required: bool| -> Result<Option<String>, (u16, Value)> {
            match obj.get("id").or_else(|| obj.get("preset_id")).or_else(|| obj.get("presetId")) {
                None | Some(Value::Null) if !required => Ok(None),
                None | Some(Value::Null) => Err((400, json!({ "error": "'id' is required" }))),
                Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
                Some(Value::String(_)) => Err((400, json!({ "error": "'id' must not be empty" }))),
                Some(_) => Err((400, json!({ "error": "'id' must be a string" }))),
            }
        };
        let mut response = match action {
            "list" => {
                let mut v = self.encoder_presets.to_json();
                if let Some(m) = v.as_object_mut() {
                    m.insert("ok".into(), json!(true));
                    m.insert("action".into(), json!("list"));
                }
                v
            }
            "select" => {
                let id = match id_arg(true) {
                    Ok(Some(id)) => id,
                    Ok(None) => unreachable!(),
                    Err(e) => return e,
                };
                match self.encoder_presets.select(&id) {
                    Ok(p) => {
                        self.persist_encoder_presets();
                        let mut v = self.encoder_presets.to_json();
                        if let Some(m) = v.as_object_mut() {
                            m.insert("ok".into(), json!(true));
                            m.insert("action".into(), json!("select"));
                            m.insert("preset".into(), p.to_json());
                        }
                        v
                    }
                    Err(e) => return (404, json!({ "error": e })),
                }
            }
            "save" => match self.encoder_presets.save(obj) {
                Ok(saved) => {
                    self.app.outputs.sync_destination_preset(&saved);
                    self.persist_encoder_presets();
                    let mut v = self.encoder_presets.to_json();
                    if let Some(m) = v.as_object_mut() {
                        m.insert("ok".into(), json!(true));
                        m.insert("action".into(), json!("save"));
                        m.insert("preset".into(), saved.to_json());
                    }
                    v
                }
                Err(e) => return (400, json!({ "error": e })),
            },
            "delete" => {
                let id = match id_arg(true) {
                    Ok(Some(id)) => id,
                    Ok(None) => unreachable!(),
                    Err(e) => return e,
                };
                let builtin = crate::encoder_catalog::builtin_by_id(&id).is_some();
                match self.encoder_presets.delete(&id) {
                    Ok(()) => {
                        self.app.outputs.mark_destination_preset_missing(&id);
                        self.persist_encoder_presets();
                        let mut v = self.encoder_presets.to_json();
                        if let Some(m) = v.as_object_mut() {
                            m.insert("ok".into(), json!(true));
                            m.insert("action".into(), json!("delete"));
                            m.insert("deleted".into(), json!(id));
                        }
                        v
                    }
                    Err(e) if builtin => return (409, json!({ "error": e })),
                    Err(e) => return (404, json!({ "error": e })),
                }
            }
            other => {
                return (
                    400,
                    json!({ "error": format!("unknown encoder preset action '{other}' (expected list, select, save, delete)") }),
                )
            }
        };
        if let Some(m) = response.as_object_mut() {
            m.insert("outputs".into(), crate::http::state_outputs(&self.app.outputs));
        }
        (200, response)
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
        if clean == "/api/v1/hwaccel" {
            if !method.eq_ignore_ascii_case("GET") {
                return (405, json!({ "error": "method not allowed" }));
            }
            let probe = query_param(path, "probe")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            return (200, crate::hwaccel::capabilities_json(probe));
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
        if clean == "/api/v1/program" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.program_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/encoder-presets" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.encoder_presets.to_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/publish" || clean == "/api/v1/state/publish" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, self.publish.status_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/webhooks" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, crate::webhook::capabilities_json());
            }
            return (405, json!({ "error": "method not allowed" }));
        }
        if clean == "/api/v1/audio/analysis" {
            if method.eq_ignore_ascii_case("GET") {
                return (200, json!({ "analysis": self.last_audio_analysis }));
            }
            return (405, json!({ "error": "method not allowed" }));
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

    /// `GET /api/v1/program` — configured compositor inputs plus the last render.
    pub fn program_json(&self) -> Value {
        json!({
            "config": self.program.to_json(),
            "lastRender": self.last_program_render,
            "renderCount": self.program_render_count,
        })
    }

    /// Route an `/api/v1/actions/*` body through `actions::route_session`
    /// while keeping the document's transition bank and live settings in sync.
    fn route_actions(&mut self, clean: &str, body: &[u8]) -> (u16, Value) {
        let action = clean
            .strip_prefix(actions::ACTIONS_PREFIX)
            .unwrap_or("")
            .trim_matches('/')
            .to_string();
        if action != "open" {
            if let Some(doc) = self.app.documents.first_mut() {
                doc.transition_bank = self.transition_bank.clone();
            }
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
        if action == "open" && result.0 == 200 {
            if let Some(doc) = self.app.documents.first() {
                self.transition_bank = doc.transition_bank.clone();
            }
        }
        self.sync_live_settings();
        result
    }

    /// Derive the mp4 output path for a program render triggered by an output
    /// action when no explicit `out`/`program_out` was configured.
    fn derive_program_out(&self, action: &str, explicit: Option<&str>) -> String {
        if let Some(p) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            return p.to_string();
        }
        if action == "start-broadcast" {
            let dir = std::env::temp_dir().join("openstage_program_renders");
            return dir
                .join(format!("broadcast_{:03}.program.mp4", self.program_render_count + 1))
                .to_string_lossy()
                .into_owned();
        }
        // toggle-record: prefer the configured recording path.
        if let Some(rec) = self.app.outputs.recording_path.clone() {
            let trimmed = rec.trim();
            if !trimmed.is_empty() {
                let p = Path::new(trimmed);
                let has_ext = p.extension().and_then(|e| e.to_str()).map(|e| !e.is_empty()).unwrap_or(false);
                if has_ext {
                    if trimmed.to_ascii_lowercase().ends_with(".mp4") {
                        return trimmed.to_string();
                    }
                    return p
                        .with_extension("program.mp4")
                        .to_string_lossy()
                        .into_owned();
                }
                return p
                    .join(format!("recording_{:03}.program.mp4", self.app.outputs.recordings.len() + 1))
                    .to_string_lossy()
                    .into_owned();
            }
        }
        let dir = std::env::temp_dir().join("openstage_program_renders");
        dir.join(format!("record_{:03}.program.mp4", self.app.outputs.recordings.len() + 1))
            .to_string_lossy()
            .into_owned()
    }

    // ---- outbound publish + multistream sync helpers -------------------

    fn ms_destination_id(dest: &str) -> String {
        format!("dest-{:016x}", crate::fnv1a64(dest.as_bytes()))
    }

    fn reconcile_publish(&mut self) {
        let now = self.now_ms();
        self.publish.reconcile(now, Some(&mut self.app.outputs));
    }

    /// Link/unlink a destination with the multistream controller according to
    /// its `addToMultistream` flag. Auto-creates the default local session when
    /// no session exists and a link is requested.
    fn sync_multistream_destination(&mut self, dest: &str) -> Value {
        let Some(entry) = self.app.outputs.destination_entry(dest).cloned() else {
            return json!({ "ok": false, "linked": false, "error": format!("unknown destination: {dest}") });
        };
        let id = Self::ms_destination_id(dest);
        if !entry.add_to_multistream {
            return match self.multistream.remote_remove_destination(&id) {
                Ok(info) => {
                    let removed = info.get("removed").and_then(Value::as_bool).unwrap_or(false);
                    let transport = info.get("transport").cloned().unwrap_or(Value::Null);
                    if removed || transport == "http" {
                        self.persist_multistream();
                    }
                    json!({
                        "ok": true,
                        "linked": false,
                        "removed": removed,
                        "destinationId": id,
                        "transport": transport,
                        "status": info.get("status").cloned().unwrap_or(Value::Null),
                    })
                }
                Err(e) => json!({
                    "ok": false,
                    "linked": true,
                    "removed": false,
                    "destinationId": id,
                    "error": e,
                }),
            };
        }
        if self.multistream.session_id.is_none() {
            let created = if self.multistream.base_url.is_some() {
                self.multistream.remote_create_session(
                    crate::multistream::DEFAULT_MULTISTREAM_SESSION_ID,
                    crate::multistream::DEFAULT_MULTISTREAM_REGION,
                    crate::multistream::DEFAULT_MULTISTREAM_SESSION_URL,
                )
            } else {
                self.multistream
                    .create_session(
                        crate::multistream::DEFAULT_MULTISTREAM_SESSION_ID,
                        crate::multistream::DEFAULT_MULTISTREAM_REGION,
                        crate::multistream::DEFAULT_MULTISTREAM_SESSION_URL,
                    )
                    .map(|_| json!({ "transport": "offline", "status": null }))
            };
            if let Err(e) = created {
                return json!({
                    "ok": false,
                    "linked": false,
                    "destinationId": id,
                    "error": e,
                });
            }
        }
        match self
            .multistream
            .remote_add_destination(&id, &entry.target, &entry.stream_key)
        {
            Ok(info) => {
                self.persist_multistream();
                json!({
                    "ok": true,
                    "linked": true,
                    "destinationId": id,
                    "transport": info.get("transport").cloned().unwrap_or(Value::Null),
                    "status": info.get("status").cloned().unwrap_or(Value::Null),
                })
            }
            Err(e) => {
                self.persist_multistream();
                json!({
                    "ok": false,
                    "linked": false,
                    "destinationId": id,
                    "error": e,
                })
            }
        }
    }

    fn request_publish_destination(
        &self,
        obj: &Map<String, Value>,
    ) -> Result<Option<String>, (u16, Value)> {
        match crate::actions::parse_stream_target_request(obj) {
            Ok(Some(entry)) => Ok(Some(entry.destination)),
            Ok(None) => match obj.get("destination") {
                Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
                Some(Value::String(_)) => Err((400, json!({ "error": "'destination' must not be empty" }))),
                Some(_) => Err((400, json!({ "error": "'destination' must be a string" }))),
                None => Ok(None),
            },
            Err(e) => Err(e),
        }
    }

    /// Resolve the media source for a publisher: explicit `source`/`input`/
    /// `media` body field, then a freshly rendered program out, destination
    /// `location` when it is an existing file, configured program `out`, or the
    /// last program render output when it exists.
    fn resolve_publish_source(
        &self,
        entry: &crate::outputs::DestinationEntry,
        obj: &Map<String, Value>,
        rendered_out: Option<&str>,
    ) -> Result<Option<String>, String> {
        for key in ["source", "input", "media", "publish_source", "publishSource"] {
            if let Some(v) = obj.get(key) {
                if v.is_null() {
                    continue;
                }
                let s = v
                    .as_str()
                    .ok_or_else(|| format!("'{key}' must be a string"))?
                    .trim();
                if !s.is_empty() {
                    return Ok(Some(s.to_string()));
                }
            }
        }
        if let Some(out) = rendered_out {
            if Path::new(out).is_file() {
                return Ok(Some(out.to_string()));
            }
        }
        let loc = entry.location.trim();
        if !loc.is_empty() && Path::new(loc).is_file() {
            return Ok(Some(loc.to_string()));
        }
        if let Some(out) = &self.program.out {
            if Path::new(out).is_file() {
                return Ok(Some(out.clone()));
            }
        }
        if let Some(out) = self
            .last_program_render
            .as_ref()
            .and_then(|r| r.get("out"))
            .and_then(Value::as_str)
        {
            if Path::new(out).is_file() {
                return Ok(Some(out.to_string()));
            }
        }
        Ok(None)
    }

    /// Merge optional publisher encode fields from the destination metadata
    /// with request overrides (`encode`/`publish_encode`/`encode_options`
    /// nested objects then top-level fields) into a JSON map suitable for
    /// `hwaccel::EncodeOptions::from_json`.
    fn encode_options_map_for_publish(
        &self,
        entry: &crate::outputs::DestinationEntry,
        obj: &Map<String, Value>,
    ) -> Map<String, Value> {
        let mut map = Map::new();
        if !entry.encode_prefer.trim().is_empty() {
            map.insert("prefer".into(), json!(entry.encode_prefer));
        }
        if let Some(v) = &entry.encode_encoder {
            map.insert("encoder".into(), json!(v));
        }
        if let Some(v) = &entry.encode_device {
            map.insert("device".into(), json!(v));
        }
        if entry.encode_force_gpu {
            map.insert("force_gpu".into(), json!(true));
        }
        if let Some(v) = entry.encode_threads {
            map.insert("threads".into(), json!(v));
        }
        if let Some(v) = entry.encode_filter_threads {
            map.insert("filter_threads".into(), json!(v));
        }
        if let Some(v) = entry.encode_low_priority {
            map.insert("low_priority".into(), json!(v));
        }
        let allowed = [
            "codec",
            "prefer",
            "encoder",
            "device",
            "gpu",
            "force_gpu",
            "threads",
            "filter_threads",
            "low_priority",
        ];
        for nested_key in ["encode", "publish_encode", "publishEncode", "encode_options", "encodeOptions"] {
            if let Some(Value::Object(nested)) = obj.get(nested_key) {
                for key in allowed {
                    if let Some(v) = nested.get(key) {
                        map.insert(key.to_string(), v.clone());
                    }
                }
            }
        }
        for key in allowed {
            if let Some(v) = obj.get(key) {
                map.insert(key.to_string(), v.clone());
            }
        }
        map
    }

    /// Validate/plan and start a publisher for a registered destination.
    /// When `require_source` is false and no source resolves, returns `Ok(None)`
    /// (legacy broadcast-state-only behavior). Errors are `(status, body)`.
    fn start_publisher_for(
        &mut self,
        dest: &str,
        obj: &Map<String, Value>,
        rendered_out: Option<&str>,
        require_source: bool,
    ) -> Result<Option<Value>, (u16, Value)> {
        let Some(entry) = self.app.outputs.destination_entry(dest).cloned() else {
            if require_source {
                return Err((409, json!({ "error": format!("unknown destination: {dest}") })));
            }
            return Ok(None);
        };
        let source = match self.resolve_publish_source(&entry, obj, rendered_out) {
            Ok(s) => s,
            Err(e) => return Err((400, json!({ "error": e }))),
        };
        let Some(source) = source else {
            if require_source {
                return Err((
                    400,
                    json!({ "error": "'source' is required for live publish (or configure a destination location / program out file)" }),
                ));
            }
            return Ok(None);
        };
        let encode_map = self.encode_options_map_for_publish(&entry, obj);
        let encode_opts = match crate::hwaccel::EncodeOptions::from_json(&encode_map) {
            Ok(o) => o,
            Err(e) => return Err((400, json!({ "error": format!("invalid encode options: {e}") }))),
        };
        let caption = match crate::publish::CaptionAuthoring::from_request(obj) {
            Ok(c) => c,
            Err(e) => return Err((400, json!({ "error": e }))),
        };
        let preset = self.encoder_presets.find(&entry.encoding_preset);
        let plan = match crate::publish::plan_publish_request(
            &entry,
            preset.as_ref(),
            &source,
            &encode_opts,
            &caption,
        ) {
            Ok(p) => p,
            Err(e) => return Err((400, json!({ "error": e }))),
        };
        let now = self.now_ms();
        // Single active broadcast: stop a publisher on another destination first
        // (this also clears its broadcast state so a failure cannot leave a
        // stale live state behind).
        if let Some(old) = self.publish.active_destination() {
            if old != dest {
                self.publish.stop(&old, now, Some(&mut self.app.outputs));
            }
        }
        match self.publish.start(plan, now) {
            Ok(record) => Ok(Some(record.to_json())),
            Err(e) => {
                let status = if e.starts_with("capacity:") { 429 } else { 400 };
                Err((status, json!({ "error": e })))
            }
        }
    }

    /// Dedicated `publish` output action: starts the publisher and activates
    /// the broadcast destination in `OutputState`.
    fn action_publish(&mut self, obj: &Map<String, Value>) -> (u16, Value) {
        let dest = match self.request_publish_destination(obj) {
            Ok(Some(d)) => d,
            Ok(None) => {
                return (
                    400,
                    json!({ "error": "'destination' or 'target' is required for this action" }),
                )
            }
            Err(e) => return e,
        };
        let record = match self.start_publisher_for(&dest, obj, None, true) {
            Ok(Some(rec)) => rec,
            Ok(None) => return (400, json!({ "error": "no publisher started" })),
            Err(e) => return e,
        };
        if let Err(e) = self.app.outputs.start_broadcast(&dest) {
            let now = self.now_ms();
            self.publish.stop(&dest, now, None);
            return (409, json!({ "error": e }));
        }
        let now = self.now_ms();
        self.publish.stop_except(&dest, now);
        (
            200,
            json!({
                "ok": true,
                "action": "publish",
                "destination": dest,
                "publish": record,
                "publishStatus": self.publish.status_json(),
                "outputs": crate::http::state_outputs(&self.app.outputs),
            }),
        )
    }

    /// `unpublish` / `stop-publish`: stop one destination publisher (and its
    /// broadcast state) or all publishers when no destination is supplied.
    fn action_unpublish(&mut self, obj: &Map<String, Value>) -> (u16, Value) {
        let dest = match self.request_publish_destination(obj) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let now = self.now_ms();
        if let Some(dest) = dest {
            let stopped = self.publish.stop(&dest, now, Some(&mut self.app.outputs));
            if self.app.outputs.active_stream_destination.as_deref() == Some(dest.as_str()) {
                self.app.outputs.stop_broadcast();
            }
            let mut value = json!({
                "ok": true,
                "action": "unpublish",
                "destination": dest,
                "stopped": stopped.is_some(),
                "publishStatus": self.publish.status_json(),
                "outputs": crate::http::state_outputs(&self.app.outputs),
            });
            if let Some(rec) = stopped {
                if let Some(m) = value.as_object_mut() {
                    m.insert("publish".into(), rec.to_json());
                }
            }
            (200, value)
        } else {
            let stopped = self.publish.stop_all(now, Some(&mut self.app.outputs));
            (
                200,
                json!({
                    "ok": true,
                    "action": "unpublish",
                    "stopped": !stopped.is_empty(),
                    "stoppedPublishers": stopped.iter().map(crate::publish::PublishRecord::to_json).collect::<Vec<_>>(),
                    "publishStatus": self.publish.status_json(),
                    "outputs": crate::http::state_outputs(&self.app.outputs),
                }),
            )
        }
    }

    /// `POST /api/v1/publish`: `status`/`list`, `publish`/`start`, `unpublish`/`stop`.
    fn post_publish_endpoint(&mut self, body: &[u8]) -> (u16, Value) {
        let parsed: Value = if body.iter().all(|b| b.is_ascii_whitespace()) {
            json!({})
        } else {
            match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": format!("invalid JSON body: {e}") })),
            }
        };
        let Some(obj) = parsed.as_object() else {
            return (400, json!({ "error": "body must be a JSON object" }));
        };
        let action = match obj.get("action") {
            None | Some(Value::Null) => "status",
            Some(Value::String(s)) => s.trim(),
            Some(_) => return (400, json!({ "error": "'action' must be a string" })),
        };
        match action {
            "status" | "list" => {
                self.reconcile_publish();
                (200, self.publish.status_json())
            }
            "publish" | "start" => self.action_publish(obj),
            "unpublish" | "stop" => self.action_unpublish(obj),
            other => (
                400,
                json!({ "error": format!("unknown publish action '{other}' (expected status, publish, unpublish)") }),
            ),
        }
    }

    /// `POST /api/v1/webhooks/test`: deliver one JSON webhook `POST` to a
    /// validated `http://`/`https://` URL (`url` required; optional `event`
    /// and `payload`). Returns `200` with delivery metadata when the endpoint
    /// answered 2xx, `502` with the same metadata (status/headers/body/error)
    /// for redirects, non-2xx responses and transport/TLS failures, and `400`
    /// for invalid JSON or input validation errors.
    fn post_webhook_test(&mut self, body: &[u8]) -> (u16, Value) {
        let parsed: Value = if body.iter().all(|b| b.is_ascii_whitespace()) {
            json!({})
        } else {
            match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => {
                    return (
                        400,
                        json!({ "ok": false, "delivered": false, "error": format!("invalid JSON body: {e}") }),
                    )
                }
            }
        };
        let Some(obj) = parsed.as_object() else {
            return (
                400,
                json!({ "ok": false, "delivered": false, "error": "body must be a JSON object" }),
            );
        };
        let url = match obj.get("url") {
            Some(Value::String(s)) if !s.trim().is_empty() => s.as_str(),
            Some(Value::String(_)) | None | Some(Value::Null) => {
                return (
                    400,
                    json!({ "ok": false, "delivered": false, "error": "webhook: 'url' is required" }),
                )
            }
            Some(_) => {
                return (
                    400,
                    json!({ "ok": false, "delivered": false, "error": "webhook: 'url' must be a string" }),
                )
            }
        };
        let event = match obj.get("event") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(_) => {
                return (
                    400,
                    json!({ "ok": false, "delivered": false, "error": "webhook: 'event' must be a string" }),
                )
            }
        };
        let payload = obj.get("payload");
        let options = crate::webhook::WebhookOptions::from_env();
        match crate::webhook::deliver(url, event, payload, &options) {
            Ok(delivery) => {
                let mut value = delivery.to_json();
                if let Some(m) = value.as_object_mut() {
                    m.insert("ok".into(), json!(delivery.delivered));
                }
                let status = if delivery.delivered { 200 } else { 502 };
                (status, value)
            }
            Err(e) => (
                400,
                json!({ "ok": false, "delivered": false, "error": e }),
            ),
        }
    }

    /// Handle `POST /api/v1/actions/output`: `configure-program` stores the
    /// compositor configuration; `start-broadcast` / `toggle-record` (when
    /// starting) invoke the ffmpeg program compositor when inputs are
    /// configured, attach the `programRender` report, then delegate the output
    /// state change to the existing action handler.
    fn post_output_action(&mut self, body: &[u8]) -> (u16, Value) {
        let parsed: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => return self.route_actions("/api/v1/actions/output", body),
        };
        let Some(obj) = parsed.as_object() else {
            return self.route_actions("/api/v1/actions/output", body);
        };
        let action = obj.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
        if action == "configure-program" {
            if let Err(e) = self.program.apply_json(obj) {
                return (400, json!({ "error": e }));
            }
            return (200, json!({ "ok": true, "action": "configure-program", "program": self.program.to_json() }));
        }
        if action == "configure-keying" {
            let layer_val = obj
                .get("layer")
                .or_else(|| obj.get("layer_index"))
                .or_else(|| obj.get("layerIndex"));
            let Some(layer_v) = layer_val else {
                return (400, json!({ "error": "'layer' is required (0-based program layer index)" }));
            };
            let Some(layer_u64) = layer_v.as_u64() else {
                return (400, json!({ "error": "'layer' must be a non-negative integer" }));
            };
            let layer = layer_u64 as usize;
            let keying = match crate::program::parse_keying_config(obj) {
                Ok(k) => k,
                Err(e) => return (400, json!({ "error": e })),
            };
            let existing = self.program.inputs.len();
            if layer < existing {
                if let Err(e) = self.program.set_layer_keying(layer, keying) {
                    return (400, json!({ "error": e }));
                }
            } else if layer == existing {
                let Some(path) = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return (400, json!({ "error": "a new keying layer requires 'path'" }));
                };
                if path.chars().any(|c| c.is_control()) {
                    return (400, json!({ "error": "'path' must not contain control characters" }));
                }
                let x = obj.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
                let y = obj.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
                let parse_dim = |key: &str, max: u64| -> Result<Option<u32>, (u16, Value)> {
                    match obj.get(key) {
                        None | Some(Value::Null) => Ok(None),
                        Some(v) => match v.as_u64() {
                            Some(n) if n >= 1 && n <= max => Ok(Some(n as u32)),
                            _ => Err((400, json!({ "error": format!("'{key}' must be an integer 1..={max}") }))),
                        },
                    }
                };
                let width = match parse_dim("width", 7680) {
                    Ok(w) => w,
                    Err(e) => return e,
                };
                let height = match parse_dim("height", 4320) {
                    Ok(h) => h,
                    Err(e) => return e,
                };
                self.program.push_layer(crate::program::LayerInput {
                    path: path.to_string(),
                    x,
                    y,
                    width,
                    height,
                    keying,
                });
            } else {
                return (
                    400,
                    json!({ "error": format!("layer index {layer} out of range ({existing} program layer(s) configured)") }),
                );
            }
            return (
                200,
                json!({
                    "ok": true,
                    "action": "configure-keying",
                    "layer": layer,
                    "program": self.program.to_json(),
                }),
            );
        }
        self.reconcile_publish();
        if action == "publish" {
            return self.action_publish(obj);
        }
        if action == "unpublish" || action == "stop-publish" {
            return self.action_unpublish(obj);
        }
        if action == "stop-broadcast" {
            let now = self.now_ms();
            let stopped = self.publish.stop_all(now, None);
            let (status, mut value) = self.route_actions("/api/v1/actions/output", body);
            if status == 200 {
                if let Some(m) = value.as_object_mut() {
                    m.insert("publishStatus".into(), self.publish.status_json());
                    match stopped.last() {
                        Some(rec) => {
                            m.insert("publish".into(), rec.to_json());
                        }
                        None => {
                            m.insert("publish".into(), Value::Null);
                        }
                    }
                }
            }
            return (status, value);
        }
        // Destination add/update requests that name an encoding preset are
        // enriched with the catalog preset snapshot and default bitrate.
        let mut enriched_body: Option<Vec<u8>> = None;
        if action == "add-destination" || action == "update-destination" {
            let preset_id = obj
                .get("encoding_preset")
                .or_else(|| obj.get("encodingPreset"))
                .or_else(|| obj.get("preset"))
                .or_else(|| obj.get("preset_id"))
                .or_else(|| obj.get("presetId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(id) = preset_id {
                match self.encoder_presets.find(id) {
                    Some(p) => {
                        let mut m = obj.clone();
                        m.insert("encoding_preset".into(), json!(p.id));
                        m.insert("preset_name".into(), json!(p.name));
                        m.insert("output_format".into(), json!(p.format));
                        m.insert("preset_width".into(), json!(p.width));
                        m.insert("preset_height".into(), json!(p.height));
                        m.insert("preset_fps".into(), json!(p.fps));
                        let has_bitrate = obj.get("bitrate_kbps").is_some()
                            || obj.get("bitrateKbps").is_some()
                            || obj.get("bitrate").is_some()
                            || obj.get("video_bitrate_kbps").is_some();
                        if !has_bitrate {
                            m.insert("bitrate_kbps".into(), json!(p.bitrate_kbps));
                        }
                        enriched_body = serde_json::to_vec(&Value::Object(m)).ok();
                    }
                    None => {
                        return (400, json!({ "error": format!("unknown encoding preset '{id}'") }));
                    }
                }
            }
        }
        let forward: &[u8] = enriched_body.as_deref().unwrap_or(body);
        if action == "add-destination" || action == "update-destination" {
            let (status, mut value) = self.route_actions("/api/v1/actions/output", forward);
            if status == 200 {
                if let Some(dest) = value
                    .get("destination")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                {
                    let sync = self.sync_multistream_destination(&dest);
                    let ms_state = self.multistream.to_json();
                    if let Some(m) = value.as_object_mut() {
                        m.insert("multistreamSync".into(), sync);
                        m.insert("multistream".into(), ms_state);
                    }
                }
            }
            return (status, value);
        }
        if action == "remove-destination" {
            let pre_dest = obj
                .get("destination")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let (status, mut value) = self.route_actions("/api/v1/actions/output", forward);
            if status == 200 {
                let dest = pre_dest.or_else(|| {
                    value
                        .get("destination")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
                if let Some(dest) = dest {
                    let now = self.now_ms();
                    let stopped = self.publish.stop(&dest, now, None);
                    let id = Self::ms_destination_id(&dest);
                    let ms_sync = match self.multistream.remote_remove_destination(&id) {
                        Ok(info) => {
                            let removed = info.get("removed").and_then(Value::as_bool).unwrap_or(false);
                            if removed || info.get("transport").and_then(Value::as_str) == Some("http") {
                                self.persist_multistream();
                            }
                            json!({
                                "ok": true,
                                "removed": removed,
                                "destinationId": id,
                                "transport": info.get("transport").cloned().unwrap_or(Value::Null),
                                "status": info.get("status").cloned().unwrap_or(Value::Null),
                            })
                        }
                        Err(e) => json!({
                            "ok": false,
                            "removed": false,
                            "destinationId": id,
                            "error": e,
                        }),
                    };
                    let publish_status = self.publish.status_json();
                    let ms_state = self.multistream.to_json();
                    if let Some(m) = value.as_object_mut() {
                        m.insert("publishStatus".into(), publish_status);
                        if let Some(rec) = stopped {
                            m.insert("publish".into(), rec.to_json());
                        }
                        m.insert("multistreamSync".into(), ms_sync);
                        m.insert("multistream".into(), ms_state);
                    }
                }
            }
            return (status, value);
        }
        let is_start = action == "start-broadcast"
            || (action == "toggle-record" && !self.app.outputs.record_to_disk);
        if !is_start {
            return self.route_actions("/api/v1/actions/output", forward);
        }
        // Per-request overrides merged over the stored configuration.
        let mut effective = self.program.clone();
        if let Err(e) = effective.apply_json(obj) {
            return (400, json!({ "error": e }));
        }
        let mut program_report: Option<Value> = None;
        let mut rendered_out: Option<String> = None;
        if !effective.inputs.is_empty() {
            let out = self.derive_program_out(action, effective.out.as_deref());
            let render_options = crate::program::render_options_from_json(obj);
            let report = match crate::program::render_composite_with_options(
                effective.width(),
                effective.height(),
                effective.duration_secs(),
                effective.fps(),
                &effective.inputs,
                Path::new(&out),
                &render_options,
            ) {
                Ok(mut r) => {
                    if let Some(m) = r.as_object_mut() {
                        m.insert("triggeredBy".into(), json!(action));
                        m.insert("status".into(), json!("rendered"));
                    }
                    r
                }
                Err(e) => {
                    let status = if e.starts_with("capacity:") { 429 } else { 400 };
                    return (
                        status,
                        json!({ "error": format!("program render failed: {e}"), "programRender": { "ok": false, "error": e } }),
                    );
                }
            };
            self.program_render_count = self.program_render_count.saturating_add(1);
            self.last_program_render = Some(report.clone());
            rendered_out = Some(out);
            program_report = Some(report);
        }
        let mut publish_dest: Option<String> = None;
        let mut publish_record: Option<Value> = None;
        if action == "start-broadcast" {
            match self.request_publish_destination(obj) {
                Ok(Some(dest)) => {
                    match self.start_publisher_for(
                        &dest,
                        obj,
                        rendered_out.as_deref(),
                        false,
                    ) {
                        Ok(Some(rec)) => {
                            publish_dest = Some(dest);
                            publish_record = Some(rec);
                        }
                        Ok(None) => {}
                        Err(e) => return e,
                    }
                }
                Ok(None) => {}
                Err(e) => return e,
            }
        }
        let (status, mut value) = self.route_actions("/api/v1/actions/output", forward);
        if status != 200 {
            if let Some(dest) = publish_dest {
                let now = self.now_ms();
                self.publish.stop(&dest, now, None);
            }
            return (status, value);
        }
        if action == "start-broadcast" {
            if let Some(dest) = &publish_dest {
                let now = self.now_ms();
                self.publish.stop_except(dest, now);
            }
            let publish_status = self.publish.status_json();
            let started = publish_dest.is_some();
            if let Some(m) = value.as_object_mut() {
                if let Some(rep) = program_report {
                    m.insert("programRender".into(), rep);
                }
                if let Some(rec) = publish_record {
                    m.insert("publish".into(), rec);
                }
                m.insert("publisherStarted".into(), json!(started));
                m.insert("publishStatus".into(), publish_status);
            }
        } else if let Some(m) = value.as_object_mut() {
            if let Some(rep) = program_report {
                m.insert("programRender".into(), rep);
            }
        }
        (status, value)
    }

    /// `POST /api/v1/audio/analyze` (alias `/api/v1/actions/audio-analyze`):
    /// analyze a real WAV (pure Rust) or ffmpeg-decodable media file, feed the
    /// per-channel [`AudioMeter`] ballistics and update the latency governor
    /// with the real queue samples/residual.
    fn post_audio_analyze(&mut self, body: &[u8]) -> (u16, Value) {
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
        let Some(path) = o.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            return (400, json!({ "error": "'path' must be a non-empty string" }));
        };
        let block_ms = o.get("block_ms").and_then(Value::as_f64).unwrap_or(crate::audio_analyze::DEFAULT_BLOCK_MS);
        let min_db = o.get("min_db").and_then(Value::as_f64).unwrap_or(crate::audio_meter::DEFAULT_MIN_DB);
        let max_db = o.get("max_db").and_then(Value::as_f64).unwrap_or(crate::audio_meter::DEFAULT_MAX_DB);
        let start_ns = match o.get("start_ns").and_then(Value::as_i64) {
            Some(ns) => ns,
            None => self.started.elapsed().as_nanos().min(i64::MAX as u128) as i64,
        };
        let channels = o.get("channels").and_then(Value::as_u64).map(|c| c as u32);
        let sample_rate = o.get("sample_rate").and_then(Value::as_u64).map(|c| c as u32);
        let include_timeline = o.get("include_timeline").and_then(Value::as_bool).unwrap_or(false);
        let analysis = match crate::audio_analyze::analyze_file(
            Path::new(path),
            start_ns,
            block_ms,
            min_db,
            max_db,
            channels,
            sample_rate,
        ) {
            Ok(a) => a,
            Err(e) => return (400, json!({ "error": e })),
        };

        // Replace the ring of meter ballistics with the analyzed channels.
        self.meters = analysis.per_channel.iter().map(|c| c.meter.clone()).collect();
        let mut report = analysis.to_json(include_timeline);
        if let Some(m) = report.as_object_mut() {
            m.insert("ok".into(), Value::Bool(true));
            m.insert("path".into(), json!(path));
        }

        // Feed the latency governor with the real queue samples/residual.
        let feed = o.get("feed_av_sync").and_then(Value::as_bool).unwrap_or(true);
        let mut av_result = Value::Null;
        if feed {
            let g = &mut self.av_sync;
            let primary = o
                .get("node")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| g.primary_node.clone())
                .unwrap_or_else(|| "main".to_string());
            g.primary_node = Some(primary.clone());
            g.nodes.entry(primary).or_insert(0);
            g.audio_running = true;
            g.queue = crate::av_sync::QueueWindow::new(
                o.get("queue_window_ns").and_then(Value::as_i64).unwrap_or(500_000_000),
            );
            for b in 1..analysis.blocks {
                let ts = analysis.start_ns.saturating_add(
                    (b as i128 * analysis.block_frames as i128 * 1_000_000_000i128
                        / analysis.sample_rate as i128) as i64,
                );
                if let Some(sample) = analysis.queue_samples_us.get(b - 1) {
                    g.queue.push(ts, *sample);
                }
            }
            let queued_avg_us = g.queue.queued_avg_us();
            let queue_sample_count = g.queue.len();
            // Latency configuration (defaults mirror the fixed-latency target).
            let max_latency_s = o.get("maximum_latency_seconds").and_then(Value::as_f64).unwrap_or(1.0);
            let fixed_latency_s = match o.get("fixed_latency_seconds").and_then(Value::as_f64) {
                Some(s) => s,
                None => {
                    let ms = o.get("fixed_latency_ms").and_then(Value::as_f64).unwrap_or(self.settings.fixed_latency_ms);
                    ms / 1000.0
                }
            };
            let use_fixed = o.get("use_fixed").and_then(Value::as_bool).unwrap_or(true);
            let global = o.get("global_latency_us").and_then(Value::as_i64).unwrap_or(0);
            let cfg = crate::av_sync::apply_latency_config(max_latency_s, fixed_latency_s, use_fixed, global);
            g.max_latency_us = cfg.max_latency_us;
            g.applied_latency_us = cfg.applied_latency_us;
            g.max_delay_us = o
                .get("max_delay_us")
                .or_else(|| o.get("video_delay_us"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if let Some(video_ms) = o.get("video_timestamp_ms").and_then(Value::as_i64) {
                // Real comparison: video timestamp vs measured audio duration.
                g.set_sync_averages(video_ms, 1, analysis.duration_secs.mul_add(1000.0, 0.0) as i64, 1);
            }
            let frame_t = analysis.end_ns;
            let frame_count = analysis.frames as i64;
            let outcome = if o.contains_key("video_timestamp_ms") {
                g.check_and_adjust(frame_t, frame_count)
            } else {
                // Audio-only analysis: no video timestamp delta, so keep the
                // queue/residual accounting path with delta 0.
                g.check_and_adjust_delta(0, frame_t, frame_count)
            };
            let residual_us = match &outcome {
                crate::av_sync::AdjustOutcome::Adjusted { total_us }
                | crate::av_sync::AdjustOutcome::WithinTolerance { total_us } => Some(*total_us),
                _ => None,
            };
            let (result_name, total_us) = match &outcome {
                crate::av_sync::AdjustOutcome::NoAverages => ("no_averages", None),
                crate::av_sync::AdjustOutcome::Adjusted { total_us } => ("adjusted", Some(*total_us)),
                crate::av_sync::AdjustOutcome::WithinTolerance { total_us } => ("within_tolerance", Some(*total_us)),
                crate::av_sync::AdjustOutcome::AudioNotRunning => ("audio_not_running", None),
            };
            av_result = json!({
                "fed": true,
                "result": result_name,
                "total_us": total_us,
                "residual_us": residual_us,
                "queued_avg_us": queued_avg_us,
                "queue_sample_count": queue_sample_count,
                "queue_window_blocks": analysis.blocks.saturating_sub(1),
                "applied_latency_us": g.applied_latency_us,
                "max_delay_us": g.max_delay_us,
                "extra_audio_delay_us": g.extra_audio_delay_us,
                "video_leads_us": g.video_leads_us,
                "adjustments": g.adjustments,
                "delta_us": g.delta_us(),
                "events": g.events,
                "state": self.av_sync_json(),
            });
        }
        if let Some(m) = report.as_object_mut() {
            m.insert("avSync".into(), av_result.clone());
        }
        self.last_audio_analysis = Some(report.clone());
        (200, json!({ "ok": true, "analysis": report, "avSync": av_result, "meters": self.meters_json() }))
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
        // Optional remote transport: when a base URL is configured, create /
        // add_destination / start / stop / delete are performed over HTTP and
        // any failure leaves the local state machine unchanged.
        let remote = self.multistream.base_url.is_some();
        let result = match action {
            "set_base_url" => {
                let raw = o.get("base_url").or_else(|| o.get("url")).and_then(Value::as_str);
                self.multistream.set_base_url(raw).map(|_| json!({}))
            }
            "create_session" => {
                let Some(session) = o.get("session_id").and_then(Value::as_str) else {
                    return (400, json!({ "error": "session_id is required" }));
                };
                let region = o.get("region").and_then(Value::as_str).unwrap_or("default");
                let url = o.get("url").and_then(Value::as_str).unwrap_or("");
                self.multistream.remote_create_session(session, region, url)
            }
            "add_destination" => {
                let Some(id) = o.get("destination_id").and_then(Value::as_str) else {
                    return (400, json!({ "error": "destination_id is required" }));
                };
                let url = o.get("rtmp_url").and_then(Value::as_str).unwrap_or("");
                let key = o.get("rtmp_key").and_then(Value::as_str).unwrap_or("");
                self.multistream.remote_add_destination(id, url, key)
            }
            "start" => self.multistream.remote_start(),
            "stop" => self.multistream.remote_stop(),
            "check" => Ok(json!({ "events": self.multistream.check_destinations() })),
            "fail" => {
                let Some(id) = o.get("destination_id").and_then(Value::as_str) else {
                    return (400, json!({ "error": "destination_id is required" }));
                };
                let error = o.get("error").and_then(Value::as_str).unwrap_or("connection failed");
                self.multistream.destination_failed(id, error);
                Ok(json!({}))
            }
            "delete" => self.multistream.remote_delete_session(),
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
        if result.is_ok() && action != "check" && action != "fail" {
            self.persist_multistream();
        }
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
            Err(e) => {
                let status = if remote && e.starts_with("multistream transport:") { 502 } else { 400 };
                (status, json!({ "error": e, "state": self.multistream.to_json() }))
            }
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
        if let Some(doc) = self.app.documents.first_mut() {
            doc.transition_bank = self.transition_bank.clone();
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
        if clean == "/api/v1/audio/analyze" || clean == "/api/v1/actions/audio-analyze" {
            return self.post_audio_analyze(body);
        }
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
        if clean == "/api/v1/encoder-presets" {
            return self.post_encoder_presets(body);
        }
        if clean == "/api/v1/publish" {
            return self.post_publish_endpoint(body);
        }
        if clean == "/api/v1/webhooks/test" {
            return self.post_webhook_test(body);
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
            let inputs = match crate::program::parse_layer_inputs(&Value::Array(layers_v.clone())) {
                Ok(v) => v,
                Err(e) => return (400, json!({ "error": e })),
            };
            let render_options = crate::program::render_options_from_json(o);
            return match crate::program::render_composite_with_options(
                width,
                height,
                duration,
                fps,
                &inputs,
                std::path::Path::new(out),
                &render_options,
            ) {
                Ok(report) => (200, report),
                Err(e) => (
                    if e.starts_with("capacity:") { 429 } else { 400 },
                    json!({ "error": e }),
                ),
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
            let use_audio = o
                .get("useAudio")
                .or_else(|| o.get("use_audio"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let num = |keys: &[&str]| -> Option<f64> {
                keys.iter().find_map(|k| o.get(*k).and_then(Value::as_f64))
            };
            let in_offset = num(&["inOffsetTime", "in_offset_secs", "in_offset_time"]);
            let out_offset = num(&["outOffsetTime", "out_offset_secs", "out_offset_time"]);
            let stinger_path = stinger.map(Path::new);
            if let Some(st) = stinger_path {
                if !st.is_file() {
                    return (400, json!({ "error": format!("stinger_movie not found: {}", st.display()) }));
                }
            }
            // Determine the movie duration when a stinger is supplied: explicit
            // override, or ffprobe on a real movie; still images have none.
            let movie_duration = match num(&["stinger_movie_duration_secs", "movie_duration_secs"]) {
                Some(d) => Some(d),
                None => stinger_path.and_then(|p| {
                    let lower = p.to_string_lossy().to_ascii_lowercase();
                    let still = [".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp"].iter().any(|e| lower.ends_with(e));
                    if still { None } else { crate::stinger::probe_duration_secs(p) }
                }),
            };
            let timing = match crate::stinger::StingerTiming::resolve(
                in_offset,
                out_offset,
                use_audio,
                movie_duration,
                Some(duration),
            ) {
                Ok(t) => t,
                Err(e) => return (400, json!({ "error": e })),
            };
            let render_options = crate::program::render_options_from_json(o);
            return match crate::stinger::render_transition_with_timing_and_options(
                Path::new(a),
                Path::new(b),
                Path::new(out),
                offset,
                duration,
                stinger_path,
                timing,
                &render_options,
            ) {
                Ok(report) => (200, report),
                Err(e) => (
                    if e.starts_with("capacity:") { 429 } else { 400 },
                    json!({ "error": e }),
                ),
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
        if clean == "/api/v1/actions/output" {
            return self.post_output_action(body);
        }
        self.route_actions(clean, body)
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

    /// `GET /api/v1/program/keyed-frame?layer=<0-based>&path=<media>&width=<16..1920>&t=<secs>`
    /// — authoritative server-keyed preview frame (PNG, RGBA) rendered with the
    /// same ffmpeg keying chain as the program compositor. `layer` selects the
    /// `ProgramConfig` layer whose keying is applied; `path` optionally
    /// overrides the media being displayed (defaults to that layer's path).
    fn handle_keyed_frame(&self, target: &str) -> ServerResponse {
        let err = |status: u16, msg: String| ServerResponse::json(status, &json!({ "error": msg }), None);
        let layer = match query_param(target, "layer") {
            Some(raw) => match raw.trim().parse::<usize>() {
                Ok(n) => n,
                Err(_) => return err(400, "'layer' must be a non-negative integer".into()),
            },
            None => 0,
        };
        let Some(layer_cfg) = self.program.inputs.get(layer) else {
            return err(
                404,
                format!(
                    "program layer {layer} not configured ({} program layer(s) configured)",
                    self.program.inputs.len()
                ),
            );
        };
        let path = query_param(target, "path")
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| layer_cfg.path.clone());
        if path.chars().any(|c| c.is_control()) {
            return err(400, "'path' must not contain control characters".into());
        }
        if !Path::new(&path).is_file() {
            return err(404, format!("keyed frame media not found: {path}"));
        }
        let width = match query_param(target, "width").or_else(|| query_param(target, "w")) {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(w) if (16..=1920).contains(&w) => w,
                _ => return err(400, "'width' must be an integer 16..=1920".into()),
            },
            None => 640,
        };
        let time_secs = match query_param(target, "time").or_else(|| query_param(target, "t")) {
            Some(raw) => match raw.trim().parse::<f64>() {
                Ok(t) if t.is_finite() && (0.0..=86_400.0).contains(&t) => Some(t),
                _ => return err(400, "'time' must be a finite number 0..=86400".into()),
            },
            None => None,
        };
        match crate::program::render_keyed_frame_png(&path, layer_cfg.keying.as_ref(), width, time_secs) {
            Ok(bytes) => ServerResponse::new(200, "image/png", bytes, None)
                .with_header("Cache-Control", "no-store"),
            Err(e) => err(400, format!("keyed frame failed: {e}")),
        }
    }

    /// `GET /api/v1/program/keyed-stream?layer=<0-based>&path=<media>&width=<16..1920>&height=<16..1920>&fps=<1..10>&t=<secs>`
    /// — validate stream parameters under the server lock and return a scoped
    /// [`KeyedStreamSpec`] clone so the connection thread can stream multipart
    /// MJPEG frames without holding the state mutex (other requests stay
    /// responsive while a monitor stream is open).
    fn prepare_keyed_stream(&self, target: &str) -> Result<KeyedStreamSpec, ServerResponse> {
        let err = |status: u16, msg: String| ServerResponse::json(status, &json!({ "error": msg }), None);
        let layer = match query_param(target, "layer") {
            Some(raw) => match raw.trim().parse::<usize>() {
                Ok(n) => n,
                Err(_) => return Err(err(400, "'layer' must be a non-negative integer".into())),
            },
            None => 0,
        };
        let Some(layer_cfg) = self.program.inputs.get(layer) else {
            return Err(err(
                404,
                format!(
                    "program layer {layer} not configured ({} program layer(s) configured)",
                    self.program.inputs.len()
                ),
            ));
        };
        let path = query_param(target, "path")
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| layer_cfg.path.clone());
        if path.chars().any(|c| c.is_control()) {
            return Err(err(400, "'path' must not contain control characters".into()));
        }
        if !Path::new(&path).is_file() {
            return Err(err(404, format!("keyed stream media not found: {path}")));
        }
        let width = match query_param(target, "width").or_else(|| query_param(target, "w")) {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(w) if (16..=1920).contains(&w) => w,
                _ => return Err(err(400, "'width' must be an integer 16..=1920".into())),
            },
            None => 640,
        };
        let height = match query_param(target, "height").or_else(|| query_param(target, "h")) {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(h) if (16..=1920).contains(&h) => h,
                _ => return Err(err(400, "'height' must be an integer 16..=1920".into())),
            },
            None => 360,
        };
        let fps = match query_param(target, "fps") {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(f) if (1..=10).contains(&f) => f,
                _ => return Err(err(400, "'fps' must be an integer 1..=10".into())),
            },
            None => 5,
        };
        let start_time = match query_param(target, "time").or_else(|| query_param(target, "t")) {
            Some(raw) => match raw.trim().parse::<f64>() {
                Ok(t) if t.is_finite() && (0.0..=86_400.0).contains(&t) => t,
                _ => return Err(err(400, "'time' must be a finite number 0..=86400".into())),
            },
            None => 0.0,
        };
        let lower = path.to_ascii_lowercase();
        let is_still = [".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp"]
            .iter()
            .any(|ext| lower.ends_with(ext));
        Ok(KeyedStreamSpec {
            path,
            keying: layer_cfg.keying.clone(),
            width,
            height,
            fps,
            start_time,
            is_still,
        })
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
        // Reap any publisher child that exited on its own and keep broadcast
        // state consistent before serving/acting.
        self.reconcile_publish();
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
                if clean == "/api/v1/program/keyed-frame" {
                    return self.handle_keyed_frame(target);
                }
                if clean == "/api/v1/webhooks/test" {
                    return ServerResponse::json(
                        405,
                        &json!({ "error": "method not allowed" }),
                        Some("POST"),
                    );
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
                        | "/api/v1/audio/analyze"
                        | "/api/v1/av-sync"
                        | "/api/v1/transition-bank"
                        | "/api/v1/pm/rpc"
                        | "/api/v1/multistream"
                        | "/api/v1/encoder-presets"
                        | "/api/v1/publish"
                        | "/api/v1/webhooks/test"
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

const KEYED_STREAM_BOUNDARY: &str = "openstageframe";

/// Stream bounded-fps multipart MJPEG keyed frames for one connection. The
/// caller prepared `spec` under the state lock and released it, so slow
/// clients only occupy this connection worker; write failures stop the loop
/// and release the client socket.
fn stream_keyed_mjpeg(mut stream: TcpStream, spec: KeyedStreamSpec) {
    let _ = stream.set_write_timeout(Some(Duration::from_millis(2500)));
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary={KEYED_STREAM_BOUNDARY}\r\nCache-Control: no-store\r\nPragma: no-cache\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n"
    );
    if stream.write_all(header.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    let fps = spec.fps.clamp(1, 10);
    let interval = Duration::from_millis((1000 / fps as u64).max(1));
    let mut index: u64 = 0;
    let mut t = spec.start_time;
    let mut cached_still: Option<Vec<u8>> = None;
    let mut failures: u32 = 0;
    let started = Instant::now();
    loop {
        let frame_started = Instant::now();
        let rendered = if spec.is_still {
            if let Some(jpg) = &cached_still {
                Ok(jpg.clone())
            } else {
                let r = crate::program::render_keyed_frame_jpeg(
                    &spec.path,
                    spec.keying.as_ref(),
                    spec.width,
                    spec.height,
                    None,
                );
                if let Ok(jpg) = &r {
                    cached_still = Some(jpg.clone());
                }
                r
            }
        } else {
            crate::program::render_keyed_frame_jpeg(
                &spec.path,
                spec.keying.as_ref(),
                spec.width,
                spec.height,
                Some(t),
            )
        };
        match rendered {
            Ok(jpg) => {
                failures = 0;
                let part_head = format!(
                    "--{KEYED_STREAM_BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nX-Frame-Index: {index}\r\n\r\n",
                    jpg.len()
                );
                if stream.write_all(part_head.as_bytes()).is_err() {
                    break;
                }
                if stream.write_all(&jpg).is_err() {
                    break;
                }
                if stream.write_all(b"\r\n").is_err() || stream.flush().is_err() {
                    break;
                }
                index += 1;
            }
            Err(_) => {
                failures += 1;
                if spec.is_still {
                    break;
                }
                if failures > 3 {
                    t = 0.0;
                }
                if index == 0 && failures > fps.saturating_mul(3).max(6) {
                    break;
                }
            }
        }
        if !spec.is_still {
            t += 1.0 / fps as f64;
        }
        if started.elapsed() > Duration::from_secs(1800) {
            break;
        }
        let elapsed = frame_started.elapsed();
        if elapsed < interval {
            thread::sleep(interval - elapsed);
        }
    }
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
    let clean_target = request.target.split('?').next().unwrap_or(&request.target);
    if request.method.eq_ignore_ascii_case("GET") && clean_target == "/api/v1/program/keyed-stream" {
        // Lock only to validate and clone the scoped stream spec; the MJPEG
        // streaming loop runs without the state mutex.
        let prepared = {
            let guard = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.prepare_keyed_stream(&request.target)
        };
        match prepared {
            Ok(spec) => stream_keyed_mjpeg(stream, spec),
            Err(resp) => {
                let _ = write_response(&mut stream, &resp);
            }
        }
        return;
    }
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
