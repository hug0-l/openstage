# OpenStage

Rust clean-room reimplementation of a Telestream Wirecast-class live production and streaming
application.

- Specs: `../cleanroom-spec/10-wirecast-16.5.6-spec.md`, `11-wirecast-options-workflows-deepdive.md`,
  `12-wirecast-mechanisms-uiux.md` (includes REA/Ghidra-verified IPC, HTTP state handlers,
  command registry, SRT-out controller, latency logger findings)
- Decisions: `../cleanroom-spec/96-unknowns-register.md`

## Compatibility surfaces (kept where they are integration points)
- `.wcst` v4 XML document (observed subset, unknown-element round-trip)
- OLE Automation **shape** (`Application` object model per spec 10 §5) via a COM-visible shim
- CLI `-uri_scheme`, URL scheme `openstage://` (scripting command dispatch) + alias handling
- preset XML v7 vocabulary, plugin descriptor XML grammar, command names (`cmd_switch_go`, …)

## Status
- [x] workspace member, crate scaffold
- [x] settings store (`%APPDATA%\OpenStage\settings.json`, OpenStage JSON schema; WC-Q-05)
- [x] local HTTP state server (`openstage serve <port>` on 127.0.0.1; `openstage ui <port>` alias;
  `/api/v1/state/*`, `/api/v1/stats.json`; schema in `docs/http-api.md`; WC-Q-02/WC-Q-09)
- [x] embedded **Web GUI** (`ui/index.html`, `ui/style.css`, `ui/app.js` compiled in with
  `include_str!` via `src/ui.rs`) served at `http://127.0.0.1:<port>/` — OpenStage-owned dark
  console: 11-menu bar with every item wired (File/Edit/Switch/Media/Output/Layout/Replay+ISO/
  Social/Window/Help/Debug), Live/Preview workspace with Stream/Record/ISO chips, Preview and
  Program monitors that render real local media via `/api/v1/media` (or a generated SVG slate),
  transport controls, WebAudio analyser Preview/Master meters, 2 persisted transition slots,
  5-step speed selector, AutoLive and Go, 6-tab Inspector fed by shot/asset attributes, Shot Bin /
  Layers with the 5 master layers and functional playlists, 32 px status bar, two-pane Output
  Settings dialog, Show Recordings dialog, 10-page Preferences dialog (General, Canvas, Shot
  Display, Licenses, Update, Shortcuts, Controllers, Advanced, Debug, Private), About dialog and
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
- [ ] task-worker sources (process + shared-memory queues), audio latency governor closed loop
- [x] outputs / recording state model (`src/outputs.rs`: independent broadcast, record-to-disk,
  archive, ISO, real PNG snapshot files + recording history with explicit ms timestamps,
  single-active multistream destination, JSON export; WC-M-23/WC-M-24)
- [ ] output pipeline (encoders, destinations, presets wiring)
