'use strict';

const BRIDGE_BASE = 'http://127.0.0.1:41920';
const POLL_TIMEOUT_SECS = 20;
const RETRY_MIN_MS = 1800;
const RETRY_MAX_MS = 5000;
const ALARM_NAME = 'duoear-keepalive';

const DEFAULT_PREFS = {
  enabled: true,
  trimMs: 0,
  manualMode: false,
  manualMs: 185,
  disabledHosts: [],
};

let prefs = { ...DEFAULT_PREFS };
let bridge = {
  connected: false,
  seq: 0,
  enabled: false,
  synced: false,
  offset_ms: 0,
  cushion_ms: 0,
  video_delay_ms: 0,
  le_active: false,
  profile: null,
};

let polling = false;
let pollAbort = null;
let retryMs = RETRY_MIN_MS;
let retryTimer = null;

function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, Math.round(Number(v) || 0)));
}

function computeDelayMs(hostname) {
  if (!prefs.enabled) return 0;
  if (hostname && Array.isArray(prefs.disabledHosts) && prefs.disabledHosts.includes(hostname)) {
    return 0;
  }
  if (prefs.manualMode) {
    return clamp(prefs.manualMs, 0, 600);
  }
  if (!bridge.connected || !bridge.synced) return 0;
  return clamp(bridge.video_delay_ms + prefs.trimMs, 0, 600);
}

function payloadFor(hostname) {
  return {
    prefs,
    bridge,
    delayMs: computeDelayMs(hostname),
  };
}

function updateBadge() {
  const ms = computeDelayMs(null);
  if (!prefs.enabled) {
    chrome.action.setBadgeText({ text: '' });
    return;
  }
  if (ms > 0) {
    chrome.action.setBadgeBackgroundColor({ color: '#3bd16f' });
    chrome.action.setBadgeTextColor?.({ color: '#09090b' });
    chrome.action.setBadgeText({ text: String(ms) });
  } else if (!prefs.manualMode && !bridge.connected) {
    chrome.action.setBadgeBackgroundColor({ color: '#74747d' });
    chrome.action.setBadgeTextColor?.({ color: '#f1f1f4' });
    chrome.action.setBadgeText({ text: 'OFF' });
  } else {
    chrome.action.setBadgeText({ text: '' });
  }
}

async function broadcastToTabs() {
  updateBadge();
  let tabs = [];
  try {
    tabs = await chrome.tabs.query({});
  } catch {
    return;
  }
  // Without the "tabs" permission a tab's address is not visible here, so every
  // tab gets the state and its content script applies the per-site switch.
  for (const tab of tabs) {
    if (tab.id == null) continue;
    chrome.tabs.sendMessage(tab.id, { type: 'duoear:state', state: payloadFor(null) }).catch(() => {});
  }
}

async function loadPrefs() {
  try {
    const stored = await chrome.storage.local.get(DEFAULT_PREFS);
    prefs = {
      enabled: Boolean(stored.enabled),
      trimMs: clamp(stored.trimMs, -150, 150),
      manualMode: Boolean(stored.manualMode),
      manualMs: clamp(stored.manualMs, 0, 600),
      disabledHosts: Array.isArray(stored.disabledHosts) ? stored.disabledHosts.filter((x) => typeof x === 'string') : [],
    };
  } catch {
    prefs = { ...DEFAULT_PREFS };
  }
}

async function savePrefs(patch) {
  prefs = {
    enabled: patch.enabled !== undefined ? Boolean(patch.enabled) : prefs.enabled,
    trimMs: patch.trimMs !== undefined ? clamp(patch.trimMs, -150, 150) : prefs.trimMs,
    manualMode: patch.manualMode !== undefined ? Boolean(patch.manualMode) : prefs.manualMode,
    manualMs: patch.manualMs !== undefined ? clamp(patch.manualMs, 0, 600) : prefs.manualMs,
    disabledHosts: Array.isArray(patch.disabledHosts)
      ? patch.disabledHosts.filter((x) => typeof x === 'string')
      : prefs.disabledHosts,
  };
  await chrome.storage.local.set(prefs);
  await broadcastToTabs();
}

function scheduleRetry() {
  if (retryTimer) clearTimeout(retryTimer);
  retryTimer = setTimeout(() => {
    retryTimer = null;
    ensurePolling();
  }, retryMs);
  retryMs = Math.min(RETRY_MAX_MS, Math.round(retryMs * 1.4));
}

async function pollLoop() {
  if (polling) return;
  polling = true;
  try {
    while (true) {
      const qs = bridge.connected && bridge.seq > 0
        ? `?since=${bridge.seq}&timeout=${POLL_TIMEOUT_SECS}`
        : '';
      pollAbort = new AbortController();
      const timeoutGuard = setTimeout(() => pollAbort?.abort(), (POLL_TIMEOUT_SECS + 5) * 1000);
      let resp;
      try {
        resp = await fetch(`${BRIDGE_BASE}/status${qs}`, {
          cache: 'no-store',
          signal: pollAbort.signal,
        });
      } finally {
        clearTimeout(timeoutGuard);
        pollAbort = null;
      }
      if (!resp.ok) {
        throw new Error(`HTTP ${resp.status}`);
      }
      const data = await resp.json();
      // An extension call at least every 30 s keeps the service worker alive; a pending fetch does not.
      chrome.runtime.getPlatformInfo().catch(() => {});
      retryMs = RETRY_MIN_MS;
      const changed =
        !bridge.connected ||
        bridge.seq !== data.seq ||
        bridge.video_delay_ms !== data.video_delay_ms ||
        bridge.synced !== data.synced ||
        bridge.enabled !== data.enabled ||
        bridge.profile !== data.profile;
      bridge = {
        connected: true,
        seq: Number(data.seq) || 0,
        enabled: Boolean(data.enabled),
        synced: Boolean(data.synced),
        offset_ms: Number(data.offset_ms) || 0,
        cushion_ms: Number(data.cushion_ms) || 0,
        video_delay_ms: Number(data.video_delay_ms) || 0,
        le_active: Boolean(data.le_active),
        profile: typeof data.profile === 'string' ? data.profile : null,
      };
      if (changed) {
        await broadcastToTabs();
      }
    }
  } catch {
    if (bridge.connected) {
      bridge = {
        ...bridge,
        connected: false,
        synced: false,
        video_delay_ms: 0,
        seq: 0,
      };
      await broadcastToTabs();
    }
    scheduleRetry();
  } finally {
    polling = false;
  }
}

function ensurePolling() {
  if (!polling) {
    pollLoop();
  }
}

chrome.alarms.create(ALARM_NAME, { periodInMinutes: 1 });
chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === ALARM_NAME) {
    ensurePolling();
  }
});

chrome.runtime.onInstalled.addListener(async () => {
  await loadPrefs();
  updateBadge();
  ensurePolling();
});

chrome.runtime.onStartup.addListener(async () => {
  await loadPrefs();
  updateBadge();
  ensurePolling();
});

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!msg || typeof msg.type !== 'string') return;

  if (msg.type === 'duoear:getState') {
    let host = msg.hostname || '';
    if (!host && sender.tab && sender.tab.url) {
      try {
        host = new URL(sender.tab.url).hostname;
      } catch {
        host = '';
      }
    }
    loadPrefs().then(() => {
      ensurePolling();
      sendResponse(payloadFor(host));
    });
    return true;
  }

  if (msg.type === 'duoear:setPrefs') {
    savePrefs(msg.patch || {}).then(() => {
      sendResponse(payloadFor(msg.hostname || ''));
    });
    return true;
  }

  if (msg.type === 'duoear:reconnect') {
    if (retryTimer) {
      clearTimeout(retryTimer);
      retryTimer = null;
    }
    retryMs = RETRY_MIN_MS;
    if (pollAbort) {
      pollAbort.abort();
    } else {
      ensurePolling();
    }
    sendResponse({ ok: true });
    return false;
  }
});

loadPrefs().then(() => {
  updateBadge();
  ensurePolling();
});
