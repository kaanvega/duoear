/* head3d.js: a dummy head (the kind used for binaural recording) drawn as a white outline on black, with Canvas 2D.
   The head is a smooth surface; only its outline and a few designed lines are drawn (no facets, no shading).

   const head = Head3D.create(container[, { yaw }]);   yaw: a fixed pose in radians (no animation), for still pictures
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
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const norm = (a) => { const l = Math.hypot(a[0], a[1], a[2]) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
const mid = (ps) => { const c = [0, 0, 0]; for (const p of ps) { c[0] += p[0]; c[1] += p[1]; c[2] += p[2]; } return [c[0] / ps.length, c[1] / ps.length, c[2] / ps.length]; };
function facet(ps, centre) {                        // a flat polygon whose normal points away from `centre`
  const n = [0, 0, 0];
  for (let i = 0; i < ps.length; i++) { const a = ps[i], b = ps[(i + 1) % ps.length]; n[0] += (a[1] - b[1]) * (a[2] + b[2]); n[1] += (a[2] - b[2]) * (a[0] + b[0]); n[2] += (a[0] - b[0]) * (a[1] + b[1]); }
  const u = norm(n);
  return dot(u, sub(mid(ps), centre)) < 0 ? { ps: ps.slice().reverse(), n: [-u[0], -u[1], -u[2]] } : { ps, n: u };
}
// Convex hull of 2D points (monotone chain).
function hull(pts) {
  const p = pts.slice().sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const cr = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lo = [], up = [];
  for (const q of p) { while (lo.length >= 2 && cr(lo[lo.length - 2], lo[lo.length - 1], q) <= 0) lo.pop(); lo.push(q); }
  for (let i = p.length - 1; i >= 0; i--) { const q = p[i]; while (up.length >= 2 && cr(up[up.length - 2], up[up.length - 1], q) <= 0) up.pop(); up.push(q); }
  lo.pop(); up.pop();
  return lo.concat(up);
}

// ---------------------------------------------------------------- the shell: a smooth surface over a few control rings
// One row per ring: y, front z, half width of the face plane, half width of the sides, z where the side starts and ends, z of the back.
const LEVELS = [
  [-1.12, -0.56, 0.20, 0.38, -0.28, 0.14, 0.44],
  [-0.94, -0.80, 0.31, 0.53, -0.40, 0.22, 0.64],
  [-0.30, -0.92, 0.40, 0.79, -0.46, 0.34, 0.95],
  [ 0.30, -0.92, 0.42, 0.79, -0.46, 0.38, 1.00],
  [ 0.78, -0.82, 0.40, 0.72, -0.40, 0.34, 0.90],
  [ 1.04, -0.56, 0.30, 0.52, -0.26, 0.26, 0.64],
  [ 1.17, -0.24, 0.14, 0.25, -0.10, 0.12, 0.30],
];
const RN = 12;                                     // control points per ring: front centre first, then round by the head's right
const RINGS = LEVELS.map(([y, zf, fw, sw, zc, zs, zk]) => {
  const h = [[0, zf], [fw, zf], [sw, zc], [sw, zs], [0.82 * sw, zs + 0.6 * (zk - zs)], [0.45 * sw, zs + 0.92 * (zk - zs)], [0, zk]];
  const r = h.map(([x, z]) => [x, y, z]);
  for (let i = 5; i >= 1; i--) r.push([-h[i][0], y, h[i][1]]);
  return r;
});
const POLE = Array.from({ length: RN }, () => [0, 1.215, 0.03]);
// The control net is the flat-planed head; the surface keeps its planes flat and only rounds the corners.
// Each control edge gets two extra points at CORNER and 1 - CORNER of its length, and a quadratic B-spline runs over the
// result: it follows the middle of every edge exactly and turns the corner inside the outer CORNER / 2 of the edges.
const CORNER = 0.3, lerp = (a, b, t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
const CTRL = (() => {
  const rows = RINGS.concat([POLE]), tall = [rows[0]];
  for (let i = 0; i < rows.length; i++) {
    tall.push(rows[i]);
    if (i + 1 < rows.length) for (const t of [CORNER, 1 - CORNER]) tall.push(rows[i].map((p, j) => lerp(p, rows[i + 1][j], t)));
  }
  tall.push(rows[rows.length - 1]);                 // both ends doubled: the surface starts on the bottom ring and closes at the crown
  return tall.map((r) => { const o = []; for (let j = 0; j < RN; j++) { const a = r[j], b = r[(j + 1) % RN]; o.push(a, lerp(a, b, CORNER), lerp(a, b, 1 - CORNER)); } return o; });
})();
const UN = RN * 3, VMAX = CTRL.length - 2;         // control ring k is the corner at v = 3k + 0.5, control column j the corner at u = 3j - 0.5
const bq = (t) => [(1 - t) * (1 - t) / 2, (-2 * t * t + 2 * t + 1) / 2, t * t / 2];
function surf(v, u) {                               // quadratic B-spline, periodic around the head
  v = clamp(v, 0, VMAX - 1e-6); u = ((u % UN) + UN) % UN;
  const vi = Math.floor(v), bv = bq(v - vi), uf = Math.floor(u), bu = bq(u - uf), p = [0, 0, 0];
  for (let a = 0; a < 3; a++) for (let b = 0; b < 3; b++) {
    const c = CTRL[vi + a][(uf + b) % UN], w = bv[a] * bu[b];
    p[0] += c[0] * w; p[1] += c[1] * w; p[2] += c[2] * w;
  }
  return p;
}
function surfN(v, u) {                              // outward normal
  const e = 0.04, n = norm(cross(sub(surf(v, u + e), surf(v, u - e)), sub(surf(Math.min(v + e, VMAX), u), surf(Math.max(v - e, 0), u)))), p = surf(v, u);
  return dot(n, sub(p, [0, p[1] * 0.5, 0.04])) < 0 ? [-n[0], -n[1], -n[2]] : n;
}
const NV = 66, NU = 108, SHELL = [];
for (let i = 0; i <= NV; i++) for (let j = 0; j < NU; j++) SHELL.push(surf(i / NV * VMAX, j / NU * UN));
// Designed lines on the surface: each is a run of { p, n } samples, drawn where the surface faces the viewer.
const curve = (u, v0, v1, n = 44) => Array.from({ length: n + 1 }, (_, i) => { const v = v0 + (v1 - v0) * i / n; return { p: surf(v, u), n: surfN(v, u) }; });
const LINES = [
  { pts: curve(-0.5, 12.5, VMAX - 0.05, 30).concat(curve(17.5, VMAX - 0.05, 0, 70)), a: 0.36 },   // the seam: over the crown and down the back
  { pts: curve(2.5, 3.5, 15.5), a: 0.55 }, { pts: curve(32.5, 3.5, 15.5), a: 0.55 },              // where the face plane meets the cheeks
];

// ---------------------------------------------------------------- the face: brow ledge and block nose
const FZ = -0.915;
const box = (x0, x1, y0, y1, z0, z1) => {
  const c = [(x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2];
  return [
    [[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0]], [[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]],
    [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [[x0, y0, z0], [x0, y1, z0], [x0, y1, z1], [x0, y0, z1]],
    [[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]],
  ].map((ps) => facet(ps, c));
};
const NOSE = (() => {
  const t = 0.085, b = 0.12, yt = 0.25, yb = -0.31, tip = -1.215, c = [0, -0.1, -0.98];
  const T1 = [-t, yt, FZ - 0.045], T2 = [t, yt, FZ - 0.045], B1 = [-b, yb, tip], B2 = [b, yb, tip], M1 = [-b, yb, FZ], M2 = [b, yb, FZ], U1 = [-t, yt, FZ], U2 = [t, yt, FZ];
  return [[T1, T2, B2, B1], [B1, B2, M2, M1], [T1, B1, M1, U1], [T2, U2, M2, B2]].map((ps) => facet(ps, c));
})();
const RELIEF = box(-0.34, 0.34, 0.255, 0.345, FZ - 0.045, FZ + 0.03).concat(NOSE);
const EYES = [1, -1].map((s) => [[s * 0.385, 0.25, FZ], [s * 0.38, -0.1, FZ], [s * 0.13, -0.1, FZ]]);   // the outer and lower edge of each recessed eye plane

// ---------------------------------------------------------------- the ears
const EAR = { x: 0.776, y: -0.03, z: -0.02, flare: 0.25, uF: -0.15, lift: 0.028, thick: 0.05, size: 1.2, disc: 0.365 };
// Outline of a left ear seen from its outer side: u runs toward the back of the head, v up.
const EAR_OUT = [[-0.10, 0.20], [-0.045, 0.265], [0.04, 0.285], [0.12, 0.25], [0.168, 0.165], [0.178, 0.05], [0.15, -0.06], [0.10, -0.15], [0.05, -0.235], [-0.01, -0.28], [-0.075, -0.265], [-0.105, -0.20], [-0.09, -0.105], [-0.125, -0.035], [-0.092, 0.05], [-0.125, 0.125]];
const EAR_HELIX = [[-0.07, 0.165], [-0.025, 0.212], [0.04, 0.228], [0.098, 0.2], [0.128, 0.135], [0.136, 0.05], [0.115, -0.04], [0.075, -0.115]];
const EAR_BOWL = Array.from({ length: 14 }, (_, i) => { const a = i / 14 * TAU; return [-0.012 + Math.cos(a) * 0.052 - Math.sin(a) * 0.012, -0.005 + Math.sin(a) * 0.088]; });
const AID_BODY = (() => {                          // a slim bar hugging the back of the ear, top to mid height
  const a = [0.075, 0.305], b = [0.215, 0.03], r = 0.043, d = norm([b[0] - a[0], b[1] - a[1], 0]), nx = -d[1], ny = d[0], out = [];
  for (let i = 0; i <= 6; i++) { const t = Math.PI * i / 6, c = Math.cos(t), s = Math.sin(t); out.push([a[0] + (nx * c - d[0] * s) * r, a[1] + (ny * c - d[1] * s) * r]); }
  for (let i = 0; i <= 6; i++) { const t = Math.PI * i / 6, c = Math.cos(t), s = Math.sin(t); out.push([b[0] - (nx * c - d[0] * s) * r, b[1] - (ny * c - d[1] * s) * r]); }
  return out;
})();
const AID_TUBE = [[0.07, 0.325], [0.0, 0.325], [-0.06, 0.285], [-0.085, 0.2], [-0.06, 0.1], [-0.02, 0.03]];
const BUD_HEAD = Array.from({ length: 16 }, (_, i) => { const a = i / 16 * TAU; return [-0.012 + Math.cos(a) * 0.066, Math.sin(a) * 0.066]; });
const BUD_STEM = [[-0.035, -0.03], [0.012, -0.045], [-0.022, -0.255], [-0.066, -0.245]];
// Ear-local (u, v, w) to head space; w is the distance off the flared ear plane, `flat` keeps to the side of the head.
function earPt(s, u, v, w, flat) {
  u *= EAR.size; v *= EAR.size;
  if (flat) return [s * (EAR.x + w), EAR.y + v, EAR.z + u];
  const du = u - EAR.uF * EAR.size, ca = Math.cos(EAR.flare), sa = Math.sin(EAR.flare);
  return [s * (EAR.x + EAR.lift + du * sa + w * ca), EAR.y + v, EAR.z + EAR.uF * EAR.size + du * ca - w * sa];
}
function buildEar(s) {
  const map = (pts, w) => pts.map(([u, v]) => earPt(s, u, v, w));
  const front = map(EAR_OUT, EAR.thick), back = map(EAR_OUT, 0);
  return {
    front, all: front.concat(back), centre: earPt(s, 0.02, 0, EAR.thick), side: [s, 0, 0], out: [s * Math.cos(EAR.flare), 0, -Math.sin(EAR.flare)],
    disc: Array.from({ length: 36 }, (_, i) => { const a = i / 36 * TAU; return earPt(s, 0.02 + Math.cos(a) * EAR.disc, Math.sin(a) * EAR.disc, 0.012, true); }),
    helix: map(EAR_HELIX, EAR.thick + 0.004), bowl: map(EAR_BOWL, EAR.thick + 0.004),
    aid: map(AID_BODY, -0.03), tube: map(AID_TUBE, EAR.thick + 0.012), bud: map(BUD_HEAD, EAR.thick + 0.035), stem: map(BUD_STEM, EAR.thick + 0.03),
    cable: [[-0.045, -0.25, 0.08], [-0.03, -0.42, 0.1], [0.0, -0.75, 0.15], [0.02, -1.15, 0.17], [0.02, -1.6, 0.15]].map(([u, v, w]) => earPt(s, u, v, w)),
  };
}
const EARS = { L: buildEar(-1), R: buildEar(1) };

// ---------------------------------------------------------------- looks
const INK = [236, 236, 240], EAR_RGB = { L: [45, 140, 255], R: [255, 122, 42] }, AMBER = [255, 176, 32], BLACK = '#000';
const PITCH = 0.21, TURN = 1.24, FRONT = Math.PI - 0.62, DIST = 11, LW = 1.5;
const rgba = (c, a = 1) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;

function create(container, opts) {
  const fixed = opts && typeof opts.yaw === 'number';
  const cv = document.createElement('canvas');
  cv.style.cssText = 'position:absolute;left:0;top:0;width:100%;height:100%;display:block;touch-action:none;cursor:' + (fixed ? 'default' : 'grab');
  container.appendChild(cv);
  const g = cv.getContext('2d');
  const st = { active: null, left: { kind: null, off: false }, right: { kind: null, off: false } };
  let W = 0, H = 0, dpr = 1, yaw = fixed ? opts.yaw : 0, vel = 0, raf = 0, last = 0, clock = 0, intro = null, drag = null, freeUntil = 0, dead = false;
  let sy = 0, cy = 1, hit = null;
  const sp = Math.sin(PITCH), cp = Math.cos(PITCH);
  const api = { ok: true, onPick: null, onFrame: null };

  const rot = (p) => { const x = p[0] * cy + p[2] * sy, z = -p[0] * sy + p[2] * cy; return [x, p[1] * cp - z * sp, p[1] * sp + z * cp]; };
  const px = (c) => { const k = DIST / (DIST - c[2]) * H * 0.36; return [W / 2 + c[0] * k, H * 0.52 - c[1] * k]; };
  const P = (p) => px(rot(p));
  const sees = (p, n, min = 0) => { const c = rot(p); return dot(rot(n), norm([-c[0], -c[1], DIST - c[2]])) > min; };   // does the surface at p face the viewer (min: how squarely)
  const trace = (qs, close) => { g.beginPath(); qs.forEach((q, i) => (i ? g.lineTo(q[0], q[1]) : g.moveTo(q[0], q[1]))); if (close) g.closePath(); };
  const fill = (qs, col = BLACK) => { trace(qs, true); g.fillStyle = col; g.fill(); };
  const stroke = (qs, col, w, close) => { trace(qs, close); g.strokeStyle = col; g.lineWidth = w; g.stroke(); };
  const ink = (a = 1) => rgba(INK, a);

  // The head, brow and nose are drawn as one outline: every shape is stroked at double width first and then all are
  // filled black, which wipes the strokes that fall inside another shape and leaves the outer half of the rest.
  function drawHead() {
    const toward = rot([0, 0, -1])[2] > 0, h = hull(SHELL.map(P));
    const relief = RELIEF.filter((f) => sees(mid(f.ps), f.n)).map((f) => f.ps.map(P));
    const lines = () => {
      for (const ln of LINES) {                      // only the stretches on the near side
        let run = [];
        const flush = () => { if (run.length > 1) stroke(run, ink(ln.a), 1, false); run = []; };
        for (const s of ln.pts) { if (sees(s.p, s.n, 0.3)) run.push(P(s.p)); else flush(); }
        flush();
      }
    };
    if (toward) {                                    // the face is on the near side: brow and nose sit on top of the head
      stroke(h, ink(), LW * 2, true); fill(h); lines();
      if (rot([0, 0, -1])[2] > 0.04) for (const e of EYES) stroke(e.map(P), ink(0.5), 1, false);
      for (const q of relief) stroke(q, ink(), LW * 2, true);
      for (const q of relief) fill(q);
      for (const q of relief) stroke(q, ink(0.5), 1, true);
    } else {                                         // the face is turned away: only what sticks out past the outline shows
      for (const q of relief) stroke(q, ink(), LW * 2, true);
      stroke(h, ink(), LW * 2, true);
      for (const q of relief) fill(q);
      fill(h); lines();
    }
  }
  function drawEar(k, pulse) {
    const e = EARS[k], dev = k === 'L' ? st.left : st.right, on = st.active === k, col = EAR_RGB[k];
    const sideZ = rot(e.side)[2], faceOn = rot(e.out)[2] > 0.02, a = on ? 1 : 0.62;
    const dcol = dev.off ? AMBER : INK, da = dev.off ? 0.6 : on ? 1 : 0.8;
    const glow = (c, v) => { g.shadowColor = rgba(c, v); g.shadowBlur = v ? 6 + 5 * pulse : 0; };
    if (sideZ > 0.03) { const d = e.disc.map(P); fill(d); stroke(d, ink(0.42), 1, true); }      // the mounting plate
    const body = () => {
      if (dev.kind !== 'aid') return;
      const q = e.aid.map(P);
      fill(q); if (on && !dev.off) glow(col, 0.7);
      stroke(q, rgba(dcol, da), 1.3, true); glow(col, 0);
    };
    if (faceOn) body();                             // behind the ear: only its top shows past the rim
    const shape = faceOn ? e.front.map(P) : hull(e.all.map(P));
    fill(shape);
    if (on) glow(col, !dev.kind ? 0.5 + 0.5 * pulse : 0.55);
    stroke(shape, rgba(col, a), LW, true); glow(col, 0);
    if (!faceOn) body();                            // seen from behind, the aid lies on the viewer's side of the ear
    if (faceOn) {
      stroke(e.helix.map(P), rgba(col, 0.85 * a), 1.1, false);
      stroke(e.bowl.map(P), rgba(col, 0.85 * a), 1.1, true);
      if (dev.kind === 'aid') stroke(e.tube.map(P), rgba(dcol, da), 1.3, false);
      if (dev.kind === 'bud') {
        if (on && !dev.off) glow(col, 0.7);
        fill(e.stem.map(P), rgba(dcol, da)); fill(e.bud.map(P), rgba(dcol, da)); glow(col, 0);
      }
    }
    if (dev.kind === 'bud' && sideZ > -0.12) {       // the cable, fading out toward the bottom
      const q = e.cable.map(P), gr = g.createLinearGradient(0, q[0][1], 0, Math.min(q[q.length - 1][1], H));
      gr.addColorStop(0, rgba(dcol, 0.95 * da)); gr.addColorStop(1, rgba(dcol, 0));
      g.beginPath(); g.moveTo(q[0][0], q[0][1]);
      for (let i = 1; i + 1 < q.length; i++) g.quadraticCurveTo(q[i][0], q[i][1], (q[i][0] + q[i + 1][0]) / 2, (q[i][1] + q[i + 1][1]) / 2);
      g.lineTo(q[q.length - 1][0], q[q.length - 1][1]);
      g.strokeStyle = gr; g.lineWidth = 1.3; g.stroke();
    }
  }

  function render() {
    if (dead || !W) return;
    sy = Math.sin(yaw); cy = Math.cos(yaw);
    g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, W, H); g.lineJoin = g.lineCap = 'round';
    const pulse = 0.5 + 0.5 * Math.sin(clock / 1000 * TAU / 2.4);
    const far = (k) => rot(EARS[k].side)[2] < -0.04;
    for (const k of ['L', 'R']) if (far(k)) drawEar(k, pulse);
    drawHead();
    for (const k of ['L', 'R']) if (!far(k)) drawEar(k, pulse);
    hit = {};
    for (const k of ['L', 'R']) { const p = P(EARS[k].centre); hit[k] = { x: p[0], y: p[1], front: rot(EARS[k].side)[2] > -0.3, r: H * 0.13 }; }
    if (api.onFrame) api.onFrame({ L: { x: hit.L.x, y: hit.L.y, front: hit.L.front }, R: { x: hit.R.x, y: hit.R.y, front: hit.R.front } });
  }

  const target = () => (st.active === 'L' ? TURN : st.active === 'R' ? -TURN : 0);
  const near = (t) => { while (yaw - t > Math.PI) yaw -= TAU; while (t - yaw > Math.PI) yaw += TAU; };
  function tick(now) {
    raf = 0;
    const dt = Math.min(0.05, last ? (now - last) / 1000 : 0.016); last = now; clock = now;
    let busy = false;
    if (fixed) { /* a still picture: only the glow moves */ }
    else if (intro) {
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
  if (!fixed) {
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
  }

  api.set = (s) => {
    if (!s) return;
    if ('active' in s) st.active = s.active === 'L' || s.active === 'R' ? s.active : null;
    for (const k of ['left', 'right']) if (s[k]) st[k] = { kind: s[k].kind === 'aid' || s[k].kind === 'bud' ? s[k].kind : null, off: !!s[k].off };
    freeUntil = 0; render(); need();
  };
  api.intro = () => { if (fixed) return; intro = { t: null }; yaw = FRONT; vel = 0; drag = null; render(); need(); };
  api.renderNow = () => render();
  api.jump = () => { intro = null; drag = null; freeUntil = 0; if (!fixed) yaw = target(); vel = 0; render(); need(); };
  api.destroy = () => { dead = true; if (raf) cancelAnimationFrame(raf); ro.disconnect(); cv.remove(); };
  resize(); need();
  return api;
}

window.Head3D = { create, TURN, FRONT };
})();
