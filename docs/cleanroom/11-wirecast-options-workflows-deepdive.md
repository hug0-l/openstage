# 11 — Wirecast 16.5.6: workflow and option deep-dive (companion to `10-wirecast-16.5.6-spec.md`)

Status: evidence-driven addendum. Sources: `rsrc\wirecast.xml` (menus, keymaps, windows, gui),
`rsrc\prefs_gui.xml`, `rsrc\addsource.xml`, `rsrc\srt_gui.xml`, `rsrc\iso_*`, `rsrc\chroma_key_gui.xml`,
`rsrc\title_config_gui.xml`, `rsrc\audio_mixer_gui.xml`, `rsrc\output_settings_gui.xml`,
`rsrc\multistream_gui.xml`, `rsrc\filters.xml`, `rsrc\encoder_presets.xml`, `rsrc\scene_list.xml`,
`rsrc\shot_templates.xml`, `rsrc\veil_templates.xml`, `rsrc\patois_common_en.xml` (key family counts
only), trial/licence web page file names, `WidgetSDK\common\scripts\widget.js`, plus complete
catalogues in `evidence/`. Tags: **[O]** observed in those files; **[I]** inferred from name.
All UI labels below are resource-key titles resolved through the English string table; implementers
must supply their own text but keep the **control names / commands / enum values** where listed.

Machine-readable companions in `evidence/`:
`wirecast-catalog.tsv` (all 2,207 files: sha256, kind, pe version, imports),
`wirecast-menus.tsv`, `wirecast-keymap.tsv`, `wirecast-windows.tsv`, `wirecast-presets.tsv`
(all 326 presets with group/format/uuid/dimensions/fps/kbps/codecs), `wirecast-prefs-titles.tsv`,
`wirecast-filters.tsv`, `wirecast-shot-templates.tsv`, `wirecast-scene-list.tsv`,
`wirecast-veil-templates.tsv`, `wirecast-localization-keys.txt` (4,390 keys, names only).

---

## 1. Application shell, windows and layers

`wirecast.xml` root `<app name="Wirecast" menu_bar="main_menubar" keymap="map_main">` declares:
threads/observer `main`; sashes→GUIs: `main_sash`→`main_gui`, `vam_layer_sash`→`vam_layer_gui`,
`edit_sash`→`edit_gui`, `alias_selector_sash`→`alias_selector_gui`,
`webrtc_dashboard_sash`→`webrtc_dashboard_gui`, `transition_sash`→`b_transition_view`;
windows (`evidence/wirecast-windows.tsv`): `main_win` (title key `app_window_title`),
`vam_layer_win` (title `vam_layer_window_title`, own menu bar), `edit_win` (title
`vam_shot_edit_title`; separate win/mac variants), `alias_selector_win` (win; title
`vam_channel_window_title`), `webrtc_dashboard_win` (mac; title
`p_webrtc_dashboard_window_title`).

**Master layers (5, fixed order)** — Title, Foreground, Normal, Background, Audio: each has a
Show/Hide command (`cmd_toggle_visibility_masterlayer_1..5`, default keys Alt+1..Alt+5 on Win /
Option+1..5 on Mac) and a "Move to Layer" target (`cmd_shot_move_text|foreground|normal|background|audio`)
and a "Go to layer" shortcut (`cmd_go_text_layer` CS+T, `cmd_go_fore_layer` CS+F,
`cmd_go_normal_layer` CS+N, `cmd_go_back_layer` CS+B, `cmd_go_audio_layer` CS+A on Win;
Cmd+Shift+T/F/N/B/A on Mac). **New Layer Window** submenu opens one window per layer type
(`cmd_open_text_layer` C+T, `cmd_open_fore_layer`, `cmd_open_norm_layer`, `cmd_open_back_layer`,
`cmd_open_audio_layer`). Debug menu includes Group Layers / Ungroup Layer commands
(`cmd_group_selected_layers` C+S+G, `cmd_ungroup_selected_layers`). **[O]**

## 2. Main menu bar — complete item map (`wirecast-menus.tsv`, 168 leaf items, 11 top menus) **[O]**

- **File**: New… (`cmd_new` C+N), Open… (C+O), Open Recent (dynamic), Import Media… (C+S+I),
  Save (C+S), Save As… (C+S+S), Close Window, Close Tab, Preferences (C+, Win),
  Always On Top, Logout Wirecast (Win), Enter Serial Number… (Win), Manage Account… (Win), Quit (Win).
- **Edit**: Undo, Redo, Cut, Copy, Paste, Paste as New Consolidated Shot (C+A+V),
  Select All, Edit Shot (C+E), Rename Shot… (C+R), Duplicate Shot (C+D),
  Duplicate Shot Options…, Delete Shot (C+BkSp); submenu **Lock**: Lock All (C+A+L),
  Unlock All (C+A+U), Lock Main Layers (`cmd_toggle_lock_msd`), Lock Preview
  (`cmd_toggle_lock_preview`), Lock Shot Editing (`cmd_toggle_lock_shot_edit`);
  submenu **Move to Layer**: Title, Foreground, Normal, Background, Audio.
- **Switch**: Go (C+G); three transition buttons Cut / Smooth / Transition 3
  (`cmd_switch_1/2/3`, C+1/2/3); **Transition Speed** Slowest/Slow/Normal/Faster/Fastest
  (`cmd_main_go_slowest|slow|normal|fast|fastest`); Manage Stinger Transitions…; AutoLive
  (C+L); Live/Preview Swap (`cmd_toggle_flipflop`, C+A+W); **Layer Visibility** (5 layers, §1);
  **Transition Bank** selection (`cmd_prefs_select_transition_bank`, pref popup values None/1/2/3).
- **Media**: Start Playing All Movies (C+P), Pause All Movies (C+S+P), Shuffle Playlist
  (C+A+S), **Assign Placeholder** (dynamic), **Reset Placeholder** (dynamic), Show Asset Manager.
- **Output**: Output Settings… (C+Y); Network Broadcast (`cmd_broadcast_toggle` C+B);
  Record To Disk (`cmd_save_to_disk_toggle` C+K); Show Recordings (C+S+R); Create Snapshot
  (Alt+C / Opt+C); **Multi-Viewer Output** (dynamic list; toggle-all C+A+M); **Secondary
  Display Live Output** (dynamic list); **Virtual Camera Out**: Virtual Camera toggle
  (`cmd_virtualcamera_toggle`), Flip Video Horizontally, resolution choices Match Canvas /
  QVGA 4:3 320×240 / 360p 16:9 640×360 / VGA 4:3 640×480 / QHD 540p 960×540 / HD 720p 1280×720 /
  HD 1080p 1920×1080, Virtual Microphone toggle (`cmd_virtualmic_toggle`); **Canvas Size**:
  360p 640×360, 480p 854×480, 720p 1280×720, 1080p 1920×1080, UHD 3840×2160, VGA 4:3 640×480,
  NTSC 3:2 720×480, PAL 5:4 720×576, PAL Anamorphic 1024×576, Vertical 9:16, Custom…; Show Statistics….
- **Layout**: Final Mix (toggle master audio, `cmd_toggle_master_audio`); Show Live and Preview /
  Show Preview Only / Show Live Only (`cmd_main_display_state_mid|left|right`); Zoom Layers In
  (C+=) / Out (C+-) / To {50%, 100%, 200%}; Go to layer (5 shortcuts); Enter Full Screen (Mac).
- **Replay+ISO**: Start All (`cmd_replay_and_iso_toggle`).
- **Social**: Facebook ▸ Create New Poll… (`cmd_poll_new`); Comments
  (`cmd_sns_message_feed`, dynamic feed menu); Zoom ▸ Join Zoom Meeting
  (`cmd_show_join_zoom_meeting_dialog`).
- **Window**: Welcome to Wirecast, Encoder Presets (C+S+E), Audio Mixer (C+U),
  Audio Plugin Explorer, PTZ Controller, USB Devices, Rendezvous Dashboard
  (`cmd_webrtc_open_dashboard`), Rendezvous Audio Mixer, Download Manager, Notifications,
  New Layer Window ▸ (5 layers), Sync Test, dynamic window list (`cmd_show_window_*`).
- **Help**: Virtual Assistant chat, User Guide on website, PDF User Guide, Open Tutorial HTML,
  Create Document for Tutorial, Buy/Upgrade…, Provide Feedback…, Send Support Information…,
  Open Scripting Documentation (Win), Show Scripting Examples (Win), Visit websites,
  Acknowledgments, About Wirecast (Win).
- **Debug** (build-time diagnostic menu; **not required** for reimplementation, listed for
  completeness in `wirecast-menus.tsv`): pause master clock, print event list/buffer chain/asset
  manager, fake hot-plug, hang-main-thread {1 s, 2.5 s, 5 s, 10 s}, transition duration 20 s,
  display rate 1, resolutions 360×288/320×240, async ReadOutput toggle, frame drops,
  verify language files, save template / save template as end state, debug baselines,
  baseline debugger, data-model/widget test window, desktop animation test window,
  Group Layers / Ungroup Layer, social comment generators (2/5/10/50 per 5 s), etc.

**Keymap** (`evidence/wirecast-keymap.tsv`): 173 `<keys category title command win mac only_for_os>`
entries; combos use `c-` ctrl, `a-` alt/option, `s-` shift, `o-` Mac option, e.g. `cs-I` = Ctrl+Shift+I,
`ca-V` = Ctrl+Alt+V, `--Esc`/`--Rtn`/`--Ent` single-key bindings (playback/scoreboard keys),
mac `a-` = Command. `cmd_chroma_key_snapshot` C+A+K / Cmd+Shift+K; `cmd_group_selected_layers`
C+S+G. Shot editing: `cmd_shot_edit` C+E, rename C+R, duplicate C+D, delete C+BkSp.
Playback group: jump to in/out (`--Y`,`--U`), set in/out (`--I`,`--O`), playlist next/previous
(`--.`/`--,`), scoreboard team ±1 (`--+`,`---`,`--]`,`--[`). Shortcuts are user-editable in
Preferences page `page_shortcuts` (application + hotkeys tabs).

## 3. Preferences (`prefs_gui.xml`; 10 pages) **[O]**

Top-level page view names: `page_general`, `page_canvas`, `page_msd`, `page_register` (licence),
`page_update`, `page_shortcuts`, `page_controller`, `page_advanced`, `page_debug`, `page_private`.
Observed controls/bindings:

- **General**: `pref_open_last_document` (CheckBox) "Open last document on startup";
  `pref_show_landing_page` "Show landing page on startup"; `pref_show_viewership` "Show number of
  viewers" (command `cmd_pref_show_viewership`; note "Facebook, Twitch, and YouTube only");
  `pref_analytics` "Send diagnostic and usage information" (+ Details button
  `cmd_analytics_usage_details`); `pref_hide_unlicensed_features` "Hide unlicensed features";
  "Transition Buttons:" popup `pref_transition_bank_select` (None/1/2/3);
  "Audio Playback:" popup `pref_audio_interface_select`; Stock Media Download Folder
  (`cmd_pref_stockmedia_browse`); Live Snapshots Folder (`cmd_pref_snapshot_browse`).
- **Canvas** (`New Documents`): `pref_new_doc_canvas_size_popup` with enum values
  0=360p 640×360, 1=480p 854×480, 2=720p 1280×720, 3=1080p 1920×1080, 10=UHD 3840×2160,
  4=VGA 4:3 640×480, 5=NTSC 3:2 720×480, 6=PAL 5:4 720×576, 7=PAL Anamorphic 1024×576,
  8=Vertical 9:16 720×1280, 9=Custom… (`cmd_custom_canvas_size`); `pref_custom_canvas_width/height`
  (escaped only in Custom mode); checkboxes `pref_canvas_lock_apr` (Lock Aspect Ratio when
  resizing layers), `pref_canvas_snap_layers` (snap to other layers), `pref_canvas_snap_canvas`,
  `pref_canvas_z_controls` (Show Z Rotation controls), popup `pref_video_display_rate`,
  `pref_canvas_preview_border` (green border preview), `pref_canvas_live_border` (red border live).
- **MSD** (`page_msd`): multi-source/display options (names only in `wirecast-prefs-titles.tsv`).
- **Register/Licence**: serial field `prefs_license_key_field`, Deactivate… button
  (`cmd_esell_deactivate_serial`, title `p_deactivate_button_title`), Buy/Upgrade
  (`cmd_subscribe`), Your account… (`cmd_open_portal`), plus commands `cmd_activate_license`,
  `cmd_prefs_update_check_now`, `cmd_updates_through_details`, `cmd_pref_snapshot_browse`.
- **Update**: "Automatically check for updates" (`pref_update_check_for_updates`,
  `cmd_pref_update_check_for_updates`), check-now button.
- **Shortcuts**: application shortcuts + per-command hotkeys (`page_shortcuts_application`,
  `page_shortcuts_hotkeys`), duplicate/delete shortcut-set buttons (`cmd_shortcut_set_duplicate`,
  `cmd_shortcut_set_delete`).
- **Controller**: controller selection popup `pref_controller_select` (`cmd_select_controller`) and
  learn-keys fields (`pref_HKM_name_text_field`), controller manager (`cmd_prefs_controllerManager`).
- **Advanced**: `pref_disable_vertical_sync` (Disable Vertical Sync), `pref_video_adapter` popup,
  `pref_render_engine_popup`, `pref_enable_onvif_discovery` (Enable ONVIF Camera Discovery,
  `cmd_pref_toggle_onvif_disc`), `pref_feedback_detection` (Detect Feedback),
  `pref_missing_media_relink_live` (Automatically reconnect live shots),
  `pref_fixed_latency` text field (latency added to sources that support latency adjustment,
  ms), `pref_app_language_popup`.
- **Debug / Private**: logging popups `pref_debug_rendezvous_logging`, `pref_debug_dib_logging`,
  `pref_debug_source_logging`, folder `pref_debug_source_folder`; `pref_use_legacy_swap_effects`,
  `pref_metronome_injection_point`, `pref_metronome_audio_mode`, `pref_sleeper_injection_point`,
  `prefs_sleeper_minimum`, `prefs_sleeper_maximum`, `pref_private_rendezvous`,
  `pref_synctest_toggle` (Enable Sync Test). Privates are non-shipping diagnostics.

## 4. Output Settings dialog (`output_settings_gui.xml`) **[O]**

Model: **outputs list** (left) + "Add…" (`cmd_add_output`) / "Remove" (`cmd_rm_destination`);
Add dialog = "Select an Output Destination", `destination_popup`, "More…" (edit destinations,
`cmd_flash_destination_list_edit`), checkbox "Add to Multistream". Per-output fields:
`output_settings_name` (Name), Destination popup + gear actions (`destination_action_button`),
Encoding popup (preset) + gear actions (`encoding_action_button`), Audio Track Selection
(button shows `Track 1`…; `cmd_audio_track_selection`) with Map (`cmd_audio_track_map`),
Bitrate readout, Location (record-to-disk path; `output_settings_location` TextField Win,
StaticText Mac), Stream Delay seconds (`output_stream_delay`), Estimated memory usage readout,
Captions: CheckBox `output_enable_live_captions` "Transcribe speech and embed as CEA-608/CEA-708"
(tooltip key `p_captions_live_transcription_to_608_708A`, help `cmd_live_captions_help`),
warning text + help (`output_settings_warning_text`, `cmd_warning_help`).
Hardware-capacity hints (static strings): "Gear 300 Series supports 1 QuickSync Hardware Encode and
multiple MOV record-to-disk outputs…", "Gear 400 Series supports 4 simultaneous NVENC Hardware
Encodes…", "Gear 3 supports 3 simultaneous NVENC Hardware Encodes…". **[O]**

**Multistream** (`multistream_gui.xml`): cloud relay model — "Wirecast Multistream sends a single
stream to Telestream servers. That stream is then forwarded to the outputs you have configured and
enabled." Configured outputs appear under the Multistream output; only one Multistream output active
at a time; controls: Region popup + Status + Speed Test + speed-test text; unavailable/rollout states
with "Try again"; Pro-feature gate; duration notice; destination limits text. **[O]**

**SRT output** (`srt_gui.xml`): fields `srt_address` (Address), `srt_port` (Port),
`srt_passphrase` (Passphrase), `srt_stream_id` (Stream ID). SRT uses MPEG-TS output; H.264-only
video and AAC-only audio (see `10-wirecast…` §8.1). **[O]**

**ISO / Replay output** (`iso_output_gui.xml` + `iso_replay_settings_gui.xml`,
`iso_replay_program_output.xml`, `iso_settings_gui.xml`): `iso_display_name` (Name);
Recording Type radio `iso_recording_type_source` (Capture Source) / `iso_recording_type_shot` (Shot);
`iso_source_list` / `iso_shot_list` popups; Tracks checkboxes `iso_enable_video_track`,
`iso_enable_audio_track`; Multichannel checkbox `use_multi_channel_audio` "Record additional audio
channels" (unchecked = first two channels only); Format popup `iso_video_format`, Quality
`iso_video_quality`, Bitrate `iso_bitrate`, plus remaining rows in the file (delays, destination
folder, per-recording settings). **[O]**

**Chroma key** (`chroma_key_gui.xml`): Color button + field (`chroma_color_btn`,
`chroma_color_field`); `chroma_key_cutoff` slider (default 0.5); luma black clip min/max
(`luma_black_text_min/max`), luma white clip min/max (`luma_white_text_min/max`); Spill Suppression
slider; Solidify slider; Alpha Clip min/max (`alpha_range_text_min/max`); Edge Coloring slider;
Display popup values 0=Result, 1=Alpha Channel: White, 2=Alpha Channel: Black. **[O]**

**Title configuration** (`title_config_gui.xml`): up to 4 title lines
(`pe_title_line_1..4`) each with justification menu Left/Center/Right (`cmd_text_just_l|c|r_N`,
values 1/–/–), font button (`cmd_text_Aa_N`), color button (`cmd_text_color_N`), max-width field
`pe_text_box_width` with auto checkbox `pe_text_box_width_auto` (Enable Title Max Width). **[O]**

**Audio mixer** (`audio_mixer_gui.xml`): per-shot stereo strip = shot title, delay field
(`meter_delay`, seconds), L/R `eAudioMeter`s, fader `meter_slider` (default 0.5), pan slider
`pan_slider` (default 0.5, L/R), Mute check (`meter_mute`, tip: mute individual source in
stream/recording output), monitor check (`meter_monitor`, tip: include in audio monitor),
sections "Live Sources" etc.; master controls `cmd_vam_master_mute`, `cmd_vam_master_out_mute`,
`cmd_vam_master_preview_out_mute`, outputs `cmd_add_audio_output`, interface selection
`cmd_select_audio_interface`, track selection `cmd_select_audio_track`, channel map
`cmd_audio_track_map`. **[O]**

**Add Source dialog** (`addsource.xml`): search field (`addsource-search-box`), category panel
and virtual-scrolling source panel (populated from source registrations), More menu toggles
`cmd_addsource_toggle_show_overridden_sources` / `..._show_deprecated_sources`, buttons
Add Media File… (`cmd_addsource_browse`), Remove (`cmd_addsource_remove`), Add Copy
(`cmd_addsource_addcopy`), default Esc/Enter handlers. **[O]**

## 5. Composition templates, scenes, filters, veil titles **[O]**

- **Shot templates** (`shot_templates.xml`): 19 templates, uuid + `<input>` placement records
  (`obj_pos`, `obj_scale`, `obj_rot`, `ro_user_scale`, `end_position`, `end_scale`, `template_tag`,
  `layer_name`, `virtual_set`): `p_shot_template_fullscreen`, `sidebyside`, `twotogether`,
  `stacked`, `angledin`, `piplr`, `pipll`, `sidepipur`, `sidepiplr`, `threepanes`, and virtual-set
  triples `cityset{f,l,r}`, `moonlightset{f,l,r}`, `beechwoodset{f,l,r}`.
- **Scenes** (`scene_list.xml`): 21 media-type 5 objects with `.lws` layout URL and input_count:
  Fullscreen View (`one_quad.lws`, 1 input), Two views (`two_quads`, 2), Picture in Picture
  (`pip_quads`, 2), Side PIP, Two Together, Two Angled, Two Stacked, Outfacing, … (full list in
  `evidence/wirecast-scene-list.tsv`).
- **Filters** (`filters.xml`): 12 filter sets (`playlist_shot`, `shot_text`, `shot_overlay`,
  `shot_normal`, `shot_underlay`, `shot_audio`, `media`, `media_foreground`, `media_background`,
  `media_audio`, `scene`, `veil_popup`), 64 `<filter name description>` entries e.g. `filter_all`,
  `filter_titles`, `filter_alpha`, `filter_video`, `filter_images`, `filter_audio`,
  `filter_blank_shot`, with descriptions (`filter_titles_desc` …) — media-picker category filters.
- **Veil titles** (`veil_templates.xml`): `<graphic_list>` of 113 `<veil_graphic>` templates
  (categories e.g. `social_media` "Default Social Media" 1920×1080 2 inputs, `royal` "Royal Card"
  1280×720 4 inputs; `input_count`, `width`, `height`, `thumbnail_scale`). Native title graph:
  `<veil_graphic><area flow border><text text_id text font_id color shadow name>` (see `.wcst`).
- **Transitions & stinger**: `transitions.xml` (editor surface), `stinger_transitions_gui.xml`
  and command `cmd_show_manage_stinger_transitions_window`; three transition slots
  (`cmd_switch_1..3`), five speeds, transition bank pref.
- **PTZ**: `ptz_controller_gui.txt` (17 KB UI) — ONVIF/PTZ camera controls; `pref_enable_onvif_discovery`.

## 6. Presets — full inventory

`evidence/wirecast-presets.tsv` lists all 326 presets with group, `movie/@format`, uuid,
`isDefaultInGUI`, video codec, WxH, fps, kbps, audio codec, profile. Distinct schema attributes
observed: `preset @name @type="encoder" @preset_supported="1" @uuid @merge_version="5" @group
[@isDefaultInGUI]`; `movie @format`; video `<track @type="1986618479" @mo_enabled @mo_width
@mo_height @codecname @target_bit_rate @fps @timescale @colourspace @limit_bit_rate @profile
@key_frame_rate @timecode_on @timecode_interval @compressed>`; audio `<track @type="1635083375"
@mo_enabled @codecname @bps @channels @samplerate @timescale @target_bit_rate>`. Group totals:
Twitch 47, youtube 61, Ustream 39, Facebook 28, Vimeo 40, Flash 57, SRT 9, MezzanineMOV 6,
Limelight 9, Quicktime 8, Windows Media 9, UstreamLegacy 8, LinkedIn 1, azure 4. **[O]**

## 7. Trial / licence / welcome web surfaces (file inventory) **[O]**

- `rsrc\OfflineTrialWorkflow\`: `trialInProgress.html`, `trialOffline.html`, `trialEnded.html` +
  assets (css, fonts, images, Localize.js, jquery).
- `rsrc\ExpireLicensePages\`: `evalDemo.html`, `expiredCanUse.html`, `expiredCantUse.html`,
  `oldVersion.html`, `subscriptionExpired.html` + per-page `*Localize.js`,
  `licensingWirecast.js`, css/fonts/jQuery. These pages define the user-visible licence states
  (evaluation/demo, expired-but-usable, expired-unusable, old version, subscription expired).
- `rsrc\pages\welcome\`: `index.html` + `assets\index.js` (216 KB), `index.css`, Inter font,
  Wirecast icon, background (served at localhost:8789 `/pages/welcome/index.html`).
- Scripting docs bundled: `cmd_open_scripting_doc`, `cmd_open_scripting_examples` (Win only).

## 8. Widget SDK (`rsrc\sources\WidgetSDK\`) **[O]**

`common/scripts/widget.js` (20,437 B) is a jQuery-era widget runtime: `WidgetObjectConfigurator()`
adds font settings, gradient background, shadow (`applyFontSettings`, `applyGradientSettings`,
`applyShadowSettings` using `WidgetSettingsSingleton()`; settings store from `settings.js`),
listing population with `listingPayload`/`LAYOUT_HORIZONTAL`, uses `applicationInfo()` of the host.
Widgets are HTML/CSS/JS documents (sample `stats` uses d3 v? + jQuery 3.7.1 skin + gear/zoom icons)
receiving stats JSON from the host. Implementers MUST provide a documented JS bridge equivalent
(settings object, application info, stats feed, listing data) — exact SDK API surface to be frozen
as WC-Q-06 (not yet reverse-engineered beyond these names).

## 9. Additions to open questions
- WC-Q-06: Widget SDK host bridge (functions/events in `settings.js`/`widget.js` beyond names above).
- WC-Q-07: `page_msd`/`page_advanced` full option lists and enum value sets (consult
  `wirecast-prefs-titles.tsv` and GUI text during ask-loop).
- WC-Q-08: Destination-specific dialogs (facebook/linkedin/youtube/vimeo/etc.) option semantics —
  the XML only gives labels; field semantics need live verification or spec-team answers.

## 10. Addendum — 2026-12-18 RE pass (W2/W3/W5)

- Resource tables regenerated: keymap 173, prefs titles 193 (added windowbar tabs/column headers/bevel
  buttons), filters 64 (12 sets; 58 with description; 7 separators), shot templates 59 inputs across
  19 templates (+28 standalone template XMLs), scene list 21 (14 scene + 7 transition), veil
  templates 113 (32 categories / 110 images), windows 8 in wirecast.xml (+52 other windows in 42 XMLs).
- Scriptdocs: 49 HTML pages (39 member pages; no events; empty version/date placeholders). Three
  broken link targets (iDocument_AssetCount, iDocument_AssetByIndex, phantom iDocLayer_AssetByIndex);
  AssetCount()/AssetByIndex() confirmed on Document, 1-based via wirecast_missing_assets.pl.
- Widget SDK: page->host `window.hostApp.execute('apply_widget_settings'|'selectSystemFont', json)`,
  host->page `GetWidgetSettings/SetWidgetSettings/LoadSettings/ApplyWidgetSettingsToWidget/...`;
  native shim in ewWebBrowser.dll (`window.chrome.webview.hostObjects.wirecast.execute`).
- Stats page polls `/api/v1/stats.json` + `/api/v1/stats/legend.json` every 1000 ms; response array
  `{id, time_span_usec[3], points[[usec,value]], range_max}`; legend `{system[], outputs[], names{}}`.
- 18 scripting examples across C#/VB.NET/Perl; 7 sample-vs-doc conflicts recorded (compare_method
  omission, transition token `faster` vs `fast`, 0- vs 1-based ShotIDByIndex, PNG vs JPEG snapshot).
