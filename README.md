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
- [x] local HTTP state server (`openstage serve <port>` on 127.0.0.1; `/api/v1/state/*`,
  `/api/v1/stats.json`; schema in `docs/http-api.md`; WC-Q-02/WC-Q-09)
- [ ] core document model, switching engine (layers, AutoLive/Go, transitions)
- [ ] task-worker sources (process + shared-memory queues), audio latency governor
- [x] outputs / recording state model (`src/outputs.rs`: independent broadcast, record-to-disk,
  archive, ISO, snapshot PNG metadata, recording history with explicit ms timestamps,
  single-active multistream destination, JSON export; WC-M-23/WC-M-24)
- [ ] output pipeline (encoders, destinations, presets wiring)
