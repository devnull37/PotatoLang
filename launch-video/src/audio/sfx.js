// src/audio/sfx.js
// SFX library: short synthesized sounds for scene cues. Each name maps to one builder.
// renderSfx(name, { gain, pan, index, seed }) returns stereo {l, r} at 48 kHz, already gained
// and panned. index is the cue number (it makes the click pitch vary per cue, deterministically).
//
//   click    mechanical key: noise tick, 2.6 kHz blip, low thock; +-35 cents per cue index
//   type     alias of click
//   boing    pitch-bending spring: falling pitch with a 9 Hz wobble, low-pass closing
//   impact   sub boom + swept noise + a short room (about 0.8 s tail)
//   whoosh   band-pass noise sweep 350 Hz to 6 kHz with a pan sweep across `pan`
//   pop      bubbly sine blip whose pitch rises 380 to 1100 Hz
//   glitch   bit-crushed noise burst with a stutter (repeated 24 ms slice)
//   ding     bright bell, two partials (1x and 2x), 1.4 s
//   riser    noise and pitch riser, 2.0 s by default (opts.dur not exposed; see instruments.riser)
//   error    soft buzzy minor hit (detuned A minor triad plus a 58 Hz buzz)
//   tvoff    descending zap (2.4 kHz to 60 Hz) with a click and a hiss: CRT power-off

import { SR, TAU, Rng, filt, noise, osc, crush, stutter, freeverb, panGains, clamp, hash01, stereo } from './synth.js';
import { boom, impactNoise, riser as riserMono, errorHit } from './instruments.js';

const samples = (sec) => Math.round(sec * SR);

export const SFX_NAMES = ['click', 'type', 'boing', 'impact', 'whoosh', 'pop', 'glitch', 'ding', 'riser', 'error', 'tvoff'];

// Mono buffer to stereo with constant-power pan.
function panMono(mono, pan = 0) {
  const [gl, gr] = panGains(pan);
  const out = stereo(mono.length);
  for (let i = 0; i < mono.length; i++) {
    out.l[i] = mono[i] * gl;
    out.r[i] = mono[i] * gr;
  }
  return out;
}

function clickMono(index, seed) {
  // Pitch variation per cue index: up to +-35 cents, same every render.
  const pv = Math.pow(2, ((hash01(index * 7919 + 13) * 2 - 1) * 35) / 1200);
  const n = samples(0.06);
  const rng = new Rng(seed);
  const raw = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    const body = Math.sin(TAU * 2600 * pv * t) * Math.exp(-t / 0.0035) * 0.55;
    const thock = Math.sin(TAU * 190 * pv * t) * Math.exp(-t / 0.01) * 0.35;
    const nz = rng.bipolar() * Math.exp(-t / 0.0014) * 0.5;
    raw[i] = body + thock + nz;
  }
  return filt(raw, 'hp', 700, 0.6).map((x) => x * 0.9);
}

function boingMono() {
  const n = samples(0.95);
  const out = new Float32Array(n);
  let ph = 0;
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    const f = 170 + 330 * Math.exp(-t / 0.11) + 26 * Math.sin(TAU * 9 * t) * Math.exp(-t / 0.35);
    ph += (TAU * f) / SR;
    const tri = (2 / Math.PI) * Math.asin(Math.sin(ph));
    const y = tri * 0.7 + Math.sin(2 * ph) * 0.25;
    out[i] = y * Math.min(1, t / 0.004) * Math.exp(-t / 0.27);
  }
  return filt(out, 'lp', (i) => 900 + 2300 * Math.exp(-i / SR / 0.12), 0.9);
}

function impactStereo(seed) {
  const len = 1.8;
  const sub = boom({ len, gain: 1.0, hi: 60, lo: 28, pitchTau: 0.3, decay: 0.45 });
  const nz = impactNoise({ len, gain: 0.7, seed, f0: 4500, f1: 280, sweepTau: 0.3, decay: 0.45 });
  const dry = new Float32Array(sub.length);
  for (let i = 0; i < dry.length; i++) dry[i] = sub[i] + nz[i];
  const tail = samples(0.8);
  const rv = freeverb(dry, dry, { room: 0.7, damp: 0.45, tail, gain: 1 });
  const n = dry.length + tail;
  const out = stereo(n);
  for (let i = 0; i < n; i++) {
    const d = i < dry.length ? dry[i] : 0;
    out.l[i] = d + rv.l[i] * 0.35;
    out.r[i] = d + rv.r[i] * 0.35;
  }
  return out;
}

function whooshStereo(seed, pan) {
  const dur = 0.9;
  const n = samples(dur);
  const bp = filt(noise(n, new Rng(seed)), 'bp', (i) => 350 * Math.pow(6000 / 350, i / SR / dur), 1.1);
  const out = stereo(n);
  for (let i = 0; i < n; i++) {
    const u = i / n;
    const env = Math.pow(Math.sin(Math.PI * u), 1.4);
    const p = clamp(pan - 0.7 + 1.4 * u, -1, 1);
    const a = ((p + 1) * Math.PI) / 4;
    const v = bp[i] * env * 1.4;
    out.l[i] = v * Math.cos(a);
    out.r[i] = v * Math.sin(a);
  }
  return out;
}

function popMono() {
  const n = samples(0.14);
  const out = new Float32Array(n);
  let ph = 0;
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    ph += (TAU * (380 + 720 * (1 - Math.exp(-t / 0.03)))) / SR;
    out[i] = Math.sin(ph) * Math.exp(-t / 0.035) * Math.min(1, t / 0.0015) + Math.sin(TAU * 1200 * t) * Math.exp(-t / 0.01) * 0.2;
  }
  return out;
}

function glitchMono(seed) {
  const n = samples(0.42);
  const rng = new Rng(seed);
  const raw = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    raw[i] = rng.bipolar() * Math.exp(-t / 0.22) + Math.sign(Math.sin(TAU * 1760 * t)) * 0.35 * Math.exp(-t / 0.1);
  }
  const c = crush(raw, { bits: 4, div: 5 });
  stutter(c, samples(0.02), samples(0.22), samples(0.024));
  for (let i = 0; i < n; i++) c[i] *= Math.exp(-i / SR / 0.2);
  return c;
}

function dingMono() {
  const n = samples(1.4);
  const out = new Float32Array(n);
  const f = 1760;
  const partials = [
    { r: 1.0, a: 1.0, tau: 0.6 },
    { r: 2.0, a: 0.35, tau: 0.22 },
  ];
  for (const p of partials) {
    for (let i = 0; i < n; i++) {
      const t = i / SR;
      out[i] += Math.sin(TAU * f * p.r * t) * p.a * Math.exp(-t / p.tau);
    }
  }
  for (let i = 0; i < n; i++) out[i] *= 0.8 * Math.min(1, (i / SR) / 0.001);
  return out;
}

function tvoffMono(seed) {
  const n = samples(0.6);
  const hzArr = new Float32Array(n);
  for (let i = 0; i < n; i++) hzArr[i] = 60 + 2340 * Math.exp(-(i / SR) / 0.09);
  const zap = filt(osc(n, { wave: 'saw', hz: hzArr }), 'lp', 5200, 0.7);
  const hiss = filt(noise(n, new Rng(seed)), 'hp', 4000, 0.7);
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    let y = zap[i] * Math.exp(-t / 0.16) * 0.7 + hiss[i] * Math.exp(-t / 0.08) * 0.25;
    if (t >= 0.36) y += Math.sin(TAU * 1800 * (t - 0.36)) * Math.exp(-(t - 0.36) / 0.004) * 0.6;
    out[i] = y * Math.min(1, t / 0.002);
  }
  return out;
}

// Builders return stereo {l, r} (before the cue gain). ctx = { index, seed, pan }.
const BUILDERS = {
  click: ({ index, seed, pan }) => panMono(clickMono(index, seed), pan),
  type: ({ index, seed, pan }) => panMono(clickMono(index, seed), pan),
  boing: ({ pan }) => panMono(boingMono(), pan),
  impact: ({ seed }) => impactStereo(seed),
  whoosh: ({ seed, pan }) => whooshStereo(seed, pan),
  pop: ({ pan }) => panMono(popMono(), pan),
  glitch: ({ seed, pan }) => panMono(glitchMono(seed), pan),
  ding: ({ pan }) => panMono(dingMono(), pan),
  riser: ({ seed, pan }) => panMono(riserMono({ len: 2.0, seed }), pan),
  error: ({ pan }) => panMono(errorHit({ dur: 0.7 }), pan),
  tvoff: ({ seed, pan }) => panMono(tvoffMono(seed), pan),
};

// Fixed trims so that gain 1 gives a sensible level per sound (peaks about -1 to -7 dBFS).
const TRIM = { impact: 0.6, glitch: 0.6, ding: 0.8 };

// Render one SFX. Returns stereo {l, r}.
export function renderSfx(name, { gain = 1, pan = 0, index = 0, seed = 1 } = {}) {
  const build = BUILDERS[name];
  if (!build) throw new Error(`renderSfx: unknown sfx '${name}' (have: ${SFX_NAMES.join(', ')})`);
  const s = build({ index, seed, pan: clamp(pan, -1, 1) });
  const g = gain * (TRIM[name] ?? 1);
  if (g !== 1) {
    for (let i = 0; i < s.l.length; i++) {
      s.l[i] *= g;
      s.r[i] *= g;
    }
  }
  return s;
}
