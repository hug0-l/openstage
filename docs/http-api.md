# OpenStage HTTP state API

OpenStage exposes a small, loopback-only JSON state feed, a set of POST control actions and an
embedded Web GUI while `openstage serve` (or its `openstage ui` alias) is running.
The path names (`/api/v1/state/latency`, `/api/v1/state/streaming`,
`/api/v1/state/speedtest`, `/api/v1/stats.json`) are kept as integration points; **all JSON
member sets and action schemas below are OpenStage-owned** (cleanroom decision WC-Q-02 /
WC-Q-09) and are not a compatibility requirement with any other product. There is no cloud
service: `speedtest` only reports the locally configured relay endpoint, and the Web GUI makes
same-origin requests only.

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
- JSON responses have `Content-Type: application/json` and a single JSON object body. Query
  strings are ignored on every route. UI assets carry `text/html; charset=utf-8`,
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

Local report for the configured relay endpoint (no Telestream cloud is contacted).

| Member | Type | Meaning |
|---|---|---|
| `sessionId` | string | see above |
| `sessionKey` | string | see above |
| `state` | string | `"unconfigured"` when no relay endpoint is configured; `"idle"` when one is configured |
| `relayEndpoint` | string \| null | configured relay endpoint (`null` when unconfigured; `openstage serve` does not configure one, so it reports `null` / `"unconfigured"`) |

## `GET /api/v1/stats.json`

Statistics document for the served document.

| Member | Type | Meaning |
|---|---|---|
| `document` | object | `{ "title": string, "assets": integer, "shots": integer, "otherChildren": integer }` |
| `layers` | array of string | layer names in order (default 5 OpenStage layers) |
| `shots` | array of object | one entry per shot in document order: `{ "id": 1-based integer, "name": string, "kind": string, "layer": 1-based integer \| null }` — `id` is the shot ID used by `switch` and by `preview`/`live` |
| `preview` | array of integer \| null | per-layer preview shot IDs, 1-based, `null` if empty |
| `live` | array of integer \| null | per-layer live shot IDs, 1-based, `null` if empty |
| `autoLive` | boolean | document AutoLive flag |
| `transitionSpeed` | string | `slowest` \| `slow` \| `normal` \| `fast` \| `fastest` |
| `transitionSpeeds` | array of object | `{ "speed": string, "durationMs": integer }` for all five speed tokens, in that order, from `transition::SPEED_DURATIONS_MS` (`2000, 1200, 800, 400, 150`) |
| `activeTransition` | integer | active transition index (`1` or `2`) |
| `audioMutedToSpeaker` | boolean | audio-muted-to-speaker flag |

Example for a freshly started `openstage serve 8789`:

```json
{
  "document": { "title": "OpenStage", "assets": 0, "shots": 0, "otherChildren": 0 },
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
  "audioMutedToSpeaker": false
}
```

`open` (below) replaces the document; `shots` and `document.title` then describe the loaded file
(title = `.wcst` file stem).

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

Layout of the GUI:

- **Header** — OpenStage logo/name, version chip, current document title, connection status.
- **Left "Document" card** — `.wcst` path input + Load (`open`), AutoLive switch (`auto-live`),
  five-step transition-speed selector (`transition-speed`), layer list with live/preview shot
  names and a Go button per layer (`switch` using the layer's current preview shot).
- **Centre program/preview grid** — one card per layer with Live (program) and Upcoming
  (preview) tiles, shot buttons per layer; pressing a shot or Go starts a progress-bar
  animation lasting the duration reported for the current speed token.
- **Right "Outputs" card** — destinations, Go live / Stop broadcast, record toggle with a live
  timer computed from `activeRecording.startedMs` on the server clock, ISO toggle, snapshots.
- **Right "Latency governor" card** — `targetLatencyMs`, `audioDelayMs`, `videoLeadsAudioMs`
  (drift) and `maxStepMs` from `/api/v1/state/latency`.
- **Footer** — collapsible raw JSON viewer of `stats`, `latency`, `streaming`, `speedtest` and
  `outputs`.

The action endpoints mutate server state and the server is loopback-only; it sends no CORS
headers, so browsers block cross-origin JSON `POST`s (preflight is not answered). Any other local
process that can reach the loopback port can call the endpoints, as with the state routes.

## Action endpoints (POST)

All action endpoints share the prefix `/api/v1/actions/`, expect a JSON object body, and return
`200` with a JSON object containing `"ok": true`, `"action"` and the resulting state
(`stats` = `/api/v1/stats.json` document, `outputs` = `/api/v1/state/outputs` document). On
failure they return a `4xx` status with `{"error": "..."}` and leave state unchanged.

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
| `add-destination` | `"destination": string` (required) | `OutputState::add_destination`; `200` adds `"destination"`; `400` when missing/empty, `409` when already registered |
| `start-broadcast` | `"destination": string` (required) | `OutputState::start_broadcast`; destination must have been added first, otherwise `409`. Single-active rule: replaces the active destination. Adds `"destination"`; `outputs.broadcast` is `true` |
| `stop-broadcast` | — | `OutputState::stop_broadcast`; broadcast stops and `activeDestination` becomes `null`; recording is untouched |
| `toggle-record` | `"time_ms": u64` (optional) | `OutputState::toggle_record(time_ms)`. When `time_ms` is omitted the server clock in ms since server-state creation is used (same clock as `qpcTimestamp / 1e6`). Adds `"recordToDisk"` (new value) and `"timeMs"`; `outputs.activeRecording` is `{ "path", "startedMs" }` while recording |
| `iso-toggle` | — | `OutputState::toggle_iso`; adds `"isoRecord"` (new value) |
| `snapshot` | `"name": string` (optional) | `OutputState::take_snapshot(name)`; default name `snapshot_<n>`; `.png` is appended unless already present. Adds `"snapshot"` (stored file name) |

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
| `hide_unlicensed_features` | boolean | `false` | hide features not licensed under OpenStage's own licence model |
| `http_port` | integer 0–65535 \| null | `null` | optional default port for `openstage serve` |

```json
{
  "fixed_latency_ms": 100.0,
  "snapshots_dir": "snapshots",
  "auto_live_on_by_default": false,
  "hide_unlicensed_features": false,
  "http_port": null
}
```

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
  "snapshots": []
}
```

`activeRecording` is `{ "path": string|null, "startedMs": uint }` while a record run is open.
`broadcast` and `recordToDisk` are independent; at most one destination is active at a time.
