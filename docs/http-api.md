# OpenStage HTTP state API

OpenStage exposes a small, loopback-only JSON state feed while `openstage serve` is running.
The path names (`/api/v1/state/latency`, `/api/v1/state/streaming`,
`/api/v1/state/speedtest`, `/api/v1/stats.json`) are kept as integration points; **all JSON
member sets below are OpenStage-owned** (cleanroom decision WC-Q-02 / WC-Q-09) and are not a
compatibility requirement with any other product. There is no cloud service: `speedtest` only
reports the locally configured relay endpoint.

## Running the server

```
openstage serve <port> [--session-id X] [--session-key Y] [--streaming]
```

- Binds `127.0.0.1:<port>` only (never a non-loopback interface). Pass `0` to let the OS pick
  an ephemeral port; the chosen URL is printed on the first stdout line as JSON:
  `{"kind":"serve","url":"http://127.0.0.1:<port>","host":"127.0.0.1","port":<port>,"fixed_latency_ms":100.0}`.
- The server builds a fresh in-process app with one default `Document` titled `OpenStage`
  (5 default layers: `Title`, `Foreground`, `Normal`, `Background`, `Audio`; no shots/assets)
  and a latency governor whose target is `settings.fixed_latency_ms`.
- `--session-id` (default `openstage-local`) and `--session-key` (default empty) are echoed by
  the state routes; `--streaming` reports streaming as active (default `false`).
- Preferences are read from `%APPDATA%\OpenStage\settings.json` (override with the
  `OPENSTAGE_SETTINGS_PATH` environment variable). A missing file means defaults; a corrupt
  file prints a warning and falls back to defaults so the server still starts. See
  [Settings file](#settings-file).

## Protocol

- HTTP/1.1 over TCP on `127.0.0.1`, `Connection: close` on every response.
- `GET` only. Any other method returns `405 Method Not Allowed` with `Allow: GET`.
- Successful and error responses have `Content-Type: application/json`; the body is a single
  JSON object. Query strings are ignored.
- Unknown paths return `404`. A malformed request line returns `400`.

| Status | Body | When |
|---|---|---|
| `200` | route document | known path, `GET` |
| `400` | `{"error":"bad request"}` | malformed request line |
| `404` | `{"error":"not found"}` | unknown path |
| `405` | `{"error":"method not allowed"}` | method other than `GET` |
| `409` | `{"error":"no document open"}` | route table invoked without a document (not reachable through `openstage serve`, which always opens one) |

Shared session members:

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
| `preview` | array of integer \| null | per-layer preview shot IDs, 1-based, `null` if empty |
| `live` | array of integer \| null | per-layer live shot IDs, 1-based, `null` if empty |
| `autoLive` | boolean | document AutoLive flag |
| `transitionSpeed` | string | `slowest` \| `slow` \| `normal` \| `fast` \| `fastest` |
| `activeTransition` | integer | active transition index (`1` or `2`) |
| `audioMutedToSpeaker` | boolean | audio-muted-to-speaker flag |

Example for a freshly started `openstage serve 8789`:

```json
{
  "document": { "title": "OpenStage", "assets": 0, "shots": 0, "otherChildren": 0 },
  "layers": ["Title", "Foreground", "Normal", "Background", "Audio"],
  "preview": [null, null, null, null, null],
  "live": [null, null, null, null, null],
  "autoLive": false,
  "transitionSpeed": "normal",
  "activeTransition": 1,
  "audioMutedToSpeaker": false
}
```

## Settings file

Location: `%APPDATA%\OpenStage\settings.json`, or the path in `OPENSTAGE_SETTINGS_PATH` when
that variable is set. Parent directories are created on save. The file is a JSON object;
missing or `null` members take their defaults, unknown members are ignored, and wrong-typed
or out-of-range members are rejected as an error (a missing file gives defaults; never panics).

| Member | Type | Default | Meaning |
|---|---|---|---|
| `fixed_latency_ms` | number ≥ 0 | `100.0` | target latency fed to the latency governor |
| `snapshots_dir` | non-empty string | `"snapshots"` | directory for still snapshots |
| `auto_live_on_by_default` | boolean | `false` | enable AutoLive when opening a document |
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
