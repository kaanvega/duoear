// Head3D: a real-time 3D mannequin head (seen from behind) for the DuoEar ear-setup screen.
// Plain script, no dependencies. One WebGL fragment shader raymarches a signed distance field;
// the same camera/rotation maths live in JS so ear screen positions, picking and the cursor match the picture.
// Head-local axes: +X = the mannequin's LEFT, +Y up, +Z = the nose. World: camera on +Z looking at -Z.
// Yaw PI = back view (left ear on the left of the picture), yaw 0 = face-on.
(function (global) {
  'use strict';
  var PI = Math.PI, TAU = PI * 2;
  var COL = { L: [45, 140, 255], R: [255, 122, 42], OFF: [255, 176, 32] };
  var CAM = { elev: 13 * PI / 180, s: 0.125, tx: 0, ty: -0.45, hh: 1.62, aspect: 332 / 206 }; // s = tan(fov/2); hh = half height shown
  var EAR = { c: [0.72, -0.38, -0.03], yaw: 0.62, tilt: 0.2, scale: 1.25 };           // left ear frame in head space
  var TURN = 1.0;   // yaw offset that presents the active ear
  var SPRING_W = 11, SPRING_Z = 0.68, DRAG_K = 0.012, HOLD = 0.8;

  // ---- shared maths -------------------------------------------------------------------------
  function earBasis() {
    var ca = Math.cos(EAR.yaw), sa = Math.sin(EAR.yaw), ct = Math.cos(EAR.tilt), st = Math.sin(EAR.tilt);
    var u = [ca, 0, sa], w0 = [-sa, 0, ca];                                  // outward normal, forward along the flap
    return { u: u, v: [-w0[0] * st, ct - w0[1] * st, -w0[2] * st], w: [w0[0] * ct, st, w0[2] * ct] };
  }
  function camera(W, H) {
    var d = CAM.hh / CAM.s, ce = Math.cos(CAM.elev), se = Math.sin(CAM.elev);
    var pos = [CAM.tx, CAM.ty + d * se, d * ce], fw = [0, -se, -ce], rt = [1, 0, 0], up = [0, ce, -se];
    return { pos: pos, fw: fw, rt: rt, up: up, k: Math.max(1, CAM.aspect * H / W) };
  }
  function dot(a, b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }
  function rotY(p, yaw) { var c = Math.cos(yaw), s = Math.sin(yaw); return [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c]; }
  function ease(t) { t = t < 0 ? 0 : t > 1 ? 1 : t; return t < .5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2; }
  function f(x) { return x.toFixed(5); }
  function v3(a) { return 'vec3(' + f(a[0]) + ',' + f(a[1]) + ',' + f(a[2]) + ')'; }

  // ---- shader --------------------------------------------------------------------------------
  function fragSrc() {
    var B = earBasis();
    return [
      'precision highp float;',
      'uniform vec2 uRes; uniform vec3 uPos, uFw, uRt, uUp; uniform float uS, uK; uniform mat3 uRot;',
      'uniform vec4 uDL, uDR;      // device state per ear: kind (0 none, 1 aid, 2 bud), glow, outline, dim',
      'uniform vec3 uCL, uCR;      // device colours',
      'const vec3 EC = ' + v3(EAR.c) + ', EU = ' + v3(B.u) + ', EV = ' + v3(B.v) + ', EW = ' + v3(B.w) + ';',
      'const float ES = ' + f(EAR.scale) + ';',
      'float smin(float a, float b, float k) { k *= 1.4; float h = max(k - abs(a - b), 0.0) / k; return min(a, b) - h * h * h * k * 0.16667; }', // cubic: C2, no visible seams
      'float smax(float a, float b, float k) { return -smin(-a, -b, k); }',
      'float sdE(vec3 p, vec3 r) { float k0 = length(p / r), k1 = max(length(p / (r * r)), 1e-5); return k0 * (k0 - 1.0) / k1; }',
      'float sdC(vec3 p, vec3 a, vec3 b, float r) { vec3 pa = p - a, ba = b - a; return length(pa - ba * clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0)) - r; }',
      // Ear in its own frame q (x outward, y up along the ear, z forward): a convex back, a raised rim and a hollow bowl.
      'vec3 eggy(vec3 q) { q.z *= 1.0 - 0.16 * clamp(q.y / 0.36, -1.0, 1.0); return q; }',
      'float rimD(vec3 s, float tube) { float r = length(vec2(s.y / 0.36, s.z / 0.19)); return length(vec2((r - 0.93) * 0.2, s.x)) - tube - 0.014 * clamp(s.y / 0.36, 0.0, 1.0); }',
      'float earD(vec3 q) {',
      '  vec3 s = eggy(q);',
      '  float d = smin(sdE(s - vec3(-0.03, 0.0, 0.0), vec3(0.06, 0.35, 0.19)), rimD(s, 0.045), 0.04);',
      '  d = smin(d, sdE(s - vec3(-0.085, 0.05, 0.03), vec3(0.05, 0.17, 0.08)), 0.05);',       // conchal bump on the back
      '  d = smax(d, -sdE(s - vec3(0.10, 0.0, 0.02), vec3(0.12, 0.24, 0.14)), 0.04);',
      '  return smin(d, sdE(q - vec3(-0.01, -0.33, 0.02), vec3(0.06, 0.08, 0.075)), 0.05);',
      '}',
      'float skin(vec3 p) {',
      '  vec3 s = vec3(abs(p.x), p.y, p.z);',
      '  float d = sdE(vec3(s.x / (1.0 + 0.2 * smoothstep(0.9, -0.5, s.y)), s.y - 0.22, s.z - 0.04), vec3(0.77, 0.84, 0.92)) * 0.92;', // cranium: ellipsoid, widened toward the temples
      '  d = smin(d, sdE(s - vec3(0.0, -0.58, 0.30), vec3(0.58, 0.65, 0.66)), 0.30);',
      '  d = smin(d, sdE(s - vec3(0.0, -1.07, 0.62), vec3(0.2, 0.15, 0.18)), 0.12);',    // chin
      '  d = smin(d, smin(sdE(s - vec3(0.0, -0.25, 0.9), vec3(0.07, 0.21, 0.09)), sdE(s - vec3(0.0, -0.5, 0.97), vec3(0.09, 0.12, 0.1)), 0.16), 0.1);',     // nose
      '  d = smin(d, sdC(s, vec3(0.0, -0.6, -0.1), vec3(0.0, -1.7, -0.1), 0.49), 0.25);', // neck
      '  float sh = smin(sdE(s - vec3(0.0, -2.7, -0.05), vec3(2.3, 0.9, 1.0)), sdC(s, vec3(0.0, -1.55, -0.1), vec3(1.5, -1.95, -0.1), 0.38), 0.35);',
      '  d = smin(d, sh, 0.4);',
      '  vec3 e = s - EC; vec3 q = vec3(dot(e, EU), dot(e, EV), dot(e, EW)) / ES;',
      '  if ((length(q) - 0.75) * ES > d + 0.12) return d;',           // ear too far to affect the blend: skip it (exact, no seam)
      '  return smin(d, earD(q) * ES, 0.07);',
      '}',
      // Device: aid (behind-the-ear body + tube), bud (in-ear bud + stem + cable) or just the glowing ear outline.
      'float device(vec3 p, vec4 st) {',
      '  if (st.x < 0.5 && st.y < 0.02) return 1e3;',
      '  vec3 e = p - EC; vec3 q = vec3(dot(e, EU), dot(e, EV), dot(e, EW)) / ES;',
      '  float bd = length(q - vec3(0.1, 0.0, 0.0)) - 1.1;',
      '  float r = 1e3;',
      '  if (bd < 0.2) {',
      '    if (st.x < 0.5) r = rimD(eggy(q), 0.052);',
      '    else if (st.x < 1.5) {',
      '      float body = smin(sdC(q, vec3(-0.06, 0.30, -0.05), vec3(-0.07, 0.19, -0.2), 0.048), sdC(q, vec3(-0.07, 0.19, -0.2), vec3(-0.07, -0.02, -0.215), 0.06), 0.05);',
      '      float tube = sdC(q, vec3(-0.06, 0.32, -0.04), vec3(0.0, 0.41, -0.01), 0.018);',
      '      tube = min(tube, sdC(q, vec3(0.0, 0.42, -0.02), vec3(0.05, 0.41, 0.12), 0.02));',
      '      tube = min(tube, sdC(q, vec3(0.05, 0.41, 0.12), vec3(0.10, 0.30, 0.17), 0.02));',
      '      tube = min(tube, sdC(q, vec3(0.10, 0.30, 0.17), vec3(0.13, 0.12, 0.09), 0.02));',
      '      r = smin(body, min(tube, sdE(q - vec3(0.13, 0.05, 0.05), vec3(0.05, 0.045, 0.05))), 0.03);',
      '    } else {',
      '      r = min(sdE(q - vec3(0.13, 0.03, 0.04), vec3(0.075, 0.085, 0.085)), sdC(q, vec3(0.14, 0.0, 0.03), vec3(0.14, -0.22, 0.02), 0.03));',
      '    }',
      '    r *= ES;',
      '  }',
      '  if (st.x > 1.5) {',
      '    vec3 a = EC + ES * (EU * 0.14 - EV * 0.22 + EW * 0.02), b = vec3(0.92, -1.2, -0.25), c = vec3(0.98, -1.75, -0.62), d = vec3(1.06, -2.4, -0.95), g = vec3(1.1, -3.3, -1.0);',
      '    r = min(r, min(min(sdC(p, a, b, 0.017), sdC(p, b, c, 0.017)), min(sdC(p, c, d, 0.017), sdC(p, d, g, 0.017))));',
      '  }',
      '  return r;',
      '}',
      'vec3 map(vec3 pw) { vec3 p = uRot * pw; return vec3(skin(p), device(p, uDL), device(vec3(-p.x, p.y, p.z), uDR)); }',
      'float dm(vec3 p) { vec3 m = map(p); return min(m.x, min(m.y, m.z)); }',
      'vec3 nrm(vec3 p) { vec2 e = vec2(0.0012, -0.0012); return normalize(e.xyy * dm(p + e.xyy) + e.yyx * dm(p + e.yyx) + e.yxy * dm(p + e.yxy) + e.xxx * dm(p + e.xxx)); }',
      'void main() {',
      '  vec2 uv = (gl_FragCoord.xy - 0.5 * uRes) / (0.5 * uRes.y);',
      '  vec3 rd = normalize(uFw + (uv.x * uRt + uv.y * uUp) * uS * uK);',
      '  float ppx = uS * uK * 2.0 / uRes.y;',                                    // ray angle per pixel
      '  vec3 ro = uPos, bc = vec3(0.0, -1.0, 0.0);',
      '  float tb = dot(bc - ro, rd), hh = 3.4 * 3.4 - (dot(bc - ro, bc - ro) - tb * tb);',
      '  vec3 col = vec3(0.0); float cov = 0.0; vec3 glow = vec3(0.0);',
      '  if (hh > 0.0) {',
      '    float t = max(tb - sqrt(hh), 0.0), t1 = tb + sqrt(hh), edge = 1e3, gL = 1e3, gR = 1e3; bool hit = false;',
      '    for (int i = 0; i < 90; i++) {',
      '      vec3 m = map(ro + rd * t); float d = min(m.x, min(m.y, m.z));',
      '      gL = min(gL, m.y); gR = min(gR, m.z); edge = min(edge, d / (t * ppx));',
      '      if (d < ppx * t * 0.3) { hit = true; break; }',
      '      t += d * 0.8; if (t > t1) break;',
      '    }',
      '    if (hit) {',
      '      vec3 p = ro + rd * t, n = nrm(p), m = map(p);',
      '      vec3 L = normalize(vec3(-0.7, 0.5, 0.45)), Lr = normalize(vec3(0.85, 0.25, -0.5));',
      '      float diff = max(dot(n, L), 0.0), fres = 1.0 - max(dot(n, -rd), 0.0);',
      // ambient occlusion from the distance field, soft shadow toward the key light
      '      float ao = 0.0, w = 1.0; for (int i = 1; i < 6; i++) { float h = 0.02 + 0.055 * float(i); ao += w * (h - dm(p + n * h)); w *= 0.7; }',
      '      ao = clamp(1.0 - 1.5 * ao, 0.0, 1.0);',
      '      float sh = 1.0, st = 0.04; for (int i = 0; i < 24; i++) { float h = dm(p + n * 0.01 + L * st); sh = min(sh, 4.0 * h / st); st += clamp(h, 0.02, 0.15); }',
      '      sh = smoothstep(0.0, 1.0, clamp(sh, 0.0, 1.0));',
      '      bool isL = m.y < m.x && m.y <= m.z, isR = !isL && m.z < m.x;',
      '      vec4 ds = isL ? uDL : uDR; vec3 dc = isL ? uCL : uCR;',
      '      if (isL || isR) {',
      '        vec3 hv = normalize(L - rd);',
      '        col = dc * ds.w * (0.16 + 0.84 * diff) * (0.55 + 0.45 * ao) + vec3(pow(max(dot(n, hv), 0.0), 40.0)) * 0.25 * ds.w + dc * ds.y * 0.4;',
      '      } else {',
      '        vec3 base = vec3(0.914, 0.914, 0.929);',
      '        float lit = pow(diff, 1.25) * mix(0.35, 1.0, ao) * mix(0.3, 1.0, sh);',
      '        col = base * (0.012 + 1.02 * lit + 0.07 * (0.5 + 0.5 * n.y)) * mix(0.25, 1.0, ao);',
      '        col += vec3(0.35, 0.52, 0.85) * 0.75 * pow(fres, 3.0) * smoothstep(0.0, 0.6, dot(n, Lr)) * (1.0 - 0.7 * lit);',
      '        col += vec3(0.1) * pow(max(dot(n, normalize(L - rd)), 0.0), 30.0) * lit;',
      '        col += (uCL * uDL.y * exp(-m.y * 5.5) + uCR * uDR.y * exp(-m.z * 5.5)) * 0.42 * (0.4 + 0.6 * ao);',
      '      }',
      '      cov = 1.0;',
      '    } else cov = clamp(0.5 - edge, 0.0, 1.0);',
      // bloom: a smooth analytic halo around each ear (ray-to-point distance, hidden when the ear is behind the head) plus a tight term that follows the device shape
      '    vec3 cl = EC + 0.1 * ES * EU, wL = cl * uRot, wR = vec3(-cl.x, cl.y, cl.z) * uRot;',
      '    float tH = hit ? t : 1e3, vL = 1.0 - smoothstep(tH + 0.2, tH + 0.9, dot(wL - ro, rd)), vR = 1.0 - smoothstep(tH + 0.2, tH + 0.9, dot(wR - ro, rd));',
      '    glow = uCL * uDL.y * (0.3 * vL * exp(-length(cross(wL - ro, rd)) * 4.5) + 0.6 * exp(-gL * 26.0)) + uCR * uDR.y * (0.3 * vR * exp(-length(cross(wR - ro, rd)) * 4.5) + 0.6 * exp(-gR * 26.0));',
      '    glow *= 1.0 - 0.65 * cov;',
      '  }',
      '  float fade = 1.0 - smoothstep(0.66, 0.98, 1.0 - gl_FragCoord.y / uRes.y);',
      '  vec3 rgb = (col * cov + glow) * fade; float a = clamp(cov + max(glow.r, max(glow.g, glow.b)), 0.0, 1.0) * fade;',
      '  float nz = (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;', // dither against banding
      '  if (a > 0.0) { a += nz; rgb += nz * a; }',
      '  gl_FragColor = vec4(clamp(rgb, 0.0, 1.0), clamp(a, 0.0, 1.0));',
      '}'
    ].join('\n');
  }
  var VERT = 'attribute vec2 a; void main() { gl_Position = vec4(a, 0.0, 1.0); }';

  // ---- instance ------------------------------------------------------------------------------
  function create(container) {
    var self = { ok: false, onPick: null, onFrame: null };
    if (getComputedStyle(container).position === 'static') container.style.position = 'relative';
    var canvas, gl, prog, U = {}, ctx2d, W = 1, H = 1, dpr = 1, ro, destroyed = false;
    var st = { active: null, left: { kind: null, off: false }, right: { kind: null, off: false } };
    var yaw = PI, vel = 0, hold = 0, intro = null, drag = null, ptr = null;
    var glowI = { L: 0, R: 0 }, outl = { L: 0, R: 0 }, simT = 0, raf = 0, timer = 0, last = 0, lastDraw = 0, pulsing = false;

    function newCanvas() {
      if (canvas && canvas.parentNode) canvas.parentNode.removeChild(canvas);
      canvas = document.createElement('canvas');
      canvas.style.cssText = 'position:absolute;left:0;top:0;width:100%;height:100%;display:block;touch-action:none;';
      container.appendChild(canvas);
      bindPointer();
      canvas.addEventListener('webglcontextlost', function (e) { e.preventDefault(); });
      canvas.addEventListener('webglcontextrestored', function () { initGL(); size(); render(); });
    }
    // WebGL init; on failure we fall back to a flat 2D drawing.
    function initGL() {
      newCanvas();
      var g = null;
      try { g = canvas.getContext('webgl', { alpha: true, premultipliedAlpha: true, antialias: false, preserveDrawingBuffer: true }); } catch (e) {}
      if (g) {
        var sh = function (type, src) { var s = g.createShader(type); g.shaderSource(s, src); g.compileShader(s); if (!g.getShaderParameter(s, g.COMPILE_STATUS)) { console.error('Head3D shader: ' + g.getShaderInfoLog(s)); return null; } return s; };
        var vs = sh(g.VERTEX_SHADER, VERT), fs = sh(g.FRAGMENT_SHADER, fragSrc());
        if (vs && fs) {
          prog = g.createProgram(); g.attachShader(prog, vs); g.attachShader(prog, fs); g.linkProgram(prog);
          if (g.getProgramParameter(prog, g.LINK_STATUS)) {
            g.useProgram(prog);
            var buf = g.createBuffer(); g.bindBuffer(g.ARRAY_BUFFER, buf);
            g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), g.STATIC_DRAW);
            var loc = g.getAttribLocation(prog, 'a'); g.enableVertexAttribArray(loc); g.vertexAttribPointer(loc, 2, g.FLOAT, false, 0, 0);
            ['uRes', 'uPos', 'uFw', 'uRt', 'uUp', 'uS', 'uK', 'uRot', 'uDL', 'uDR', 'uCL', 'uCR'].forEach(function (n) { U[n] = g.getUniformLocation(prog, n); });
            gl = g; self.ok = true; return;
          }
          console.error('Head3D link: ' + g.getProgramInfoLog(prog));
        }
      }
      gl = null; self.ok = false; newCanvas(); ctx2d = canvas.getContext('2d');
    }

    function size() {
      W = Math.max(1, container.clientWidth); H = Math.max(1, container.clientHeight);
      dpr = 2;                                 // always render at 2x: sharp on retina, free 2x2 supersampling on 1x screens
      canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr);
    }

    // ---- animation state ----
    function base() { return PI + (st.active === 'L' ? TURN : st.active === 'R' ? -TURN : 0); }
    function near(t, y) { return t + TAU * Math.round((y - t) / TAU); }
    function targets() {
      var o = { L: [0, 0], R: [0, 0] };
      [['L', st.left], ['R', st.right]].forEach(function (e) {
        var s = e[1], act = st.active === e[0];
        if (s.kind && !s.off) o[e[0]][0] = act ? 1 : 0.4; else if (!s.kind && act) o[e[0]][1] = 1;
      });
      return o;
    }
    function pulseOn() { return (st.active === 'L' && !st.left.off) || (st.active === 'R' && !st.right.off); }
    function step(dt) {                               // advance animation by dt seconds; returns true while still busy
      simT += dt;
      var busy = false;
      if (intro) {
        intro.t += dt;
        yaw = PI * ease((intro.t - intro.hold) / intro.dur); vel = 0;
        if (intro.t >= intro.hold + intro.dur) intro = null; else busy = true;
      } else if (drag && drag.moved) { vel = 0; busy = true; }
      else if (hold > 0) { hold -= dt; busy = true; }
      else {
        var tg = near(base(), yaw), n = Math.max(1, Math.ceil(dt / 0.008)), h = dt / n;
        for (var i = 0; i < n; i++) { vel += (SPRING_W * SPRING_W * (tg - yaw) - 2 * SPRING_Z * SPRING_W * vel) * h; yaw += vel * h; }
        if (Math.abs(tg - yaw) < 4e-4 && Math.abs(vel) < 4e-3) { yaw = tg; vel = 0; } else busy = true;
      }
      var tg2 = targets(), k = 1 - Math.exp(-dt * 10);
      ['L', 'R'].forEach(function (e) {
        glowI[e] += (tg2[e][0] - glowI[e]) * k; outl[e] += (tg2[e][1] - outl[e]) * k;
        if (Math.abs(tg2[e][0] - glowI[e]) < 2e-3) glowI[e] = tg2[e][0]; else busy = true;
        if (Math.abs(tg2[e][1] - outl[e]) < 2e-3) outl[e] = tg2[e][1]; else busy = true;
      });
      pulsing = pulseOn() && (tg2.L[0] + tg2.L[1] + tg2.R[0] + tg2.R[1] > 0);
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
    function glow(e) { var s = e === 'L' ? st.left : st.right, g = glowI[e], o = outl[e];
      var p = 0.5 + 0.5 * Math.sin(simT * TAU / 2.4), act = st.active === e;
      if (act && pulsing) { g *= 1 + 0.2 * p; o *= 0.7 + 0.3 * p; }
      return [s.kind || 0, s.kind ? g : o, 0, s.off ? 0.5 : 1]; }
    function devState(e) { var s = e === 'L' ? st.left : st.right, d = glow(e); d[0] = s.kind === 'aid' ? 1 : s.kind === 'bud' ? 2 : 0; return d; }
    function colour(e) { var s = e === 'L' ? st.left : st.right, c = s.off ? COL.OFF : COL[e]; return [c[0] / 255, c[1] / 255, c[2] / 255]; }

    function render() {
      if (destroyed) return;
      if (gl) {
        var cam = camera(W, H), c = Math.cos(yaw), s = Math.sin(yaw);
        gl.viewport(0, 0, canvas.width, canvas.height); gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT);
        gl.uniform2f(U.uRes, canvas.width, canvas.height);
        gl.uniform3fv(U.uPos, cam.pos); gl.uniform3fv(U.uFw, cam.fw); gl.uniform3fv(U.uRt, cam.rt); gl.uniform3fv(U.uUp, cam.up);
        gl.uniform1f(U.uS, CAM.s); gl.uniform1f(U.uK, cam.k);
        gl.uniformMatrix3fv(U.uRot, false, [c, 0, s, 0, 1, 0, -s, 0, c]);   // world -> head
        gl.uniform4fv(U.uDL, devState('L')); gl.uniform4fv(U.uDR, devState('R'));
        gl.uniform3fv(U.uCL, colour('L')); gl.uniform3fv(U.uCR, colour('R'));
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      } else draw2d();
      if (self.onFrame) { try { self.onFrame(earPositions()); } catch (e) { console.error(e); } }
      updateCursor();
    }

    // Flat fallback: head seen from above, nose up, the two ears coloured.
    function draw2d() {
      var g = ctx2d; g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, W, H);
      var u = Math.min(H * 0.27, W * 0.2), cx = W / 2, cy = H * 0.52;
      var grd = g.createRadialGradient(cx - u * 0.3, cy - u * 0.4, u * 0.1, cx, cy, u * 1.2);
      grd.addColorStop(0, '#e9e9ed'); grd.addColorStop(1, '#3a3a40');
      ['L', 'R'].forEach(function (e) {
        var sgn = e === 'L' ? -1 : 1, s = e === 'L' ? st.left : st.right, act = st.active === e;
        var c = s.off ? COL.OFF : COL[e], rgb = 'rgb(' + c.join(',') + ')';
        g.save(); g.translate(cx + sgn * u * 0.8, cy + u * 0.05);
        if (s.kind && !s.off) { g.shadowColor = rgb; g.shadowBlur = act ? 16 : 6; }
        g.beginPath(); g.ellipse(0, 0, u * 0.14, u * 0.3, 0, 0, TAU);
        g.fillStyle = s.kind ? rgb : '#cfcfd4'; g.globalAlpha = s.kind ? (s.off ? 0.5 : act ? 1 : 0.65) : 1; g.fill();
        if (!s.kind && act) { g.globalAlpha = 1; g.strokeStyle = rgb; g.lineWidth = 2; g.shadowColor = rgb; g.shadowBlur = 8; g.stroke(); }
        g.restore();
      });
      g.beginPath(); g.ellipse(cx, cy, u * 0.78, u * 0.95, 0, 0, TAU); g.fillStyle = grd; g.fill();
      g.beginPath(); g.moveTo(cx - u * 0.12, cy - u * 0.9); g.lineTo(cx, cy - u * 1.12); g.lineTo(cx + u * 0.12, cy - u * 0.9); g.closePath(); g.fillStyle = '#e9e9ed'; g.fill();
    }

    // Ear screen position (CSS px in the container), visibility and a hit radius.
    function earInfo(e) {
      var sgn = e === 'L' ? 1 : -1, B = earBasis(), r = EAR.scale * 0.1;
      if (!gl) return { x: W / 2 + (e === 'L' ? -1 : 1) * Math.min(H * 0.27, W * 0.2) * 0.8, y: H * 0.52 + Math.min(H * 0.27, W * 0.2) * 0.05, front: true, rad: 22 };
      var pl = [EAR.c[0] + B.u[0] * r, EAR.c[1] + B.u[1] * r, EAR.c[2] + B.u[2] * r];
      var p = rotY([pl[0] * sgn, pl[1], pl[2]], yaw), cam = camera(W, H), v = [p[0] - cam.pos[0], p[1] - cam.pos[1], p[2] - cam.pos[2]];
      var zc = dot(v, cam.fw), kx = H / 2 / (CAM.s * cam.k * zc), n = Math.hypot(v[0], v[1], v[2]);
      var lat = rotY([sgn, 0, 0], yaw);
      return { x: W / 2 + dot(v, cam.rt) * kx, y: H / 2 - dot(v, cam.up) * kx, front: -dot(lat, v) / n > -0.3, rad: Math.max(16, 0.5 * 0.7 * EAR.scale * kx + 6) };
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
    function bindPointer() {
      canvas.addEventListener('pointerdown', function (ev) {
        var p = local(ev); drag = { x: p[0], y: p[1], yaw: yaw, moved: false, id: ev.pointerId };
        try { canvas.setPointerCapture(ev.pointerId); } catch (e) {}
      });
      canvas.addEventListener('pointermove', function (ev) {
        var p = local(ev); ptr = p;
        if (drag && gl) {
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
    }

    // ---- public API ----
    self.set = function (o) {
      if (!o) return;
      if ('active' in o) st.active = o.active === 'L' || o.active === 'R' ? o.active : null;
      ['left', 'right'].forEach(function (k) { if (o[k]) { var s = st[k]; if ('kind' in o[k]) s.kind = o[k].kind === 'aid' || o[k].kind === 'bud' ? o[k].kind : null; if ('off' in o[k]) s.off = !!o[k].off; } });
      if (!drag) hold = Math.min(hold, 0);
      render(); kick();
    };
    self.intro = function () { intro = { t: 0, hold: 0.6, dur: 1.2 }; yaw = 0; vel = 0; render(); kick(); };
    self.renderNow = function () { render(); };
    self.jump = function () {                          // test helper: finish every animation instantly
      intro = null; hold = 0; vel = 0; yaw = near(base(), yaw);
      var t = targets(); glowI.L = t.L[0]; glowI.R = t.R[0]; outl.L = t.L[1]; outl.R = t.R[1]; render(); kick();
    };
    self.destroy = function () {
      destroyed = true; if (raf) cancelAnimationFrame(raf); if (timer) clearTimeout(timer);
      if (ro) ro.disconnect(); else global.removeEventListener('resize', onResize);
      if (canvas && canvas.parentNode) canvas.parentNode.removeChild(canvas);
    };

    function onResize() { size(); render(); }
    initGL(); size();
    if (global.ResizeObserver) { ro = new ResizeObserver(onResize); ro.observe(container); } else global.addEventListener('resize', onResize);
    var t0 = targets(); glowI.L = t0.L[0]; glowI.R = t0.R[0];
    render();
    return self;
  }

  global.Head3D = { create: create };
})(window);
