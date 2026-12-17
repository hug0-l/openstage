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
- [ ] core document model, switching engine (layers, AutoLive/Go, transitions)
- [ ] task-worker sources (process + shared-memory queues), audio latency governor
- [ ] outputs / presets / recording / HTTP state routes
