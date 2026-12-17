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
| WC-Q-02 | `/api/v1/stats*.json`, `legend.json` schema | Decided | Native handlers exist but member lists were not fully paged. OpenStage owns its `/api/v1/stats.json` schema (documented in OpenStage `docs/http-api.md`), keeping the path names. Not a parity requirement. |
| WC-Q-09 | `api/v1/state/{latency,streaming,speedtest}` member lists | Partially closed (handlers, routes, `sessionId`/`sessionKey`, QPC stamps verified) / Decided | OpenStage defines its own JSON member sets; speedtest is served locally against the configured relay endpoint (no Telestream cloud). |
| WC-Q-03 | `AssetCount` / `AssetByIndex` | Decided (inferred) | Implement `AssetCount() As Int` and `AssetByIndex(index As Int) As Object`, 1-based like `DocumentByIndex`; flagged as inferred for later parity check. |
| WC-Q-04 | full `.wcst` / `.wcstset` / `.wcstrec` | Decided | Parse/emit the observed v4 subset (document/assets/shots/events/veil_graphic) and **preserve unknown elements/attributes verbatim** on round-trip. `.wcstset` uses OpenStage's own JSON settings schema; `.wcstrec` is unrecognised input → error. |
| WC-Q-05 | preference storage | Decided | `%APPDATA%\OpenStage\settings.json` (own store). No compatibility requirement. |
| WC-Q-06 | Widget SDK host bridge | Decided | OpenStage defines its own JS bridge (`window.openstage` settings/applicationInfo/listings/stats), modelled on the observed function names in `widget.js`/`settings.js`. |
| WC-Q-07 | `page_msd` / `page_advanced` enums, destination dialog semantics | Decided | Controls from `wirecast-prefs-titles.tsv` are implemented with documented defaults; destination dialog fields are OpenStage-owned |
| WC-Q-08 | command name → handler registration list | Closed (mechanism) / Decided (list) | Mechanism verified: FNV-1a-64 open-addressed hash table in `eva.dll` (`eGlass::CallHandlerForCommand`); OpenStage registers the 172 menu commands (`wirecast-menus.tsv`) into an equivalent name→handler registry. |
| WC-Q-10 | `wirecast://<rest>` grammar | Decided | Dispatch `wirecast://<command>[?params]` to the command registry; unknown → logged, no crash. (Matches observed scheme+strip+dispatch pattern; exact original `<rest>` grammar not decoded.) |
| new | transitions/stinger timeline, virtual sets `.pne`/`.lws`, filters/DSP, multistream relay, crash-recovery file, updater | Decided | Own documented formats/algorithms; visual/DSP parity is by black-box tolerance only. `.CUBE` loading follows Adobe Cube LUT spec. |
| new | embedded vendor licence/activation crypto | Out of scope | OpenStage uses its own licence file format & states (demo/expired/licensed) per spec §10. |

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
| LC-04 | source-field enums (timecode source), SRT tuning defaults | Decided | Defaults documented in OpenCapture config reference (e.g. SRT latency 120 ms, buffer 131072 B, flow control 8192 packets); own enum list based on documented names (Source/Computer Clock/Free Run). |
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
