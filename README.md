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
  console aligned with the original main-window structure: 11-menu bar (File … Debug), Live/
  Preview workspace with Stream/Record/ISO chips, Preview & Program monitors, Highlight border
  toggle, transport/audio-strip placeholders, 3 transition slots + 5-step speed selector +
  AutoLive + Go, 6-tab Inspector (Shot populated; Video/Audio/Chroma/Motion/Misc `n/a`),
  Shot Bin / Layers with the 5 master layers + playlist tabs, 32 px status bar, two-pane
  Output Settings dialog, Preferences and About dialogs, raw JSON viewer; no external requests
- [x] POST control actions (`/api/v1/actions/{open,switch,auto-live,transition-speed,output}`;
  `src/actions.rs`, mutex-protected shared state; documented in `docs/http-api.md`)
- [x] document model + layer switching state machine (preview/live, AutoLive, Go, transition
  speed tokens) with `.wcst` round-trip; transition runner state (`src/transition.rs`)
- [ ] task-worker sources (process + shared-memory queues), audio latency governor closed loop
- [x] outputs / recording state model (`src/outputs.rs`: independent broadcast, record-to-disk,
  archive, ISO, snapshot PNG metadata, recording history with explicit ms timestamps,
  single-active multistream destination, JSON export; WC-M-23/WC-M-24)
- [ ] output pipeline (encoders, destinations, presets wiring)
