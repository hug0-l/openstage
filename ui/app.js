/* OpenStage Web GUI — vanilla JS, no dependencies, same-origin fetches only.
 * Layout follows the main-window structure: 11-menu bar, Live/Preview workspace with
 * monitors + transport + audio strips + transition bar, 6-tab Inspector, Shot Bin /
 * Layers with playlist tabs, Output Settings two-pane dialog and a status bar. */
(function () {
  'use strict';

  var POLL_MS = 1500;
  var SPEED_ORDER = ['slowest', 'slow', 'normal', 'fast', 'fastest'];
  var SPEED_LABELS = { slowest: 'Slowest', slow: 'Slow', normal: 'Normal', fast: 'Fast', fastest: 'Fastest' };
  var DEFAULT_SPEEDS = { slowest: 2000, slow: 1200, normal: 800, fast: 400, fastest: 150 };
  var FALLBACK_LAYERS = ['Title', 'Foreground', 'Normal', 'Background', 'Audio'];
  var LAYOUTS = ['both', 'preview', 'live'];
  var HIGHLIGHT_KEY = 'openstage.gui.highlight';

  function $(id) { return document.getElementById(id); }

  var el = {
    menubar: $('menubar'),
    conn: $('connection-status'), connLabel: $('connection-label'),
    statusConn: $('status-conn'), statusConnItem: $('status-conn-item'),
    docPill: $('doc-pill-name'),
    openForm: $('open-form'), openPath: $('open-path'), openBtn: $('open-btn'),
    statusDoc: $('status-doc'), statusAutoLive: $('status-autolive'),
    statusSpeed: $('status-speed'), statusLatency: $('status-latency'),
    menuAutoLive: $('menu-autolive-state'),
    chipStream: $('chip-stream'), chipStreamValue: $('chip-stream-value'),
    chipRecord: $('chip-record'), chipRecordValue: $('chip-record-value'),
    chipIso: $('chip-iso'), chipIsoValue: $('chip-iso-value'),
    layoutTabs: document.querySelectorAll('[data-action="layout"]'),
    highlight: $('highlight-border'), monitorStage: $('monitor-stage'),
    previewLayerChip: $('preview-layer-chip'), previewKicker: $('preview-kicker'),
    previewShotName: $('preview-shot-name'), previewShotMeta: $('preview-shot-meta'),
    programLiveCount: $('program-live-count'), programEmpty: $('program-empty'),
    programLiveList: $('program-live-list'),
    transitionBar: $('transition-bar'), transitionLabel: $('transition-label'),
    transitionMeta: $('transition-meta'), transitionFill: $('transition-fill'),
    speedSelector: $('speed-selector'), autoLive: $('auto-live'),
    goBtn: $('go-btn'), goSub: $('go-sub'),
    inspectorTabs: $('inspector-tabs'), inspectorTargetChip: $('inspector-target-chip'),
    shotEmpty: $('inspector-shot-empty'), shotProps: $('inspector-shot-props'),
    shotName: $('insp-shot-name'), shotKind: $('insp-shot-kind'),
    shotLayer: $('insp-shot-layer'), shotId: $('insp-shot-id'), shotState: $('insp-shot-state'),
    shotBinTabs: $('shot-bin-tabs'), shotBinSummary: $('shot-bin-summary'),
    binMain: $('bin-main'), playlistEditor: $('playlist-editor'), playlistName: $('playlist-name'),
    layerList: $('layer-list'),
    rawState: $('raw-state'), rawUpdated: $('raw-updated'),
    outputDialog: $('output-settings-dialog'), broadcastChip: $('broadcast-chip'),
    destCount: $('dest-count'), destList: $('dest-list'), destDetail: $('dest-detail'),
    destForm: $('dest-form'), destInput: $('dest-input'), destAddBtn: $('dest-add-btn'),
    outputAddFocus: $('output-add-focus'), broadcastStop: $('broadcast-stop'),
    recordToggle: $('record-toggle'), recordToggleLabel: $('record-toggle-label'),
    recordTimer: $('record-timer'), recordDetail: $('record-detail'),
    isoToggle: $('iso-toggle'), snapshotBtn: $('snapshot-btn'), snapshotDetail: $('snapshot-detail'),
    prefsDialog: $('preferences-dialog'), prefsNav: $('prefs-nav'),
    prefDoc: $('pref-doc'), prefAutoLive: $('pref-autolive'), prefSpeed: $('pref-speed'),
    prefLatTarget: $('pref-lat-target'), prefLatDelay: $('pref-lat-delay'),
    prefLatDrift: $('pref-lat-drift'), prefLatStep: $('pref-lat-step'),
    prefsGeneral: document.querySelector('[data-prefs-pane="general"]'),
    prefsPlaceholder: $('prefs-placeholder'),
    prefsPlaceholderTitle: $('prefs-placeholder-title'),
    prefsPlaceholderText: $('prefs-placeholder-text'),
    aboutDialog: $('about-dialog'), aboutServer: $('about-server'),
    aboutSession: $('about-session'), aboutDoc: $('about-doc'), aboutFeed: $('about-feed'),
    toast: $('toast')
  };

  var state = {
    stats: null, latency: null, outputs: null, streaming: null, speedtest: null,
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
    transitionSlot: 1,
    selectedDestination: null,
    prefsPage: 'general'
  };
  var transition = { active: false, layer: null, durationMs: 0, startedPerf: 0, progress: 0, token: 0, raf: 0, resetTimer: 0 };
  var pollInFlight = false;
  var pollQueued = false;
  var toastTimer = 0;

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

  function fmtMs(value) {
    return (typeof value === 'number' && isFinite(value)) ? (Math.round(value * 10) / 10) + ' ms' : '—';
  }

  function fmtClock(ms) {
    var total = Math.max(0, Math.floor(ms / 1000));
    var h = Math.floor(total / 3600);
    var m = Math.floor((total % 3600) / 60);
    var s = total % 60;
    function pad(n) { return n < 10 ? '0' + n : String(n); }
    return pad(h) + ':' + pad(m) + ':' + pad(s);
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

  /* ---------- data accessors ---------- */

  function docLayers() {
    var st = state.stats;
    if (st && Array.isArray(st.layers) && st.layers.length) return st.layers;
    return FALLBACK_LAYERS;
  }

  function layerName(index) {
    var layers = docLayers();
    return (index >= 0 && index < layers.length) ? layers[index] : ('Layer ' + (index + 1));
  }

  function layerNameByNumber(layer1) {
    return layerName(layer1 - 1);
  }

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

  function runCommand(cmd, sourceEl) {
    if (!cmd) return;
    if (cmd.indexOf('select-layer:') === 0) { onSelectLayer(Number(cmd.slice('select-layer:'.length))); return; }
    if (cmd.indexOf('speed:') === 0) { onSpeed(cmd.slice('speed:'.length)); return; }
    if (cmd.indexOf('layout:') === 0) { onLayout(cmd.slice('layout:'.length)); return; }
    switch (cmd) {
      case 'focus-open':
        el.openPath.focus();
        el.openPath.select();
        toast('Enter the path of a .wcst document and press Load.', 'info');
        break;
      case 'preferences': openDialog('preferences'); break;
      case 'about': openDialog('about'); break;
      case 'output-settings': openDialog('output-settings'); break;
      case 'go': onGo(ui.selectedLayer); break;
      case 'auto-live-toggle': onAutoLiveChange(!(state.stats && state.stats.autoLive)); break;
      case 'toggle-record': onRecordToggle(); break;
      case 'snapshot': onSnapshot(); break;
      case 'iso-toggle': onIsoToggle(); break;
      case 'broadcast-smart': onBroadcastSmart(); break;
      case 'fullscreen': onFullscreen(); break;
      default: break;
    }
  }

  /* ---------- dialogs ---------- */

  function dialogFor(name) {
    if (name === 'output-settings') return el.outputDialog;
    if (name === 'preferences') return el.prefsDialog;
    if (name === 'about') return el.aboutDialog;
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
    }
    if (typeof dlg.showModal === 'function') {
      if (!dlg.open) dlg.showModal();
    } else {
      dlg.setAttribute('open', '');
    }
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
      el.transitionLabel.textContent = name + ' · transition running';
      el.transitionMeta.textContent = Math.round(transition.durationMs) + ' ms · ' + pct + '%';
    } else if (transition.progress >= 1 && transition.layer != null) {
      el.transitionBar.dataset.state = 'done';
      el.transitionLabel.textContent = name + ' · cut complete';
      el.transitionMeta.textContent = 'Live on program';
    } else {
      el.transitionBar.dataset.state = 'idle';
      el.transitionLabel.textContent = 'Transition idle';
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

  function renderMeters() {
    var meters = document.querySelectorAll('.meter');
    for (var i = 0; i < meters.length; i++) {
      var kind = meters[i].getAttribute('data-meter');
      var total = 14;
      var lit = kind === 'master' ? 9 : 7;
      var html = '';
      for (var s = 0; s < total; s++) {
        var cls = 'meter-seg';
        if (s < lit) {
          cls += ' is-lit';
          if (s >= 12) cls += ' is-hot';
          else if (s >= 9) cls += ' is-warm';
        }
        html += '<span class="' + cls + '"></span>';
      }
      meters[i].innerHTML = html;
    }
  }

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
      el.previewKicker.textContent = target.explicit ? 'Selected for Go' : 'Queued preview';
      el.previewShotName.textContent = shot.name || ('Shot ' + shot.id);
      var bits = ['Shot #' + shot.id, 'on ' + lname];
      if (shot.kind) bits.push(shot.kind);
      el.previewShotMeta.textContent = bits.join(' · ');
      el.previewShotName.classList.remove('is-empty');
    } else {
      el.previewKicker.textContent = 'Preview';
      el.previewShotName.textContent = 'Nothing queued';
      el.previewShotMeta.textContent = 'Pick a shot on ' + lname + ' in the Shot Bin';
      el.previewShotName.classList.add('is-empty');
    }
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
    if (!liveRows.length) {
      if (el.programEmpty) el.programEmpty.hidden = false;
      setHtml(el.programLiveList, '');
      el.programLiveList.hidden = true;
      return;
    }
    if (el.programEmpty) el.programEmpty.hidden = true;
    el.programLiveList.hidden = false;
    var html = liveRows.map(function (r) {
      var sname = r.shot && r.shot.name ? r.shot.name : ('Shot ' + r.shotId);
      return '<button class="program-line' + (r.layer === ui.selectedLayer ? ' is-selected' : '') + '" type="button" data-action="select-layer" data-layer="' + r.layer + '" title="Select ' + esc(r.name) + '">' +
        '<span class="program-line-num">' + (r.layer + 1) + '</span>' +
        '<span class="program-line-layer">' + esc(r.name) + '</span>' +
        '<span class="program-line-shot">' + esc(sname) + '</span>' +
        '<span class="program-line-id">#' + r.shotId + '</span>' +
      '</button>';
    }).join('');
    setHtml(el.programLiveList, html);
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
    var slots = document.querySelectorAll('.transition-slot');
    for (var i = 0; i < slots.length; i++) {
      var n = Number(slots[i].getAttribute('data-slot'));
      var active = n === ui.transitionSlot;
      slots[i].classList.toggle('is-active', active);
      slots[i].setAttribute('aria-pressed', active ? 'true' : 'false');
    }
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
      return;
    }
    el.shotProps.hidden = false;
    el.shotEmpty.hidden = true;
    el.shotName.textContent = shot.name || ('Shot ' + shot.id);
    el.shotKind.textContent = shot.kind || '—';
    el.shotLayer.textContent = shot.layer != null ? (shot.layer + ' · ' + layerNameByNumber(shot.layer)) : 'Unassigned';
    el.shotId.textContent = '#' + shot.id;
    el.shotState.textContent = shotStateText(shot);
    el.inspectorTargetChip.textContent = shot.name || ('Shot ' + shot.id);
  }

  function renderLayerList() {
    var layers = docLayers();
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
              '<span class="shot-chip-id">#' + s.id + '</span>' +
            '</button>';
          }).join('')
        : '<span class="shot-empty">No shots on this layer</span>';
      return '<div class="layer-row' + (hasLive ? ' has-live' : '') + (isSelectedLayer ? ' is-selected' : '') + '" data-layer-row="' + i + '">' +
        '<div class="layer-row-info" data-action="select-layer" data-layer="' + i + '" role="button" tabindex="0" aria-label="Select layer ' + esc(name) + '" aria-pressed="' + (isSelectedLayer ? 'true' : 'false') + '">' +
          '<div class="layer-row-head">' +
            '<span class="layer-num">' + (i + 1) + '</span>' +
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

  function renderShotBin() {
    var layers = docLayers();
    var shots = (state.stats && Array.isArray(state.stats.shots)) ? state.stats.shots.length : 0;
    el.shotBinSummary.textContent = layers.length + ' layers · ' + shots + (shots === 1 ? ' shot' : ' shots');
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
    if (!isMain) {
      var parts = ui.shotBinTab.split(':');
      el.playlistName.textContent = 'Playlist ' + (parts[1] || '1');
    }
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
      var detailHtml =
        '<div class="prop-row"><span class="prop-label">Name:</span><span class="prop-value" title="' + esc(selected) + '">' + esc(selected) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">Destination:</span><span class="prop-value prop-mono" title="' + esc(selected) + '">' + esc(selected) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">State:</span><span class="dest-state ' + stateClass + '">' + esc(stateText) + '</span></div>' +
        '<div class="prop-row"><span class="prop-label">Encoding:</span><span class="prop-value prop-na">n/a — not available in this build</span></div>' +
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
      var where = out.activeRecording.path ? out.activeRecording.path : 'default location';
      el.recordDetail.textContent = 'Recording to ' + where + ' · ' + (out.recordingCount || 0) +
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
      var recent = snaps.slice(-3).reverse();
      el.snapshotDetail.textContent = snaps.length + ' snapshot' + (snaps.length === 1 ? '' : 's') + ': ' +
        recent.join(', ') + (snaps.length > 3 ? ' …' : '');
      el.snapshotDetail.title = snaps.join(', ');
    } else {
      el.snapshotDetail.textContent = 'No snapshots taken.';
      el.snapshotDetail.title = '';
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

  function renderPreferences() {
    var st = state.stats, lat = state.latency;
    var docTitle = (st && st.document && st.document.title) ? st.document.title : 'OpenStage';
    el.prefDoc.textContent = docTitle;
    var auto = !!(st && st.autoLive);
    el.prefAutoLive.textContent = auto ? 'On' : 'Off';
    var speed = (st && st.transitionSpeed) ? st.transitionSpeed : 'normal';
    el.prefSpeed.textContent = (SPEED_LABELS[speed] || speed) + ' · ' + speedOf(speed) + ' ms';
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
    var activeLabel = 'General';
    for (var i = 0; i < btns.length; i++) {
      var b = btns[i];
      var active = b.getAttribute('data-prefs-page') === ui.prefsPage;
      b.classList.toggle('is-active', active);
      if (active) {
        activeLabel = b.textContent.trim();
        b.setAttribute('aria-current', 'page');
      } else {
        b.removeAttribute('aria-current');
      }
    }
    var isGeneral = ui.prefsPage === 'general';
    el.prefsGeneral.hidden = !isGeneral;
    el.prefsPlaceholder.hidden = isGeneral;
    if (!isGeneral) {
      el.prefsPlaceholderTitle.textContent = activeLabel;
      el.prefsPlaceholderText.textContent = activeLabel + ' preferences are not available in this build.';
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
      outputs: state.outputs
    };
    el.rawState.textContent = JSON.stringify(payload, null, 2);
    el.rawUpdated.textContent = 'updated ' + new Date().toLocaleTimeString();
  }

  function render() {
    renderConnection();
    renderStatusBar();
    renderStatusRow();
    renderMonitorLayout();
    renderHighlight();
    renderPreviewMonitor();
    renderProgramMonitor();
    renderTransition();
    renderInspector();
    renderShotBin();
    renderOutputs();
    renderGo();
    renderPreferences();
    renderAbout();
    renderRaw();
    updateRecordTimer();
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
    if (['shot', 'video', 'audio', 'chroma', 'motion', 'misc'].indexOf(ui.inspectorTab) === -1) ui.inspectorTab = 'shot';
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
        getJson('/api/v1/state/speedtest')
      ]);
      state.stats = results[0];
      state.latency = results[1];
      state.outputs = results[2];
      state.streaming = results[3];
      state.speedtest = results[4];
      state.online = true;
      state.everConnected = true;
      state.lastError = null;
      if (state.latency && typeof state.latency.qpcTimestamp === 'number') {
        serverClock.qpcMs = state.latency.qpcTimestamp / 1e6;
        serverClock.perfAt = performance.now();
      }
      applySpeedTable(state.stats);
      sanitizeUiState();
      render();
    } catch (err) {
      state.online = false;
      state.lastError = err && err.message ? err.message : String(err);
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
        toast((data && data.error) ? data.error : ('Request failed (HTTP ' + res.status + ')'), 'error');
        return null;
      }
      return data || {};
    } catch (err) {
      state.online = false;
      renderConnection();
      toast('Network error: ' + (err && err.message ? err.message : String(err)), 'error');
      return null;
    }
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
      toast('Loaded "' + (data.title || path) + '"', 'ok');
    }
    await poll();
  }

  function onSelectLayer(layer) {
    var layers = docLayers();
    if (!isFinite(layer) || layer < 0 || layer >= layers.length) return;
    ui.selectedLayer = layer;
    ui.selectedShotId = null;
    render();
  }

  async function onSelectShot(layer, shotId) {
    var shot = shotById(shotId);
    if (!shot) return;
    ui.selectedLayer = layer;
    ui.selectedShotId = shotId;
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

  function onHighlightChange(on) {
    ui.highlightBorder = !!on;
    try { window.localStorage.setItem(HIGHLIGHT_KEY, ui.highlightBorder ? '1' : '0'); } catch (err) { /* ignore */ }
    renderHighlight();
  }

  function onSlotSelect(n) {
    if (!(n >= 1 && n <= 3)) return;
    ui.transitionSlot = n;
    renderTransitionSlots();
    toast('Transition ' + n + ' is a placeholder in this build.', 'info');
  }

  function onInspectorTab(tab) {
    if (['shot', 'video', 'audio', 'chroma', 'motion', 'misc'].indexOf(tab) === -1) return;
    ui.inspectorTab = tab;
    renderInspector();
  }

  function onBinTab(tab) {
    if (tab !== 'main' && tab !== 'playlist:1' && tab !== 'playlist:2') return;
    ui.shotBinTab = tab;
    renderShotBin();
  }

  function onPrefsPage(page) {
    ui.prefsPage = page || 'general';
    renderPreferences();
  }

  function onFullscreen() {
    try {
      if (document.fullscreenElement) {
        document.exitFullscreen();
      } else if (document.documentElement.requestFullscreen) {
        var p = document.documentElement.requestFullscreen();
        if (p && p.catch) p.catch(function () { toast('Full screen was blocked by the browser.', 'error'); });
      } else {
        toast('Full screen is not supported by this browser.', 'error');
      }
    } catch (err) {
      toast('Full screen is not available.', 'error');
    }
  }

  async function onAddDestination(dest) {
    el.destAddBtn.disabled = true;
    var data = await act('output', { action: 'add-destination', destination: dest });
    el.destAddBtn.disabled = false;
    if (data) {
      ui.selectedDestination = dest;
      el.destInput.value = '';
      toast('Destination added: ' + dest, 'ok');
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
    if (data) toast(data.recordToDisk ? 'Recording started' : 'Recording stopped', data.recordToDisk ? 'ok' : 'info');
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
      runCommand(cmdEl.getAttribute('data-cmd'), cmdEl);
      closeAllMenus();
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

    var speedBtn = ev.target.closest('#speed-selector [data-speed]');
    if (speedBtn) { onSpeed(speedBtn.getAttribute('data-speed')); return; }
  });

  document.addEventListener('keydown', function (ev) {
    if (ev.key === 'Escape') {
      var openMenuEl = el.menubar.querySelector('.menu.is-open');
      if (openMenuEl) {
        closeAllMenus();
        var b = openMenuEl.querySelector('.menu-btn');
        if (b) b.focus();
      }
    }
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
    var dest = el.destInput.value.trim();
    if (!dest) {
      toast('Enter a destination first.', 'error');
      el.destInput.focus();
      return;
    }
    onAddDestination(dest);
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

  var closeButtons = document.querySelectorAll('[data-close-dialog]');
  for (var ci = 0; ci < closeButtons.length; ci++) {
    closeButtons[ci].addEventListener('click', function (ev) {
      closeDialog(ev.currentTarget.closest('dialog'));
    });
  }

  var dialogs = [el.outputDialog, el.prefsDialog, el.aboutDialog];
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

  renderMeters();
  renderConnection();
  renderHighlight();
  renderMonitorLayout();
  renderTransition();
  renderOutputs();
  renderPreferences();
  poll();
  window.setInterval(poll, POLL_MS);
  window.setInterval(updateRecordTimer, 200);
})();
