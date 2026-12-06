// Shared prototype model: one delay value, a hidden "true" Bluetooth lag,
// and a real stereo test tick so sync can be heard on any headphones.
const TRUE_LAG = 180;
const model = {
  d: 96,
  on: false,
  listeners: [],
  get err() { return this.d - TRUE_LAG; },
  get ok() { return Math.abs(this.err) <= 2; },
  set(v) {
    this.d = Math.max(-100, Math.min(500, Math.round(v)));
    this.listeners.forEach((f) => f());
  },
  nudge(n) { this.set(this.d + n); },
  message() {
    if (this.ok) return 'İki kulak eşit';
    return this.err < 0 ? `Sağ kulak ${-this.err} ms erken` : `Sağ kulak ${this.err} ms geç`;
  },
};

// One tick per second. Left ear is the reference; the right ear lands err ms off.
let ac = null, nextTick = 0;
const PERIOD = 1.0;
function click(t, pan) {
  const o = ac.createOscillator(), g = ac.createGain(), p = ac.createStereoPanner();
  o.type = 'sine'; o.frequency.value = pan < 0 ? 880 : 880;
  g.gain.setValueAtTime(0.0001, t);
  g.gain.exponentialRampToValueAtTime(0.5, t + 0.002);
  g.gain.exponentialRampToValueAtTime(0.0001, t + 0.045);
  p.pan.value = pan;
  o.connect(g).connect(p).connect(window.fxBus || ac.destination);
  o.start(t); o.stop(t + 0.06);
}
function pump() {
  if (!model.on || !ac) return;
  while (nextTick < ac.currentTime + 0.25) {
    const e = model.err / 1000;
    click(nextTick + Math.max(0, -e), -1);
    click(nextTick + Math.max(0, e), 1);
    nextTick += PERIOD;
  }
}
setInterval(pump, 60);
function toggleSound() {
  if (!ac) ac = new (window.AudioContext || window.webkitAudioContext)();
  ac.resume();
  model.on = !model.on;
  if (model.on) nextTick = ac.currentTime + 0.15;
  model.listeners.forEach((f) => f());
}
// Visual clock that matches the audio period even when sound is off.
function phase(offsetMs = 0) {
  const t = performance.now() - offsetMs;
  return ((t % (PERIOD * 1000)) + PERIOD * 1000) % (PERIOD * 1000) / (PERIOD * 1000);
}
// A short decaying pulse (1 at the tick, fading to 0) for animations.
function pulse(offsetMs = 0, decay = 5) { return Math.exp(-phase(offsetMs) * decay); }

window.addEventListener('keydown', (e) => {
  const step = e.shiftKey ? 5 : 1;
  if (e.key === 'ArrowRight') { model.nudge(step); e.preventDefault(); }
  if (e.key === 'ArrowLeft') { model.nudge(-step); e.preventDefault(); }
  if (e.key === 't' || e.key === 'T') toggleSound();
});
