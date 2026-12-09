// src/audio/synth.js
// Deterministic offline synth engine: DSP primitives only, no musical content.
// Plain JS, Float32Array buffers, 48 kHz by default. Nothing here reads a clock or
// Math.random(): the same inputs always give the same samples.
//
// Contents
//   helpers        secToSamples, midiToHz, cents, dbToGain, Rng (xorshift32), hash01
//   buffers        stereo(), addMono(), addStereo(), panGains()
//   oscillators    osc(): sine, tri, saw and square (polyBLEP), per-sample frequency allowed
//   noise, env     noise(), expEnv(), adsr()
//   filters        Biquad (RBJ lp/hp/bp), filt(): sweepable (fc as number, array or fn)
//   effects        pingPong() stereo feedback delay, freeverb() (Schroeder/Freeverb),
//                  crush() bit + sample-rate reduction, stutter(), softClip(), limiter(),
//                  dcBlock(), envFollower() (sidechain source)

export const SR = 48000;
export const TAU = Math.PI * 2;

export const secToSamples = (s, sr = SR) => Math.round(s * sr);
export const midiToHz = (m) => 440 * Math.pow(2, (m - 69) / 12);
export const cents = (c) => Math.pow(2, c / 1200);
export const dbToGain = (db) => Math.pow(10, db / 20);
export const gainToDb = (g) => 20 * Math.log10(Math.max(g, 1e-12));
export const clamp = (x, a, b) => (x < a ? a : x > b ? b : x);
export const lerp = (a, b, t) => a + (b - a) * t;

// Seeded PRNG (xorshift32). next() is in [0, 1), bipolar() is in [-1, 1).
export class Rng {
  constructor(seed = 1) {
    this.s = seed >>> 0 || 0x9e3779b9;
  }
  next() {
    let x = this.s;
    x ^= x << 13;
    x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5;
    x >>>= 0;
    this.s = x;
    return x / 4294967296;
  }
  bipolar() {
    return this.next() * 2 - 1;
  }
}

// Integer hash to [0, 1). Used for per-cue pitch variation.
export function hash01(n) {
  let x = (n | 0) ^ 0x5bd1e995;
  x = Math.imul(x ^ (x >>> 16), 0x85ebca6b);
  x = Math.imul(x ^ (x >>> 13), 0xc2b2ae35);
  x ^= x >>> 16;
  return (x >>> 0) / 4294967296;
}

// ---------------------------------------------------------------- buffers

export function stereo(n) {
  return { l: new Float32Array(n), r: new Float32Array(n) };
}

// Add a mono source into a mono destination. `at` may be negative (the head is cut).
export function addMono(dst, src, at = 0, gain = 1) {
  const i0 = Math.max(0, -at);
  for (let i = i0; i < src.length; i++) {
    const j = at + i;
    if (j >= dst.length) break;
    dst[j] += src[i] * gain;
  }
}

// Add a stereo source ({l, r}) into a stereo destination with optional extra gains.
export function addStereo(dst, src, at = 0, gl = 1, gr = 1) {
  const i0 = Math.max(0, -at);
  for (let i = i0; i < src.l.length; i++) {
    const j = at + i;
    if (j >= dst.l.length) break;
    dst.l[j] += src.l[i] * gl;
    dst.r[j] += src.r[i] * gr;
  }
}

// Constant-power pan. pan in [-1, 1]: -1 hard left, 0 centre, +1 hard right.
export function panGains(pan = 0) {
  const a = ((clamp(pan, -1, 1) + 1) * Math.PI) / 4;
  return [Math.cos(a), Math.sin(a)];
}

// ---------------------------------------------------------------- oscillators

// PolyBLEP residual for a discontinuity at phase 0 (dt = frequency / sample rate).
export function polyBlep(t, dt) {
  if (t < dt) {
    const x = t / dt;
    return x + x - x * x - 1;
  }
  if (t > 1 - dt) {
    const x = (t - 1) / dt;
    return x * x + x + x + 1;
  }
  return 0;
}

// Oscillator. hz is a number or a Float32Array with one frequency per sample.
// wave: 'sine' | 'tri' | 'saw' | 'square' (saw and square are band-limited with polyBLEP).
// pw is the square duty cycle (0..1). phase is in cycles.
export function osc(n, { wave = 'sine', hz = 440, sr = SR, phase = 0, pw = 0.5 } = {}) {
  const out = new Float32Array(n);
  const perSample = typeof hz !== 'number';
  let ph = phase - Math.floor(phase);
  for (let i = 0; i < n; i++) {
    const f = perSample ? hz[i] : hz;
    const dt = Math.min(0.5, Math.abs(f) / sr);
    let y;
    switch (wave) {
      case 'sine':
        y = Math.sin(TAU * ph);
        break;
      case 'tri':
        y = 4 * Math.abs(ph - 0.5) - 1;
        break;
      case 'saw':
        y = 2 * ph - 1 - polyBlep(ph, dt);
        break;
      case 'square':
        y = (ph < pw ? 1 : -1) + polyBlep(ph, dt) - polyBlep((ph - pw + 1) % 1, dt);
        break;
      default:
        throw new Error(`osc: unknown wave ${wave}`);
    }
    out[i] = y;
    ph += f / sr;
    ph -= Math.floor(ph);
  }
  return out;
}

// ---------------------------------------------------------------- noise and envelopes

export function noise(n, rng) {
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) out[i] = rng.bipolar();
  return out;
}

// exp(-t / tau) with an optional linear attack (seconds).
export function expEnv(n, tau, { sr = SR, attack = 0 } = {}) {
  const out = new Float32Array(n);
  const a = attack * sr;
  for (let i = 0; i < n; i++) {
    const att = a > 0 ? Math.min(1, i / a) : 1;
    out[i] = att * Math.exp(-i / sr / tau);
  }
  return out;
}

// ADSR with an exponential decay towards the sustain level and a linear release.
// gate = seconds until note-off; the release runs for `r` seconds after it.
// Returns n samples (callers pick n = (gate + r) * sr, or longer).
export function adsr(n, { sr = SR, a = 0.005, d = 0.1, s = 0.7, r = 0.1, gate = Infinity } = {}) {
  const out = new Float32Array(n);
  const aN = Math.max(1, a * sr);
  const dN = Math.max(1, d * sr);
  const gateN = gate === Infinity ? n : Math.min(n, Math.round(gate * sr));
  const rN = Math.max(1, r * sr);
  let level = 0;
  let relFrom = 0;
  for (let i = 0; i < n; i++) {
    if (i < gateN) {
      if (i < aN) level = i / aN;
      else level = s + (1 - s) * Math.exp(-(i - aN) / dN);
      relFrom = level;
    } else {
      const k = (i - gateN) / rN;
      level = relFrom * Math.max(0, 1 - k);
    }
    out[i] = level;
  }
  return out;
}

// ---------------------------------------------------------------- filters

// RBJ cookbook biquad, one channel. Types: 'lp', 'hp', 'bp' (constant 0 dB peak gain).
export class Biquad {
  constructor() {
    this.b0 = 1;
    this.b1 = 0;
    this.b2 = 0;
    this.a1 = 0;
    this.a2 = 0;
    this.x1 = 0;
    this.x2 = 0;
    this.y1 = 0;
    this.y2 = 0;
  }
  set(type, fc, q = 0.707, sr = SR) {
    const f = clamp(fc, 12, sr * 0.45);
    const w = (TAU * f) / sr;
    const cw = Math.cos(w);
    const sw = Math.sin(w);
    const alpha = sw / (2 * Math.max(0.05, q));
    let b0;
    let b1;
    let b2;
    if (type === 'lp') {
      b0 = (1 - cw) / 2;
      b1 = 1 - cw;
      b2 = (1 - cw) / 2;
    } else if (type === 'hp') {
      b0 = (1 + cw) / 2;
      b1 = -(1 + cw);
      b2 = (1 + cw) / 2;
    } else if (type === 'bp') {
      b0 = alpha;
      b1 = 0;
      b2 = -alpha;
    } else {
      throw new Error(`Biquad: unknown type ${type}`);
    }
    const a0 = 1 + alpha;
    this.b0 = b0 / a0;
    this.b1 = b1 / a0;
    this.b2 = b2 / a0;
    this.a1 = (-2 * cw) / a0;
    this.a2 = (1 - alpha) / a0;
    return this;
  }
  tick(x) {
    const y = this.b0 * x + this.b1 * this.x1 + this.b2 * this.x2 - this.a1 * this.y1 - this.a2 * this.y2;
    this.x2 = this.x1;
    this.x1 = x;
    this.y2 = this.y1;
    this.y1 = y;
    return y;
  }
}

// Filter a whole buffer. fc: number, Float32Array (Hz per sample) or fn(i) -> Hz.
// Coefficients are refreshed every `hop` samples, which is smooth enough for sweeps.
export function filt(x, type, fc, q = 0.707, { sr = SR, hop = 16 } = {}) {
  const n = x.length;
  const y = new Float32Array(n);
  const fcAt =
    typeof fc === 'number' ? () => fc : fc instanceof Float32Array ? (i) => fc[i] : fc;
  const bq = new Biquad();
  bq.set(type, fcAt(0), q, sr);
  for (let i = 0; i < n; i++) {
    if (i % hop === 0 && i > 0 && typeof fc !== 'number') bq.set(type, fcAt(i), q, sr);
    y[i] = bq.tick(x[i]);
  }
  return y;
}

// ---------------------------------------------------------------- effects

// Stereo ping-pong feedback delay. delay is in samples. Returns wet {l, r} of length
// input + tail. The feedback path is damped by a one-pole low-pass at `lp` Hz.
export function pingPong(inL, inR, { delay, fb = 0.4, lp = 5000, tail = 0, sr = SR }) {
  const n = inL.length;
  const total = n + tail;
  const outL = new Float32Array(total);
  const outR = new Float32Array(total);
  const bufL = new Float32Array(delay);
  const bufR = new Float32Array(delay);
  const a = 1 - Math.exp((-TAU * lp) / sr);
  let idx = 0;
  let lpL = 0;
  let lpR = 0;
  for (let i = 0; i < total; i++) {
    const yL = bufL[idx];
    const yR = bufR[idx];
    outL[i] = yL;
    outR[i] = yR;
    lpL += a * (yR * fb - lpL);
    lpR += a * (yL * fb - lpR);
    bufL[idx] = (i < n ? inL[i] : 0) + lpL;
    bufR[idx] = (i < n ? inR[i] : 0) + lpR;
    idx = (idx + 1) % delay;
  }
  return { l: outL, r: outR };
}

// Freeverb (Jezar's Schroeder-style reverb: 8 damped combs + 4 allpasses per channel).
// Tunings are scaled from 44.1 kHz to sr. room 0..1 (decay), damp 0..1 (HF absorption).
// Returns wet {l, r} of length input + tail.
const COMB_TUNING = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const AP_TUNING = [556, 441, 341, 225];
export function freeverb(inL, inR, { room = 0.85, damp = 0.3, width = 1, gain = 1, tail = 0, sr = SR } = {}) {
  const n = inL.length;
  const total = n + tail;
  const outL = new Float32Array(total);
  const outR = new Float32Array(total);
  const sc = sr / 44100;
  const fb = room * 0.28 + 0.7;
  const dp = damp * 0.4;
  const spread = Math.round(23 * sc);
  const mk = (len) => ({ buf: new Float32Array(len), i: 0, st: 0 });
  const combL = COMB_TUNING.map((c) => mk(Math.round(c * sc)));
  const combR = COMB_TUNING.map((c) => mk(Math.round(c * sc) + spread));
  const apL = AP_TUNING.map((c) => mk(Math.round(c * sc)));
  const apR = AP_TUNING.map((c) => mk(Math.round(c * sc) + spread));
  const w1 = gain * (width / 2 + 0.5);
  const w2 = (gain * (1 - width)) / 2;
  for (let i = 0; i < total; i++) {
    const inp = i < n ? (inL[i] + inR[i]) * 0.015 : 0;
    let oL = 0;
    let oR = 0;
    for (let k = 0; k < 8; k++) {
      const cl = combL[k];
      let y = cl.buf[cl.i];
      cl.st = y * (1 - dp) + cl.st * dp;
      cl.buf[cl.i] = inp + cl.st * fb;
      cl.i = (cl.i + 1) % cl.buf.length;
      oL += y;
      const cr = combR[k];
      y = cr.buf[cr.i];
      cr.st = y * (1 - dp) + cr.st * dp;
      cr.buf[cr.i] = inp + cr.st * fb;
      cr.i = (cr.i + 1) % cr.buf.length;
      oR += y;
    }
    for (let k = 0; k < 4; k++) {
      const al = apL[k];
      let bo = al.buf[al.i];
      let y = -oL + bo;
      al.buf[al.i] = oL + bo * 0.5;
      al.i = (al.i + 1) % al.buf.length;
      oL = y;
      const ar = apR[k];
      bo = ar.buf[ar.i];
      y = -oR + bo;
      ar.buf[ar.i] = oR + bo * 0.5;
      ar.i = (ar.i + 1) % ar.buf.length;
      oR = y;
    }
    outL[i] = oL * w1 + oR * w2;
    outR[i] = oR * w1 + oL * w2;
  }
  return { l: outL, r: outR };
}

// Bit crush (amplitude quantisation to `bits`) plus sample-rate reduction (hold every `div`).
export function crush(x, { bits = 8, div = 1 } = {}) {
  const y = new Float32Array(x.length);
  const levels = Math.pow(2, bits - 1);
  const d = Math.max(1, Math.round(div));
  let hold = 0;
  for (let i = 0; i < x.length; i++) {
    if (i % d === 0) hold = Math.round(x[i] * levels) / levels;
    y[i] = hold;
  }
  return y;
}

// Stutter edit in place: repeat the first `slice` samples of [start, start + len) across the window.
export function stutter(buf, start, len, slice) {
  const s = Math.max(1, Math.round(slice));
  const src = buf.slice(start, start + s);
  const end = Math.min(buf.length, start + len);
  for (let i = start; i < end; i++) buf[i] = src[(i - start) % s];
}

// Soft clip: linear below `knee`, then a tanh curve that reaches exactly 1.0 at infinity.
export function softClip(x, knee = 0.75) {
  const a = Math.abs(x);
  if (a <= knee) return x;
  const v = knee + (1 - knee) * Math.tanh((a - knee) / (1 - knee));
  return x < 0 ? -v : v;
}

// One-pole DC blocker (about 8 Hz at R = 0.999 and 48 kHz). Returns a new buffer.
export function dcBlock(x, R = 0.999) {
  const y = new Float32Array(x.length);
  let x1 = 0;
  let y1 = 0;
  for (let i = 0; i < x.length; i++) {
    const v = x[i] - x1 + R * y1;
    x1 = x[i];
    y1 = v;
    y[i] = v;
  }
  return y;
}

// Peak follower with attack and release (seconds). Used as the sidechain source.
export function envFollower(x, { attack = 0.002, release = 0.12, sr = SR } = {}) {
  const out = new Float32Array(x.length);
  const a = Math.exp(-1 / (attack * sr));
  const r = Math.exp(-1 / (release * sr));
  let e = 0;
  for (let i = 0; i < x.length; i++) {
    const v = Math.abs(x[i]);
    e = v > e ? a * e + (1 - a) * v : r * e + (1 - r) * v;
    out[i] = e;
  }
  return out;
}

// 16-tap windowed-sinc interpolator for true-peak estimates at 1/4, 1/2 and 3/4 of a sample.
const TP_PHASES = [0.25, 0.5, 0.75].map((ph) => {
  const h = new Float64Array(16);
  let sum = 0;
  for (let k = 0; k < 16; k++) {
    const x = k - 7 - ph; // distance from the fractional point to sample (k - 7)
    const s = Math.abs(x) < 1e-9 ? 1 : Math.sin(Math.PI * x) / (Math.PI * x);
    h[k] = s * (0.5 + 0.5 * Math.cos((Math.PI * x) / 8.5));
    sum += h[k];
  }
  for (let k = 0; k < 16; k++) h[k] /= sum;
  return h;
});

// out[i] = max(out[i], |x[i]|, |x at i+1/4|, |x at i+1/2|, |x at i+3/4|). Estimates the true peak.
export function truePeakEnv(x, out) {
  const n = x.length;
  const P = new Float32Array(n + 16);
  P.set(x, 8);
  for (let i = 0; i < n; i++) {
    let best = out[i];
    const a = Math.abs(x[i]);
    if (a > best) best = a;
    for (let p = 0; p < 3; p++) {
      const h = TP_PHASES[p];
      let y = 0;
      for (let k = 0; k < 16; k++) y += P[i + 1 + k] * h[k];
      const v = Math.abs(y);
      if (v > best) best = v;
    }
    out[i] = best;
  }
  return out;
}

// Stereo-linked lookahead limiter. ceiling is linear (0.8128 = -1.8 dBFS). Gain drops
// `lookahead` seconds before a peak (so the peak is never clipped), recovers with `release`.
// The applied gain never exceeds the required gain, so |output| <= ceiling holds sample by sample.
// truePeak: detect peaks with the 4x-oversampled estimate, so the ceiling also bounds the
// inter-sample peaks (the ffmpeg true-peak measure).
export function limiter(l, r, { ceiling = 0.8128, lookahead = 0.004, release = 0.15, sr = SR, truePeak = false } = {}) {
  const n = l.length;
  const L = Math.max(1, Math.round(lookahead * sr));
  const pk = new Float32Array(n);
  if (truePeak) {
    truePeakEnv(l, pk);
    truePeakEnv(r, pk);
  } else {
    for (let i = 0; i < n; i++) pk[i] = Math.max(Math.abs(l[i]), Math.abs(r[i]));
  }
  const req = new Float32Array(n);
  for (let i = 0; i < n; i++) req[i] = pk[i] > ceiling ? ceiling / pk[i] : 1;
  // Windowed minimum over [i, i + L]: only the samples below 1 need work.
  const minG = new Float32Array(n).fill(1);
  for (let i = 0; i < n; i++) {
    const g = req[i];
    if (g >= 1) continue;
    const j0 = Math.max(0, i - L);
    for (let j = j0; j <= i; j++) if (g < minG[j]) minG[j] = g;
  }
  const attackCoef = 0.2;
  const relCoef = 1 - Math.exp(-1 / (release * sr));
  const outL = new Float32Array(n);
  const outR = new Float32Array(n);
  let g = 1;
  for (let i = 0; i < n; i++) {
    const target = minG[i];
    if (target < g) g += (target - g) * attackCoef;
    else g += (target - g) * relCoef;
    if (g > req[i]) g = req[i];
    outL[i] = l[i] * g;
    outR[i] = r[i] * g;
  }
  return { l: outL, r: outR };
}
