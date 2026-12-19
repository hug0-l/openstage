# 10 — Wirecast 16.5.6 clean-room reimplementation specification

Status: draft 1 (derived from `wirecast-16-5-6.exe` + its NSIS payload + admin-extracted
`Wirecast.msi`; no runtime execution of Wirecast was performed). Confidence tags:
**[O]** observed, **[D]** documented (scriptdocs/shipped text), **[I]** inferred, **[U]** unknown.
Requirement IDs `WC-*` map to tests in `90-conformance-test-plan.md`.

---

## 1. Product identity and scope

- Product: **Wirecast** / **Wirecast Pro** live video production and streaming application.
  Version/package: **16.5.6**, MSI ProductVersion `16.5.6.461`; `Wirecast.exe` FileVersion
  `16.5.6.461`, ProductVersion `16.5.6.461 (892f0a5c)` **[O]**.
- Scope of the reimplementation: a Windows x64 desktop live production program with: a
  multi-layer document model of *shots* built from inputs (capture, files, devices, network,
  web, generative/task sources), a preview/live switching surface with transitions, audio mixer
  and processing, compositing/graphics (veil titles, widgets, virtual sets, LUTs), streaming to
  multiple services (RTMP(S)/Flash family, SRT, NDI, WebRTC and platform-specific destinations),
  local recording/archiving, an OLE Automation object model, URL-scheme activation, and a local
  HTTP endpoint for welcome/stats/OAuth callbacks.
- NOT in scope of this spec (questions filed in `01-methodology.md`): full internal UI layout,
  proprietary codec internals, licence/activation cryptography, cloud account provisioning.

## 2. Packaging, installation and system integration (`WC-PKG`)

### 2.1 Bootstrapper (`wirecast-16-5-6.exe`)
- WC-PKG-01: The outer setup is a Windows GUI PE with an appended NSIS-2 archive containing
  these top-level payload items **[O]**: `Wirecast.msi`, `VC_redist.x64.exe`,
  `MicrosoftEdgeWebview2Setup.exe`, `InstallerUI.exe`, `core.dll`, `keel.dll`, `clint.dll`,
  `eva.dll`, `DesktopAnimation.dll`, `WebView2Loader.dll`, `eula.rtf`, `eva_plugins\widgets.dll`
  and `rsrc\` (custom installer UI: `InstallerUI.xml`, `colors.xml`, `fonts.xml`, `icons.xml`,
  `resources.xml`, `styles.xml`, twelve `patois_common_<cs,de,en,es,fr,it,jp,ko,nl,pt_BR,sv,zh-Hans>.xml`,
  checkbox PNGs, animations, SVGs). A reimplementation need not use NSIS; it MUST deliver the same
  MSI-visible behavior and prerequisites.
- WC-PKG-02: Prerequisites checked by the MSI launch conditions **[O]**:
  `VersionNT >= 603 AND WIN10FOUND` (Windows 10 or later),
  `Installed OR NETFRAMEWORK40CLIENT` (.NET 4.0 Client), and
  `Installed OR MFPLATVERSION` (Media Feature Pack/Media Foundation present). 
- WC-PKG-03: Prerequisite installers to launch when absent: VC++ x64 redistributable and
  Microsoft Edge WebView2 Evergreen bootstrapper (payload names above) **[O]**. EULA is displayed
  from the RTF payload (`eula.rtf`).

### 2.2 MSI identity and upgrade behaviour
| Property | Value **[O]** |
|---|---|
| ProductName | `Wirecast` |
| ProductVersion | `16.5.6.461` |
| Manufacturer | `Telestream LLC` |
| ProductCode | `{C7C7CD33-CFCF-4CDC-930E-A9CBDB843FB2}` |
| UpgradeCode | `{0364A040-541F-4C42-A678-311777B4BBC3}` |
| ProductLanguage | `0` |
| ALLUSERS | `1` |
| Feature | `CompleteInstall` — title "All Files", level 1 (only feature; 2,208 component rows, 2,209 file rows) |
| ARPCONTACT / ARPHELPLINK / ARPURLINFOABOUT | `Telestream LLC` / `http://www.telestream.net/telestream-support` / `http://www.telestream.net` |
| DiskPrompt | `Wirecast Installation [1]` |

- WC-PKG-04: Upgrade rules **[O]**: same UpgradeCode
  - version `>= 16.5.6.461` → block as downgrade (`DOWNGRADEDETECTED`);
  - any installed version in `6.0.0 … 16.5.6.461` → upgrade (`UPGRADEDETECTED`, remove old);
  - legacy version `0.0.0 … 5.9.9` → `LEGACYPRODUCTDETECTED` (old-style product requires removal).
  - Blocking messages observed: "Please uninstall older version of Wirecast." and "A newer version
    of Wirecast is currently installed. Please uninstall it before installing this version."
- WC-PKG-05: Default install directory: `[ProgramFiles64Folder]\Telestream\[ProductName]`
  (`DIRCA_TARGETDIR` custom action) → `C:\Program Files\Telestream\Wirecast` **[O]**.
  MSI components deploy the extracted tree (layout in §3) under that directory, including
  subdirectories `audio_plugins`, `controller_plugins`, `eva_plugins\Sources\…`,
  `eva_plugins\Outputs\OutputSDK\…`, `filters`, `rsrc\…`, `SupportAssistant`, `System`,
  `System64`, `Tasks\<TaskName>`, `VirtualMicrophone`, `Win`, `Windows`.
- WC-PKG-06: Shortcuts **[O]**: Start Menu (`ProgramMenuFolder\Wirecast`) and Desktop, target
  `Wirecast.exe`; plus Start Menu entry "Wirecast Support Assistant" pointing at
  `SupportAssistant\SupportAssistant.exe` with working dir the SupportAssistant folder.

### 2.3 Registry surface written by the MSI (`WC-REG`)
All are **Observed** in the MSI `Registry` table; a compatible installer SHOULD create them so
existing automation, shell associations and DDE clients keep working. HK = per-machine (root 2) unless noted.

| Key / value | Data |
|---|---|
| `HKCR\CLSID\{A416C15B-A073-4994-8DB5-87527A41B2FA}` default | `Wirecast 3 Application` |
| `…\CLSID\{A416…}\LocalServer32` | `[TARGETDIR]Wirecast.exe` |
| `…\CLSID\{A416…}\ProgID` / `VersionIndependentProgID` / `TypeLib` | `Wirecast.Application.3` / `Wirecast.Application` / `{A416C15B-A073-4994-8DB5-87527A41B2FA}` |
| `HKCR\Wirecast.Application\CLSID` | `{A416C15B-A073-4994-8DB5-87527A41B2FA}` |
| `HKCR\Wirecast.Application\CurVer` | `Wirecast.Application.3` |
| `HKCR\Wirecast.Application.3\CLSID` | same CLSID |
| `HKCR\Wirecast.Application\SourceSDK` value `DIR` | `[TARGETDIR]rsrc\sources\SourceSDK` |
| HKLM `SOFTWARE\Classes\AppID\{A416…}` | `RunAs` = `Interactive User` (plus default `Wirecast 3 Application`) |
| HKCR `Wirecast.Document` | default `Wirecast Document`; `AppUserModelID`=`net.telestream.wirecast`; `DefaultIcon`=`Wirecast.exe,-102`; `shell\Open\Command`=`"[TARGETDIR]Wirecast.exe" "%1"` |
| HKCR `.wcst` | default `Wirecast.Document`; `Content Type`=`text/plain`; `PerceivedType`=`Document` |
| HKCR `Wirecast.SettingsDocument` | `Wirecast Settings Document`; AppUserModelID same; icon `-101`; open command as above |
| HKCR `.wcstset` | `Wirecast.SettingsDocument`; `Content Type`=`text/plain`; `PerceivedType`=`Document` |
| HKCR `wirecast` (URL protocol) | `URL Protocol`="", `DefaultIcon`=`Wirecast.exe,-101`, `shell\open\command`=`"[TARGETDIR]Wirecast.exe" -uri_scheme "%1"`, `shell\open\ddeexec`=`[uri_scheme("%1")]` |
| HKCR `wirecast-license` (URL protocol) | identical shape to `wirecast` |
| HKLM `SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\Wirecast.exe` | default `[TARGETDIR]Wirecast.exe`, `Path`=`[TARGETDIR]` |
| HKLM `SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\Wirecast.exe` | `DumpType`=1, `DumpCount`=5, `DumpFolder`=`%LOCALAPPDATA%\CrashDumps` |
| HKLM `SOFTWARE\WireCastSupportAssistant` | `DestinationEmail`=`desktopsupport@telestream.net` |
| HKLM `Software\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance\{9AB5CCFD-2B50-4AFD-A2EE-017D732E43A9}` (+ `Wow6432Node`) | `DevicePath`=`foo` (DirectShow video-input category instance; ties to the virtual-camera filter registration) |

Firewall (WiX `WixFirewallException`, **Observed**): two program-scoped exceptions, all
profiles, remote addresses `*`, no fixed port: `[TARGETDIR]Wirecast.exe` (name `Wirecast (Install)`)
and `[TARGETDIR]wirecastd.exe` (name `Wirecast Daemon (Install)`). `WC-REG-01`: the installer
MUST add equivalent firewall rules so local-network features (NDI/WebRTC/local preview, remote
control) work without a prompt.

### 2.4 Custom actions (install/uninstall side effects)
- `Action.RegVirtualCam32/64`: `regsvr32 /s` on `filters\WirecastVirtualCamera.ax` and
  `filters\WirecastVirtualCamera64.ax`; unregister on uninstall **[O]**.
  `WC-PKG-07`: install/uninstall registers/unregisters both 32-bit and 64-bit DirectShow
  virtual-camera filters; the reimplementation's own filters may have different CLSIDs but MUST
  present a DirectShow "video capture" device named as a virtual camera to consumers.
- `Action.RegVirtualMic`: `VirtualMicrophone\driverman.exe install "VirtualMicrophone\tsvad.inf" *TSVADPCM`
  (pairs with `tsvad.sys`, `tsvad.cat`); uninstall uses `driverman.exe remove *TSVADPCM` **[O]**.
  `WC-PKG-08`: a virtual audio capture device (kernel driver + INF) is installed/removed by an
  equivalent elevation-time action. Signing of the replacement driver is the implementer's
  responsibility (no reuse of `tsvad.cat`).
- `PreventUpgradeBeforeX` / `PreventDowngrade`: type-19 error custom actions with the messages in §2.2.
- Directory search `DIRCA_TARGETDIR` sets TARGETDIR.

## 3. Installed payload landscape (observed; guidance for functional parity)

Extracted admin tree: 2,207 files / 1,129,100,125 bytes. Extensions: 584 DLL, 529 PNG, 430 SVG,
189 XML, 63 HTML, 60 CSO, 58 PAK, 40 JPG, 38 TTF, 29 PCM, 23 LWS, 22 PNE, 17 JS, 16 EXE,
16 JSON, 14 CSS, 10 cube LUT, 5 manifest, 5 woff, 5 PL, 5 CAT, 4 AX, 4 TXT, 4 ICO, 3 RESX.

- Top-level executables: `Wirecast.exe`, `wirecastd.exe` (daemon; `-deadmantimer`),
  `CEFChildProcess.exe` (Chromium helper), `SupportAssistant\SupportAssistant.exe`
  (FileVersion 1.0.0.0, x86), `VirtualMicrophone\driverman.exe`, `Tasks\TaskZoomMeeting\…`
  (Zoom SDK helper process set: `aomhost64.exe`, `CptControl.exe`, `CptInstall.exe`,
  `zcsairhost.exe`, `zcscpthost.exe`, `zCSCptService.exe`, `zTscoder.exe`, `zCrashReport64.exe`,
  `zWebview2Agent.exe`, etc.), `eva_plugins\Sources\SourceSDK\LDP\hook64x64.exe`/`hook64x86.exe`
  (graphics-hook injectors).
- Top-level DLLs (role-inferred from names): `Dib.dll` (Telestream media framework, 142 MB),
  `libcef.dll` + `chrome_*.pak` + `resources.pak` + `icudtl.dat` (embedded browser for Web Page
  source / widgets / dashboards), `webrtc_d.dll`, `Processing.NDI.Lib.x64.dll`,
  `libx264-163.dll`, `mc_dec_*`/`mc_enc_*`/`mc_bc_*` (MainConcept codecs), `ProResApi.dll`,
  `CFHDDecoder.dll` (CineForm), `OCVWrapper.dll` (OpenCV), `onnxruntime*.dll` + models,
  `whisper.dll` (speech), `ONVIFDeviceMgt/Discovery/MediaService.dll` (ONVIF cameras),
  `tsskottie.dll`, `turbojpeg.dll`, `sqlite3.dll`, `libxml2.dll`, `libcurl`-family tokens
  (RTMP/HTTP strings), `PIEHid64.dll`, `soLW.dll`, `mona.dll`, `rosa.dll`, `keel.dll`,
  `clint.dll`, `core.dll`, `eva.dll`, `DesktopAnimation.dll`, `ewWebBrowser.dll`,
  `LibMWCapture.dll` (Magewell capture), `charllotte`-adjacent tokens, `onnxruntime` providers.
- `filters\`: `WirecastVirtualCamera.ax`, `WirecastVirtualCamera64.ax`, `mc_dec_mp2v_ds.ax`,
  `mc_dec_mpa_ds.ax`, plus decoders. `VirtualMicrophone\`: `driverman.exe`, `tsvad.inf`,
  `tsvad.sys`, `tsvad.cat`. `System`/`System64`: VC12 runtime (`msvcp120`, `msvcr120`, `vccorlib120`).
  `Win\`, `Windows\`: bundled OS runtime components (WinSxS CRT payload etc.).
- `eva_plugins\`: legacy engine plugins — `dibplayback.dll`, `quicktime.dll`(+gui/dest/mp4a/
  packetizer XML), `flash.dll`(+gui/auth XML), `windowsmedia.dll`(+gui/dest XML), `winimage.dll`,
  `videoview.dll`, `widgets.dll`; `Sources\` = `ASIOCapture`, `LDP`, `PCSystemAudio`,
  `WASAPICapture` (SourceSDK) + `directwebrtc`, `presenter`, `scoreboard`, `webrtc`;
  `Outputs\OutputSDK\` = `BlackMagicOut`, `NDIOutput`.
- `audio_plugins\` (9): `DeEss`, `Delay`, `DubDelay`, `Dynamics`, `EQ`, `Limiter`, `Loudness`,
  `MultiBand`, `Noisereduction` (DLLs; VST-style audio effects).
- `controller_plugins\`: `midi\`, `XKeys\` (hardware control surfaces; resource XMLs
  `midi_controllers.xml`, `XKeys_controllers.xml`).
- `Tasks\` (15): `TaskBlackmagicSource`, `TaskCEF`, `TaskDirectShow`, `TaskElgatoSource`,
  `TaskMagewellSource`, `TaskNDISource`, `TaskPluginFinder`, `TaskQRCode`, `TaskSkottie`,
  `TaskSocialMedia`, `TaskSourceSample`, `TaskSRTSource`, `TaskWebstream` (bundles
  `libvlc.dll`, `libvlccore.dll`, VLC plugin directory tree), `TaskYuanSource`,
  `TaskZoomMeeting` (Zoom SDK, language/ringtone resources).
  `WC-ARCH-01`: sources/outputs are **out-of-process task modules** (`Tasks\Task<X>\Task<X>.dll`
  loaded into a host), described by XML gui descriptors in `rsrc\`. A reimplementation MUST keep
  the same separation (crash isolation between capture stacks), though the module ABI is private.
- `rsrc\` (1,425 files, 109.9 MB): the UI/behaviour data: 160 top-level XMLs (see §7–§10),
  141 graphics, 60 shaders, 24 `3d`, 12 mattes, 22 `VirtualSets\*.pne` (3 sets: 12, 13, 15 ×
  {front,left,right}×{bg,fg,plus rings}), `ChromeLocales` (55 files, 28.5 MB),
  `ExpireLicensePages` (31 files), `OfflineTrialWorkflow` (18 files), `pages\welcome` (CEF
  welcome page), `scriptdocs` (50 HTML pages), `scriptingexamples` (18 files),
  `sources\WidgetSDK` (JS/CSS SDK + `stats` sample using d3/jquery), `startup_media` (7;
  `tutorial.wcst`, `audio.mov`, `movie.mov`, `logo.png`, `chroma_key.jpg`, `ripples.jpg`, `river.jpg`),
  10 `.CUBE` LUT files, `FaceDetection.onnx`, `HumanSegmentation.onnx`, `README.md`.
- Third-party codecs/libraries are substitutable (§13).

## 4. Core functional model (`WC-MODEL`)

The model below is pinned by the scripting API documentation in `rsrc\scriptdocs` and the sample
document `rsrc\startup_media\tutorial.wcst` **[D]/[O]**.

- WC-MODEL-01: The application hosts zero or more **documents** (one main window each, named by
  its window title). A document owns:
  - **Document Layers** (e.g. the pre-named `"normal"` layer used in the Perl sample and layers
    such as "Master Layer 1"); the document-layer interface addresses one layer.
  - **Shots** referenced by a document-unique integer `shot_id` (valid only for the lifetime of
    the running application; 0 = failure/no match).
  - **Assets** (media/source resources used by shots) exposing `Name` and `Missing` (0/1; missing
    assets render a `?` placeholder by default).
- WC-MODEL-02: Switching semantics:
  - Each document-layer has a **preview** shot and a **live** shot (`PreviewShotID`, `LiveShotID`).
  - Setting the layer's `ActiveShotID` selects a shot in the UI; it does **not** change output
    while the document's `AutoLive` property is 0; then `Go()` on that layer brings the layer's
    state live. With `AutoLive` = 1 most changes are applied live immediately.
  - `Go()` is per-layer (only that layer transitions). Two transition controls exist on the
    document window; `ActiveTransitionIndex` selects popup 1 or 2; `TransitionSpeed` is an enum
    string (`slowest|slow|normal|fast|fastest`).
  - `Layer.Visible` toggles a layer's visibility (0/1), same AutoLive/Go rule.
  - `AudioMutedToSpeaker` 0/1 mutes the **speaker/headphone monitor** (not the program mix).
- WC-MODEL-03: `Shot` objects expose `Name`, `Live()` (0/1), `Preview()` (0/1), `Playlist()`
  (0/1: shot is a playlist), `NextShot()`, `PreviousShot()` (advance inside a playlist).
- WC-MODEL-04: Shots are constructed from media files (`AddShotWithMedia(filepath)` creates a
  shot on a layer from any readable media file and returns its new `shot_id`) or from the
  source/task types in §7. A playlist is a shot containing an ordered list of media items.
- WC-MODEL-05: A single running instance is the automation server: creating/attaching to the COM
  object returns the active instance; second launches forward their command line to the primary
  instance ("sending commandline to primary instance: '{}'", "failed to receive response from
  primary instance") **[O]**.
- WC-MODEL-06: Crash recovery: tokens `wirecast_check_crash.txt`, "Wirecast previously crashed",
  document recovery prompts, drag-and-drop of secondary audio/subtitle, and `docload_prompt_main`
  show a documented-recovery flow; a reimplementation MUST at minimum keep an autosave/recovery
  copy of open documents and offer reload/reject on next start **[O string-level, D UX-level]**.

### 4.1 Document file format — `.wcst` XML (`WC-DOC`)
Observed from `rsrc\startup_media\tutorial.wcst` (5,150 bytes) and the registry class
`Wirecast.Document` (`.wcst`, content type `text/plain`) **[O]**:

```
<?xml version="1.0"?>  (implicit; file starts with <document …>)
<document version="4" original_document_path="tutorial/default.wcst" os="macosx">
  <assets>
    <asset name="Logo" unique_id="tutorial::logo.png_shot" type="shot" media-type="9"
           veil_track_count="0" created_for_layer="1" video_tracks="2" still_image_tracks="2"
           alpha_track_count="2" audio_tracks="0" />
    <asset name="" type="veil" media-type="7" unique_id="tutorial::veil_title"
           veil_track_count="1" alpha_track_count="1" />
    <asset url="tutorial/river.jpg" video_tracks="1" still_image_tracks="1" name="river.jpg"
           media-type="1" type="file" unique_id="tutorial::river.jpg" />
  </assets>
  <shots>
    <shot unique_id="tutorial::logo.png_shot" event_type="2">
      <event unique_id="one_quad" start_time="0" end_time="0" event_type="4" channel_id="2" zorder="5">
        <event ro_respect_aspect_ratio="1" start_time="0" end_time="0" event_type="2" channel_id="1"
               mute="0" volume="0.5" obj_pos="2.746,1.931" obj_trans="1"
               ro_user_scale="0.237222,0.237222" obj_draw_mode="3" obj_scale="0.237222,0.195417"
               unique_id="tutorial::logo.png" obj_build_in_out="340,340,26,26">
          <event play_flags="0" start_time="0" end_time="0" event_type="1" channel_id="1"
                 ro_media_type="1986618479" media_in="0" media_out="0" default_action="2" />
        </event>
      </event>
    </shot>
    …
  </shots>
</document>
```

Rules derivable from the sample and names **[O, partially I]**:
- WC-DOC-01: Root element `<document version="4" original_document_path os>`; `version` is a
  monotonic schema integer; `os` records originating platform (`macosx` in sample).
- WC-DOC-02: `<assets>` contains every referenced asset. Discriminators:
  `type` ∈ {`file`, `shot`, `veil`}; `media-type` numeric (observed: `1` file, `9` shot,
  `7` veil). File assets carry `url`, `name`, `unique_id` and track counters (`video_tracks`,
  `audio_tracks`, `still_image_tracks`). Shot assets reference a shot by `unique_id`, record
  originating layer (`created_for_layer`), and counters (`veil_track_count`, `alpha_track_count`,
  `video_tracks`, `still_image_tracks`, `audio_tracks`). Veil assets record `veil_track_count`,
  `alpha_track_count`.
- WC-DOC-03: `<shots>` contains `<shot unique_id event_type="2">` elements; each wraps a tree of
  `<event>` nodes (quad template `unique_id="one_quad"`, `event_type` 4 = composition/template,
  2 = object/placement, 1 = media). Composition nodes carry `channel_id`, `zorder`,
  `start_time`/`end_time`, optional `template_tag`. Placement nodes carry geometry
  (`obj_pos="x,y"`, `obj_scale="sx,sy"`, `obj_trans`, `obj_draw_mode`, `obj_build_in_out`, and
  for media `obj_fixed_x/y`, `obj_aspect_ratio`), `ro_respect_aspect_ratio`, audio `mute`,
  `volume`; media leaves carry `ro_media_type` (observed value `1986618479`), `media_in`,
  `media_out`, `play_flags`, `default_action`.
- WC-DOC-04: A title graphic inside a shot is a `<veil_graphic category="plain" type="veil_template"
  name="Just Color" unique_id="veil_template-gray1" input_count="3" color="136,136,136,136"
  width="720" height="90" text="">` containing `<area flow="v" border="10,10,10,10">` and one
  `<text text_id="1" text="…" font_id="arial_24" color="0,0,0" shadow="1" name="" />` per input.
- WC-DOC-05: Writer MUST round-trip unknown elements/attributes (forward-compatible) and MUST
  emit `version="4"` when targeting parity; reader accepts earlier versions. The full grammar
  beyond these observed nodes is **open (WC-Q-04)**.
- WC-DOC-06: Registry-declared sibling classes that need file-level compatibility:
  `.wcstset` = `Wirecast.SettingsDocument` (settings document; schema **[U]**, WC-Q-04), and the
  observed token `.wcstrec` (purpose **[U]**). `.wcst` and `.wcstset` are registered with
  `Content Type: text/plain`.
- WC-DOC-07: Shell "Open" passes the file path as `"%1"`; opening must follow the singleton rule
  (§4, WC-MODEL-05).

## 5. OLE Automation API (`WC-API`)

Source: 48 HTML pages in `rsrc\scriptdocs\` plus `rsrc\scriptingexamples\{WirecastCSharp,
WirecastPerl,WirecastVB}` **[D]**. Late-bound OLE only ("Wirecast currently supports only Late
Binding of OLE objects"). Get with `GetActiveObject("Wirecast.Application")` Alternatively
`CreateObject`/`new`; the ProgID resolves through `CurVer` to `Wirecast.Application.3`; GUID
`{A416C15B-A073-4994-8DB5-87527A41B2FA}` (also the TypeLib GUID). Interfaces return `IDispatch*`
objects or `0`/null on failure. `compare_method` enum: 0 exact, 1 contains, 2 case-insensitive
exact, 3 case-insensitive contains; when multiple shots match, "a random one is returned" —
`WC-API-01`: any matching shot is conformant, but **0** MUST mean no match (callers treat 0 as
error).

### 5.1 `Wirecast` object (`iWirecast`)
| Member | Signature (VB / C) | Returns / notes |
|---|---|---|
| DocumentByIndex | `DocumentByIndex(index As Int) As Object` / `IDispatch* DocumentByIndex(int)` | Document object for open document at `index` (sample uses 1 → 1-based index **[I]**); 0/null if out of bounds. |
| DocumentByName | `DocumentByName(name As String, compare_method As Int) As Object` / `IDispatch* DocumentByName(const char*, int)` | compares against document window-title name; 0/null if not found. |

No properties on the Wirecast object.

### 5.2 `Document` object (`iDocument`)
| Member | Kind | Signature | Returns / acceptable values |
|---|---|---|---|
| Broadcast | method | `Broadcast(command As String)` / `void Broadcast(const char*)` | `"start"` starts broadcasting (no-op if already); `"stop"` stops (no-op if not). Requires a document with valid broadcast settings; otherwise Wirecast opens the broadcast settings window. No result. |
| IsBroadcasting | method | `IsBroadcasting() As Int` | 1 if currently broadcasting. |
| ArchiveToDisk | method | `ArchiveToDisk(command As String)` | `"start"`/`"stop"`; same "valid archiving settings" caveat; opens broadcast settings window if none. No result. |
| IsArchivingToDisk | method | `IsArchivingToDisk() As Int` | 1 if currently archiving to disk. |
| LayerByIndex | method | `LayerByIndex(index As Int) As Object` | Document Layer object. |
| LayerByName | method | `LayerByName(name As String) As Object` | Document Layer object (e.g. `"normal"`). |
| ShotByShotID | method | `ShotByShotID(shot_id As Int) As Object` | Shot object. |
| ShotIDByName | method | `ShotIDByName(name As String, compare_method As Int) As Int` | shot_id; 0 if none; searches whole document. |
| TransitionSpeed | property (get/set, string) | — | `slowest`, `slow`, `normal`, `fast`, `fastest` (maps to "Switch → Transition Speed" menu). |
| AutoLive | property (get/set, int) | — | 0 off, 1 on (AutoLive checkbox at bottom of document window). |
| ActiveTransitionIndex | property (get/set, int) | — | 1 = first transition popup active, 2 = second (popups below Preview, left of Go). |
| AudioMutedToSpeaker | property (get/set, int) | — | 0 audible, 1 muted (monitor output; equivalent to Layout → Master Audio headphones). |
| SaveSnapshot | method | `SaveSnapshot(path As String)` | Saves a single frame of the current document output as **PNG** to `path`; works regardless of broadcasting/archiving; each document has a current output. No result. |
| RemoveMedia | method | `RemoveMedia(path As String)` | Removes media referenced by `path` from the document. No result. |
| MenuByIndex | method | `MenuByIndex(parent_menu_id As Int, index As Int) As Int` | Menu id or 0 on error. |
| MenuByName | method | `MenuByName(parent_menu_id As Int, name As String) As Int` | Menu id or 0 on error. |
| MenuName | method | `MenuName(menu_id As Int) As String` | Name or empty string on error. |
| MenuChecked | method | `MenuChecked(menu_id As Int) As Boolean` | checked state (false/empty on error). |
| ExecuteMenu | method | `ExecuteMenu(menu_id As Int)` | Invokes menu item. No result. |
| AssetCount / AssetByIndex | method | (listed in docs navigation, pages absent) | **U** — WC-Q-03; expected `AssetCount() As Int`, `AssetByIndex(index As Int) As Object`. |

### 5.3 Document Layer object (`iDocLayer`)
| Member | Kind | Signature | Returns / acceptable values |
|---|---|---|---|
| ShotCount | method | `ShotCount() As Int` | number of shots on the layer. |
| ShotIDByIndex | method | `ShotIDByIndex(index As Int) As Int` | shot_id or 0 on error (index out of range). |
| ShotIDByName | method | `ShotIDByName(name As String, compare_method As Int) As Int` | shot_id; 0 if no match; searches only this document layer. |
| AddShotWithMedia | method | `AddShotWithMedia(filepath As String) As Int` | full path to media file; adds a new shot to the layer if readable, returns new shot_id, **0 if media cannot be loaded**. |
| RemoveShotByID | method | `RemoveShotByID(shot_id As Int)` | removes shot. No result. |
| PreviewShotID | method | `PreviewShotID() As Int` | shotted currently in preview. |
| LiveShotID | method | `LiveShotID() As Int` | shot_id currently live. |
| Go | method | `Go()` | brings the layer's current state live (used with AutoLive=0). |
| ActiveShotID | property (int, get/set) | — | any valid shot_id; setting equals clicking a shot; with AutoLive=0 output unchanged until `Go()`. |
| Visible | property (int, get/set) | — | 0 hidden, 1 visible; with AutoLive=0 change not live until `Go()`. |

### 5.4 `Shot` object (`iShot`)
| Member | Kind | Signature | Returns |
|---|---|---|---|
| Preview | method | `Preview() As Int` | 1 if shot currently displayed in Preview, else 0. |
| Live | method | `Live()` | returns int; 0 = shot is not currently live (non-zero = live). *(Docs write `int Live();` for the C variant and `Live()` for VB.)* |
| Playlist | method | `Playlist()` | 0 = not a playlist, 1 = shot is a playlist. |
| Name | property (string) | — | shot name. |
| NextShot | method | `NextShot()` | advance (playlist). |
| PreviousShot | method | `PreviousShot()` | go back (playlist). |

### 5.5 `Asset` object (`iAsset`)
| Member | Kind | Returns |
|---|---|---|
| Name | property (string) | asset name. |
| Missing | property (int) | 0 = present, 1 = missing (camera unplugged/network resource gone → `?` image shown by default). |

- WC-API-02: Threading/blocking: calls are synchronous on the UI thread of the running instance;
  calling when no document is open returns null/0; invalid `shot_id` yields 0/null; no exceptions
  are documented — failures are encoded as 0/empty/false.
- WC-API-03: `rsrc\scriptingexamples\WirecastCSharp\Form1.cs` shows a late-bound C# binding
  wrapper (`new WirecastBinding(); Initialize()`) using layer names "Master Layer 1..5",
  `AddShotWithMedia`, snapshot saving, `RemoveShotByID`, layer shot lists, preview/live labels.
  Perl examples: `wirecast_ole.pl` (attach), `wirecast_addshotwithmedia.pl`,
  `wirecast_removemedia.pl`, `wirecast_missing_assets.pl`, `wirecast_snapshot.pl`.
- WC-API-04: The doc set is marked old (empty version). Missing members are not normative;
  everything in tables above is.

## 6. Command line, URL schemes, DDE and local HTTP (`WC-CLI`)

- WC-CLI-01 (normative, registry-backed): `Wirecast.exe -uri_scheme "<url>"` is the registered
  handler for `wirecast://…` and `wirecast-license://…`; shell/DDE also sends
  `[uri_scheme("<url>")]` (DDE topic/command "uri_scheme"). `-uri_scheme` MUST be accepted.
  Inner URL grammar is **[U]** beyond the scheme names (WC-Q-01/02).
- WC-CLI-02: Observed command-line tokens in `Wirecast.exe` strings (semantics inferred from
  name only unless noted; all **[O]** as tokens): `-uri_scheme`, `-usetestprefs`,
  `-testaffiliate`, `-OpenEmptyDocument`, `-DisableLoadingDynamicDestinations`,
  `-DisableNetworkDeviceDiscovery`, `-Embedding`, `-restartmiconbroadcast` (if unsupported, logs
  "ignoring commandline option: -restartmiconbroadcast"), `-systemdeviceblackmagic`,
  `-TSLicenseSDKServerDomain`, `-TSLicenseSDKServerVerboseLogging`, `-LicenseLevel`,
  `-LicenseNumber`, `-registerVirtualMicrophone`, `-unregisterVirtualMicrophone`,
  `-registerVirtualCamera`, `-unregisterVirtualCamera`. A reimplementation SHOULD accept and
  honour the non-licensing operational tokens (open-empty, disable discovery, register/unregister
  virtual devices, embedding, system-device-blackmagic); licence-related tokens are out of scope.
- WC-CLI-03: Singleton: when an instance is running, a new invocation forwards its command line
  to the primary instance and reports failure if no response ("sending commandline to primary
  instance: '{}'", "failed to receive response from primary instance").
- WC-CLI-04: `wirecastd.exe` is a small standalone executable (no version resource) with a
  `-deadmantimer` token; started separately / by installer as daemon (firewall rule). Its exact
  IPC and watchdog contract is **[U]** (WC-Q-01).

### 6.1 Internal HTTP server (observed strings; contract partially unknown)
Observed literals in `Wirecast.exe`:
- server routes/mounts: `/pages`, `/pages/**`, `/pages/welcome/*`, `/stats/*`,
  `/oauth2callback*$`, `/api/v1/stats/legend.json`, `/api/v1/stats.json`
  ("HTTP Server:", "{} Attempt to start an HTTP server that was already running. Must call Stop() first.",
  "Failed to start internal HTTP services.", "Failed to start internal HTTP server.",
  "Failed to get resource path for internal web pages.", "content-length:").
- URLs: `http://localhost:8789/pages/welcome/index.html`,
  `http://localhost:8789/stats/index.html?doc_id={}`,
  `http://localhost:8789/oauth2callbacktelestream`, `…/oauth2callbackyoutube`,
  `…/oauth2callbackvimeo`; also `http://localhost/oauth2callback`,
  `http://localhost/oauth2callback?error=access_denied`.
- WC-HTTP-01: Serve a loopback-only HTTP server (default port **8789**, inferred from URLs;
  should bind 127.0.0.1) exposing: welcome page assets under `/pages/welcome/…`; a stats page
  `/stats/index.html?doc_id=<id>`; JSON endpoints `/api/v1/stats.json` and
  `/api/v1/stats/legend.json`; and OAuth2 redirect handler `/oauth2callback<provider>` for the
  providers `telestream`, `youtube`, `vimeo` (plus generic `/oauth2callback`). Exact JSON schema
  and OAuth state handling are **[U]** (WC-Q-02). The server MUST refuse to start twice and
  report missing web resources gracefully.
- WC-HTTP-02: Observed loopback literal `http://127.0.0.1:7272` — purpose **[U]** (WC-Q-01);
  likely internal control/WebSocket channel. Do not design against it until answered.

## 7. Sources, tasks, and plugin descriptors (`WC-SRC`, `WC-PLUGIN`)

### 7.1 Source families evidenced by `Tasks\`, `eva_plugins\`, `rsrc\*gui.xml`, strings
| Family | Evidence (observed names) |
|---|---|
| Video capture devices | `TaskDirectShow`; `TaskBlackmagicSource`; `TaskElgatoSource`; `TaskMagewellSource`; `TaskYuanSource`; ONVIF DLLs (`ONVIFDiscovery/MediaService/DeviceMgt`) for IP cameras; `multi-monitor`/`screen capture` resources (`multimonitor_gui.xml`) |
| Screen / game capture | `Sources\SourceSDK\LDP` (desktop capture via `pc-capture.dll` + graphics hooks `hook64x64.exe`, `hook64x86.exe`, `gamehook*.dll`); `game_capture_dictionary.xml` |
| System audio capture | `Sources\SourceSDK\PCSystemAudio` (`pc-audio-capture.dll`), `WASAPICapture`, `ASIOCapture` (`asio-capture.dll`), `webrtc_audio_source_mixer_gui.xml` |
| Media files / playlists | file playback plugins (`dibplayback`, `quicktime`, `windowsmedia`, `videoview`, `winimage`); `playlist_editor_gui.xml`, `playlist_source_config_gui.xml`, `playlist_duration_gui.xml` |
| Web page / browser | `TaskCEF` + `libcef` + `web_browser_page.xml`, `simple_web_window_glass.xml`, `rsrc\pages\welcome` |
| Network video | `TaskNDISource` (NDI; discovery via `Processing.NDI.Lib`), `TaskSRTSource` (`SrtBridgeStream`, `srt://`, `srt_address`, `srt_port`, `srt_stream_id`, `srt_passphrase`, `SRT: Secure Reliable Transport`), `TaskWebstream` (VLC-based arbitrary stream/RTSP/HTTP), `TaskZoomMeeting` (Zoom meeting source: `join_zoom_meeting_gui.xml`, `webrtc_dashboard_gui.xml`, `webrtc_session.xml`) |
| WebRTC | `Sources\directwebrtc`, `Sources\webrtc`, `Sources\presenter`, `webrtc_d.dll`, `webrtc_dashboard_gui.xml`, `session_owner_mismatch` strings |
| Generative / utility | `TaskQRCode`, `TaskSkottie` (+ `SkottieTitlesFiltersGui.xml`, `SkottieTitlesLibraryGui.xml`), `TaskSocialMedia` (SNS), `TaskPluginFinder`, `TaskSourceSample` (SDK sample), `Sources\scoreboard` + `rsrc\scoreboard` images |
| Audio plugins | nine VST-style effects in `audio_plugins\` (§3) applied via `audio_plugin_gui.xml`, `audio_mixer_gui.xml`, `audio_bus_mapping_gui.xml` |
| Control surfaces | MIDI (`midi_controllers.xml`, `controller_plugins\midi`) and XKeys (`XKeys_controllers.xml`, `controller_plugins\XKeys`, `PIEHid64.dll`) |
| Title graphics | `veil_templates.xml` (78 KB), `veil_fonts.xml`, `title_config_gui.xml`, `SkottieTitlesFiltersGui.xml` |

- WC-SRC-01: All sources are represented as shots feeding a document layer, with a
  per-source GUI descriptor XML under `rsrc\` (naming convention `*_gui.xml` /
  `*_destination_gui.xml` / `*_login_dialog.xml`). A reimplementation SHOULD mirror this
  data-driven descriptor style (screens and options defined by XML, not hard-coded dialogs).
- WC-SRC-02: Audio path: mixer with per-source tracks, buses, multi-selection; per-track
  gain/mute; bus mapping; effects chain; master meter; Loudness/Dynamics etc. plugins.

### 7.2 Plugin descriptor schemas (observed verbatim structure)
`device_description.xml` (source plugin; 4 SDK copies + 2 module copies present) root:
```
<source name="asio-capture" vendor="Telestream Inc."
        supports_dynamic_sources="false" source_categories="AudioCapture">
  <library name="asio-capture" version="5.02" supports_sdk="1.4"/>
  <buffering allowconfigure="true"/>
  <format type="video">
    <option compressor="rgb32" value="0"><title lang="en" value="RGB32"/></option>
  </format>
  <format type="audio">
    <option compressor="pcm" samplerate="48000" channels="2" bitspersample="16" value="0">
      <title lang="en" value="48 kHz 16bit"/></option>
  </format>
  <input type="video"><option value="0"><title lang="en" value="video"/></option></input>
  <input type="audio"/>
  <dimensions/>
</source>
```
`output_description.xml` (output plugin) root:
```
<output name="NDIOutput" vendor="Telestream Inc.">
  <library name="NDIOutput" version="1.0"/>
  <preset>
    <parameter name="Width" min="100" max="1920"/>
    <parameter name="Height" min="100" max="1080"/>
  </preset>
  <destination>
    <parameter name="Protocol" type="int" global="false">
      <option value="0"><title lang="en" value="TCP"/></option>
      <option value="1"><title lang="en" value="UDP"/></option>
    </parameter>
  </destination>
</output>
```
- WC-PLUGIN-01: Reproduce the descriptor grammar (elements/attributes above: `source|output`
  with `name`, `vendor`, `supports_dynamic_sources`, `source_categories`; `library name version
  supports_sdk`; `buffering`; `format type` → `option` with codec attrs + `title lang value`;
  `input type` → options; `dimensions`; `preset`/`destination` → `parameter name type global
  min max` → `option value` → `title`) so third-party-style plugin folders can be dropped in
  under `eva_plugins\Sources\…` / `eva_plugins\Outputs\…`. Private binary ABI is replaced by an
  implementer-defined ABI; the descriptor format is the compatibility surface. SDK catalog
  versions observed: `supports_sdk="1.4"`; SourceSDK categories include `AudioCapture`.
- WC-PLUGIN-02: `rsrc\sources\WidgetSDK\` is an HTML/JS/CSS widget SDK (`common/css/*`,
  `common/scripts/widget.js`, `settings.js`, sample `stats` widget with d3/jquery and
  `/api/v1/stats.json`-like feed). Widgets are browser-based overlays rendered by the Chromium
  host. A reimplementation SHOULD support web-technology widgets sourced from a folder and a
  documented JS API channel.

## 8. Outputs, destinations, encoders and presets (`WC-OUT`, `WC-ENC`)

### 8.1 Destinations evidenced (rsrc `*_destination_gui.xml` / `*_login_dialog.xml` / strings)
- Platform/service destinations: Facebook Live (`facebook_destination_gui.xml`, advanced
  options, audience restriction, crosspost, polls, device pairing, login dialogs),
  YouTube (`youtube_destination_gui.xml`, scheduler, login), Twitch (`twitch_tv_destination_gui.xml`,
  login), Vimeo, LinkedIn (`linkedin_destination_gui.xml`, target audiences), Brightcove,
  Limelight, Livestream, Wowza, Azure, generic RTMP/Flash destinations (`flash_gui*.xml`,
  `rtmp_flash_gui.xml`, `RTMP_dynamic_destination.xml`), Windows Media streaming
  (`wmv_streaming_destination_gui.xml`), partner template (`partner_destination_gui_template.xml`),
  SNS social-media posting (`sns_socialMedia_gui.xml`, `sns_socialMedia_addCustom.xml`),
  `stock_media_library.xml` (stock media), `itunes`-like not present.
- SRT output **[O strings]**: `SrtOutputController`, `SRT Out: {}`, "Only H.264 is supported
  for SRT" (video), "Only AAC is supported" (audio), default target `srt://localhost`,
  container `SrtOutput.ts`; SRT caller/bridge with retries ("Attempt #{}"), passphrase/stream id
  support, reconnect states `SRT Out Connecting|Reconnecting`, MPEG-TS muxing (`CreateMuxer`,
  `p_srt_out_cant_make_mpeg2ts_container_2`), pacing mode, peer idle timeout, rejection reason
  codes enumerated in strings (`p_srt_caller_rejection_*`).
- NDI output plugin (`eva_plugins\Outputs\OutputSDK\NDIOutput`), BlackMagic output
  (`BlackMagicOut`), WebRTC dashboard + `directwebrtc` dashboard (browser-based guest/session
  management; strings about session owner mismatch, chat messages), virtual camera/mic outputs
  are OS devices rather than network outputs.
- Multiple simultaneous destinations: `multistream_gui.xml`, "multistream region: {} controller:
  {} rtmp: {}" (RTMP multistream), per-destination encoder presets (§8.2).

### 8.2 Encoder preset file (`rsrc\encoder_presets.xml`) — observed schema
- Root `<preset_list version="7">`; `user_encoder_presets.xml` string indicates user override file.
- `<preset name type="encoder" preset_supported="1" uuid="<GUID>" merge_version="5"
  group="<group>" [isDefaultInGUI="true"]>`; child `<movie format="…">`; child `<track
  type="<numeric>" [mo_enabled mo_width mo_height codecname target_bit_rate fps timescale
  colourspace limit_bit_rate profile key_frame_rate timecode_on timecode_interval] [bps
  channels samplerate] … />`. Observed track type numbers: video `1986618479`, audio `1635083375`.
- Counts **[O]**: 326 presets; `format` ∈ {`Flash` 300, `SRT` 9, `QuickTime` 8,
  `Windows Media` 9}; `group` counts: Twitch 47, youtube 61, Ustream 39, Facebook 28, Vimeo 40,
  Flash 57, SRT 9, MezzanineMOV 6, Limelight 9, Quicktime 8, Windows Media 9, UstreamLegacy 8,
  LinkedIn 1, azure 4. Video `codecname`s: `x264` 100, `NVidia H.264` 71,
  `Intel QuickSync H.264` 64, `Video Toolbox H.264` 60, `H.264` 16, `ProRes` 3, `MJPEG` 3,
  `Windows Media Video 9` 10, `Windows Media Video 9 Advanced Profile` 1. Audio `codecname`s:
  `MPEG-4 Audio` 303, `MPEG 4 Low Complexity AAC` 8, `LPCM` 6, `Windows Media Audio 9.2` 11.
  Sample names: "SRT Default: 1080p30 (4Mbps) x264 H.264", "MezzanineMOV | ProRes 1080p 16:9
  (1920x1080)", "Windows Media | WM9 Multibitrate 16:9 (1280x720, 640x360, 426x240)",
  "Quicktime | RTP H.264 720p 16:9 (1280x720)".
- WC-ENC-01: Presets are data-driven: a reimplementation MUST load presets from an XML file
  with this element/attribute vocabulary (version 7), expose per-service groups, and provide
  equivalent presets for: x264 software H.264; vendor H.264 hardware (NVENC, QuickSync,
  VideoToolbox on macOS if built there); ProRes (mezzanine MOV); MJPEG; MPEG-4 AAC audio
  (incl. LC profile), LPCM; Windows Media Video 9/Audio 9.2; SRT (MPEG-TS with H.264 + AAC,
  default 1080p30 4 Mbps / 720p30 4,2,1 Mbps / 4K 34 Mbps NVENC entries exist).
- WC-ENC-02: Per-output settings dialog (`output_settings_gui.xml`,
  `output_settings_start_gui.xml`, `edit_destinations_gui.xml`, `export_gui.xml`,
  `file_based_config_gui.xml`, `iso_output_gui.xml`) and destination authentication flows
  (`oauth_gui.xml`, `oauth_login_dialog.xml`) are data-driven dialogs; login tokens are secrets
  and never stored in the spec.

### 8.3 Recording / archiving
- `ArchiveToDisk("start"|"stop")` + `IsArchivingToDisk()`; recording destination uses encoder
  presets (QuickTime `.mov`, MP4, SRT/TS, WMV family, ProRes); default recording folder string
  observed `D:\Wirecast Recordings` (template/default token, not a requirement).
- WC-REC-01: Recording and broadcasting are independent: archiving to disk while streaming to
  N destinations uses the selected presets per output; toggles are idempotent ("nothing happens"
  if already in state).
- WC-REC-02: Snapshots through the API produce PNG (see WC-API SaveSnapshot); UI still/current
  frame export and "ISO" recording (`iso_output_gui.xml`, `iso_replay_*`) capture per-source
  isolated outputs; release/replay of ISO recordings is described by
  `iso_replay_settings_gui.xml`, `iso_replay_program_output.xml`, `iso_instructions_gui.xml`.

## 9. Composition, graphics, effects, transcription (`WC-FX`)

Evidenced by resource names (all **[O]**; exact algorithms are free to differ unless stated):
- Transitions: `transitions.xml`, `stinger_transitions_gui.xml` (stinger transitions with
  media), transition speed control (API), A/B transition popups (`ActiveTransitionIndex`).
- Compositing templates: `p_shot_template_*.xml` — 2-up, 3-up, 4-up, 8-up, 9-up (spaced variants),
  PiP left/right, PoP left/right, side-by-side (+matte/spaced), stacked, full view, 2-by-1;
  virtual-set templates (`beechwoodset`, `cityset`, `moonlightset` front/left/right) that bind to
  `rsrc\VirtualSets\set{12,13,15}-{front,left,right}-{bg,fg,rings}.pne`.
  `shot_templates.xml`, `template_library.xml`, `scene_list.xml`.
- Color/filters: `chroma_key_gui.xml` (chroma key), `filters.xml` + `filter_visible_presets.xml`
  + `SkottieTitlesFiltersGui.xml`, 10 `.CUBE` LUTs (burnt, cooling 80/82, desert, iceberg, mars,
  saturation curves, vintage, warming 81/85) → color-LUT filter must load 3D `.cube` files.
- Titles: `veil_templates.xml`/`veil_fonts.xml` (native "veil" title system seen in `.wcst`),
  `tsskottie.dll` + Skottie title library/filters (Lottie/After Effects JSON animation titles),
  `title_config_gui.xml`, `widget_model_test.xml`.
- ML/AI assets: `FaceDetection.onnx` + `HumanSegmentation.onnx` via `onnxruntime*.dll` (inferred:
  face-based auto-framing/segmentation background removal), `whisper.dll` (speech-to-text /
  auto-captions, inferred from Whisper), `OCVWrapper.dll` computer vision utilities.
- Audio: 21 KB `audio_mixer_gui.xml` (mixer), bus mapping, multi-select track GUI, nine effect
  plugin descriptors (`audio_plugin_gui.xml`, `audio_plugin_finder_gui.xml`).
- PTZ camera control (`ptz_controller_gui.xml`, 17 KB) for ONVIF/NDI PTZ cameras.
- `usb_devices_gui.xml`, `sync_gui.xml`, `statistics_gui.xml`, `event_log_gui.xml`,
  `user_log.xml`, `download-manager.xml`, `criteria.xml` (plugin finder), `help_chat_gui.xml`,
  `landing_page.xml`, `analytics_optin_gui.xml` — ancillary UI surfaces (support/telemetry/
  downloads). Reimplementations may substitute neutral equivalents; telemetry MUST be opt-in.

## 10. Resource and state locations, licence-visible states (`WC-LIC`)

- Licence files/keys location strings: `LicenseFiles`, `LicenseFilePermissions`, `LicenseDetails`,
  `license level`, `SWITCH_FORCE_LICENSE_LEVEL` (the last one is a Switch string; not Wirecast).
  Wirecast licensing internals are **out of scope**; CLI `-LicenseLevel`/`-LicenseNumber` exist
  but MUST NOT be implemented as a bypass.
- WC-LIC-01: Observable user states to model with an independent licensing design: unlicensed
  trial/demo (feature limits and/or watermarks/expiry prompts governed by `ExpireLicensePages`,
  `OfflineTrialWorkflow` resources), licensed, and licence expired/needs renewal. The strings
  "Checking License", "registration_serial", "registration_name", "registration_org",
  "registration_confcode" exist in the binary; do not copy the scheme.
- WC-LIC-02: `ExpireLicensePages` (HTML/JS/CSS assets) and `OfflineTrialWorkflow` are web pages
  shown by the embedded browser for licence/trial flows; an equivalent UI may be native.
- User settings: the MSI writes no HKCU keys; preference persistence location is **[U]** (WC-Q-05).
  Observed preference-like tokens: `usetestprefs`, `Pref`, `pref_*` keys, `docload_*`.

## 11. Compatibility deliverables checklist (what "done" means for Wirecast parity)

1. Installer creates §2 registry/COM/associations/shortcuts/firewall/virtual devices; upgrades
   from 6.0–16.5.6 chain; blocks downgrades and legacy.
2. `.wcst` v4 read/write round-trip incl. sample structure; `.wcstset` recognised (schema TBD).
3. COM server `Wirecast.Application` (CurVer `.3`, CLSID/TypeLib as in §2.3) exposing §5 API
   with late binding, 1-based document indexing, 0-on-error semantics, PNG snapshots.
4. CLI `-uri_scheme` + listed operational flags; singleton command-line forwarding; DDE
   `uri_scheme` topic.
5. Local HTTP server loopback with `/pages`, `/stats`, `/api/v1/stats*.json`,
   `/oauth2callback*` routes (schemas pending WC-Q-02).
6. Sources/tasks of §7 with descriptor-driven configuration XML, plugin folders, plugin SDK
   descriptor grammar; nine audio effects class; MIDI/XKeys controller support.
7. Destinations of §8.1 incl. generic RTMP(S) + SRT (MPEG-TS, H.264+AAC) + NDI output +
   virtual camera/mic + platform OAuth destinations (auth endpoints free), multistream.
8. Preset engine of §8.2 with version-7 XML and the documented codec families.
9. Document model semantics of §4 incl. AutoLive/Go/transition/layer visibility, playlist shots,
   missing-asset handling, per-layer `Go`, recording/broadcast independence.
10. Composition/title/LUT/template/ISO/PTZ surfaces of §9 at functional parity where testable
    (templates exist and can be loaded; CUBE LUT and Skottie JSON titles render; chroma key).

## 12. Substitutable third-party components

MainConcept AVC/HEVC/AAC codecs; x264; ProRes SDK; CineForm decoder; Blackmagic/AJA/Magewell/
Elgato/Yuan capture SDKs; NDI SDK (NewTek/Vizrt — licence required for redistribution); CEF
(Chromium Embedded Framework); VLC (libvlc) for TaskWebstream; Zoom SDK/task; OpenCV wrapper;
ONNX Runtime and models; Whisper; ONVIF libraries; PIEHid (XKeys); QRCodes; Skottie (Lottie
player); WebRTC stack; OAuth/billing cloud endpoints (`billing.telestream.io`,
`multistream.wirecastmultistream.com`, `consumer-billing-hub`, `login.telestream.net`) are
*external services of the original product* and are NOT required — replace with own or
configurable endpoints. The spec team deliberately neither reproduces keys/secrets seen in
strings nor requires calling Telestream cloud services.

## 13. Open questions specific to Wirecast
See `01-methodology.md` §5: WC-Q-01 (127.0.0.1:7272), WC-Q-02 (stats JSON), WC-Q-03
(AssetCount/AssetByIndex), WC-Q-04 (full `.wcst`/`.wcstset`/`.wcstrec`), WC-Q-05 (settings store).

## 14. Addendum — 2026-12-18 RE pass (W1/W2/W5)

- Counts corrected: `wirecast-prefs-titles.tsv` 193 rows; shot templates 19 templates / 59 input
  records (+28 standalone `p_shot_template_*.xml`); `scene_list.xml` = 14 media-type-5 scene
  layouts + 7 media-type-6 transition layouts (not 21 of one kind); veil templates 113.
- `.wcst` observed vocabulary: 40 elements, 9 element names, 49 distinct attributes
  (`tutorial.wcst`, UTF-8 no XML declaration). `.wcstset` is registered text/plain as
  `Wirecast.SettingsDocument`; `.wcstrec` is recovery/temp-doc related. No samples for the last two.
- Legacy outputs: `eva_plugins\flash.dll` (RTMP/RTMPS), `quicktime.dll` (QuickTime/RTSP +
  record-to-disk), `windowsmedia.dll` (WMV/WMA writer) are output/encoder plugins, not filters.
  Only two OutputSDK outputs ship: `BlackMagicOut`, `NDIOutput`. Encoder stack also contains
  x264 0.163, MainConcept H.264/AAC, Intel Media SDK, Apple ProRes API (third-party; replace).
- Plugin inventory: `evidence/wirecast-plugins.tsv` (729 rows). Notable: `TaskWebstream` ships a
  whole VLC 3.0.16 tree (mostly dormant); `audio_plugins` are mda-vst VST2 effects;
  `Tasks\TaskSkottie\titles.jslib` is a SQLite DB with 48 Lottie titles; Zoom SDK 6.4 dominates
  `TaskZoomMeeting` (~272 MB); virtual camera/mic are DirectShow/WDM drivers.
- AssetCount/AssetByIndex: 1-based Document members; dedicated scriptdoc pages missing
  (evidence/wirecast-doc-schema.md, wirecast-scriptdocs-api.tsv).
