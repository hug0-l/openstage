/* OpenStage Web GUI — vanilla JS, no dependencies, same-origin fetches only. */
(function () {
  'use strict';

  var POLL_MS = 1500;
  var SPEED_ORDER = ['slowest', 'slow', 'normal', 'fast', 'fastest'];
  var SPEED_LABELS = { slowest: 'Slowest', slow: 'Slow', normal: 'Normal', fast: 'Fast', fastest: 'Fastest' };
  var DEFAULT_SPEEDS = { slowest: 2000, slow: 1200, normal: 800, fast: 400, fastest: 150 };
  var FALLBACK_LAYERS = ['Title', 'Foreground', 'Normal', 'Background', 'Audio'];

  function $(id) { return document.getElementById(id); }

  var el = {
    conn: $('connection-status'), connLabel: $('connection-label'),
    docPill: $('doc-pill-name'), docChip: $('doc-summary-chip'), docSummary: $('doc-summary'),
    openForm: $('open-form'), openPath: $('open-path'), openBtn: $('open-btn'),
    autoLive: $('auto-live'), speedSelector: $('speed-selector'), speedSub: $('speed-sub'),
    layerList: $('layer-list'), layerGrid: $('layer-grid'),
    transitionStrip: $('transition-strip'), transitionLabel: $('transition-label'),
    transitionMeta: $('transition-meta'), transitionFill: $('transition-fill'),
    broadcastChip: $('broadcast-chip'), destList: $('dest-list'), destForm: $('dest-form'),
    destInput: $('dest-input'), destAddBtn: $('dest-add-btn'), broadcastStop: $('broadcast-stop'),
    recordToggle: $('record-toggle'), recordToggleLabel: $('record-toggle-label'),
    recordTimer: $('record-timer'), recordDetail: $('record-detail'),
    isoToggle: $('iso-toggle'), snapshotBtn: $('snapshot-btn'), snapshotDetail: $('snapshot-detail'),
    latencyChip: $('latency-chip'), latTarget: $('lat-target'), latDelay: $('lat-delay'),
    latLead: $('lat-lead'), latStep: $('lat-step'), latDrift: $('lat-drift'),
    latDriftFill: $('lat-drift-fill'), latencyFoot: $('latency-foot'),
    rawState: $('raw-state'), rawUpdated: $('raw-updated'), toast: $('toast')
  };

  var state = {
    stats: null, latency: null, outputs: null, streaming: null, speedtest: null,
    online: false, everConnected: false, lastError: null
  };
  var speedDurations = Object.assign({}, DEFAULT_SPEEDS);
  var serverClock = { qpcMs: 0, perfAt: 0 };
  var transition = { active: false, layer: null, durationMs: 0, startedPerf: 0, progress: 0, token: 0, raf: 0, resetTimer: 0 };
  var pollInFlight = false;
  var pollQueued = false;
  var toastTimer = 0;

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

  /* ---------- transition animation ---------- */

  function applyTransitionUI() {
    var layer = (transition.active || transition.progress > 0) ? transition.layer : null;
    var cards = el.layerGrid.querySelectorAll('[data-layer-card]');
    for (var i = 0; i < cards.length; i++) {
      var idx = Number(cards[i].getAttribute('data-layer-card'));
      var fill = cards[i].querySelector('[data-progress-fill]');
      var on = idx === layer;
      cards[i].classList.toggle('is-transitioning', on && transition.active);
      cards[i].classList.toggle('is-cut', on && !transition.active && transition.progress >= 1);
      if (fill) fill.style.width = on ? Math.round(transition.progress * 100) + '%' : '0%';
    }
    var pct = Math.round(transition.progress * 100);
    el.transitionFill.style.width = pct + '%';
    var name = transition.layer != null ? (docLayers()[transition.layer] || ('Layer ' + (transition.layer + 1))) : '';
    if (transition.active) {
      el.transitionStrip.dataset.state = 'running';
      el.transitionLabel.textContent = name + ' · transition running';
      el.transitionMeta.textContent = Math.round(transition.durationMs) + ' ms · ' + pct + '%';
    } else if (transition.progress >= 1 && transition.layer != null) {
      el.transitionStrip.dataset.state = 'done';
      el.transitionLabel.textContent = name + ' · cut complete';
      el.transitionMeta.textContent = 'Live on program';
    } else {
      el.transitionStrip.dataset.state = 'idle';
      el.transitionLabel.textContent = 'Transition idle';
      el.transitionMeta.textContent = 'Select a shot to take it live';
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
    transition.durationMs = Math.max(1, durationMs || speedDurations.normal || 800);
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
    if (state.online) {
      cls += ' conn--online';
      label = 'Connected';
    } else if (state.everConnected) {
      cls += ' conn--offline';
      label = 'Offline · retrying';
    } else {
      cls += ' conn--idle';
      label = 'Connecting…';
    }
    el.conn.className = cls;
    el.connLabel.textContent = label;
    el.conn.title = state.online ? 'Local state feed connected' : (state.lastError || 'Waiting for the state feed');
  }

  function renderDocument() {
    var st = state.stats;
    if (!st) {
      el.docPill.textContent = 'OpenStage';
      el.docChip.textContent = '—';
      return;
    }
    var doc = st.document || {};
    var title = doc.title || 'Untitled';
    var shots = doc.shots || 0;
    var assets = doc.assets || 0;
    var extras = doc.otherChildren || 0;
    el.docPill.textContent = title;
    document.title = title + ' — OpenStage';
    el.docChip.textContent = shots + (shots === 1 ? ' shot' : ' shots');
    el.docSummary.textContent = docLayers().length + ' layers · ' + shots + ' shots · ' + assets + ' assets' +
      (extras ? ' · ' + extras + ' preserved block' + (extras === 1 ? '' : 's') : '');
  }

  function renderLayers() {
    var layers = docLayers();
    var html = layers.map(function (name, i) {
      var p = previewId(i);
      var l = liveId(i);
      var hasPreview = p != null;
      var hasLive = l != null;
      return '<div class="layer-row' + (hasLive ? ' has-live' : '') + '">' +
        '<div class="layer-row-main">' +
          '<div class="layer-row-head">' +
            '<span class="layer-num">' + (i + 1) + '</span>' +
            '<span class="layer-name">' + esc(name) + '</span>' +
            (hasLive ? '<span class="onair-dot" title="On air"></span>' : '') +
          '</div>' +
          '<div class="layer-status"><span class="mini-badge mini-live">Live</span><span class="layer-shot' + (hasLive ? '' : ' is-empty') + '">' + esc(hasLive ? shotLabel(l) : '—') + '</span></div>' +
          '<div class="layer-status"><span class="mini-badge mini-upcoming">Preview</span><span class="layer-shot' + (hasPreview ? '' : ' is-empty') + '">' + esc(hasPreview ? shotLabel(p) : '—') + '</span></div>' +
        '</div>' +
        '<button class="btn btn-go" type="button" data-action="go" data-layer="' + i + '"' + (hasPreview ? '' : ' disabled') +
          ' title="' + (hasPreview ? 'Take the previewed shot live' : 'Pick a shot for this layer first') + '">Go</button>' +
      '</div>';
    }).join('');
    setHtml(el.layerList, html);
    if (el.autoLive.checked !== !!(state.stats && state.stats.autoLive)) {
      el.autoLive.checked = !!(state.stats && state.stats.autoLive);
    }
  }

  function tileHtml(kind, empty, badge, badgeDot, label, name, meta) {
    var cls = 'tile tile-' + kind + (empty ? ' is-empty' : '');
    return '<div class="' + cls + '">' +
      '<div class="tile-top"><span class="badge badge-' + badge + '">' + (badgeDot ? '<span class="badge-dot"></span>' : '') + label + '</span><span class="tile-kind">' + (kind === 'live' ? 'Program' : 'Preview') + '</span></div>' +
      '<div class="tile-name">' + esc(name) + '</div>' +
      (meta ? '<div class="tile-meta">' + esc(meta) + '</div>' : '') +
    '</div>';
  }

  function renderGrid() {
    var layers = docLayers();
    var html = layers.map(function (name, i) {
      var p = previewId(i);
      var l = liveId(i);
      var layerShots = shotsOnLayer(i);
      var liveTile = l == null
        ? tileHtml('live', true, 'live', true, 'Live', 'No live shot', '')
        : tileHtml('live', false, 'live', true, 'Live', shotLabel(l), 'Shot #' + l);
      var prevTile = p == null
        ? tileHtml('upcoming', true, 'upcoming', false, 'Upcoming', 'Nothing queued', '')
        : tileHtml('upcoming', false, 'upcoming', false, 'Upcoming', shotLabel(p), 'Shot #' + p);
      var shotsHtml = layerShots.length
        ? layerShots.map(function (s) {
            var cls = 'shot-chip';
            if (s.id === l) cls += ' is-live';
            if (s.id === p) cls += ' is-preview';
            var title = 'Take ' + (s.name || ('Shot ' + s.id)) + ' live on ' + name;
            return '<button class="' + cls + '" type="button" data-action="switch" data-layer="' + i + '" data-shot="' + s.id + '" title="' + esc(title) + '">' +
              '<span class="shot-chip-name">' + esc(s.name || ('Shot ' + s.id)) + '</span>' +
              '<span class="shot-chip-id">#' + s.id + '</span>' +
            '</button>';
          }).join('')
        : '<span class="shot-empty">No shots created for this layer</span>';
      return '<article class="layer-card" data-layer-card="' + i + '">' +
        '<header class="layer-card-head">' +
          '<div class="layer-card-title"><span class="layer-num">' + (i + 1) + '</span><span class="layer-card-name">' + esc(name) + '</span></div>' +
          '<span class="layer-card-count">' + layerShots.length + (layerShots.length === 1 ? ' shot' : ' shots') + '</span>' +
        '</header>' +
        '<div class="tile-pair">' + liveTile + prevTile + '</div>' +
        '<div class="layer-progress" aria-hidden="true"><div class="layer-progress-fill" data-progress-fill="' + i + '"></div></div>' +
        '<div class="shot-list">' + shotsHtml + '</div>' +
      '</article>';
    }).join('');
    setHtml(el.layerGrid, html);
    applyTransitionUI();
  }

  function renderSpeed() {
    var current = (state.stats && state.stats.transitionSpeed) ? state.stats.transitionSpeed : 'normal';
    var html = SPEED_ORDER.map(function (speed) {
      var dur = speedDurations[speed] != null ? speedDurations[speed] : DEFAULT_SPEEDS[speed];
      var active = speed === current;
      return '<button class="speed-step' + (active ? ' is-active' : '') + '" type="button" data-speed="' + speed + '" aria-pressed="' + (active ? 'true' : 'false') + '" title="' + SPEED_LABELS[speed] + ' · ' + dur + ' ms">' +
        '<span class="speed-step-name">' + SPEED_LABELS[speed] + '</span>' +
        '<span class="speed-step-ms">' + dur + ' ms</span>' +
      '</button>';
    }).join('');
    setHtml(el.speedSelector, html);
    var curDur = speedDurations[current] != null ? speedDurations[current] : DEFAULT_SPEEDS[current];
    el.speedSub.textContent = (SPEED_LABELS[current] || current) + ' · ' + curDur + ' ms';
  }

  function renderOutputs() {
    var out = state.outputs;
    if (!out) return;
    var broadcast = !!out.broadcast;
    el.broadcastChip.textContent = broadcast ? 'On air' : 'Off air';
    el.broadcastChip.className = 'chip chip-status ' + (broadcast ? 'chip-live' : 'chip-idle');

    var dests = Array.isArray(out.destinations) ? out.destinations : [];
    var destHtml = dests.length
      ? dests.map(function (dest) {
          var active = broadcast && out.activeDestination === dest;
          return '<div class="dest-row' + (active ? ' is-active' : '') + '">' +
            '<span class="dest-status" aria-hidden="true"></span>' +
            '<span class="dest-name" title="' + esc(dest) + '">' + esc(dest) + '</span>' +
            (active
              ? '<span class="dest-live-tag">Live</span>'
              : '<button class="btn btn-sm" type="button" data-action="broadcast" data-destination="' + esc(dest) + '">Go live</button>') +
          '</div>';
        }).join('')
      : '<p class="empty-note">No destinations yet. Add one below, then start the broadcast.</p>';
    setHtml(el.destList, destHtml);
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
    el.recordTimer.textContent = fmtClock(active ? recordElapsedMs() : 0);
  }

  function renderLatency() {
    var lat = state.latency;
    if (!lat) return;
    var target = Number(lat.targetLatencyMs);
    var delay = Number(lat.audioDelayMs);
    var lead = Number(lat.videoLeadsAudioMs);
    var step = Number(lat.maxStepMs);
    el.latTarget.textContent = fmtMs(target);
    el.latDelay.textContent = fmtMs(delay);
    el.latLead.textContent = fmtMs(lead);
    el.latStep.textContent = fmtMs(step);
    el.latDrift.textContent = fmtMs(lead);
    el.latencyChip.textContent = (isFinite(target) ? Math.round(target * 10) / 10 : '—') + ' ms target';
    var denom = Math.max(Math.abs(target), Math.abs(lead), 1);
    var pct = Math.max(0, Math.min(100, (Math.abs(lead) / denom) * 100));
    el.latDriftFill.style.width = pct + '%';
    el.latDriftFill.classList.toggle('is-negative', isFinite(lead) && lead < 0);
    el.latencyFoot.textContent = 'Target ' + fmtMs(target) + ' · audio delay ' + fmtMs(delay) +
      ' · drift ' + fmtMs(lead) + ' · max step ' + fmtMs(step) + ' per observation';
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
    renderDocument();
    renderLayers();
    renderSpeed();
    renderGrid();
    renderOutputs();
    renderLatency();
    renderRaw();
  }

  /* ---------- network ---------- */

  async function getJson(path) {
    var res = await fetch(path, { cache: 'no-store', headers: { 'Accept': 'application/json' } });
    if (!res.ok) throw new Error(path + ' → HTTP ' + res.status);
    return res.json();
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
      render();
      updateRecordTimer();
    } catch (err) {
      state.online = false;
      state.lastError = err && err.message ? err.message : String(err);
      renderConnection();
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

  async function doSwitch(layer, shot) {
    var speed = (state.stats && state.stats.transitionSpeed) ? state.stats.transitionSpeed : 'normal';
    var durationMs = speedDurations[speed] || speedDurations.normal || 800;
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
    var layerName = data.layer || ('Layer ' + (layer + 1));
    toast(layerName + ' → live: ' + shotLabel(data.live != null ? data.live : shot), 'ok');
    await poll();
  }

  /* ---------- events ---------- */

  el.openForm.addEventListener('submit', async function (ev) {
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
      resetTransition();
      toast('Loaded "' + (data.title || path) + '"', 'ok');
    }
    await poll();
  });

  el.autoLive.addEventListener('change', async function () {
    var on = el.autoLive.checked;
    var data = await act('auto-live', { on: on });
    if (data) toast('AutoLive ' + (data.on ? 'enabled' : 'disabled'), 'info');
    await poll();
  });

  el.speedSelector.addEventListener('click', async function (ev) {
    var btn = ev.target.closest('[data-speed]');
    if (!btn) return;
    var speed = btn.getAttribute('data-speed');
    var data = await act('transition-speed', { speed: speed });
    if (data) toast('Transition speed: ' + (SPEED_LABELS[speed] || speed) + ' (' + data.durationMs + ' ms)', 'info');
    await poll();
  });

  el.layerList.addEventListener('click', async function (ev) {
    var btn = ev.target.closest('[data-action="go"]');
    if (!btn || btn.disabled) return;
    var layer = Number(btn.getAttribute('data-layer'));
    var shot = previewId(layer);
    if (shot == null) {
      toast('Pick a shot for this layer first.', 'error');
      return;
    }
    await doSwitch(layer, shot);
  });

  el.layerGrid.addEventListener('click', async function (ev) {
    var btn = ev.target.closest('[data-action="switch"]');
    if (!btn) return;
    var layer = Number(btn.getAttribute('data-layer'));
    var shot = Number(btn.getAttribute('data-shot'));
    if (!isFinite(layer) || !isFinite(shot)) return;
    await doSwitch(layer, shot);
  });

  el.destForm.addEventListener('submit', async function (ev) {
    ev.preventDefault();
    var dest = el.destInput.value.trim();
    if (!dest) {
      toast('Enter a destination first.', 'error');
      el.destInput.focus();
      return;
    }
    el.destAddBtn.disabled = true;
    var data = await act('output', { action: 'add-destination', destination: dest });
    el.destAddBtn.disabled = false;
    if (data) {
      el.destInput.value = '';
      toast('Destination added: ' + dest, 'ok');
    }
    await poll();
  });

  el.destList.addEventListener('click', async function (ev) {
    var btn = ev.target.closest('[data-action="broadcast"]');
    if (!btn) return;
    var dest = btn.getAttribute('data-destination');
    btn.disabled = true;
    var data = await act('output', { action: 'start-broadcast', destination: dest });
    if (data) toast('Broadcasting to ' + dest, 'ok');
    await poll();
  });

  el.broadcastStop.addEventListener('click', async function () {
    if (el.broadcastStop.disabled) return;
    var data = await act('output', { action: 'stop-broadcast' });
    if (data) toast('Broadcast stopped', 'info');
    await poll();
  });

  el.recordToggle.addEventListener('click', async function () {
    var payload = { action: 'toggle-record' };
    var now = serverNowMs();
    if (now !== null) payload.time_ms = now;
    var data = await act('output', payload);
    if (data) toast(data.recordToDisk ? 'Recording started' : 'Recording stopped', data.recordToDisk ? 'ok' : 'info');
    await poll();
    updateRecordTimer();
  });

  el.isoToggle.addEventListener('click', async function () {
    var data = await act('output', { action: 'iso-toggle' });
    if (data) toast('ISO record ' + (data.isoRecord ? 'enabled' : 'disabled'), 'info');
    await poll();
  });

  el.snapshotBtn.addEventListener('click', async function () {
    var data = await act('output', { action: 'snapshot' });
    if (data) toast('Snapshot saved: ' + (data.snapshot || ''), 'ok');
    await poll();
  });

  document.addEventListener('visibilitychange', function () {
    if (!document.hidden) poll();
  });

  /* ---------- boot ---------- */

  renderConnection();
  renderSpeed();
  poll();
  window.setInterval(poll, POLL_MS);
  window.setInterval(updateRecordTimer, 200);
})();
