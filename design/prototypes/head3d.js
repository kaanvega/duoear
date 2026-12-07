// Head3D: a low-poly "dummy head" (the studio kind used for binaural recording) for the DuoEar ear-setup screen.
// Canvas 2D, no dependencies. The model is a few flat planes with chamfered edges, drawn in the DE-1 display's own
// graphic language: four flat tones, thin lines, colour only on the ears and their devices.
// Head space: +X = the head's LEFT, +Y up, +Z = the nose. World: camera on +Z looking at -Z, yaw PI = seen from behind
// (the head's left ear is then on the left of the picture).
(function (global) {
  'use strict';
  var PI = Math.PI, TAU = PI * 2;
  var COL = { L: [45, 140, 255], R: [255, 122, 42], OFF: [255, 176, 32], INK: [236, 236, 240] };
  var VIEW = { elev: 12 * PI / 180, dist: 18, fill: 0.8 };      // long lens: camera 12 degrees above, far away
  var TURN = 74 * PI / 180;                                     // yaw offset that presents the active ear (nearly a profile: the side plane faces the camera)
  var INTRO_YAW = 0.66;                                         // intro starts front three-quarter, then turns round
  var Y0 = -0.065, Z0 = 0.0;                                    // pivot: the head's centre
  var CREASE = 22;                                              // degrees: a crease line is drawn only where two planes break at least this much
  var TONES = ['#050506', '#0f0f11', '#1a1a1d', '#26262a'], CUT = [-0.05, 0.3, 0.62];   // facet tone by angle to the light
  var EAR_TINT = [0.08, 0.12, 0.16, 0.22], DEV_TINT = [0.7, 0.8, 0.88, 0.95];
  var LIGHT = [-0.55, 0.6, 0.58];                               // fixed to the camera: upper left, towards the viewer
  var SPRING_W = 11, SPRING_Z = 0.68, DRAG_K = 0.012, HOLD = 0.8;

  // ---- small helpers ------------------------------------------------------------------------
  function dot(a, b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }
  function clamp(x) { return x < 0 ? 0 : x > 1 ? 1 : x; }
  function ease(t) { t = clamp(t); return t < .5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2; }
  function near(t, y) { return t + TAU * Math.round((y - t) / TAU); }
  function rgba(c, a) { return 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + a.toFixed(3) + ')'; }
  function tint(c, k) { return 'rgb(' + Math.round(c[0] * k) + ',' + Math.round(c[1] * k) + ',' + Math.round(c[2] * k) + ')'; }
  function mirrorX(p) { return [-p[0], p[1], p[2]]; }

  // ---- mesh: shared corners, planar polygons, consistent outward winding, edge table --------------
  function Mesh() { this.V = []; this.F = []; this.ix = {}; }
  Mesh.prototype.v = function (p) {                              // corners with equal coordinates are one corner
    var k = Math.round(p[0] * 1e4) + ',' + Math.round(p[1] * 1e4) + ',' + Math.round(p[2] * 1e4), i = this.ix[k];
    if (i === undefined) { i = this.ix[k] = this.V.length; this.V.push(p); }
    return i;
  };
  Mesh.prototype.add = function (pts) {                          // polygon from 3D points; repeated corners dropped
    var ids = pts.map(this.v, this), out = [];
    ids.forEach(function (id, i) { if (id !== ids[(i + 1) % ids.length]) out.push(id); });
    if (out.length > 2) this.F.push(out);
  };
  function loft(m, rings) {                                      // quads between consecutive rings of equal length
    for (var i = 0; i + 1 < rings.length; i++) {
      var A = rings[i], B = rings[i + 1], n = A.length;
      for (var k = 0; k < n; k++) m.add([A[k], A[(k + 1) % n], B[(k + 1) % n], B[k]]);
    }
  }
  function edgeKey(a, b) { return a < b ? a + '_' + b : b + '_' + a; }
  function orient(F) {                                           // flip faces until every shared edge runs both ways
    var E = {}, seen = {};
    F.forEach(function (f, i) {
      for (var j = 0; j < f.length; j++) { var k = edgeKey(f[j], f[(j + 1) % f.length]); (E[k] = E[k] || []).push(i); }
    });
    var runs = function (f, a, b) { for (var j = 0; j < f.length; j++) if (f[j] === a && f[(j + 1) % f.length] === b) return true; return false; };
    for (var s = 0; s < F.length; s++) {
      if (seen[s]) continue;
      seen[s] = 1;
      for (var q = [s]; q.length;) {
        var i = q.pop(), f = F[i];
        for (var j = 0; j < f.length; j++) {
          var a = f[j], b = f[(j + 1) % f.length];
          E[edgeKey(a, b)].forEach(function (g) { if (seen[g]) return; seen[g] = 1; if (runs(F[g], a, b)) F[g].reverse(); q.push(g); });
        }
      }
    }
  }
  function finish(m, seam, crease) {                                     // normals, outward winding, edge table (with crease angle and seam flag)
    var V = m.V; orient(m.F); m.cc = Math.cos((crease || 14) * PI / 180);
    var info = function (ids) {
      var nx = 0, ny = 0, nz = 0, c = [0, 0, 0], k = ids.length;
      for (var i = 0; i < k; i++) {
        var a = V[ids[i]], b = V[ids[(i + 1) % k]];
        nx += (a[1] - b[1]) * (a[2] + b[2]); ny += (a[2] - b[2]) * (a[0] + b[0]); nz += (a[0] - b[0]) * (a[1] + b[1]);
        c[0] += a[0] / k; c[1] += a[1] / k; c[2] += a[2] / k;
      }
      var len = Math.hypot(nx, ny, nz); return { v: ids, n: [nx / len, ny / len, nz / len], c: c, area: len / 2 };
    };
    var keep = function (f) { return f.area > 1e-5; }, fs = m.F.map(info).filter(keep), vol = 0;     // zero-area slivers from merged corners go
    fs.forEach(function (f) { vol += dot(f.c, f.n) * f.area; });
    if (vol < 0) { fs.forEach(function (f) { f.v.reverse(); }); fs = fs.map(function (f) { return info(f.v); }); }
    m.F = fs;
    var E = {}; m.E = [];
    m.F.forEach(function (f) {
      f.v.forEach(function (a, j) {
        var b = f.v[(j + 1) % f.v.length], k = edgeKey(a, b);
        if (!E[k]) { E[k] = { a: a, b: b, f: [], cos: 1, seam: !!(seam && seam(V[a], V[b])) }; m.E.push(E[k]); }
        E[k].f.push(f);
      });
    });
    m.E.forEach(function (e) { if (e.f.length > 1) e.cos = dot(e.f[0].n, e.f[1].n); });
    return m;
  }

  // ---- the head: rings of one outline, lofted into a few large planes -------------------------------
  // Profiles (y -> value), piecewise linear: the side plane x, the face plane z and the back z. Planes are straight between the breakpoints.
  //   Head 2.0 tall, 1.54 wide at the temples (1.3 : 1); jaw 0.54 half width = 70% of the temple; the face plane leans back about 14 degrees;
  //   the skull bulges behind ear height (z -0.94) and slopes in to the nape.
  var PA = [[1, 0.25], [0.84, 0.52], [0.52, 0.71], [0.22, 0.77], [-0.5, 0.65], [-0.78, 0.54], [-1, 0.30]];
  var PZF = [[1, 0.22], [0.84, 0.58], [0.52, 0.76], [0.22, 0.82], [-0.5, 0.74], [-1, 0.60]];
  var PZB = [[1, -0.46], [0.84, -0.78], [0.52, -0.92], [0.22, -0.94], [-0.5, -0.74], [-0.78, -0.50], [-1, -0.34]];
  function prof(T, y) {
    for (var i = 0; i + 1 < T.length; i++) if (y <= T[i][0] && y >= T[i + 1][0]) return T[i][1] + (T[i + 1][1] - T[i][1]) * (y - T[i][0]) / (T[i + 1][0] - T[i][0]);
    return T[y > T[0][0] ? 0 : T.length - 1][1];
  }
  // Half outline (the left half, +X) from the front centre round to the back centre:
  //   0 front centre / nose front, 1 nose corner, 2 nose wall at face-plane level (keeps the wall's edges matched), 3 nose base,
  //   4 eye plane outer edge, 5 same on the face plane, 6 face plane corner, 7/8 side plane (ears), 9/10 two rear chamfers, 11 back centre.
  // Only 6 to 10 are real plan corners (4 per side); 0 to 5 are collinear except on the face rows, 11 is the seam.
  var NW = 0.115;
  function headRing(y, nose, rec) {
    var a = prof(PA, y), zf = prof(PZF, y), zb = prof(PZB, y), D = zf - zb, xf = 0.62 * a, ex = 0.50 * a, h = [
      [0, y, zf + nose], [NW, y, zf + nose], [NW, y, zf], [NW, y, zf - rec], [ex, y, zf - rec], [ex, y, zf], [xf, y, zf],
      [a, y, zf - 1.1 * (a - xf)], [a, y, zb + 0.30 * D], [0.80 * a, y, zb + 0.15 * D], [0.48 * a, y, zb + 0.04 * D], [0, y, zb]];
    return h.concat(h.slice(1, 11).reverse().map(mirrorX));
  }
  var HEAD_ROWS = [                                              // y, nose protrusion, eye-plane recess
    [1, 0, 0], [0.84, 0, 0], [0.52, 0, 0],                        // small flat top, crown chamfer, temples
    [0.22, 0, 0], [0.22, 0, 0.075],                               // brow line; the brow ledge
    [-0.12, 0.09, 0.075], [-0.12, 0.09, 0],                       // eye planes, sill
    [-0.5, 0.27, 0], [-0.5, 0, 0],                               // nose block, flat underside
    [-0.78, 0, 0], [-1, 0, 0]                                     // jaw, chin
  ];
  function buildHead() {
    var m = new Mesh(), rings = HEAD_ROWS.map(function (r) { return headRing(r[0], r[1], r[2]); }), top = rings[0];
    loft(m, rings);
    m.add(top.slice(0, 12)); m.add(top.slice(11).concat([top[0]]));              // top in two halves: the seam runs between them
    m.add(rings[rings.length - 1]);
    return finish(m, function (a, b) { return a[0] === 0 && b[0] === 0 && (Math.max(a[2], b[2]) < -0.3 || Math.min(a[1], b[1]) > 0.19); }, CREASE);
  }
  function buildBase() {                                         // small plinth under the chin, narrower than the jaw
    var ring = function (y, w, d) {
      var zc = 0.05, h = [[0, y, zc + d], [0.65 * w, y, zc + d], [w, y, zc + 0.45 * d], [w, y, zc - 0.45 * d], [0.65 * w, y, zc - d], [0, y, zc - d]];
      return h.concat(h.slice(1, 5).reverse().map(mirrorX));
    };
    var m = new Mesh(), r = [ring(-0.99, 0.19, 0.27), ring(-1.07, 0.22, 0.30), ring(-1.14, 0.27, 0.36)];
    loft(m, r); m.add(r[0]); m.add(r[2]);
    return finish(m, null, CREASE);
  }

  // ---- an ear with its mounting plate, devices and cable (sg = +1 left, -1 right) -----------------
  var EAR_OUT = [[0, .16], [.07, .235], [.16, .268], [.25, .245], [.31, .185], [.34, .1], [.335, .01], [.3, -.07], [.26, -.14], [.22, -.205], [.17, -.255],
    [.11, -.27], [.06, -.245], [.035, -.19], [.03, -.12], [.065, -.07], [.04, -.02], [0, 0]];  // p: back from the hinged front edge, q: up (wide rounded top, narrow lobe, notch in front)
  function capsule(path, r) {                                    // outline of a thick polyline with round ends
    var L = [], R = [], n = path.length, nr = [], tg = [];
    path.forEach(function (p, i) {
      var a = path[Math.max(0, i - 1)], b = path[Math.min(n - 1, i + 1)], dx = b[0] - a[0], dy = b[1] - a[1], d = Math.hypot(dx, dy);
      tg.push([dx / d, dy / d]); nr.push([-dy / d, dx / d]);
      L.push([p[0] + nr[i][0] * r, p[1] + nr[i][1] * r]); R.push([p[0] - nr[i][0] * r, p[1] - nr[i][1] * r]);
    });
    var cap = function (c, nn, t) { return [1, 2, 3].map(function (j) { var a = j * PI / 4; return [c[0] + r * (Math.cos(a) * nn[0] + Math.sin(a) * t[0]), c[1] + r * (Math.cos(a) * nn[1] + Math.sin(a) * t[1])]; }); };
    var e = cap(path[n - 1], nr[n - 1], tg[n - 1]), s = cap(path[0], [-nr[0][0], -nr[0][1]], [-tg[0][0], -tg[0][1]]);
    return L.concat(e, R.reverse(), s);
  }
  function earKit(sg) {
    var ES = 1.25, YE = -0.1, ZE = -0.06, XS = prof(PA, YE), PT = 0.05, PR = 0.34, HZ = ZE + 0.11 * ES;   // ear height 0.66 = 33% of the head; side plane x, plate thickness/radius, ear centre, hinge z
    var PHI = 14 * PI / 180, TILT = 10 * PI / 180, sP = Math.sin(PHI), cP = Math.cos(PHI), sT = Math.sin(TILT), cT = Math.cos(TILT);
    var ROLL = Math.atan2(prof(PA, 0.22) - prof(PA, -0.5), 0.72), sR = Math.sin(ROLL), cR = Math.cos(ROLL);   // the side plane narrows downwards: the whole kit leans with it
    var T = 0.05, FL = 0.022;                                                              // rim height, bowl floor height
    function rl(p) { var dx = sg * p[0] - XS, dy = p[1] - YE; return [sg * (XS + dx * cR + dy * sR), YE - dx * sR + dy * cR, p[2]]; }
    // ear space (p back from the hinge, q up the ear, c out of the slab) -> head space; the slab is flared 14 degrees at its rear edge
    function E0(p, q, c) {
      p *= ES; q *= ES;
      var m = 0.15 * ES, pp = m + (p - m) * cT + q * sT, qq = -(p - m) * sT + q * cT;
      return [sg * (XS + PT + pp * sP + c * cP), YE + qq, HZ - pp * cP + c * sP];
    }
    function E(p, q, c) { return rl(E0(p, q, c)); }
    var K = { side: [sg * cR, -sR, 0], nOut: [sg * cP * cR, -cP * sR, sP], centre: E(0.15, 0, 0.03) };   // side: the head's side-plane normal; nOut: the flared ear's outer face
    var disc = function (x, r) { var a = []; for (var i = 0; i < 16; i++) a.push(rl([sg * x, YE + r * Math.cos(i / 16 * TAU), ZE + r * Math.sin(i / 16 * TAU)])); return a; };
    var rg = [disc(XS, PR), disc(XS + 0.03, PR), disc(XS + PT, PR - 0.03)];
    K.plate = new Mesh(); loft(K.plate, rg); K.plate.add(rg[0]); K.plate.add(rg[2]); finish(K.plate, null, 30);
    // the ear: a raised back, thin wall, rim bevel and a recessed bowl
    var sc = function (o, k) { return [0.17 + (o[0] - 0.17) * k, o[1] * k]; };
    var P0 = EAR_OUT.map(function (o) { return E(o[0], o[1], 0); }), P1 = EAR_OUT.map(function (o) { return E(o[0], o[1], T); });
    var Hh = EAR_OUT.map(function (o) { var s = sc(o, 0.8); return E(s[0], s[1], T - 0.004); });
    var Q = EAR_OUT.map(function (o) { var s = sc(o, 0.6); return E(s[0], s[1], FL); });
    var Rb = EAR_OUT.map(function (o) { var s = sc(o, 0.62); return E(s[0], s[1], -0.035); });     // the back of the ear stands off a little too
    K.ear = new Mesh(); loft(K.ear, [Rb, P0, P1, Hh, Q]); K.ear.add(Rb); K.ear.add(Q); finish(K.ear, null, 40);
    var curve = function (pts, c) { return pts.map(function (p) { return E(p[0], p[1], c); }); };
    var cn = []; for (var i = 0; i < 14; i++) cn.push([0.125 + 0.06 * Math.cos(i / 14 * TAU), 0.03 + 0.08 * Math.sin(i / 14 * TAU)]);
    K.concha = curve(cn.concat([cn[0]]), FL + 0.004);
    K.anti = curve([[0.205, -0.12], [0.23, -0.05], [0.23, 0.06], [0.205, 0.13], [0.15, 0.185]], FL + 0.004);
    K.helix = curve(EAR_OUT.slice(1, 13).map(function (o) { return sc(o, 0.8); }), T);
    // behind-the-ear aid: a rounded body resting on the plate behind the upper ear, and a hook over the top into the concha
    var bp = [[0.31, 0.225], [0.395, 0.14], [0.425, 0.03], [0.405, -0.07]].map(function (o) { var w = E0(o[0], o[1], 0); return [w[2], w[1]]; });   // (z, y)
    var bean = capsule(bp, 0.04), cu = 0, cv = 0; bean.forEach(function (p) { cu += p[0] / bean.length; cv += p[1] / bean.length; });
    var br = function (k, x) { return bean.map(function (p) { return rl([sg * x, cv + (p[1] - cv) * k, cu + (p[0] - cu) * k]); }); };
    var x0 = XS + PT, bg = [br(1, x0), br(1, x0 + 0.05), br(0.7, x0 + 0.07)];
    K.aid = new Mesh(); loft(K.aid, bg); K.aid.add(bg[0]); K.aid.add(bg[2]); finish(K.aid, null, 32);
    K.aidC = rl([sg * (x0 + 0.04), cv, cu]);
    K.hook = [rl([sg * (x0 + 0.08), bp[0][1], bp[0][0]])].concat([[.33, .15, .05], [.25, .27, .055], [.15, .285, .055], [.07, .25, .055], [.065, .15, .035], [.1, .06, .03]].map(function (p) { return E(p[0], p[1], p[2]); }));
    // in-ear bud: a disc in the concha with a short stem; the cable hangs from the stem end
    var dc = function (r, c) { var a = []; for (var j = 0; j < 12; j++) a.push(E(0.125 + r * Math.cos(j / 12 * TAU), 0.03 + r * Math.sin(j / 12 * TAU), c)); return a; };
    var dr = [dc(0.062, FL), dc(0.062, 0.058), dc(0.045, 0.068)];
    K.bud = new Mesh(); loft(K.bud, dr); K.bud.add(dr[0]); K.bud.add(dr[2]); finish(K.bud, null, 32);
    K.stem = [E(0.125, -0.02, 0.06), E(0.125, -0.14, 0.05)];
    var s0 = K.stem[1]; K.cable = [];
    for (var t = 0; t <= 24; t++) { var u = t / 24; K.cable.push([s0[0] + sg * 0.2 * (1 - Math.exp(-u * 7)), s0[1] - 3.4 * u, s0[2] - 0.16 * (1 - Math.exp(-u * 5))]); }
    return K;
  }
  var HEAD = buildHead(), BASE = buildBase(), KIT = { L: earKit(1), R: earKit(-1) };

  // ---- camera ------------------------------------------------------------------------------------
  function makeCam(W, H, yaw) {
    var se = Math.sin(VIEW.elev), ce = Math.cos(VIEW.elev), unit = Math.min(H * VIEW.fill / 2.22, W * 0.9 / 2.5);
    return { c: Math.cos(yaw), s: Math.sin(yaw), se: se, ce: ce, pos: [0, VIEW.dist * se, VIEW.dist * ce], f: unit * VIEW.dist, cx: W / 2, cy: H / 2 };
  }
  function toWorld(cam, p) { var x = p[0], y = p[1] - Y0, z = p[2] - Z0; return [x * cam.c + z * cam.s, y, -x * cam.s + z * cam.c]; }
  function rotN(cam, n) { return [n[0] * cam.c + n[2] * cam.s, n[1], -n[0] * cam.s + n[2] * cam.c]; }
  function toScreen(cam, w) {                                    // -> [x, y, depth, px per unit]
    var vx = w[0], vy = w[1] - cam.pos[1], vz = w[2] - cam.pos[2], d = -vy * cam.se - vz * cam.ce, k = cam.f / d;
    return [cam.cx + vx * k, cam.cy - (vy * cam.ce - vz * cam.se) * k, d, k];
  }
  function proj(cam, p) { return toScreen(cam, toWorld(cam, p)); }

  // ---- drawing a mesh: cull, sort, classify edges, paint ----------------------------------------------
  function prep(m, cam) {
    var S = m.S = m.V.map(function (p) { return proj(cam, p); }), vis = [], sil = [];
    m.F.forEach(function (f) {
      var cw = toWorld(cam, f.c), n = rotN(cam, f.n);
      f.vis = n[0] * (cam.pos[0] - cw[0]) + n[1] * (cam.pos[1] - cw[1]) + n[2] * (cam.pos[2] - cw[2]) > 0;
      if (!f.vis) return;
      f.depth = toScreen(cam, cw)[2]; f.ln = [];
      var d = n[0] * LIGHT[0] + (n[1] * cam.ce - n[2] * cam.se) * LIGHT[1] + (n[1] * cam.se + n[2] * cam.ce) * LIGHT[2];
      f.tone = d < CUT[0] ? 0 : d < CUT[1] ? 1 : d < CUT[2] ? 2 : 3;
      vis.push(f);
    });
    vis.sort(function (a, b) { return b.depth - a.depth; });
    vis.forEach(function (f, i) { f.ord = i; });
    m.E.forEach(function (e) {
      var a = e.f[0], b = e.f[1], av = a.vis, bv = !!b && b.vis;
      if (av !== bv) { (av ? a : b).ln.push([e.a, e.b, 0]); sil.push(e); }           // silhouette
      else if (av) {
        var kind = e.seam ? 2 : e.cos < m.cc ? 1 : -1;                          // seam, crease, or coplanar (no line)
        if (kind >= 0) (a.ord > b.ord ? a : b).ln.push([e.a, e.b, kind]);             // drawn by the facet painted later
      }
    });
    return { m: m, vis: vis, sil: sil };
  }
  function paint(g, rec, sty) {                                  // sty: fill(tone), ln: [silhouette, crease, seam] = {c, w}
    var S = rec.m.S;
    g.lineCap = 'round'; g.lineJoin = 'round';
    rec.vis.forEach(function (f) {
      g.beginPath();
      f.v.forEach(function (id, i) { var p = S[id]; if (i) g.lineTo(p[0], p[1]); else g.moveTo(p[0], p[1]); });
      g.closePath();
      var fc = sty.fill(f.tone); g.fillStyle = g.strokeStyle = fc; g.fill(); g.lineWidth = 0.8; g.stroke();   // the stroke closes hairline gaps between facets
      for (var kind = 0; kind < 3; kind++) {
        var st = sty.ln[kind], any = false; if (!st) continue;
        g.beginPath();
        f.ln.forEach(function (l) { if (l[2] === kind) { g.moveTo(S[l[0]][0], S[l[0]][1]); g.lineTo(S[l[1]][0], S[l[1]][1]); any = true; } });
        if (any) { g.lineWidth = st.w; g.strokeStyle = st.c; g.stroke(); }
      }
    });
  }
  function polyline(g, cam, pts, style, w) {
    g.beginPath(); pts.forEach(function (p, i) { var s = proj(cam, p); if (i) g.lineTo(s[0], s[1]); else g.moveTo(s[0], s[1]); });
    g.lineWidth = w; g.strokeStyle = style; g.stroke();
  }

  // ---- instance --------------------------------------------------------------------------------------
  function create(container) {
    var self = { ok: true, onPick: null, onFrame: null };
    if (getComputedStyle(container).position === 'static') container.style.position = 'relative';
    var canvas = document.createElement('canvas'), g = canvas.getContext('2d'), W = 1, H = 1, dpr = 2, ro, destroyed = false;
    canvas.style.cssText = 'position:absolute;left:0;top:0;width:100%;height:100%;display:block;touch-action:none;';
    container.appendChild(canvas);
    var st = { active: null, left: { kind: null, off: false }, right: { kind: null, off: false } };
    var yaw = PI, vel = 0, hold = 0, intro = null, drag = null, ptr = null;
    // per-ear animated look: em (emphasis .55 idle .. 1 active), dv (device presence), nu (bare active ear: outline pulses), kind (device being drawn)
    var ea = { L: { em: 0.55, dv: 0, nu: 0, kind: null }, R: { em: 0.55, dv: 0, nu: 0, kind: null } };
    var simT = 0, raf = 0, timer = 0, last = 0, lastDraw = 0, pulsing = false;

    function size() {
      W = Math.max(1, container.clientWidth); H = Math.max(1, container.clientHeight);
      dpr = 2;                                                   // always 2x: sharp on retina, free supersampling on 1x screens
      canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr);
    }
    function dev(e) { return e === 'L' ? st.left : st.right; }

    // ---- animation state ----
    function base() { return PI + (st.active === 'L' ? TURN : st.active === 'R' ? -TURN : 0); }
    function targets(e) { var s = dev(e), act = st.active === e; return { em: act ? 1 : 0.55, dv: s.kind ? 1 : 0, nu: act && !s.kind ? 1 : 0 }; }
    function step(dt) {                                          // advance animation by dt seconds; returns true while still busy
      simT += dt;
      var busy = false;
      if (intro) {
        intro.t += dt;
        yaw = INTRO_YAW + (PI - INTRO_YAW) * ease((intro.t - intro.hold) / intro.dur); vel = 0;
        if (intro.t >= intro.hold + intro.dur) intro = null; else busy = true;
      } else if (drag && drag.moved) { vel = 0; busy = true; }
      else if (hold > 0) { hold -= dt; busy = true; }
      else {
        var tg = near(base(), yaw), n = Math.max(1, Math.ceil(dt / 0.008)), h = dt / n;
        for (var i = 0; i < n; i++) { vel += (SPRING_W * SPRING_W * (tg - yaw) - 2 * SPRING_Z * SPRING_W * vel) * h; yaw += vel * h; }
        if (Math.abs(tg - yaw) < 4e-4 && Math.abs(vel) < 4e-3) { yaw = tg; vel = 0; } else busy = true;
      }
      var k = 1 - Math.exp(-dt * 10);
      ['L', 'R'].forEach(function (e) {
        var a = ea[e], t = targets(e);
        ['em', 'dv', 'nu'].forEach(function (p) {
          a[p] += (t[p] - a[p]) * k;
          if (Math.abs(t[p] - a[p]) < 2e-3) a[p] = t[p]; else busy = true;
        });
        if (!dev(e).kind && a.dv === 0) a.kind = null;
      });
      pulsing = st.active != null;
      return busy;
    }
    function frame(ts) {
      raf = 0; if (destroyed) return;
      var t = ts / 1000, dt = Math.min(0.05, Math.max(0, t - last)); last = t;
      var busy = step(dt);
      if (busy || t - lastDraw > 0.045) { lastDraw = t; render(); }
      if (busy) raf = requestAnimationFrame(frame);
      else if (pulsing) timer = setTimeout(function () { timer = 0; frame(performance.now()); }, 50);   // pulse only: about 20 fps
    }
    function kick() {
      if (timer) { clearTimeout(timer); timer = 0; }
      if (!raf && !destroyed) { last = performance.now() / 1000; raf = requestAnimationFrame(frame); }
    }

    // ---- rendering ----
    var INK_LINES = [{ c: '#ececf0', w: 1.4 }, { c: rgba(COL.INK, 0.55), w: 1 }, { c: rgba(COL.INK, 0.32), w: 0.9 }];
    var HEAD_STY = { fill: function (t) { return TONES[t]; }, ln: INK_LINES };
    var PLATE_STY = { fill: function (t) { return TONES[t]; }, ln: [{ c: rgba(COL.INK, 0.5), w: 1 }, { c: rgba(COL.INK, 0.28), w: 0.8 }, null] };

    // One ear group: plate, glow, ear, device. Order inside the group depends on which side of the ear faces the camera.
    function paintEar(e, cam, cs) {                                // cs: cosine between the ear's side plane normal and the line to the camera
      var K = KIT[e], a = ea[e], s = dev(e), act = st.active === e, c = COL[e], P = 0.5 + 0.5 * Math.sin(simT * TAU / 2.4);
      var pf = act ? 1 - (0.14 + 0.5 * a.nu) * (1 - P) : 1, A = a.em * pf, gl = clamp((a.em - 0.55) / 0.45);
      var dc = s.off ? COL.OFF : c, dA = a.dv * (s.off ? 0.45 : a.em * (act ? 0.88 + 0.12 * P : 1)), cf = clamp((cs + 0.32) / 0.22);   // cf: the cable shows only while its ear is on the visible side
      var earSty = { fill: function (t) { return tint(c, EAR_TINT[t] * (0.45 + 0.55 * a.em)); }, ln: [{ c: rgba(c, A), w: 1.4 }, { c: rgba(c, 0.55 * A), w: 1 }, null] };
      var devSty = { fill: function (t) { return tint(dc, DEV_TINT[t] * dA); }, ln: [{ c: rgba(dc, dA), w: 1.2 }, { c: rgba(dc, 0.5 * dA), w: 0.9 }, null] };
      var wc = toWorld(cam, K.centre), n = rotN(cam, K.nOut);
      var faces = n[0] * (cam.pos[0] - wc[0]) + n[1] * (cam.pos[1] - wc[1]) + n[2] * (cam.pos[2] - wc[2]) > 0;    // outer face towards the camera
      paint(g, prep(K.plate, cam), PLATE_STY);
      var er = prep(K.ear, cam), kind = a.kind, dr = kind ? prep(kind === 'aid' ? K.aid : K.bud, cam) : null;
      if (gl > 0.01) {                                           // soft glow under the ear and its device, coloured parts only
        g.save(); g.shadowColor = rgba(c, 0.95 * gl); g.shadowBlur = 9 * dpr * (0.6 + 0.4 * pf); g.strokeStyle = rgba(c, 0.8 * gl); g.lineWidth = 2; g.lineCap = 'round';
        g.beginPath();
        var seg = function (r) { r.sil.forEach(function (ed) { var S = r.m.S; g.moveTo(S[ed.a][0], S[ed.a][1]); g.lineTo(S[ed.b][0], S[ed.b][1]); }); };
        seg(er); if (dr && !s.off && dA > 0.02) seg(dr);
        g.stroke(); g.restore();
      }
      var hookPen = function () { polyline(g, cam, K.hook, rgba(dc, dA), 1.2); var q = proj(cam, K.hook[K.hook.length - 1]); g.beginPath(); g.arc(q[0], q[1], 1.9, 0, TAU); g.fillStyle = rgba(dc, dA); g.fill(); };
      var cableBox = function () {                               // stem and a cable that hangs to the bottom edge and fades out there
        polyline(g, cam, K.stem, rgba(dc, dA), 1.8);
        if (cf <= 0.01) return;
        var gr = g.createLinearGradient(0, H * 0.55, 0, H); gr.addColorStop(0, rgba(dc, dA * cf)); gr.addColorStop(1, rgba(dc, 0));
        polyline(g, cam, K.cable, gr, 1.4);
      };
      var earTop = function () {
        paint(g, er, earSty);
        if (faces) { polyline(g, cam, K.helix, rgba(c, 0.6 * A), 1); polyline(g, cam, K.concha, rgba(c, 0.85 * A), 1.1); polyline(g, cam, K.anti, rgba(c, 0.85 * A), 1.1); }
      };
      if (!kind) earTop();
      else if (kind === 'aid') {                                 // the body sits behind the ear: whichever is nearer goes last
        var bodyNear = proj(cam, K.aidC)[2] < proj(cam, K.centre)[2];
        if (bodyNear) earTop();
        if (!faces) hookPen();
        paint(g, dr, devSty);
        if (!bodyNear) earTop();
        if (faces) hookPen();
      } else {                                                   // the bud sits in the bowl: hidden behind the ear when seen from outside-back
        if (faces) { earTop(); paint(g, dr, devSty); cableBox(); } else { paint(g, dr, devSty); cableBox(); earTop(); }
      }
    }

    function render() {
      if (destroyed) return;
      var cam = makeCam(W, H, yaw);
      g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, W, H);
      var side = function (e) { var wc = toWorld(cam, KIT[e].centre), n = rotN(cam, KIT[e].side), v = [cam.pos[0] - wc[0], cam.pos[1] - wc[1], cam.pos[2] - wc[2]]; return dot(n, v) / Math.hypot(v[0], v[1], v[2]); };
      var far = [], nearE = [];
      ['L', 'R'].forEach(function (e) { (side(e) < 0 ? far : nearE).push(e); });
      far.forEach(function (e) { paintEar(e, cam, side(e)); });
      paint(g, prep(BASE, cam), HEAD_STY);
      paint(g, prep(HEAD, cam), HEAD_STY);
      nearE.forEach(function (e) { paintEar(e, cam, side(e)); });
      if (self.onFrame) { try { self.onFrame(earPositions()); } catch (err) { console.error(err); } }
      updateCursor();
    }

    // Ear screen position (CSS px in the container), visibility and a hit radius.
    function earInfo(e) {
      var cam = makeCam(W, H, yaw), K = KIT[e], w = toWorld(cam, K.centre), s = toScreen(cam, w), n = rotN(cam, K.side);
      var v = [cam.pos[0] - w[0], cam.pos[1] - w[1], cam.pos[2] - w[2]];
      return { x: s[0], y: s[1], front: dot(n, v) / Math.hypot(v[0], v[1], v[2]) > -0.3, rad: Math.max(16, 0.34 * s[3] + 5) };
    }
    function earPositions() { var l = earInfo('L'), r = earInfo('R'); return { L: { x: l.x, y: l.y, front: l.front }, R: { x: r.x, y: r.y, front: r.front } }; }
    function pickAt(x, y) {
      var best = null, bd = 1e9;
      ['L', 'R'].forEach(function (e) { var i = earInfo(e), d = Math.hypot(x - i.x, y - i.y); if (i.front && d < i.rad && d < bd) { bd = d; best = e; } });
      return best;
    }
    function updateCursor() { canvas.style.cursor = drag && drag.moved ? 'grabbing' : ptr && pickAt(ptr[0], ptr[1]) ? 'pointer' : 'grab'; }

    // ---- pointer ----
    function local(ev) { var r = canvas.getBoundingClientRect(); return [(ev.clientX - r.left) * W / r.width, (ev.clientY - r.top) * H / r.height]; }
    canvas.addEventListener('pointerdown', function (ev) {
      var p = local(ev); drag = { x: p[0], y: p[1], yaw: yaw, moved: false, id: ev.pointerId };
      try { canvas.setPointerCapture(ev.pointerId); } catch (err) {}
    });
    canvas.addEventListener('pointermove', function (ev) {
      var p = local(ev); ptr = p;
      if (drag) {
        var dx = p[0] - drag.x;
        if (!drag.moved && Math.abs(dx) > 4) { drag.moved = true; intro = null; vel = 0; }
        if (drag.moved) { yaw = drag.yaw + dx * DRAG_K; render(); kick(); }
      } else updateCursor();
    });
    var up = function (ev) {
      if (!drag) return;
      var d = drag, p = local(ev); drag = null;
      if (!d.moved) { var e = pickAt(p[0], p[1]); if (e && self.onPick) self.onPick(e); }
      else { hold = HOLD; vel = 0; kick(); }
      updateCursor();
    };
    canvas.addEventListener('pointerup', up);
    canvas.addEventListener('pointercancel', function () { if (drag) { drag = null; hold = HOLD; kick(); } });
    canvas.addEventListener('pointerleave', function () { ptr = null; if (!drag) updateCursor(); });

    // ---- public API ----
    self.set = function (o) {
      if (!o) return;
      if ('active' in o) st.active = o.active === 'L' || o.active === 'R' ? o.active : null;
      [['left', 'L'], ['right', 'R']].forEach(function (p) {
        var s = st[p[0]], u = o[p[0]]; if (!u) return;
        if ('kind' in u) { s.kind = u.kind === 'aid' || u.kind === 'bud' ? u.kind : null; if (s.kind) ea[p[1]].kind = s.kind; }
        if ('off' in u) s.off = !!u.off;
      });
      if (!drag) hold = Math.min(hold, 0);
      render(); kick();
    };
    self.intro = function () { intro = { t: 0, hold: 0.6, dur: 1.2 }; yaw = INTRO_YAW; vel = 0; render(); kick(); };
    self.renderNow = function () { render(); };
    self.jump = function () {                                    // test helper: finish every animation instantly
      intro = null; hold = 0; vel = 0; yaw = near(base(), yaw);
      ['L', 'R'].forEach(function (e) { var t = targets(e), a = ea[e]; a.em = t.em; a.dv = t.dv; a.nu = t.nu; if (!dev(e).kind) a.kind = null; });
      render(); kick();
    };
    self.destroy = function () {
      destroyed = true; if (raf) cancelAnimationFrame(raf); if (timer) clearTimeout(timer);
      if (ro) ro.disconnect(); else global.removeEventListener('resize', onResize);
      if (canvas.parentNode) canvas.parentNode.removeChild(canvas);
    };

    function onResize() { size(); render(); }
    size();
    if (global.ResizeObserver) { ro = new ResizeObserver(onResize); ro.observe(container); } else global.addEventListener('resize', onResize);
    ['L', 'R'].forEach(function (e) { var t = targets(e); ea[e].em = t.em; ea[e].dv = t.dv; ea[e].nu = t.nu; });
    render();
    return self;
  }

  global.Head3D = { create: create };
})(window);
