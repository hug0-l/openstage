# OpenStage

Rust clean-room reimplementation of a reference-class live production and streaming
application.

- Specs: `local design notes`, `local design notes`,
  `local design notes` (includes REA/Ghidra-verified IPC, HTTP state handlers,
  command registry, SRT-out controller, latency logger findings)
- Decisions: `local design notes`

## Compatibility surfaces (kept where they are integration points)
- `.wcst` v4 XML document (observed subset, unknown-element round-trip)
- OLE Automation **shape** (`Application` object model per spec 10 §5) via a COM-visible shim
- CLI `-uri_scheme`, URL schemes `openstage://` / `compat-scheme://` (scripting command dispatch)
- preset XML v7 vocabulary, plugin descriptor XML grammar, command names (`cmd_switch_go`, …)
- full 679-token `cmd_*` command inventory preloaded into the command registry
  (`src/commands_list.rs`, `GET /api/v1/commands`, `POST /api/v1/actions/command`)
- specimen-shaped stats endpoints: `GET /api/v1/stats/legend.json` and
  `GET /api/v1/stats.json?args={...}` (curve array) while plain `GET /api/v1/stats.json`
  keeps the OpenStage object document
- no product licensing: OSS build with no licence URI schemes, licence commands handling,
  licence settings fields or licence UI (the repository's own Apache-2.0 `LICENSE` applies)

## Status
- [x] workspace member, crate scaffold
- [x] settings store (`%APPDATA%\OpenStage\settings.json`, OpenStage JSON schema; WC-Q-05)
- [x] local HTTP state server (`openstage serve <port>` on 127.0.0.1; `openstage ui <port>` alias;
  `/api/v1/state/*`, `/api/v1/stats.json` (object without `args`, specimen-shaped curve array with
  `args`), `/api/v1/stats/legend.json`, `/api/v1/commands`; schema in `docs/http-api.md`;
  WC-Q-02/WC-Q-09)
- [x] embedded **Web GUI** (`ui/index.html`, `ui/style.css`, `ui/app.js` compiled in with
  `include_str!` via `src/ui.rs`) served at `http://127.0.0.1:<port>/` — OpenStage-owned dark
  console: 11-menu bar with every item wired (File/Edit/Transition/Media/Output/Layout/Replay+ISO/
  Social/Window/Help/Debug), Live/Preview workspace with Stream/Record/ISO chips, Preview and
  Program monitors that render real local media via `/api/v1/media` (or a generated SVG slate),
  transport controls, WebAudio analyser Preview/Master meters, 2 persisted transition slots,
  5-step speed selector, AutoLive and Go, 6-tab Inspector fed by shot/asset attributes, Shot Bin /
  Layers with the 5 master layers and functional playlists, 32 px status bar, two-pane Output
  Settings dialog, Show Recordings dialog, 9-page Preferences dialog (General, Canvas, Shot
  Display, Update, Shortcuts, Controllers, Advanced, Debug, Private), About dialog and
  raw JSON viewer; no external requests
- [x] POST control actions (`/api/v1/actions/{open,save,switch,auto-live,transition-speed,
  transition-slot,output,settings,playlist-add-shot,playlist-remove-shot,playlist-clear}`;
  `src/actions.rs`, mutex-protected shared state; documented in `docs/http-api.md`)
- [x] live settings API (`GET /api/v1/settings`, `POST /api/v1/actions/settings` partial update,
  validation, live governor target, optional persistence to `OPENSTAGE_SETTINGS_PATH`),
  Range-capable media endpoint (`GET /api/v1/media?path=|shot=`), PNG snapshot writer
  (`src/snapshot.rs`) and playlist model (`src/playlists.rs`)
- [x] document model + layer switching state machine (preview/live, AutoLive, Go, transition
  speed tokens) with `.wcst` round-trip; transition runner state (`src/transition.rs`)
- [x] command registry runtime parity (`src/commands.rs`, `src/commands_list.rs`): all 679
  evidence `cmd_*` identifiers registered; mapped core commands (`cmd_switch_go`, AutoLive,
  `cmd_main_go_<speed>`, transport/loop/captions, layers, outputs) mutate document/playback/
  output state; playback exposed in `stats.json` object; URI dispatch through the registry
- [x] stats sampling (`src/stats.rs`): per-request metric ring buffer (request-workload CPU
  proxy %, state-footprint memory gauge GB); legend and `args` curve endpoints with args
  defaults/validation
- [x] real audio analysis wired to meter ballistics + latency governor (`POST /api/v1/audio/analyze`:
  pure-Rust WAV parser, optional ffmpeg decode to PCM, real timestamped meter updates and
  queue/residual governor commits; `GET /api/v1/audio/analysis`)
- [x] stinger timing semantics (`inOffsetTime`/`outOffsetTime`/`useAudio`, A/B swap window in
  ffmpeg renders, >5 s movie warning) and transition bank persisted in `.wcst` document fields
- [x] program compositor wired to output actions (`configure-program`, renders on
  `start-broadcast`/`toggle-record` with configured inputs; `GET /api/v1/program`) and Web GUI
  Studio Tools dialog (program/stinger render, multistream, audio analysis/meters)
- [x] multistream optional std HTTP transport (`set_base_url`; offline state machine unchanged) and
  `multistream.json` persistence
- [ ] task-worker sources (process + shared-memory queues), audio latency governor closed loop
- [x] outputs / recording state model (`src/outputs.rs`: independent broadcast, record-to-disk,
  archive, ISO, real PNG snapshot files + recording history with explicit ms timestamps,
  single-active multistream destination, JSON export; WC-M-23/WC-M-24)
- [ ] output media pipeline (encoders); destination metadata, removal, encoder preset catalog and
  keying panel are wired to `OutputState` / `ProgramConfig` / the Web GUI

## Hardware acceleration

`GET /api/v1/hwaccel[?probe=1]` reports listed/probed encoders, per-codec `choices` (CPU + usable
hardware encoders with `device_selectable`), and a live `capacity` object (policy limits, active
jobs/threads, CPU load, memory headroom, optional NVIDIA GPU utilization).
`POST /api/v1/program/render` and `POST /api/v1/stinger/render` accept optional `codec`
(`h264`/`hevc`/`av1`), `prefer` (vendor or comma-separated/array preference order such as
`nvidia,amd,cpu`), explicit `encoder`, `device`/`gpu` (NVENC GPU index), `force_gpu`, `threads`,
`filter_threads`, `bitrate` and `low_priority`. With `force_gpu: true` the render fails if no
usable hardware encoder matches; otherwise hardware failures fall back to the CPU encoder.
Capacity admission mirrors OpenSight: CPU limit 70%, GPU limit 85% (when measurable), free-memory
reserve 512 MB, total jobs `clamp(logical_cpus/4, 1, 4)`, per-hardware-encoder sessions 2, thread
budget from the CPU limit, queue timeout 30 s (`OC_HWACCEL_*` overrides). Over-capacity requests
return HTTP 429 with a `capacity:` error; excessive thread requests are rejected immediately.
ffmpeg receives `-threads`/`-filter_threads`/`-filter_complex_threads` and runs at Windows
below-normal priority. On Windows active jobs/threads are coordinated across product processes
through a named shared-memory table + mutex (`capacity.scope = "system-shared"`, dead PIDs cleaned);
explicit `encoder` is strict and `device` is NVENC numeric index or `any`.

## Stream destinations, keying and i18n

- **Separate stream target and stream key**: `POST /api/v1/actions/output` `add-destination` /
  `start-broadcast` accept `{"target":"rtmp://host/app","stream_key":"abc","protocol":"rtmp"}`
  (aliases `stream_target`, `streamKey`, `key`; legacy combined `destination` remains accepted).
  Output state exposes `destinationEntries` with `target`, `streamKey`, `protocol`, `hasStreamKey`
  while keeping the composed `destinations` list. Composition: RTMP/RTMPS/HLS/DASH/RTSP join
  `target + "/" + stream_key`; SRT/RIST append percent-encoded `streamid=`; UDP/RTP/MPEG-TS/TCP/
  WebRTC require the token inside the target and reject a separate key. Recognized protocol names:
  `rtmp`, `rtmps`, `srt`, `rist`, `hls`, `dash`, `rtsp`, `udp`, `rtp`, `mpegts`, `tcp`, `webrtc`
  (auto-detected from target scheme/path unless `protocol` is supplied). HLS/DASH targets use the
  HTTP/HTTPS URL scheme; WebRTC covers `webrtc://`, `whip://` and `whep://`.
- **Program keying**: compositor layers accept `chroma_key` / `key_color` (name, `#RRGGBB` or
  `0xRRGGBB`; similarity/blend 0..1; optional despill), `luma_key` (`threshold`, `tolerance`,
  `softness` 0..1) and `preserve_alpha`/`alpha` for RGBA sources. Studio Tools text syntax adds an
  optional sixth field: `path|x|y|w|h|chroma:green:0.30:0.10`, `...|luma:0.10:0.10:0.0`, or
  `...|alpha`. Chroma uses ffmpeg `colorkey` + `despill`; luma uses `lumakey`; keyed layers are
  composited with alpha.
- **Traditional Chinese UI**: the GUI language selector switches between English and 繁體中文
  (`zh-Hant`, persisted in `localStorage` key `openstage.gui.lang`; Chinese browser locales default
  to Traditional Chinese). The translation layer covers navigation, Output Settings (including the
  destination editor and Add Destination modal), destination protocol/key fields, the Encoder
  Presets dialog, Studio Tools, the Keying / Filters dialog and keying hints; dynamic backend error
  and warning strings remain in English.
- **Destination metadata, removal and Add Destination modal**: `add-destination` and
  `update-destination` accept `name`, `encoding_preset`, `audio_track` (`mix`/`none`/`track:1..8`),
  `audio_track_map` (`auto` or `1:0,2:1`), `bitrate_kbps`, `location`, `stream_delay_ms`,
  `captions_cea608` and `add_to_multistream`; `remove-destination` removes a destination (and stops
  the broadcast when it was active). `destinationEntries` in `/api/v1/state/outputs` and action
  responses expose the metadata, preset snapshot, deterministic `estimatedMemoryMb` estimate and
  derived `warnings`. The Output Settings detail editor saves these fields, and the Add
  Destination modal offers the same fields with the add-to-multistream flag.
- **Encoder preset catalog**: `GET /api/v1/encoder-presets` lists the own built-in presets
  (formats, codecs, resolution, frame rate, bitrates, audio settings, estimated memory) plus
  custom presets and the selected id; `POST /api/v1/encoder-presets` supports `list`, `select`,
  `save` and `delete`. Custom presets persist out of the box to `encoder-presets.json`:
  `OPENSTAGE_ENCODER_PRESETS_PATH` overrides, otherwise `encoder-presets.json` next to an explicit
  settings path, otherwise next to the default settings path (`OPENSTAGE_SETTINGS_PATH` or the
  platform settings directory). Destination snapshots sync on save/delete. The Encoder Presets
  dialog includes a **Filter visible presets** search, editor, Use for destination, Save preset,
  Save as new and Delete preset.
- **Keying / Filters panel**: `POST /api/v1/actions/output` `configure-keying` stores chroma key
  (color/similarity/blend/despill), luma key (threshold/tolerance/softness) and alpha passthrough
  on a 0-based program layer (or appends a new layer when `layer` equals the current layer count
  and `path` is supplied). Values persist in `ProgramConfig`, are exposed by `GET /api/v1/program`
  (nested `keying` plus flattened fields), and are applied by program renders. The Keying / Filters
  dialog is available from the Inspector Chroma tab and Studio Tools and includes Render preview.
  Flattened chroma colors round-trip through the parser.
- **Live monitor keying**: the Preview and Program monitors apply the configured program-layer
  keying in the browser through a same-origin `<canvas>` pass (chroma color/similarity/blend/despill,
  luma threshold/tolerance/softness and alpha passthrough). Keying is looked up per layer from
  `ProgramConfig` (Preview uses the selected layer, Program the primary live layer); media elements
  remain in place for transport/audio/analyser behaviour while the keyed canvas is shown, and the
  monitor meta/caption marks keyed views. This browser pass is a client-side approximation of the
  ffmpeg compositor (distance/softness/despill math differs slightly) and the ffmpeg render remains
  authoritative.
- **Outbound live publishing**: `POST /api/v1/actions/output` supports `publish` / `unpublish`
  and `start-broadcast` with a media source (`source`/`input`/`media` body field, destination
  `location` file, or the configured/rendered program out file); `stop-broadcast` stops the
  publisher. A real ffmpeg child process publishes RTMP/RTMPS (FLV), SRT/RIST/MPEG-TS/UDP/RTP/TCP
  (MPEG-TS) and local HLS (`.m3u8` manifest or directory with `index.m3u8` segments); `rtsp`,
  `dash`, remote HLS URLs and `webrtc` return `400` validation errors for live publish. Publishers
  carry PID/status/start/stop/exit code/error/warnings/command args, acquire a hardware-acceleration
  capacity permit (429 on capacity refusal), run with low-priority process settings and stop
  gracefully by writing `q` to ffmpeg stdin with a bounded wait before a forced kill. Each
  destination with a resolvable source renders through the selected encoding preset snapshot.
  `GET /api/v1/publish` (and `POST /api/v1/publish` `status`/`publish`/`unpublish`) exposes live
  status, active destination, records and recent history. Output Settings adds a **Publish media
  source** field, **Publish now**, and publish status/warning rows.
- **Multistream destination linking**: adding or updating a destination with
  `add_to_multistream` (default `true`) links it into the multistream controller with
  `rtmp_url = target` and `rtmp_key = stream_key`; when no session exists the default local
  session `openstage-session` (`region: default`, `transport: offline`) is created automatically
  and an existing session is reused. Updates upsert by deterministic destination id, toggling the
  flag off removes the controller destination, and removing an output destination unlinks it.
  `multistreamSync` / `multistream` are returned by the output actions and `/api/v1/multistream`
  stays in sync.

## License
OpenStage source code is licensed under the Apache License 2.0 (see `LICENSE`). This is the
project's open-source license; the application itself has no product licensing or activation
features.
