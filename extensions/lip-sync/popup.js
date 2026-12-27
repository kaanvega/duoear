'use strict';

const TR = (navigator.language || '').toLowerCase().startsWith('tr');
const T = (tr, en) => (TR ? tr : en);
const $ = (id) => document.getElementById(id);

let activeTabId = null;
let activeHost = '';
let currentState = null;
let tabInfo = null;

function setStaticText() {
  $('trimLabel').textContent = T('İnce ayar', 'Fine trim');
  $('manualTitle').textContent = T('Elle gecikme', 'Manual delay');
  $('manualSub').textContent = T('DuoEar olmadan da çalışır', 'Works even without DuoEar');
  $('manualValLabel').textContent = T('Video gecikmesi', 'Video delay');
  $('siteTitle').textContent = T('Bu sitede etkin', 'Active on this site');
  $('btnRetry').textContent = T('Yenile', 'Refresh');
}

function setSwitch(el, on) {
  el.classList.toggle('on', Boolean(on));
  el.setAttribute('aria-checked', String(Boolean(on)));
}

function render() {
  if (!currentState) return;
  const { prefs, bridge, delayMs } = currentState;
  const siteDisabled = activeHost && prefs.disabledHosts.includes(activeHost);

  setSwitch($('swEnabled'), prefs.enabled);
  setSwitch($('swManual'), prefs.manualMode);

  $('trimBlock').hidden = prefs.manualMode;
  $('manualBlock').hidden = !prefs.manualMode;

  $('trimRange').value = String(prefs.trimMs);
  $('trimVal').textContent = `${prefs.trimMs > 0 ? '+' : ''}${prefs.trimMs} ms`;
  $('manualRange').value = String(prefs.manualMs);
  $('manualVal').textContent = `${prefs.manualMs} ms`;

  if (activeHost) {
    $('siteRow').hidden = false;
    $('siteHost').textContent = activeHost;
    setSwitch($('swSite'), !siteDisabled);
  } else {
    $('siteRow').hidden = true;
  }

  $('delayNum').textContent = String(delayMs);
  $('bigBox').classList.toggle('dim', delayMs <= 0);

  const label = $('oledLabel');
  label.className = 'label';
  if (!prefs.enabled) {
    label.classList.add('off');
    label.textContent = T('KAPALI', 'OFF');
  } else if (siteDisabled) {
    label.classList.add('off');
    label.textContent = T('BU SİTEDE KAPALI', 'PAUSED ON SITE');
  } else if (prefs.manualMode) {
    label.textContent = T('ELLE SENKRON', 'MANUAL SYNC');
  } else if (bridge.connected && bridge.synced) {
    label.textContent = bridge.le_active ? T('LE AUDIO SENKRON', 'LE AUDIO SYNC') : T('DUOEAR SENKRON', 'DUOEAR SYNC');
  } else if (bridge.connected) {
    label.classList.add('off');
    label.textContent = T('BEKLEMEDE (0 MS)', 'IDLE (0 MS)');
  } else {
    label.classList.add('warn');
    label.textContent = T('DUOEAR BAĞLI DEĞİL', 'DUOEAR NOT CONNECTED');
  }

  const pill = $('connPill');
  pill.className = 'pill';
  if (bridge.connected) {
    pill.classList.add('ok');
    $('connText').textContent = bridge.profile
      ? `DuoEar · ${bridge.profile}`
      : 'DuoEar';
  } else {
    pill.classList.add('warn');
    $('connText').textContent = T('Bağlantı yok', 'Offline');
  }

  const meta = $('tabMeta');
  meta.className = 'meta';
  if (tabInfo && tabInfo.mode === 'drm') {
    meta.classList.add('warn');
    meta.textContent = T(
      'DRM korumalı video: tarayıcı kare geciktirmeyi engelliyor.',
      'DRM-protected video: browser blocks frame delay.'
    );
  } else if (tabInfo && tabInfo.activeCount > 0) {
    const engine = tabInfo.mode === 'vf' ? 'GPU' : 'Canvas';
    meta.textContent = T(
      `${tabInfo.activeCount} video senkronlu (${engine})`,
      `${tabInfo.activeCount} video synced (${engine})`
    );
  } else if (!prefs.manualMode && bridge.connected && !bridge.synced) {
    meta.textContent = bridge.enabled
      ? T('Tek kulak çalıyor — video geciktirilmiyor.', 'One ear playing — no video delay applied.')
      : T('DuoEar kapalı — video geciktirilmiyor.', 'DuoEar is off — no video delay applied.');
  } else if (tabInfo && tabInfo.videoCount > 0) {
    meta.textContent = T(
      'Video bulundu; oynatılınca senkron devreye girer.',
      'Video found; sync engages when playing.'
    );
  } else {
    meta.textContent = T('Bu sekmede oynayan video yok.', 'No playing video in this tab.');
  }

  $('bridgeInfo').textContent = bridge.connected
    ? T(
        `Ofset ${bridge.offset_ms} ms + tampon ${bridge.cushion_ms} ms`,
        `Offset ${bridge.offset_ms} ms + cushion ${bridge.cushion_ms} ms`
      )
    : '127.0.0.1:41920';
}

function sendPrefs(patch) {
  chrome.runtime.sendMessage({ type: 'duoear:setPrefs', patch, hostname: activeHost }, (state) => {
    if (!chrome.runtime.lastError && state) {
      currentState = state;
      render();
      refreshTabInfo();
    }
  });
}

function refreshTabInfo() {
  if (!activeTabId) return;
  chrome.tabs.sendMessage(activeTabId, { type: 'duoear:tabStatus' }, (info) => {
    if (!chrome.runtime.lastError && info) {
      tabInfo = info;
      render();
    }
  });
}

async function init() {
  setStaticText();
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab) {
      activeTabId = tab.id;
      if (tab.url && (tab.url.startsWith('http://') || tab.url.startsWith('https://'))) {
        activeHost = new URL(tab.url).hostname;
      }
    }
  } catch {}

  chrome.runtime.sendMessage({ type: 'duoear:getState', hostname: activeHost }, (state) => {
    if (!chrome.runtime.lastError && state) {
      currentState = state;
      render();
      refreshTabInfo();
    }
  });
}

$('swEnabled').addEventListener('click', () => {
  if (!currentState) return;
  sendPrefs({ enabled: !currentState.prefs.enabled });
});

$('swManual').addEventListener('click', () => {
  if (!currentState) return;
  sendPrefs({ manualMode: !currentState.prefs.manualMode });
});

$('trimRange').addEventListener('input', (e) => {
  const v = Number(e.target.value) || 0;
  $('trimVal').textContent = `${v > 0 ? '+' : ''}${v} ms`;
  sendPrefs({ trimMs: v });
});

$('trimReset').addEventListener('click', () => {
  sendPrefs({ trimMs: 0 });
});

$('manualRange').addEventListener('input', (e) => {
  const v = Number(e.target.value) || 0;
  $('manualVal').textContent = `${v} ms`;
  sendPrefs({ manualMs: v });
});

$('swSite').addEventListener('click', () => {
  if (!currentState || !activeHost) return;
  const list = new Set(currentState.prefs.disabledHosts || []);
  if (list.has(activeHost)) list.delete(activeHost);
  else list.add(activeHost);
  sendPrefs({ disabledHosts: [...list] });
});

$('btnRetry').addEventListener('click', () => {
  chrome.runtime.sendMessage({ type: 'duoear:reconnect' }, () => {
    setTimeout(init, 250);
  });
});

init();
