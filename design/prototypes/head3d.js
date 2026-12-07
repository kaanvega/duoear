/* head3d.js: a dummy head (the kind used for binaural recording) as a small low-poly solid, drawn with Canvas 2D.

   const head = Head3D.create(container[, { style: 'solid' | 'line' }]);
   head.set({ active, left, right });   active: 'L' | 'R' | null; left / right: { kind: 'aid' | 'bud' | null, off: boolean }
   head.intro();                        shows the face, then turns round to the back view
   head.onPick = (ear) => {};           click on an ear
   head.onFrame = (ears) => {};         after each frame: { L: { x, y, front }, R: { x, y, front } } in CSS px
   head.renderNow(); head.jump(); head.destroy(); head.ok

   The head is seen from behind and a little from above, so its left ear is on the left of the picture.
   Head space: x = the head's right, y = up, z = the back of the head (the face looks toward -z). */
(() => {
'use strict';
const TAU = Math.PI * 2, clamp = (v, a, b) => Math.max(a, Math.min(b, v));
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const norm = (a) => { const l = Math.hypot(a[0], a[1], a[2]) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
const mid = (ps) => { const c = [0, 0, 0]; for (const p of ps) { c[0] += p[0]; c[1] += p[1]; c[2] += p[2]; } return [c[0] / ps.length, c[1] / ps.length, c[2] / ps.length]; };
// Newell normal of a polygon
function normal(ps) {
  const n = [0, 0, 0];
  for (let i = 0; i < ps.length; i++) { const a = ps[i], b = ps[(i + 1) % ps.length]; n[0] += (a[1] - b[1]) * (a[2] + b[2]); n[1] += (a[2] - b[2]) * (a[0] + b[0]); n[2] += (a[0] - b[0]) * (a[1] + b[1]); }
  return norm(n);
}
// A facet whose normal points away from `centre`.
function facet(ps, centre, extra) {
  let n = normal(ps);
  if (dot(n, sub(mid(ps), centre)) < 0) { ps = ps.slice().reverse(); n = [-n[0], -n[1], -n[2]]; }
  return Object.assign({ ps, n }, extra);
}

// ---------------------------------------------------------------- the shell
// One row per level: y, front z, half width of the face plane, half width of the side planes, z where the side plane
// starts and ends, z of the back. The plan is a flat face, a cheek chamfer, a flat side and a rounded back.
const LEVELS = [
  [-1.12, -0.56, 0.20, 0.38, -0.28, 0.14, 0.44],
  [-0.94, -0.80, 0.31, 0.53, -0.40, 0.22, 0.64],
  [-0.30, -0.92, 0.40, 0.79, -0.46, 0.34, 0.95],
  [ 0.30, -0.92, 0.42, 0.79, -0.46, 0.38, 1.00],
  [ 0.78, -0.82, 0.40, 0.72, -0.40, 0.34, 0.90],
  [ 1.04, -0.56, 0.30, 0.52, -0.26, 0.26, 0.64],
  [ 1.17, -0.24, 0.14, 0.25, -0.10, 0.12, 0.30],
];
const RN = 12;                                     // points per ring: front centre first, then round by the head's right
const RINGS = LEVELS.map(([y, zf, fw, sw, zc, zs, zk]) => {
  const h = [[0, zf], [fw, zf], [sw, zc], [sw, zs], [0.82 * sw, zs + 0.6 * (zk - zs)], [0.45 * sw, zs + 0.92 * (zk - zs)], [0, zk]];
  const r = h.map(([x, z]) => [x, y, z]);
  for (let i = 5; i >= 1; i--) r.push([-h[i][0], y, h[i][1]]);
  return r;
});
const SHELL = [];
for (let i = 0; i + 1 < RINGS.length; i++) for (let j = 0; j < RN; j++) {
  const k = (j + 1) % RN, ps = [RINGS[i][j], RINGS[i][k], RINGS[i + 1][k], RINGS[i + 1][j]];
  SHELL.push(facet(ps, [0, mid(ps)[1] * 0.5, 0.04], { band: i, col: j }));
}
SHELL.push(facet(RINGS[RINGS.length - 1], [0, 0, 0], {}), facet(RINGS[0], [0, 0, 0], {}));
// The seam down the middle: over the crown and down the back.
const SEAM = [RINGS[4][0], RINGS[5][0], RINGS[6][0], RINGS[6][6], RINGS[5][6], RINGS[4][6], RINGS[3][6], RINGS[2][6], RINGS[1][6], RINGS[0][6]];

// ---------------------------------------------------------------- the face: brow ledge, block nose, recessed eye planes
const FZ = -0.92;                                  // the face plane between the nose base and the brow
const box = (x0, x1, y0, y1, z0, z1) => {
  const p = (x, y, z) => [x, y, z], c = [(x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2];
  return [
    [p(x0, y0, z0), p(x1, y0, z0), p(x1, y1, z0), p(x0, y1, z0)], [p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)],
    [p(x0, y0, z0), p(x1, y0, z0), p(x1, y0, z1), p(x0, y0, z1)], [p(x0, y0, z0), p(x0, y1, z0), p(x0, y1, z1), p(x0, y0, z1)],
    [p(x1, y0, z0), p(x1, y1, z0), p(x1, y1, z1), p(x1, y0, z1)],
  ].map((ps) => facet(ps, c, {}));
};
const NOSE = (() => {
  const t = 0.085, b = 0.12, yt = 0.25, yb = -0.31, tip = -1.215, c = [0, -0.1, -0.98];
  const T1 = [-t, yt, FZ - 0.07], T2 = [t, yt, FZ - 0.07], B1 = [-b, yb, tip], B2 = [b, yb, tip], M1 = [-b, yb, FZ], M2 = [b, yb, FZ], U1 = [-t, yt, FZ], U2 = [t, yt, FZ];
  return [[T1, T2, B2, B1], [B1, B2, M2, M1], [T1, B1, M1, U1], [T2, U2, M2, B2]].map((ps) => facet(ps, c, {}));
})();
const RELIEF = box(-0.42, 0.42, 0.25, 0.35, FZ - 0.07, FZ).concat(NOSE);
const EYES = [1, -1].map((s) => [[s * 0.115, 0.25, FZ - 0.002], [s * 0.405, 0.25, FZ - 0.002], [s * 0.395, -0.12, FZ - 0.002], [s * 0.125, -0.12, FZ - 0.002]]);

// ---------------------------------------------------------------- the ears
const EAR = { x: 0.792, y: -0.03, z: -0.02, flare: 0.25, uF: -0.15, lift: 0.028, thick: 0.05, size: 1.2, disc: 0.365 };
// Outline of a left ear seen from its outer side: u runs toward the back of the head, v up.
const EAR_OUT = [[-0.10, 0.20], [-0.045, 0.265], [0.04, 0.285], [0.12, 0.25], [0.168, 0.165], [0.178, 0.05], [0.15, -0.06], [0.10, -0.15], [0.05, -0.235], [-0.01, -0.28], [-0.075, -0.265], [-0.105, -0.20], [-0.09, -0.105], [-0.125, -0.035], [-0.092, 0.05], [-0.125, 0.125]];
const EAR_HELIX = [[-0.07, 0.165], [-0.025, 0.212], [0.04, 0.228], [0.098, 0.2], [0.128, 0.135], [0.136, 0.05], [0.115, -0.04], [0.075, -0.115]];
const EAR_BOWL = Array.from({ length: 12 }, (_, i) => { const a = i / 12 * TAU; return [-0.012 + Math.cos(a) * 0.052 - Math.sin(a) * 0.012, -0.005 + Math.sin(a) * 0.088]; });
const AID_BODY = (() => {                          // a slim bar hugging the back of the ear, top to mid height
  const a = [0.075, 0.305], b = [0.215, 0.03], r = 0.043, d = norm([b[0] - a[0], b[1] - a[1], 0]), nx = -d[1], ny = d[0], out = [];
  for (let i = 0; i <= 6; i++) { const t = Math.PI * i / 6, c = Math.cos(t), s = Math.sin(t); out.push([a[0] + (nx * c - d[0] * s) * r, a[1] + (ny * c - d[1] * s) * r]); }
  for (let i = 0; i <= 6; i++) { const t = Math.PI * i / 6, c = Math.cos(t), s = Math.sin(t); out.push([b[0] - (nx * c - d[0] * s) * r, b[1] - (ny * c - d[1] * s) * r]); }
  return out;
})();
const AID_TUBE = [[0.07, 0.325], [0.0, 0.325], [-0.06, 0.285], [-0.085, 0.2], [-0.06, 0.1], [-0.02, 0.03]];
const BUD_HEAD = Array.from({ length: 14 }, (_, i) => { const a = i / 14 * TAU; return [-0.012 + Math.cos(a) * 0.066, 0.0 + Math.sin(a) * 0.066]; });
const BUD_STEM = [[-0.035, -0.03], [0.012, -0.045], [-0.022, -0.255], [-0.066, -0.245]];
// Ear-local (u, v, w) to head space; w is the distance off the flared ear plane, `flat` keeps to the side plane.
function earPt(s, u, v, w, flat) {
  u *= EAR.size; v *= EAR.size;
  if (flat) return [s * (EAR.x + w), EAR.y + v, EAR.z + u];
  const du = u - EAR.uF * EAR.size, ca = Math.cos(EAR.flare), sa = Math.sin(EAR.flare);
  return [s * (EAR.x + EAR.lift + du * sa + w * ca), EAR.y + v, EAR.z + EAR.uF * EAR.size + du * ca - w * sa];
}
function buildEar(s) {
  const front = EAR_OUT.map(([u, v]) => earPt(s, u, v, EAR.thick)), back = EAR_OUT.map(([u, v]) => earPt(s, u, v, 0));
  const c = mid(front.concat(back)), faces = [facet(front, c, { front: true }), facet(back, c, {})];
  for (let i = 0; i < front.length; i++) { const k = (i + 1) % front.length; faces.push(facet([front[i], front[k], back[k], back[i]], c, { rim: true })); }
  const map = (pts, w) => pts.map(([u, v]) => earPt(s, u, v, w));
  return {
    s, faces, centre: earPt(s, 0.02, 0, EAR.thick), side: [s, 0, 0],
    out: [s * Math.cos(EAR.flare), 0, -Math.sin(EAR.flare)],
    disc: Array.from({ length: 24 }, (_, i) => { const a = i / 24 * TAU; return earPt(s, 0.02 + Math.cos(a) * EAR.disc, Math.sin(a) * EAR.disc, 0.012, true); }),
    helix: map(EAR_HELIX, EAR.thick + 0.004), bowl: map(EAR_BOWL, EAR.thick + 0.004),
    aid: map(AID_BODY, -0.03), tube: map(AID_TUBE, EAR.thick + 0.012),
    bud: map(BUD_HEAD, EAR.thick + 0.035), stem: map(BUD_STEM, EAR.thick + 0.03),
    cable: [[-0.045, -0.25, 0.08], [-0.03, -0.42, 0.1], [0.0, -0.75, 0.15], [0.02, -1.15, 0.17], [0.02, -1.6, 0.15]].map(([u, v, w]) => earPt(s, u, v, w)),
  };
}
const EARS = { L: buildEar(-1), R: buildEar(1) };

// ---------------------------------------------------------------- looks
const INK = '236,236,240', EAR_RGB = { L: [45, 140, 255], R: [255, 122, 42] }, AMBER = [255, 176, 32];
const STYLES = {
  solid: { lo: [30, 30, 34], hi: [224, 224, 230], steps: 6, sil: null, crease: 'rgba(0,0,0,.22)', seam: 'rgba(0,0,0,.34)', eye: 0.5, earFill: 1 },
  line: { lo: [5, 5, 6], hi: [38, 38, 43], steps: 4, sil: `rgb(${INK})`, crease: `rgba(${INK},.5)`, seam: `rgba(${INK},.3)`, eye: 0.45, earFill: 0.16 },
};
const LIGHT = norm([-0.5, 0.62, 0.62]), PITCH = 0.21, TURN = 1.24, FRONT = Math.PI - 0.62, DIST = 11;
const rgb = (c, k = 1) => `rgb(${Math.round(c[0] * k)},${Math.round(c[1] * k)},${Math.round(c[2] * k)})`;
const rgba = (c, a) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;

function create(container, opts) {
  const qs = new URLSearchParams(location.search).get('head');
  const S = STYLES[(opts && opts.style) || qs] || STYLES.solid, line = S === STYLES.line;
  const cv = document.createElement('canvas');
  cv.style.cssText = 'position:absolute;left:0;top:0;width:100%;height:100%;display:block;touch-action:none;cursor:grab';
  container.appendChild(cv);
  const g = cv.getContext('2d');
  const st = { active: null, left: { kind: null, off: false }, right: { kind: null, off: false } };
  let W = 0, H = 0, dpr = 1, yaw = 0, vel = 0, raf = 0, last = 0, clock = 0, intro = null, drag = null, freeUntil = 0, dead = false;
  let sy = 0, cy = 1, hit = null;
  const sp = Math.sin(PITCH), cp = Math.cos(PITCH);
  const api = { ok: true, onPick: null, onFrame: null };

  const rot = (p) => { const x = p[0] * cy + p[2] * sy, z = -p[0] * sy + p[2] * cy; return [x, p[1] * cp - z * sp, p[1] * sp + z * cp]; };
  const px = (c) => { const k = DIST / (DIST - c[2]) * H * 0.36; return [W / 2 + c[0] * k, H * 0.52 - c[1] * k]; };
  const facing = (f) => { const n = rot(f.n), c = rot(mid(f.ps)); f.cn = n; f.cz = c[2]; return dot(n, [-c[0], -c[1], DIST - c[2]]) > 0; };
  const tone = (n) => { const d = Math.pow(0.5 + 0.5 * dot(n, LIGHT), 1.25); return Math.round(clamp(d, 0, 1) * (S.steps - 1)) / (S.steps - 1); };   // wrapped light: planes turned away dim gradually
  const grey = (t, k = 1) => rgb([S.lo[0] + (S.hi[0] - S.lo[0]) * t, S.lo[1] + (S.hi[1] - S.lo[1]) * t, S.lo[2] + (S.hi[2] - S.lo[2]) * t], k);
  const path = (ps, close = true) => { g.beginPath(); ps.forEach((p, i) => { const q = px(rot(p)); i ? g.lineTo(q[0], q[1]) : g.moveTo(q[0], q[1]); }); if (close) g.closePath(); };
  const fill = (ps, col) => { path(ps); g.fillStyle = col; g.fill(); g.strokeStyle = col; g.lineWidth = 0.7; g.stroke(); };
  const stroke = (ps, col, w, close = true) => { path(ps, close); g.strokeStyle = col; g.lineWidth = w; g.stroke(); };

  function drawSolid(faces) {                      // a convex-ish part: visible facets, far ones first
    const vis = faces.filter(facing).sort((a, b) => a.cz - b.cz);
    for (const f of vis) fill(f.ps, grey(tone(f.cn)));
    return vis;
  }
  function drawShell() {
    for (const f of SHELL) f.vis = facing(f);
    for (const f of SHELL.filter((f) => f.vis).sort((a, b) => a.cz - b.cz)) fill(f.ps, grey(tone(f.cn)));
    // lines: creases between visible facets, and (in the line style) the outline
    const N = RINGS.length - 1, at = (i, j) => SHELL[i * RN + ((j + RN) % RN)], top = SHELL[N * RN], bot = SHELL[N * RN + 1];
    const edge = (a, b, p, q) => {
      if (a.vis !== b.vis) { if (S.sil) stroke([p, q], S.sil, 1.4, false); }
      else if (a.vis && dot(a.n, b.n) < 0.93) stroke([p, q], S.crease, 1, false);
    };
    for (let i = 0; i < N; i++) for (let j = 0; j < RN; j++) {
      const f = at(i, j);
      edge(f, at(i, j + 1), RINGS[i][(j + 1) % RN], RINGS[i + 1][(j + 1) % RN]);
      edge(f, i + 1 < N ? at(i + 1, j) : top, RINGS[i + 1][j], RINGS[i + 1][(j + 1) % RN]);
      if (i === 0) edge(f, bot, RINGS[0][j], RINGS[0][(j + 1) % RN]);
    }
    for (let i = 0; i + 1 < SEAM.length; i++) {
      const a = SEAM[i], b = SEAM[i + 1], m = rot(norm([0, (a[1] + b[1]) / 2 * 0.6, (a[2] + b[2]) / 2]));
      if (m[2] > 0.05) stroke([a, b], S.seam, 1, false);
    }
  }
  function drawFace() {
    const n = rot([0, 0, -1]);
    if (n[2] > 0.04) for (const e of EYES) { fill(e, grey(tone(n), S.eye)); if (line) stroke(e, S.crease, 1); }
    const vis = drawSolid(RELIEF);
    if (line) for (const f of vis) stroke(f.ps, S.sil, 1.2);
  }
  function drawEar(k, pulse) {
    const e = EARS[k], dev = k === 'L' ? st.left : st.right, on = st.active === k, col = EAR_RGB[k];
    const sideZ = rot(e.side)[2], faceOn = rot(e.out)[2] > 0.02, lit = on ? 1 : 0.62;
    const dcol = dev.off ? AMBER : [236, 236, 240], dk = dev.off ? 0.55 : on ? 1 : 0.8;
    const glow = (a) => { g.shadowColor = rgba(col, a); g.shadowBlur = a ? 7 + 5 * pulse : 0; };
    g.lineJoin = g.lineCap = 'round';
    if (sideZ > 0.03) {                             // the mounting plate
      fill(e.disc, grey(tone(rot(e.side)), line ? 1.5 : 0.56));
      stroke(e.disc, rgba(col, (on ? 0.95 : 0.45) * (line ? 1 : 0.9)), 1.1);
    }
    const body = () => {
      if (dev.kind !== 'aid') return;
      if (on && !dev.off) glow(0.8);
      fill(e.aid, rgb(dcol, dk * (line ? 0.9 : 1)));
      glow(0);
    };
    if (faceOn) body();                             // behind the ear: only its top shows past the rim
    const vis = e.faces.filter(facing).sort((a, b) => a.cz - b.cz);
    for (const f of vis) {
      const t = 0.5 + 0.5 * tone(f.cn), bare = on && !dev.kind;
      if (f.front && on) glow(bare ? 0.55 + 0.45 * pulse : 0.5);
      fill(f.ps, line ? rgb(col, S.earFill * lit) : rgb(col, (f.front ? 0.62 + 0.38 * t : 0.3 + 0.3 * t) * lit));
      glow(0);
      if (line) stroke(f.ps, rgba(col, f.front ? lit : lit * 0.7), f.front ? 1.4 : 1);
    }
    if (!faceOn) body();                            // seen from behind the aid lies on the camera's side of the ear
    if (faceOn) {
      const ink = line ? rgba(col, 0.9 * lit) : 'rgba(0,0,0,.4)';
      fill(e.bowl, line ? rgba(col, 0.28 * lit) : 'rgba(0,0,0,.36)');
      stroke(e.helix, ink, 1.1, false);
      if (dev.kind === 'aid') stroke(e.tube, rgb(dcol, dk), 1.3, false);
      if (dev.kind === 'bud') { if (on && !dev.off) glow(0.8); fill(e.stem, rgb(dcol, dk)); fill(e.bud, rgb(dcol, dk)); glow(0); }
    }
    if (dev.kind === 'bud' && sideZ > -0.12) {       // the cable, fading out toward the bottom
      const q = e.cable.map((p) => px(rot(p))), gr = g.createLinearGradient(0, q[0][1], 0, Math.min(q[q.length - 1][1], H));
      gr.addColorStop(0, rgba(dcol, 0.95 * dk)); gr.addColorStop(1, rgba(dcol, 0));
      g.beginPath(); g.moveTo(q[0][0], q[0][1]);
      for (let i = 1; i + 1 < q.length; i++) g.quadraticCurveTo(q[i][0], q[i][1], (q[i][0] + q[i + 1][0]) / 2, (q[i][1] + q[i + 1][1]) / 2);
      g.lineTo(q[q.length - 1][0], q[q.length - 1][1]);
      g.strokeStyle = gr; g.lineWidth = 1.4; g.stroke();
    }
  }

  function render() {
    if (dead || !W) return;
    sy = Math.sin(yaw); cy = Math.cos(yaw);
    g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, W, H); g.lineJoin = g.lineCap = 'round';
    const pulse = 0.5 + 0.5 * Math.sin(clock / 1000 * TAU / 2.4);
    const far = (k) => rot(EARS[k].side)[2] < -0.04, faceAway = rot([0, 0, -1])[2] < 0;
    for (const k of ['L', 'R']) if (far(k)) drawEar(k, pulse);
    if (faceAway) drawFace();
    drawShell();
    if (!faceAway) drawFace();
    for (const k of ['L', 'R']) if (!far(k)) drawEar(k, pulse);
    hit = {};
    for (const k of ['L', 'R']) { const p = px(rot(EARS[k].centre)); hit[k] = { x: p[0], y: p[1], front: rot(EARS[k].side)[2] > -0.3, r: H * 0.13 }; }
    if (api.onFrame) api.onFrame({ L: { x: hit.L.x, y: hit.L.y, front: hit.L.front }, R: { x: hit.R.x, y: hit.R.y, front: hit.R.front } });
  }

  const target = () => (st.active === 'L' ? TURN : st.active === 'R' ? -TURN : 0);
  const near = (t) => { while (yaw - t > Math.PI) yaw -= TAU; while (t - yaw > Math.PI) yaw += TAU; };
  function tick(now) {
    raf = 0;
    const dt = Math.min(0.05, last ? (now - last) / 1000 : 0.016); last = now; clock = now;
    let busy = false;
    if (intro) {
      if (intro.t == null) intro.t = now;
      const t = (now - intro.t) / 1000 - 0.6, k = clamp(t / 1.2, 0, 1), e = k < 0.5 ? 4 * k * k * k : 1 - Math.pow(-2 * k + 2, 3) / 2;
      yaw = FRONT * (1 - e); vel = 0; busy = true;
      if (k >= 1) intro = null;
    } else if (!drag && now >= freeUntil) {
      const t = target(); near(t);
      vel += ((t - yaw) * 130 - vel * 19) * dt; yaw += vel * dt;
      if (Math.abs(t - yaw) < 0.0006 && Math.abs(vel) < 0.004) { yaw = t; vel = 0; } else busy = true;
    } else busy = true;
    render();
    if (busy || st.active) need();
  }
  function need() { if (!raf && !dead) raf = requestAnimationFrame(tick); }
  function resize() {
    const r = container.getBoundingClientRect();
    W = r.width; H = r.height; dpr = Math.max(2, Math.min(3, window.devicePixelRatio || 1));
    cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr); render();
  }
  const ro = new ResizeObserver(resize); ro.observe(container);

  const earAt = (ev) => {
    if (!hit) return null;
    const r = cv.getBoundingClientRect(), x = (ev.clientX - r.left) * (W / r.width), y = (ev.clientY - r.top) * (H / r.height);
    let best = null, bd = 1e9;
    for (const k of ['L', 'R']) { const h = hit[k], d = Math.hypot(x - h.x, y - h.y); if (h.front && d < h.r && d < bd) { best = k; bd = d; } }
    return best;
  };
  cv.addEventListener('pointerdown', (ev) => { drag = { x: ev.clientX, yaw, moved: false }; intro = null; vel = 0; cv.setPointerCapture(ev.pointerId); cv.style.cursor = 'grabbing'; need(); });
  cv.addEventListener('pointermove', (ev) => {
    if (!drag) { cv.style.cursor = earAt(ev) ? 'pointer' : 'grab'; return; }
    const dx = ev.clientX - drag.x;
    if (Math.abs(dx) > 4) drag.moved = true;
    if (drag.moved) { yaw = drag.yaw + dx * 0.012; need(); }
  });
  const up = (ev) => {
    if (!drag) return;
    const moved = drag.moved; drag = null; last = 0;
    if (moved) freeUntil = clock + 800; else { const k = earAt(ev); if (k && api.onPick) api.onPick(k); }
    cv.style.cursor = earAt(ev) ? 'pointer' : 'grab'; need();
  };
  cv.addEventListener('pointerup', up); cv.addEventListener('pointercancel', up);

  api.set = (s) => {
    if (!s) return;
    if ('active' in s) st.active = s.active === 'L' || s.active === 'R' ? s.active : null;
    for (const k of ['left', 'right']) if (s[k]) st[k] = { kind: s[k].kind === 'aid' || s[k].kind === 'bud' ? s[k].kind : null, off: !!s[k].off };
    freeUntil = 0; need();
  };
  api.intro = () => { intro = { t: null }; yaw = FRONT; vel = 0; drag = null; render(); need(); };
  api.renderNow = () => render();
  api.jump = () => { intro = null; drag = null; freeUntil = 0; yaw = target(); vel = 0; render(); need(); };
  api.destroy = () => { dead = true; if (raf) cancelAnimationFrame(raf); ro.disconnect(); cv.remove(); };
  resize(); need();
  return api;
}

window.Head3D = { create };
})();
