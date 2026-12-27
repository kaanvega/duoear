'use strict';

(() => {
  if (window.__duoearLipSyncLoaded) return;
  window.__duoearLipSyncLoaded = true;

  const MIN_VIDEO_W = 120;
  const MIN_VIDEO_H = 80;
  const MAX_CANVAS_FALLBACK_W = 1280;
  const MAX_QUEUE_FRAMES = 48;

  let currentDelayMs = 0;
  const trackers = new Map();

  function isEligible(video) {
    if (!video || !video.isConnected) return false;
    if (video.videoWidth < MIN_VIDEO_W || video.videoHeight < MIN_VIDEO_H) return false;
    const rect = video.getBoundingClientRect();
    return rect.width >= MIN_VIDEO_W && rect.height >= MIN_VIDEO_H;
  }

  function isDrmVideo(video) {
    return Boolean(video && video.mediaKeys);
  }

  /**
   * Computes the displayed video rectangle inside the <video> element box,
   * respecting CSS `object-fit` (`contain`, `cover`, `fill`).
   */
  function computeDrawBox(video, cw, ch) {
    const vw = video.videoWidth || cw;
    const vh = video.videoHeight || ch;
    if (!vw || !vh || !cw || !ch) {
      return { sx: 0, sy: 0, sw: vw, sh: vh, dx: 0, dy: 0, dw: cw, dh: ch };
    }
    const fit = getComputedStyle(video).objectFit || 'contain';
    const videoRatio = vw / vh;
    const boxRatio = cw / ch;

    if (fit === 'fill') {
      return { sx: 0, sy: 0, sw: vw, sh: vh, dx: 0, dy: 0, dw: cw, dh: ch };
    }
    if (fit === 'cover') {
      if (videoRatio > boxRatio) {
        const sw = vh * boxRatio;
        return { sx: (vw - sw) / 2, sy: 0, sw, sh: vh, dx: 0, dy: 0, dw: cw, dh: ch };
      }
      const sh = vw / boxRatio;
      return { sx: 0, sy: (vh - sh) / 2, sw: vw, sh, dx: 0, dy: 0, dw: cw, dh: ch };
    }
    // contain (default for HTML5 <video>)
    if (videoRatio > boxRatio) {
      const dh = cw / videoRatio;
      return { sx: 0, sy: 0, sw: vw, sh: vh, dx: 0, dy: (ch - dh) / 2, dw: cw, dh };
    }
    const dw = ch * videoRatio;
    return { sx: 0, sy: 0, sw: vw, sh: vh, dx: (cw - dw) / 2, dy: 0, dw, dh: ch };
  }

  class VideoDelayer {
    constructor(video) {
      this.video = video;
      this.canvas = null;
      this.ctx = null;
      this.queue = [];
      this.pool = [];
      this.mode = 'idle'; // 'idle' | 'vf' | 'canvas' | 'drm'
      this.preferCanvas = typeof VideoFrame !== 'function';
      this.vfcId = null;
      this.rafId = null;
      this.hasDrawn = false;
      this.resizeObs = null;

      this.onPlay = () => this.reconcile();
      this.onPause = () => {
        this.flush();
        this.hideOverlay();
      };
      this.onSeek = () => {
        this.flush();
      };
      this.onEnded = () => {
        this.flush();
        this.hideOverlay();
      };
      this.onLayout = () => this.syncOverlayRect();

      video.addEventListener('play', this.onPlay);
      video.addEventListener('playing', this.onPlay);
      video.addEventListener('loadedmetadata', this.onPlay);
      video.addEventListener('pause', this.onPause);
      video.addEventListener('seeking', this.onSeek);
      video.addEventListener('seeked', this.onSeek);
      video.addEventListener('emptied', this.onEnded);
      video.addEventListener('ended', this.onEnded);
      video.addEventListener('encrypted', this.onPlay);

      this.reconcile();
    }

    ensureOverlay() {
      if (this.canvas && this.canvas.isConnected) return true;
      const parent = this.video.parentElement;
      if (!parent) return false;

      const cs = getComputedStyle(parent);
      if (cs.position === 'static') {
        parent.style.position = 'relative';
      }

      const canvas = document.createElement('canvas');
      canvas.className = 'duoear-lipsync-canvas';
      canvas.setAttribute('aria-hidden', 'true');
      canvas.style.cssText = [
        'position:absolute',
        'pointer-events:none',
        'opacity:0',
        'background:#000',
        'display:block',
        'margin:0',
        'padding:0',
        'border:0',
        'box-sizing:border-box',
      ].join(';');

      // Place right after <video> so site controls and captions that come later
      // in DOM order stay visually on top and clickable.
      this.video.after(canvas);
      this.canvas = canvas;
      this.ctx = canvas.getContext('2d', { alpha: false });

      if (typeof ResizeObserver === 'function') {
        this.resizeObs = new ResizeObserver(this.onLayout);
        this.resizeObs.observe(this.video);
        this.resizeObs.observe(parent);
      }
      this.syncOverlayRect();
      return Boolean(this.ctx);
    }

    syncOverlayRect() {
      if (!this.canvas || !this.canvas.isConnected) return;
      const parent = this.canvas.parentElement;
      if (!parent) return;

      const vr = this.video.getBoundingClientRect();
      const pr = parent.getBoundingClientRect();
      const left = vr.left - pr.left + parent.scrollLeft;
      const top = vr.top - pr.top + parent.scrollTop;
      const w = Math.max(0, Math.round(vr.width));
      const h = Math.max(0, Math.round(vr.height));

      this.canvas.style.left = `${left}px`;
      this.canvas.style.top = `${top}px`;
      this.canvas.style.width = `${w}px`;
      this.canvas.style.height = `${h}px`;

      const vcs = getComputedStyle(this.video);
      this.canvas.style.borderRadius = vcs.borderRadius;
      this.canvas.style.zIndex = vcs.zIndex === 'auto' ? '0' : vcs.zIndex;

      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const targetW = Math.max(1, Math.min(this.video.videoWidth || Math.round(w * dpr), Math.round(w * dpr)));
      const targetH = Math.max(1, Math.min(this.video.videoHeight || Math.round(h * dpr), Math.round(h * dpr)));
      if (this.canvas.width !== targetW || this.canvas.height !== targetH) {
        this.canvas.width = targetW;
        this.canvas.height = targetH;
      }
    }

    hideOverlay() {
      this.hasDrawn = false;
      if (this.canvas) {
        this.canvas.style.opacity = '0';
      }
    }

    removeOverlay() {
      this.hideOverlay();
      if (this.resizeObs) {
        this.resizeObs.disconnect();
        this.resizeObs = null;
      }
      if (this.canvas) {
        this.canvas.remove();
        this.canvas = null;
        this.ctx = null;
      }
    }

    releaseItem(item) {
      if (!item) return;
      if (item.kind === 'vf' && item.frame) {
        try {
          item.frame.close();
        } catch {}
      } else if (item.kind === 'canvas' && item.frame) {
        if (this.pool.length < MAX_QUEUE_FRAMES) {
          this.pool.push(item.frame);
        }
      }
    }

    flush() {
      while (this.queue.length > 0) {
        this.releaseItem(this.queue.shift());
      }
    }

    stopLoops() {
      if (this.vfcId != null && typeof this.video.cancelVideoFrameCallback === 'function') {
        try {
          this.video.cancelVideoFrameCallback(this.vfcId);
        } catch {}
      }
      this.vfcId = null;
      if (this.rafId != null) {
        cancelAnimationFrame(this.rafId);
        this.rafId = null;
      }
    }

    captureFrame(now) {
      if (!this.preferCanvas) {
        try {
          const vf = new VideoFrame(this.video);
          return { kind: 'vf', frame: vf, showAt: now + currentDelayMs };
        } catch (err) {
          if (err && (err.name === 'SecurityError' || err.name === 'InvalidStateError')) {
            // Cross-origin non-CORS video: fall back to offscreen canvas ring buffer.
            this.preferCanvas = true;
          } else {
            return null;
          }
        }
      }

      try {
        const vw = this.video.videoWidth;
        const vh = this.video.videoHeight;
        if (!vw || !vh) return null;
        const scale = vw > MAX_CANVAS_FALLBACK_W ? MAX_CANVAS_FALLBACK_W / vw : 1;
        const sw = Math.max(1, Math.round(vw * scale));
        const sh = Math.max(1, Math.round(vh * scale));
        let slot = this.pool.pop();
        if (!slot) {
          slot = document.createElement('canvas');
        }
        if (slot.width !== sw || slot.height !== sh) {
          slot.width = sw;
          slot.height = sh;
        }
        const sctx = slot.getContext('2d', { alpha: false });
        if (!sctx) return null;
        sctx.drawImage(this.video, 0, 0, sw, sh);
        return { kind: 'canvas', frame: slot, showAt: now + currentDelayMs };
      } catch {
        // Protected / unreadable surface (e.g. DRM)
        this.mode = 'drm';
        this.stopLoops();
        this.flush();
        this.removeOverlay();
        return null;
      }
    }

    scheduleCapture() {
      if (this.vfcId != null || typeof this.video.requestVideoFrameCallback !== 'function') return;
      this.vfcId = this.video.requestVideoFrameCallback(() => {
        this.vfcId = null;
        if (!this.shouldRun()) {
          this.reconcile();
          return;
        }
        const now = performance.now();
        const item = this.captureFrame(now);
        if (item) {
          this.mode = item.kind;
          this.queue.push(item);
          const cap = Math.min(MAX_QUEUE_FRAMES, Math.max(12, Math.ceil((currentDelayMs / 1000) * 65) + 10));
          while (this.queue.length > cap) {
            this.releaseItem(this.queue.shift());
          }
        }
        if (this.shouldRun()) {
          this.scheduleCapture();
        }
      });
    }

    schedulePaint() {
      if (this.rafId != null) return;
      const tick = () => {
        this.rafId = null;
        if (!this.shouldRun()) {
          this.reconcile();
          return;
        }
        const now = performance.now();
        // Drop stale frames that fell behind target presentation time.
        while (this.queue.length > 1 && this.queue[1].showAt <= now) {
          this.releaseItem(this.queue.shift());
        }
        if (this.queue.length > 0 && this.queue[0].showAt <= now) {
          const item = this.queue.shift();
          this.draw(item);
          this.releaseItem(item);
        }
        if (this.shouldRun()) {
          this.rafId = requestAnimationFrame(tick);
        }
      };
      this.rafId = requestAnimationFrame(tick);
    }

    draw(item) {
      if (!this.ctx || !this.canvas) return;
      this.syncOverlayRect();
      const cw = this.canvas.width;
      const ch = this.canvas.height;
      if (!cw || !ch) return;

      const box = computeDrawBox(this.video, cw, ch);
      this.ctx.fillStyle = '#000';
      this.ctx.fillRect(0, 0, cw, ch);
      try {
        if (item.kind === 'vf') {
          this.ctx.drawImage(item.frame, box.sx, box.sy, box.sw, box.sh, box.dx, box.dy, box.dw, box.dh);
        } else {
          // Canvas slot may be downscaled relative to videoWidth/videoHeight.
          const fx = item.frame.width / (this.video.videoWidth || item.frame.width);
          const fy = item.frame.height / (this.video.videoHeight || item.frame.height);
          this.ctx.drawImage(
            item.frame,
            box.sx * fx,
            box.sy * fy,
            box.sw * fx,
            box.sh * fy,
            box.dx,
            box.dy,
            box.dw,
            box.dh
          );
        }
        if (!this.hasDrawn) {
          this.hasDrawn = true;
          this.canvas.style.opacity = '1';
        }
      } catch {
        this.mode = 'drm';
        this.stopLoops();
        this.flush();
        this.removeOverlay();
      }
    }

    shouldRun() {
      if (document.hidden || currentDelayMs <= 0) return false;
      if (this.video.paused || this.video.ended || this.video.readyState < 2) return false;
      if (!isEligible(this.video)) return false;
      if (isDrmVideo(this.video)) return false;
      return true;
    }

    reconcile() {
      if (isDrmVideo(this.video)) {
        this.mode = 'drm';
        this.stopLoops();
        this.flush();
        this.removeOverlay();
        return;
      }
      if (!this.shouldRun()) {
        this.stopLoops();
        this.flush();
        if (currentDelayMs <= 0) {
          this.removeOverlay();
        } else {
          this.hideOverlay();
        }
        if (this.mode !== 'drm') this.mode = 'idle';
        return;
      }
      if (!this.ensureOverlay()) return;
      this.syncOverlayRect();
      this.scheduleCapture();
      this.schedulePaint();
    }

    destroy() {
      this.stopLoops();
      this.flush();
      this.pool.length = 0;
      this.removeOverlay();
      this.video.removeEventListener('play', this.onPlay);
      this.video.removeEventListener('playing', this.onPlay);
      this.video.removeEventListener('loadedmetadata', this.onPlay);
      this.video.removeEventListener('pause', this.onPause);
      this.video.removeEventListener('seeking', this.onSeek);
      this.video.removeEventListener('seeked', this.onSeek);
      this.video.removeEventListener('emptied', this.onEnded);
      this.video.removeEventListener('ended', this.onEnded);
      this.video.removeEventListener('encrypted', this.onPlay);
    }
  }

  function scanVideos() {
    const present = new Set(document.querySelectorAll('video'));
    for (const [video, delayer] of trackers) {
      if (!present.has(video) || !video.isConnected) {
        delayer.destroy();
        trackers.delete(video);
      }
    }
    for (const video of present) {
      if (!trackers.has(video)) {
        trackers.set(video, new VideoDelayer(video));
      } else {
        trackers.get(video).reconcile();
      }
    }
  }

  // The site switch belongs to the page in the address bar, also for a video in a frame.
  function pageHost() {
    const outer = location.ancestorOrigins;
    try {
      return outer && outer.length ? new URL(outer[outer.length - 1]).hostname : location.hostname;
    } catch {
      return location.hostname;
    }
  }

  function applyState(state) {
    const siteOff = Boolean(state && state.prefs && state.prefs.disabledHosts && state.prefs.disabledHosts.includes(pageHost()));
    const nextDelay = siteOff ? 0 : Math.max(0, Math.min(600, Math.round(Number(state && state.delayMs) || 0)));
    const changed = nextDelay !== currentDelayMs;
    currentDelayMs = nextDelay;
    if (changed) {
      for (const delayer of trackers.values()) {
        if (currentDelayMs <= 0) {
          delayer.flush();
        }
        delayer.reconcile();
      }
    }
    scanVideos();
  }

  function tabSummary() {
    let videoCount = 0;
    let activeCount = 0;
    let drmCount = 0;
    let mode = 'idle';
    for (const [video, d] of trackers) {
      if (!video.isConnected) continue;
      if (video.videoWidth >= MIN_VIDEO_W && video.videoHeight >= MIN_VIDEO_H) {
        videoCount++;
      }
      if (d.mode === 'drm') {
        drmCount++;
      } else if (d.hasDrawn && d.shouldRun()) {
        activeCount++;
        mode = d.mode;
      }
    }
    if (activeCount === 0 && drmCount > 0) mode = 'drm';
    return { videoCount, activeCount, drmCount, mode, delayMs: currentDelayMs };
  }

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (!msg || typeof msg.type !== 'string') return;
    if (msg.type === 'duoear:state') {
      applyState(msg.state);
      return;
    }
    if (msg.type === 'duoear:tabStatus') {
      scanVideos();
      sendResponse(tabSummary());
    }
  });

  document.addEventListener('visibilitychange', () => {
    for (const delayer of trackers.values()) {
      delayer.reconcile();
    }
  });
  window.addEventListener('resize', () => {
    for (const delayer of trackers.values()) {
      delayer.syncOverlayRect();
    }
  });
  document.addEventListener('fullscreenchange', () => {
    setTimeout(() => {
      for (const delayer of trackers.values()) {
        delayer.syncOverlayRect();
      }
    }, 60);
  });

  const observer = new MutationObserver(() => {
    scanVideos();
  });
  if (document.documentElement) {
    observer.observe(document.documentElement, { childList: true, subtree: true });
  }

  chrome.runtime.sendMessage({ type: 'duoear:getState', hostname: pageHost() }, (state) => {
    if (!chrome.runtime.lastError && state) {
      applyState(state);
    }
  });
})();
