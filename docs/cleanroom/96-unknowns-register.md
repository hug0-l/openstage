# 96 — Unknowns register and closure decisions

Method: every open question from the specs (`WC-Q-*`, `SW-Q-*`, `LC-Q-*`, plus items listed in
`95-…gap-analysis.md`) is either (a) **Closed** by the later REA/Ghidra/doc/artifact work, or
(b) **Decided** — resolved by an explicit Open* design decision so implementation is not blocked,
with the note whether behaviour parity with the original is required. Items needing the original
running (no static evidence possible) are marked **Lab-only** and excluded from v1 acceptance.

## Wirecast → project OpenStage

| ID | Topic | Status | Closure / decision |
|---|---|---|---|
| WC-Q-01 | `127.0.0.1:7272` listener | Decided (out of v1) | Internal-only helper; OpenStage exposes no such port in v1. Revisit only if a black-box capture shows a documented integration. |
| WC-Q-02 | `/api/v1/stats*.json`, `legend.json` schema | Decided (updated 2026-12-19) | Path names kept. `GET /api/v1/stats.json` without `args` keeps the OpenStage-owned object document; with `args=<URL-encoded JSON object>` it and `GET /api/v1/stats/legend.json` return the recovered specimen shapes (`{id,time_span_usec,points,units,range_max}` array; `{system,outputs,names}` object) populated from OpenStage's own real per-request metric samples (documented in `docs/http-api.md`). |
| WC-Q-09 | `api/v1/state/{latency,streaming,speedtest}` member lists | Partially closed (handlers, routes, `sessionId`/`sessionKey`, QPC stamps verified) / Decided | OpenStage defines its own JSON member sets; speedtest is served locally against the configured relay endpoint (no Telestream cloud). |
| WC-Q-03 | `AssetCount` / `AssetByIndex` | Decided (inferred) | Implement `AssetCount() As Int` and `AssetByIndex(index As Int) As Object`, 1-based like `DocumentByIndex`; flagged as inferred for later parity check. |
| WC-Q-04 | full `.wcst` / `.wcstset` / `.wcstrec` | Decided | Parse/emit the observed v4 subset (document/assets/shots/events/veil_graphic) and **preserve unknown elements/attributes verbatim** on round-trip. `.wcstset` uses OpenStage's own JSON settings schema; `.wcstrec` is unrecognised input → error. |
| WC-Q-05 | preference storage | Decided | `%APPDATA%\OpenStage\settings.json` (own store). No compatibility requirement. |
| WC-Q-06 | Widget SDK host bridge | Decided | OpenStage defines its own JS bridge (`window.openstage` settings/applicationInfo/listings/stats), modelled on the observed function names in `widget.js`/`settings.js`. |
| WC-Q-07 | `page_msd` / `page_advanced` enums, destination dialog semantics | Decided | Controls from `wirecast-prefs-titles.tsv` are implemented with documented defaults; destination dialog fields are OpenStage-owned |
| WC-Q-08 | command name → handler registration list | Closed (mechanism) / Decided (list, updated 2026-12-19) | Mechanism verified: FNV-1a-64 open-addressed hash table in `eva.dll` (`eGlass::CallHandlerForCommand`); OpenStage preloads all 679 Appendix A `cmd_*` identifiers (`src/commands_list.rs`) into an equivalent name→handler registry, binds core transport/UI commands to real document/playback/output state, accepts the rest as recorded no-ops, and exposes `GET /api/v1/commands` + `POST /api/v1/actions/command`. |
| WC-Q-10 | `wirecast://<rest>` grammar | Decided (updated 2026-12-19, OSS) | Dispatch both the compatibility scheme `wirecast://<command>[?params]` and own `openstage://<command>[?params]` through the preloaded command registry; unknown commands/URIs are ignored without crashing. Licence URI schemes (`wirecast-license://`, `openstage-license://`) and licence command handling were removed from this OSS build. |
| new | transitions/stinger timeline, virtual sets `.pne`/`.lws`, filters/DSP, multistream relay, crash-recovery file, updater | Decided | Own documented formats/algorithms; visual/DSP parity is by black-box tolerance only. `.CUBE` loading follows Adobe Cube LUT spec. |
| new | embedded vendor licence/activation crypto | Out of scope (OSS) | OpenStage is a fully open-source build: no product licensing, activation, licence settings fields, licence URI schemes or licence UI; only the repository's Apache-2.0 `LICENSE` applies. |

## Switch → project OpenSight

| ID | Topic | Status | Closure / decision |
|---|---|---|---|
| SW-ENGINE-01…06 | Engine command set, dispatch, JSON keys, lifecycle | **Closed** (REA/Ghidra native report `evidence/switch-engine-native-findings.md`, spec §9.1) | Implemented literally in OpenSight's Engine module (see tests S-23…S-30). |
| SW-01 | binary WS frames, audio-stream sender lambdas, low-level playback semantics | Decided (v2) | v1 implements text protocol only; binary frames & audio streaming deferred; playback constants interpreted from command names (documented). |
| SW-02 | prefs / recent-files storage | Decided | `%APPDATA%\OpenSight\prefs.json` + `recent.json`. |
| SW-03 | URL → XML task schema | Decided | No XML tasks; accept `switch://open?file=<urlencoded path>` and `switch-license://…` → own licence UI. |
| SW-04 | Analysis window detectors | Decided | Pluggable analysis provider API; v1 ships basic container/stream sanity checks (missing-subtitle, timecode discontinuity). |
| SW-05 | per-format editable field matrix | Decided | v1 editable: container metadata, video display/crop/clean-aperture fields, timecode, chapters, flags, subtitle text sidecars; per-container matrix in OpenSight docs. |
| SW-06 | advanced export option lists/defaults, iTunes validation | Decided | Own documented presets/defaults; iTunes packaging deferred with clear "not supported" message. |
| SW-07 | HDR tone-mapping/exposure math, scopes math, loudness, teletext/V-chip/XDS, growing-file heuristic | Decided | Standards-based: ITU-R BT.2390/2408 tone mapping, BS.1770-4 loudness, EBU R128, standard waveform/vectorscope; 30 s EOF idle heuristic per spec. Parity tolerance = visual/measurement tolerance tests. |

## Lightspeed Live Capture → project OpenCapture

| ID | Topic | Status | Closure / decision |
|---|---|---|---|
| LC-01 | Live Source / Live Capture / Vantage REST schemas | Decided | OpenCapture publishes its own OpenAPI 3.1 contract (`/help/index.html` lists it) with the documented port defaults (15000, 17000, 19000, Action port). A Vantage interop adapter is separate/optional. |
| LC-02 | internals of MSI payloads inside the Burn attached container | Closed for scope | Manifest-level inventory is sufficient for parity (names/sizes/roles in §7d). OpenCapture ships its own MSI/Burn bundle; no payload unpacking needed. |
| LC-03 | SNMP transport config | Decided | v2c community + v3 USM, traps configurable in settings; MIB objects/OIDs exactly as `capture-snmp-mib-objects.tsv`. |
| LC-04 | source-field enums (timecode source), SRT tuning defaults | Decided (corrected 2026-12-18) | Docs print SRT Buffer default **120 MB** (120,000,000 B), 1472-byte packet rule, flow-control example 81920 packets; latency/AES-key-length defaults not printed. OpenCapture defaults: buffer 120,000,000 B, flow_control 81,920 packets, latency 120 ms (own). Timecode enums per source (SDI: Source/Computer Clock/None/Analog LTC/RS422; TS/RTMP/SRT/NDI: Source/Computer Clock/None; ST2110: Source/Computer Timecode/None). |
| LC-05 | per-container encoder matrices | Decided | v1 matrix documented per output container (ProRes/MXF/MP4/TS/FFV1/HLS/DASH/Mimir); number values are OpenCapture defaults. |
| LC-06 | Capture action panel full control set, Cue Mode, Restrict-Input | Decided | Implement fields from `capture-doc-fields.tsv`; Cue Mode default Disabled; Restrict-Input per documented behaviour. |
| LC-07 | CalDAV creds, Web Service trigger schema, DAI full schema | Decided | CalDAV: URL+credentials+calendar; Web Service: OpenAPI endpoint; DAI rules XML per documented example + segmentation fields. |
| LC-08 | Vantage Workflow XML / DB schema | Decided | OpenCapture uses its own JSON workflow document (actions=Capture/Tape/Push/Deploy); no Vantage DB dependency. |
| LC-09 | Burn attached-container byte extraction | Closed for scope | Not needed for reimplementation. |

## Cross-cutting
| Topic | Decision |
|---|---|
| Naming | OpenSight (Switch-class media player/inspector/converter), OpenStage (Wirecast-class live production/streaming), OpenCapture (Lightspeed Live Capture-class capture suite). |
| Licence | Code Apache-2.0; specs CC-BY-4.0; own brand/trademarks; no Telestream assets or marks. |
| Codec policy | Open containers/codecs native; patent-encumbered codecs via optional runtime FFmpeg/GStreamer bridge; README carries patent caveat. |

## Bundled suite addendum (40/50)

Scope (2026-12-18): Live Source 3.3.0.813 (`40-*`, `LS-*`) and Live Stream 3.1.7.17 (`50-*`,
`LV-*`) are reimplemented inside the single bundled suite **OpenCapture** (together with Lightspeed
Live Capture, `30-*`), not as separate deliverables. Bundle decision: one repository, one
installer/bundle, one shared persistence service, one shared codec/media policy.

| ID | Topic | Status | Closure / decision |
|---|---|---|---|
| LS-Q-01 | `SourceService` / `LiveSource` web app REST/HTTP endpoints, ports, auth | Open `[U]` | No decision yet; candidate alignment with LC-01 (OpenCapture-published OpenAPI contract). Needs REA/runtime pass. |
| LS-Q-02 | etcd keyspace, prefixes, object schema | Open `[U]` | LS-PERSIST-01 already requires an own schema; parity not required. Final schema documented by OpenCapture. |
| LS-Q-03 | `SourceService.exe.config` full schema (logging, ports, etcd endpoints, accounts) | Open `[U]` | Not examined beyond name/size in the MSI File table. |
| LS-Q-04 | Media source model and field lists (SDI / TS / RTMP / SRT / NDI / ST 2110) | Open `[U]` | Only the service description “Provides media sources for Telestream Live Services.” is known. |
| LS-Q-05 | SNMP objects for Live Source (shared Live MIB?) | Open `[U]` | `Telestream-Live-Mib.mib` ships in Live Stream; Live Source usage unverified. |
| LS-Q-06 | Roles of `SourcePathCleaner.exe` (4,608 B) and `SystemRestarter.exe` (5,120 B) in the Burn bundle | Open `[U]` | Listed in `livesource-bundle-payloads.tsv`; behaviour unknown. |
| LS-Q-07 | `wwwroot` page inventory and localization | Open `[U]` | Recorded as directory layout only (`40-*` §3). |
| LS-Q-08 | Shared persistence contract between Live Source and Live Stream | Open `[U]` | Both install `Persistence.dll`/`PersistenceEtcd.dll` with property `PersistenceServiceName` = “Telestream Live Persistence Service”. |
| LV-Q-01 | REST/HTTP/gRPC endpoints, ports, protobuf services and messages | Open `[U]` | No `.proto` recovered; LV-IPC-01 requires our own published contract. |
| LV-Q-02 | `LiveService.exe.config` full schema | Open `[U]` | Not examined. |
| LV-Q-03 | etcd keyspace and persistence schema | Open `[U]` | Same open item as LS-Q-02 / LS-Q-08. |
| LV-Q-04 | Channel/program/encode worker job model and CLI arguments | Open `[U]` | Worker config files listed in `50-*` §2 only. |
| LV-Q-05 | Output/destination model (S3 push/deploy, streaming protocols, MIME types) | Open `[U]` | Inferred from `AWSSDK.S3`/`Grpc.Core` presence only. |
| LV-Q-06 | `Telestream-Live-Mib.mib` object/trap inventory | Open `[U]` (partially informed) | MIB (14,541 B) ships in the MSI; parallel stream captured 36 object rows in `evidence/livestream-mib-objects.tsv` — trap model and spec integration still pending. |
| LV-Q-07 | Web UI (if any) and `Live\documents` / `Live\scripts` roles | Open `[U]` | Assets listed by name only. |
| LV-Q-08 | Relationship to Live Source discovery and to the Capture bundle wiring | Open `[U]` | Shared persistence service name observed; wiring unresolved. |

Cross-references: requirement IDs `LS-*` (`40-*` §4) and `LV-*` (`50-*` §3); acceptance tests
`B-01…B-12` (`90-*` §F); evidence `evidence/livesource-bundle-*.tsv`,
`evidence/livesource-msi/*.tsv`, `evidence/livestream-msi/*.tsv`; QA `evidence/evidence-qa-report.md`.
Test-plan references are still missing for `LS-UNINST-01`, `LV-LIC-01` and `LV-UNINST-01`.

Evidence status note (2026-12-18 22:11:44 snapshot): `evidence/evidence-qa-report.md` validates
92/92 TSVs; parallel streams also added `livesource-catalog.tsv`, `livestream-catalog.tsv`,
`livestream-mib-objects.tsv`, `livestream-settings-identifiers.tsv`, `livesource-extract-summary.md`
and `livestream-extract-summary.md`. These were arriving while this addendum was written and do not
yet close any `LS-Q`/`LV-Q` row above; the specs (`40-*`/`50-*`) remain the owners of the answers.

### Update — 2026-12-18 RE pass status changes

| ID | New status | Evidence |
|---|---|---|
| WC-Q-02 / WC-Q-09 | Partially closed: `/api/v1/stats.json` + `legend.json` polled every 1000 ms, schema `{id,time_span_usec[3],points,range_max}` / `{system,outputs,names}`; `streaming` has `sessionId`/`sessionKey`; latency/speedtest member lists still open | wirecast-automation-findings.md, wirecast-native-strings.md |
| WC-Q-03 | Closed (static): Document members, 1-based via `wirecast_missing_assets.pl`; signature pages absent | wirecast-doc-schema.md, wirecast-scriptdocs-api.tsv |
| WC-Q-04 | Partially closed: observed `.wcst` vocabulary (40 elements / 49 attributes); `.wcstset` registered text/plain; no samples for `.wcstset`/`.wcstrec` | wirecast-doc-schema.md |
| WC-Q-06 / WC-Q-08 / WC-Q-10 | Partially closed: host bridge commands (`apply_widget_settings`, `selectSystemFont`, `hostAppCallback`); 679 `cmd_*` tokens; `wirecast-license://<payload>` construction + DDE forms; full grammar open | wirecast-automation-findings.md, wirecast-native-strings.md |
| SW-Q-01 / SW-Q-03 | Closed (native): binary WS ignore-payload/outgoing frame format; `<open>/<close>/<server>/<license>` XML task attributes | switch-native-gaps.md |
| SW-Q-04 | Decision superseded: no literal missing-subtitle / timecode-discontinuity detector in payload; analysis table = Conflicts bound to AnalysisDataController (20 conflict IDs). OpenSight's own v1 checks remain an own decision | switch-export-analysis-gaps.md |
| SW-Q-05 / SW-Q-06 / SW-Q-07 | Partially closed: editable candidates table, editability flags, codec lists, 9 iTunes profiles/69 validation strings, HLSL HDR formulas (ST.2084/HLG + Reinhard), BS.1770 modes, teletext/XDS vocabulary; numeric defaults and runtime matrices still open | switch-export-analysis-gaps.md |
| LC-01 / LC-03 / LC-04 / LC-06 / LC-07 | Partially closed; SNMP object model verified (26 symbols, root 47445); no transport config; no REST schemas; SRT corrected above | capture-api-snmp-findings.md, capture-api-port-gaps.md |
| LC-02 / LC-09 | Closed for scope (manifest/installer tables + carved payloads + inner MSIs) | capture-installers-components.md, capture-componentpacs-summary.md |
| LS-Q-01..LS-Q-04, LS-Q-07 | Partially/fully informed by LS1-LS3 (8084 WS apps, 15000/8090 REST, etcd keyspace, SourceType enum, no NDI, hard-coded English UI) | 40-* addendum, livesource-*.md/tsv |
| LV-Q-01..LV-Q-08 | Partially/fully informed by LV1-LV3 (ports, etcd-only gRPC, WCF workers, 79 REST routes, 157 WS commands, MIB 36 defs, SPA/docs) | 50-* addendum, livestream-*.md/tsv |

### Addendum 2 — 2026-12-19 schema pass (G1-G5)

- LV-Q-01/02/04/05: advanced by G2 — 79 REST routes with bindings/params/returns, 696 DTO fields,
  148 enums/1,017 values, 157 WS commands with envelope/data shapes, 133/157 handler mapping, 1,105
  config identifiers (evidence/livestream-*-schemas.tsv, -dto-*, -ws-*, -config-identifiers.tsv).
- Other G1-G5 outputs are recorded in the respective spec addenda and evidence files listed in
  evidence/evidence-qa-report.md and evidence/RE-2026-12-18-consolidated-findings.md.
- LS-Q-01/04: advanced by G3 — 23 REST methods with signatures/bindings/returns, 73 WS wire
  commands with payloads/context/response shapes, 1,017 DTO properties over 218 types, SourceType
  + CardType enums, JSON wire overrides (livesource-rest-schemas.tsv, -ws-command-fields.tsv,
  -dto-fields.tsv, -schemas.md).
- SW-05/SW-Q-04: G5 parsed 5,139 CLR types — inspector editability is native DAK.DProperty
  predicates (not managed view-model); conflict record is native 1,048 B (switch-managed-types.tsv,
  switch-managed-inspector.md).
- WC-Q-02/09: G4 recovered the original semantics — `api/v1/state/*` are multistream-API client
  requests (PUT streaming with sessionId/sessionKey -> activeDestinationsIds/failedDestinations;
  POST speedtest -> {length}); stats.json/legend.json local handlers have full args/response
  schemas (time_span_usec[3], points, units, range_max; legend system/outputs/names)
  (wirecast-state-schema.md).
- LC-01: advanced by G1b — capture assemblies expose a 68-command WebSocket JSON protocol (8083 +
  preview WS-media), 246 WCF duplex contract rows (ICaptureRecord/ITapeRecord/ICaptureProgram/IPush/
  ITapeStitch + managers), 9 outbound HTTP calls to Source :15000; no Kestrel/REST servers in the
  nupkg (18000/15000 servers remain outside) (capture-api-routes.tsv, capture-dto-fields.tsv,
  capture-model-types.tsv, capture-api-schemas.md).
- Config defaults (R-Live, 2026-12-19): 512 Live Stream + 479 Live Source default entries
  (ports/thresholds/toggles/paths/templates/constants) recovered from IL into
  livestream-config-defaults.{tsv,md} and livesource-config-defaults.{tsv,md}.
- SW-07 numeric constants (R-SW, 2026-12-19): exact HLSL PQ/HLG/BT.2020->709 matrix, HLG system
  gamma formula 1.2+0.42*log10(Lw/1000), Reinhard, 33-float CPU pool; loudness/scope numeric
  thresholds not literal (switch-runtime-constants.md).
- Wirecast runtime constants (R-WC, 2026-12-19): transition durations 4,000,000/2,000,000/
  1,000,000/333,333/166,666 (us inferred; OpenStage uses ms rounded 4000/2000/1000/333/167);
  fixed_latency_ms default 100 (clamp 50..330); meter ranges -48..+6 / -60..0 dB, peak hold 7.5 s
  (wirecast-runtime-constants.md).
