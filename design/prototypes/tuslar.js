// Key concepts on top of the real UI (same engine link, same display and dial). ?v=a | b | c; anything else leaves the keys as they are.
(() => {
  const V = new URLSearchParams(location.search).get('v'); if (!'abc'.includes(V || '-')) return;
  document.documentElement.dataset.v = V;
  const keys = $('keys'), now = () => performance.now(), el = (h) => { const t = document.createElement('template'); t.innerHTML = h.trim(); return t.content.firstChild; };
  const I_DELAY = '<path d="M6 5.5v13M18 5.5v13M9.5 12h5.5M12.6 9.2l2.8 2.8-2.8 2.8"/>';
  const I_TICK = '<circle cx="12" cy="12" r="2.4" fill="currentColor" stroke="none"/><path d="M7.2 6.8a7.3 7.3 0 0 0 0 10.4M16.8 6.8a7.3 7.3 0 0 1 0 10.4"/>';
  const lockIcon = (on) => `<rect x="6.2" y="10.8" width="11.6" height="8" rx="1.8"/><path d="${on ? 'M9 10.8V8.2a3 3 0 0 1 6 0v2.6' : 'M9 10.8V6.6a3 3 0 0 1 5.8-1'}"/>`;

  // The display shows what was just touched, then goes back to where it was.
  let back = null, timer = 0;
  const show = (m) => { if (ui.mode !== m) { ui.mode = m; ui.modeAt = now(); } };
  function peek(m, ms = 1500) { if (!ui.power) return; if (back === null) back = ui.mode; show(m); clearTimeout(timer); timer = setTimeout(unpeek, ms); }
  function unpeek() { clearTimeout(timer); const f = document.activeElement; if (f && f.classList.contains('fd')) f.blur();   // the arrow keys go back to the dial
    if (back === null) return; show(back); back = null; sync(); }
  for (const n of ['pointerdown', 'wheel']) knob.addEventListener(n, unpeek, { capture: true, passive: true });
  function chan() { if (!ui.power) return; closePrefs(); peek('mod', 1700); MODES.mod.set(ui.stereo ? 0 : 1); sync(); }

  const mode0 = setMode, turn0 = turn, sync0 = sync, nope0 = nope, ring0 = drawRing, lock0 = toggleLock;
  setMode = (m) => { if (m === 'mod') return chan(); if (V === 'c' && m !== 'gec') { closePrefs(); peek(m, 2500); sync(); return fader[m].el.focus({ preventScroll: true }); } unpeek(); mode0(m); };
  turn = (dv, drag) => { unpeek(); turn0(dv, drag); };
  toggleLock = () => { unpeek(); lock0(); };
  nope = () => { nope0(); const l = keys.querySelector('.latch, .lk'); if (l) { l.classList.remove('nope'); void l.offsetWidth; l.classList.add('nope'); } };
  // In C the dial never leaves the delay, whatever the display is showing. In A and B it stays put while the channel is on the display.
  const dialMode = () => (V === 'c' ? 'gec' : back !== null ? back : ui.mode);
  const asDial = (f) => { const m = ui.mode, at = ui.modeAt, d = dialMode(); if (d !== m) { ui.mode = d; } if (V === 'c' || back !== null) ui.modeAt = -1e9; try { return f(); } finally { ui.mode = m; ui.modeAt = at; } };
  drawRing = (t) => asDial(() => ring0(t));
  sync = (anim) => { asDial(() => sync0(anim)); paint(); };
  // --beat: the level of this instant, for whatever is lit.
  let beat = -1; const frame0 = drawHead;
  drawHead = (t) => { const b = ui.power ? env(0) : 0, q = Math.round(b * 20) / 20; if (q !== beat) { beat = q; app.style.setProperty('--beat', q); if (V === 'c') leds(); } return frame0(t); };

  let paint = () => {}, leds = () => {}; const fader = {};
  const arcPath = (a0, a1) => { const p = (a) => { const r = (a - 90) * Math.PI / 180; return `${(27 + 22.6 * Math.cos(r)).toFixed(2)} ${(27 + 22.6 * Math.sin(r)).toFixed(2)}`; }; return `M${p(a0)}A22.6 22.6 0 ${a1 - a0 > 180 ? 1 : 0} 1 ${p(a1)}`; };

  if (V === 'a') {
    const chanBtn = keys.querySelector('[data-m=mod]'), lockBtn = $('lock'); chanBtn.removeAttribute('data-m'); chanBtn.id = 'chan';
    keys.addEventListener('click', (e) => { if (e.target.closest('#chan')) { e.stopPropagation(); chan(); } }, true);
    const cells = [...keys.querySelectorAll('.k')].map((k) => {
      k.querySelector('.well').prepend(el(`<svg class="arc" viewBox="0 0 54 54"><path class="bg" d="${arcPath(-135, 135)}"/><path class="fg"/><path class="fg f2"/></svg>`));
      k.append(el('<span class="val"></span>')); return { k, bg: k.querySelector('.bg'), fg: k.querySelector('.fg'), f2: k.querySelector('.f2'), val: k.querySelector('.val') };
    });
    const set = (i, bg, a, val, b = '') => { const c = cells[i]; c.bg.setAttribute('d', bg); c.fg.setAttribute('d', a); c.f2.setAttribute('d', b); c.val.textContent = val; };
    const FULL = arcPath(0, 180) + arcPath(180, 360), G = arcPath(-135, 135);
    let lk = null;
    paint = () => {
      const d = clamp(ui.d * 0.6, -300, 300), vol = (v) => (v > 0 ? arcPath(-135, -135 + v * 1.35) : '');
      set(0, FULL, d === 0 ? arcPath(-3, 3) : d > 0 ? arcPath(0, d) : arcPath(d, 0), `${ui.d} ms`);
      set(1, G, vol(ui.vl), `%${ui.vl}`); set(2, G, vol(ui.vr), `%${ui.vr}`);
      if (ui.stereo) set(3, '', arcPath(190, 350), 'Stereo', arcPath(10, 170)); else set(3, '', FULL, 'Mono');
      cells[3].fg.style.stroke = ui.stereo ? 'var(--blue)' : ''; cells[3].f2.style.stroke = ui.stereo ? 'var(--orange)' : '';
      set(4, FULL, ui.tick ? FULL : '', ui.tick ? T('Çalıyor', 'Playing') : T('Kapalı', 'Off'));
      set(5, FULL, ui.locked ? FULL : '', ui.locked ? T('Kilitli', 'Locked') : T('Serbest', 'Free'));
      cells[3].k.classList.toggle('act', back !== null);
      if (lk !== ui.locked) { lk = ui.locked; lockBtn.innerHTML = svg(lockIcon(lk)); }
    };
  }

  if (V === 'b') {
    const M = ['gec', 'sol', 'sag'], X = [0, 56, 112];
    keys.innerHTML = `<div class="rail" id="rail"><i class="car"></i>${[I_DELAY, G_L, G_R].map((g, i) => `<button data-i="${i}" style="left:${3 + X[i]}px">${svg(g)}</button>`).join('')}</div>
      <span class="lb" style="left:3px;width:56px"></span><span class="lb" style="left:59px;width:56px"></span><span class="lb" style="left:115px;width:56px"></span>
      <span class="wl" style="left:188px;top:8px;width:48px;height:48px;border-radius:16px"><button class="pc sq" id="chan"><svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.9"><circle class="c1" cy="12" r="4.7"/><circle class="c2" cy="12" r="4.7"/></svg></button></span><span class="lb" style="left:182px;width:60px"></span>
      <span class="wl" style="left:243px;top:7px;width:50px;height:50px;border-radius:50%"><button class="pc or" id="tik2">${svg(I_TICK, 2.1)}</button></span><span class="lb" style="left:243px;width:50px"></span>
      <button class="bk latch" id="lk2"><i></i></button><span class="lb" style="left:293px;width:46px"></span>`;
    const rail = $('rail'), car = rail.querySelector('.car'), lbs = [...keys.querySelectorAll('.lb')], bs = [...rail.querySelectorAll('button')];
    const idx = () => M.indexOf(dialMode()), at = (x) => clamp(Math.round((x - rail.getBoundingClientRect().left - 31) / 56), 0, 2);
    let drag = null;
    rail.addEventListener('pointerdown', (e) => { e.stopPropagation(); if (!ui.power || e.button) return; drag = { x: e.clientX, from: X[idx()], moved: false, on: at(e.clientX) === idx() }; rail.setPointerCapture(e.pointerId); });
    rail.addEventListener('pointermove', (e) => { if (!drag || !drag.on) return; const dx = e.clientX - drag.x; if (Math.abs(dx) > 3) drag.moved = true; if (drag.moved) { rail.classList.add('drag'); car.style.transform = `translateX(${clamp(drag.from + dx, 0, 112)}px)`; const i = at(e.clientX); if (i !== idx()) setMode(M[i]); } });
    rail.addEventListener('pointerup', (e) => { if (!drag) return; const d = drag; drag = null; rail.classList.remove('drag'); closePrefs(); if (!d.moved) setMode(M[at(e.clientX)]); sync(); });
    rail.addEventListener('pointercancel', () => { drag = null; rail.classList.remove('drag'); sync(); });
    bs.forEach((b, i) => b.addEventListener('click', (e) => { if (e.detail === 0) setMode(M[i]); }));   // keyboard only: the pointer is handled by the rail
    $('chan').addEventListener('click', chan); $('tik2').addEventListener('click', () => toggleTick()); $('lk2').addEventListener('click', () => { closePrefs(); toggleLock(); });
    let lk = null;
    paint = () => {
      const i = Math.max(0, idx()); if (!drag || !drag.moved) car.style.transform = `translateX(${X[i]}px)`; car.style.setProperty('--c', ui.locked && i === 0 ? '#6d6d76' : COL[M[i]]);
      bs.forEach((b, j) => { b.classList.toggle('on', j === i); b.setAttribute('aria-label', both(MODES[M[j]].label)); });
      [T('Gecikme', 'Delay'), T('Sol', 'Left'), T('Sağ', 'Right'), ui.stereo ? 'Stereo' : 'Mono', T('Tık', 'Tick'), T('Kilit', 'Lock')].forEach((s, j) => { lbs[j].textContent = s; lbs[j].classList.toggle('on', j === i || (j === 4 && ui.tick) || (j === 5 && ui.locked)); });
      const [c1, c2] = $('chan').querySelectorAll('circle'); c1.style.cx = ui.stereo ? '6.6px' : '9.6px'; c2.style.cx = ui.stereo ? '17.4px' : '14.4px'; $('chan').setAttribute('aria-label', T('Kanal', 'Channel'));
      $('tik2').classList.toggle('on', ui.tick); $('tik2').setAttribute('aria-label', T('Test tıkı', 'Test tick'));
      $('lk2').classList.toggle('on', ui.locked); $('lk2').setAttribute('aria-label', T('Gecikmeyi kilitle', 'Lock the delay')); if (lk !== ui.locked) { lk = ui.locked; $('lk2').firstChild.innerHTML = svg(lockIcon(lk), 2.2, 17); }
    };
  }

  if (V === 'c') {
    const N2 = 21, f = (s) => `<div class="fd ${s}" role="slider" tabindex="0" aria-valuemin="0" aria-valuemax="200"><div class="cp"><span></span><b></b></div><div class="tr2"><div class="leds">${Array.from({ length: N2 }, (_, i) => `<i${i === 10 ? ' class="mid"' : ''}></i>`).join('')}</div><i class="cap2"></i></div></div>`;
    keys.innerHTML = f('L') + f('R') + '<button class="sw2 ch" id="chan" role="switch"><i></i><span class="m">Mono</span><span class="s">Stereo</span></button><button class="sw2 lk" id="lk2" role="switch"><i></i><span></span></button>';
    document.querySelector('.disc').append(el(`<button class="tc" id="tc">${svg(I_TICK, 1.7, 34)}<span></span></button>`));
    for (const [m, s, k] of [['sol', 'L', 'vl'], ['sag', 'R', 'vr']]) {
      const e0 = keys.querySelector('.fd.' + s), o = fader[m] = { el: e0, k, cap: e0.querySelector('.cap2'), dots: [...e0.querySelectorAll('.leds i')], nm: e0.querySelector('span'), num: e0.querySelector('b'), lit: 0 };
      const put = (v) => { peek(m); MODES[m].set(clamp(v, 0, 200)); sync(); };
      let g = null;
      e0.addEventListener('pointerdown', (e) => { e.stopPropagation(); wake(); if (!ui.power || e.button) return; closePrefs(); e0.setPointerCapture(e.pointerId); const x = e.clientX - e0.getBoundingClientRect().left - 16, cx = ui[k] / 200 * 126; g = Math.abs(x - cx) < 18 ? x - cx : 0; move(e); });
      const move = (e) => { if (g === null) return; let v = Math.round((e.clientX - e0.getBoundingClientRect().left - 16 - g) / 126 * 200); if (Math.abs(v - 100) <= 4) v = 100; put(v); };   // a soft stop at 100
      e0.addEventListener('pointermove', move); for (const n of ['pointerup', 'pointercancel']) e0.addEventListener(n, () => { g = null; });
      e0.addEventListener('dblclick', () => ui.power && put(100));
      e0.addEventListener('wheel', (e) => { e.preventDefault(); if (ui.power) put(ui[k] + (e.deltaY < 0 ? 5 : -5)); }, { passive: false });
      e0.addEventListener('keydown', (e) => { const d = { ArrowRight: 5, ArrowUp: 5, ArrowLeft: -5, ArrowDown: -5 }[e.key]; if (!d || !ui.power) return; e.preventDefault(); e.stopPropagation(); put(ui[k] + d); });
    }
    $('chan').addEventListener('click', chan); $('lk2').addEventListener('click', () => { closePrefs(); toggleLock(); }); $('tc').addEventListener('click', () => toggleTick());
    $('tc').addEventListener('wheel', (e) => { e.preventDefault(); turn((e.deltaY || e.deltaX) < 0 ? 1 : -1); }, { passive: false });
    leds = () => { for (const m of ['sol', 'sag']) { const o = fader[m], n = Math.round(ui[o.k] / 10), hot = ui.power && !(ui.tick) ? beat * 1.1 * n : 0; o.dots.forEach((d, i) => { d.classList.toggle('lit', ui.power && i <= n && ui[o.k] > 0); d.classList.toggle('hit', i < hot && i <= n); }); } };
    let lk = null;
    paint = () => {
      for (const [m, tr, en] of [['sol', 'Sol', 'Left'], ['sag', 'Sağ', 'Right']]) { const o = fader[m], v = ui[o.k]; o.cap.style.transform = `translateX(${v / 200 * 126}px)`; o.nm.textContent = T(tr, en); o.num.textContent = `%${v}`; o.el.classList.toggle('hot', ui.mode === m); o.el.setAttribute('aria-valuenow', v); o.el.setAttribute('aria-label', both(MODES[m].label)); }
      $('chan').classList.toggle('on', ui.stereo); $('chan').setAttribute('aria-checked', ui.stereo); $('chan').setAttribute('aria-label', 'Stereo');
      const l = $('lk2'); l.classList.toggle('on', ui.locked); l.setAttribute('aria-checked', ui.locked); l.lastChild.textContent = ui.locked ? T('Kilitli', 'Locked') : T('Gecikmeyi kilitle', 'Lock the delay'); if (lk !== ui.locked) { lk = ui.locked; l.firstChild.innerHTML = svg(lockIcon(lk), 2.1, 18); }
      const t = $('tc'); t.classList.toggle('on', ui.tick); t.style.setProperty('--on', +ui.tick); t.lastChild.textContent = T('Tık', 'Tick'); t.setAttribute('aria-label', T('Test tıkı', 'Test tick'));
      leds();
    };
  }
  window.__tuslar = { peek, unpeek, state: () => ({ mode: ui.mode, back, d: ui.d, vl: ui.vl, vr: ui.vr, st: ui.stereo, tick: ui.tick, lock: ui.locked }) };
  sync();
})();
