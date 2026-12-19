# 12 — Wirecast 16.5.6: internal mechanisms and UI/UX flows (companion to 10 & 11)

Sources: static evidence only — `Wirecast.exe`/`wirecastd.exe`/task DLL string tables, `scripts\*.xml`,
`patois` keys, `scriptdocs`, and `tutorial.wcst`. Tags **[O]** observed string/XML, **[D]** documented
by shipped scriptdocs, **[I]** inferred mechanism, **[U]** unknown. Requirement prefix `WC-M-*`.

## 1. Process and module architecture (mechanism)

- **WC-M-01 Main process** `Wirecast.exe`: owns the UI, document/asset/shot model, switching
  and transition engine, output orchestration, automation object, local HTTP server, crash
  recovery, and single-instance command forwarding. Debug menu commands expose internal
  structures by name: **"Pause Master Clock"**, **"Print Event List"**, **"Print Buffer Chain"**,
  **"Print Asset Manager"**, **"Send Hot-plug Event"**, **"Show Frame Drops"** → the runtime is a
  master-clock-driven event/asset pipeline where sources push buffers through a buffer chain
  and shots are driven by an event list. **[O names / I structure]** This matches the `.wcst`
  `<shots><shot><event>…` tree (event_type 4 composition/template → 2 placement → 1 media).
- **WC-M-02 Hosted task processes.** Sources/outputs live in `Tasks\Task<X>\Task<X>.dll` loaded
  into per-task worker processes (crash isolation). Task→host transport is an **in-process
  shared-memory queue + IPC**: strings `pm::SharedMemoryQueueProducer`, `pm::SharedMemory`,
  `SourceCallbacks constructor failed to get in-process memory manager singleton`,
  `Source has outstanding mapping while sending buffer`, `STARTING QUEUE`, `pm::Ipc Listener`,
  `Socket::Connect Failed`, `SharedMemoryQueueProducer: Attempt to use deleted buffer`. Tasks
  post typed state changes to the host (`State changed from: {} to: {}`, `Stale state change`,
  `Fail to schedule the chore!`, `An exception prevented posting the state change`, …). **[O]**
  → Reimplementation: one worker per source/task family, buffer hand-off via shared memory ring
  with sequence numbers, state changes as messages serialized on a task chore thread; never
  block the UI thread on source I/O.
- **WC-M-03 Latency governor (A/V sync).** Strings from `vaTaskAudioRenderer`/`vaTaskManager`:
  `CheckAndAdjustLatency : Video Leads Audio`, `CheckAndAdjustLatency: ExtraAudioDelay`,
  `Latency Add (A): {}`, `Latency Add (V): {}`, `Average Latency {} [target: {}, avg diff: {}]`,
  `Latency Micro Adjustments: {}`, `Latency Micro Adjustment Total Time`, `Task:SetFixedLatencySeconds`,
  `Task:UpdateMaximumLatencySeconds`, `pm::tsrc::set_fixed_latency_seconds`,
  `pm::tsrc::update_maximum_latency_seconds`, pref `fixed_latency_ms` /
  `pref_fixed_latency` (tooltip: "Latency introduced to sources that support latency adjustment.
  Some sources will ignore this value. (50ms …"). Mechanism: every task reports latency; the
  task manager adds fixed/variable latency to audio or video so they agree (video leads ⇒ add
  audio delay) and applies micro-adjustments continuously. **[O names / I algorithm]**
- **WC-M-04 Hardware encode budget.** Strings: "Gear 300 Series supports 1 QuickSync Hardware
  Encode and multiple MOV record-to-disk outputs…", "Gear 400 Series supports 4 simultaneous
  NVENC Hardware Encodes…", "Gear 3 supports 3 simultaneous NVENC Hardware Encodes…".
  The licence/gear tier limits simultaneous hardware-encoder sessions; x264 outputs are not
  hardware-limited. The Output Settings dialog warns per output. **[O]**
- **WC-M-05 Embedded browser.** CEF (`libcef`, `CEFChildProcess.exe`, `chrome_*pak`,
  `resources.pak`) hosts web-page sources, widgets/scoreboard, WebRTC/Rendezvous dashboard,
  welcome/landing and licence/trial pages. Separate `WebView2Loader.dll` + WebView2 prerequisite
  exist for a WebView2-based surface (support/landing). **[O]**
- **WC-M-06 Daemon.** `wirecastd.exe` (x64, `-deadmantimer` token), firewall rule "Wirecast
  Daemon (Install)", no window; exact job **[U]** (likely timed process watchdog/deadman). **[O]**
- **WC-M-07 Virtual devices.** Virtual camera = DirectShow filters `WirecastVirtualCamera.ax`
  (32-bit) + `WirecastVirtualCamera64.ax` registered by MSI `regsvr32`; virtual microphone =
  kernel driver `tsvad.sys` + `tsvad.inf`, installed by `driverman.exe install tsvad.inf *TSVADPCM`
  — note the *I/O control name* `*TSVADPCM` is the install token, audio format PCM. App CLI also
  has `-registerVirtualMicrophone/-unregisterVirtualMicrophone/-registerVirtualCamera/
  -unregisterVirtualCamera` (repair path). **[O]**

## 2. Document, layer, shot and transition mechanisms

- **WC-M-10 Model.** Document holds `assets` (file / shot / veil, with `unique_id`, counters and
  `created_for_layer`), `shots` (event trees) and five master layers (Title, Foreground, Normal,
  Background, Audio). A shot's asset `unique_id` is referenced by events; the `one_quad` template
  marks a single-view scene layout; `obj_*` attrs are numeric canvas-space transforms (pos x,y;
  scale x,y; rotation; draw mode; build-in/out `a,b,c,d`). `ro_media_type` is a read-only media
  4CC id per leaf. Veil title = `veil_graphic` with `input_count`, `area(flow,border)` and
  `text(text_id,text,font_id,color,shadow,name)` children; each input is one text slot, edited
  in the Title config panel (up to 4 lines, justification/font/color, optional max width). **[O]**
- **WC-M-11 Switching state machine.** Per document-layer: `preview_shot_id`, `live_shot_id`,
  `active_shot_id`. `SetActiveShot` = user click (selection); with `AutoLive=0` pressing `Go`
  (`cmd_switch_go`) transitions the layer's preview to live over the active transition (Cut /
  Smooth / Transition 3 → `cmd_switch_1/2/3`; speed in `TransitionSpeed`; stinger = animated
  alpha transition with own video/audio clock, `stinger_speed_field`, max-duration validation
  messages). With `AutoLive=1` changes go live immediately (`autolive_on/off` tooltips for Go and
  flipflop; default pref `autoLiveOnByDefault`). `Live/Preview Swap` (`cmd_toggle_flipflop`)
  swaps preview and live of the selected layer. Locks: Lock Main Layers, Lock Preview, Lock Shot
  Editing. **[O/D]**
- **WC-M-12 Playlists.** Shot with `Playlist()=1`; `NextShot/PreviousShot`, Media menu Start/Pause
  all movies, Shuffle Playlist; playlist-next/previous keys; "Switch to Next Shot when Live"
  auto-advance. Playlist editor GUI has duration display. **[O/D]**
- **WC-M-13 Templates/stingers.** Shot templates (`shot_templates.xml`) define multi-input
  layouts per `input` with start/end transforms and optional `virtual_set`; manager logs
  (`vaShotTemplateManager2::CreateTemporaryShotToCreateTemplateFrom …`) show template creation
  duplicates a shot, adds assets, resets placeholders, then stores `<TemplateUUID_>.xml`;
  template library filters custom/default; `Save Current Template`/save as end-state in debug;
  transitions/veil templates as in §11 deep-dive. Stingers: selected stinger name, speed, alpha
  enabled, video & audio clocks, "stinger movie too long" guard. **[O]**
- **WC-M-14 Missing media / relink.** Missing asset ⇒ shot renders `?`; `Missing=1` via API;
  "Automatically reconnect live shots" pref → periodic relink for live inputs; placeholder
  assign/reset menus; crash recovery via `wirecast_check_crash.txt` and doc-load prompt
  (load / don't load / details). **[O/D]**
- **WC-M-15 Canvas & snapping.** Canvas size presets (same enum as pref: 640×360, 854×480,
  1280×720, 1920×1080, 3840×2160, 640×480, 720×480, 720×576, 1024×576, vertical 720×1280,
  custom); canvas prefs lock aspect ratio / snap layers / snap canvas / Z-rotation controls /
  display rate / green preview border / red live border; layer zoom 50/100/200%; display states
  Live+Preview / Preview only / Live only. **[O]**

## 3. Source pipeline mechanisms (by family)

- **NDI in (`TaskNDISource`)**: init NDIlib, discovery finder scan loop updates source list
  (failure exits scan), per-source receiver with states *Connecting: Started → Using "<name>" →
  Device Connected → Receiving Frames*; on lost connection → reconnect from idle; error state on
  receiver/finder failure; metadata frames parsed as XML (source model name logged); watchdog
  "NDIlib is hung: N reapers"; negative video/audio timestamps rejected. **[O]**
- **SRT in (`TaskSRTSource`)**: connection object configured as caller or listener (remote host
  resolve, remote address/port, caller protocol, local IP/port, listener protocol, listener
  connection timeout, stream ID, passphrase, key length); `Connect:` / `Disconnect:` posted as
  state changes; on connect creates **MPEG-2 TS signal reader** (sync correction disabled),
  video/audio decompressor readers; "*Drop leading P-frame*"; drops frames with no usable
  data / no timestamp / null buffer; state changes posted via chore queue (stale-state guard);
  callbacks push buffers to host via shared-memory queue. **[O]**
- **Webstream (`TaskWebstream`)**: bundles libVLC (`libvlc.dll`+plugins tree) for generic
  network stream playback (RTSP/HTTP/HLS etc.) → treat as VLC-backed decode worker. **[O/I]**
- **Screen/game capture**: `Sources\SourceSDK\LDP` uses `pc-capture.dll` plus injected graphics
  hooks (`hook64x64.exe`, `hook64x86.exe`, `gamehook.dll`, `gamehook64.dll`) — hook-based
  desktop/game frame capture; `game_capture_dictionary.xml` holds known-game profiles. **[O/I]**
- **Audio capture**: WASAPI loopback/mic (`wasapi-capture.dll`), ASIO (`asio-capture.dll`),
  PC system audio (`pc-audio-capture.dll`), each with `device_description.xml` enumerating
  formats (e.g. PCM 48 kHz 16-bit 2 ch). **[O]**
- **Video devices**: DirectShow, Blackmagic, Elgato, Magewell (`LibMWCapture.dll`), Yuan,
  ONVIF IP cameras (discovery pref-gated). Device descriptors list formats/inputs; hot-plug
  events handled by host. **[O/I]**
- **Zoom (`TaskZoomMeeting`)**: full Zoom SDK runtime (own helpers/services, ringtone, language
  packs); join meeting via `cmd_show_join_zoom_meeting_dialog` / `join_zoom_meeting_gui.xml`;
  participants become sources. **[O]**
- **WebRTC / Rendezvous**: `webrtc_d.dll` + `Sources\{webrtc,directwebrtc}`; dashboard window
  (`cmd_webrtc_open_dashboard`), audio mixer for remote guests, session owner/unknown errors
  (`SESSION_OWNERMISMATCH`, `SESSION_UNKNOWN`), chat messages; "Rendezvous" is the product UI
  name (Window menu). **[O]**
- **Other tasks**: QR code generator, Skottie (Lottie titles), SocialMedia (SNS), PluginFinder
  (criteria.xml), SourceSample. **[O]**

## 4. Output pipeline mechanisms

- **WC-M-20 Output object** = `{name, destination(driver+config), encoding preset, audio track
  selection + channel map, location (if file), stream delay s, estimated memory usage, live
  caption transcription toggle, membership in Multistream}`. Encoder presets select container
  and video/audio codecs/bitrates (see `wirecast-presets.tsv`); output start = encode
  composited master frames per destination; recording outputs write files to Location.
- **WC-M-21 RTMP/RTMPS delivery**: queue monitoring logs (`RTMP [{}] Queue length: Video: {}ms,
  Audio: {}ms…`), ready/waiting delay states, connection-lost handling; dynamic destinations
  (`RTMP_dynamic_destination.xml`) fetch platform ingest data via API at start (e.g. Facebook
  `live_events/{}?fields=rtmps_link,stream_key`), error surfaced from platform speed tests.
- **WC-M-22 SRT out** (`SrtOutputController`): H.264 video + AAC audio only, MPEG-TS payload
  (`SrtOutput.ts`), socket tuning (peer idle timeout, send/receive timeouts, stream ID length
  guard), caller loop with per-attempt logging `SRT-OUT: SrtBridgeStream::ConnectSocket:
  Attempt #{}: {} - {} ({})`, states `SRT Out Connecting / Reconnecting / Connected`, rejection
  reasons enumerated (resource, rogue, system, peer, close, peer_version, backlog,
  internal_program_error, unsecure, message_api, rendezvous_cookie, bad_secret, group, timeout,
  congestion, filter, filepath, host_not_found, fallback, key_unsupported, overload, forbidden,
  bad_request), graceful stop signalling end of video/audio, pacing mode, muxer setup guards.
- **WC-M-23 Multistream (cloud relay)**: single upstream stream from Wirecast to the multistream
  service; service fans out to the configured outputs (destinations added in Output Settings
  with "Add to Multistream"); only one Multistream output active at a time; region select,
  status, speed test; server unavailable/rollout states. Endpoints observed:
  `https://multistream.wirecastmultistream.com/api/v1/` (staging host too). Reimplementation:
  own relay or direct-multi-RTMP equivalent; if service parity is required, implement a
  configurable relay protocol (schema not in artifacts).
- **WC-M-24 Recording & snapshot**: independent record-to-disk toggles per output; `Create
  Snapshot` writes still of live output (`LiveSnapshotButton`); snapshots folder pref;
  `Show Recordings` browses outputs; `wm_archive_file_path` archive path token; ISO output
  (Capture Source or Shot, video/audio tracks, multichannel "record additional audio channels"
  = unchecked ⇒ first 2 channels only; bitrate/quality/format), ISO start-all and "Update All
  Replay Shots", replay templates (`cmd_replay_template_*`), abandoned-operation logging.
- **WC-M-25 Captions**: live captions = Speech-to-text (Whisper model in payload) → embedded as
  **CEA-608/CEA-708** in the output stream (checkbox text); plus imported captions via CEF/welcome
  surface text rendering. **[O]**
- **WC-M-26 Local HTTP surface**: loopback server hosting `/pages/welcome/index.html`,
  `/stats/index.html?doc_id={}`, `/api/v1/stats.json`, `/api/v1/stats/legend.json`,
  `/api/v1/state/latency`, `/api/v1/state/speedtest`, `/api/v1/state/streaming`,
  `/oauth2callback*` routes; OAuth callback targets `http://localhost:8789/oauth2callback<provider>`
  for telestream/youtube/vimeo; HTTP handler errors logged with URI/status. Exposed state
  endpoints imply the welcome/stats web UI polls latency, speed-test and streaming state as JSON.
  Exact schemas = WC-Q-02/WC-Q-09. **[O]**

## 5. Automation/IPC mechanics (`scriptdocs` + registry) **[D/O]**

- COM LocalServer32 `Wirecast.exe`; AppID RunAs Interactive User; ProgID `Wirecast.Application`
  → CurVer `.3`; TypeLib GUID = CLSID GUID. Automation clients attach via GetActiveObject to the
  running instance; all calls are marshalled to the main thread and return synchronously.
- `shot_id`: integer unique per Wirecast run; generated on `AddShotWithMedia` (0 on failure);
  `ShotIDByName`/`ShotIDByIndex` return 0 on error; multi-match returns an arbitrary match;
  IDs die with the process.
- Singleton command forwarding: new invocation parses its command line, sends it to the primary
  instance over IPC, waits for a response (failure logged), then exits; `-uri_scheme` string and
  DDE `uri_scheme` topic carry `wirecast://` / `wirecast-license://` URLs.
- API↔UI equivalence: `ActiveShotID` ≡ UI click; `Go()` ≡ Go button for that layer;
  `AutoLive` ≡ AutoLive checkbox; `TransitionSpeed` ≡ menu; `AudioMutedToSpeaker` ≡ master
  audio headphones button; `Broadcast/ArchiveToDisk` ≡ Output menu toggles; `SaveSnapshot` ≡
  Create Snapshot (PNG); menu IDs from `MenuByIndex/Name` invoke the same command table as UI.

## 6. Error handling, recovery and telemetry mechanisms

- Crash recovery tokens and prompts (see 10 spec §4); `Show Frame Drops`, freeze/reconnect logs;
  task exception isolation ("An exception prevented …" series keeps host alive); missing
  media placeholder plus optional live reconnect; NDI/SRT reconnect loops.
- Telemetry: opt-in `pref_analytics` ("Send diagnostic and usage information", Details button)
  — MUST be opt-in in the reimplementation; `event_log_gui`/`user_log` Notifications window.
- Support: "Send Support Information…" (Help), Support Assistant app, snapshot of logs.

## 7. UI/UX flows (walkthroughs)

1. **First launch**: splash/loading frames (`rsrc\loading_wirecast*.png`), optional landing page
   (`pref_show_landing_page`), Welcome window (`cmd_show_welcome_window`), or reopen last doc
   (`pref_open_last_document`). Licence warnings/trial pages appear via embedded browser.
2. **New/Open**: File ▸ New (C+N) or Open (C+O); Import Media (C+S+I) adds files as shots on
   the current layer; Save writes `.wcst` (`Wirecast.Document`, icon -102); Save As sets
   path/name; doc title shows window name used by `DocumentByName`.
3. **Adding a source/shot** (Add Source dialog / layer "+"): search box; category list
   (Favorites, Templates, Video Capture, Audio Capture, Screen Capture, Media Files, Network,
   Overlays, Backgrounds — from `AddSource*.svg`/resource keys); panel lists available
   source/task entries and shot templates; More menu toggles show duplicate/overridden and
   deprecated sources; "Add Media File…" file dialog; "Add Copy" duplicates selected source
   configuration; selection immediately creates a shot (often in preview, not live).
4. **Editing a shot**: double-click or Edit ▸ Edit Shot (C+E) opens `edit_win` ("Edit Shot",
   title key `vam_shot_edit_title`) with per-source settings (device/format/network/URL fields
   from the task's `*_gui.xml`), title config, chroma key, filters; canvas drag handles for
   position/scale/rotation; right-click/rename (C+R)/duplicate (C+D, options dialog)/delete.
5. **Going live**: select layer (Go to layer shortcuts), click the shot to preview, check the
   preview (split view: live left, preview right; display states in Layout menu), press **Go**
   (C+G) or transition slot (C+1/2/3). With AutoLive on, steps collapse (click = live). Watch
   the red border (live) vs green border (preview) on canvas; title bar shows live/preview
   indicators. For playlist shots, Next/Previous advances.
6. **Audio workflow**: Audio Mixer window (C+U) shows strips per live source with L/R meter,
   delay, fader, pan, mute (removes from outputs) and monitor (local monitoring only) + master
   strip and output selectors; Final Mix in Layout toggles master view; Audio Plugin Explorer
   manages effect plugins; Final output selection via Output Settings ▸ audio track + Map.
7. **Output workflow**: Output ▸ Output Settings… (C+Y) → list → Add… → "Select an Output
   Destination" (choose platform/generic/RTMP/SRT/record-to-disk) → More… edits destination
   parameters (e.g. RTMP URL/key, SRT address/port/passphrase/stream-id, file location) →
   pick Encoding preset (groups as in presets: SRT, Twitch, YouTube, Facebook, Vimeo,
   LinkedIn, Azure, Limelight, Flash, QuickTime, Windows Media, MezzanineMOV…) or clone/edit →
   Audio Track Selection + Map → review Bitrate / Estimated memory usage / Stream Delay →
   OK. Then Output ▸ Network Broadcast (C+B) toggles all streaming outputs; Record To Disk
   (C+K) toggles recording outputs; Show Recordings lists files; Create Snapshot (Alt+C) saves
   a PNG; Multi-Viewer output popup lists monitors.
8. **Monitoring**: Window menu opens Encoder Presets, Audio Mixer, Audio Plugin Explorer, PTZ
   Controller, USB Devices, Rendezvous Dashboard (guest/session management), Rendezvous Audio
   Mixer, Download Manager, Notifications; Statistics window (Show Statistics…) displays
   latency/frame stats (fed by state endpoints).
9. **Automation**: Help ▸ Open Scripting Documentation (CHM/HTML scriptdocs) and Show Scripting
   Examples; external scripts attach with `Wirecast.Application`, call Document/Layer/Shot
   methods; `curl` style clients can read `/api/v1/state/*` and `/api/v1/stats*.json` from the
   local host (schemas pending).
10. **Exit**: File ▸ Quit (Win) / Cmd+Q; if recording/broadcasting active, prompts; autosave
    recovery data kept for crash path.

## 7b. REA + Ghidra verified findings (Wirecast.exe, sha256 48de528a…, base 0x140000000) **[O-REA]**

- **Single-instance forwarding / URI scheme dispatch** — `FUN_1402ba7d0` @ `0x1402ba7d0`
  (dossier evidence `ev_424ad609…`, parent `ev_f28d9ee0…`):
  parses the command line with `zCmdLine::Parse` / `zCmdLine::Arg_AsString`; if another
  instance owns the single-instance object (window handle found), it logs
  `sending commandline to primary instance: '{}'` and executes
  `AVar2 = GlobalAddAtomA(commandline_cstr)` then
  `BroadcastSystemMessageExA(0x23, &info, *(UINT*)(param_2+0x10), (WPARAM)AVar2, 0, &BSMINFO)`.
  dwFlags `0x23` = `BSF_QUERY | BSF_SENDNOTIFYMESSAGE | BSF_FORCEIFHUNG`; the message id is
  the app's registered broadcast message, `wParam` is the global atom holding the command
  line, `lParam` a `BSMINFO` that receives the answering window handle. If the call returns 0
  or no window answered → logs `failed to receive response from primary instance`.
  The `-uri_scheme` literal is located and the next argument extracted as a string
  (`zCmdLine::Arg_AsString`) for the same forwarding path. Earlier branch builds/uses the
  URI-scheme argument (context at pseudocode line ~95). IPC mechanism is therefore
  **atom + broadcast window message** (not a socket/named pipe); the primary receives the
  command line text itself via `GlobalGetAtomName`-style lookup and dispatches it (including
  `-uri_scheme` URLs).
- **Local HTTP state endpoints** — three route literals are each referenced from a distinct
  handler function that builds JSON with **nlohmann::json** (`basic_json` symbols visible in
  the decompilation):
  - `api/v1/state/latency` string @ `0x140939420` → handler `FUN_140493e60` @ `0x140493e60`
    (evidence `ev_aa62363e…` / parent `ev_a0f0eae3…`): logs/queries a QPC timestamp
    (`_Query_perf_frequency`, `_Query_perf_counter` normalised to nanoseconds), builds a
    JSON object (lambda `_Func_impl_no_alloc<lambda_9e4d53ad…, void, int, nlohmann::basic_json const&>`),
    calls helper `FUN_1404936f0(…, "api/v1/state/latency")` and then response helpers
    `FUN_1404954b0`, `FUN_140495740`; other callees `FUN_1404936f0`, `FUN_14007d080`,
    `FUN_1407fc198` (allocator), `zRecord` (body/response record).
  - `api/v1/state/speedtest` string @ `0x140939408` → call site `0x140494288`.
  - `api/v1/state/streaming` string @ `0x140939438` → call site `0x14049398d`.
  All three sit in the 0x140493xxx–0x140494xxx region, i.e. one state-endpoint module;
  handlers emit JSON built dynamically (no literal JSON templates at the route strings).
  The handlers are invoked by the internal HTTP server (the same server that logs
  `HTTP Server:` / `/pages`, `/stats/*`, `/api/v1/stats*.json`, `/oauth2callback*$` routes;
  `/stats/*` route string @ `0x140926ba0` referenced at `0x140379cfc`).
- **OAuth callback base URLs**: `http://localhost:8789/oauth2callbacktelestream`
  @ `0x1408d2770` (refs `0x1402b3710`, `0x1402b699d`), `…/oauth2callbackyoutube` @ `0x1408d7ef0`
  (refs `0x1404bda23`, `0x1404c1b60`), `…/oauth2callbackvimeo` @ `0x1408d8030` (refs
  `0x1404be6dd`, `0x1404c12b5`), and a generic `http://localhost/oauth2callback`
  (@ `0x1408d80a0`, @ `0x140901618`) — implemented in the platform-auth modules near
  0x1404bdxxx–0x1404c1xxx.
- **Latency governor logging**: `vaTaskAudioRenderer: Latency Add (A): {:1.2f}s, Total: {:1.2f}s`
  @ `0x14094fa10`, `…CheckAndAdjustLatency : Video Leads Audio {:1.2f}` @ `0x14094fc30`,
  `…CheckAndAdjustLatency: ExtraAudioDelay {:1.2f}` @ `0x14094fc80`,
  `vaTaskManager: Latency Add (V): {:1.2f}s, Total: {:1.2f}s` @ `0x140955940`.
  The *logger* helpers (`FUN_1405e9800`, `FUN_14063b310`, and their fmt lambdas at
  `0x140880760`, `0x1408801f0`, `0x140889b30`, `0x1405e8f30`) only format via `fmt::v9::vformat`
  and write through a virtual sink; the arithmetic lives in the callers that reference the
  lambda vftables stored at `0x140c76ae4` / `0x140889…` data (cross-reference the vftable
  slots to reach the adjustment code).
- **Task latency setters**: symbol names seen in the earlier string sweep
  `pm::tsrc::set_fixed_latency_seconds`, `pm::tsrc::update_maximum_latency_seconds`,
  `Task:SetFixedLatencySeconds`, `Task:UpdateMaximumLatencySeconds`, and log strings
  `vaTaskAudioRenderer::CheckAndAdjustLatency : Video Leads Audio`,
  `Latency Add (A/V)`, `Average Latency … [target: …, avg diff: …]`,
  `Latency Micro Adjustments: {}` confirm the closed-loop design in §1 (WC-M-03): each task
  reports latency, the task manager adds A/V latency so the pair converges on the target
  (`fixed_latency_ms` pref) and applies micro-adjustments continuously.

## 7c. REA + Ghidra verified findings, batch 2

- **`api/v1/state/streaming` handler** — `FUN_1404938a0` @ `0x1404938a0` (call site
  `0x14049398d`): builds its JSON response with literal keys **`sessionId`** and **`sessionKey`**
  (plus the route string `api/v1/state/streaming` stored via `FUN_14001f8f0`), then emits via
  `FUN_1404954b0` / `FUN_140495740` (same response helpers as the latency handler), with
  `FUN_140080fc0`, `FUN_14007b940`, `FUN_140088e60`, `FUN_14007d080`, `FUN_1404936f0`,
  `FUN_1407fc198` (heap) and `zRecord`. Interpretation: the state feed exposes the active
  streaming **session credentials** (id/key) that the local web UI / speed-test path uses — the
  speed-test handler forwards them toward the multistream service.
- **`api/v1/state/speedtest` handler** — `FUN_1404941d0` @ `0x1404941d0` (call site
  `0x140494288`): references **`Content-Type`** and constructs HTTP records (`zRecord::SetString`,
  `FUN_1400e9ec0`, `FUN_14001e8a0`, `FUN_1404936f0`), i.e. a proxying/forwarding HTTP response
  shaped around the speed-test call, not a local computation.
- **SRT output controller** (functions around `0x140199500`–`0x1401a2900`):
  - `FUN_1401a2450` @ `0x1401a2450` (71 lines): locks a mutex (`LOCK`/`UNLOCK`), reads QPC time
    (`_Query_perf_frequency`/`_Query_perf_counter`), broadcasts on a condition variable
    (`_Cnd_do_broadcast_at_thread_exit`) while polling `FUN_140198360`; logs **`SRT Out Connecting`**
    (string @ `0x140907c20`, xref `0x1401a24a6`) — a **state-waiter** that blocks/polls until the
    SRT bridge reaches connected/terminal state or timeout. `SRT Out Reconnecting` string
    @ `0x140907e20` (xref `0x1401a2679`) sits in the sibling state path.
  - `FUN_140199500` @ `0x140199500` (403 lines) = `SrtOutput::Stop`: uses
    `Telestream::Dib::Result`/`ResultOK` status checks, 6× lock/unlock, a timed polling loop
    (QPC), calls `FUN_14019f0b0`, `FUN_140195200`, `FUN_1401a0df0`; error strings
    `SrtOutput::Stop: Unable to signal end of video.` / `… audio.`; on timeout it uses the key
    `p_srt_out_too_long_to_close_severing_connection` and `p_srt_out_disconnected` → after a
    close timeout it **severs the connection** rather than hanging shutdown.
  - `FUN_1401a2780` @ `0x1401a2780` (69 lines) = SRT cleanup: logs **`SRT Cleanup`**; checks
    `Dib::Result` from `FUN_140195200`; on failure logs
    `SrtOutput::Stop: Unable to properly end container writer.`; releases the container
    object via `Telestream::Dib::CObject::Release` (and calls `FUN_1407d3130` state notifier) —
    container-writer teardown is a separate final step after stream close signalling.
- **State-endpoint response shape (inferred from evidence)**: handlers receive a request
  (`param_2`), call route-keyed helper `FUN_1404936f0(route)`, build a JSON object/body, store it
  in a `zRecord`, and pass it to the response emitter `FUN_1404954b0`/`FUN_140495740`. The
  latency handler additionally stamps a monotonic-latency measurement from the QPC clock
  (nanosecond-normalised). Exact JSON member lists for latency/speedtest remain to be recovered
  by paging the nlohmann::json set-item calls in the retained dossiers.

## 7d. REA + Ghidra verified findings, batch 3 (command-line parser & licence URL)

- **Primary command-line parser** — `FUN_1402c5440` @ `0x1402c5440` (334 lines). It is the
  counterpart of the forwarding function (§7b): the primary instance parses its own command line
  with the full set of observed tokens, all found as literals in this function:
  `-uri_scheme` (@`0x140919a48`, parsed with `zCmdLine::Arg_AsString`), `-OpenEmptyDocument`,
  `-DisableLoadingDynamicDestinations`, `-DisableNetworkDeviceDiscovery`, `-testaffiliate`,
  `-restartmiconbroadcast` (with log `ignoring commandline option: -restartmiconbroadcast`),
  `-systemdeviceblackmagic`, `-TSLicenseSDKServerDomain`, `-TSLicenseSDKServerVerboseLogging`,
  `-Embedding`. When no `-uri_scheme` value is present the parser falls back to a positional
  argument (`zCmdLine::Arg_IdxAsString`), i.e. the file-path operand used by shell "Open"/drag.
  So the effective grammar is: `Wirecast.exe [switches] [-uri_scheme <url>] [<path>]`; unknown
  switches are ignored. (The licence-related switches feed the licensing SDK and are out of
  scope for reimplementation.)
- **`wirecast-license://` handling** — `FUN_1406a6210` @ `0x1406a6210` (667 lines, licensing/web
  store module): contains literals `Wirecast`, `.PreferencePane`, `cws.telestream.net`,
  `TSLicenseSDKServerDomain`, `wirecast-license`, and builds the web-store URL
  `/LicensePurchaseService/v3?serialNumber=…&product=…&productVersion=…&platform=…&apiVersion=…&purchaseSource=…`
  followed by log `Opening web store URL: {}\n`. Behaviour to note only at the interface level:
  the `wirecast-license://` URL is consumed by the licensing layer, which can open the store's
  purchase/renewal page in the external browser; the scheme must be accepted and routed to the
  app's own licence UI, not crash if the payload is unknown. (No Telestream licensing protocol
  is to be reproduced.)
- **Mechanism summary for single-instance/IPC**: launcher path = `FUN_1402c5440` (parse) →
  if needed `FUN_1402ba7d0` (GlobalAddAtomA + BroadcastSystemMessageExA(0x23) to the primary) →
  primary's registered message handler reads the atom text and re-enters its own command-line
  parser / URL dispatcher. Unknown-token policy: logged/ignored; `-uri_scheme` argument is
  mandatory-valued when the switch is present; positional path remains supported.

## 7e. REA + Ghidra verified findings, batch 4 — URL scheme dispatch (eva.dll)

Session switched to `eva.dll` (1,676,800 B, sha256 `6d8a10316a9afa71aaedee1187c5947ec2d8a0c63ab7a1f896475712d72cd2ba`;
the implementation module imported by `Wirecast.exe` as `EVA.DLL::eURLSchemeUtils::…`).

- `eURLSchemeUtils::HandleURLCommand(url, windowManager)` (67 lines): string-prefix compare against
  **`wirecast://`** (literal @ eva.dll `0x1801060d0`) → calls
  `eURLSchemeUtils::HandleScriptingURLCommand`; else prefix **`wirecast-license://`**
  (@ `0x1801060e0`) → calls `eURLSchemeUtils::HandleLicenseURLCommand`; otherwise logs and returns.
  So the two registered shell protocols map 1:1 to two internal URL handlers.
- `eURLSchemeUtils::HandleLicenseURLCommand` (152 lines): builds/uses the UI command string
  **`cmd_install_license_`** (posts it to the window/command dispatcher) — i.e. the
  `wirecast-license://` URL is turned into a `cmd_install_license_…` command of the app's
  command system (consistent with §7d's licensing layer; no Telestream licence crypto is reproduced).
- `eURLSchemeUtils::HandleScriptingURLCommand` (359 lines): locates the substring `"://"`
  (`FUN_180035190(haystack, len, 0, "://", 3)`), strips the scheme+separator, then resolves/dispatches
  the remainder through a command/scripting registry (self-recursive paths; helper literature a
  3-char literal and several map/vector lookups). Net behaviour: `wirecast://<rest>` is a
  **scripting/command URL** — the part after `://` addresses an internal command/script entry and
  is executed through the same command system as menu/API commands. Exact `<rest>` grammar
  (command name vs. script path vs. parameters) was not fully decoded (the string is not a literal
  table; it comes from the command registry at runtime) → recorded as WC-Q-10.
- Additional literals found in eva.dll (app-data / state locations): `WirecastCache`,
  `Wirecast Shot Templates`, `C:\Users\Public\Documents\Wirecast\VirtualSets\`,
  `net.telestream.wirecast` (AppUserModelID/registry id) — i.e. shared Public Documents folders
  for virtual sets, shot templates and cache.

## 7f. REA + Ghidra verified findings, batch 5 — EVA command registry (how `cmd_*` commands dispatch)

In `eva.dll` (same session as §7e), REA symbol search shows a classic string-keyed command
registry on the UI layer (`eGlass`): `eGlass::AddCommand` (overloads taking `std::function<void()>`
and `std::function<void(const char*)>`, plus `eGlassView::AddCommand` and
`eGlass::AddInt32Command(name, std::function<void(int)>)`), `eGlass::CallHandlerForCommand(name)`,
`eGlass::MatchCommandPrefix`, `eGlass::TriggerCommand`, `eGlass::Menu_FindByCommand(name)`,
`eGlass::SetPopupByCommand`, and menu records `eMenuRecord::Command/SetCommand/ItemCommand/
SetItemCommand/RemoveItemByCommand`.

Decompilation of `eGlass::CallHandlerForCommand` (208 lines) shows the lookup implementation:
- command string (const char*) is copied into a std::string, then hashed with **FNV-1a 64-bit**
  (`offset basis 0xcbf29ce484222325`, `prime 0x100000001b3`, bytewise XOR then multiply);
- bucket index = `hash & *(uint64*)(this + 0x60)` (table is a power-of-two open-addressed bucket
  array at `*(this + 0x48)`; each node ~0x20 bytes holding the key std::string and the handler
  object; iteration stops at the sentinel stored at `*(this + 0x38)`);
- collisions probe linearly, comparing key lengths and `memcmp` the full command string;
- on match it invokes the stored callable (std::function-like) with the command context.

So: **UI/automation commands such as `cmd_switch_go`, `cmd_toggle_autolive`,
`cmd_open_broadcast_settings`, `cmd_show_inspector_*`, `cmd_install_license_*` are string names
registered into per-Glass hash tables (FNV-1a64) and invoked by name**; menu items and the URL
scheme (`HandleScriptingURLCommand`, §7e) ultimately call through this same command registry.
This is also the path by which `eApp::HandleCommand` (UIApplication virtual) and menu records route
clicks/key-bindings to actions. Implementers can reproduce the same registry pattern (name →
handler; prefix matching for popup/dynamic commands such as `cmd_replay_template_%d`, `cmd_switch_*`).

Note: exact registration lists (which `cmd_*` maps to which handler) live across the UI code and
the `wirecast.xml` resource references; the name-based lookup itself is generic.

## 8. Mechanism-fidelity requirements (add to test plan)

- **WC-M-01**: Source workers isolated per task; killing one worker must not crash the main app
  — the source shows lost/error and auto-reconnects where applicable (NDI/SRT).
- **WC-M-02**: AutoLive=0: selecting shot must not alter live output; Go transitions only the
  addressed layer; AutoLive=1: selection applies immediately. Flip/flop swaps per layer.
- **WC-M-03**: Latency governor: with synthetic task reports (video ahead of audio by 100 ms,
  target latency configured), audio delay is increased so drift converges inside target and
  micro-adjustments do not cause audible clicks (measure PTS drift over 10 min ≤ 1 frame).
- **WC-M-04**: Hardware-encode concurrency limits per tier enforced in Output Settings with the
  documented capacity text; software (x264) outputs unaffected.
- **WC-M-05**: SRT output: unsupported codecs rejected ("Only H.264 is supported for SRT" /
  "Only AAC is supported"), MPEG-TS playable, attempt/rejection state machine observable in
  logs, clean stop flushes stream. SRT input: connecting/receiving/drop-leading-P-frame
  behaviour; forged/stale state changes ignored.
- **WC-M-06**: NDI in/out: state transitions Connecting→Device Connected→Receiving Frames,
  reconnect after source restart, output discontinuity timestamp guard no crash.
- **WC-M-07**: ISO, replay template flow, snapshot PNG, recording toggles, multistream single
  active output rule, captions transcription embed CEA-608/708 present in TS output.
- **WC-M-08**: HTTP state/stats endpoints exist at loopback with documented paths; OAuth
  callbacks accepted on localhost:8789; welcome page served.

## 9. Addendum — 2026-12-18 native string pass (W4, W5)

See `evidence/wirecast-native-strings.md` (679 cmd_* tokens, section 9 deltas D1-D19) for full detail.
- Routes confirmed + `/pages*` bare and prefix, localhost:8789, `127.0.0.1:7272` (role unknown;
  six code xrefs, near Desktop Presenter strings). State handlers: `streaming` references literal
  `sessionId`/`sessionKey`; `latency`/`speedtest` have no member-name literals.
- Multistream/session JSON keys and endpoint templates recovered (controllerUrl, maxActiveSessions,
  rtmpUrl, session/{}/start|stop|destination...); billing/licence endpoints present (not to be called).
- `cmd_*`: 679 unique tokens (671 Wirecast.exe, 20 eva.dll; 8 eva-only) incl. parameterised forms
  (`cmd_show_addsource_dialog?placeholder={}`, `cmd_configure_iso:`). 650 whole-string literals.
- `wirecast://` and `wirecast-license://` prefixes in eva.dll; `wirecast-license://<payload>` is
  concatenated as `cmd_install_license_<payload>`; `ParseURLStringParameters` exists. DDE bridge
  `[open("<path>")]`, `[uri_scheme("<url>")]`, `System` service.
- `wirecastd.exe`: loopback 127.0.0.1 RPC daemon (`-port -guid -task -deadmantimer`, pm::* messages),
  task workers launched with `-name/-port/-task/-guid`, `.net.telestream.pm` shm queue + 33 pm::tsrc::*.
- Recovery: `wirecast_check_crash.txt`, `wcst_temp_docs`, `.wcstrec`, `{0}_{1}.wcst`, `wirecast errors`.
- Updater: `https://www.telestream.net/updater/{}/update-{}.xml?os=win`, 13 pref_update_* keys.
- Telemetry: Snowplow C++ tracker, snowcollector.telestream.net, telestreamAnalytics.db,
  13 Iglu schemas, opt-in dialog keys (replace with own/opt-in or none).
- Prefs paths: legacy Vara `%USERPROFILE%\Application Data\Vara Software\...`,
  `net.telestream.wirecast.xml`, `C:\ProgramData\Telestream\{}.xml`, Roaming/Local AppData
  KnownFolder GUIDs, IconCache thumbnails.
- Open: latency/speedtest JSON members; full wirecast:// grammar; wirecastd RPC schema; 7272 role.

## 10. Addendum 2 — 2026-12-19 state/stats JSON schema (G4)

Evidence: `evidence/wirecast-state-schema.md` (decompiled handlers, addresses, literals).

- Correction: the three `api/v1/state/*` functions are **multistream-API client request senders**
  that build `<base>/api/v1/state/<name>` and send via `cHttpSession`; they are NOT local HTTP
  route handlers. `/api/v1/stats.json` and `/api/v1/stats/legend.json` are genuine local
  `vaHttp::Service` handlers (`vaStatisticsService::Statistics` / `Legend`).
- latency (`0x140493e60`): GET, no request JSON; response JSON not consumed (lambda computes
  elapsed ms and forwards `(status, ms)`); server-side keys unresolved.
- speedtest (`0x1404941d0`): POST with `application/octet-stream` body; response
  `{"length": <int>}` optional (default 0).
- streaming (`0x1404938a0`): PUT request JSON `{"sessionId": <int64>, "sessionKey": "<string>"}`;
  response `{"activeDestinationsIds": [<number>...], "failedDestinations": [{"destinationId":
  <number required>, "lastConnectionError": "<optional string, default empty>"}]}`.
- stats.json (`0x1405bdf40`): query `args` = `{requested_stats_ids[] (strings), time_utc_sec
  (u64, default 0), duration_sec (i32, default 60, 1..86400), resample (u32, default 0xFFFFFFFF),
  doc_id (i64, default 0)}`; response JSON array of `{id, time_span_usec:[t0,t1,1000000],
  points:[[t_usec int64, value double]...], units, range_max int32}`.
- legend.json (`0x1405be550`): query `{doc_id}` only; response `{system:["cpu","memory"],
  outputs:[{id, stats:[ids...]}], names:{id: displayName}}`.
- Also recovered: stat-name switch (`0x1405bd590`), units table (`0x140b976a0`), `"o{}_{}"` stat-id
  format, ISO 4-stat vs live 20-stat maps with Patois keys; static anomaly: possible units-table
  off-by-one for stat ids >= 10.
- OpenStage decision unchanged: our `/api/v1/state/*` + `/api/v1/stats.json` remain OpenStage-owned
  local endpoints with documented member sets (WC-Q-02/09); this evidence documents the original
  multistream client behaviour.
- Open (see evidence §7): U1 server-side latency keys; U2 speedtest length semantics; U3 stats edge
  cases; U4 live-output scope prefix; U5 units off-by-one; U6-U8 4CC PATCH/DELETE, body bridge,
  UI callers.

## 11. Addendum 3 — 2026-12-19 runtime constants (R-WC)

Evidence: `evidence/wirecast-runtime-constants.md` (addresses, float pools, XML references).

- Transition durations (helper `0x1403311f0`, table `.rdata 0x1408d4110`): slowest 4,000,000;
  slow 2,000,000; normal 1,000,000; fast 333,333; fastest 166,666 (inferred microseconds;
  unknown names fall back to normal = 1,000,000). Reverse helper `0x140331120`. OpenStage now
  uses these values rounded to ms (4000/2000/1000/333/167).
- Latency: `fixed_latency_ms` default **100 ms** (clamped 50..330 ms); per-task JSON
  `fixedLatencySeconds` default 0.0 s (clamp 0.0..10.0), `maximumLatencySeconds` default 1.0 s
  (clamp 0.1..10.0), converted to integer µs (x 1,000,000). Audio-renderer CheckAndAdjustLatency:
  adjust threshold 1/120 s (~8.333 ms), warning 0.1 s, "greatly" 600.0, 48 kHz drift constants
  (200/400 thresholds, 0.5 step, ±20->±40 clamp, 16 consecutive-max trigger).
- Audio meters: mixer eAudioMeter range **-48..+6 dB** (6 dB steps); ewAudioMeter defaults
  **-60.0..0.0 dB**, pin_meter=false; ballistics 20*log10(|x|), instant attack, fall 2.0
  normalized/s = 120 dB/s default (108 dB/s for -48..+6), **peak hold 7.5 s**; dB text
  `-INF dB` below floor, `{:<6.2g} dB` if floor <= -10 else `{:<6.2f} dB`.
- `.wcst`: only one sample (`tutorial.wcst`); no playlist/transition/layer elements; sibling
  `p_shot_template_*.xml` (28) give shot/layer template vocabulary (`layer_z_order`,
  `obj_normcrop_lt/rb`, `scaling_mode`, `source_configurations`). No playlist template
  (`playlist_*_gui.xml` only).
- Unresolved: µs explicit annotation; no literal governor "max step" config key; no
  latency/speedtest state JSON members.
