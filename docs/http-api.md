# OpenStage HTTP state API

OpenStage exposes a small, loopback-only JSON state feed, a set of POST control actions and an
embedded Web GUI while `openstage serve` (or its `openstage ui` alias) is running.
The path names (`/api/v1/state/latency`, `/api/v1/state/streaming`,
`/api/v1/state/speedtest`, `/api/v1/stats.json`, `/api/v1/stats/legend.json`) are kept as
integration points. The plain `stats.json` object document and all action schemas are
OpenStage-owned (cleanroom decision WC-Q-02 / WC-Q-09). The `stats.json?args=...` curve array
and `stats/legend.json` follow the recovered specimen shapes; their metric **values** are
OpenStage's own real server samples (see [Stats endpoints](#specimen-shaped-stats-endpoints)).
There is no cloud service: `speedtest` only reports the locally configured relay endpoint, and
the Web GUI makes same-origin requests only. OpenStage is an OSS build: there is no product
licensing, licence URI scheme or licence UI.

## Running the server

```
openstage serve <port> [--session-id X] [--session-key Y] [--streaming]
openstage ui <port> [--session-id X] [--session-key Y] [--streaming]   # alias of serve
```

- Binds `127.0.0.1:<port>` only (never a non-loopback interface). Pass `0` to let the OS pick
  an ephemeral port; the chosen URL is printed on the first stdout line as JSON:
  `{"kind":"serve","url":"http://127.0.0.1:<port>","host":"127.0.0.1","port":<port>,"fixed_latency_ms":100.0}`.
- Open `http://127.0.0.1:<port>/` in a browser for the embedded Web GUI. `openstage ui` starts
  the same server as `openstage serve` (identical flags and output).
- The server builds a fresh in-process app with one default `Document` titled `OpenStage`
  (5 default layers: `Title`, `Foreground`, `Normal`, `Background`, `Audio`; no shots/assets)
  and a latency governor whose target is `settings.fixed_latency_ms`.
- Connections are handled on short-lived threads over one shared, mutex-protected server state,
  so GUI polling and action requests can run concurrently.
- `--session-id` (default `openstage-local`) and `--session-key` (default empty) are echoed by
  the state routes; `--streaming` reports streaming as active (default `false`).
- Preferences are read from `%APPDATA%\OpenStage\settings.json` (override with the
  `OPENSTAGE_SETTINGS_PATH` environment variable). A missing file means defaults; a corrupt
  file prints a warning and falls back to defaults so the server still starts. See
  [Settings file](#settings-file).

## Protocol

- HTTP/1.1 over TCP on `127.0.0.1`, `Connection: close` on every response.
- `GET` serves the Web GUI assets (see [Web GUI routes](#web-gui-routes-get)) and the JSON
  state routes. `POST` is accepted only on the [action endpoints](#action-endpoints-post).
  `POST` to any other path returns `405 Method Not Allowed` with `Allow: GET`; `GET` on an
  action endpoint returns `405` with `Allow: POST`. Every `405` carries an `Allow` header.
- JSON responses have `Content-Type: application/json`. Most routes return a single JSON
  object; `GET /api/v1/stats.json?args=...` returns a JSON array (see below). Query strings are
  ignored except for `args` on the stats routes. UI assets carry `text/html; charset=utf-8`,
  `text/javascript; charset=utf-8` or `text/css; charset=utf-8`.
- Action request bodies are JSON objects sent with `Content-Length` (at most 64 KiB; larger
  bodies return `413`). The request head is limited to 16 KiB.
- Unknown paths return `404`. A malformed request line, an invalid `Content-Length` or a
  malformed/ill-typed action body returns `400`.

| Status | Body | When |
|---|---|---|
| `200` | route document, asset or action result | known path, allowed method |
| `400` | `{"error":"..."}` | malformed request line / JSON body / field; invalid `.wcst` on `open` |
| `404` | `{"error":"..."}` | unknown path or action endpoint; missing `.wcst` file; unknown layer on `switch` |
| `405` | `{"error":"method not allowed"}` | method not allowed on the path (see `Allow`) |
| `409` | `{"error":"..."}` | route table invoked without a document; output state conflict (unknown/duplicate destination) |
| `413` | `{"error":"request too large"}` | head over 16 KiB or body over 64 KiB |

Every error body is a JSON object with a human-readable `"error"` string. Shared session
members:

| Member | Type | Meaning |
|---|---|---|
| `sessionId` | string | `--session-id` value |
| `sessionKey` | string | `--session-key` value |

## `GET /api/v1/state/latency`

Session credentials plus the closed-loop latency governor state and current live layout.

| Member | Type | Meaning |
|---|---|---|
| `sessionId` | string | see above |
| `sessionKey` | string | see above |
| `qpcTimestamp` | integer | monotonic timestamp in nanoseconds (performance-counter clock normalised to ns, measured from server-state creation) |
| `targetLatencyMs` | number | configured fixed target latency (`settings.fixed_latency_ms`) |
| `audioDelayMs` | number | extra audio delay currently applied by the governor (ms) |
| `maxStepMs` | number | maximum micro-adjustment per observation (ms) |
| `videoLeadsAudioMs` | number | current video-minus-audio drift in ms given the target path |
| `autoLive` | boolean | document AutoLive flag |
| `liveShots` | array of integer \| null | per layer (1-based order), the 1-based shot ID currently live, or `null` for empty |

## `GET /api/v1/state/streaming`

Active streaming session state (local only).

| Member | Type | Meaning |
|---|---|---|
| `sessionId` | string | see above |
| `sessionKey` | string | see above |
| `streaming` | boolean | `true` when the server was started with `--streaming` |
| `autoLive` | boolean | document AutoLive flag |
| `liveShots` | array of integer \| null | per-layer live shot IDs, 1-based, `null` if empty |

## `GET /api/v1/state/speedtest`

Local report for the configured relay endpoint (no the original vendor cloud is contacted).

| Member | Type | Meaning |
|---|---|---|
| `sessionId` | string | see above |
| `sessionKey` | string | see above |
| `state` | string | `"unconfigured"` when no relay endpoint is configured; `"idle"` when one is configured |
| `relayEndpoint` | string \| null | configured relay endpoint (`null` when unconfigured; `openstage serve` does not configure one, so it reports `null` / `"unconfigured"`) |

## `GET /api/v1/stats.json`

Without `args`, returns the OpenStage statistics **object** for the served document (the Web GUI
and existing tests use this form). With `?args=<URL-encoded JSON>`, returns the specimen-shaped
curve **array** described in [Specimen-shaped stats endpoints](#specimen-shaped-stats-endpoints).

| Member | Type | Meaning |
|---|---|---|
| `document` | object | `{ "title": string, "assets": integer, "shots": integer, "otherChildren": integer, "rootAttrs": object }` |
| `layers` | array of string | layer names in order (default 5 OpenStage layers) |
| `shots` | array of object | one entry per shot in document order: `{ "id": 1-based integer, "name": string, "kind": string, "layer": 1-based integer \| null, "uniqueId": string, "media": string \| null, "mediaType": string \| null, "assetAttrs": object, "shotAttrs": object }` — `id` is the shot ID used by `switch`, playlists and `preview`/`live`; `media` is the asset `url` resolved by `Document::shot_media_path` (`null` when the shot has no media file and renders a generated slate) |
| `preview` | array of integer \| null | per-layer preview shot IDs, 1-based, `null` if empty |
| `live` | array of integer \| null | per-layer live shot IDs, 1-based, `null` if empty |
| `autoLive` | boolean | document AutoLive flag |
| `transitionSpeed` | string | `slowest` \| `slow` \| `normal` \| `fast` \| `fastest` |
| `transitionSpeeds` | array of object | `{ "speed": string, "durationMs": integer }` for all five speed tokens, in that order, from `transition::SPEED_DURATIONS_MS` (`2000, 1200, 800, 400, 150`) |
| `activeTransition` | integer | active transition index (`1` or `2`) |
| `audioMutedToSpeaker` | boolean | audio-muted-to-speaker flag |
| `transitionSlots` | array of object | `{ "index": 1\|2, "name": "Transition N", "active": boolean }` — the two persisted transition slots (`activeTransition` is the active one) |
| `playlists` | array of object | `{ "index": 1-based integer, "name": string, "shotIds": [1-based shot IDs], "count": integer }` — defaults are `Playlist 1` and `Playlist 2`, both empty |
| `visibleLayers` | array of boolean | per-layer visibility flags from the document runtime state |
| `playback` | object | runtime playback/transport state: `{ "mode": "stopped"\|"playing"\|"paused", "playing": bool, "paused": bool, "loop": bool, "loopShot": bool, "captions": bool, "autoplay": bool, "activeLayer": 0-based int, "step": int, "replaySpeed": string }` |
| `commands` | object | command registry summary: `{ "registered": 679, "lastCommand": string\|null, "lastInvokedMs": uint\|null }` |

Example for a freshly started `openstage serve 8789` (with `playback` and `commands` added at
the end of the object):

```json
{
  "document": { "title": "OpenStage", "assets": 0, "shots": 0, "otherChildren": 0, "rootAttrs": { "version": "4" } },
  "layers": ["Title", "Foreground", "Normal", "Background", "Audio"],
  "shots": [],
  "preview": [null, null, null, null, null],
  "live": [null, null, null, null, null],
  "autoLive": false,
  "transitionSpeed": "normal",
  "transitionSpeeds": [
    { "speed": "slowest", "durationMs": 2000 },
    { "speed": "slow", "durationMs": 1200 },
    { "speed": "normal", "durationMs": 800 },
    { "speed": "fast", "durationMs": 400 },
    { "speed": "fastest", "durationMs": 150 }
  ],
  "activeTransition": 1,
  "transitionSlots": [
    { "index": 1, "name": "Transition 1", "active": true },
    { "index": 2, "name": "Transition 2", "active": false }
  ],
  "audioMutedToSpeaker": false,
  "playlists": [
    { "index": 1, "name": "Playlist 1", "shotIds": [], "count": 0 },
    { "index": 2, "name": "Playlist 2", "shotIds": [], "count": 0 }
  ],
  "visibleLayers": [true, true, true, true, true]
}
```

`open` (below) replaces the document; `shots` and `document.title` then describe the loaded file
(title = `.wcst` file stem).

## Specimen-shaped stats endpoints

These two routes keep the recovered original route names and JSON shapes. All metric **values**
are OpenStage-owned and clearly not vendor counters: a small ring buffer (512 samples) is
sampled on every served HTTP request. `cpu` is a request-workload proxy (requests in the last
1 second, capped at 100, units `%`); `memory` is a state-footprint gauge (serialized document +
outputs + settings bytes divided by 1 GiB, units `GB`, **not** OS RSS). Output stats are derived
from these counters/state where available (`document_fps` = canvas fps while an output is
active, `output_bps` = footprint bytes × 8 while active, `packets_sent` = request count,
`bytes_sent` = footprint bytes, `duration` = uptime ms); encoder-only counters that OpenStage
does not have are `0`.

### `GET /api/v1/stats/legend.json`

Query: optional `args=<URL-encoded JSON object>`; only the `doc_id` member is read (default 0,
ignored by the single-document server; non-object/invalid JSON returns `400`). Response `200`:

```json
{
  "system": ["cpu", "memory"],
  "outputs": [
    { "id": "1", "stats": ["o1_document_fps", "o1_output_bps", "...20 entries total..."] },
    { "id": "iso", "stats": ["oiso_document_fps", "oiso_output_bps", "oiso_videoQueueSeconds", "oiso_audioQueueSeconds"] }
  ],
  "names": {
    "cpu": "CPU usage",
    "memory": "Memory usage",
    "1": "rtmp://studio/primary",
    "o1_document_fps": "FPS"
  }
}
```

- `outputs` has one live entry per configured destination (id `"1"`, `"2"`, ... in destination
  order, 20 stats each) and an `"iso"` entry while ISO record is on (4 stats). With no
  configured outputs it is `[]` and `names` holds only the system entries.
- Stat ids are `o{output_id}_{statName}` using the recovered stat names; `names` maps every
  output id and stat id to a display label.

### `GET /api/v1/stats.json?args=<URL-encoded JSON object>`

`args` members and defaults (recovered):

| Member | Default | Validation / semantics |
|---|---|---|
| `requested_stats_ids` | `[]` | array of stat id strings; duplicates and empty strings ignored; unknown/not-present ids are skipped |
| `time_utc_sec` | `0` | Unix seconds; `0` = window ending at the current time, otherwise window ending at this timestamp |
| `duration_sec` | `60` | integer `1..=86400`; otherwise `400` |
| `resample` | `4294967295` | clamped to `duration_sec`; `0` → `400`; point count = `duration_sec / (duration_sec / min(resample, duration_sec))` |
| `doc_id` | `0` | integer document selector (single-document server) |

Response `200` is a JSON **array** of curve objects (empty array when no requested id is
available):

```json
[
  {
    "id": "cpu",
    "time_span_usec": [1700000000000000, 1700000060000000, 1000000],
    "points": [[1700000000000000, 0.0], [1700000001000000, 1.0]],
    "units": "%",
    "range_max": 100
  }
]
```

- `time_span_usec` is `[start_usec, end_usec, 1000000]`; the third element is the recovered
  constant.
- `points` has the effective point count; `t = start_usec + span_usec * i / count` (integer
  microseconds) and the value is the bucket average of the ring samples falling in that bucket.
  Empty buckets carry the previous value forward (0 before the first sample).
- `units`/`range_max` follow the recovered stat tables (`cpu` `%` / seed 100, `memory` `GB`,
  `document_fps` `fps` / seed 60, etc.); `range_max` is at least `max(int(max_value + 1), seed, 1)`.
- Invalid `args` JSON or out-of-range `duration_sec`/`resample` returns `400`
  `{"error": "..."}`. Without `args`, `/api/v1/stats.json` returns the object document above.

## `GET /api/v1/commands`

Returns the preloaded command registry contents:

```json
{ "count": 679, "names": ["cmd_about_box", "..."], "lastCommand": null, "lastInvokedMs": null }
```

`names` are the 679 `cmd_*` identifiers from the evidence Appendix A inventory (sorted, in
`src/commands_list.rs`). Every identifier is registered; mapped core commands
(`cmd_switch_go` → document Go on the active/preview layer, `cmd_toggle_autolive` /
`cmd_autolive_toggle`, `cmd_main_go_<speed>` transition speed, pattern `cmd_go_*_layer` /
`cmd_open_*_layer`, transport play/pause/step, `cmd_playlist_loop`, `cmd_playlist_loop_shot_`,
`cmd_live_captions_help`, replay speeds, master mute, broadcast/record/ISO toggles) mutate real
document/playback/output state; all other registered commands are accepted no-ops that still
update `lastCommand`/`lastInvokedMs`. URI dispatch (`openstage://<command>` and
`compat-scheme://<command>`) goes through the same preloaded registry; licence URI schemes are not
handled (`license-scheme://` and `legacy-license-scheme://` are unknown).

## Web GUI routes (GET)

The Web GUI is a handwritten, dependency-free dark console compiled into the binary with
`include_str!` from `ui/` (`src/ui.rs`). Branding, the inline SVG logo and every visual asset are
OpenStage-owned; the assets contain no vendor names and make no external network requests (no
CDNs, web fonts or third-party scripts). The page polls the state routes every 1.5 s and sends
changes only through the action endpoints.

| Method & path | Content-Type | Body |
|---|---|---|
| `GET /` or `GET /index.html` | `text/html; charset=utf-8` | `ui/index.html` with `{{VERSION}}` replaced by the crate version |
| `GET /ui/app.js` | `text/javascript; charset=utf-8` | `ui/app.js` |
| `GET /ui/style.css` | `text/css; charset=utf-8` | `ui/style.css` |
| `GET /api/v1/media?path=<file>` or `?shot=<id>` | by extension | local media bytes (`200`/`206`, see below) |
| `GET /api/v1/settings` | `application/json` | live settings document (see [Settings API](#settings-api)) |

The layout follows the main-window structure (11-menu bar · Live/Preview workspace with
a 6-tab Inspector · Shot Bin / Layers · status bar · two-pane Output Settings dialog) using
only OpenStage-owned visuals, CSS, icons and copy — no vendor assets, fonts, stylesheets or
localization files are embedded. Structural names below are compatibility identifiers.

- **Top menu bar (11 menus)** — `File`, `Edit`, `the original product`, `Media`, `Output`, `Layout`,
  `Replay+ISO`, `Social`, `Window`, `Help`, `Debug`. Every item is wired to a real endpoint or
  client-side view; there are no disabled `planned` entries.
  - `File > Open…` focuses the `.wcst` path input; `File > Save` posts `save` (also `Ctrl+S`).
  - `Edit` selects the previous/next layer and moves the selection to a layer;
    `Layout > Go to layer` does the same. `Layout > Full Screen` uses the Fullscreen API.
  - `the original product > Go`, transition slots 1/2 (`transition-slot`), `Transition Speed` (five speeds,
    `transition-speed`) and `AutoLive` (`auto-live`) drive the document state.
  - `Media > Previous/Play/Pause/Next` drive the preview media element (same as the transport).
  - `Output` opens Output Settings, starts/stops broadcast, toggles recording, opens
    `Show Recordings…`, creates a snapshot or sets the canvas default size (partial `settings`
    update of `canvas.width/height`).
  - `Replay+ISO > Toggle ISO Record` posts `iso-toggle`; `Social > Copy Output Status` copies the
    current output/document summary JSON to the clipboard.
  - `Window`/`Help` open About, Preferences and the Keyboard Shortcuts page; `Debug` opens the
    Preferences › Debug log, refreshes state, copies diagnostics JSON and clears the event log.
- **Upper band** — Live/Preview workspace and Inspector:
  - *Status row*: `Stream` / `Record` / `ISO` chips fed by `/api/v1/state/outputs`, display-state
    tabs (`Live + Preview`, `Preview Only`, `Live Only`) and the **Highlight border** toggle
    (green Preview border / red Program border, persisted in `localStorage` and mirrored to
    `settings.private.highlight_borders`).
  - *Monitors*: Preview shows the selected/queued shot; Program shows the live shot (selected
    layer's live shot first, otherwise the first live layer). When the shot's `media` path is an
    image/video it is rendered as `<img>`/`<video>` through `/api/v1/media` (video is muted on
    Program and metered through a zero-gain WebAudio node); audio-only media shows the slate with
    a hidden `<audio>` element used by the transport; otherwise (or when a media file fails to
    load) an OpenStage-generated inline SVG slate shows the shot name, kind and shot ID. Program
    lists multi-layer live rows as compact selectable chips.
  - *Transport*: previous / play / pause / next buttons, elapsed/total timecode and a clickable
    seek track wired to the preview media element; previous/next step through the active
    playlist (or all document shots on the Main tab) and select the shot for preview.
  - *Audio strips*: Preview and Master meters are driven by a real `AnalyserNode`
    (`getByteTimeDomainData` RMS) attached to the preview/program media elements; when nothing is
    playing they render the measured zero level (no fake animation).
  - *Transition bar*: two persisted transition slots (`activeTransition` from `stats.json`,
    selected with `transition-slot`), the 5-step speed selector, the animated progress bar driven
    by `stats.transitionSpeeds` / `durationMs`, the AutoLive switch and the **Go** button.
  - *Inspector (6 tabs)*: `Shot`, `Video`, `Audio`, `Chroma`, `Motion`, `Misc`. All tabs render
    live data for the inspected shot: base fields + media path + unique ID (Shot); media kind,
    canvas default and asset attributes matching video keys (Video); governor audio delay/drift,
    max step, muted-to-speaker and audio attributes (Audio); chroma/key attributes or the asset's
    record (Chroma); transition speed, active slot, AutoLive and motion attributes (Motion); raw
    shot node attributes, asset attributes and a JSON dump (Misc).
- **Lower band — Shot Bin / Layers** — tabs `Main Shot List` plus one tab per playlist from
  `stats.playlists` (with shot counts). The Main tab lists the master layers with live/preview
  names, per-layer shot chips (media dot when the shot has a media path) and a Go button per
  layer. Playlist tabs are a functional editor: `Add selected shot` appends the selected/preview
  shot, picker chips add any document shot, chips select a shot or remove it (`×`), `Clear
  playlist` empties the list (with a confirm dialog unless `private.confirm_clear_playlist` is
  off), and a five-slot strip shows the next shots in order. Counts show total, unique and
  currently live shots.
- **Status bar** — document title, AutoLive, transition speed, compact latency summary
  (`target` / `drift`), connection status and version.
- **Output Settings dialog (two-pane)** — destination list/detail (`add-destination`,
  `start-broadcast`, `stop-broadcast`), record-to-disk toggle + timer (`toggle-record`), ISO
  toggle (`iso-toggle`), Snapshot (`snapshot`) and Stop broadcast. The record detail names the
  active path or the default location; snapshot detail lists the most recent written files.
- **Show Recordings dialog** — real recording history from `outputs.recordings` (path, start,
  stop, duration, active flag), marker manifests from `outputs.recordingMarkers`, and the
  written snapshot files with an `Open PNG` link through `/api/v1/media`.
- **Preferences dialog (9 functional pages, OSS: no licensing page)** — `General` (edit
  `fixed_latency_ms`, `snapshots_dir`, `auto_live_on_by_default`), `Canvas`
  (`canvas.width/height/fps` + presets), `Shot Display` (`shot_display` flags that change shot
  numbers, layer number badges and compact Shot Bin spacing), `Update` (version, "not
  configured" update source, `Check for updates` button which re-reads `/api/v1/settings` and
  performs no network request), `Shortcuts` (the active keyboard shortcut table), `Controllers`
  (built-in keyboard controller mapping; MIDI/PTZ/USB listed as not connected), `Advanced`
  (diagnostics JSON with refresh/copy), `Debug` (feed/poll counters, media and audio state,
  bounded event log) and `Private` (local flags `remember_selection`, `highlight_borders`,
  `confirm_clear_playlist`).
- **About dialog** — version, server address, session, document summary and feed state.
- **Footer** — collapsible raw JSON viewer of `stats`, `latency`, `streaming`, `speedtest`,
  `outputs` and `settings`.

Active keyboard shortcuts (ignored while typing in a form field or when a dialog is open):
`G` Go, `1`/`2` transition slot, `Space` play/pause preview media, `R` toggle record, `S`
snapshot, `I` ISO toggle, `F` full screen, `Ctrl+S` save, `Alt+↑`/`Alt+↓` previous/next layer,
`?` open the Shortcuts page, `Esc` close menu/dialog.

The action endpoints mutate server state and the server is loopback-only; it sends no CORS
headers, so browsers block cross-origin JSON `POST`s (preflight is not answered). Any other local
process that can reach the loopback port can call the endpoints, as with the state routes.
`GET /api/v1/media` also reads local files by path (limited by extension to image / video / audio
types), so the loopback port should be treated as local-only just like the rest of the API.

## Action endpoints (POST)

All action endpoints share the prefix `/api/v1/actions/`, expect a JSON object body, and return
`200` with a JSON object containing `"ok": true`, `"action"` and the resulting state
(`stats` = `/api/v1/stats.json` document, `outputs` = `/api/v1/state/outputs` document). On
failure they return a `4xx`/`5xx` status with `{"error": "..."}` and leave state unchanged
(`500` is only used for filesystem write failures such as an unwritable snapshots directory or
recording marker path). Endpoints: `open`, `save`, `switch`, `auto-live`, `transition-speed`,
`transition-slot`, `output`, `settings`, `playlist-add-shot`, `playlist-remove-shot`,
`playlist-clear`, `command`.

### `POST /api/v1/actions/command`

Body: `{"name": "<cmd_* identifier>"}`. Dispatches the name through the preloaded command
registry exactly like `openstage://<name>` / `compat-scheme://<name>`. Success returns `200`:

```json
{ "executed": true, "registered": true, "command": "cmd_switch_go", "lastInvokedMs": 123 }
```

Unknown names return `404` with `{"error": "unknown command '<name>'", "executed": false,
"registered": false, "command": "<name>"}`. Missing/empty/non-string `name` returns `400`.
The registered commands and their mapped state effects are listed under
[`GET /api/v1/commands`](#get-apiv1commands).

### `POST /api/v1/actions/open`

Body: `{"path": "<file.wcst>"}` — read the `.wcst` file on the server machine, parse it with
`Document::from_wcst_str` and **replace** the current document. The new document title is the
file stem; if `settings.auto_live_on_by_default` is `true`, AutoLive is enabled on the loaded
document. Outputs state is preserved. Errors: `400` for a missing/empty `path` or invalid
`.wcst`; `404` when the file cannot be read. On any error the previously loaded document stays
active.

Response: `{"ok": true, "action": "open", "path": "...", "title": "<file stem>", "stats": {...}, "outputs": {...}}`.

### `POST /api/v1/actions/switch`

Body: `{"layer": <layer name | 1-based layer index>, "shot": <1-based shot ID>}` plus optional
`"autoLive": true` (mirrors `openstage switch ... --auto-live`). `layer` is resolved like the
CLI: a positive integer (or numeric string) is a 1-based layer index, anything else is a layer
name matched case-insensitively. `shot` is the 1-based shot ID from `stats.json`'s `shots[].id`.
The handler calls `set_active_shot(layer, shot - 1)` then `go(layer)`, so the selected shot
becomes both preview and live on that layer; with AutoLive already on, the selection also goes
live directly. Errors: `400` bad field types or shot out of range; `404` unknown layer.

Response adds `"layer"` (name), `"layerIndex"` (1-based), `"shot"`, `"preview"` and `"live"`
(1-based IDs or `null`), `"autoLive"`, `"transitionSpeed"`, `"durationMs"` (current speed's
duration for UI animation), `"stats"` and `"outputs"`.

### `POST /api/v1/actions/auto-live`

Body: `{"on": <boolean>}` — sets the document AutoLive flag (`set_auto_live`); turning it on
pushes every current preview selection live. Response: `{ "ok": true, "action": "auto-live",
"on": bool, "stats": {...}, "outputs": {...} }`.

### `POST /api/v1/actions/transition-speed`

Body: `{"speed": "<token>"}` with token `slowest` | `slow` | `normal` | `fast` | `fastest` —
sets `Document::transition_speed`. Response: `{ "ok": true, "action": "transition-speed",
"speed": "fast", "durationMs": 400, "stats": {...}, "outputs": {...} }`. Any other token returns
`400`.

### `POST /api/v1/actions/output`

Body: `{"action": "<name>", ...}` where `action` is one of the `OutputState` operations below.
`.outputs` in the response is always the full `/api/v1/state/outputs` object.

| `action` | Extra fields | Effect / response fields |
|---|---|---|
| `add-destination` | `"destination": string` or `"target"` + optional `"stream_key"` + `"protocol"`; optional metadata fields below | Registers a destination with default or supplied metadata. `200` adds `"destination"` and `"destinationEntry"`; `400` when missing/empty/invalid, `409` when already registered |
| `update-destination` | `"destination": string` (required) plus one or more metadata fields (`name`, `encoding_preset`, `audio_track`, `audio_track_map`, `bitrate_kbps`, `location`, `stream_delay_ms`, `captions_cea608`, `add_to_multistream`) | Updates metadata on an existing destination. `200` returns `"destinationEntry"`; `400` for invalid values or no metadata fields, `404` for an unknown destination |
| `remove-destination` | `"destination": string` (required) | Removes the destination and its metadata entry; removing the active broadcast destination stops the broadcast. `200` adds `"removed": true` and `"destination"`; `404` for an unknown destination |
| `start-broadcast` | `"destination": string` (required) | `OutputState::start_broadcast`; destination must have been added first, otherwise `409`. Single-active rule: replaces the active destination. Adds `"destination"`; `outputs.broadcast` is `true` |
| `stop-broadcast` | — | `OutputState::stop_broadcast`; broadcast stops and `activeDestination` becomes `null`; recording is untouched |
| `toggle-record` | `"time_ms": u64` (optional) | `OutputState::toggle_record(time_ms)`. When `time_ms` is omitted the server clock in ms since server-state creation is used (same clock as `qpcTimestamp / 1e6`). Adds `"recordToDisk"` (new value), `"timeMs"` and `"marker"`. When a run starts while `recording_path` is set, a JSON marker manifest is written (`<path>.openstage.json` for a file-style path or `<path>/recording_NNN.openstage.json` for a directory-style path), listed in `outputs.recordingMarkers`; no media is encoded. `outputs.activeRecording` is `{ "path", "startedMs" }` while recording and `outputs.recordings` keeps the full history |
| `iso-toggle` | — | `OutputState::toggle_iso`; adds `"isoRecord"` (new value) |
| `snapshot` | `"name": string` (optional) | Renders a generated PNG slate (gradient, accent bars seeded from document/name/time, title, timecode and live shot names) into `settings.snapshots_dir`; default name `snapshot_<n>`, `.png` appended unless already present. Adds `"snapshot"` (full written path, also appended to `outputs.snapshots`), `"file"` (file name), `"dir"`, `"bytes"`, `"width"`, `"height"`. `409`/`400` name validation errors; `500` when the file cannot be written (nothing is recorded in `outputs.snapshots`). |

Example:

```json
POST /api/v1/actions/output
{"action": "toggle-record", "time_ms": 1000}

200 OK
{
  "ok": true,
  "action": "toggle-record",
  "recordToDisk": true,
  "timeMs": 1000,
  "outputs": {
    "broadcast": true,
    "recordToDisk": true,
    "archive": false,
    "isoRecord": false,
    "recordingPath": null,
    "activeDestination": "rtmp://studio/primary",
    "destinations": ["rtmp://studio/primary"],
    "activeRecording": { "path": null, "startedMs": 1000 },
    "recordingCount": 1,
    "snapshots": []
  }
}
```

Unknown `output` actions return `400`. Broadcast and record-to-disk remain independent toggles.

### `POST /api/v1/actions/save`

Body: `{}` or `{"path": "<file.wcst>"}`. Serialises the open document with
`Document::to_wcst_string()` and writes it to the loaded path (the path remembered from the last
`open`/`save`) or to the explicit `path`, which then becomes the loaded path (parent directories
are created). Response: `{"ok": true, "action": "save", "path": "...", "bytes": n, "stats": {...},
"outputs": {...}}`. Errors: `400` empty/non-string `path`; `409` when no path is known;
`500` write failure.

### `POST /api/v1/actions/transition-slot`

Body: `{"index": 1|2}` — sets `Document::active_transition_index`. Response:
`{"ok": true, "action": "transition-slot", "index": 2, "activeTransition": 2, "stats": {...},
"outputs": {...}}`; `stats.activeTransition` and `stats.transitionSlots` reflect the selection.
Any other value returns `400`.

### `POST /api/v1/actions/settings`

Partial settings update. Body: any non-empty subset of `fixed_latency_ms` (finite number ≥ 0),
`snapshots_dir` (non-empty string), `auto_live_on_by_default` (bool),
`canvas` (`width`/`height` 16–7680, `fps` 1–120),
`shot_display` (`show_shot_numbers`, `show_layer_badges`, `compact_cards`), `private`
(`remember_selection`, `highlight_borders`, `confirm_clear_playlist`). Unknown or read-only
members (`http_port`) and wrong-typed/out-of-range values reject the whole patch with `400` and
leave the settings unchanged. On success the changes apply live (the latency governor target and
`open` AutoLive behaviour update immediately) and, when a settings file path is configured
(`OPENSTAGE_SETTINGS_PATH`), the file is rewritten. Response: `{"ok": true, "action": "settings",
"applied": ["fixed_latency_ms", ...], "settings": {full settings object}, "outputs": {...}}`.

### `POST /api/v1/actions/playlist-add-shot` / `playlist-remove-shot` / `playlist-clear`

- `playlist-add-shot` body `{"playlist": <1-based index | name>, "shot": <1-based shot id>}` —
  appends the shot id to the playlist (duplicates allowed; `shot` must be an existing shot of the
  open document). `400` bad/missing fields or out-of-range shot; `404` unknown playlist.
- `playlist-remove-shot` — same body; removes the first occurrence; `404` when the shot is not in
  the playlist.
- `playlist-clear` body `{"playlist": ...}` — empties the playlist.

Each response is `{"ok": true, "action": "...", "playlist": {"index", "name", "shotIds",
"count"}, "playlists": [...all playlists...], "stats": {...}, "outputs": {...}}`.
`open` resets both playlists to empty `Playlist 1` / `Playlist 2`.

## Media endpoint (`GET /api/v1/media`)

Serves local image / video / audio files referenced by shots, with byte-range support.

- `GET /api/v1/media?path=<url-encoded absolute or relative file path>` — serve that file.
- `GET /api/v1/media?shot=<1-based shot id>` — resolve the shot's asset `url` through
  `Document::shot_media_path` and serve it (`404` when the shot has no media path).

The content type is chosen by file extension: `png`, `jpg`/`jpeg`, `gif`, `webp`, `bmp`, `svg`,
`avif`, `ico` (images); `mp4`/`m4v`, `webm`, `ogv`, `mov`, `mkv`, `ts` (video); `mp3`, `wav`,
`ogg`/`oga`, `m4a`/`aac`, `flac` (audio). Other extensions, missing files, unreadable files and
shots without a media path return `404` JSON. Missing/empty parameters return `400`.

Responses carry `Accept-Ranges: bytes`. Without a `Range` header the full body is returned as
`200`. A single `Range: bytes=<start>-<end> | <start>- | -<suffix>` header returns `206 Partial
Content` with `Content-Range: bytes <start>-<end>/<total>` and a sliced body; malformed or
unsatisfiable ranges (including any range on an empty file) return `416` with
`Content-Range: bytes */<total>`. Non-`bytes` range units are ignored (`200` full body).

## Settings API

`GET /api/v1/settings` returns the live settings document for the running server. Top-level
members are the same as the settings file, plus read-only information used by the Preferences
pages: `version` (crate version), `update_source` (`null` — no update source is configured and
OpenStage performs no background network requests), `settings_file` (path when settings updates
are persisted, otherwise `null`), `latency` (`{targetLatencyMs, audioDelayMs, maxStepMs,
videoLeadsAudioMs}` from the live governor) and `documentPath` (loaded `.wcst` path or `null`).
There are no product-licensing members (`license`, `edition`, `hide_unlicensed_features`) in
the OSS schema. `POST` on this route returns `405` with `Allow: GET`; updates go through
`POST /api/v1/actions/settings`.

## Settings file

Location: `%APPDATA%\OpenStage\settings.json`, or the path in `OPENSTAGE_SETTINGS_PATH` when
that variable is set. Parent directories are created on save. The file is a JSON object;
missing or `null` members take their defaults, unknown members are ignored, and wrong-typed
or out-of-range members are rejected as an error (a missing file gives defaults; never panics).

| Member | Type | Default | Meaning |
|---|---|---|---|
| `fixed_latency_ms` | number ≥ 0 | `100.0` | target latency fed to the latency governor |
| `snapshots_dir` | non-empty string | `"snapshots"` | directory for still snapshots |
| `auto_live_on_by_default` | boolean | `false` | enable AutoLive when a document is opened (applied by `openstage serve`'s `open` action) |
| `http_port` | integer 0–65535 \| null | `null` | optional default port for `openstage serve` (read-only at runtime) |
| `canvas` | object | `{"width":1280,"height":720,"fps":30}` | default canvas geometry (snapshot slate aspect, GUI canvas prefs); width/height 16–7680, fps 1–120 |
| `shot_display` | object | `{"show_shot_numbers":true,"show_layer_badges":true,"compact_cards":false}` | Shot Bin display defaults applied by the Web GUI |
| `private` | object | `{"remember_selection":false,"highlight_borders":false,"confirm_clear_playlist":true}` | local-only GUI flags |

```json
{
  "fixed_latency_ms": 100.0,
  "snapshots_dir": "snapshots",
  "auto_live_on_by_default": false,
  "http_port": null,
  "canvas": { "width": 1280, "height": 720, "fps": 30 },
  "shot_display": { "show_shot_numbers": true, "show_layer_badges": true, "compact_cards": false },
  "private": { "remember_selection": false, "highlight_borders": false, "confirm_clear_playlist": true }
}
```

Settings updates from `POST /api/v1/actions/settings` are applied live in memory. When the
`OPENSTAGE_SETTINGS_PATH` environment variable names a file, the server also rewrites that file
on every successful update; otherwise the settings file on disk is only read at startup.

## `GET /api/v1/state/outputs` (added 2026-12-19)

OpenStage-owned member set for the outputs/recording state model (`OutputState`):

```json
{
  "broadcast": false,
  "recordToDisk": false,
  "archive": false,
  "isoRecord": false,
  "recordingPath": null,
  "activeDestination": null,
  "destinations": [],
  "activeRecording": null,
  "recordingCount": 0,
  "recordings": [],
  "recordingMarkers": [],
  "snapshots": []
}
```

`activeRecording` is `{ "path": string|null, "startedMs": uint }` while a record run is open.
`recordings` lists every run as `{ "path", "startedMs", "stoppedMs", "active", "durationMs" }`;
`recordingMarkers` lists the sidecar marker files written when a run started with a configured
`recording_path`; `snapshots` lists the real paths of PNG snapshot files written to
`settings.snapshots_dir` (not just file names).
`broadcast` and `recordToDisk` are independent; at most one destination is active at a time.

## Real audio analysis -> meters + latency governor (2026-12-19)

`POST /api/v1/audio/analyze` (alias `POST /api/v1/actions/audio-analyze`) and
`GET /api/v1/audio/analysis` (last report). Request body:

```json
{
  "path": "C:/media/voice.wav",
  "block_ms": 10,
  "start_ns": 0,
  "min_db": -60,
  "max_db": 0,
  "include_timeline": false,
  "feed_av_sync": true,
  "fixed_latency_seconds": 0.0,
  "maximum_latency_seconds": 1.0,
  "max_delay_us": 0,
  "video_timestamp_ms": null,
  "channels": 2,
  "sample_rate": 48000
}
```

- `.wav` files are parsed natively in pure Rust (PCM 8/16/24/32-bit and IEEE float
  32/64-bit, any channel count/sample rate). Other media are decoded to `s16le` with
  `ffmpeg` (`FFMPEG_BIN` overrides the binary); a missing binary or decode failure returns
  `400` with a descriptive error (`ffmpeg is not available ...` / `ffmpeg decode failed: ...`).
- Each channel runs one real `AudioMeter` over the per-block peak amplitude, timestamped
  from the sample clock (`start_ns + block_start * 1e9 / sample_rate`). The analyzed
  ballistics replace the server meter channels exposed by `GET /api/v1/audio/meters`.
- With `feed_av_sync` (default `true`): the real per-block timestamp deltas (block
  duration in microseconds) are pushed into the latency governor queue window, the
  applied latency is resolved from the latency configuration (default target
  `66,666 us` when the fixed target is 0), `audio_running` is set, and one
  `check_and_adjust` step commits or tolerates the residual computed from the actual
  queue average. `video_timestamp_ms` (optional) sets the video/audio timestamp
  averages from the given video timestamp and the measured audio duration; without it
  the residual path runs with `delta_us = 0`.
- Response: `{ "ok": true, "analysis": { format, sample_rate, channels, frames,
  duration_secs, duration_ms, block_ms, block_frames, blocks, start_ns, end_ns,
  queue_samples, queued_avg_us, meters: [{ channel, blocks, max_linear, rms_linear,
  max_clamped_db, last_amplitude, clamped_db, smoothed, peak, peak_db, format_db,
  anchor_ts_ns, peak_ts_ns, dirty_min, dirty_max, timeline?, timeline_truncated? }] },
  "avSync": { fed, result, total_us, residual_us, queued_avg_us, queue_sample_count,
  queue_window_blocks, applied_latency_us, max_delay_us, extra_audio_delay_us,
  video_leads_us, adjustments, delta_us, events, state }, "meters": {...} }`.

## Stinger / transition timing (2026-12-19)

`POST /api/v1/stinger/render` accepts `clip_a`, `clip_b`, `out`, `offset_secs`
(default 1.0; where the stinger begins on the main timeline), optional `stinger_movie`,
`useAudio` (alias `use_audio`), `inOffsetTime` (alias `in_offset_secs`), `outOffsetTime`
(alias `out_offset_secs`) and `stinger_movie_duration_secs` (otherwise probed with
`ffprobe`; still images have none).

- `inOffsetTime` (movie seconds, default `0.0`) is when clip B appears; the A -> B swap
  happens at `offset_secs + inOffsetTime` (`swap_time_secs`).
- `outOffsetTime` (movie seconds, defaults to the movie duration) ends the stinger
  window and the swap window at `offset_secs + outOffsetTime` (`end_time_secs`).
- Validation: negative offsets, `outOffsetTime <= inOffsetTime`, `inOffsetTime` at or
  past the movie duration, or `outOffsetTime` past the movie duration return `400`.
- A stinger movie longer than 5 s is a non-blocking warning: `warnings` contains
  `... may not be suitable` and the render still succeeds.
- `useAudio: true` mixes the stinger movie's own audio stream (when present) over the
  A/B audio crossfade aligned with the swap window; `false` renders video only.
- Without `stinger_movie` the legacy crossfade path (`offset_secs`, `duration_secs`)
  is used and the response keeps `{ ok, out, size_bytes, offset_secs, duration_secs,
  use_audio, timing, warnings }`.

## Transition bank in `.wcst` documents (2026-12-19)

`Document` stores the transition bank on the `<document>` attributes
`transition_0_unique_id`, `transition_1_unique_id`, `transition_2_unique_id` (default
`"-- SMOOTH --"` each) and `transition_selected` (default slot `1`; omitted from the
saved XML when it equals the default). `POST /api/v1/transition-bank` updates the bank
and the open document; `POST /api/v1/actions/save` writes the fields; opening a `.wcst`
via `POST /api/v1/actions/open` restores the bank exposed by `GET /api/v1/transition-bank`.

## Program compositor wired to output actions (2026-12-19)

`POST /api/v1/actions/output` additions:

- `{"action":"configure-program", "inputs":[{"path":"...","x":0,"y":0,"width":640,"height":360}], "width":1280, "height":720, "fps":25, "duration_secs":1.0, "out":"C:/out/preview.mp4"}`
  stores the compositor configuration (up to 8 layers). `GET /api/v1/program` returns
  `{ config, lastRender, renderCount }`.
- `start-broadcast` and starting `toggle-record` invoke the ffmpeg program compositor
  when inputs are configured (stored or supplied in the request body) and attach
  `programRender` (`{ ok, out, size_bytes, width, height, duration_secs, fps, layers,
  triggeredBy, status }`) to the 200 response. Without an explicit `out`, broadcast
  renders to `<temp>/openstage_program_renders/broadcast_NNN.program.mp4`; recording
  derives `<recording_path>.program.mp4` (or `recording_NNN.program.mp4` in a
  directory-style path). A render failure returns `400` with `error` and
  `programRender: { ok: false, error }` and leaves the output state unchanged.
- Stopping broadcast/recording does not render.

## Multistream HTTP(S) transport and persistence (2026-12-19)

`POST /api/v1/multistream` actions: `set_base_url` (`base_url`; bare `host:port`
values receive the `http://` scheme; `http://` and `https://` are supported, other
schemes, missing hosts, userinfo and whitespace are rejected), `create_session`,
`add_destination`, `start`, `stop`, `check`, `fail`, `delete`, `set_limits`.

- With no base URL the controller stays offline (local state machine, response
  `transport: "offline"`).
- With a base URL the outbound HTTP(S) client (`src/outbound.rs`, `ureq` + `rustls`)
  sends `PUT /session/{id}`, `POST /session/{id}/destination`, `POST /session/{id}/start`,
  `POST /session/{id}/stop` and `DELETE /session/{id}`. `http://` works as before;
  `https://` performs real TLS certificate-chain and hostname verification against the
  Mozilla public roots (compiled-in `webpki-roots`). For local/lab endpoints signed by a
  private CA, set `OCSTAGE_TLS_CA_FILE` to a PEM file containing the CA certificate(s);
  those are trusted **in addition** to the public roots. The variable is read per request;
  an unreadable file, invalid PEM, or a file without a certificate is reported as
  `multistream transport: TLS CA file ...` without connecting.
- TLS failures are returned as clear errors prefixed `multistream transport:`, e.g.
  `TLS certificate verification failed for 'host': unknown certificate issuer (...)`
  or `TLS certificate verification failed: hostname mismatch (certificate is not valid
  for 'host')`. Redirects are not followed; non-2xx or connection/TLS errors return
  `502` with `error` starting `multistream transport:` and leave the local state machine
  unchanged. Request timeout is 5 seconds total; response bodies are capped at 10 MiB;
  chunked response bodies are decoded by the client. Exchanges are listed in
  `state.transportLog`.
- State JSON includes `baseUrl`, `transport` (`http` for both HTTP and HTTPS |
  `offline`) and `transportLog`.
- When a settings path is configured (or `OPENSTAGE_MULTISTREAM_PATH` is set),
  controller state is persisted as `multistream.json` next to the settings file and
  reloaded by a fresh server state.

## Outbound HTTPS/TLS and webhooks (2026-12-19)

### TLS trust configuration

All outbound HTTP(S) requests (multistream controller transport and webhook delivery)
share `src/outbound.rs`:

- `https://` uses `rustls` with real X.509 chain and hostname verification (ring crypto
  provider). The default trust store is the Mozilla public root set (`webpki-roots`).
- `OCSTAGE_TLS_CA_FILE=<path>` names a PEM file with one or more extra CA certificates
  that are trusted in addition to the public roots. Intended for local or lab endpoints
  signed by a private CA; invalid/unreadable files are explicit errors.
- Redirects are never followed, no proxy is used, and URL userinfo
  (`https://user:pass@host`) is rejected.
- Supported schemes are `http://` and `https://` only. Other schemes, missing hosts,
  invalid ports and whitespace/control characters are rejected with `invalid URL` /
  `unsupported URL scheme` errors.

### `POST /api/v1/webhooks/test`

Delivers one JSON webhook `POST` to a caller-supplied `http://` or `https://` URL and
returns delivery metadata. The URL is passed directly to the HTTP client and is never
interpolated into a shell command.

Request body (JSON object):

| Field | Required | Description |
| --- | --- | --- |
| `url` | yes | `http://` or `https://` URL. Other schemes, userinfo, whitespace, control characters, fragments and URLs over 2048 bytes are rejected. |
| `event` | no | Event name, default `webhook.test`; 1..=128 characters from `A-Z a-z 0-9 . _ : / -`. Sent as `X-OpenStage-Event` and inside the envelope. |
| `payload` | no | Any JSON value forwarded inside the envelope (`{}` when omitted). Serialized envelope limit: 32 KiB. |

Envelope sent to the endpoint (`POST`, `Content-Type: application/json`,
`Accept: application/json`, `X-OpenStage-Event: <event>`):

```json
{
  "event": "webhook.test",
  "service": "openstage",
  "timestampMs": 1766100000000,
  "payload": {}
}
```

Response:

- `200`: endpoint answered 2xx. Body: `{ "ok": true, "delivered": true, "url": "...",
  "event": "...", "status": 200, "contentType": "...", "responseHeaders": { "<lower-case
  name>": "value" }, "responseBody": "...", "error": null, "durationMs": 12,
  "redirectsFollowed": false }`.
- `502`: redirect (3xx, never followed), non-2xx status, or DNS/TCP/TLS/timeout failure.
  Same JSON shape with `"ok": false, "delivered": false`; `status` is the upstream HTTP
  status when a response was received (otherwise `null`), response headers/body are
  included when available, and `error` describes the failure (including TLS
  trust/hostname errors).
- `400`: invalid JSON, non-object body, missing/non-string `url`, non-string `event`,
  invalid URL/event/oversized payload, or an invalid `OCSTAGE_TLS_CA_FILE`.

Limits: total timeout 10 s, response body retained up to 64 KiB (larger responses fail
the delivery), no redirects, no retries, no persistence (stateless test delivery).
`GET /api/v1/webhooks` returns a capability document (endpoint, fields, limits,
`tlsCaFileEnv`). `GET /api/v1/webhooks/test` returns `405` with `Allow: POST`; `POST
/api/v1/webhooks` returns `405` with `Allow: GET`.

Note: like every OpenStage route, this endpoint is served on the loopback-only local
server and has no additional authentication beyond the existing local API contract. It
performs a server-side request to the URL supplied by the caller, so any process that can
call the local API can make OpenStage contact hosts reachable from the OpenStage process.
It is intended for local automation/testing; no event subscription or retry queue is
implemented.

## Web GUI Studio Tools (2026-12-19)

The embedded Web GUI exposes a Studio Tools dialog (`#open-studio-tools`) with
controls for program compositor configuration/render, stinger render
(`inOffsetTime`/`outOffsetTime`/`useAudio`), multistream session/destination actions
and base URL, real audio analysis, and live meters / A/V sync / transition-bank
displays fed by the polling loop.

## Destination metadata, encoder presets and keying panel (2026-12-19)

### Per-destination metadata

`DestinationEntry` keeps the existing `destination`, `target`, `streamKey`,
`protocol` and `hasStreamKey` fields and adds:

- `name` / `displayName` — custom display name (falls back to the composed destination).
- `encodingPreset`, `encodingPresetName`, `outputFormat`, `presetWidth`,
  `presetHeight`, `presetFps` — snapshot of the selected encoder preset.
- `audioTrack` (`mix`, `none` or `track:1`..`track:8`), `audioTrackMap` (`auto` or
  comma-separated `source:destination` pairs `0..=16`), `bitrateKbps`, `location`,
  `streamDelayMs`, `captionsCea608` (CEA-608/708 checkbox), `addToMultistream`.
- `estimatedMemoryMb` — deterministic estimate: 96 MB pipeline overhead + three RGBA
  frame buffers + frame-rate term + bitrate term (`w*h*12/1 MiB + w*h*12*fps/(1 MiB*30)`).
- Optional live-publisher encode fields: `encodePrefer` (default `"cpu"`; accepts `auto`, or
  comma-separated vendor order `nvidia`/`amd`/`intel`/`microsoft`/`vaapi`/`cpu`),
  `encodeEncoder`, `encodeDevice`, `encodeForceGpu`, `encodeThreads` (1..=256),
  `encodeFilterThreads` (1..=256), `encodeLowPriority`. Accepted on add/update via
  `prefer`, `encoder`, `device`/`gpu`, `force_gpu`, `threads`, `filter_threads`,
  `low_priority` (and `encode_*` aliases); publish requests can override them per request.
- `warnings` — warning/help rows derived from the metadata: missing preset after a
  custom preset is deleted, stream delay >= 1000 ms or > 30000 ms, bitrate > 50000
  kbps, RTMP/RTMPS without a separate stream key, captions enabled, estimated memory
  > 1024 MB, or an unrecognized `custom` protocol.

Both `/api/v1/state/outputs` and action responses expose the records as
`destinationEntries`. Metadata fields are accepted by `add-destination` and
`update-destination`; preset snapshots and default bitrate are filled from the
encoder preset catalog when `encoding_preset` is supplied (an explicit
`bitrate_kbps` overrides the preset default). `update-destination` with only
`encoding_preset` adopts the preset's default bitrate. Removing the active
destination stops the broadcast (single-active rule).

### Encoder preset catalog

`GET /api/v1/encoder-presets` returns the built-in plus custom catalog:

```json
{
  "presets": [{
    "id": "h264-1080p30-6000", "name": "1080p30 6 Mbps (H.264/AAC)",
    "group": "Streaming", "format": "flv", "videoCodec": "h264",
    "width": 1920, "height": 1080, "fps": 30, "bitrateKbps": 6000,
    "audioCodec": "aac", "audioBitrateKbps": 128, "audioSampleRate": 48000,
    "audioChannels": 2, "builtin": true, "notes": "...",
    "resolution": "1920x1080", "estimatedMemoryMb": 161
  }],
  "count": 13, "builtinCount": 13, "customCount": 0,
  "selected": "h264-1080p30-6000", "selectedPreset": { "...": "..." },
  "groups": ["Streaming", "Low latency", "Recording", "Archive", "WebRTC"],
  "formats": ["flv", "ts", "mp4", "mov", "mkv", "webm"],
  "videoCodecs": ["h264", "hevc", "av1", "vp9"],
  "audioCodecs": ["aac", "opus", "mp3", "pcm", "none"]
}
```

The preset array is exposed as `presets` and mirrored as `encoder_presets`.

`POST /api/v1/encoder-presets` actions:

- `{"action": "list"}` — same catalog state with `ok` / `action` / `outputs`.
- `{"action": "select", "id": "<id>"}` — sets the selected preset (`404` unknown,
  `400` missing/empty id).
- `{"action": "save", "id"?: "<custom id>", "name": "...", "group"?, "format"?,
  "video_codec"?, "width"?, "height"?, "fps"?, "bitrate_kbps"?, "audio_codec"?,
  "audio_bitrate_kbps"?, "audio_sample_rate"?, "audio_channels"?, "notes"?,
  "base"?: "<preset id>"}` — creates a custom preset (`custom-<n>` id, optional
  `base` copies another preset's defaults) or updates an existing custom preset by
  `id`. Built-in ids cannot be modified (`400`); values are validated (formats,
  codecs, resolution, fps, bitrates, channels). Saving syncs the snapshot fields of
  destinations using that preset.
- `{"action": "delete", "id": "<custom id>"}` — deletes a custom preset (`409` for a
  built-in preset, `404` unknown). If it was selected, selection falls back to the
  default preset; destinations referencing it are kept and flagged
  `presetMissing` with a catalog warning. Other actions/requests return `400`.

Custom presets and the selected id persist out of the box to `encoder-presets.json`
resolved in this order: `OPENSTAGE_ENCODER_PRESETS_PATH` (when set and non-empty),
next to an explicit settings path, otherwise next to
`settings::default_settings_path()` (which honours `OPENSTAGE_SETTINGS_PATH` and
the platform settings directory).

### Keying / filters panel

`POST /api/v1/actions/output` accepts `{"action": "configure-keying", "layer": <0-based
program layer index>, "chroma_key": {"color": "green"|"#RRGGBB"|"0xRRGGBB",
"similarity": 0..1, "blend": 0..1, "despill": bool} | false, "luma_key":
{"threshold": 0..1, "tolerance": 0..1, "softness": 0..1} | false, "preserve_alpha":
bool}` (also accepts a nested `keying` object or the short aliases `chroma` / `luma` /
`alpha`). Existing layers are updated; `layer == inputs.len()` with `"path"` (and
optional `x`/`y`/`width`/`height`) appends a new program layer. Invalid values or
out-of-range layers return `400`. The configuration is stored in `ProgramConfig`
(`GET /api/v1/program` exposes `config.inputs[].keying` plus the flattened
`chroma_key`/`key_color`/`key_similarity`/`key_blend`/`key_despill`/`luma_key`/
`preserve_alpha` fields used for round-tripping) and applied by
`POST /api/v1/program/render` and output renders.

### Web GUI additions

- **Output Settings destination editor** (`#dest-edit-form`): Name, Encoding preset
  selector + Presets… button, Output format, Audio track (Mix / Track 1..8 / None),
  Audio track map, Bitrate (kbps), Location, Stream delay (ms), Estimated memory
  usage, Captions (CEA-608/708), Add to multistream, warning rows, Save changes and
  Remove destination. The **Add Destination…** button opens `#add-destination-dialog`
  with the same advanced fields (Cancel / Add destination).
- **Encoder Presets dialog** (`#encoder-presets-dialog`): **Filter visible presets**
  search, preset list with built-in/custom badges and selected marker, editor form
  (format, codecs, width/height, fps, bitrates, sample rate, channels, notes),
  Use for destination, Save preset, Save as new, Delete preset and Help details.
- **Keying / Filters dialog** (`#keying-dialog`): program layer selector (plus a new
  layer path field), chroma enable/color/similarity/blend/despill, luma
  enable/threshold/tolerance/softness, preserve source alpha, Out (mp4), Save keying,
  Clear keying and Render preview (posts the stored program configuration to
  `/api/v1/program/render`). Opened from the Inspector Chroma tab button or Studio
  Tools; the Chroma tab and Studio Tools show the current layer keying summary.
- English / Traditional Chinese (`zh-Hant`) selector covers all new labels; backend
  warning/error strings remain English.

## Outbound live publishing (2026-12-19)

A real ffmpeg publisher child process can be started per broadcast destination. Supported
live publish outputs and validation:

| Destination protocol | ffmpeg output | Notes |
|---|---|---|
| `rtmp`, `rtmps` | `-f flv <composed destination>` | H.264 video + AAC/none audio only (clear validation errors otherwise); stream target + separate stream key composition preserved |
| `srt`, `rist`, `mpegts`, `udp`, `rtp`, `tcp` | `-f mpegts <destination>` | H.264/HEVC/VP9/AV1 video; AAC/MP3/Opus/none audio; `mpegts://host` targets are sent as `udp://host` for ffmpeg |
| `hls` (local only) | `-f hls -hls_time 1 -hls_list_size 3 -hls_flags delete_segments+independent_segments ...` | H.264/HEVC use MPEG-TS segments (`segment_%03d.ts`); VP9/AV1 use fMP4 segments (`-hls_segment_type fmp4`, `init.mp4`, `segment_%03d.m4s`); manifest path or directory (`index.m3u8`); local `.m3u8` paths detected automatically or pass `protocol: "hls"` with a directory; ffmpeg runs with the HLS directory as working directory and relative manifest/segment names |
| `rtsp`, `dash`, `webrtc`, remote HLS URLs | — | `400` validation error: live publish is not supported (or remote HLS URL unsupported) |

Publishing is integrated with `/api/v1/actions/output`:

- `{"action":"start-broadcast","destination":"...","source":"C:/media/input.mp4"}` (aliases
  `input`, `media`, `publish_source`, `publishSource`) starts a publisher when a source is
  available and attaches `publish` (the started record) and `publishStatus` to the 200
  response; `publisherStarted` is `true`/`false`. When no source resolves, the legacy
  broadcast-state-only behavior is kept (`publisherStarted: false`).
- Source resolution order: explicit `source`/`input`/`media` field → freshly rendered program
  out (when `configure-program` inputs rendered during the request) → destination `location`
  when it is an existing file → `ProgramConfig.out` when it exists → last program render
  output when it exists.
- `{"action":"publish","destination":"..."|"target":... + "stream_key":... + "protocol":...,"source"?:...}` starts a publisher and sets the single-active broadcast destination.
  A source is required (or resolvable from location/program out).
- `{"action":"unpublish","destination"?:...}` (alias `stop-publish`) stops one publisher and
  its broadcast, or all publishers when no destination is supplied.
- `{"action":"stop-broadcast"}` gracefully stops all publishers, stops broadcast, and returns
  the stopped `publish` record plus `publishStatus`.
- Removing a destination stops its publisher and removes it from multistream state.

Publisher media sources:

- Local files (`inputKind: "file"`, paced with `-re -stream_loop -1 -i`) and still images
  (`inputKind: "image"`, `-re -loop 1 -i`) are looped.
- Filter graphs: `lavfi:<graph>` (case-insensitive prefix; `inputKind: "lavfi"`) uses
  `-re -f lavfi -i <graph>` without looping (e.g. `lavfi:testsrc=size=320x180:rate=25`).
  An empty graph or one containing control characters returns `400`.
- Network URLs with scheme `rtmp`, `rtmps`, `rtsp`, `srt`, `http`, `https`, `udp`, `rtp`,
  `tcp`, `rist` (`inputKind: "url"`) are passed directly to `-i <url>` without looping or
  `-re`; other schemes or empty hosts return `400`.

Publisher process behavior:

- ffmpeg arguments use the destination encoding preset snapshot and the shared
  hardware-acceleration selection (`hwaccel::resolve_encoder`). The publisher probes
  `ffmpeg -encoders` (cached per binary) and selects hardware encoders when requested
  (`prefer: auto` or vendor list, or explicit `encoder`), otherwise falls back to available
  CPU software encoders: `libx264`/`libopenh264` (h264), `libx265`/`libkvazaar` (hevc),
  `libvpx-vp9` (vp9), `libsvtav1`/`libaom-av1`/`librav1e` (av1). Encode options are merged
  from destination metadata then publish-request overrides (`prefer`, `encoder`,
  `device`/`gpu`, `force_gpu`, `threads`, `filter_threads`, `low_priority`, `codec`; also
  accepted inside `encode`/`publish_encode`/`encode_options` objects). Default is `prefer: cpu`
  for backward compatibility. `force_gpu: true` requires usable hardware and returns a
  validation error otherwise or when combined with `prefer: cpu`; without `force_gpu` an
  unavailable hardware encoder or runtime hardware failure automatically falls back to the
  CPU encoder (the record reports `hardware: false`, `vendor: "cpu"` and a warning on runtime
  fallback). VP9 has no hardware selection path (explicit `force_gpu`/mismatched `encoder`/
  `device` are validation errors). Hardware encoder args include any
  `hwaccel::EncodeOptions::encoder_args` (e.g. NVENC `-gpu`). Args include software encoder
  tuning (`-preset veryfast -tune zerolatency` for x264/x265, `-deadline realtime -cpu-used 8`
  for VP9, `-preset 10` for SVT-AV1, `-cpu-used 8 -deadline realtime` for libaom-av1), scale
  to preset resolution, fps, bitrate with `-b:v/-maxrate/-bufsize`, and output muxer flags.
- Audio routing: `audioTrackMap` explicit pairs `source:destination` (0-based, `0..=16`) are
  sorted by destination index and mapped as multiple `-map 0:a:<source>?` entries; duplicate
  destination indices or malformed pairs return `400`. With `"auto"` map, `audioTrack`
  `track:N` maps `0:a:{N-1}?`, `mix`/empty maps `0:a:0?`, and `none` emits `-an` (map is
  ignored). Audio codec mappings: aac→`aac`, opus→`libopus`, mp3→`libmp3lame`, pcm→`pcm_s16le`.
- Stream delay: `streamDelayMs > 0` appends
  `tpad=start_duration=<seconds>:start_mode=add:color=black` to the video filter chain and
  `adelay=<ms>:all=1` to audio (`-af` for one mapped track, `-filter:a:N` per output track for
  multiple mapped tracks).
- Caption authoring and pass-through:
  - Authored captions: publish requests may supply `captions_text`/`caption_text` (plain text or
    SRT-like text containing `-->`; up to 8000 chars) or a caption file via `captions_file`/
    `caption_file`/`captions_srt`/`captions_vtt` (existing `.srt` or `.vtt`). Captions are
    burned into the video with the ffmpeg `subtitles` filter (libass): plan requires ffmpeg to
    expose the `subtitles` filter (probed from `ffmpeg -filters`), otherwise returns an explicit
    validation error. Plain text is wrapped into a single SRT cue; SRT-like text is written
    verbatim; generated temp SRT files are removed when the publisher stops or its start fails.
    Authored captions set `captionsMode: "burn-in"`, take precedence over `captions_cea608`,
    and do not add `-a53cc`. They are burn-in only, not embedded CEA-608/708 side data.
  - Pass-through: without authored input, `captionsCea608: true` requires ffmpeg to expose
    `-a53cc` (detected via `ffmpeg -h full`) and H.264 or HEVC video; when satisfied the args
    include `-a53cc 1` (A/53 caption side-data pass-through from the source). VP9/AV1 video or
    ffmpeg builds without `-a53cc` return explicit validation errors instead of silently
    storing the flag.
- Each publisher acquires a hardware-acceleration capacity permit
  (`hwaccel::acquire_job` with `OPENSTAGE_PUBLISH_CAPACITY_WAIT_MS`, default 1500 ms); a
  capacity refusal returns `429` with the `capacity:` error. Processes run with the shared
  low-priority policy and `EncodeOptions` thread/filter-thread limits.
- Status records expose `destination`, `protocol`, `outputFormat`, `outputTarget`, `source`,
  `inputKind`, `videoCodec`, `encoder`, `hardware`, `vendor`, `encodePrefer`, `forceGpu`,
  `audioCodec`, `audioTrackSources`, `streamDelayMs`, `captionsMode`, `pid`, `status`
  (`publishing`/`stopped`/`failed`), `startedMs`, `stoppedMs`, `exitCode`, `error`, `warnings`,
  `commandArgs` and `ffmpeg`. Graceful stop writes `q` to ffmpeg stdin and waits up to
  `OPENSTAGE_PUBLISH_STOP_MS` (default 1500 ms) before a forced kill. Unexpected child exit is
  reaped on the next request: the record becomes `stopped` on success, or `failed` with stderr
  tail and (for unforced hardware plans with a CPU fallback) an automatic CPU retry; otherwise
  the matching broadcast is stopped.
- Status API: `GET /api/v1/publish` (alias `GET /api/v1/state/publish`) returns
  `{ supportedProtocols, unsupportedLivePublish, activeDestination, activeCount,
  activeDestinations, publishers, history, ffmpeg }`. `POST /api/v1/publish` accepts
  `{"action":"status"|"list"}`, `{"action":"publish"|"start", ...}`, and
  `{"action":"unpublish"|"stop", ...}` with the same semantics as the output actions.

## Multistream destination linking (2026-12-19)

Destination actions synchronise `add_to_multistream` with the multistream controller:

- `add-destination` / `update-destination` with the flag set (default `true`) call
  `remote_add_destination(deterministic_id, target, stream_key)`; when the controller has no
  session, the default local session `openstage-session` (`region: "default"`,
  `url: "local://openstage"`, offline transport unless a controller base URL is configured) is
  created first. Existing sessions are reused.
- The deterministic destination id is `dest-<16-hex FNV-1a of the composed destination>`.
  Adding/updating the same id upserts in place (no destination limit error for existing ids).
- Setting `add_to_multistream: false` and removing the output destination call
  `MultistreamController::remote_remove_destination(id)`. With a controller `base_url` and
  session configured this sends `DELETE {base}/session/{session}/destination/{id}` (none of
  the other remote methods are used); the local controller entry is removed only after the
  remote call succeeds. Offline mode removes locally (`transport: "offline"`). Remote failures
  are reported in `multistreamSync` (`{ ok: false, linked: true, error: "multistream transport: ..." }`)
  and leave the local link intact for retry. Successful responses include `multistreamSync`
  (`{ ok, linked, destinationId, removed?, transport?, status?, error? }`) and the updated
  `multistream` state.
- `/api/v1/multistream` and its persisted `multistream.json` reflect the linked destinations.

## Authoritative program keyed frame endpoint (2026-12-19)

`GET /api/v1/program/keyed-frame` returns `image/png` (RGBA, keyed-out pixels transparent,
`Cache-Control: no-store`) rendered by ffmpeg through the same
`program::layer_keying_filter_suffix` chain used by the program compositor (chroma
`colorkey` + `despill`, luma `lumakey`, alpha passthrough), followed by
`scale=<width>:-2,format=rgba` and `-frames:v 1`.

Query parameters:

- `layer` (default `0`): 0-based `ProgramConfig` layer index supplying the keying chain (and
  the default media path when `path` is omitted). Out-of-range layers return `404`.
- `path` (optional): media file to key instead of that layer's configured path; missing or
  non-file paths return `404`; control characters return `400`.
- `width` / `w` (optional, default `640`, range `16..=1920`): output frame width; height keeps
  the aspect ratio (`-2`).
- `time` / `t` (optional, `0..=86400` seconds): `-ss` seek for video frames; invalid values
  return `400`.

Rendering failures return `400` with `{ "error": "keyed frame failed: ..." }`; non-GET
requests return `405`. This one-shot endpoint is kept for compatibility and tests.

### Multipart MJPEG keyed monitor stream

`GET /api/v1/program/keyed-stream` returns
`multipart/x-mixed-replace; boundary=openstageframe` with `Cache-Control: no-store` and
`Pragma: no-cache`. Each part is `Content-Type: image/jpeg` with `Content-Length` and
`X-Frame-Index: N`; frame pixels come from ffmpeg using the same
`program::layer_keying_filter_suffix` chain, scaled/letterboxed
(`force_original_aspect_ratio=decrease` + centered overlay) into a black
`width` x `height` canvas and encoded as MJPEG (`-q:v 5`), so transparent keyed pixels
composite to black.

- Query: `layer` (default 0, out-of-range 404), optional `path`, `width`/`w` (16..=1920,
  default 640), `height`/`h` (16..=1920, default 360), `fps` (1..=10, default 5), optional
  `time`/`t` (0..=86400 start time for video). Invalid parameters return `400` JSON before
  streaming; missing media returns `404`.
- Validation and cloning happen while holding the server state lock; the multipart loop then
  runs on the connection worker thread without the lock, so concurrent API requests are not
  blocked. Writes are bounded by a 2.5 s socket timeout and any write/flush failure ends the
  loop and releases the socket. Still images are rendered once and repeated at the bounded
  rate; videos advance the seek time by `1/fps` per frame (wrapping to 0 after seek failures).
  The stream also ends after 30 minutes as a safety bound.
- The Web GUI Preview/Program monitors consume this endpoint directly with an overlaid `<img>`
  (`keyedStreamUrl` in `app.js`, 640x360 @ 5 fps) whenever the corresponding layer has keying
  configured; the media element stays mounted for playback/transport/audio and the monitor
  meta/caption marks keyed views. The earlier browser canvas approximation was removed. Tests
  open a real loopback TCP stream, read multiple JPEG frames, pixel-verify a frame, and issue
  concurrent requests while the stream is open.

## Web GUI publish controls (2026-12-19)

Output Settings adds a **Publish media source** input to the destination editor (and the Add
Destination modal), a **Publish now** action beside **Start broadcast**, and a **Publish
status** row with publisher warnings/errors. Starting broadcast from the UI sends the stored
publish source when one is entered; polling includes `/api/v1/publish` so status/PID/warnings
stay current. All new labels have Traditional Chinese (`zh-Hant`) entries.
