//! End-to-end tests for the embedded Web GUI assets and POST action endpoints.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use openstage_core::http_server::{HttpServer, ServerConfig};
use openstage_core::settings::Settings;
use serde_json::{json, Value};

const SHOW: &str = r#"<document version="4" title="Demo Night">
  <assets>
    <asset name="Stage Logo" unique_id="s1" type="shot" media-type="9" created_for_layer="1" />
    <asset name="Ripples" unique_id="s2" type="shot" media-type="9" created_for_layer="3" />
    <asset name="River Cam" unique_id="s3" type="shot" media-type="9" created_for_layer="3" />
    <asset name="House Bed" unique_id="s4" type="shot" media-type="1" created_for_layer="5" />
  </assets>
  <shots>
    <shot unique_id="s1" event_type="2" />
    <shot unique_id="s2" event_type="2" />
    <shot unique_id="s3" event_type="2" />
    <shot unique_id="s4" event_type="2" />
  </shots>
  <extra helper="kept" />
</document>"#;

fn request(port: u16, method: &str, target: &str, body: Option<&str>) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to loopback server");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let payload = body.unwrap_or("").as_bytes();
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    if !payload.is_empty() {
        stream.write_all(payload).unwrap();
    }
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).unwrap();
    let split = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("missing response head terminator in {:?}", String::from_utf8_lossy(&resp)));
    let head = String::from_utf8_lossy(&resp[..split]).into_owned();
    let body = resp[split + 4..].to_vec();
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad status line: {head:?}"));
    (status, head, body)
}

fn get(port: u16, target: &str) -> (u16, String, Vec<u8>) { request(port, "GET", target, None) }
fn post(port: u16, target: &str, body: &str) -> (u16, String, Vec<u8>) { request(port, "POST", target, Some(body)) }

fn json_body(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or_else(|e| panic!("invalid JSON body ({e}): {}", String::from_utf8_lossy(body)))
}

fn text(body: &[u8]) -> String { String::from_utf8_lossy(body).into_owned() }

fn temp_path(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("openstage_webui_{name}_{}.wcst", std::process::id()));
    p
}

fn start_server() -> (HttpServer, u16) {
    let server = HttpServer::bind("127.0.0.1:0", &Settings::default(), ServerConfig::default()).unwrap();
    let port = server.local_addr().port();
    (server, port)
}

fn start_server_with(settings: &Settings) -> (HttpServer, u16) {
    let server = HttpServer::bind("127.0.0.1:0", settings, ServerConfig::default()).unwrap();
    let port = server.local_addr().port();
    (server, port)
}

/// Self-cleaning temporary directory for snapshots, media files and saves.
struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> TempDir {
        let mut p = std::env::temp_dir();
        p.push(format!("openstage_webui_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn path(&self) -> &std::path::Path { &self.0 }
    fn str_path(&self, rel: &str) -> String {
        self.0.join(rel).to_string_lossy().into_owned()
    }
}
impl Drop for TempDir {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// Percent-encode a query-string value (RFC 3986 unreserved characters kept).
fn url_encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn post_json(port: u16, target: &str, body: &Value) -> (u16, Value) {
    let (status, _, bytes) = post(port, target, &body.to_string());
    let v = json_body(&bytes);
    (status, v)
}

/// GET with a `Range` request header, returning `(status, head, body)`.
fn get_range(port: u16, target: &str, range: &str) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to loopback server");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nRange: {range}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).unwrap();
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or_else(|| panic!("missing response head in {:?}", String::from_utf8_lossy(&resp)));
    let head = String::from_utf8_lossy(&resp[..split]).into_owned();
    let body = resp[split + 4..].to_vec();
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad status line: {head:?}"));
    (status, head, body)
}

/// Case-insensitive header lookup in a raw response head.
fn header_value(head: &str, name: &str) -> Option<String> {
    let lname = name.to_ascii_lowercase();
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().to_ascii_lowercase() == lname {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

#[test]
fn serves_html_js_css_with_own_branding_and_no_external_resources() {
    let (mut server, port) = start_server();

    let (status, head, body) = get(port, "/");
    assert_eq!(status, 200);
    let lower_head = head.to_ascii_lowercase();
    assert!(lower_head.contains("content-type: text/html"), "head: {head}");
    let html = text(&body);
    assert!(html.contains("OpenStage"));
    assert!(html.contains(env!("CARGO_PKG_VERSION")), "version should be substituted");
    assert!(!html.contains("{{VERSION}}"));
    assert!(html.contains("/ui/app.js"));
    assert!(html.contains("/ui/style.css"));
    assert!(html.contains("<svg"), "inline own SVG logo expected");

    let (status, head, body) = get(port, "/ui/app.js");
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: text/javascript"), "head: {head}");
    let js = text(&body);
    assert!(js.contains("fetch("));
    assert!(js.contains("/api/v1/actions/"));
    assert!(js.contains("setInterval(poll, POLL_MS)"));
    assert!(js.contains("requestAnimationFrame"));

    let (status, head, body) = get(port, "/ui/style.css");
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: text/css"), "head: {head}");
    let css = text(&body);
    assert!(css.contains("--live"));
    assert!(css.contains("prefers-reduced-motion"));

    // Own branding only; no vendor names or external network references anywhere in the assets.
    for (name, asset) in [("index.html", &html), ("app.js", &js), ("style.css", &css)] {
        let lower = asset.to_ascii_lowercase();
        for banned in ["wirecast", "telestream", "http://", "https://", "cdn.", "@import"] {
            assert!(!lower.contains(banned), "{name} must not contain {banned:?}");
        }
    }

    // Existing state routes stay intact next to the UI routes.
    let (status, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(status, 200);
    assert_eq!(json_body(&body)["document"]["title"], "OpenStage");
    let (status, _, _) = get(port, "/api/v1/state/latency");
    assert_eq!(status, 200);
    let (status, _, _) = get(port, "/api/v1/state/outputs");
    assert_eq!(status, 200);
    let (status, _, _) = get(port, "/api/v1/state/streaming");
    assert_eq!(status, 200);
    let (status, _, _) = get(port, "/api/v1/state/speedtest");
    assert_eq!(status, 200);

    // Unknown UI asset and unknown paths stay JSON 404s; method mismatches keep 405 + Allow.
    let (status, head, body) = get(port, "/ui/missing.js");
    assert_eq!(status, 404);
    assert!(head.to_ascii_lowercase().contains("content-type: application/json"));
    assert!(json_body(&body)["error"].is_string());
    let (status, head, body) = get(port, "/api/v1/actions/open");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: post"), "head: {head}");
    assert!(json_body(&body)["error"].is_string());
    let (status, head, _) = post(port, "/api/v1/stats.json", "{}");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: get"), "head: {head}");
    server.stop();
}

#[test]
fn web_gui_follows_main_window_structure() {
    let (mut server, port) = start_server();
    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200);
    let html = text(&body);
    let (status, _, body) = get(port, "/ui/app.js");
    assert_eq!(status, 200);
    let js = text(&body);
    let (status, _, body) = get(port, "/ui/style.css");
    assert_eq!(status, 200);
    let css = text(&body);

    // --- 1) Top menu bar: 11 top-level menus, every item wired or absent ---
    let menus = [
        ("file", "File"), ("edit", "Edit"), ("switch", "Switch"), ("media", "Media"),
        ("output", "Output"), ("layout", "Layout"), ("replay-iso", "Replay+ISO"),
        ("social", "Social"), ("window", "Window"), ("help", "Help"), ("debug", "Debug"),
    ];
    for (key, label) in menus {
        assert!(html.contains(&format!("data-menu=\"{key}\"")), "missing top-level menu {label}");
        assert!(html.contains(&format!(">{label}</button>")), "missing top-level menu button {label}");
    }
    assert_eq!(html.matches("class=\"menu-btn\"").count(), 11, "exactly 11 top-level menu buttons");
    for cmd in [
        "focus-open", "save", "preferences", "about", "output-settings", "go", "auto-live-toggle",
        "toggle-record", "show-recordings", "snapshot", "iso-toggle", "broadcast-smart",
        "speed:slowest", "speed:fast", "speed:fastest", "layout:both", "layout:preview",
        "layout:live", "select-layer:0", "select-layer:4", "fullscreen", "slot:1", "slot:2",
        "canvas:640x360", "canvas:1280x720", "canvas:1920x1080", "canvas:1080x1920",
        "media-play", "media-pause", "media-prev", "media-next", "layer-prev", "layer-next",
        "shortcuts", "debug", "refresh-now", "copy-diagnostics", "copy-output-status", "clear-event-log",
    ] {
        assert!(html.contains(&format!("data-cmd=\"{cmd}\"")), "missing wired menu command {cmd}");
    }
    // No dead placeholder menu items: no planned tags, no disabled menu items, no dead copy.
    assert!(!html.contains("menu-tag"), "menu items must not carry planned tags");
    assert!(!html.contains("class=\"menu-item\" role=\"menuitem\" type=\"button\" disabled"), "menu items must be wired");
    for dead in [
        "not available in this build", "not included in this build", "<span class=\"na-tag\">", "n/a</span>",
        "playlist-placeholder", "prefs-placeholder", "static placeholder", "placeholder is not available",
        "Use Main Shot List to work with document layers", "data-slot=\"3\"", "Transition 3",
    ] {
        assert!(!html.contains(dead), "dead placeholder UI still present: {dead}");
    }
    for dead_js in ["not available in this build", "is a placeholder in this build", "placeholder in this build"] {
        assert!(!js.contains(dead_js), "dead placeholder JS still present: {dead_js}");
    }
    assert!(js.contains("function runCommand"), "menu command dispatcher missing");

    // --- 2) Upper band: monitors with real media/slate hosts, transport, meters, slots ---
    assert!(html.contains("class=\"card live-preview-workspace\""));
    for needle in [
        "id=\"status-row\"", "id=\"chip-stream\"", "id=\"chip-record\"", "id=\"chip-iso\"",
        "id=\"monitor-stage\"", "id=\"monitor-preview\"", "id=\"monitor-program\"",
        "id=\"preview-shot-name\"", "id=\"program-live-list\"", "id=\"highlight-border\"",
        "id=\"preview-media\"", "id=\"preview-slate\"", "id=\"preview-caption\"",
        "id=\"program-media\"", "id=\"program-slate\"", "id=\"program-caption\"",
        "class=\"transport\"", "id=\"media-prev\"", "id=\"media-play\"", "id=\"media-pause\"", "id=\"media-next\"",
        "id=\"transport-track\"", "aria-label=\"Previous\"", "aria-label=\"Play\"",
        "aria-label=\"Pause\"", "aria-label=\"Next\"", "transport-time",
        "class=\"transition-slot is-active\"", "data-slot=\"1\"", "data-slot=\"2\"",
        "id=\"speed-selector\"", "id=\"transition-fill\"", "id=\"go-btn\"",
        "id=\"auto-live\"", "id=\"go-sub\"", "layout-tab", "data-layout=\"both\"",
        "data-layout=\"preview\"", "data-layout=\"live\"",
    ] {
        assert!(html.contains(needle), "HTML missing workspace element {needle}");
    }
    assert_eq!(html.matches("class=\"audio-strip\"").count(), 2, "preview + master audio strips");
    assert!(html.contains("data-meter=\"preview\""));
    assert!(html.contains("data-meter=\"master\""));
    assert_eq!(
        html.matches("class=\"transition-slot is-active\"").count() + html.matches("class=\"transition-slot\"").count(),
        2,
        "two real transition slots"
    );
    // Transport buttons are enabled and wired to the media element.
    for id in ["media-prev", "media-play", "media-pause", "media-next"] {
        let marker = format!("id=\"{id}\"");
        let at = html.find(&marker).unwrap_or_else(|| panic!("missing transport button {id}"));
        let tag_start = html[..at].rfind("<button").unwrap();
        let tag_end = html[at..].find('>').unwrap() + at;
        assert!(!html[tag_start..tag_end].contains("disabled"), "transport button {id} must not be disabled");
    }
    assert!(js.contains("function startTransition") && js.contains("requestAnimationFrame"));
    assert!(js.contains("function renderPreviewMonitor") && js.contains("function renderProgramMonitor"));
    assert!(js.contains("function renderMeters") && js.contains("function startMeterLoop"));
    // Real WebAudio analyser + zero-level fallback (no fake animation timers).
    for hook in [
        "AudioContext", "createAnalyser", "createMediaElementSource", "getByteTimeDomainData",
        "attachAnalyser", "syncPreviewMedia", "syncProgramMedia", "slateHtml", "/api/v1/media?path=",
    ] {
        assert!(js.contains(hook), "media/audio hook missing from JS: {hook}");
    }

    // --- Inspector: 6 tabs with dynamic content containers ---
    assert!(html.contains("class=\"card inspector\""));
    for tab in ["shot", "video", "audio", "chroma", "motion", "misc"] {
        assert!(html.contains(&format!("data-inspector-tab=\"{tab}\"")), "missing inspector tab {tab}");
        assert!(html.contains(&format!("data-inspector-panel=\"{tab}\"")), "missing inspector panel {tab}");
    }
    assert_eq!(html.matches("data-inspector-tab=\"").count(), 6, "exactly six inspector tabs");
    assert_eq!(html.matches("data-inspector-panel=\"").count(), 6, "exactly six inspector panels");
    for label in [">Shot</button>", ">Video</button>", ">Audio</button>", ">Chroma</button>", ">Motion</button>", ">Misc</button>"] {
        assert!(html.contains(label), "missing inspector tab label {label}");
    }
    for host in ["id=\"insp-video\"", "id=\"insp-audio\"", "id=\"insp-chroma\"", "id=\"insp-motion\"", "id=\"insp-misc\""] {
        assert!(html.contains(host), "missing dynamic inspector container {host}");
    }
    assert!(html.contains("id=\"insp-shot-media\"") && html.contains("id=\"insp-shot-uid\""));
    assert!(js.contains("function renderInspectorSection") && js.contains("function matchingAttrs"));
    assert!(js.contains("assetAttrs") && js.contains("shotAttrs"));

    // --- Lower band: Shot bin, layer rows, real playlist editor ---
    assert!(html.contains("class=\"card shot-bin\""));
    for layer in ["Title", "Foreground", "Normal", "Background", "Audio"] {
        assert!(html.contains(&format!(">{layer}</button>")), "layer {layer} missing from menus");
        assert!(html.contains(layer), "layer {layer} missing from HTML");
    }
    assert!(js.contains("['Title', 'Foreground', 'Normal', 'Background', 'Audio']"), "JS fallback layer list missing");
    for needle in [
        "id=\"shot-bin-tabs\"", "id=\"layer-list\"", "Main Shot List", "Playlist 1", "Playlist 2",
        "id=\"playlist-editor\"", "id=\"playlist-name\"", "id=\"playlist-count\"", "id=\"playlist-unique\"",
        "id=\"playlist-onair\"", "id=\"playlist-slot-strip\"", "id=\"playlist-chips\"", "id=\"playlist-picker\"",
        "id=\"playlist-add-selected\"", "id=\"playlist-clear\"", "Total Shots", "Unique Shots", "On Air",
    ] {
        assert!(html.contains(needle), "shot bin missing {needle}");
    }
    assert!(js.contains("function renderLayerList") && js.contains("function renderShotBin") && js.contains("function renderPlaylistEditor"));
    for hook in [
        "playlist-add-shot", "playlist-remove-shot", "playlist-clear",
        "data-action=\"playlist-remove\"", "data-action=\"playlist-select-shot\"", "data-action=\"playlist-picker-add\"",
    ] {
        assert!(js.contains(hook) || html.contains(hook), "playlist hook missing: {hook}");
    }

    // --- Status bar ---
    for needle in [
        "class=\"statusbar\"", "id=\"status-doc\"", "id=\"status-autolive\"", "id=\"status-speed\"",
        "id=\"status-latency\"", "id=\"status-conn\"", "id=\"statusbar\"",
    ] {
        assert!(html.contains(needle), "status bar missing {needle}");
    }
    assert!(js.contains("function renderStatusBar"));

    // --- 3) Output Settings dialog (two-pane) + Recordings dialog ---
    for needle in [
        "id=\"output-settings-dialog\"", ">Output Settings<", "class=\"output-panes\"", "class=\"output-left\"",
        "class=\"output-right\"", "id=\"dest-list\"", "id=\"dest-detail\"", "id=\"dest-form\"", "id=\"dest-input\"",
        "id=\"dest-add-btn\"", "id=\"broadcast-stop\"", "id=\"record-toggle\"", "id=\"record-timer\"",
        "id=\"record-toggle-label\"", "id=\"iso-toggle\"", "id=\"snapshot-btn\"", "id=\"snapshot-detail\"",
        "id=\"broadcast-chip\"", "id=\"open-output-settings\"",
        "id=\"recordings-dialog\"", "id=\"recordings-list\"", "id=\"snapshots-list\"",
    ] {
        assert!(html.contains(needle), "dialog missing {needle}");
    }
    assert!(js.contains("function renderOutputs") && js.contains("function openDialog") && js.contains("showModal"));
    assert!(js.contains("select-destination") && js.contains("start-broadcast") && js.contains("stop-broadcast"));
    assert!(js.contains("toggle-record") && js.contains("iso-toggle") && js.contains("function renderRecordings"));

    // --- Preferences: 9 functional pages, no placeholder pane, no licensing page ---
    assert!(html.contains("id=\"preferences-dialog\""));
    for page in ["General", "Canvas", "Shot Display", "Update", "Shortcuts", "Controllers", "Advanced", "Debug", "Private"] {
        assert!(html.contains(&format!(">{page}</button>")), "preferences page {page} missing");
    }
    assert_eq!(html.matches("data-prefs-page=\"").count(), 9, "nine preference page buttons");
    assert_eq!(html.matches("data-prefs-pane=\"").count(), 9, "nine preference panes");
    for pane in ["general", "canvas", "shot-display", "update", "shortcuts", "controllers", "advanced", "debug", "private"] {
        assert!(html.contains(&format!("data-prefs-pane=\"{pane}\"")), "missing prefs pane {pane}");
    }
    for needle in [
        "id=\"pref-general-form\"", "id=\"pref-input-latency\"", "id=\"pref-input-snapshots\"",
        "id=\"pref-input-autolive-open\"",
        "id=\"pref-canvas-form\"", "id=\"pref-input-canvas-w\"", "id=\"pref-input-canvas-h\"", "id=\"pref-input-canvas-fps\"",
        "data-canvas-preset=\"1280x720\"", "id=\"pref-display-form\"", "id=\"pref-input-show-ids\"",
        "id=\"pref-input-show-layer-num\"", "id=\"pref-input-compact\"",
        "id=\"pref-update-version\"", "id=\"pref-update-source\"", "id=\"pref-check-update\"", "id=\"pref-shortcuts\"",
        "id=\"pref-controllers\"", "id=\"pref-advanced-json\"", "id=\"pref-debug-meta\"", "id=\"pref-debug-log\"",
        "id=\"pref-private-form\"", "id=\"pref-input-remember-selection\"", "id=\"pref-input-highlight-borders\"",
        "id=\"pref-input-confirm-clear\"",
    ] {
        assert!(html.contains(needle), "preferences dialog missing {needle}");
    }
    assert!(html.contains("id=\"about-dialog\"") && html.contains("About OpenStage") && html.contains("id=\"about-version\""));
    // OSS build: no product-licensing UI, labels or settings remain anywhere in the Web GUI.
    for (name, text) in [("index.html", html.as_str()), ("app.js", js.as_str()), ("style.css", css.as_str())] {
        let lower = text.to_ascii_lowercase();
        for needle in ["licen", "unlicensed", "edition", "pref-license", "hide_unlicensed_features"] {
            assert!(!lower.contains(needle), "{name} still contains licensing UI/content {needle:?}");
        }
    }

    // --- JS hooks + CSS hooks ---
    assert!(js.contains("/api/v1/actions/") && js.contains("setInterval(poll, POLL_MS)"));
    for func in [
        "function onPrefGeneralSubmit", "function onPrefCanvasSubmit", "function onPrefDisplaySubmit",
        "function onPrefPrivateSubmit", "function onCheckUpdates", "function onSave",
        "function onSlotSelect", "function diagnosticsObject", "function onMediaPlay", "function onPlaylistClear",
    ] {
        assert!(js.contains(func), "JS missing {func}");
    }
    for needle in [
        ".menubar", ".monitor-stage", ".inspector-tabs", ".layer-row", ".statusbar", ".output-panes", ".dialog",
        ".stage-slate", ".stage-media", ".playlist-slot", ".playlist-chip", ".shortcut-list", ".diag-pre",
    ] {
        assert!(css.contains(needle), "CSS missing {needle}");
    }
    assert!(css.contains("[data-highlight=\"on\"]"), "highlight border styles expected");
    assert!(css.contains("prefers-reduced-motion"));
    assert!(css.contains("[hidden]"), "hidden attribute override expected for dynamic panes");

    // Wired menu commands use the real action endpoints.
    for action in [
        "'open'", "'save'", "'switch'", "'auto-live'", "'transition-speed'", "'transition-slot'",
        "'output'", "'settings'", "'playlist-add-shot'", "'playlist-remove-shot'", "'playlist-clear'",
    ] {
        assert!(js.contains(action), "action {action} not referenced in JS");
    }
    assert!(js.contains("'/api/v1/settings'"), "settings GET endpoint not polled");
    server.stop();
}
#[test]
fn action_open_loads_document_and_stats_expose_layers_shots_and_speeds() {
    let (mut server, port) = start_server();
    let path = temp_path("show");
    std::fs::write(&path, SHOW).unwrap();
    let path_str = path.to_str().unwrap();

    // Before open: fresh default document.
    let (_, _, body) = get(port, "/api/v1/stats.json");
    let before = json_body(&body);
    assert_eq!(before["document"]["assets"], 0);
    assert_eq!(before["document"]["shots"], 0);
    assert_eq!(before["shots"], json!([]));

    let req = json!({"path": path_str});
    let (status, head, body) = post(port, "/api/v1/actions/open", &req.to_string());
    assert_eq!(status, 200, "{}", text(&body));
    assert!(head.to_ascii_lowercase().contains("content-type: application/json"));
    let v = json_body(&body);
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "open");
    assert_eq!(v["path"], path_str);
    assert_eq!(v["title"], temp_path("show").file_stem().unwrap().to_str().unwrap());
    assert_eq!(v["stats"]["document"]["assets"], 4);
    assert_eq!(v["stats"]["document"]["shots"], 4);
    assert_eq!(v["stats"]["document"]["otherChildren"], 1);

    // GET state routes reflect the loaded document.
    let (status, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(status, 200);
    let stats = json_body(&body);
    assert_eq!(stats["document"]["title"], v["title"]);
    assert_eq!(
        stats["layers"],
        json!(["Title", "Foreground", "Normal", "Background", "Audio"])
    );
    assert_eq!(stats["shots"].as_array().unwrap().len(), 4);
    // Shots carry their media path, asset attributes and raw node attributes for the Inspector.
    assert_eq!(stats["shots"][0]["id"], 1);
    assert_eq!(stats["shots"][0]["name"], "Stage Logo");
    assert_eq!(stats["shots"][0]["kind"], "shot");
    assert_eq!(stats["shots"][0]["layer"], 1);
    assert_eq!(stats["shots"][0]["uniqueId"], "s1");
    assert_eq!(stats["shots"][0]["media"], Value::Null, "asset without url has no media path");
    assert_eq!(stats["shots"][0]["mediaType"], "9");
    assert_eq!(stats["shots"][0]["assetAttrs"]["unique_id"], "s1");
    assert_eq!(stats["shots"][0]["assetAttrs"]["created_for_layer"], "1");
    assert_eq!(stats["shots"][0]["shotAttrs"], json!({"unique_id": "s1", "event_type": "2"}));
    assert_eq!(stats["shots"][1]["name"], "Ripples");
    assert_eq!(stats["shots"][1]["layer"], 3);
    assert_eq!(stats["shots"][2]["name"], "River Cam");
    assert_eq!(stats["shots"][3]["name"], "House Bed");
    assert_eq!(stats["shots"][3]["layer"], 5);
    // Default playlists and transition slots are part of stats.json.
    assert_eq!(stats["playlists"], json!([
        {"index": 1, "name": "Playlist 1", "shotIds": [], "count": 0},
        {"index": 2, "name": "Playlist 2", "shotIds": [], "count": 0},
    ]));
    assert_eq!(stats["activeTransition"], 1);
    assert_eq!(stats["transitionSlots"], json!([
        {"index": 1, "name": "Transition 1", "active": true},
        {"index": 2, "name": "Transition 2", "active": false},
    ]));
    assert_eq!(stats["document"]["rootAttrs"]["title"], "Demo Night");
    assert_eq!(stats["preview"], json!([null, null, null, null, null]));
    assert_eq!(stats["live"], json!([null, null, null, null, null]));
    assert_eq!(stats["autoLive"], false);
    assert_eq!(stats["transitionSpeed"], "normal");
    assert_eq!(stats["transitionSpeeds"].as_array().unwrap().len(), 5);
    assert_eq!(stats["transitionSpeeds"][0], json!({"speed": "slowest", "durationMs": 4000}));
    assert_eq!(stats["transitionSpeeds"][2], json!({"speed": "normal", "durationMs": 1000}));
    assert_eq!(stats["transitionSpeeds"][4], json!({"speed": "fastest", "durationMs": 167}));

    // Failed opens leave the loaded document untouched.
    let (status, _, body) = post(port, "/api/v1/actions/open", &json!({"path": "C:/definitely/not/here.wcst"}).to_string());
    assert_eq!(status, 404);
    assert!(json_body(&body)["error"].is_string());
    let bad = temp_path("bad");
    std::fs::write(&bad, "<notdocument/>").unwrap();
    let (status, _, body) = post(port, "/api/v1/actions/open", &json!({"path": bad.to_str().unwrap()}).to_string());
    assert_eq!(status, 400);
    assert!(json_body(&body)["error"].is_string());
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["document"]["shots"], 4);
    assert_eq!(json_body(&body)["document"]["title"], v["title"]);

    // Malformed requests.
    let (status, _, body) = post(port, "/api/v1/actions/open", "{not json");
    assert_eq!(status, 400);
    assert!(json_body(&body)["error"].is_string());
    let (status, _, _) = post(port, "/api/v1/actions/open", "[]");
    assert_eq!(status, 400);
    let (status, _, _) = post(port, "/api/v1/actions/open", &json!({"path": "   "}).to_string());
    assert_eq!(status, 400);
    let (status, _, body) = post(port, "/api/v1/actions/does-not-exist", "{}");
    assert_eq!(status, 404);
    assert!(json_body(&body)["error"].is_string());

    server.stop();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&bad);
}

#[test]
fn action_switch_auto_live_and_transition_speed_control_the_document() {
    let (mut server, port) = start_server();
    let path = temp_path("switch");
    std::fs::write(&path, SHOW).unwrap();
    let (status, _, body) = post(port, "/api/v1/actions/open", &json!({"path": path.to_str().unwrap()}).to_string());
    assert_eq!(status, 200, "{}", text(&body));

    // the original product by layer name with a 1-based shot id: set_active_shot + go.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/switch",
        &json!({"layer": "Normal", "shot": 2}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "switch");
    assert_eq!(v["layer"], "Normal");
    assert_eq!(v["layerIndex"], 3);
    assert_eq!(v["shot"], 2);
    assert_eq!(v["preview"], 2);
    assert_eq!(v["live"], 2);
    assert_eq!(v["autoLive"], false);
    assert_eq!(v["transitionSpeed"], "normal");
    assert_eq!(v["durationMs"], 1000);

    let (_, _, body) = get(port, "/api/v1/stats.json");
    let stats = json_body(&body);
    assert_eq!(stats["preview"], json!([null, null, 2, null, null]));
    assert_eq!(stats["live"], json!([null, null, 2, null, null]));

    // the original product by 1-based integer layer index.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/switch",
        &json!({"layer": 1, "shot": 1}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    assert_eq!(json_body(&body)["layer"], "Title");
    let (_, _, body) = get(port, "/api/v1/stats.json");
    let stats = json_body(&body);
    assert_eq!(stats["preview"], json!([1, null, 2, null, null]));
    assert_eq!(stats["live"], json!([1, null, 2, null, null]));

    // AutoLive on; selecting another shot on Normal goes live immediately.
    let (status, _, body) = post(port, "/api/v1/actions/auto-live", &json!({"on": true}).to_string());
    assert_eq!(status, 200, "{}", text(&body));
    assert_eq!(json_body(&body)["on"], true);
    let (status, _, body) = post(
        port,
        "/api/v1/actions/switch",
        &json!({"layer": "Normal", "shot": 3}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["preview"], 3);
    assert_eq!(v["live"], 3);
    assert_eq!(v["autoLive"], true);
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["autoLive"], true);
    assert_eq!(json_body(&body)["live"], json!([1, null, 3, null, null]));
    assert_eq!(json_body(&body)["preview"], json!([1, null, 3, null, null]));
    // /api/v1/state/latency also reflects AutoLive + live layout.
    let (_, _, body) = get(port, "/api/v1/state/latency");
    let latency = json_body(&body);
    assert_eq!(latency["autoLive"], true);
    assert_eq!(latency["liveShots"], json!([1, null, 3, null, null]));

    // AutoLive off: selection no longer auto-goes live until Go/switch runs.
    let (status, _, body) = post(port, "/api/v1/actions/auto-live", &json!({"on": false}).to_string());
    assert_eq!(status, 200);
    assert_eq!(json_body(&body)["on"], false);

    // Transition speed tokens + durations (from transition::speed_duration_ms).
    for (speed, ms) in [("slowest", 4000), ("slow", 2000), ("fast", 333), ("fastest", 167), ("normal", 1000)] {
        let (status, _, body) = post(port, "/api/v1/actions/transition-speed", &json!({"speed": speed}).to_string());
        assert_eq!(status, 200, "speed {speed}: {}", text(&body));
        let v = json_body(&body);
        assert_eq!(v["speed"], speed);
        assert_eq!(v["durationMs"], ms);
        let (_, _, body) = get(port, "/api/v1/stats.json");
        assert_eq!(json_body(&body)["transitionSpeed"], speed);
    }
    let (status, _, body) = post(port, "/api/v1/actions/transition-speed", &json!({"speed": "ludicrous"}).to_string());
    assert_eq!(status, 400);
    assert!(json_body(&body)["error"].is_string());
    let (status, _, _) = post(port, "/api/v1/actions/transition-speed", &json!({"speed": 3}).to_string());
    assert_eq!(status, 400);

    // switch responses carry the duration of the current speed for UI animation.
    let (_, _, body) = post(port, "/api/v1/actions/switch", &json!({"layer": "Audio", "shot": 4}).to_string());
    let v = json_body(&body);
    assert_eq!(v["layer"], "Audio");
    assert_eq!(v["durationMs"], 1000);
    assert_eq!(v["preview"], 4);
    assert_eq!(v["live"], 4);

    // Invalid switch requests are rejected without changing the layout.
    let cases = [
        (json!({"layer": "NoSuchLayer", "shot": 1}), 404),
        (json!({"layer": 99, "shot": 1}), 404),
        (json!({"layer": "Title", "shot": 99}), 400),
        (json!({"layer": "Title", "shot": 0}), 400),
        (json!({"layer": "Title", "shot": "1"}), 400),
        (json!({"shot": 1}), 400),
        (json!({"layer": "Title"}), 400),
        (json!({"layer": true, "shot": 1}), 400),
        (json!({"layer": "Title", "shot": 1, "autoLive": "yes"}), 400),
    ];
    for (body, expected) in cases {
        let (status, _, resp) = post(port, "/api/v1/actions/switch", &body.to_string());
        assert_eq!(status, expected, "body {body} -> {}", text(&resp));
        assert!(json_body(&resp)["error"].is_string());
    }
    let (_, _, body) = get(port, "/api/v1/stats.json");
    let stats = json_body(&body);
    assert_eq!(stats["live"], json!([1, null, 3, null, 4]));
    assert_eq!(stats["preview"], json!([1, null, 3, null, 4]));

    // Invalid auto-live requests.
    let (status, _, _) = post(port, "/api/v1/actions/auto-live", &json!({}).to_string());
    assert_eq!(status, 400);
    let (status, _, _) = post(port, "/api/v1/actions/auto-live", &json!({"on": "true"}).to_string());
    assert_eq!(status, 400);

    server.stop();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn action_output_controls_broadcast_record_iso_snapshot() {
    let dir = TempDir::new("outputs");
    let settings = Settings { snapshots_dir: dir.str_path("snaps"), ..Settings::default() };
    let (mut server, port) = start_server_with(&settings);

    // Broadcast requires a destination that was added first.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "rtmp://studio/live"}).to_string(),
    );
    assert_eq!(status, 409);
    assert!(json_body(&body)["error"].is_string());
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    assert_eq!(json_body(&body)["broadcast"], false);

    // add-destination (empty / duplicate / wrong type rejected).
    for dest in ["rtmp://studio/primary", "srt://studio:9000"] {
        let (status, _, body) = post(
            port,
            "/api/v1/actions/output",
            &json!({"action": "add-destination", "destination": dest}).to_string(),
        );
        assert_eq!(status, 200, "{}", text(&body));
        let v = json_body(&body);
        assert_eq!(v["ok"], true);
        assert_eq!(v["action"], "add-destination");
        assert_eq!(v["destination"], dest);
        let list = v["outputs"]["destinations"].as_array().unwrap();
        assert_eq!(list.last(), Some(&json!(dest)));
        assert!(list.len() <= 2 && list.contains(&json!(dest)));
    }
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    assert_eq!(json_body(&body)["destinations"], json!(["rtmp://studio/primary", "srt://studio:9000"]));
    let (status, _, _) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "add-destination", "destination": "rtmp://studio/primary"}).to_string(),
    );
    assert_eq!(status, 409);
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "add-destination", "destination": ""}).to_string());
    assert_eq!(status, 400);
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "add-destination"}).to_string());
    assert_eq!(status, 400);

    // Unknown destination still rejected.
    let (status, _, _) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "rtmp://nope"}).to_string(),
    );
    assert_eq!(status, 409);

    // Start broadcast; single active destination; restart replaces it.
    let (status, _, body) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "rtmp://studio/primary"}).to_string(),
    );
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["outputs"]["broadcast"], true);
    assert_eq!(v["outputs"]["activeDestination"], "rtmp://studio/primary");
    let (_, _, body) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "start-broadcast", "destination": "srt://studio:9000"}).to_string(),
    );
    assert_eq!(json_body(&body)["outputs"]["activeDestination"], "srt://studio:9000");
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    let outs = json_body(&body);
    assert_eq!(outs["broadcast"], true);
    assert_eq!(outs["activeDestination"], "srt://studio:9000");
    assert_eq!(outs["destinations"], json!(["rtmp://studio/primary", "srt://studio:9000"]));

    // Record toggle with explicit time_ms -> deterministic start/stop/duration.
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record", "time_ms": 1000}).to_string());
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    assert_eq!(v["recordToDisk"], true);
    assert_eq!(v["timeMs"], 1000);
    assert_eq!(v["outputs"]["recordToDisk"], true);
    assert_eq!(v["outputs"]["activeRecording"]["startedMs"], 1000);
    assert_eq!(v["outputs"]["activeRecording"]["path"], Value::Null);
    assert_eq!(v["outputs"]["recordingCount"], 1);
    assert_eq!(v["outputs"]["broadcast"], true, "record toggle must not disturb broadcast");

    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record", "time_ms": 3500}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["recordToDisk"], false);
    assert_eq!(v["outputs"]["recordToDisk"], false);
    assert_eq!(v["outputs"]["activeRecording"], Value::Null);
    assert_eq!(v["outputs"]["recordingCount"], 1);

    // Record toggle without time_ms uses the server clock.
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record"}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["outputs"]["recordToDisk"], true);
    assert_eq!(v["outputs"]["recordingCount"], 2);
    assert!(v["outputs"]["activeRecording"]["startedMs"].as_u64().is_some());
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "toggle-record", "time_ms": "soon"}).to_string());
    assert_eq!(status, 400);

    // ISO toggle and snapshot.
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "iso-toggle"}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["isoRecord"], true);
    assert_eq!(v["outputs"]["isoRecord"], true);
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "snapshot", "name": "live_001"}).to_string());
    assert_eq!(status, 200, "{}", text(&body));
    let v = json_body(&body);
    let snap1 = v["snapshot"].as_str().unwrap().to_string();
    assert!(snap1.ends_with("live_001.png"), "{snap1}");
    assert!(std::path::Path::new(&snap1).is_file(), "snapshot file must exist on disk");
    assert!(snap1.starts_with(&dir.str_path("snaps")), "snapshot goes into snapshots_dir: {snap1}");
    assert_eq!(v["file"], "live_001.png");
    let png = std::fs::read(&snap1).unwrap();
    assert_eq!(&png[..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A], "real PNG signature");
    assert_eq!(png.len() as u64, v["bytes"].as_u64().unwrap());
    // the generated snapshot is servable back through the media endpoint
    let (st, mhead, mbody) = get(port, &format!("/api/v1/media?path={}", url_encode(&snap1)));
    assert_eq!(st, 200);
    assert!(mhead.to_ascii_lowercase().contains("content-type: image/png"));
    assert_eq!(mbody, png);
    assert_eq!(v["outputs"]["snapshots"], json!([snap1]));
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "snapshot"}).to_string());
    assert_eq!(status, 200);
    let snap2 = json_body(&body)["snapshot"].as_str().unwrap().to_string();
    assert!(snap2.ends_with("snapshot_2.png"), "{snap2}");
    assert!(std::path::Path::new(&snap2).is_file());
    let (_, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "snapshot", "name": "Upper.PNG"}).to_string());
    let snap3 = json_body(&body)["snapshot"].as_str().unwrap().to_string();
    assert!(snap3.ends_with("Upper.PNG"), "{snap3}");
    assert!(std::path::Path::new(&snap3).is_file());
    assert_eq!(json_body(&body)["outputs"]["snapshots"], json!([snap1, snap2, snap3]));

    // ISO toggles back off, stop-broadcast leaves recording untouched.
    let (_, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "iso-toggle"}).to_string());
    assert_eq!(json_body(&body)["isoRecord"], false);
    let (status, _, body) = post(port, "/api/v1/actions/output", &json!({"action": "stop-broadcast"}).to_string());
    assert_eq!(status, 200);
    let v = json_body(&body);
    assert_eq!(v["outputs"]["broadcast"], false);
    assert_eq!(v["outputs"]["activeDestination"], Value::Null);
    assert_eq!(v["outputs"]["recordToDisk"], true);
    assert_eq!(v["outputs"]["recordingCount"], 2);
    // Stopping again is harmless.
    let (status, _, _) = post(port, "/api/v1/actions/output", &json!({"action": "stop-broadcast"}).to_string());
    assert_eq!(status, 200);

    // Unknown/invalid output actions.
    for bad in [json!({}), json!({"action": ""}), json!({"action": 7}), json!({"action": "explode"})] {
        let (status, _, body) = post(port, "/api/v1/actions/output", &bad.to_string());
        assert_eq!(status, 400, "body {bad}: {}", text(&body));
        assert!(json_body(&body)["error"].is_string());
    }

    // GET /api/v1/state/outputs reflects everything persisted in the state model.
    let (_, _, body) = get(port, "/api/v1/state/outputs");
    let outs = json_body(&body);
    assert_eq!(outs["broadcast"], false);
    assert_eq!(outs["recordToDisk"], true);
    assert_eq!(outs["recordingCount"], 2);
    assert_eq!(outs["snapshots"], json!([snap1, snap2, snap3]));
    assert_eq!(outs["recordings"].as_array().unwrap().len(), 2);
    assert_eq!(outs["recordings"][0]["startedMs"], 1000);
    assert_eq!(outs["recordings"][0]["stoppedMs"], 3500);
    assert_eq!(outs["recordings"][0]["durationMs"], 2500);
    assert_eq!(outs["recordings"][0]["active"], false);
    assert!(outs["recordings"][1]["active"].as_bool().is_some());
    assert!(outs["recordingMarkers"].is_array());
    let (status, _, _) = post(port, "/api/v1/state/outputs", "{}");
    assert_eq!(status, 405);

    server.stop();
}

#[test]
fn concurrent_polling_and_actions_share_state_safely() {
    let (mut server, port) = start_server();
    let path = temp_path("concurrent");
    std::fs::write(&path, SHOW).unwrap();
    let (status, _, _) = post(port, "/api/v1/actions/open", &json!({"path": path.to_str().unwrap()}).to_string());
    assert_eq!(status, 200);
    let (status, _, _) = post(
        port,
        "/api/v1/actions/output",
        &json!({"action": "add-destination", "destination": "rtmp://studio/live"}).to_string(),
    );
    assert_eq!(status, 200);

    let mut handles = Vec::new();
    for worker in 0..8 {
        handles.push(std::thread::spawn(move || {
            for round in 0..12 {
                if worker % 2 == 0 {
                    // Poller: existing GUI poll set.
                    for target in [
                        "/api/v1/stats.json",
                        "/api/v1/state/latency",
                        "/api/v1/state/outputs",
                        "/api/v1/state/streaming",
                        "/api/v1/state/speedtest",
                    ] {
                        let (status, _, body) = get(port, target);
                        assert_eq!(status, 200, "{target}");
                        assert!(json_body(&body).is_object());
                    }
                } else {
                    // Mutator: alternate broadcast on/off and snapshot/ISO toggles.
                    let body = if round % 2 == 0 {
                        json!({"action": "start-broadcast", "destination": "rtmp://studio/live"}).to_string()
                    } else {
                        json!({"action": "stop-broadcast"}).to_string()
                    };
                    let (status, _, resp) = post(port, "/api/v1/actions/output", &body);
                    assert_eq!(status, 200, "{}", text(&resp));
                    let (status, _, resp) = post(port, "/api/v1/actions/output", &json!({"action": "iso-toggle"}).to_string());
                    assert_eq!(status, 200, "{}", text(&resp));
                    assert!(json_body(&resp)["outputs"].is_object());
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("worker thread must not panic");
    }
    // State remains consistent and the server still serves after the concurrent load.
    let (status, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(status, 200);
    assert_eq!(json_body(&body)["document"]["shots"], 4);
    let (status, _, body) = get(port, "/api/v1/state/outputs");
    assert_eq!(status, 200);
    let outs = json_body(&body);
    assert_eq!(outs["destinations"], json!(["rtmp://studio/live"]));
    assert_eq!(outs["recordToDisk"], false);
    assert!(outs["isoRecord"].is_boolean());
    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200);
    assert!(text(&body).contains("OpenStage"));

    server.stop();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn cli_ui_alias_serves_the_web_gui_on_an_ephemeral_port() {
    let settings_file = temp_path("settings");
    let _ = std::fs::remove_file(&settings_file);
    let mut child = Command::new(env!("CARGO_BIN_EXE_openstage"))
        .args(["ui", "0"])
        .env("OPENSTAGE_SETTINGS_PATH", &settings_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let v: Value = serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("bad startup line {line:?}: {e}"));
    assert_eq!(v["kind"], "serve");
    assert_eq!(v["host"], "127.0.0.1");
    let port = v["port"].as_u64().unwrap() as u16;
    assert_ne!(port, 0);

    let (status, head, body) = get(port, "/");
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: text/html"));
    assert!(text(&body).contains("OpenStage"));
    let (status, _, body) = post(port, "/api/v1/actions/auto-live", &json!({"on": true}).to_string());
    assert_eq!(status, 200, "{}", text(&body));
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["autoLive"], true);

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&settings_file);
}

// ===================== settings, playlists, transition slots, save, media =====================

const MEDIA_SHOW: &str = r#"<document version="4" title="Media Demo">
  <assets>
    <asset name="Still" unique_id="m1" type="shot" media-type="1" url="__PNG__" created_for_layer="1" width="1920" height="1080" />
    <asset name="Clip" unique_id="m2" type="shot" media-type="2" url="__MP4__" created_for_layer="3" />
    <asset name="No Media" unique_id="m3" type="shot" media-type="9" created_for_layer="3" />
  </assets>
  <shots>
    <shot unique_id="m1" event_type="2" />
    <shot unique_id="m2" event_type="2" />
    <shot unique_id="m3" event_type="2" />
  </shots>
</document>"#;

#[test]
fn settings_get_post_validate_and_apply_live() {
    let (mut server, port) = start_server();
    // GET default settings document (settings + read-only info for all Preferences pages)
    let (status, _, body) = get(port, "/api/v1/settings");
    assert_eq!(status, 200);
    let s = json_body(&body);
    assert_eq!(s["fixed_latency_ms"], 100.0);
    assert_eq!(s["snapshots_dir"], "snapshots");
    assert_eq!(s["auto_live_on_by_default"], false);
    assert_eq!(s["http_port"], Value::Null);
    assert_eq!(s["canvas"], json!({"width": 1280, "height": 720, "fps": 30}));
    assert_eq!(s["shot_display"], json!({"show_shot_numbers": true, "show_layer_badges": true, "compact_cards": false}));
    assert_eq!(s["private"], json!({"remember_selection": false, "highlight_borders": false, "confirm_clear_playlist": true}));
    assert_eq!(s["version"], env!("CARGO_PKG_VERSION"));
    // No product-licensing metadata in the OSS settings/HTTP schema.
    for key in ["license", "licence", "edition", "hide_unlicensed_features"] {
        assert!(s.get(key).is_none(), "settings schema must not expose {key}");
    }
    assert_eq!(s["update_source"], Value::Null);
    assert_eq!(s["settings_file"], Value::Null);
    assert_eq!(s["latency"]["targetLatencyMs"], 100.0);
    assert_eq!(s["latency"]["maxStepMs"], 5.0);
    assert_eq!(s["documentPath"], Value::Null);

    // The settings route is GET-only: POST there is 405 with Allow: GET.
    let (status, head, _) = post(port, "/api/v1/settings", "{}");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: get"));

    // Partial update applies live: governor target, snapshot dir, AutoLive-on-open.
    let dir = TempDir::new("settings_snaps");
    let snaps = dir.str_path("shots-here");
    let (status, v) = post_json(port, "/api/v1/actions/settings", &json!({
        "fixed_latency_ms": 240.5,
        "snapshots_dir": snaps,
        "auto_live_on_by_default": true
    }));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "settings");
    let mut applied: Vec<String> = v["applied"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    applied.sort();
    assert_eq!(applied, vec!["auto_live_on_by_default", "fixed_latency_ms", "snapshots_dir"]);
    assert_eq!(v["settings"]["fixed_latency_ms"], 240.5);

    // Governor target updated live.
    let (_, _, body) = get(port, "/api/v1/state/latency");
    assert_eq!(json_body(&body)["targetLatencyMs"], 240.5);
    let (_, _, body) = get(port, "/api/v1/settings");
    let s = json_body(&body);
    assert_eq!(s["fixed_latency_ms"], 240.5);
    assert_eq!(s["snapshots_dir"], snaps);
    assert_eq!(s["auto_live_on_by_default"], true);
    assert_eq!(s["latency"]["targetLatencyMs"], 240.5);

    // auto_live_on_by_default is applied to documents loaded through open.
    let wcst = temp_path("settings_open");
    std::fs::write(&wcst, SHOW).unwrap();
    let (status, v) = post_json(port, "/api/v1/actions/open", &json!({"path": wcst.to_str().unwrap()}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["stats"]["autoLive"], true);
    let _ = std::fs::remove_file(&wcst);

    // Snapshots now go to the updated directory without restarting.
    let (status, v) = post_json(port, "/api/v1/actions/output", &json!({"action": "snapshot", "name": "after_settings"}));
    assert_eq!(status, 200, "{v}");
    let snap = v["snapshot"].as_str().unwrap();
    assert!(snap.starts_with(&snaps), "{snap}");
    assert!(std::path::Path::new(snap).is_file());

    // Nested canvas / shot_display / private settings update partially.
    let (status, v) = post_json(port, "/api/v1/actions/settings", &json!({
        "canvas": {"width": 1920, "height": 1080, "fps": 60},
        "shot_display": {"compact_cards": true, "show_shot_numbers": false},
        "private": {"remember_selection": true, "confirm_clear_playlist": false}
    }));
    assert_eq!(status, 200, "{v}");
    let (_, _, body) = get(port, "/api/v1/settings");
    let s = json_body(&body);
    assert_eq!(s["canvas"], json!({"width": 1920, "height": 1080, "fps": 60}));
    assert_eq!(s["shot_display"], json!({"show_shot_numbers": false, "show_layer_badges": true, "compact_cards": true}));
    assert_eq!(s["private"], json!({"remember_selection": true, "highlight_borders": false, "confirm_clear_playlist": false}));

    // Invalid patches are rejected atomically; nothing changes.
    let before = s.clone();
    let bad_bodies = [
        json!({}), json!({"unknown_key": 1}), json!({"http_port": 8789}),
        json!({"fixed_latency_ms": -5}), json!({"fixed_latency_ms": "fast"}),
        json!({"snapshots_dir": ""}), json!({"snapshots_dir": 7}),
        json!({"auto_live_on_by_default": 1}), json!({"hide_unlicensed_features": true}),
        json!({"license": "x"}), json!({"edition": "community"}),
        json!({"canvas": {"width": 8}}), json!({"canvas": {"fps": 500}}), json!({"canvas": {"depth": 8}}),
        json!({"canvas": "1920x1080"}), json!({"shot_display": {"compact_cards": "y"}}),
        json!({"private": {"flag": true}}), json!({"fixed_latency_ms": 10, "canvas": {"width": 0}}),
    ];
    for bad in bad_bodies {
        let (status, v) = post_json(port, "/api/v1/actions/settings", &bad);
        assert_eq!(status, 400, "body {bad}: {v}");
        assert!(v["error"].is_string());
    }
    let (_, _, body) = get(port, "/api/v1/settings");
    let after = json_body(&body);
    for key in ["fixed_latency_ms", "snapshots_dir", "auto_live_on_by_default", "canvas", "shot_display", "private"] {
        assert_eq!(after[key], before[key], "settings.{key} must be unchanged after rejected patches");
    }
    for key in ["license", "edition", "hide_unlicensed_features"] {
        assert!(after.get(key).is_none(), "settings must not gain licensing field {key}");
    }
    let (_, _, body) = get(port, "/api/v1/state/latency");
    assert_eq!(json_body(&body)["targetLatencyMs"], 240.5);
    server.stop();
}

#[test]
fn settings_post_persists_to_configured_settings_file() {
    use openstage_core::http_server::ServerState;
    let dir = TempDir::new("persist");
    let file = dir.path().join("nested").join("settings.json");
    let mut state = ServerState::with_settings_path(&Settings::default(), ServerConfig::default(), Some(file.clone()));
    let r = state.handle_request(
        "POST",
        "/api/v1/actions/settings",
        br#"{"fixed_latency_ms":180,"snapshots_dir":"D:/captures","canvas":{"width":1920,"height":1080,"fps":50},"private":{"highlight_borders":true}}"#,
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains("\"applied\""));
    assert!(file.is_file(), "settings file written");
    let saved = Settings::load(&file).unwrap();
    assert_eq!(saved.fixed_latency_ms, 180.0);
    assert_eq!(saved.snapshots_dir, "D:/captures");
    assert_eq!(saved.canvas.width, 1920);
    assert_eq!(saved.canvas.fps, 50);
    assert!(saved.private.highlight_borders);
    let (_, lat) = state.handle("GET", "/api/v1/state/latency");
    assert_eq!(lat["targetLatencyMs"], 180.0);
    let (_, doc) = state.handle("GET", "/api/v1/settings");
    assert_eq!(doc["settings_file"], file.to_string_lossy().as_ref());
    assert_eq!(doc["fixed_latency_ms"], 180.0);

    // A rejected patch does not rewrite the file.
    let r = state.handle_request("POST", "/api/v1/actions/settings", br#"{"fixed_latency_ms":-1}"#);
    assert_eq!(r.status, 400);
    assert_eq!(Settings::load(&file).unwrap(), saved);

    // Without a configured settings path updates stay in memory (no file is written).
    let mut mem = ServerState::new(&Settings::default(), ServerConfig::default());
    let r = mem.handle_request("POST", "/api/v1/actions/settings", br#"{"fixed_latency_ms":55}"#);
    assert_eq!(r.status, 200);
    assert_eq!(Settings::load(&file).unwrap().fixed_latency_ms, 180.0);
    let (_, v) = mem.handle("GET", "/api/v1/settings");
    assert_eq!(v["fixed_latency_ms"], 55.0);
    assert_eq!(v["settings_file"], Value::Null);
}

#[test]
fn transition_slot_and_playlists_actions_roundtrip_over_http() {
    let (mut server, port) = start_server();
    let path = temp_path("stateful");
    std::fs::write(&path, SHOW).unwrap();
    let (status, v) = post_json(port, "/api/v1/actions/open", &json!({"path": path.to_str().unwrap()}));
    assert_eq!(status, 200, "{v}");

    // Transition slots 1 <-> 2, persisted in stats.json.
    let (status, v) = post_json(port, "/api/v1/actions/transition-slot", &json!({"index": 2}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "transition-slot");
    assert_eq!(v["index"], 2);
    assert_eq!(v["activeTransition"], 2);
    assert_eq!(v["stats"]["activeTransition"], 2);
    assert_eq!(v["stats"]["transitionSlots"], json!([
        {"index": 1, "name": "Transition 1", "active": false},
        {"index": 2, "name": "Transition 2", "active": true},
    ]));
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["activeTransition"], 2);
    let (status, v) = post_json(port, "/api/v1/actions/transition-slot", &json!({"index": 1}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["stats"]["activeTransition"], 1);
    assert_eq!(v["stats"]["transitionSlots"][0]["active"], true);
    for bad in [json!({}), json!({"index": 0}), json!({"index": 3}), json!({"index": "2"}), json!({"index": true})] {
        let (status, v) = post_json(port, "/api/v1/actions/transition-slot", &bad);
        assert_eq!(status, 400, "body {bad}: {v}");
        assert!(v["error"].is_string());
    }
    let (_, _, body) = get(port, "/api/v1/stats.json");
    assert_eq!(json_body(&body)["activeTransition"], 1);

    // Default playlists in stats.json.
    let stats = json_body(&get(port, "/api/v1/stats.json").2);
    assert_eq!(stats["playlists"], json!([
        {"index": 1, "name": "Playlist 1", "shotIds": [], "count": 0},
        {"index": 2, "name": "Playlist 2", "shotIds": [], "count": 0},
    ]));

    // Add by 1-based index and by name; duplicates allowed; playlists are independent.
    let (status, v) = post_json(port, "/api/v1/actions/playlist-add-shot", &json!({"playlist": 1, "shot": 3}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["action"], "playlist-add-shot");
    assert_eq!(v["playlist"], json!({"index": 1, "name": "Playlist 1", "shotIds": [3], "count": 1}));
    let (status, v) = post_json(port, "/api/v1/actions/playlist-add-shot", &json!({"playlist": "Playlist 1", "shot": 1}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["playlist"]["shotIds"], json!([3, 1]));
    let (status, v) = post_json(port, "/api/v1/actions/playlist-add-shot", &json!({"playlist": 1, "shot": 3}));
    assert_eq!(status, 200);
    assert_eq!(v["playlist"]["shotIds"], json!([3, 1, 3]));
    let (status, v) = post_json(port, "/api/v1/actions/playlist-add-shot", &json!({"playlist": 2, "shot": 4}));
    assert_eq!(status, 200);
    assert_eq!(v["playlists"][0]["count"], 3);
    assert_eq!(v["playlists"][1]["shotIds"], json!([4]));
    let stats = json_body(&get(port, "/api/v1/stats.json").2);
    assert_eq!(stats["playlists"][0]["shotIds"], json!([3, 1, 3]));
    assert_eq!(stats["playlists"][1]["shotIds"], json!([4]));

    // Remove deletes one occurrence; removing an absent shot is 404.
    let (status, v) = post_json(port, "/api/v1/actions/playlist-remove-shot", &json!({"playlist": 1, "shot": 3}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["action"], "playlist-remove-shot");
    assert_eq!(v["playlist"]["shotIds"], json!([1, 3]));
    let (status, v) = post_json(port, "/api/v1/actions/playlist-remove-shot", &json!({"playlist": 1, "shot": 2}));
    assert_eq!(status, 404, "{v}");
    assert!(v["error"].as_str().unwrap().contains("not in playlist"));

    // Clear only the addressed playlist.
    let (status, v) = post_json(port, "/api/v1/actions/playlist-clear", &json!({"playlist": 1}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["action"], "playlist-clear");
    assert_eq!(v["playlist"]["shotIds"], json!([]));
    assert_eq!(v["playlists"][1]["shotIds"], json!([4]));
    let stats = json_body(&get(port, "/api/v1/stats.json").2);
    assert_eq!(stats["playlists"][0]["shotIds"], json!([]));
    assert_eq!(stats["playlists"][1]["shotIds"], json!([4]));

    // Validation errors.
    for (target, bad, expected) in [
        ("/api/v1/actions/playlist-add-shot", json!({"playlist": 3, "shot": 1}), 404),
        ("/api/v1/actions/playlist-add-shot", json!({"playlist": "Nope", "shot": 1}), 404),
        ("/api/v1/actions/playlist-add-shot", json!({"playlist": 0, "shot": 1}), 400),
        ("/api/v1/actions/playlist-add-shot", json!({"playlist": 1, "shot": 0}), 400),
        ("/api/v1/actions/playlist-add-shot", json!({"playlist": 1, "shot": 99}), 400),
        ("/api/v1/actions/playlist-add-shot", json!({"playlist": 1, "shot": "1"}), 400),
        ("/api/v1/actions/playlist-add-shot", json!({"shot": 1}), 400),
        ("/api/v1/actions/playlist-add-shot", json!({"playlist": 1}), 400),
        ("/api/v1/actions/playlist-remove-shot", json!({"playlist": 2, "shot": 1}), 404),
        ("/api/v1/actions/playlist-clear", json!({"playlist": true}), 400),
        ("/api/v1/actions/playlist-clear", json!({}), 400),
    ] {
        let (status, v) = post_json(port, target, &bad);
        assert_eq!(status, expected, "{target} {bad}: {v}");
        assert!(v["error"].is_string());
    }
    // State is untouched after rejected requests.
    let stats = json_body(&get(port, "/api/v1/stats.json").2);
    assert_eq!(stats["playlists"][0]["shotIds"], json!([]));
    assert_eq!(stats["playlists"][1]["shotIds"], json!([4]));

    // Opening another document resets the playlists to the two defaults.
    let (status, _) = post_json(port, "/api/v1/actions/open", &json!({"path": path.to_str().unwrap()}));
    assert_eq!(status, 200);
    let stats = json_body(&get(port, "/api/v1/stats.json").2);
    assert_eq!(stats["playlists"][0]["shotIds"], json!([]));
    assert_eq!(stats["playlists"][1]["shotIds"], json!([]));

    // GET on action endpoints stays 405 + Allow: POST.
    let (status, head, _) = get(port, "/api/v1/actions/playlist-add-shot");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: post"));
    server.stop();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn save_action_writes_document_to_loaded_or_explicit_path() {
    let (mut server, port) = start_server();
    let dir = TempDir::new("save");
    // The default in-memory document has no path yet -> 409.
    let (status, v) = post_json(port, "/api/v1/actions/save", &json!({}));
    assert_eq!(status, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("no loaded path"));

    // An explicit path saves the document and becomes the loaded path (parents created).
    let explicit = dir.str_path("nested/saved.wcst");
    let (status, v) = post_json(port, "/api/v1/actions/save", &json!({"path": explicit.clone()}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "save");
    assert_eq!(v["path"], explicit);
    let saved_bytes = std::fs::read(&explicit).unwrap();
    assert_eq!(v["bytes"].as_u64().unwrap() as usize, saved_bytes.len());
    let saved_text = String::from_utf8(saved_bytes).unwrap();
    assert!(saved_text.contains("<document"));
    assert!(saved_text.contains("<assets"));
    assert!(saved_text.contains("<shots"));
    let saved_doc = openstage_core::Document::from_wcst_str(&saved_text).expect("saved doc parses");
    assert_eq!(saved_doc.shots.len(), 0);
    let (_, _, body) = get(port, "/api/v1/settings");
    assert_eq!(json_body(&body)["documentPath"], explicit);

    // Plain save reuses the stored path.
    std::fs::remove_file(&explicit).unwrap();
    let (status, v) = post_json(port, "/api/v1/actions/save", &json!({}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["path"], explicit);
    assert!(std::path::Path::new(&explicit).is_file());

    // Open sets the loaded path; save writes a document that round-trips.
    let src = dir.str_path("show.wcst");
    std::fs::write(&src, SHOW).unwrap();
    let (status, v) = post_json(port, "/api/v1/actions/open", &json!({"path": src}));
    assert_eq!(status, 200, "{v}");
    let (_, _, body) = get(port, "/api/v1/settings");
    assert_eq!(json_body(&body)["documentPath"], src);
    let (status, v) = post_json(port, "/api/v1/actions/save", &json!({}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["path"], src);
    let reread = std::fs::read_to_string(&src).unwrap();
    let doc = openstage_core::Document::from_wcst_str(&reread).expect("saved document must parse");
    assert_eq!(doc.shots.len(), 4);
    assert_eq!(doc.assets.len(), 4);
    assert_eq!(doc.others.len(), 1);
    assert_eq!(doc.shots[0].name, "Stage Logo");
    // Saving is idempotent on the serialised form.
    let before = std::fs::read_to_string(&src).unwrap();
    let (status, _) = post_json(port, "/api/v1/actions/save", &json!({}));
    assert_eq!(status, 200);
    assert_eq!(std::fs::read_to_string(&src).unwrap(), before);

    // Save-as to another explicit path updates the loaded path.
    let other = dir.str_path("copy/again.wcst");
    let (status, v) = post_json(port, "/api/v1/actions/save", &json!({"path": other.clone()}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["path"], other);
    assert!(std::path::Path::new(&other).is_file());
    let (_, _, body) = get(port, "/api/v1/settings");
    assert_eq!(json_body(&body)["documentPath"], other);

    // Invalid path values + method mismatch.
    assert_eq!(post_json(port, "/api/v1/actions/save", &json!({"path": "  "})).0, 400);
    assert_eq!(post_json(port, "/api/v1/actions/save", &json!({"path": 7})).0, 400);
    let (status, head, _) = get(port, "/api/v1/actions/save");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: post"));
    server.stop();
}

#[test]
fn media_endpoint_serves_local_files_with_ranges_and_shot_resolution() {
    let dir = TempDir::new("media");
    let png_bytes: Vec<u8> = (0..256u32).map(|i| (i % 251) as u8).collect();
    let png_path = dir.path().join("still frame #1.png");
    std::fs::write(&png_path, &png_bytes).unwrap();
    let mp4_bytes: Vec<u8> = (0..1000u32).map(|i| ((i * 7) % 256) as u8).collect();
    let mp4_path = dir.path().join("clip & roll.mp4");
    std::fs::write(&mp4_path, &mp4_bytes).unwrap();
    let png_str = png_path.to_string_lossy().into_owned();
    let mp4_str = mp4_path.to_string_lossy().into_owned();

    let doc_src = MEDIA_SHOW
        .replace("__PNG__", &png_str.replace('&', "&amp;"))
        .replace("__MP4__", &mp4_str.replace('&', "&amp;"));
    let doc_path = temp_path("media_show");
    std::fs::write(&doc_path, doc_src).unwrap();

    let (mut server, port) = start_server();
    let (status, v) = post_json(port, "/api/v1/actions/open", &json!({"path": doc_path.to_str().unwrap()}));
    assert_eq!(status, 200, "{v}");
    // stats.json exposes each shot's resolved media path + asset attrs.
    assert_eq!(v["stats"]["shots"][0]["media"], png_str);
    assert_eq!(v["stats"]["shots"][1]["media"], mp4_str);
    assert_eq!(v["stats"]["shots"][2]["media"], Value::Null);
    assert_eq!(v["stats"]["shots"][0]["assetAttrs"]["width"], "1920");
    assert_eq!(v["stats"]["shots"][0]["assetAttrs"]["url"], png_str);

    // 200 full body by path (URL-encoded spaces / # / &) and by shot id.
    for target in [
        format!("/api/v1/media?path={}", url_encode(&png_str)),
        "/api/v1/media?shot=1".to_string(),
    ] {
        let (status, head, body) = get(port, &target);
        assert_eq!(status, 200, "{target}: {}", String::from_utf8_lossy(&body));
        assert_eq!(header_value(&head, "content-type").as_deref(), Some("image/png"));
        assert_eq!(header_value(&head, "accept-ranges").as_deref(), Some("bytes"));
        assert_eq!(header_value(&head, "content-length").as_deref(), Some("256"));
        assert_eq!(body, png_bytes, "{target}");
    }
    let (status, head, body) = get(port, "/api/v1/media?shot=2");
    assert_eq!(status, 200);
    assert_eq!(header_value(&head, "content-type").as_deref(), Some("video/mp4"));
    assert_eq!(body, mp4_bytes);

    // 206 partial content: explicit range, open-ended range, suffix range, clamped end.
    let cases: [(&str, usize, usize, &str, &str); 5] = [
        ("bytes=0-9", 0, 10, "bytes 0-9/256", "10"),
        ("bytes=250-", 250, 256, "bytes 250-255/256", "6"),
        ("bytes=-10", 246, 256, "bytes 246-255/256", "10"),
        ("bytes=240-999", 240, 256, "bytes 240-255/256", "16"),
        ("bytes=-999", 0, 256, "bytes 0-255/256", "256"),
    ];
    for (range, start, end, cr, len) in cases {
        let (status, head, body) = get_range(port, &format!("/api/v1/media?path={}", url_encode(&png_str)), range);
        assert_eq!(status, 206, "range {range}: {head}");
        assert_eq!(body, png_bytes[start..end], "range {range} body slice");
        assert_eq!(header_value(&head, "content-range").as_deref(), Some(cr), "range {range}");
        assert_eq!(header_value(&head, "content-length").as_deref(), Some(len), "range {range}");
        assert_eq!(header_value(&head, "content-type").as_deref(), Some("image/png"));
        assert_eq!(header_value(&head, "accept-ranges").as_deref(), Some("bytes"));
    }
    // Range by shot id works too.
    let (status, head, body) = get_range(port, "/api/v1/media?shot=1", "bytes=100-109");
    assert_eq!(status, 206);
    assert_eq!(body, png_bytes[100..110]);
    assert_eq!(header_value(&head, "content-range").as_deref(), Some("bytes 100-109/256"));
    // Unknown range unit is ignored -> full 200.
    let (status, head, body) = get_range(port, "/api/v1/media?shot=1", "items=0-1");
    assert_eq!(status, 200);
    assert_eq!(body, png_bytes);
    assert_eq!(header_value(&head, "content-range"), None);

    // Unsatisfiable / malformed ranges -> 416 with Content-Range: bytes */total.
    for range in ["bytes=300-400", "bytes=abc", "bytes=-0", "bytes=5-2", "bytes=-"] {
        let (status, head, body) = get_range(port, "/api/v1/media?shot=1", range);
        assert_eq!(status, 416, "range {range}: {head}");
        assert_eq!(header_value(&head, "content-range").as_deref(), Some("bytes */256"));
        assert!(json_body(&body)["error"].is_string());
    }

    // 404s: shot without media, unknown shot, missing file, unsupported extension.
    for target in [
        "/api/v1/media?shot=3".to_string(),
        "/api/v1/media?shot=99".to_string(),
        format!("/api/v1/media?path={}", url_encode(&dir.str_path("missing.png"))),
    ] {
        let (status, head, body) = get(port, &target);
        assert_eq!(status, 404, "{target}");
        assert!(head.to_ascii_lowercase().contains("content-type: application/json"));
        assert!(json_body(&body)["error"].is_string());
    }
    let txt = dir.path().join("notes.txt");
    std::fs::write(&txt, b"not media").unwrap();
    let (status, _, body) = get(port, &format!("/api/v1/media?path={}", url_encode(&txt.to_string_lossy())));
    assert_eq!(status, 404);
    assert!(json_body(&body)["error"].as_str().unwrap().contains("unsupported media type"));

    // 400s: missing / empty / invalid query parameters.
    for target in ["/api/v1/media", "/api/v1/media?path=", "/api/v1/media?path=%20", "/api/v1/media?shot=abc", "/api/v1/media?shot=0"] {
        let (status, _, body) = get(port, target);
        assert_eq!(status, 400, "{target}");
        assert!(json_body(&body)["error"].is_string());
    }
    // POST is not allowed on the media route.
    let (status, head, _) = post(port, "/api/v1/media?shot=1", "{}");
    assert_eq!(status, 405);
    assert!(head.to_ascii_lowercase().contains("allow: get"));

    server.stop();
    let _ = std::fs::remove_file(&doc_path);
}
