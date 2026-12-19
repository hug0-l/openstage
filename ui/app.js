/* OpenStage Web GUI — vanilla JS, no dependencies, same-origin fetches only.
 * Own visuals and code. Workspace: 11-menu bar, Preview/Program monitors with
 * real local media (via /api/v1/media) or generated SVG slates, transport,
 * WebAudio analyser meters, transition bar, 6-tab Inspector, Shot Bin with
 * playlists, Output Settings, 9-page Preferences, About and Recordings. */
(function () {
  'use strict';

  var POLL_MS = 1500;
  var SPEED_ORDER = ['slowest', 'slow', 'normal', 'fast', 'fastest'];
  var SPEED_LABELS = { slowest: 'Slowest', slow: 'Slow', normal: 'Normal', fast: 'Fast', fastest: 'Fastest' };
  var DEFAULT_SPEEDS = { slowest: 2000, slow: 1200, normal: 800, fast: 400, fastest: 150 };
  var FALLBACK_LAYERS = ['Title', 'Foreground', 'Normal', 'Background', 'Audio'];
  var LAYOUTS = ['both', 'preview', 'live'];
  var PREFS_PAGES = ['general', 'canvas', 'shot-display', 'update', 'shortcuts', 'controllers', 'advanced', 'debug', 'private'];
  var INSPECTOR_TABS = ['shot', 'video', 'audio', 'chroma', 'motion', 'misc'];
  var HIGHLIGHT_KEY = 'openstage.gui.highlight';
  var SELECTION_KEY = 'openstage.gui.selection';
  var EVENT_LOG_MAX = 200;
  var METER_SEGMENTS = 14;
  var SHORTCUTS = [
    { keys: 'G', action: 'Go — take the selected shot live on the selected layer' },
    { keys: '1 / 2', action: 'Select transition slot 1 or 2 (persisted via transition-slot)' },
    { keys: 'Space', action: 'Play or pause the preview media element' },
    { keys: 'R', action: 'Start / stop Record To Disk' },
    { keys: 'S', action: 'Create snapshot (writes a PNG slate into the snapshots directory)' },
    { keys: 'I', action: 'Toggle ISO record' },
    { keys: 'F', action: 'Toggle full screen' },
    { keys: 'Ctrl + S', action: 'Save the current document to its loaded .wcst path' },
    { keys: 'Alt + ↑ / Alt + ↓', action: 'Select the previous / next layer' },
    { keys: '?', action: 'Open Preferences on the Keyboard Shortcuts page' },
    { keys: 'Esc', action: 'Close the open menu or dialog' }
  ];
  var EXT_KINDS = {
    png: 'image', jpg: 'image', jpeg: 'image', gif: 'image', webp: 'image', bmp: 'image', svg: 'image', avif: 'image',
    mp4: 'video', m4v: 'video', webm: 'video', mov: 'video', mkv: 'video', ogv: 'video', ts: 'video',
    mp3: 'audio', wav: 'audio', ogg: 'audio', oga: 'audio', m4a: 'audio', aac: 'audio', flac: 'audio'
  };
  var INSPECTOR_PATTERNS = {
    video: ['video', 'width', 'height', 'size', 'position', 'scale', 'opacity', 'rotation', 'fps', 'frame', 'resolution', 'aspect', 'crop', 'media-type', 'url'],
    audio: ['audio', 'volume', 'gain', 'pan', 'mute', 'balance', 'delay', 'loudness'],
    chroma: ['chroma', 'key', 'spill', 'threshold', 'tolerance', 'matte', 'green', 'blue', 'color'],
    motion: ['motion', 'build', 'fade', 'spin', 'ease', 'transition', 'duration', 'speed']
  };

  function $(id) { return document.getElementById(id); }

  var el = {
    menubar: $('menubar'),
    conn: $('connection-status'), connLabel: $('connection-label'),
    statusConn: $('status-conn'), statusConnItem: $('status-conn-item'),
    docPill: $('doc-pill-name'),
    openForm: $('open-form'), openPath: $('open-path'), openBtn: $('open-btn'),
    statusDoc: $('status-doc'), statusAutoLive: $('status-autolive'),
    statusSpeed: $('status-speed'), statusLatency: $('status-latency'),
    menuAutoLive: $('menu-autolive-state'), menuIsoState: $('menu-iso-state'),
    chipStream: $('chip-stream'), chipStreamValue: $('chip-stream-value'),
    chipRecord: $('chip-record'), chipRecordValue: $('chip-record-value'),
    chipIso: $('chip-iso'), chipIsoValue: $('chip-iso-value'),
    layoutTabs: document.querySelectorAll('[data-action="layout"]'),
    highlight: $('highlight-border'), monitorStage: $('monitor-stage'),
    previewLayerChip: $('preview-layer-chip'), previewKicker: $('preview-kicker'),
    previewShotName: $('preview-shot-name'), previewShotMeta: $('preview-shot-meta'),
    previewCenter: $('preview-center'), previewMediaHost: $('preview-media'),
    previewSlate: $('preview-slate'), previewCaption: $('preview-caption'),
    programLiveCount: $('program-live-count'), programEmpty: $('program-empty'),
    programLiveList: $('program-live-list'), programMediaHost: $('program-media'),
    programSlate: $('program-slate'), programCaption: $('program-caption'),
    programFootText: $('program-foot-text'),
    transitionBar: $('transition-bar'), transitionLabel: $('transition-label'),
    transitionMeta: $('transition-meta'), transitionFill: $('transition-fill'),
    speedSelector: $('speed-selector'), autoLive: $('auto-live'),
    goBtn: $('go-btn'), goSub: $('go-sub'),
    mediaPrev: $('media-prev'), mediaPlay: $('media-play'), mediaPause: $('media-pause'), mediaNext: $('media-next'),
    transportTime: $('transport-time'), transportTrack: $('transport-track'), transportKnob: $('transport-knob'),
    inspectorTabs: $('inspector-tabs'), inspectorTargetChip: $('inspector-target-chip'),
    shotEmpty: $('inspector-shot-empty'), shotProps: $('inspector-shot-props'),
    shotName: $('insp-shot-name'), shotKind: $('insp-shot-kind'),
    shotLayer: $('insp-shot-layer'), shotId: $('insp-shot-id'), shotState: $('insp-shot-state'),
    shotMedia: $('insp-shot-media'), shotUid: $('insp-shot-uid'),
    inspVideo: $('insp-video'), inspAudio: $('insp-audio'), inspChroma: $('insp-chroma'),
    inspMotion: $('insp-motion'), inspMisc: $('insp-misc'),
    inspVideoTag: $('insp-video-tag'), inspAudioTag: $('insp-audio-tag'), inspChromaTag: $('insp-chroma-tag'),
    inspMotionTag: $('insp-motion-tag'), inspMiscTag: $('insp-misc-tag'),
    shotBinTabs: $('shot-bin-tabs'), shotBinSummary: $('shot-bin-summary'),
    binMain: $('bin-main'), playlistEditor: $('playlist-editor'), playlistName: $('playlist-name'),
    playlistCount: $('playlist-count'), playlistUnique: $('playlist-unique'), playlistOnair: $('playlist-onair'),
    playlistSlotStrip: $('playlist-slot-strip'), playlistChips: $('playlist-chips'), playlistPicker: $('playlist-picker'),
    playlistAddSelected: $('playlist-add-selected'), playlistClear: $('playlist-clear'),
    layerList: $('layer-list'),
    rawState: $('raw-state'), rawUpdated: $('raw-updated'),
    outputDialog: $('output-settings-dialog'), broadcastChip: $('broadcast-chip'),
    destCount: $('dest-count'), destList: $('dest-list'), destDetail: $('dest-detail'),
    destForm: $('dest-form'), destInput: $('dest-input'), destAddBtn: $('dest-add-btn'),
    destKeyInput: $('dest-key-input'), destProtocolSelect: $('dest-protocol-select'), destProtocolHint: $('dest-protocol-hint'),
    uiLanguage: $('ui-language'),
    outputAddFocus: $('output-add-focus'), broadcastStop: $('broadcast-stop'),
    recordToggle: $('record-toggle'), recordToggleLabel: $('record-toggle-label'),
    recordTimer: $('record-timer'), recordDetail: $('record-detail'),
    isoToggle: $('iso-toggle'), snapshotBtn: $('snapshot-btn'), snapshotDetail: $('snapshot-detail'),
    prefsDialog: $('preferences-dialog'), prefsNav: $('prefs-nav'),
    prefDoc: $('pref-doc'), prefDocPath: $('pref-doc-path'), prefAutoLive: $('pref-autolive'), prefSpeed: $('pref-speed'),
    prefSettingsFile: $('pref-settings-file'),
    prefLatTarget: $('pref-lat-target'), prefLatDelay: $('pref-lat-delay'),
    prefLatDrift: $('pref-lat-drift'), prefLatStep: $('pref-lat-step'),
    prefGeneralForm: $('pref-general-form'), prefInputLatency: $('pref-input-latency'),
    prefInputSnapshots: $('pref-input-snapshots'), prefInputAutoliveOpen: $('pref-input-autolive-open'),
    prefCanvasForm: $('pref-canvas-form'), prefInputCanvasW: $('pref-input-canvas-w'),
    prefInputCanvasH: $('pref-input-canvas-h'), prefInputCanvasFps: $('pref-input-canvas-fps'),
    prefCanvasCurrent: $('pref-canvas-current'),
    prefDisplayForm: $('pref-display-form'), prefInputShowIds: $('pref-input-show-ids'),
    prefInputShowLayerNum: $('pref-input-show-layer-num'), prefInputCompact: $('pref-input-compact'),
    prefUpdateVersion: $('pref-update-version'), prefUpdateSource: $('pref-update-source'),
    prefUpdateChecked: $('pref-update-checked'), prefCheckUpdate: $('pref-check-update'),
    prefUpdateResult: $('pref-update-result'),
    prefShortcuts: $('pref-shortcuts'), prefControllers: $('pref-controllers'),
    prefAdvancedJson: $('pref-advanced-json'), prefRefreshAdvanced: $('pref-refresh-advanced'),
    prefCopyAdvanced: $('pref-copy-advanced'),
    prefDebugMeta: $('pref-debug-meta'), prefDebugLog: $('pref-debug-log'),
    prefDebugRefresh: $('pref-debug-refresh'), prefDebugClear: $('pref-debug-clear'),
    prefPrivateForm: $('pref-private-form'), prefInputRememberSelection: $('pref-input-remember-selection'),
    prefInputHighlightBorders: $('pref-input-highlight-borders'), prefInputConfirmClear: $('pref-input-confirm-clear'),
    recordingsDialog: $('recordings-dialog'), recordingsList: $('recordings-list'), snapshotsList: $('snapshots-list'),
    aboutDialog: $('about-dialog'), aboutServer: $('about-server'),
    aboutSession: $('about-session'), aboutDoc: $('about-doc'), aboutFeed: $('about-feed'),
    openStudioTools: $('open-studio-tools'), studioDialog: $('studio-tools-dialog'),
    studioProgramInputs: $('studio-program-inputs'), studioProgramOut: $('studio-program-out'),
    studioProgramWidth: $('studio-program-width'), studioProgramHeight: $('studio-program-height'),
    studioProgramFps: $('studio-program-fps'), studioProgramDuration: $('studio-program-duration'),
    studioProgramConfigureBtn: $('studio-program-configure-btn'), studioProgramRenderBtn: $('studio-program-render-btn'),
    studioProgramResult: $('studio-program-result'),
    studioStingerA: $('studio-stinger-a'), studioStingerB: $('studio-stinger-b'),
    studioStingerMovie: $('studio-stinger-movie'), studioStingerOut: $('studio-stinger-out'),
    studioStingerOffset: $('studio-stinger-offset'), studioStingerIn: $('studio-stinger-in'),
    studioStingerOutOffset: $('studio-stinger-out-offset'), studioStingerUseAudio: $('studio-stinger-use-audio'),
    studioStingerRenderBtn: $('studio-stinger-render-btn'), studioStingerResult: $('studio-stinger-result'),
    studioMsBase: $('studio-ms-base'), studioMsSession: $('studio-ms-session'), studioMsRegion: $('studio-ms-region'),
    studioMsDestId: $('studio-ms-dest-id'), studioMsDestUrl: $('studio-ms-dest-url'), studioMsDestKey: $('studio-ms-dest-key'),
    studioMsBaseBtn: $('studio-ms-base-btn'), studioMsCreateBtn: $('studio-ms-create-btn'), studioMsAddBtn: $('studio-ms-add-btn'),
    studioMsStartBtn: $('studio-ms-start-btn'), studioMsStopBtn: $('studio-ms-stop-btn'), studioMsCheckBtn: $('studio-ms-check-btn'),
    studioMsDeleteBtn: $('studio-ms-delete-btn'), studioMsState: $('studio-ms-state'),
    studioAudioPath: $('studio-audio-path'), studioAudioFeed: $('studio-audio-feed'),
    studioAudioAnalyzeBtn: $('studio-audio-analyze-btn'), studioAudioResult: $('studio-audio-result'),
    studioMeters: $('studio-meters'), studioAvSync: $('studio-av-sync'), studioTransitionBank: $('studio-transition-bank'),
    toast: $('toast')
  };

  /* ---------- i18n (English / Traditional Chinese) ---------- */
  var I18N_KEY = 'openstage.gui.lang';
  var UI_LANG = 'en';
  var I18N_ZH_HANT = {
    'Language': '語言',
    'Interface language': '介面語言',
    'Live production console': '直播製作控制台',
    'Open .wcst': '開啟 .wcst',
    'Load': '載入',
    'Document': '文件',
    'Connecting…': '連線中…',
    'Connected': '已連線',
    'Disconnected': '未連線',
    'Output Settings': '輸出設定',
    'Studio Tools': '工作室工具',
    'Close Output Settings': '關閉輸出設定',
    'Close Studio Tools': '關閉工作室工具',
    'Close Preferences': '關閉偏好設定',
    'Close': '關閉',
    'Stream': '串流',
    'Record': '錄製',
    'Off': '關閉',
    'On': '開啟',
    'Live + Preview': '直播 + 預覽',
    'Preview Only': '僅預覽',
    'Live Only': '僅直播',
    'Destinations': '輸出目的地',
    'Destination detail': '目的地詳細資料',
    'Destination': '目的地',
    'Destination:': '目的地：',
    'Name:': '名稱：',
    'State:': '狀態：',
    'Active output:': '目前輸出：',
    'Target:': '目標：',
    'Stream key:': '串流金鑰：',
    'Protocol:': '協定：',
    'add': '新增',
    'Add': '新增',
    'Add…': '新增…',
    'Select a destination to edit it on the right. Only one destination can be live at a time.':
      '在右側選取目的地以檢視。同一時間僅能有一個目的地直播。',
    'No destinations yet. Add one below, then select it to start broadcasting.':
      '尚無輸出目的地。請在下方新增，然後選取以開始直播。',
    'No destination selected. Add a destination below, then select it to start a broadcast.':
      '尚未選取目的地。請在下方新增目的地，然後選取以開始直播。',
    'Broadcasting': '直播中',
    'Idle': '閒置',
    'On air': '直播中',
    'Off air': '未上線',
    'Start broadcast': '開始直播',
    'Stop broadcast': '停止直播',
    'none': '無',
    'Recording & capture': '錄製與擷取',
    'Start recording': '開始錄製',
    'Stop recording': '停止錄製',
    'ISO record': 'ISO 錄製',
    'Snapshot': '快照',
    'Not recording.': '未錄製。',
    'No snapshots taken.': '尚未拍攝快照。',
    'Destination added: ': '已新增目的地：',
    'Enter a stream target first.': '請先輸入串流目標。',
    'Stream target': '串流目標',
    'Stream key': '串流金鑰',
    'Stream protocol': '串流協定',
    'Auto protocol': '自動偵測協定',
    'Stream target: rtmp://host/app, srt://host:port, HLS URL, udp://host:port…':
      '串流目標：rtmp://host/app、srt://host:port、HLS URL、udp://host:port…',
    'Stream key (separate entry; optional if target already includes it)':
      '串流金鑰（分開輸入；若目標網址已含金鑰可留空）',
    'Stream target and stream key are entered separately. RTMP/RTMPS joins target + key; SRT/RIST uses streamid=; HLS/DASH/RTSP/WebRTC tokens depend on the target URL.':
      '串流目標與串流金鑰分開輸入。RTMP/RTMPS 會將目標與金鑰串接；SRT/RIST 使用 streamid=；HLS/DASH/RTSP/WebRTC 依目標網址格式處理。',
    'Studio': '工作室',
    'Program compositor (ffmpeg)': '節目合成器（ffmpeg）',
    'One layer per line: path|x|y|width|height[|chroma:color:similarity:blend | luma:threshold:tolerance:softness | alpha]. Chroma key accepts color names or hex; alpha preserves PNG/WebM transparency. Configured inputs make Start Broadcast and Record render a real MP4 preview.':
      '每行一個圖層：path|x|y|width|height[|chroma:color:similarity:blend | luma:threshold:tolerance:softness | alpha]。去背色鍵可使用顏色名稱或十六進位色碼；alpha 保留 PNG/WebM 透明度。設定輸入後，開始直播與錄製會輸出真實 MP4 預覽。',
    'Out (mp4)': '輸出 (mp4)',
    'Width': '寬度',
    'Height': '高度',
    'FPS': '影格率',
    'Duration (s)': '長度（秒）',
    'Configure inputs': '設定輸入',
    'Render program preview': '輸出節目預覽',
    'Stinger / transition': '轉場動畫 / 過場',
    'Render stinger': '輸出轉場動畫',
    'Multistream destinations': '多目的地串流',
    'Controller base URL (optional, http only)': '控制器網址（選填，僅限本機代理）',
    'Session id': '工作階段 ID',
    'Region': '區域',
    'Destination id': '目的地 ID',
    'RTMP URL': 'RTMP 網址',
    'RTMP key': 'RTMP 金鑰',
    'Apply base URL': '套用控制器網址',
    'Create session': '建立工作階段',
    'Add destination': '新增目的地',
    'Start': '開始',
    'Check': '檢查',
    'Stop': '停止',
    'Delete session': '刪除工作階段',
    'Audio analysis, meters & A/V sync': '音訊分析、音量表與影音同步',
    'WAV / media file': 'WAV / 媒體檔案',
    'Feed latency governor': '送入延遲調節器',
    'Analyze audio': '分析音訊',
    'Language': '語言',
    'Language and UI': '語言與介面',
    'Name:': '名稱：',
    'State:': '狀態：',
    'Destination:': '目的地：'
  };

  function detectLanguage() {
    var stored = null;
    try { stored = window.localStorage.getItem(I18N_KEY); } catch (e) { stored = null; }
    if (stored === 'en' || stored === 'zh-Hant') return stored;
    var nav = String((navigator && navigator.language) || 'en').toLowerCase();
    return nav.indexOf('zh') === 0 ? 'zh-Hant' : 'en';
  }

  function t(text) {
    if (UI_LANG === 'zh-Hant' && Object.prototype.hasOwnProperty.call(I18N_ZH_HANT, text)) {
      return I18N_ZH_HANT[text];
    }
    return text;
  }

  function applyI18n(root) {
    if (!root || UI_LANG !== 'zh-Hant') return;
    var skipTags = { SCRIPT: 1, STYLE: 1, TEXTAREA: 1, CODE: 1, PRE: 1 };
    var walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, null);
    var node;
    while ((node = walker.nextNode())) {
      var parent = node.parentNode;
      if (!parent || skipTags[parent.nodeName]) continue;
      var raw = node.nodeValue || '';
      var key = raw.trim();
      if (!key || !Object.prototype.hasOwnProperty.call(I18N_ZH_HANT, key)) continue;
      var lead = raw.slice(0, raw.indexOf(key));
      var trail = raw.slice(raw.indexOf(key) + key.length);
      node.nodeValue = lead + I18N_ZH_HANT[key] + trail;
    }
    var attrs = ['placeholder', 'title', 'aria-label'];
    var all = root.querySelectorAll ? root.querySelectorAll('*') : [];
    for (var i = 0; i < all.length; i++) {
      var elm = all[i];
      if (skipTags[elm.nodeName]) continue;
      for (var a = 0; a < attrs.length; a++) {
        var attr = attrs[a];
        if (!elm.hasAttribute(attr)) continue;
        var val = elm.getAttribute(attr);
        if (Object.prototype.hasOwnProperty.call(I18N_ZH_HANT, val)) {
          elm.setAttribute(attr, I18N_ZH_HANT[val]);
        }
      }
    }
  }

  function initLanguage() {
    UI_LANG = detectLanguage();
    document.documentElement.lang = UI_LANG === 'zh-Hant' ? 'zh-Hant' : 'en';
    if (el.uiLanguage) {
      el.uiLanguage.value = UI_LANG;
      el.uiLanguage.addEventListener('change', function () {
        try { window.localStorage.setItem(I18N_KEY, el.uiLanguage.value); } catch (e) {}
        window.location.reload();
      });
    }
    applyI18n(document.body);
  }

  var state = {
    stats: null, latency: null, outputs: null, streaming: null, speedtest: null, settings: null,
    study: { meters: null, avSync: null, transitionBank: null, multistream: null, program: null },
    online: false, everConnected: false, lastError: null
  };
  var speedDurations = Object.assign({}, DEFAULT_SPEEDS);
  var serverClock = { qpcMs: 0, perfAt: 0 };
  var ui = {
    selectedLayer: 0,
    selectedShotId: null,
    inspectorTab: 'shot',
    shotBinTab: 'main',
    monitorLayout: 'both',
    highlightBorder: false,
    selectedDestination: null,
    prefsPage: 'general',
    updateCheck: null
  };
  var transition = { active: false, layer: null, durationMs: 0, startedPerf: 0, progress: 0, token: 0, raf: 0, resetTimer: 0 };
  var pollInFlight = false;
  var pollQueued = false;
  var pollMeta = { count: 0, failCount: 0, lastOkAt: null };
  var eventLog = [];
  var toastTimer = 0;
  var selectionRestored = false;
  var mediaState = {
    ctx: null,
    nodes: { preview: null, master: null },
    failed: {},
    preview: { key: null, path: null, kind: null, el: null },
    program: { key: null, path: null, kind: null, el: null }
  };
  var meter = { raf: 0 };

  try { ui.highlightBorder = window.localStorage.getItem(HIGHLIGHT_KEY) === '1'; } catch (err) { ui.highlightBorder = false; }

  /* ---------- helpers ---------- */

  function esc(value) {
    return String(value == null ? '' : value).replace(/[&<>"']/g, function (ch) {
      return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch];
    });
  }

  function setHtml(node, html) {
    if (!node || node.__lastHtml === html) return;
    node.__lastHtml = html;
    node.innerHTML = html;
  }

  function setText(node, text) {
    if (node && node.textContent !== text) node.textContent = text;
  }

  function pad2(n) { return n < 10 ? '0' + n : String(n); }

  function fmtMs(value) {
    return (typeof value === 'number' && isFinite(value)) ? (Math.round(value * 10) / 10) + ' ms' : '—';
  }

  function fmtClock(ms) {
    var total = Math.max(0, Math.floor(ms / 1000));
    var h = Math.floor(total / 3600);
    var m = Math.floor((total % 3600) / 60);
    var s = total % 60;
    return pad2(h) + ':' + pad2(m) + ':' + pad2(s);
  }

  function fmtTransport(sec) {
    sec = Math.max(0, Math.floor(sec || 0));
    return pad2(Math.floor(sec / 60)) + ':' + pad2(sec % 60);
  }

  function baseName(path) {
    if (!path) return '';
    var parts = String(path).split(/[\\/]/);
    return parts[parts.length - 1] || String(path);
  }

  function nowLabel() { return new Date().toLocaleTimeString(); }

  function logEvent(kind, message) {
    eventLog.unshift({ time: nowLabel(), kind: kind || 'info', message: String(message) });
    if (eventLog.length > EVENT_LOG_MAX) eventLog.length = EVENT_LOG_MAX;
  }

  function serverNowMs() {
    if (!serverClock.perfAt) return null;
    return Math.max(0, Math.round(serverClock.qpcMs + (performance.now() - serverClock.perfAt)));
  }

  function recordElapsedMs() {
    var out = state.outputs;
    var now = serverNowMs();
    if (!out || !out.activeRecording || now === null) return 0;
    return Math.max(0, now - out.activeRecording.startedMs);
  }

  function toast(message, kind) {
    if (!el.toast) return;
    el.toast.textContent = message;
    el.toast.className = 'toast toast--' + (kind || 'info');
    el.toast.hidden = false;
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(function () { el.toast.hidden = true; }, 3600);
  }

  function copyText(text, okMessage) {
    function fallback() {
      try {
        var ta = document.createElement('textarea');
        ta.value = text;
        ta.setAttribute('readonly', '');
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.select();
        var ok = document.execCommand && document.execCommand('copy');
        document.body.removeChild(ta);
        toast(ok ? okMessage : 'Clipboard unavailable — copy from Preferences › Advanced.', ok ? 'ok' : 'error');
      } catch (err) {
        toast('Clipboard unavailable — copy from Preferences › Advanced.', 'error');
      }
    }
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(function () { toast(okMessage, 'ok'); }, fallback);
    } else {
      fallback();
    }
  }

  /* ---------- data accessors ---------- */

  function settings() { return state.settings || {}; }
  function shotDisplay() {
    var d = settings().shot_display || {};
    return {
      show_shot_numbers: d.show_shot_numbers !== false,
      show_layer_badges: d.show_layer_badges !== false,
      compact_cards: !!d.compact_cards
    };
  }
  function privateFlags() {
    var p = settings().private || {};
    return {
      remember_selection: !!p.remember_selection,
      highlight_borders: !!p.highlight_borders,
      confirm_clear_playlist: p.confirm_clear_playlist !== false
    };
  }
  function canvasPrefs() {
    var c = settings().canvas || {};
    return { width: c.width || 1280, height: c.height || 720, fps: c.fps || 30 };
  }

  function docLayers() {
    var st = state.stats;
    if (st && Array.isArray(st.layers) && st.layers.length) return st.layers;
    return FALLBACK_LAYERS;
  }

  function layerName(index) {
    var layers = docLayers();
    return (index >= 0 && index < layers.length) ? layers[index] : ('Layer ' + (index + 1));
  }

  function layerNameByNumber(layer1) { return layerName(layer1 - 1); }

  function shotById(id) {
    if (!state.stats || !Array.isArray(state.stats.shots) || id == null) return null;
    for (var i = 0; i < state.stats.shots.length; i++) {
      if (state.stats.shots[i].id === id) return state.stats.shots[i];
    }
    return null;
  }

  function shotLabel(id) {
    if (id == null) return '—';
    var shot = shotById(id);
    return shot && shot.name ? shot.name : ('Shot ' + id);
  }

  function shotsOnLayer(layerIndex) {
    if (!state.stats || !Array.isArray(state.stats.shots)) return [];
    return state.stats.shots.filter(function (s) { return s.layer === layerIndex + 1; });
  }

  function previewId(layerIndex) {
    var st = state.stats;
    if (!st || !Array.isArray(st.preview) || st.preview[layerIndex] == null) return null;
    return st.preview[layerIndex];
  }

  function liveId(layerIndex) {
    var st = state.stats;
    if (!st || !Array.isArray(st.live) || st.live[layerIndex] == null) return null;
    return st.live[layerIndex];
  }

  function playlists() {
    var st = state.stats;
    return (st && Array.isArray(st.playlists)) ? st.playlists : [];
  }

  function activeTransitionSlot() {
    var st = state.stats;
    var n = st ? Number(st.activeTransition) : 1;
    return (n === 1 || n === 2) ? n : 1;
  }

  function applySpeedTable(stats) {
    var next = Object.assign({}, DEFAULT_SPEEDS);
    if (stats && Array.isArray(stats.transitionSpeeds)) {
      for (var i = 0; i < stats.transitionSpeeds.length; i++) {
        var entry = stats.transitionSpeeds[i];
        if (entry && typeof entry.speed === 'string' && typeof entry.durationMs === 'number' && entry.durationMs > 0) {
          next[entry.speed] = entry.durationMs;
        }
      }
    }
    speedDurations = next;
  }

  function speedOf(name) {
    return speedDurations[name] != null ? speedDurations[name] : DEFAULT_SPEEDS[name];
  }

  /** Shot id that Go would take live on `layer`: explicit UI selection on that layer, else the server preview. */
  function shotForLayerGo(layer) {
    if (ui.selectedLayer === layer && ui.selectedShotId != null && shotById(ui.selectedShotId)) return ui.selectedShotId;
    var pv = previewId(layer);
    if (pv != null && shotById(pv)) return pv;
    return null;
  }

  /** Preview-monitor target: explicit UI selection, else the selected layer's server preview. */
  function previewTarget() {
    if (ui.selectedShotId != null) {
      var s = shotById(ui.selectedShotId);
      if (s) return { shotId: ui.selectedShotId, explicit: true };
    }
    var p = previewId(ui.selectedLayer);
    return p != null ? { shotId: p, explicit: false } : null;
  }

  /** Shot shown in the Inspector: preview target, else the selected layer's live shot. */
  function inspectedShot() {
    var target = previewTarget();
    if (target) {
      var s = shotById(target.shotId);
      if (s) return s;
    }
    var lv = liveId(ui.selectedLayer);
    return lv != null ? shotById(lv) : null;
  }

  function shotStateText(shot) {
    if (!shot) return '—';
    var st = state.stats;
    var parts = [];
    if (st && Array.isArray(st.live) && st.live.indexOf(shot.id) !== -1) parts.push('Live');
    if (st && Array.isArray(st.preview) && st.preview.indexOf(shot.id) !== -1) parts.push('Preview');
    if (ui.selectedShotId === shot.id && ui.selectedLayer + 1 === shot.layer) parts.push('Selected');
    return parts.length ? parts.join(' · ') : 'Idle';
  }

  /* ---------- media helpers ---------- */

  function mediaKind(path) {
    if (!path) return null;
    var clean = String(path).split('?')[0].split('#')[0];
    var dot = clean.lastIndexOf('.');
    if (dot === -1) return null;
    var ext = clean.slice(dot + 1).toLowerCase();
    return EXT_KINDS[ext] || null;
  }

  function mediaUrl(path) { return '/api/v1/media?path=' + encodeURIComponent(path); }

  function slateHtml(shot, message, variant) {
    var isLive = variant === 'program';
    var name = shot ? (shot.name || ('Shot ' + shot.id)) : 'No shot';
    var kind = shot && shot.kind ? shot.kind : 'shot';
    var label = message || 'generated slate';
    var seed = 7;
    for (var i = 0; i < name.length; i++) seed = (seed * 31 + name.charCodeAt(i)) >>> 0;
    var colors = isLive ? ['#ff3b4e', '#ff8a4c', '#ffd27a', '#7a2c3d'] : ['#ffb020', '#ff8a4c', '#ffd27a', '#2a4474'];
    var bars = '';
    for (var b = 0; b < 6; b++) {
      var h = 20 + ((seed >> (b * 3)) & 31);
      bars += '<rect x="' + (b * 54) + '" y="' + (180 - h) + '" width="52" height="' + h + '" rx="3" fill="' + colors[(b + seed) % colors.length] + '"/>';
    }
    var clip = name.length > 26 ? name.slice(0, 25) + '…' : name;
    var font = name.length > 16 ? 16 : 22;
    return '<svg class="slate-svg" viewBox="0 0 320 180" role="img" aria-label="Generated ' + (isLive ? 'program' : 'preview') + ' slate for ' + esc(name) + '">' +
      '<defs><linearGradient id="slate-bg-' + variant + '" x1="0" y1="0" x2="1" y2="1">' +
      '<stop offset="0" stop-color="' + (isLive ? '#33141d' : '#16263f') + '"/><stop offset="1" stop-color="#070a12"/></linearGradient></defs>' +
      '<rect width="320" height="180" fill="url(#slate-bg-' + variant + ')"/>' +
      '<g opacity="0.42">' + bars + '</g>' +
      '<rect x="18" y="18" width="284" height="144" rx="9" fill="none" stroke="rgba(255,255,255,0.18)" stroke-dasharray="5 5"/>' +
      '<text x="28" y="40" fill="' + (isLive ? '#ff9aa4' : '#ffd27a') + '" font-size="9" font-weight="700" letter-spacing="1.6" font-family="Consolas, monospace">' + (isLive ? 'PROGRAM · LIVE SHOT' : 'PREVIEW · GENERATED SLATE') + '</text>' +
      '<text x="160" y="94" text-anchor="middle" fill="#ffffff" font-size="' + font + '" font-weight="700" font-family="Segoe UI, system-ui, sans-serif">' + esc(clip) + '</text>' +
      '<text x="160" y="117" text-anchor="middle" fill="#c7d2e4" font-size="11" font-family="Consolas, monospace">' + esc('kind: ' + kind + ' · shot #' + (shot ? shot.id : '—')) + '</text>' +
      '<text x="160" y="142" text-anchor="middle" fill="#9fb0c8" font-size="9" letter-spacing="1.1" font-family="Consolas, monospace">' + esc(String(label).toUpperCase()) + '</text>' +
      '</svg>';
  }

  function createMediaEl(kind, src, label) {
    var node;
    if (kind === 'image') {
      node = document.createElement('img');
      node.alt = label || 'Media';
      node.decoding = 'async';
    } else if (kind === 'video') {
      node = document.createElement('video');
      node.playsInline = true;
      node.setAttribute('playsinline', '');
      node.preload = 'metadata';
    } else {
      node = document.createElement('audio');
      node.preload = 'metadata';
    }
    node.className = 'stage-media-el';
    node.src = src;
    return node;
  }

  function ensureAudioContext() {
    if (mediaState.ctx) {
      if (mediaState.ctx.state === 'suspended') {
        var p = mediaState.ctx.resume();
        if (p && p.catch) p.catch(function () { /* resumed on the next user gesture */ });
      }
      return mediaState.ctx;
    }
    var Ctor = window.AudioContext || window.webkitAudioContext;
    if (!Ctor) return null;
    try { mediaState.ctx = new Ctor(); } catch (err) { mediaState.ctx = null; logEvent('warn', 'WebAudio unavailable: ' + (err && err.message ? err.message : err)); }
    return mediaState.ctx;
  }

  function detachAnalyser(role) {
    var n = mediaState.nodes[role];
    if (!n) return;
    try { n.source.disconnect(); } catch (e) { /* already disconnected */ }
    try { n.analyser.disconnect(); } catch (e) { /* already disconnected */ }
    if (n.gain) { try { n.gain.disconnect(); } catch (e) { /* already disconnected */ } }
    mediaState.nodes[role] = null;
  }

  /** Route a media element through a WebAudio analyser. `master` (program) goes
   *  through a zero-gain node so its level can be metered without doubling the
   *  preview audio output. Returns true when the analyser was attached. */
  function attachAnalyser(node, role) {
    if (!node || (node.tagName !== 'VIDEO' && node.tagName !== 'AUDIO')) return false;
    var existing = mediaState.nodes[role];
    if (existing && existing.el === node) return true;
    detachAnalyser(role);
    var ctx = ensureAudioContext();
    if (!ctx) return false;
    try {
      var source = ctx.createMediaElementSource(node);
      var analyser = ctx.createAnalyser();
      analyser.fftSize = 256;
      analyser.smoothingTimeConstant = 0.65;
      source.connect(analyser);
      var gain = null;
      if (role === 'master') {
        gain = ctx.createGain();
        gain.gain.value = 0;
        analyser.connect(gain);
        gain.connect(ctx.destination);
      } else {
        analyser.connect(ctx.destination);
      }
      mediaState.nodes[role] = { el: node, source: source, analyser: analyser, gain: gain, data: new Uint8Array(analyser.fftSize) };
      return true;
    } catch (err) {
      mediaState.nodes[role] = null;
      logEvent('warn', 'Audio analyser unavailable: ' + (err && err.message ? err.message : err));
      return false;
    }
  }

  function readLevel(role) {
    var n = mediaState.nodes[role];
    if (!n) return 0;
    n.analyser.getByteTimeDomainData(n.data);
    var sum = 0;
    for (var i = 0; i < n.data.length; i++) {
      var d = (n.data[i] - 128) / 128;
      sum += d * d;
    }
    var rms = Math.sqrt(sum / n.data.length);
    return Math.max(0, Math.min(1, rms * 4.2));
  }

  function anyMediaPlaying() {
    var p = mediaState.preview.el, g = mediaState.program.el;
    var pp = !!(p && (p.tagName === 'VIDEO' || p.tagName === 'AUDIO') && !p.paused && !p.ended);
    var gp = !!(g && (g.tagName === 'VIDEO' || g.tagName === 'AUDIO') && !g.paused && !g.ended);
    return pp || gp;
  }

  function renderMeters(levels) {
    var lv = levels || { preview: 0, master: 0 };
    var meters = document.querySelectorAll('.meter');
    for (var i = 0; i < meters.length; i++) {
      var kind = meters[i].getAttribute('data-meter');
      if (meters[i].children.length !== METER_SEGMENTS) {
        var segs = '';
        for (var s = 0; s < METER_SEGMENTS; s++) segs += '<span class="meter-seg"></span>';
        meters[i].innerHTML = segs;
      }
      var level = Math.max(0, Math.min(1, kind === 'master' ? lv.master : lv.preview));
      var lit = Math.round(level * METER_SEGMENTS);
      for (var c = 0; c < meters[i].children.length; c++) {
        var cls = 'meter-seg';
        if (c < lit) {
          cls += ' is-lit';
          if (c >= 12) cls += ' is-hot';
          else if (c >= 9) cls += ' is-warm';
        }
        if (meters[i].children[c].className !== cls) meters[i].children[c].className = cls;
      }
      var label = (kind === 'master' ? 'Master' : 'Preview') + ' audio level ' + Math.round(level * 100) + '%';
      if (meters[i].getAttribute('aria-label') !== label) meters[i].setAttribute('aria-label', label);
    }
  }

  function startMeterLoop() {
    if (meter.raf) return;
    function frame() {
      meter.raf = 0;
      if (!anyMediaPlaying()) {
        renderMeters({ preview: 0, master: 0 });
        return;
      }
      var lv = { preview: 0, master: 0 };
      var p = mediaState.preview.el;
      if (p && p.tagName && !p.paused && !p.ended) lv.preview = readLevel('preview');
      var g = mediaState.program.el;
      if (g && g.tagName && !g.paused && !g.ended) lv.master = Math.min(1, readLevel('master') * 1.1);
      renderMeters(lv);
      meter.raf = window.requestAnimationFrame(frame);
    }
    meter.raf = window.requestAnimationFrame(frame);
  }

  function markMediaFailed(path, role) {
    if (!path || mediaState.failed[path]) return;
    mediaState.failed[path] = true;
    logEvent('warn', 'Media unavailable on ' + role + ': ' + path);
    toast('Media could not be loaded — showing a generated slate for ' + baseName(path), 'error');
    render();
  }

  function destroyPreviewElement() {
    var p = mediaState.preview;
    if (p.el) {
      try { p.el.pause(); } catch (e) { /* ignore */ }
      detachAnalyser('preview');
      p.el = null;
    }
    p.kind = null;
    if (el.previewMediaHost) el.previewMediaHost.innerHTML = '';
  }

  function destroyProgramElement() {
    var g = mediaState.program;
    if (g.el) {
      try { g.el.pause(); } catch (e) { /* ignore */ }
      detachAnalyser('master');
      g.el = null;
    }
    g.kind = null;
    if (el.programMediaHost) el.programMediaHost.innerHTML = '';
  }

  function attachMediaEvents(node, role, path) {
    if (role === 'preview') {
      node.addEventListener('play', function () { startMeterLoop(); updateTransportButtons(); });
      node.addEventListener('pause', function () { updateTransportButtons(); });
      node.addEventListener('ended', function () { updateTransportButtons(); updateTransport(); });
      node.addEventListener('timeupdate', function () { updateTransport(); });
      node.addEventListener('loadedmetadata', function () { updateTransport(); });
      node.addEventListener('error', function () { markMediaFailed(path, 'preview'); });
    } else {
      node.addEventListener('play', function () { startMeterLoop(); });
      node.addEventListener('error', function () { markMediaFailed(path, 'program'); });
    }
  }

  function syncPreviewMedia(shot) {
    var p = mediaState.preview;
    var path = shot && shot.media ? String(shot.media) : null;
    var kind = path ? mediaKind(path) : null;
    var failed = !!(path && mediaState.failed[path]);
    var usable = !!(path && kind && !failed);
    var wantKind = usable ? kind : null;
    var key = shot ? (String(shot.id) + '|' + (path || '')) : null;
    if (key !== p.key || p.kind !== wantKind) {
      destroyPreviewElement();
      p.key = key;
      p.path = path;
      if (usable) {
        var node = createMediaEl(kind, mediaUrl(path), shot.name || ('Shot ' + shot.id));
        attachMediaEvents(node, 'preview', path);
        el.previewMediaHost.innerHTML = '';
        el.previewMediaHost.appendChild(node);
        p.el = node;
        p.kind = kind;
        if (kind === 'video' || kind === 'audio') attachAnalyser(node, 'preview');
      }
    }
    var showMedia = usable && kind !== 'audio';
    if (el.previewMediaHost) {
      el.previewMediaHost.hidden = !showMedia;
      el.previewMediaHost.classList.toggle('is-image', showMedia && kind === 'image');
    }
    if (el.previewSlate) {
      el.previewSlate.hidden = !shot || showMedia;
      if (shot && !showMedia) {
        var label = failed ? 'media file unavailable — slate' : (kind === 'audio' ? 'audio source — press Play' : 'generated slate');
        setHtml(el.previewSlate, slateHtml(shot, label, 'preview'));
      }
    }
    if (el.previewCenter) el.previewCenter.hidden = !!shot;
    if (el.previewCaption) el.previewCaption.hidden = !shot;
    updateTransport();
    updateTransportButtons();
  }

  function syncProgramMedia(liveRows) {
    var g = mediaState.program;
    if (!liveRows.length) {
      if (g.key !== null) {
        destroyProgramElement();
        g.key = null;
        g.path = null;
      }
      if (el.programMediaHost) el.programMediaHost.hidden = true;
      if (el.programSlate) el.programSlate.hidden = true;
      if (el.programCaption) el.programCaption.hidden = true;
      return;
    }
    var primary = liveRows.filter(function (r) { return r.layer === ui.selectedLayer; })[0] || liveRows[0];
    var shot = primary.shot;
    var path = shot && shot.media ? String(shot.media) : null;
    var kind = path ? mediaKind(path) : null;
    var failed = !!(path && mediaState.failed[path]);
    var usable = !!(path && kind && !failed);
    var wantKind = usable ? kind : null;
    var key = String(primary.layer) + '|' + (shot ? shot.id : 0) + '|' + (path || '');
    if (key !== g.key || g.kind !== wantKind) {
      destroyProgramElement();
      g.key = key;
      g.path = path;
      g.kind = null;
      if (usable) {
        var node = createMediaEl(kind, mediaUrl(path), (shot && shot.name) || ('Shot ' + primary.shotId));
        // Muted until the zero-gain analyser takes over, so program audio is metered but never doubled.
        node.muted = true;
        node.setAttribute('muted', '');
        node.loop = true;
        node.setAttribute('loop', '');
        attachMediaEvents(node, 'program', path);
        el.programMediaHost.innerHTML = '';
        el.programMediaHost.appendChild(node);
        g.el = node;
        g.kind = kind;
        if (attachAnalyser(node, 'master')) {
          node.muted = false;
          node.removeAttribute('muted');
        }
        if (kind === 'video' || kind === 'audio') {
          var pr = node.play();
          if (pr && pr.catch) pr.catch(function () { /* autoplay may be blocked until the next user gesture */ });
        }
      }
    }
    var showMedia = usable && kind !== 'audio';
    if (el.programMediaHost) {
      el.programMediaHost.hidden = !showMedia;
      el.programMediaHost.classList.toggle('is-image', showMedia && kind === 'image');
    }
    if (el.programSlate) {
      el.programSlate.hidden = showMedia;
      if (!showMedia) {
        var label = failed ? 'media file unavailable — slate' : (kind === 'audio' ? 'audio source — live' : 'generated slate');
        setHtml(el.programSlate, slateHtml(shot || { id: primary.shotId, name: 'Unknown shot', kind: 'missing' }, label, 'program'));
      }
    }
    if (el.programCaption) {
      el.programCaption.hidden = false;
      var capName = (shot && shot.name) || ('Shot ' + primary.shotId);
      setHtml(el.programCaption,
        '<span class="caption-label">Live · ' + esc(primary.name) + '</span>' +
        '<span class="caption-title">' + esc(capName) + '</span>' +
        '<span class="caption-meta">#' + primary.shotId + (shot && shot.kind ? ' · ' + esc(shot.kind) : '') + (path ? ' · ' + esc(baseName(path)) : ' · slate') + '</span>');
    }
  }

  function activePreviewElement() {
    var p = mediaState.preview;
    return (p.el && (p.kind === 'video' || p.kind === 'audio')) ? p.el : null;
  }

  function mediaDuration(node) {
    var d = node && node.duration;
    return (typeof d === 'number' && isFinite(d) && d > 0) ? d : 0;
  }

  function updateTransportButtons() {
    var node = activePreviewElement();
    var playing = !!(node && !node.paused && !node.ended);
    if (el.mediaPlay) {
      el.mediaPlay.classList.toggle('is-active', playing);
      el.mediaPlay.disabled = !node;
      el.mediaPlay.title = node ? 'Play preview media (Space)' : 'No playable video/audio in preview (generated slate)';
    }
    if (el.mediaPause) {
      el.mediaPause.disabled = !node;
      el.mediaPause.classList.toggle('is-active', !!node && !playing);
    }
  }

  function updateTransport() {
    if (!el.transportTime) return;
    var node = activePreviewElement();
    var track = el.transportTrack;
    if (!node) {
      setText(el.transportTime, '00:00');
      if (el.transportKnob) el.transportKnob.style.left = '0%';
      if (track) {
        track.setAttribute('aria-valuenow', '0');
        track.setAttribute('aria-valuetext', inspectedShot() ? 'No playable media — generated slate' : 'No shot selected');
      }
      return;
    }
    var cur = node.currentTime || 0;
    var dur = mediaDuration(node);
    var ratio = dur ? Math.max(0, Math.min(1, cur / dur)) : 0;
    setText(el.transportTime, fmtTransport(cur) + (dur ? ' / ' + fmtTransport(dur) : ''));
    if (el.transportKnob) el.transportKnob.style.left = (ratio * 100) + '%';
    if (track) {
      track.setAttribute('aria-valuenow', String(Math.round(ratio * 100)));
      track.setAttribute('aria-valuetext', fmtTransport(cur) + (dur ? ' of ' + fmtTransport(dur) : ''));
    }
  }

  /* ---------- menus ---------- */

  function closeSubmenus(except) {
    if (!el.menubar) return;
    var wraps = el.menubar.querySelectorAll('.menu-sub-wrap.is-open');
    for (var i = 0; i < wraps.length; i++) {
      if (wraps[i] === except) continue;
      wraps[i].classList.remove('is-open');
      var b = wraps[i].querySelector('.menu-sub-trigger');
      if (b) b.setAttribute('aria-expanded', 'false');
    }
  }

  function closeAllMenus() {
    if (!el.menubar) return;
    var open = el.menubar.querySelectorAll('.menu.is-open');
    for (var i = 0; i < open.length; i++) {
      open[i].classList.remove('is-open');
      var btn = open[i].querySelector('.menu-btn');
      if (btn) btn.setAttribute('aria-expanded', 'false');
    }
    closeSubmenus();
  }

  function openMenu(menu) {
    closeAllMenus();
    menu.classList.add('is-open');
    var btn = menu.querySelector('.menu-btn');
    if (btn) btn.setAttribute('aria-expanded', 'true');
  }

  function runCommand(cmd) {
    if (!cmd) return;
    if (cmd.indexOf('select-layer:') === 0) { onSelectLayer(Number(cmd.slice('select-layer:'.length))); return; }
    if (cmd.indexOf('speed:') === 0) { onSpeed(cmd.slice('speed:'.length)); return; }
    if (cmd.indexOf('layout:') === 0) { onLayout(cmd.slice('layout:'.length)); return; }
    if (cmd.indexOf('canvas:') === 0) {
      var dims = cmd.slice('canvas:'.length).split('x');
      onCanvasPreset(Number(dims[0]), Number(dims[1]));
      return;
    }
    if (cmd.indexOf('slot:') === 0) { onSlotSelect(Number(cmd.slice('slot:'.length))); return; }
    switch (cmd) {
      case 'focus-open':
        el.openPath.focus();
        el.openPath.select();
        toast('Enter the path of a .wcst document and press Load.', 'info');
        break;
      case 'save': onSave(); break;
      case 'preferences': openDialog('preferences'); break;
      case 'shortcuts': openPrefsPage('shortcuts'); break;
      case 'debug': openPrefsPage('debug'); break;
      case 'about': openDialog('about'); break;
      case 'output-settings': openDialog('output-settings'); break;
      case 'show-recordings': openDialog('recordings'); break;
      case 'go': onGo(ui.selectedLayer); break;
      case 'auto-live-toggle': onAutoLiveChange(!(state.stats && state.stats.autoLive)); break;
      case 'toggle-record': onRecordToggle(); break;
      case 'snapshot': onSnapshot(); break;
      case 'iso-toggle': onIsoToggle(); break;
      case 'broadcast-smart': onBroadcastSmart(); break;
      case 'fullscreen': onFullscreen(); break;
      case 'layer-prev': onSelectLayer(ui.selectedLayer - 1); break;
      case 'layer-next': onSelectLayer(ui.selectedLayer + 1); break;
      case 'media-play': onMediaPlay(); break;
      case 'media-pause': onMediaPause(); break;
      case 'media-prev': onMediaPrev(); break;
      case 'media-next': onMediaNext(); break;
      case 'refresh-now':
        logEvent('info', 'Manual state refresh requested');
        poll();
        break;
      case 'copy-diagnostics':
        copyText(JSON.stringify(diagnosticsObject(), null, 2), 'Diagnostics copied to clipboard');
        break;
      case 'copy-output-status':
        copyText(JSON.stringify({ document: state.stats && state.stats.document, outputs: state.outputs || null }, null, 2), 'Output status copied to clipboard');
        break;
      case 'clear-event-log':
        eventLog = [];
        renderPreferences();
        toast('Event log cleared', 'info');
        break;
      default: break;
    }
  }

  /* ---------- dialogs ---------- */

  function dialogFor(name) {
    if (name === 'output-settings') return el.outputDialog;
    if (name === 'preferences') return el.prefsDialog;
    if (name === 'about') return el.aboutDialog;
    if (name === 'recordings') return el.recordingsDialog;
    if (name === 'studio-tools') return el.studioDialog;
    return null;
  }

  function openDialog(name) {
    var dlg = dialogFor(name);
    if (!dlg) return;
    if (name === 'output-settings') {
      normalizeSelectedDestination();
      renderOutputs();
    } else if (name === 'preferences') {
      renderPreferences();
    } else if (name === 'about') {
      renderAbout();
    } else if (name === 'recordings') {
      renderRecordings();
    } else if (name === 'studio-tools') {
      renderStudioTools();
    }
    if (typeof dlg.showModal === 'function') {
      if (!dlg.open) dlg.showModal();
    } else {
      dlg.setAttribute('open', '');
    }
    applyI18n(dlg);
  }

  function openPrefsPage(page) {
    if (PREFS_PAGES.indexOf(page) === -1) page = 'general';
    ui.prefsPage = page;
    openDialog('preferences');
  }

  function closeDialog(dlg) {
    if (!dlg) return;
    if (typeof dlg.close === 'function' && dlg.open) dlg.close();
    else dlg.removeAttribute('open');
  }

  function normalizeSelectedDestination() {
    var out = state.outputs;
    if (!out) { ui.selectedDestination = null; return; }
    var dests = Array.isArray(out.destinations) ? out.destinations : [];
    if (ui.selectedDestination != null && dests.indexOf(ui.selectedDestination) !== -1) return;
    if (out.broadcast && out.activeDestination && dests.indexOf(out.activeDestination) !== -1) {
      ui.selectedDestination = out.activeDestination;
      return;
    }
    ui.selectedDestination = dests.length ? dests[0] : null;
  }

  /* ---------- transition animation ---------- */

  function applyTransitionUI() {
    var layer = (transition.active || transition.progress > 0) ? transition.layer : null;
    var rows = el.layerList.querySelectorAll('[data-layer-row]');
    for (var i = 0; i < rows.length; i++) {
      var idx = Number(rows[i].getAttribute('data-layer-row'));
      var fill = rows[i].querySelector('[data-layer-progress]');
      var on = idx === layer;
      rows[i].classList.toggle('is-transitioning', on && transition.active);
      rows[i].classList.toggle('is-cut', on && !transition.active && transition.progress >= 1);
      if (fill) fill.style.width = on ? Math.round(transition.progress * 100) + '%' : '0%';
    }
    var pct = Math.round(transition.progress * 100);
    el.transitionFill.style.width = pct + '%';
    var name = transition.layer != null ? layerName(transition.layer) : '';
    if (transition.active) {
      el.transitionBar.dataset.state = 'running';
      el.transitionLabel.textContent = name + ' · transition running (slot ' + activeTransitionSlot() + ')';
      el.transitionMeta.textContent = Math.round(transition.durationMs) + ' ms · ' + pct + '%';
    } else if (transition.progress >= 1 && transition.layer != null) {
      el.transitionBar.dataset.state = 'done';
      el.transitionLabel.textContent = name + ' · cut complete';
      el.transitionMeta.textContent = 'Live on program';
    } else {
      el.transitionBar.dataset.state = 'idle';
      el.transitionLabel.textContent = 'Transition idle · slot ' + activeTransitionSlot();
      el.transitionMeta.textContent = 'Select a shot, then press Go';
    }
  }

  function resetTransition() {
    transition.token += 1;
    window.clearTimeout(transition.resetTimer);
    window.cancelAnimationFrame(transition.raf);
    transition.active = false;
    transition.layer = null;
    transition.progress = 0;
    applyTransitionUI();
  }

  function startTransition(layerIndex, durationMs) {
    window.clearTimeout(transition.resetTimer);
    window.cancelAnimationFrame(transition.raf);
    transition.token += 1;
    var token = transition.token;
    transition.active = true;
    transition.layer = layerIndex;
    transition.durationMs = Math.max(1, durationMs || speedOf('normal') || 800);
    transition.startedPerf = performance.now();
    transition.progress = 0;
    applyTransitionUI();
    function step() {
      if (token !== transition.token) return;
      var elapsed = performance.now() - transition.startedPerf;
      var p = Math.max(0, Math.min(1, elapsed / transition.durationMs));
      transition.progress = p;
      if (p >= 1) {
        transition.active = false;
        transition.progress = 1;
        applyTransitionUI();
        transition.resetTimer = window.setTimeout(function () {
          if (token !== transition.token) return;
          transition.progress = 0;
          transition.layer = null;
          applyTransitionUI();
        }, 1100);
        return;
      }
      applyTransitionUI();
      transition.raf = window.requestAnimationFrame(step);
    }
    transition.raf = window.requestAnimationFrame(step);
  }

  /* ---------- rendering ---------- */

  function renderConnection() {
    var cls = 'conn';
    var label;
    if (state.online) { cls += ' conn--online'; label = 'Connected'; }
    else if (state.everConnected) { cls += ' conn--offline'; label = 'Offline · retrying'; }
    else { cls += ' conn--idle'; label = 'Connecting…'; }
    el.conn.className = cls;
    el.connLabel.textContent = label;
    el.conn.title = state.online ? 'Local state feed connected' : (state.lastError || 'Waiting for the state feed');
    if (el.statusConn) el.statusConn.textContent = label;
    if (el.statusConnItem) {
      el.statusConnItem.className = 'sb-item ' + (state.online ? 'is-online' : (state.everConnected ? 'is-offline' : 'is-idle'));
    }
  }

  function renderDocument() {
    var st = state.stats;
    var title = (st && st.document && st.document.title) ? st.document.title : 'OpenStage';
    el.docPill.textContent = title;
    document.title = title + ' — OpenStage';
    el.statusDoc.textContent = title;
  }

  function renderStatusBar() {
    renderDocument();
    var st = state.stats;
    var auto = !!(st && st.autoLive);
    el.statusAutoLive.textContent = auto ? 'On' : 'Off';
    el.statusAutoLive.classList.toggle('is-on', auto);
    if (el.menuAutoLive) el.menuAutoLive.textContent = auto ? 'On' : 'Off';
    if (el.autoLive.checked !== auto) el.autoLive.checked = auto;
    var speed = (st && st.transitionSpeed) ? st.transitionSpeed : 'normal';
    el.statusSpeed.textContent = (SPEED_LABELS[speed] || speed) + ' · ' + speedOf(speed) + ' ms';
    var lat = state.latency;
    if (lat) {
      el.statusLatency.textContent = 'target ' + fmtMs(Number(lat.targetLatencyMs)) + ' · drift ' + fmtMs(Number(lat.videoLeadsAudioMs));
    } else {
      el.statusLatency.textContent = 'target — · drift —';
    }
  }

  function renderStatusRow() {
    var out = state.outputs || {};
    var broadcast = !!out.broadcast;
    var dest = out.activeDestination || '';
    el.chipStream.classList.toggle('is-on', broadcast);
    el.chipStream.classList.toggle('is-off', !broadcast);
    el.chipStreamValue.textContent = broadcast ? 'On air' : 'Off';
    el.chipStream.title = broadcast ? ('Stream live to ' + dest + ' — open Output Settings') : 'Stream off — open Output Settings';

    var rec = !!out.recordToDisk;
    el.chipRecord.classList.toggle('is-on', rec);
    el.chipRecord.classList.toggle('is-off', !rec);
    if (!rec) el.chipRecordValue.textContent = 'Off';

    var iso = !!out.isoRecord;
    el.chipIso.classList.toggle('is-on', iso);
    el.chipIso.classList.toggle('is-off', !iso);
    el.chipIsoValue.textContent = iso ? 'On' : 'Off';
    if (el.menuIsoState) el.menuIsoState.textContent = iso ? 'On' : 'Off';
  }

  function renderMonitorLayout() {
    el.monitorStage.dataset.layout = ui.monitorLayout;
    for (var i = 0; i < el.layoutTabs.length; i++) {
      var tab = el.layoutTabs[i];
      var active = tab.getAttribute('data-layout') === ui.monitorLayout;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-pressed', active ? 'true' : 'false');
    }
  }

  function renderHighlight() {
    el.monitorStage.dataset.highlight = ui.highlightBorder ? 'on' : 'off';
    if (el.highlight.checked !== ui.highlightBorder) el.highlight.checked = ui.highlightBorder;
  }

  function renderPreviewMonitor() {
    var layers = docLayers();
    if (ui.selectedLayer < 0 || ui.selectedLayer >= layers.length) ui.selectedLayer = 0;
    var layer = ui.selectedLayer;
    var lname = layerName(layer);
    el.previewLayerChip.textContent = (layer + 1) + ' · ' + lname;
    var target = previewTarget();
    var shot = target ? shotById(target.shotId) : null;
    if (shot) {
      var sname = shot.name || ('Shot ' + shot.id);
      el.previewKicker.textContent = target.explicit ? 'Selected for Go' : 'Queued preview';
      el.previewShotName.textContent = sname;
      var bits = ['Shot #' + shot.id, 'on ' + lname];
      if (shot.kind) bits.push(shot.kind);
      bits.push(shot.media ? ('media: ' + baseName(shot.media)) : 'generated slate');
      el.previewShotMeta.textContent = bits.join(' · ');
      el.previewShotName.classList.remove('is-empty');
      setHtml(el.previewCaption,
        '<span class="caption-label">' + (target.explicit ? 'Selected for Go' : 'Queued preview') + '</span>' +
        '<span class="caption-title">' + esc(sname) + '</span>' +
        '<span class="caption-meta">Shot #' + shot.id + ' · ' + esc(lname) + (shot.kind ? ' · ' + esc(shot.kind) : '') + '</span>');
    } else {
      el.previewKicker.textContent = 'Preview';
      el.previewShotName.textContent = 'Nothing queued';
      el.previewShotMeta.textContent = 'Pick a shot on ' + lname + ' in the Shot Bin';
      el.previewShotName.classList.add('is-empty');
      setHtml(el.previewCaption, '');
    }
    syncPreviewMedia(shot);
  }

  function renderProgramMonitor() {
    var layers = docLayers();
    var liveRows = [];
    for (var i = 0; i < layers.length; i++) {
      var id = liveId(i);
      if (id == null) continue;
      liveRows.push({ layer: i, name: layers[i], shotId: id, shot: shotById(id) });
    }
    el.programLiveCount.textContent = liveRows.length ? (liveRows.length + ' live') : 'Clear';
    el.programLiveCount.classList.toggle('is-clear', !liveRows.length);
    if (el.programFootText) {
      el.programFootText.textContent = liveRows.length
        ? ('Live output · ' + liveRows.map(function (r) { return r.name; }).join(', '))
        : 'Live output · idle';
    }
    if (!liveRows.length) {
      if (el.programEmpty) el.programEmpty.hidden = false;
      setHtml(el.programLiveList, '');
      el.programLiveList.hidden = true;
      syncProgramMedia(liveRows);
      return;
    }
    if (el.programEmpty) el.programEmpty.hidden = true;
    el.programLiveList.hidden = liveRows.length <= 1;
    var showNums = shotDisplay().show_shot_numbers;
    var html = liveRows.map(function (r) {
      var sname = r.shot && r.shot.name ? r.shot.name : ('Shot ' + r.shotId);
      return '<button class="program-line' + (r.layer === ui.selectedLayer ? ' is-selected' : '') + '" type="button" data-action="select-layer" data-layer="' + r.layer + '" title="Select ' + esc(r.name) + '">' +
        '<span class="program-line-num">' + (r.layer + 1) + '</span>' +
        '<span class="program-line-layer">' + esc(r.name) + '</span>' +
        '<span class="program-line-shot">' + esc(sname) + '</span>' +
        (showNums ? '<span class="program-line-id">#' + r.shotId + '</span>' : '') +
      '</button>';
    }).join('');
    setHtml(el.programLiveList, html);
    syncProgramMedia(liveRows);
  }

  function renderTransition() {
    var current = (state.stats && state.stats.transitionSpeed) ? state.stats.transitionSpeed : 'normal';
    var html = SPEED_ORDER.map(function (speed) {
      var dur = speedOf(speed);
      var active = speed === current;
      var label = SPEED_LABELS[speed];
      return '<button class="speed-step' + (active ? ' is-active' : '') + '" type="button" data-speed="' + speed + '" aria-pressed="' + (active ? 'true' : 'false') + '" title="' + label + ' · ' + dur + ' ms">' +
        '<span class="speed-step-name">' + label + '</span>' +
        '<span class="speed-step-ms">' + dur + ' ms</span>' +
      '</button>';
    }).join('');
    setHtml(el.speedSelector, html);
    renderTransitionSlots();
    applyTransitionUI();
  }

  function renderTransitionSlots() {
    var activeSlot = activeTransitionSlot();
    var slots = document.querySelectorAll('.transition-slot');
    for (var i = 0; i < slots.length; i++) {
      var n = Number(slots[i].getAttribute('data-slot'));
      var active = n === activeSlot;
      slots[i].classList.toggle('is-active', active);
      slots[i].setAttribute('aria-pressed', active ? 'true' : 'false');
    }
  }

  /* ---------- Inspector ---------- */

  function attrEntries(shot) {
    var out = [];
    var lists = [
      { src: 'shot', obj: shot && shot.shotAttrs },
      { src: 'asset', obj: shot && shot.assetAttrs }
    ];
    for (var i = 0; i < lists.length; i++) {
      var obj = lists[i].obj;
      if (!obj || typeof obj !== 'object') continue;
      for (var k in obj) {
        if (Object.prototype.hasOwnProperty.call(obj, k)) out.push({ src: lists[i].src, key: k, value: String(obj[k]) });
      }
    }
    return out;
  }

  function matchingAttrs(shot, patterns) {
    return attrEntries(shot).filter(function (e) {
      var k = e.key.toLowerCase();
      for (var i = 0; i < patterns.length; i++) if (k.indexOf(patterns[i]) !== -1) return true;
      return false;
    });
  }

  function propRows(rows) {
    if (!rows || !rows.length) return '';
    return '<div class="prop-list">' + rows.map(function (r) {
      var cls = 'prop-value' + (r.mono ? ' prop-mono' : '');
      var text = (r.value == null || r.value === '') ? '—' : String(r.value);
      return '<div class="prop-row"><span class="prop-label">' + esc(r.label) + ':</span><span class="' + cls + '">' + esc(text) + '</span></div>';
    }).join('') + '</div>';
  }

  function attrRows(entries) {
    return entries.map(function (e) {
      return { label: e.src + '.' + e.key, value: e.value, mono: true };
    });
  }

  function renderInspectorSection(name, shot) {
    var host = { video: el.inspVideo, audio: el.inspAudio, chroma: el.inspChroma, motion: el.inspMotion, misc: el.inspMisc }[name];
    var tag = { video: el.inspVideoTag, audio: el.inspAudioTag, chroma: el.inspChromaTag, motion: el.inspMotionTag, misc: el.inspMiscTag }[name];
    if (!host) return;
    var titles = { video: 'video', audio: 'audio', chroma: 'chroma / filter', motion: 'motion', misc: 'raw node' };
    if (!shot) {
      if (tag) tag.textContent = 'No shot';
      setHtml(host, '<p class="inspector-empty">No shot selected. Pick a shot in the Shot Bin to inspect its ' + titles[name] + ' data.</p>');
      return;
    }
    var stats = state.stats || {};
    var lat = state.latency || {};
    var canvas = canvasPrefs();
    var matched = matchingAttrs(shot, INSPECTOR_PATTERNS[name] || []);
    var html = '';
    if (name === 'video') {
      var kind = shot.media ? (mediaKind(shot.media) || 'unsupported') : null;
      if (tag) tag.textContent = shot.media ? ('media · ' + kind) : 'slate';
      html += propRows([
        { label: 'Media file', value: shot.media || 'not set — generated slate preview', mono: !!shot.media },
        { label: 'Preview kind', value: shot.media ? (kind === 'image' ? 'still image' : (kind === 'video' ? 'video' : (kind === 'audio' ? 'audio only' : 'unsupported type'))) : 'generated SVG slate' },
        { label: 'Asset media type', value: shot.mediaType != null ? shot.mediaType : 'not set' },
        { label: 'Canvas default', value: canvas.width + ' × ' + canvas.height + ' @ ' + canvas.fps + ' fps' }
      ].concat(attrRows(matched)));
      html += '<p class="panel-note">' + (matched.length
        ? 'Values above are the stored asset attributes from the .wcst file.'
        : 'This asset stores no extra video attributes; media files are previewed as-is and shot without a media path render a generated slate.') + '</p>';
    } else if (name === 'audio') {
      var mkind = shot.media ? (mediaKind(shot.media) || 'unsupported') : null;
      if (tag) tag.textContent = matched.length ? (matched.length + ' attr' + (matched.length === 1 ? '' : 's')) : 'governor state';
      html += propRows([
        { label: 'Media kind', value: shot.media ? (mkind === 'audio' ? 'audio file' : (mkind || 'unsupported')) : 'generated slate (no audio)' },
        { label: 'Governor audio delay', value: fmtMs(Number(lat.audioDelayMs)) },
        { label: 'Video leads audio', value: fmtMs(Number(lat.videoLeadsAudioMs)) },
        { label: 'Max step', value: fmtMs(Number(lat.maxStepMs)) },
        { label: 'Muted to speaker', value: stats.audioMutedToSpeaker ? 'Yes' : 'No' }
      ].concat(attrRows(matched)));
      html += '<p class="panel-note">' + (matched.length
        ? 'Audio gain / pan / mute attributes are read from the asset record.'
        : 'No audio attributes are stored on this asset; meters are driven by a live WebAudio analyser on the preview media element.') + '</p>';
    } else if (name === 'chroma') {
      if (tag) tag.textContent = matched.length ? (matched.length + ' key attr' + (matched.length === 1 ? '' : 's')) : 'no key attrs';
      var rows = attrRows(matched);
      if (!rows.length) {
        rows = [
          { label: 'Asset name', value: shot.name || ('Shot ' + shot.id) },
          { label: 'Layer', value: shot.layer != null ? ((shot.layer) + ' · ' + layerNameByNumber(shot.layer)) : 'Unassigned' },
          { label: 'Asset media type', value: shot.mediaType != null ? shot.mediaType : 'not set' }
        ];
      }
      html += propRows(rows);
      html += '<p class="panel-note">' + (matched.length
        ? 'Chroma-key values stored on this asset. This build previews the source media without applying a key.'
        : 'No chroma-key attributes are stored on this asset, so no key configuration is recorded in the document.') + '</p>';
    } else if (name === 'motion') {
      var speed = stats.transitionSpeed || 'normal';
      if (tag) tag.textContent = matched.length ? (matched.length + ' motion attr' + (matched.length === 1 ? '' : 's')) : 'transition state';
      html += propRows([
        { label: 'Transition speed', value: (SPEED_LABELS[speed] || speed) + ' · ' + speed + ' (' + speedOf(speed) + ' ms)' },
        { label: 'Active transition slot', value: 'Transition ' + activeTransitionSlot() },
        { label: 'AutoLive', value: stats.autoLive ? 'On' : 'Off' }
      ].concat(attrRows(matched)));
      html += '<p class="panel-note">' + (matched.length
        ? 'Motion attributes are read from the asset record; transition timing above is live document state.'
        : 'The asset stores no motion / build attributes; transition timing comes from the live document state.') + '</p>';
    } else if (name === 'misc') {
      var entries = attrEntries(shot);
      var raw = {
        id: shot.id,
        name: shot.name,
        kind: shot.kind,
        layer: shot.layer,
        uniqueId: shot.uniqueId,
        media: shot.media,
        mediaType: shot.mediaType,
        shotAttrs: shot.shotAttrs || {},
        assetAttrs: shot.assetAttrs || {}
      };
      if (tag) tag.textContent = entries.length + ' attr' + (entries.length === 1 ? '' : 's');
      if (!entries.length) {
        html += '<p class="inspector-empty">This shot has no stored node or asset attributes.</p>';
      } else {
        html += '<div class="prop-group-label">Raw node attributes</div>' + propRows(attrRows(attrEntries({ shotAttrs: shot.shotAttrs })));
        html += '<div class="prop-group-label">Asset attributes</div>' + propRows(attrRows(attrEntries({ assetAttrs: shot.assetAttrs })));
      }
      html += '<div class="prop-group-label">Raw JSON</div><pre class="raw-node" tabindex="0">' + esc(JSON.stringify(raw, null, 2)) + '</pre>';
    }
    setHtml(host, html);
  }

  function renderInspector() {
    var tabs = el.inspectorTabs.querySelectorAll('.inspector-tab');
    for (var i = 0; i < tabs.length; i++) {
      var t = tabs[i];
      var active = t.getAttribute('data-inspector-tab') === ui.inspectorTab;
      t.classList.toggle('is-active', active);
      t.setAttribute('aria-selected', active ? 'true' : 'false');
    }
    var panels = document.querySelectorAll('[data-inspector-panel]');
    for (var j = 0; j < panels.length; j++) {
      panels[j].hidden = panels[j].getAttribute('data-inspector-panel') !== ui.inspectorTab;
    }
    var shot = inspectedShot();
    if (!shot) {
      el.shotProps.hidden = true;
      el.shotEmpty.hidden = false;
      el.inspectorTargetChip.textContent = 'No shot';
    } else {
      el.shotProps.hidden = false;
      el.shotEmpty.hidden = true;
      el.shotName.textContent = shot.name || ('Shot ' + shot.id);
      el.shotKind.textContent = shot.kind || '—';
      el.shotLayer.textContent = shot.layer != null ? (shot.layer + ' · ' + layerNameByNumber(shot.layer)) : 'Unassigned';
      el.shotId.textContent = '#' + shot.id;
      el.shotState.textContent = shotStateText(shot);
      if (el.shotMedia) el.shotMedia.textContent = shot.media || 'not set (generated slate)';
      if (el.shotUid) el.shotUid.textContent = shot.uniqueId || ('shot-' + shot.id);
      el.inspectorTargetChip.textContent = shot.name || ('Shot ' + shot.id);
    }
    renderInspectorSection('video', shot);
    renderInspectorSection('audio', shot);
    renderInspectorSection('chroma', shot);
    renderInspectorSection('motion', shot);
    renderInspectorSection('misc', shot);
  }

  /* ---------- Shot Bin / Layers / Playlists ---------- */

  function renderLayerList() {
    var layers = docLayers();
    var disp = shotDisplay();
    var html = layers.map(function (name, i) {
      var p = previewId(i);
      var l = liveId(i);
      var hasPreview = p != null;
      var hasLive = l != null;
      var layerShots = shotsOnLayer(i);
      var isSelectedLayer = ui.selectedLayer === i;
      var goShot = shotForLayerGo(i);
      var goEnabled = goShot != null && !!shotById(goShot);
      var liveName = hasLive ? shotLabel(l) : '—';
      var prevName = hasPreview ? shotLabel(p) : '—';
      var chips = layerShots.length
        ? layerShots.map(function (s) {
            var cls = 'shot-chip';
            if (s.id === l) cls += ' is-live';
            if (s.id === p) cls += ' is-preview';
            if (isSelectedLayer && ui.selectedShotId === s.id) cls += ' is-selected';
            var sname = s.name || ('Shot ' + s.id);
            return '<button class="' + cls + '" type="button" data-action="select-shot" data-layer="' + i + '" data-shot="' + s.id + '" title="Select ' + esc(sname) + ' on ' + esc(name) + '">' +
              '<span class="shot-chip-name">' + esc(sname) + '</span>' +
              (disp.show_shot_numbers ? '<span class="shot-chip-id">#' + s.id + '</span>' : '') +
              (s.media ? '<span class="shot-chip-media" title="Has media: ' + esc(baseName(s.media)) + '">●</span>' : '') +
            '</button>';
          }).join('')
        : '<span class="shot-empty">No shots on this layer</span>';
      return '<div class="layer-row' + (hasLive ? ' has-live' : '') + (isSelectedLayer ? ' is-selected' : '') + '" data-layer-row="' + i + '">' +
        '<div class="layer-row-info" data-action="select-layer" data-layer="' + i + '" role="button" tabindex="0" aria-label="Select layer ' + esc(name) + '" aria-pressed="' + (isSelectedLayer ? 'true' : 'false') + '">' +
          '<div class="layer-row-head">' +
            (disp.show_layer_badges ? '<span class="layer-num">' + (i + 1) + '</span>' : '') +
            '<span class="layer-name">' + esc(name) + '</span>' +
            (isSelectedLayer ? '<span class="layer-selected-tag">Selected</span>' : '') +
            (hasLive ? '<span class="onair-dot" title="On air"></span>' : '') +
          '</div>' +
          '<div class="layer-shotlines">' +
            '<span class="shotline"><span class="mini-badge mini-live">Live</span><span class="layer-shot' + (hasLive ? '' : ' is-empty') + '">' + esc(liveName) + '</span></span>' +
            '<span class="shotline"><span class="mini-badge mini-preview">Preview</span><span class="layer-shot' + (hasPreview ? '' : ' is-empty') + '">' + esc(prevName) + '</span></span>' +
          '</div>' +
        '</div>' +
        '<div class="layer-shots">' + chips + '</div>' +
        '<div class="layer-go-wrap">' +
          '<div class="layer-row-progress" aria-hidden="true"><div class="layer-row-progress-fill" data-layer-progress="' + i + '"></div></div>' +
          '<button class="btn btn-go" type="button" data-action="go" data-layer="' + i + '"' + (goEnabled ? '' : ' disabled') + ' title="' + (goEnabled ? ('Take ' + esc(shotLabel(goShot)) + ' live on ' + esc(name)) : 'Select a shot on this layer first') + '">Go</button>' +
        '</div>' +
      '</div>';
    }).join('');
    setHtml(el.layerList, html);
    applyTransitionUI();
  }

  function renderShotBinTabs() {
    var pls = playlists();
    var valid = ui.shotBinTab === 'main';
    if (ui.shotBinTab.indexOf('playlist:') === 0) {
      var idx = Number(ui.shotBinTab.split(':')[1]);
      valid = !!(pls[idx - 1]);
    }
    if (!valid) ui.shotBinTab = 'main';
    var html = '<button class="bin-tab' + (ui.shotBinTab === 'main' ? ' is-active' : '') + '" type="button" role="tab" data-bin-tab="main" aria-selected="' + (ui.shotBinTab === 'main' ? 'true' : 'false') + '">Main Shot List</button>';
    for (var i = 0; i < pls.length; i++) {
      var key = 'playlist:' + (i + 1);
      var active = ui.shotBinTab === key;
      html += '<button class="bin-tab' + (active ? ' is-active' : '') + '" type="button" role="tab" data-bin-tab="' + key + '" aria-selected="' + (active ? 'true' : 'false') + '">' +
        esc(pls[i].name || ('Playlist ' + (i + 1))) + ' <span class="bin-tab-count">' + (Array.isArray(pls[i].shotIds) ? pls[i].shotIds.length : 0) + '</span></button>';
    }
    setHtml(el.shotBinTabs, html);
  }

  function renderPlaylistEditor() {
    var parts = ui.shotBinTab.split(':');
    var idx = Number(parts[1]) || 1;
    var pl = playlists()[idx - 1];
    if (!pl) return;
    setText(el.playlistName, pl.name || ('Playlist ' + idx));
    var ids = Array.isArray(pl.shotIds) ? pl.shotIds : [];
    var liveIds = (state.stats && Array.isArray(state.stats.live)) ? state.stats.live : [];
    var unique = {};
    var onAir = 0;
    for (var i = 0; i < ids.length; i++) {
      unique[ids[i]] = true;
      if (liveIds.indexOf(ids[i]) !== -1) onAir++;
    }
    setText(el.playlistCount, String(ids.length));
    setText(el.playlistUnique, String(Object.keys(unique).length));
    setText(el.playlistOnair, String(onAir));

    var slotsHtml = '';
    for (var s = 0; s < 5; s++) {
      var sid = ids[s];
      if (sid == null) {
        slotsHtml += '<span class="playlist-slot is-empty" aria-label="Slot ' + (s + 1) + ' empty"><span class="playlist-slot-num">' + (s + 1) + '</span><span class="playlist-slot-name">—</span></span>';
      } else {
        var sshot = shotById(sid);
        var sname = sshot && sshot.name ? sshot.name : ('Shot ' + sid + ' (missing)');
        slotsHtml += '<button class="playlist-slot is-filled" type="button" data-action="playlist-select-shot" data-playlist="' + idx + '" data-shot="' + sid + '" title="Select ' + esc(sname) + ' for preview">' +
          '<span class="playlist-slot-num">' + (s + 1) + '</span><span class="playlist-slot-name">' + esc(sname) + '</span></button>';
      }
    }
    setHtml(el.playlistSlotStrip, slotsHtml);

    if (!ids.length) {
      setHtml(el.playlistChips, '<p class="empty-note">This playlist is empty. Select a shot in the Main Shot List, then press “Add selected shot” or pick a shot below.</p>');
    } else {
      var chips = ids.map(function (id) {
        var shot = shotById(id);
        var name = shot && shot.name ? shot.name : ('Shot ' + id);
        var missing = !shot;
        var isLive = liveIds.indexOf(id) !== -1;
        return '<span class="playlist-chip' + (missing ? ' is-missing' : '') + (isLive ? ' is-live' : '') + '">' +
          '<button class="playlist-chip-main" type="button" data-action="playlist-select-shot" data-playlist="' + idx + '" data-shot="' + id + '" title="Select ' + esc(name) + ' for preview">' +
            '<span class="playlist-chip-name">' + esc(name) + (missing ? ' · missing' : '') + '</span>' +
            '<span class="playlist-chip-id">#' + id + '</span>' +
          '</button>' +
          '<button class="playlist-chip-remove" type="button" data-action="playlist-remove" data-playlist="' + idx + '" data-shot="' + id + '" aria-label="Remove ' + esc(name) + ' from ' + esc(pl.name) + '" title="Remove from playlist">×</button>' +
        '</span>';
      }).join('');
      setHtml(el.playlistChips, chips);
    }

    var shots = (state.stats && Array.isArray(state.stats.shots)) ? state.stats.shots : [];
    if (!shots.length) {
      setHtml(el.playlistPicker, '<p class="empty-note">The document has no shots yet. Open a .wcst document from File › Open….</p>');
    } else {
      var picker = shots.map(function (shot) {
        var name = shot.name || ('Shot ' + shot.id);
        return '<button class="playlist-pick" type="button" data-action="playlist-picker-add" data-playlist="' + idx + '" data-shot="' + shot.id + '" title="Add ' + esc(name) + ' to ' + esc(pl.name) + '">' +
          '<span class="playlist-pick-plus" aria-hidden="true">+</span><span class="playlist-pick-name">' + esc(name) + '</span><span class="playlist-pick-id">#' + shot.id + '</span></button>';
      }).join('');
      setHtml(el.playlistPicker, picker);
    }

    var selId = shotForLayerGo(ui.selectedLayer);
    var selShot = selId != null ? shotById(selId) : null;
    el.playlistAddSelected.disabled = !selShot;
    el.playlistAddSelected.title = selShot
      ? ('Add "' + (selShot.name || ('Shot ' + selShot.id)) + '" to ' + pl.name)
      : 'Select a shot on the selected layer first';
    el.playlistClear.disabled = !ids.length;
  }

  function renderShotBin() {
    var layers = docLayers();
    var shots = (state.stats && Array.isArray(state.stats.shots)) ? state.stats.shots.length : 0;
    var pls = playlists();
    el.shotBinSummary.textContent = layers.length + ' layers · ' + shots + (shots === 1 ? ' shot' : ' shots') + ' · ' + pls.length + ' playlists';
    renderShotBinTabs();
    var tabs = el.shotBinTabs.querySelectorAll('.bin-tab');
    for (var i = 0; i < tabs.length; i++) {
      var t = tabs[i];
      var active = t.getAttribute('data-bin-tab') === ui.shotBinTab;
      t.classList.toggle('is-active', active);
      t.setAttribute('aria-selected', active ? 'true' : 'false');
    }
    var isMain = ui.shotBinTab === 'main';
    el.binMain.hidden = !isMain;
    el.playlistEditor.hidden = isMain;
    if (!isMain) renderPlaylistEditor();
    renderLayerList();
  }

  function renderGo() {
    var layer = ui.selectedLayer;
    var shotId = shotForLayerGo(layer);
    var shot = shotId != null ? shotById(shotId) : null;
    var enabled = !!shot;
    el.goBtn.disabled = !enabled;
    if (enabled) {
      var sname = shot.name || ('Shot ' + shot.id);
      el.goSub.textContent = 'Take ' + sname + ' live on ' + layerName(layer);
      el.goBtn.title = 'Take "' + sname + '" live on ' + layerName(layer);
    } else {
      el.goSub.textContent = 'Select a shot, then Go';
      el.goBtn.title = 'Select a shot in the Shot Bin first';
    }
  }

  function renderOutputs() {
    var out = state.outputs;
    if (!out) return;
    var broadcast = !!out.broadcast;
    var activeDest = out.activeDestination || null;
    var dests = Array.isArray(out.destinations) ? out.destinations : [];
    var entryByDest = {};
    var entries = Array.isArray(out.destinationEntries) ? out.destinationEntries : [];
    for (var di = 0; di < entries.length; di++) { if (entries[di] && entries[di].destination) entryByDest[entries[di].destination] = entries[di]; }
    if (ui.selectedDestination != null && dests.indexOf(ui.selectedDestination) === -1) ui.selectedDestination = null;
    var selected = ui.selectedDestination;

    el.broadcastChip.textContent = broadcast ? 'On air' : 'Off air';
    el.broadcastChip.className = 'chip chip-status ' + (broadcast ? 'chip-live' : 'chip-idle');
    el.destCount.textContent = String(dests.length);

    var listHtml = dests.length
      ? dests.map(function (dest) {
          var isActive = broadcast && activeDest === dest;
          var isSel = selected === dest;
          var cls = 'dest-row' + (isActive ? ' is-active' : '') + (isSel ? ' is-selected' : '');
          return '<button class="' + cls + '" type="button" data-action="select-destination" data-destination="' + esc(dest) + '" aria-pressed="' + (isSel ? 'true' : 'false') + '" title="' + esc(dest) + '">' +
            '<span class="dest-status" aria-hidden="true"></span>' +
            '<span class="dest-name">' + esc(dest) + '</span>' +
            (isActive ? '<span class="dest-live-tag">Live</span>' : '') +
          '</button>';
        }).join('')
      : '<p class="empty-note">No destinations yet. Add one below, then select it to start broadcasting.</p>';
    setHtml(el.destList, listHtml);

    var selInList = selected != null && dests.indexOf(selected) !== -1;
    if (!selInList) {
      setHtml(el.destDetail, '<p class="empty-note">No destination selected. Add a destination below, then select it to start a broadcast.</p>');
    } else {
      var selActive = broadcast && activeDest === selected;
      var stateText, stateClass;
      if (selActive) { stateText = 'Broadcasting'; stateClass = 'is-live'; }
      else if (broadcast) { stateText = 'Idle — broadcast active on ' + (activeDest || 'another destination'); stateClass = 'is-warn'; }
      else { stateText = 'Idle'; stateClass = 'is-idle'; }
      var actionBtn = selActive
        ? '<button class="btn btn-danger-ghost" type="button" data-action="stop-broadcast">Stop broadcast</button>'
        : '<button class="btn btn-primary" type="button" data-action="start-broadcast" data-destination="' + esc(selected) + '">Start broadcast</button>';
      var selEntry = entryByDest[selected] || { destination: selected, target: selected, streamKey: '', protocol: '' };
      var keyText = selEntry.streamKey ? '•••••••• (set)' : 'none';
      var detailHtml =
        '<div class="prop-row"><span class="prop-label">Name:</span><span class="prop-value" title="' + esc(selected) + '">' + esc(selected) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">Target:</span><span class="prop-value prop-mono" title="' + esc(selEntry.target || '') + '">' + esc(selEntry.target || '') + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">Stream key:</span><span class="prop-value prop-mono">' + esc(keyText) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">Protocol:</span><span class="prop-value prop-mono">' + esc((selEntry.protocol || 'custom').toUpperCase()) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">Destination:</span><span class="prop-value prop-mono" title="' + esc(selected) + '">' + esc(selected) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">State:</span><span class="dest-state ' + stateClass + '">' + esc(stateText) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">Active output:</span><span class="prop-value prop-mono">' + esc(activeDest || 'none') + '</span></div>' +
        '<div class="dest-detail-actions">' + actionBtn + '</div>' +
        (broadcast && activeDest && !selActive ? '<p class="field-hint">Broadcast is live on ' + esc(activeDest) + '; starting here replaces it (single active output).</p>' : '');
      setHtml(el.destDetail, detailHtml);
    }

    el.broadcastStop.disabled = !broadcast;
    el.broadcastStop.classList.toggle('is-armed', broadcast);

    var recording = !!out.recordToDisk;
    el.recordToggleLabel.textContent = recording ? 'Stop recording' : 'Start recording';
    el.recordToggle.classList.toggle('is-recording', recording);
    el.recordToggle.setAttribute('aria-pressed', recording ? 'true' : 'false');
    if (out.activeRecording) {
      var where = out.activeRecording.path ? out.activeRecording.path : 'default location (no recording_path configured)';
      el.recordDetail.textContent = 'Recording run to ' + where + ' · ' + (out.recordingCount || 0) +
        ' run' + ((out.recordingCount || 0) === 1 ? '' : 's') + ' so far';
    } else if (out.recordingCount) {
      el.recordDetail.textContent = 'Idle · ' + out.recordingCount + ' completed recording' + (out.recordingCount === 1 ? '' : 's');
    } else {
      el.recordDetail.textContent = 'Not recording.';
    }
    el.recordTimer.classList.toggle('is-active', recording);

    var iso = !!out.isoRecord;
    el.isoToggle.classList.toggle('is-active', iso);
    el.isoToggle.setAttribute('aria-pressed', iso ? 'true' : 'false');

    var snaps = Array.isArray(out.snapshots) ? out.snapshots : [];
    if (snaps.length) {
      var recent = snaps.slice(-3).reverse().map(baseName);
      el.snapshotDetail.textContent = snaps.length + ' snapshot' + (snaps.length === 1 ? '' : 's') + ': ' +
        recent.join(', ') + (snaps.length > 3 ? ' …' : '');
      el.snapshotDetail.title = snaps.join('\n');
    } else {
      el.snapshotDetail.textContent = 'No snapshots taken.';
      el.snapshotDetail.title = '';
    }
  }

  function renderRecordings() {
    if (!el.recordingsList) return;
    var out = state.outputs || {};
    var recs = Array.isArray(out.recordings) ? out.recordings : [];
    var snaps = Array.isArray(out.snapshots) ? out.snapshots : [];
    var markers = Array.isArray(out.recordingMarkers) ? out.recordingMarkers : [];
    if (!recs.length) {
      setHtml(el.recordingsList, '<p class="empty-note">No recordings yet. Use Output › Record To Disk to start a run.</p>');
    } else {
      var recHtml = recs.slice().reverse().map(function (r, i) {
        var n = recs.length - i;
        var active = !!r.active;
        var path = r.path || 'default location (recording_path not set)';
        var dur = active ? 'in progress' : (typeof r.durationMs === 'number' ? fmtClock(r.durationMs) : '—');
        return '<div class="recording-row' + (active ? ' is-active' : '') + '">' +
          '<div class="recording-main"><span class="recording-name">Run ' + n + ' · ' + esc(path) + '</span>' +
          '<span class="recording-meta">start ' + fmtClock(r.startedMs) + ' · ' + (r.stoppedMs != null ? ('stop ' + fmtClock(r.stoppedMs)) : 'still open') + ' · duration ' + esc(dur) + '</span></div>' +
          (active ? '<span class="chip chip-live">Recording</span>' : '<span class="chip">Stopped</span>') +
        '</div>';
      }).join('');
      if (markers.length) recHtml += '<p class="field-hint">Marker manifests: ' + esc(markers.map(baseName).join(', ')) + '</p>';
      setHtml(el.recordingsList, recHtml);
    }
    if (!snaps.length) {
      setHtml(el.snapshotsList, '<p class="empty-note">No snapshots yet. Use Output › Create Snapshot (S) to write a PNG slate.</p>');
    } else {
      var snapHtml = snaps.slice().reverse().map(function (p) {
        return '<div class="recording-row">' +
          '<div class="recording-main"><span class="recording-name">' + esc(baseName(p)) + '</span>' +
          '<span class="recording-meta">' + esc(p) + '</span></div>' +
          '<a class="btn btn-sm" href="' + esc(mediaUrl(p)) + '" target="_blank" rel="noopener">Open PNG</a>' +
        '</div>';
      }).join('');
      setHtml(el.snapshotsList, snapHtml);
    }
  }

  function updateRecordTimer() {
    var out = state.outputs;
    var active = !!(out && out.recordToDisk && out.activeRecording);
    var clock = fmtClock(active ? recordElapsedMs() : 0);
    el.recordTimer.textContent = clock;
    if (el.chipRecordValue) {
      el.chipRecordValue.textContent = (out && out.recordToDisk) ? ('Rec ' + clock) : 'Off';
    }
  }

  /* ---------- Preferences ---------- */

  function setVal(input, value) {
    if (!input || document.activeElement === input) return;
    if (input.value !== value) input.value = value;
  }

  function setChk(input, value) {
    if (!input || document.activeElement === input) return;
    if (input.checked !== !!value) input.checked = !!value;
  }

  function shortcutListHtml() {
    return SHORTCUTS.map(function (s) {
      return '<div class="shortcut-row"><kbd class="shortcut-keys">' + esc(s.keys) + '</kbd><span class="shortcut-action">' + esc(s.action) + '</span></div>';
    }).join('');
  }

  function controllersHtml() {
    var rows = SHORTCUTS.map(function (s) {
      return '<div class="shortcut-row"><span class="controller-device">Built-in keyboard</span><kbd class="shortcut-keys">' + esc(s.keys) + '</kbd><span class="shortcut-action">' + esc(s.action) + '</span></div>';
    }).join('');
    return '<div class="controller-summary"><span class="chip">Keyboard controller · active</span><span class="chip">MIDI · not connected</span><span class="chip">PTZ / USB · not connected</span></div>' + rows;
  }

  function diagnosticsObject() {
    var set = state.settings || {};
    return {
      app: 'OpenStage',
      version: set.version || null,
      generatedAt: new Date().toISOString(),
      server: window.location.host || null,
      online: state.online,
      poll: { count: pollMeta.count, lastOkAt: pollMeta.lastOkAt, lastError: state.lastError || null },
      settings: state.settings,
      stats: state.stats,
      latency: state.latency,
      outputs: state.outputs,
      streaming: state.streaming,
      speedtest: state.speedtest,
      media: {
        preview: { path: mediaState.preview.path, kind: mediaState.preview.kind, playing: !!(mediaState.preview.el && !mediaState.preview.el.paused) },
        program: { path: mediaState.program.path, kind: mediaState.program.kind, playing: !!(mediaState.program.el && !mediaState.program.el.paused) },
        failed: Object.keys(mediaState.failed),
        audioContext: mediaState.ctx ? mediaState.ctx.state : 'not started'
      },
      eventCount: eventLog.length
    };
  }

  function debugMetaHtml() {
    var rows = [
      ['Feed', state.online ? 'online' : (state.everConnected ? 'offline · retrying' : 'connecting')],
      ['Server', window.location.host || '—'],
      ['Polls completed', String(pollMeta.count)],
      ['Last successful poll', pollMeta.lastOkAt || 'never'],
      ['Last poll error', state.lastError || 'none'],
      ['Events buffered', eventLog.length + ' / ' + EVENT_LOG_MAX],
      ['Preview media', mediaState.preview.path ? ((mediaState.preview.kind ? mediaState.preview.kind + ' · ' : 'slate · ') + mediaState.preview.path) : 'none'],
      ['Program media', mediaState.program.path ? ((mediaState.program.kind ? mediaState.program.kind + ' · ' : 'slate · ') + mediaState.program.path) : 'none'],
      ['Audio analyser', mediaState.ctx ? ('WebAudio · ' + mediaState.ctx.state) : 'not started (starts on media playback)']
    ];
    return propRows(rows.map(function (r) { return { label: r[0], value: r[1], mono: true }; }));
  }

  function debugLogHtml() {
    if (!eventLog.length) return '<p class="empty-note">No events yet. Actions, polls and media events are recorded here.</p>';
    return eventLog.map(function (e) {
      return '<div class="event-row"><span class="event-time">' + esc(e.time) + '</span><span class="event-kind event-kind--' + esc(e.kind) + '">' + esc(e.kind) + '</span><span class="event-msg">' + esc(e.message) + '</span></div>';
    }).join('');
  }

  function renderPreferences() {
    var st = state.stats, lat = state.latency, set = state.settings;
    var docTitle = (st && st.document && st.document.title) ? st.document.title : 'OpenStage';
    setText(el.prefDoc, docTitle);
    var auto = !!(st && st.autoLive);
    setText(el.prefAutoLive, auto ? 'On' : 'Off');
    var speed = (st && st.transitionSpeed) ? st.transitionSpeed : 'normal';
    setText(el.prefSpeed, (SPEED_LABELS[speed] || speed) + ' · ' + speedOf(speed) + ' ms');
    if (set) {
      setText(el.prefDocPath, set.documentPath || 'default document (not loaded from a file)');
      setText(el.prefSettingsFile, set.settings_file || 'session only (no settings file path configured)');
      setVal(el.prefInputLatency, String(set.fixed_latency_ms));
      setVal(el.prefInputSnapshots, set.snapshots_dir || '');
      setChk(el.prefInputAutoliveOpen, set.auto_live_on_by_default);
      var canvas = canvasPrefs();
      setVal(el.prefInputCanvasW, String(canvas.width));
      setVal(el.prefInputCanvasH, String(canvas.height));
      setVal(el.prefInputCanvasFps, String(canvas.fps));
      setText(el.prefCanvasCurrent, 'Current default: ' + canvas.width + ' × ' + canvas.height + ' @ ' + canvas.fps + ' fps');
      var disp = shotDisplay();
      setChk(el.prefInputShowIds, disp.show_shot_numbers);
      setChk(el.prefInputShowLayerNum, disp.show_layer_badges);
      setChk(el.prefInputCompact, disp.compact_cards);
      var pv = privateFlags();
      setChk(el.prefInputRememberSelection, pv.remember_selection);
      setChk(el.prefInputHighlightBorders, pv.highlight_borders);
      setChk(el.prefInputConfirmClear, pv.confirm_clear_playlist);
      setText(el.prefUpdateVersion, 'v' + (set.version || '?'));
      setText(el.prefUpdateSource, set.update_source ? String(set.update_source) : 'not configured');
    }
    if (el.prefUpdateChecked) el.prefUpdateChecked.textContent = ui.updateCheck ? ui.updateCheck.at : 'never';
    if (el.prefUpdateResult) el.prefUpdateResult.textContent = ui.updateCheck ? ui.updateCheck.text : 'OpenStage performs no background network requests.';
    if (lat) {
      el.prefLatTarget.textContent = fmtMs(Number(lat.targetLatencyMs));
      el.prefLatDelay.textContent = fmtMs(Number(lat.audioDelayMs));
      el.prefLatDrift.textContent = fmtMs(Number(lat.videoLeadsAudioMs));
      el.prefLatStep.textContent = fmtMs(Number(lat.maxStepMs));
    } else {
      el.prefLatTarget.textContent = '—';
      el.prefLatDelay.textContent = '—';
      el.prefLatDrift.textContent = '—';
      el.prefLatStep.textContent = '—';
    }
    var btns = el.prefsNav.querySelectorAll('.prefs-page-btn');
    for (var i = 0; i < btns.length; i++) {
      var b = btns[i];
      var active = b.getAttribute('data-prefs-page') === ui.prefsPage;
      b.classList.toggle('is-active', active);
      if (active) b.setAttribute('aria-current', 'page');
      else b.removeAttribute('aria-current');
    }
    var panes = document.querySelectorAll('[data-prefs-pane]');
    for (var p = 0; p < panes.length; p++) {
      panes[p].hidden = panes[p].getAttribute('data-prefs-pane') !== ui.prefsPage;
    }
    setHtml(el.prefShortcuts, shortcutListHtml());
    setHtml(el.prefControllers, controllersHtml());
    if (ui.prefsPage === 'advanced' && el.prefAdvancedJson) {
      el.prefAdvancedJson.textContent = JSON.stringify(diagnosticsObject(), null, 2);
    }
    if (ui.prefsPage === 'debug') {
      setHtml(el.prefDebugMeta, debugMetaHtml());
      setHtml(el.prefDebugLog, debugLogHtml());
    }
  }

  function renderAbout() {
    var st = state.stats, lat = state.latency, str = state.streaming;
    var docTitle = (st && st.document && st.document.title) ? st.document.title : 'OpenStage';
    var docInfo = st && st.document ? ((st.document.shots || 0) + ' shots · ' + (st.document.assets || 0) + ' assets') : '—';
    el.aboutDoc.textContent = docTitle + ' · ' + docInfo;
    if (lat) {
      var sid = lat.sessionId || '—';
      var extra = [];
      if (lat.sessionKey) extra.push('key set');
      if (str && typeof str.streaming === 'boolean') extra.push('streaming ' + (str.streaming ? 'on' : 'off'));
      el.aboutSession.textContent = sid + (extra.length ? ' · ' + extra.join(' · ') : '');
    } else {
      el.aboutSession.textContent = '—';
    }
    el.aboutServer.textContent = window.location.host || '—';
    el.aboutFeed.textContent = state.online ? 'Connected' : (state.everConnected ? 'Offline · retrying' : 'Connecting…');
  }

  function renderRaw() {
    if (!state.stats && !state.latency) return;
    var payload = {
      fetchedAtMs: Date.now(),
      stats: state.stats,
      latency: state.latency,
      streaming: state.streaming,
      speedtest: state.speedtest,
      outputs: state.outputs,
      settings: state.settings
    };
    el.rawState.textContent = JSON.stringify(payload, null, 2);
    el.rawUpdated.textContent = 'updated ' + new Date().toLocaleTimeString();
  }

  function applyDisplayPrefs() {
    var disp = shotDisplay();
    document.body.classList.toggle('prefs-compact-shots', disp.compact_cards);
  }

  function render() {
    renderConnection();
    renderStatusBar();
    renderStatusRow();
    renderMonitorLayout();
    renderHighlight();
    applyDisplayPrefs();
    renderPreviewMonitor();
    renderProgramMonitor();
    renderTransition();
    renderInspector();
    renderShotBin();
    renderOutputs();
    renderGo();
    renderPreferences();
    renderAbout();
    renderStudioTools();
    renderRaw();
    updateRecordTimer();
    if (el.recordingsDialog && el.recordingsDialog.open) renderRecordings();
    applyI18n(document.body);
  }

  /* ---------- network ---------- */

  async function getJson(path) {
    var res = await fetch(path, { cache: 'no-store', headers: { 'Accept': 'application/json' } });
    if (!res.ok) throw new Error(path + ' → HTTP ' + res.status);
    return res.json();
  }

  function sanitizeUiState() {
    var layers = docLayers();
    if (!(ui.selectedLayer >= 0 && ui.selectedLayer < layers.length)) ui.selectedLayer = 0;
    if (ui.selectedShotId != null && !shotById(ui.selectedShotId)) ui.selectedShotId = null;
    var out = state.outputs;
    if (out) {
      var dests = Array.isArray(out.destinations) ? out.destinations : [];
      if (ui.selectedDestination != null && dests.indexOf(ui.selectedDestination) === -1) ui.selectedDestination = null;
    }
    if (LAYOUTS.indexOf(ui.monitorLayout) === -1) ui.monitorLayout = 'both';
    if (INSPECTOR_TABS.indexOf(ui.inspectorTab) === -1) ui.inspectorTab = 'shot';
    if (PREFS_PAGES.indexOf(ui.prefsPage) === -1) ui.prefsPage = 'general';
  }

  function maybeRestoreSelection() {
    if (selectionRestored || !state.settings) return;
    selectionRestored = true;
    if (!privateFlags().remember_selection) return;
    try {
      var saved = JSON.parse(window.localStorage.getItem(SELECTION_KEY) || 'null');
      if (saved && typeof saved.layer === 'number' && saved.layer >= 0 && saved.layer < docLayers().length) {
        ui.selectedLayer = saved.layer;
        if (saved.shot != null && shotById(saved.shot)) ui.selectedShotId = saved.shot;
      }
    } catch (err) { /* ignore corrupt local storage */ }
  }

  function saveSelection() {
    if (!privateFlags().remember_selection) return;
    try {
      window.localStorage.setItem(SELECTION_KEY, JSON.stringify({ layer: ui.selectedLayer, shot: ui.selectedShotId }));
    } catch (err) { /* ignore */ }
  }

  async function poll() {
    if (pollInFlight) { pollQueued = true; return; }
    pollInFlight = true;
    try {
      var results = await Promise.all([
        getJson('/api/v1/stats.json'),
        getJson('/api/v1/state/latency'),
        getJson('/api/v1/state/outputs'),
        getJson('/api/v1/state/streaming'),
        getJson('/api/v1/state/speedtest'),
        getJson('/api/v1/settings'),
        getJson('/api/v1/audio/meters'),
        getJson('/api/v1/av-sync'),
        getJson('/api/v1/transition-bank'),
        getJson('/api/v1/multistream'),
        getJson('/api/v1/program')
      ]);
      state.stats = results[0];
      state.latency = results[1];
      state.outputs = results[2];
      state.streaming = results[3];
      state.speedtest = results[4];
      state.settings = results[5];
      state.study.meters = results[6];
      state.study.avSync = results[7];
      state.study.transitionBank = results[8];
      state.study.multistream = results[9];
      state.study.program = results[10];
      if (!state.online && state.everConnected) logEvent('ok', 'State feed reconnected');
      else if (!state.everConnected) logEvent('ok', 'Connected to the local state feed');
      state.online = true;
      state.everConnected = true;
      state.lastError = null;
      pollMeta.count += 1;
      pollMeta.failCount = 0;
      pollMeta.lastOkAt = nowLabel();
      if (state.latency && typeof state.latency.qpcTimestamp === 'number') {
        serverClock.qpcMs = state.latency.qpcTimestamp / 1e6;
        serverClock.perfAt = performance.now();
      }
      applySpeedTable(state.stats);
      sanitizeUiState();
      maybeRestoreSelection();
      render();
    } catch (err) {
      if (state.online) logEvent('error', 'State feed lost: ' + (err && err.message ? err.message : String(err)));
      state.online = false;
      state.lastError = err && err.message ? err.message : String(err);
      pollMeta.failCount += 1;
      if (pollMeta.failCount === 1 || pollMeta.failCount % 10 === 0) logEvent('error', 'Poll failed: ' + state.lastError);
      renderConnection();
      renderAbout();
    } finally {
      pollInFlight = false;
      if (pollQueued) {
        pollQueued = false;
        poll();
      }
    }
  }

  async function act(path, payload) {
    try {
      var res = await fetch('/api/v1/actions/' + path, {
        method: 'POST',
        cache: 'no-store',
        headers: { 'Content-Type': 'application/json', 'Accept': 'application/json' },
        body: JSON.stringify(payload || {})
      });
      var data = null;
      try { data = await res.json(); } catch (err) { data = null; }
      if (!res.ok) {
        var msg = (data && data.error) ? data.error : ('Request failed (HTTP ' + res.status + ')');
        logEvent('error', 'action ' + path + ' failed: ' + msg);
        toast(msg, 'error');
        return null;
      }
      logEvent('ok', 'action ' + ((data && data.action) || path) + ' ok');
      return data || {};
    } catch (err) {
      state.online = false;
      renderConnection();
      var netMsg = 'Network error: ' + (err && err.message ? err.message : String(err));
      logEvent('error', netMsg);
      toast(netMsg, 'error');
      return null;
    }
  }

  async function postSettings(patch, okMessage) {
    var data = await act('settings', patch);
    if (!data) return null;
    if (data.settings) state.settings = Object.assign({}, state.settings || {}, data.settings);
    if (okMessage) toast(okMessage, 'ok');
    await poll();
    return data;
  }

  /* ---------- actions ---------- */

  async function onOpenSubmit(ev) {
    ev.preventDefault();
    var path = el.openPath.value.trim();
    if (!path) {
      toast('Enter the path of a .wcst document first.', 'error');
      el.openPath.focus();
      return;
    }
    el.openBtn.disabled = true;
    el.openBtn.textContent = 'Loading…';
    var data = await act('open', { path: path });
    el.openBtn.disabled = false;
    el.openBtn.textContent = 'Load';
    if (data) {
      ui.selectedLayer = 0;
      ui.selectedShotId = null;
      ui.inspectorTab = 'shot';
      ui.shotBinTab = 'main';
      resetTransition();
      saveSelection();
      toast('Loaded "' + (data.title || path) + '"', 'ok');
    }
    await poll();
  }

  async function onSave() {
    var data = await act('save', {});
    if (data) toast('Saved ' + data.path + ' (' + data.bytes + ' bytes)', 'ok');
    await poll();
  }

  function onSelectLayer(layer) {
    var layers = docLayers();
    if (!isFinite(layer) || layer < 0 || layer >= layers.length) return;
    ui.selectedLayer = layer;
    ui.selectedShotId = null;
    saveSelection();
    render();
  }

  async function onSelectShot(layer, shotId) {
    var shot = shotById(shotId);
    if (!shot) return;
    ui.selectedLayer = layer;
    ui.selectedShotId = shotId;
    saveSelection();
    render();
    if (state.stats && state.stats.autoLive) {
      await doSwitch(layer, shotId);
    } else {
      toast('Selected "' + (shot.name || ('Shot ' + shot.id)) + '" on ' + layerName(layer) + ' — press Go to take it live.', 'info');
    }
  }

  async function onGo(layer) {
    var layers = docLayers();
    if (!isFinite(layer) || layer < 0 || layer >= layers.length) return;
    var shot = shotForLayerGo(layer);
    if (shot == null) {
      toast('Select a shot for ' + layerName(layer) + ' first, then press Go.', 'error');
      return;
    }
    await doSwitch(layer, shot);
  }

  async function doSwitch(layer, shot) {
    var speed = (state.stats && state.stats.transitionSpeed) ? state.stats.transitionSpeed : 'normal';
    var durationMs = speedOf(speed) || 800;
    startTransition(layer, durationMs);
    var data = await act('switch', { layer: layer + 1, shot: shot });
    if (!data) {
      resetTransition();
      await poll();
      return;
    }
    if (typeof data.durationMs === 'number' && data.durationMs > 0 && data.durationMs !== durationMs) {
      startTransition(layer, data.durationMs);
    }
    ui.selectedLayer = layer;
    ui.selectedShotId = (data.live != null ? data.live : shot);
    saveSelection();
    toast((data.layer || layerName(layer)) + ' → live: ' + shotLabel(ui.selectedShotId), 'ok');
    await poll();
  }

  async function onSpeed(speed) {
    if (SPEED_ORDER.indexOf(speed) === -1) return;
    var data = await act('transition-speed', { speed: speed });
    if (data) toast('Transition speed: ' + (SPEED_LABELS[speed] || speed) + ' (' + data.durationMs + ' ms)', 'info');
    await poll();
  }

  async function onAutoLiveChange(on) {
    var data = await act('auto-live', { on: !!on });
    if (data) toast('AutoLive ' + (data.on ? 'enabled' : 'disabled'), 'info');
    await poll();
  }

  function onLayout(mode) {
    if (LAYOUTS.indexOf(mode) === -1) return;
    ui.monitorLayout = mode;
    renderMonitorLayout();
  }

  function onHighlightChange(on, skipPost) {
    ui.highlightBorder = !!on;
    try { window.localStorage.setItem(HIGHLIGHT_KEY, ui.highlightBorder ? '1' : '0'); } catch (err) { /* ignore */ }
    renderHighlight();
    if (!skipPost && state.settings && privateFlags().highlight_borders !== ui.highlightBorder) {
      postSettings({ private: { highlight_borders: ui.highlightBorder } }, null);
    }
  }

  async function onSlotSelect(n) {
    if (!(n === 1 || n === 2)) return;
    if (activeTransitionSlot() === n) {
      toast('Transition slot ' + n + ' is already active.', 'info');
      return;
    }
    var data = await act('transition-slot', { index: n });
    if (data) {
      logEvent('info', 'Transition slot ' + data.index + ' selected');
      toast('Transition slot ' + data.index + ' active', 'ok');
    }
    await poll();
  }

  function onInspectorTab(tab) {
    if (INSPECTOR_TABS.indexOf(tab) === -1) return;
    ui.inspectorTab = tab;
    renderInspector();
  }

  function onBinTab(tab) {
    if (tab === 'main') {
      ui.shotBinTab = 'main';
      renderShotBin();
      return;
    }
    if (tab.indexOf('playlist:') !== 0) return;
    var idx = Number(tab.split(':')[1]);
    if (!(idx >= 1) || !playlists()[idx - 1]) return;
    ui.shotBinTab = 'playlist:' + idx;
    renderShotBin();
  }

  function onPrefsPage(page) {
    if (PREFS_PAGES.indexOf(page) === -1) page = 'general';
    ui.prefsPage = page;
    renderPreferences();
  }

  async function onCanvasPreset(w, h) {
    if (!(w >= 16 && w <= 7680 && h >= 16 && h <= 7680)) return;
    var data = await postSettings({ canvas: { width: Math.round(w), height: Math.round(h) } }, 'Canvas default: ' + Math.round(w) + ' × ' + Math.round(h));
    if (!data) return;
  }

  async function onPrefGeneralSubmit(ev) {
    ev.preventDefault();
    var latRaw = el.prefInputLatency.value.trim();
    var latency = Number(latRaw);
    if (latRaw === '' || !isFinite(latency) || latency < 0) {
      toast('Fixed latency must be a finite number ≥ 0 ms.', 'error');
      el.prefInputLatency.focus();
      return;
    }
    var snaps = el.prefInputSnapshots.value.trim();
    if (!snaps) {
      toast('Snapshots directory must not be empty.', 'error');
      el.prefInputSnapshots.focus();
      return;
    }
    await postSettings({
      fixed_latency_ms: latency,
      snapshots_dir: snaps,
      auto_live_on_by_default: el.prefInputAutoliveOpen.checked
    }, 'General settings applied');
  }

  async function onPrefCanvasSubmit(ev) {
    ev.preventDefault();
    var w = Number(el.prefInputCanvasW.value.trim());
    var h = Number(el.prefInputCanvasH.value.trim());
    var fps = Number(el.prefInputCanvasFps.value.trim());
    if (!(Number.isInteger(w) && w >= 16 && w <= 7680) || !(Number.isInteger(h) && h >= 16 && h <= 7680)) {
      toast('Canvas width and height must be integers within 16–7680 px.', 'error');
      return;
    }
    if (!(Number.isInteger(fps) && fps >= 1 && fps <= 120)) {
      toast('Frame rate must be an integer within 1–120 fps.', 'error');
      return;
    }
    await postSettings({ canvas: { width: w, height: h, fps: fps } }, 'Canvas defaults applied: ' + w + ' × ' + h + ' @ ' + fps + ' fps');
  }

  async function onPrefDisplaySubmit(ev) {
    ev.preventDefault();
    await postSettings({
      shot_display: {
        show_shot_numbers: el.prefInputShowIds.checked,
        show_layer_badges: el.prefInputShowLayerNum.checked,
        compact_cards: el.prefInputCompact.checked
      }
    }, 'Shot display defaults applied');
  }

  async function onPrefPrivateSubmit(ev) {
    ev.preventDefault();
    var data = await postSettings({
      private: {
        remember_selection: el.prefInputRememberSelection.checked,
        highlight_borders: el.prefInputHighlightBorders.checked,
        confirm_clear_playlist: el.prefInputConfirmClear.checked
      }
    }, 'Local flags applied');
    if (data) onHighlightChange(el.prefInputHighlightBorders.checked, true);
  }

  async function onCheckUpdates() {
    if (!el.prefCheckUpdate) return;
    el.prefCheckUpdate.disabled = true;
    var at = nowLabel();
    try {
      var data = await getJson('/api/v1/settings');
      state.settings = data;
      var text;
      if (data.update_source) text = 'Update source: ' + data.update_source + ' (no downloader in this build).';
      else text = 'No update source configured — v' + (data.version || '?') + ' is a local build.';
      ui.updateCheck = { at: at, text: text };
      logEvent('info', 'Update check: ' + text);
      toast(text, data.update_source ? 'info' : 'ok');
    } catch (err) {
      ui.updateCheck = { at: at, text: 'Update check failed: ' + (err && err.message ? err.message : String(err)) };
      logEvent('error', ui.updateCheck.text);
      toast(ui.updateCheck.text, 'error');
    }
    el.prefCheckUpdate.disabled = false;
    renderPreferences();
  }

  function onFullscreen() {
    try {
      if (document.fullscreenElement) {
        document.exitFullscreen();
      } else if (document.documentElement.requestFullscreen) {
        var p = document.documentElement.requestFullscreen();
        if (p && p.catch) p.catch(function () { logEvent('warn', 'Full screen was blocked by the browser'); toast('Full screen was blocked by the browser.', 'error'); });
      } else {
        toast('Full screen is not supported by this browser.', 'error');
      }
    } catch (err) {
      toast('Full screen is not available.', 'error');
    }
  }

  async function onAddDestination(target, streamKey, protocol) {
    el.destAddBtn.disabled = true;
    var payload = { action: 'add-destination', target: target };
    if (streamKey) payload.stream_key = streamKey;
    if (protocol && protocol !== 'auto') payload.protocol = protocol;
    var data = await act('output', payload);
    el.destAddBtn.disabled = false;
    if (data) {
      var dest = data.destination || target;
      ui.selectedDestination = dest;
      el.destInput.value = '';
      if (el.destKeyInput) el.destKeyInput.value = '';
      if (el.destProtocolSelect) el.destProtocolSelect.value = 'auto';
      toast(t('Destination added: ') + dest, 'ok');
    }
    await poll();
  }

  async function onStartBroadcast(dest) {
    if (!dest) return;
    var data = await act('output', { action: 'start-broadcast', destination: dest });
    if (data) {
      ui.selectedDestination = dest;
      toast('Broadcasting to ' + dest, 'ok');
    }
    await poll();
  }

  async function onStopBroadcast() {
    var data = await act('output', { action: 'stop-broadcast' });
    if (data) toast('Broadcast stopped', 'info');
    await poll();
  }

  async function onRecordToggle() {
    var payload = { action: 'toggle-record' };
    var now = serverNowMs();
    if (now !== null) payload.time_ms = now;
    var data = await act('output', payload);
    if (data) {
      var msg = data.recordToDisk ? 'Recording started' : 'Recording stopped';
      if (data.marker) msg += ' · marker: ' + baseName(data.marker);
      toast(msg, data.recordToDisk ? 'ok' : 'info');
    }
    await poll();
    updateRecordTimer();
  }

  async function onIsoToggle() {
    var data = await act('output', { action: 'iso-toggle' });
    if (data) toast('ISO record ' + (data.isoRecord ? 'enabled' : 'disabled'), 'info');
    await poll();
  }

  async function onSnapshot() {
    var data = await act('output', { action: 'snapshot' });
    if (data) toast('Snapshot saved: ' + (data.snapshot || ''), 'ok');
    await poll();
  }

  async function onBroadcastSmart() {
    var out = state.outputs;
    if (!out) return;
    if (out.broadcast) { await onStopBroadcast(); return; }
    var dests = Array.isArray(out.destinations) ? out.destinations : [];
    if (!dests.length) {
      openDialog('output-settings');
      toast('Add a destination first.', 'error');
      el.destInput.focus();
      return;
    }
    var choice = ui.selectedDestination;
    if (choice == null || dests.indexOf(choice) === -1) {
      choice = (out.activeDestination && dests.indexOf(out.activeDestination) !== -1) ? out.activeDestination : dests[0];
    }
    await onStartBroadcast(choice);
  }

  /* ---------- playlist & media actions ---------- */

  function currentPlaylistIndex() {
    if (ui.shotBinTab.indexOf('playlist:') !== 0) return null;
    var idx = Number(ui.shotBinTab.split(':')[1]);
    return playlists()[idx - 1] ? idx : null;
  }

  async function addShotToPlaylist(plIdx, shotId) {
    var data = await act('playlist-add-shot', { playlist: plIdx, shot: shotId });
    if (data) toast('Added ' + shotLabel(shotId) + ' to ' + (data.playlist && data.playlist.name ? data.playlist.name : ('Playlist ' + plIdx)), 'ok');
    await poll();
  }

  async function onPlaylistAddSelected() {
    var plIdx = currentPlaylistIndex();
    if (!plIdx) return;
    var shotId = shotForLayerGo(ui.selectedLayer);
    if (shotId == null || !shotById(shotId)) {
      toast('Select a shot on the selected layer first, then add it to the playlist.', 'error');
      return;
    }
    await addShotToPlaylist(plIdx, shotId);
  }

  async function onPlaylistRemove(plIdx, shotId) {
    var data = await act('playlist-remove-shot', { playlist: plIdx, shot: shotId });
    if (data) toast('Removed ' + shotLabel(shotId) + ' from ' + (data.playlist && data.playlist.name ? data.playlist.name : ('Playlist ' + plIdx)), 'info');
    await poll();
  }

  async function onPlaylistClear() {
    var plIdx = currentPlaylistIndex();
    if (!plIdx) return;
    var pl = playlists()[plIdx - 1];
    if (!pl || !Array.isArray(pl.shotIds) || !pl.shotIds.length) return;
    if (privateFlags().confirm_clear_playlist) {
      var ok = window.confirm('Clear "' + (pl.name || ('Playlist ' + plIdx)) + '" (' + pl.shotIds.length + ' shot' + (pl.shotIds.length === 1 ? '' : 's') + ')?');
      if (!ok) return;
    }
    var data = await act('playlist-clear', { playlist: plIdx });
    if (data) toast((data.playlist && data.playlist.name ? data.playlist.name : 'Playlist') + ' cleared', 'info');
    await poll();
  }

  function selectPlaylistShot(shotId) {
    var shot = shotById(shotId);
    if (!shot) {
      toast('Shot #' + shotId + ' is not in the loaded document.', 'error');
      return;
    }
    var layers = docLayers();
    var layer = (shot.layer != null && shot.layer >= 1 && shot.layer <= layers.length) ? shot.layer - 1 : ui.selectedLayer;
    onSelectShot(layer, shot.id);
  }

  function playOrder() {
    var st = state.stats;
    if (!st || !Array.isArray(st.shots)) return [];
    var ids = [];
    if (ui.shotBinTab.indexOf('playlist:') === 0) {
      var pl = playlists()[Number(ui.shotBinTab.split(':')[1]) - 1];
      if (pl && Array.isArray(pl.shotIds) && pl.shotIds.length) ids = pl.shotIds.slice();
    }
    if (!ids.length) ids = st.shots.map(function (s) { return s.id; });
    return ids.filter(function (id) { return !!shotById(id); });
  }

  function stepPreviewShot(dir) {
    var order = playOrder();
    if (!order.length) {
      toast('No shots in the document to step through.', 'error');
      return;
    }
    var cur = ui.selectedShotId;
    if (cur == null) {
      var pv = previewId(ui.selectedLayer);
      if (pv != null) cur = pv;
    }
    var pos = order.indexOf(cur);
    var next = pos === -1 ? (dir > 0 ? 0 : order.length - 1) : (pos + dir + order.length) % order.length;
    selectPlaylistShot(order[next]);
  }

  function onMediaPrev() { stepPreviewShot(-1); }
  function onMediaNext() { stepPreviewShot(1); }

  function onMediaPlay() {
    var pe = mediaState.preview;
    if (!pe.el || (pe.kind !== 'video' && pe.kind !== 'audio')) {
      var shot = inspectedShot();
      toast(shot
        ? ('No playable video or audio for "' + (shot.name || ('Shot ' + shot.id)) + '" — the preview shows a generated slate.')
        : 'Nothing selected to play.', 'info');
      return;
    }
    ensureAudioContext();
    var p = pe.el.play();
    if (p && p.catch) p.catch(function (err) {
      toast('Playback failed: ' + (err && err.message ? err.message : 'browser blocked play') + '.', 'error');
    });
  }

  function onMediaPause() {
    var pe = mediaState.preview;
    if (pe.el && typeof pe.el.pause === 'function') pe.el.pause();
  }

  function togglePreviewPlay() {
    var pe = mediaState.preview;
    if (pe.el && (pe.kind === 'video' || pe.kind === 'audio') && !pe.el.paused) onMediaPause();
    else onMediaPlay();
  }

  function seekPreviewRatio(ratio) {
    var node = activePreviewElement();
    if (!node) { toast('No playable media in the preview to seek.', 'info'); return; }
    var dur = mediaDuration(node);
    if (!dur) { toast('Media duration is not known yet.', 'info'); return; }
    node.currentTime = Math.max(0, Math.min(dur, dur * Math.max(0, Math.min(1, ratio))));
    updateTransport();
  }

  /* ---------- studio tools: program / stinger render, multistream, audio analysis ---------- */

  async function postJson(path, payload) {
    try {
      var res = await fetch(path, {
        method: 'POST',
        cache: 'no-store',
        headers: { 'Content-Type': 'application/json', 'Accept': 'application/json' },
        body: JSON.stringify(payload || {})
      });
      var data = null;
      try { data = await res.json(); } catch (err) { data = null; }
      if (!res.ok) {
        var msg = (data && data.error) ? data.error : ('Request failed (HTTP ' + res.status + ')');
        logEvent('error', path + ' failed: ' + msg);
        toast(msg, 'error');
        return null;
      }
      logEvent('ok', path + ' ok');
      return data || {};
    } catch (err) {
      var netMsg = 'Network error: ' + (err && err.message ? err.message : String(err));
      logEvent('error', netMsg);
      toast(netMsg, 'error');
      return null;
    }
  }

  function parseProgramInputsText(text) {
    var out = [];
    var lines = String(text || '').split(/\r?\n/);
    for (var i = 0; i < lines.length; i++) {
      var line = lines[i].trim();
      if (!line) continue;
      var parts = line.split('|');
      var path = parts[0].trim();
      if (!path) continue;
      var layer = { path: path };
      if (parts.length > 1 && parts[1].trim() !== '') layer.x = Number(parts[1]) || 0;
      if (parts.length > 2 && parts[2].trim() !== '') layer.y = Number(parts[2]) || 0;
      if (parts.length > 3 && parts[3].trim() !== '') layer.width = Math.max(1, Number(parts[3]) || 0);
      if (parts.length > 4 && parts[4].trim() !== '') layer.height = Math.max(1, Number(parts[4]) || 0);
      if (parts.length > 5 && parts[5].trim() !== '') {
        var keySpec = parts[5].trim();
        var lowSpec = keySpec.toLowerCase();
        if (lowSpec === 'alpha' || lowSpec === 'alpha=1' || lowSpec === 'alpha:true') {
          layer.preserve_alpha = true;
        } else if (lowSpec.indexOf('chroma:') === 0) {
          var cp = keySpec.split(':');
          layer.chroma_key = {
            color: cp[1] && cp[1].trim() ? cp[1].trim() : 'green',
            similarity: cp[2] !== undefined && cp[2].trim() !== '' ? Number(cp[2]) : 0.3,
            blend: cp[3] !== undefined && cp[3].trim() !== '' ? Number(cp[3]) : 0.1,
            despill: cp[4] !== undefined ? !(cp[4].trim() === '0' || cp[4].trim().toLowerCase() === 'false') : true
          };
        } else if (lowSpec.indexOf('luma:') === 0) {
          var lp = keySpec.split(':');
          layer.luma_key = {
            threshold: lp[1] !== undefined && lp[1].trim() !== '' ? Number(lp[1]) : 0.1,
            tolerance: lp[2] !== undefined && lp[2].trim() !== '' ? Number(lp[2]) : 0.1,
            softness: lp[3] !== undefined && lp[3].trim() !== '' ? Number(lp[3]) : 0.0
          };
        }
      }
      out.push(layer);
    }
    return out;
  }

  function programFormPayload() {
    var payload = {
      inputs: parseProgramInputsText(el.studioProgramInputs.value),
      width: Number(el.studioProgramWidth.value) || 640,
      height: Number(el.studioProgramHeight.value) || 360,
      fps: Number(el.studioProgramFps.value) || 25,
      duration_secs: Number(el.studioProgramDuration.value) || 1
    };
    var outPath = el.studioProgramOut.value.trim();
    if (outPath) payload.out = outPath;
    return payload;
  }

  async function onProgramConfigure() {
    var payload = Object.assign({ action: 'configure-program' }, programFormPayload());
    var data = await act('output', payload);
    if (data) {
      toast('Program inputs configured (' + ((data.program && data.program.inputs) ? data.program.inputs.length : 0) + ' layers)', 'ok');
      if (el.studioProgramResult) setText(el.studioProgramResult, JSON.stringify(data.program || data, null, 2));
    }
    await poll();
  }

  async function onProgramRender() {
    var payload = programFormPayload();
    if (!payload.inputs.length) { toast('Add at least one program layer (path|x|y|width|height).', 'error'); return; }
    var data = await postJson('/api/v1/program/render', payload);
    if (data) {
      if (el.studioProgramResult) setText(el.studioProgramResult, JSON.stringify(data, null, 2));
      toast('Program preview rendered: ' + baseName(data.out || ''), 'ok');
      await poll();
    }
  }

  async function onStingerRender() {
    var payload = {
      clip_a: el.studioStingerA.value.trim(),
      clip_b: el.studioStingerB.value.trim(),
      out: el.studioStingerOut.value.trim(),
      offset_secs: Number(el.studioStingerOffset.value) || 0,
      inOffsetTime: Number(el.studioStingerIn.value) || 0,
      outOffsetTime: Number(el.studioStingerOutOffset.value) || 0,
      useAudio: !!(el.studioStingerUseAudio && el.studioStingerUseAudio.checked)
    };
    var movie = el.studioStingerMovie.value.trim();
    if (movie) payload.stinger_movie = movie;
    var data = await postJson('/api/v1/stinger/render', payload);
    if (data) {
      if (el.studioStingerResult) setText(el.studioStingerResult, JSON.stringify(data, null, 2));
      var warnText = (data.warnings && data.warnings.length) ? (' Warning: ' + data.warnings.join('; ')) : '';
      toast('Stinger rendered: ' + baseName(data.out || '') + warnText, data.warnings && data.warnings.length ? 'info' : 'ok');
      await poll();
    }
  }

  async function onMultistreamAction(action) {
    var payload = { action: action };
    if (action === 'set_base_url') {
      payload.base_url = el.studioMsBase.value.trim();
    } else if (action === 'create_session') {
      payload.session_id = el.studioMsSession.value.trim();
      payload.region = el.studioMsRegion.value.trim() || 'default';
    } else if (action === 'add_destination') {
      payload.destination_id = el.studioMsDestId.value.trim();
      payload.rtmp_url = el.studioMsDestUrl.value.trim();
      payload.rtmp_key = el.studioMsDestKey.value.trim();
    }
    var data = await postJson('/api/v1/multistream', payload);
    if (data) {
      var extra = data.events ? (' Events: ' + data.events.join(', ')) : (data.response ? (' Response: ' + JSON.stringify(data.response)) : '');
      toast('Multistream ' + action + ' ok' + extra, 'ok');
      await poll();
    }
  }

  async function onAudioAnalyze() {
    var path = el.studioAudioPath.value.trim();
    if (!path) { toast('Enter a WAV or media file path first.', 'error'); return; }
    var payload = { path: path, feed_av_sync: !!(el.studioAudioFeed && el.studioAudioFeed.checked) };
    var data = await postJson('/api/v1/audio/analyze', payload);
    if (data) {
      var a = data.analysis || {};
      var meters = Array.isArray(a.meters) ? a.meters.map(function (m) {
        return 'ch' + m.channel + ': peak ' + Number(m.peak_db || 0).toFixed(2) + ' dB, level ' + Number(m.smoothed || 0).toFixed(3);
      }) : [];
      var text = 'Format: ' + (a.format || '?') + ' | ' + (a.sample_rate || 0) + ' Hz, ' + (a.channels || 0) + ' ch, ' + (a.duration_ms || 0) + ' ms, ' + (a.blocks || 0) + ' blocks\n' + meters.join('\n');
      if (data.avSync && data.avSync.fed) text += '\nA/V sync: ' + data.avSync.result + ' residual ' + (data.avSync.residual_us !== null && data.avSync.residual_us !== undefined ? data.avSync.residual_us + ' us' : '-') + ', queued avg ' + (data.avSync.queued_avg_us || 0) + ' us';
      if (el.studioAudioResult) setText(el.studioAudioResult, text);
      toast('Audio analyzed: ' + (a.frames || 0) + ' frames', 'ok');
      await poll();
    }
  }

  function renderStudioTools() {
    var study = state.study || {};
    if (el.studioMeters) {
      var m = study.meters;
      if (m && Array.isArray(m.channels)) {
        var lines = m.channels.map(function (c) {
          return 'ch' + c.channel + '  ' + Number(c.clamped_db || 0).toFixed(2) + ' dB  level ' + Number(c.smoothed || 0).toFixed(3) + '  peak ' + Number(c.peak || 0).toFixed(3);
        });
        setText(el.studioMeters, 'Meters (' + m.channelCount + ' channels)\n' + lines.join('\n'));
      }
    }
    if (el.studioAvSync && study.avSync) {
      var s = study.avSync;
      setText(el.studioAvSync, 'A/V sync: adjustments ' + s.adjustments + ', applied ' + (s.applied_latency_us || 0) + ' us, extra audio delay ' + (s.extra_audio_delay_us || 0) + ' us, video leads ' + (s.video_leads_us || 0) + ' us, queued avg ' + (s.queued_avg_us || 0) + ' us, warning ' + (s.warning_latched ? 'latched' : 'clear'));
    }
    if (el.studioTransitionBank && study.transitionBank) {
      var b = study.transitionBank;
      var ids = Array.isArray(b.unique_ids) ? b.unique_ids : [];
      setText(el.studioTransitionBank, 'Transition bank: selected slot ' + b.selected + ' (' + ids.join(' | ') + ')  duration ' + b.duration_us + ' us  interpolator ' + b.interpolator);
    }
    if (el.studioMsState && study.multistream && study.multistream.state) {
      var ms = study.multistream.state;
      var dests = Array.isArray(ms.destinationsList) ? ms.destinationsList : [];
      setText(el.studioMsState, 'Transport: ' + (ms.transport || 'offline') + '  session: ' + (ms.session || 'none') + '  started: ' + (ms.started ? 'yes' : 'no') + '\nDestinations: ' + (dests.length ? dests.map(function (d) { return d.destinationId + ' [' + d.state + ']'; }).join(', ') : 'none') + '\n' + (ms.logs || []).slice(-4).join('\n'));
    }
    if (el.studioProgramResult && study.program && study.program.lastRender && el.studioProgramResult.getAttribute('data-manual') !== '1') {
      var r = study.program.lastRender;
      setText(el.studioProgramResult, 'Last render: ' + (r.out || '') + ' (' + (r.size_bytes || 0) + ' bytes, ' + (r.layers || 0) + ' layers, trigger: ' + (r.triggeredBy || 'manual') + ')');
    }
  }

  /* ---------- events ---------- */

  el.menubar.addEventListener('click', function (ev) {
    var btn = ev.target.closest('.menu-btn');
    if (btn) {
      var menu = btn.closest('.menu');
      var willOpen = !menu.classList.contains('is-open');
      closeAllMenus();
      if (willOpen) {
        menu.classList.add('is-open');
        btn.setAttribute('aria-expanded', 'true');
      }
      return;
    }
    var subBtn = ev.target.closest('.menu-sub-trigger');
    if (subBtn) {
      var wrap = subBtn.closest('.menu-sub-wrap');
      var open = !wrap.classList.contains('is-open');
      closeSubmenus(wrap);
      wrap.classList.toggle('is-open', open);
      subBtn.setAttribute('aria-expanded', open ? 'true' : 'false');
    }
  });

  el.menubar.addEventListener('mouseover', function (ev) {
    var menu = ev.target.closest('.menu');
    if (!menu) return;
    if (!el.menubar.querySelector('.menu.is-open')) return;
    if (!menu.classList.contains('is-open')) openMenu(menu);
  });

  document.addEventListener('click', function (ev) {
    var cmdEl = ev.target.closest('[data-cmd]');
    if (cmdEl && !cmdEl.disabled) {
      if (cmdEl.closest('.menu-drop')) closeAllMenus();
      runCommand(cmdEl.getAttribute('data-cmd'), cmdEl);
    }
    if (!ev.target.closest('.menu')) {
      closeAllMenus();
    } else if (!ev.target.closest('.menu-sub-wrap')) {
      closeSubmenus();
    }

    var slotBtn = ev.target.closest('.transition-slot');
    if (slotBtn) { onSlotSelect(Number(slotBtn.getAttribute('data-slot'))); return; }

    var layoutBtn = ev.target.closest('[data-action="layout"]');
    if (layoutBtn) { onLayout(layoutBtn.getAttribute('data-layout')); return; }

    var selLayer = ev.target.closest('[data-action="select-layer"]');
    if (selLayer) { onSelectLayer(Number(selLayer.getAttribute('data-layer'))); return; }

    var tab = ev.target.closest('[data-inspector-tab]');
    if (tab) { onInspectorTab(tab.getAttribute('data-inspector-tab')); return; }

    var binTab = ev.target.closest('[data-bin-tab]');
    if (binTab) { onBinTab(binTab.getAttribute('data-bin-tab')); return; }

    var prefsBtn = ev.target.closest('[data-prefs-page]');
    if (prefsBtn) { onPrefsPage(prefsBtn.getAttribute('data-prefs-page')); return; }

    var presetBtn = ev.target.closest('[data-canvas-preset]');
    if (presetBtn) {
      var dims = presetBtn.getAttribute('data-canvas-preset').split('x');
      onCanvasPreset(Number(dims[0]), Number(dims[1]));
      return;
    }

    var speedBtn = ev.target.closest('#speed-selector [data-speed]');
    if (speedBtn) { onSpeed(speedBtn.getAttribute('data-speed')); return; }

    var pickerAdd = ev.target.closest('[data-action="playlist-picker-add"]');
    if (pickerAdd) {
      addShotToPlaylist(Number(pickerAdd.getAttribute('data-playlist')), Number(pickerAdd.getAttribute('data-shot')));
      return;
    }
    var plSelect = ev.target.closest('[data-action="playlist-select-shot"]');
    if (plSelect) {
      selectPlaylistShot(Number(plSelect.getAttribute('data-shot')));
      return;
    }
    var plRemove = ev.target.closest('[data-action="playlist-remove"]');
    if (plRemove) {
      onPlaylistRemove(Number(plRemove.getAttribute('data-playlist')), Number(plRemove.getAttribute('data-shot')));
      return;
    }
  });

  document.addEventListener('keydown', function (ev) {
    if (ev.key === 'Escape') {
      var openMenuEl = el.menubar.querySelector('.menu.is-open');
      if (openMenuEl) {
        closeAllMenus();
        var b = openMenuEl.querySelector('.menu-btn');
        if (b) b.focus();
      }
      return;
    }
    var target = ev.target;
    var typing = !!(target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable));
    if (!typing && ev.ctrlKey && !ev.altKey && (ev.key === 's' || ev.key === 'S')) {
      ev.preventDefault();
      onSave();
      return;
    }
    if (!typing && ev.altKey && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown')) {
      ev.preventDefault();
      onSelectLayer(ui.selectedLayer + (ev.key === 'ArrowUp' ? -1 : 1));
      return;
    }
    if (typing || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (document.querySelector('dialog[open]')) return;
    var key = ev.key;
    if (key === ' ' || key === 'Spacebar') { ev.preventDefault(); togglePreviewPlay(); }
    else if (key === 'g' || key === 'G') { onGo(ui.selectedLayer); }
    else if (key === 'r' || key === 'R') { onRecordToggle(); }
    else if (key === 's' || key === 'S') { onSnapshot(); }
    else if (key === 'i' || key === 'I') { onIsoToggle(); }
    else if (key === 'f' || key === 'F') { onFullscreen(); }
    else if (key === '1') { onSlotSelect(1); }
    else if (key === '2') { onSlotSelect(2); }
    else if (key === '?') { ev.preventDefault(); openPrefsPage('shortcuts'); }
  });

  el.layerList.addEventListener('click', function (ev) {
    var chip = ev.target.closest('[data-action="select-shot"]');
    if (chip) {
      onSelectShot(Number(chip.getAttribute('data-layer')), Number(chip.getAttribute('data-shot')));
      return;
    }
    var goBtn = ev.target.closest('[data-action="go"]');
    if (goBtn) {
      if (!goBtn.disabled) onGo(Number(goBtn.getAttribute('data-layer')));
      return;
    }
  });

  el.layerList.addEventListener('keydown', function (ev) {
    if (ev.key !== 'Enter' && ev.key !== ' ') return;
    var info = ev.target.closest('[data-action="select-layer"]');
    if (info) {
      ev.preventDefault();
      onSelectLayer(Number(info.getAttribute('data-layer')));
    }
  });

  el.openForm.addEventListener('submit', onOpenSubmit);
  el.autoLive.addEventListener('change', function () { onAutoLiveChange(el.autoLive.checked); });
  el.highlight.addEventListener('change', function () { onHighlightChange(el.highlight.checked); });

  el.destList.addEventListener('click', function (ev) {
    var row = ev.target.closest('[data-action="select-destination"]');
    if (!row) return;
    ui.selectedDestination = row.getAttribute('data-destination');
    renderOutputs();
  });

  el.destDetail.addEventListener('click', function (ev) {
    var start = ev.target.closest('[data-action="start-broadcast"]');
    if (start) { onStartBroadcast(start.getAttribute('data-destination')); return; }
    var stop = ev.target.closest('[data-action="stop-broadcast"]');
    if (stop) { onStopBroadcast(); return; }
  });

  el.destForm.addEventListener('submit', function (ev) {
    ev.preventDefault();
    var target = el.destInput.value.trim();
    var streamKey = el.destKeyInput ? el.destKeyInput.value.trim() : '';
    var protocol = el.destProtocolSelect ? el.destProtocolSelect.value : 'auto';
    if (!target) {
      toast(t('Enter a stream target first.'), 'error');
      el.destInput.focus();
      return;
    }
    onAddDestination(target, streamKey, protocol);
  });

  el.outputAddFocus.addEventListener('click', function () {
    el.destInput.focus();
    el.destInput.select();
  });

  el.broadcastStop.addEventListener('click', function () {
    if (!el.broadcastStop.disabled) onStopBroadcast();
  });
  el.recordToggle.addEventListener('click', function () { onRecordToggle(); });
  el.isoToggle.addEventListener('click', function () { onIsoToggle(); });
  el.snapshotBtn.addEventListener('click', function () { onSnapshot(); });
  if (el.openStudioTools) el.openStudioTools.addEventListener('click', function () { openDialog('studio-tools'); });
  if (el.studioProgramConfigureBtn) el.studioProgramConfigureBtn.addEventListener('click', function () { onProgramConfigure(); });
  if (el.studioProgramRenderBtn) el.studioProgramRenderBtn.addEventListener('click', function () { onProgramRender(); });
  if (el.studioStingerRenderBtn) el.studioStingerRenderBtn.addEventListener('click', function () { onStingerRender(); });
  if (el.studioMsBaseBtn) el.studioMsBaseBtn.addEventListener('click', function () { onMultistreamAction('set_base_url'); });
  if (el.studioMsCreateBtn) el.studioMsCreateBtn.addEventListener('click', function () { onMultistreamAction('create_session'); });
  if (el.studioMsAddBtn) el.studioMsAddBtn.addEventListener('click', function () { onMultistreamAction('add_destination'); });
  if (el.studioMsStartBtn) el.studioMsStartBtn.addEventListener('click', function () { onMultistreamAction('start'); });
  if (el.studioMsStopBtn) el.studioMsStopBtn.addEventListener('click', function () { onMultistreamAction('stop'); });
  if (el.studioMsCheckBtn) el.studioMsCheckBtn.addEventListener('click', function () { onMultistreamAction('check'); });
  if (el.studioMsDeleteBtn) el.studioMsDeleteBtn.addEventListener('click', function () { onMultistreamAction('delete'); });
  if (el.studioAudioAnalyzeBtn) el.studioAudioAnalyzeBtn.addEventListener('click', function () { onAudioAnalyze(); });

  el.mediaPrev.addEventListener('click', onMediaPrev);
  el.mediaPlay.addEventListener('click', onMediaPlay);
  el.mediaPause.addEventListener('click', onMediaPause);
  el.mediaNext.addEventListener('click', onMediaNext);
  if (el.transportTrack) {
    el.transportTrack.addEventListener('click', function (ev) {
      var rect = el.transportTrack.getBoundingClientRect();
      if (rect.width > 0) seekPreviewRatio((ev.clientX - rect.left) / rect.width);
    });
    el.transportTrack.addEventListener('keydown', function (ev) {
      var node = activePreviewElement();
      var dur = mediaDuration(node);
      if (!node || !dur) return;
      if (ev.key === 'ArrowRight') { ev.preventDefault(); seekPreviewRatio(((node.currentTime || 0) + Math.max(1, dur * 0.05)) / dur); }
      else if (ev.key === 'ArrowLeft') { ev.preventDefault(); seekPreviewRatio(((node.currentTime || 0) - Math.max(1, dur * 0.05)) / dur); }
      else if (ev.key === 'Home') { ev.preventDefault(); seekPreviewRatio(0); }
      else if (ev.key === 'End') { ev.preventDefault(); seekPreviewRatio(1); }
    });
  }

  el.playlistAddSelected.addEventListener('click', onPlaylistAddSelected);
  el.playlistClear.addEventListener('click', onPlaylistClear);

  if (el.prefGeneralForm) el.prefGeneralForm.addEventListener('submit', onPrefGeneralSubmit);
  if (el.prefCanvasForm) el.prefCanvasForm.addEventListener('submit', onPrefCanvasSubmit);
  if (el.prefDisplayForm) el.prefDisplayForm.addEventListener('submit', onPrefDisplaySubmit);
  if (el.prefPrivateForm) el.prefPrivateForm.addEventListener('submit', onPrefPrivateSubmit);
  if (el.prefCheckUpdate) el.prefCheckUpdate.addEventListener('click', onCheckUpdates);
  if (el.prefRefreshAdvanced) el.prefRefreshAdvanced.addEventListener('click', function () {
    if (el.prefAdvancedJson) el.prefAdvancedJson.textContent = JSON.stringify(diagnosticsObject(), null, 2);
    toast('Diagnostics refreshed', 'info');
  });
  if (el.prefCopyAdvanced) el.prefCopyAdvanced.addEventListener('click', function () {
    copyText(JSON.stringify(diagnosticsObject(), null, 2), 'Diagnostics copied to clipboard');
  });
  if (el.prefDebugRefresh) el.prefDebugRefresh.addEventListener('click', function () { logEvent('info', 'Manual state refresh requested'); poll(); });
  if (el.prefDebugClear) el.prefDebugClear.addEventListener('click', function () { eventLog = []; renderPreferences(); toast('Event log cleared', 'info'); });

  document.addEventListener('pointerdown', function () {
    if (mediaState.ctx && mediaState.ctx.state === 'suspended') {
      var p = mediaState.ctx.resume();
      if (p && p.catch) p.catch(function () { /* ignore */ });
    }
  }, true);

  var closeButtons = document.querySelectorAll('[data-close-dialog]');
  for (var ci = 0; ci < closeButtons.length; ci++) {
    closeButtons[ci].addEventListener('click', function (ev) {
      closeDialog(ev.currentTarget.closest('dialog'));
    });
  }

  var dialogs = [el.outputDialog, el.prefsDialog, el.aboutDialog, el.recordingsDialog, el.studioDialog];
  for (var di = 0; di < dialogs.length; di++) {
    (function (dlg) {
      if (!dlg) return;
      dlg.addEventListener('click', function (ev) {
        if (ev.target === dlg) closeDialog(dlg);
      });
    })(dialogs[di]);
  }

  document.addEventListener('visibilitychange', function () {
    if (!document.hidden) poll();
  });

  /* ---------- boot ---------- */

  initLanguage();
  renderMeters({ preview: 0, master: 0 });
  renderConnection();
  renderHighlight();
  renderMonitorLayout();
  renderTransition();
  renderOutputs();
  renderPreferences();
  renderRecordings();
  poll();
  window.setInterval(poll, POLL_MS);
  window.setInterval(updateRecordTimer, 200);
})();
