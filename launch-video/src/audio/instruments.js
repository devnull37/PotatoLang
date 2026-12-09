// src/audio/instruments.js
// Musical voices built from the synth.js primitives. Every function returns a MONO Float32Array
// at 48 kHz (pan and sends are applied by the caller, see score.js and sfx.js).
// Filter sweeps accept either a plain cut-off (cut0/cut1 with an exponential tau) or cutAt:
// a function of absolute song time (seconds) for automation such as the rising race filter.

import { SR, TAU, osc, noise, filt, adsr, midiToHz, cents, Rng } from './synth.js';

const samples = (sec) => Math.round(sec * SR);

function scaleInPlace(buf, g) {
  if (g !== 1) for (let i = 0; i < buf.length; i++) buf[i] *= g;
  return buf;
}

// Filter-cutoff function of local sample index i. cutAt receives absolute song time.
function cutFn(cutAt, t0, cut0, cut1, cutTau) {
  if (cutAt) return (i) => cutAt(t0 + i / SR);
  return (i) => cut1 + (cut0 - cut1) * Math.exp(-i / SR / cutTau);
}

// ---------------------------------------------------------------- drums

// Four-on-the-floor kick: sine with a fast pitch drop and a short click. Peak is below 1.
export function kick({ gain = 1, hi = 165, lo = 46, pitchTau = 0.038, decay = 0.3, len = 0.55, click = 0.2, seed = 11 } = {}) {
  const n = samples(len);
  const out = new Float32Array(n);
  const rng = new Rng(seed);
  let ph = 0;
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    const f = lo + (hi - lo) * Math.exp(-t / pitchTau);
    ph += (TAU * f) / SR;
    let y = Math.sin(ph) * Math.exp(-t / decay);
    if (t < 0.004) y += click * rng.bipolar() * (1 - t / 0.004);
    out[i] = Math.tanh(y * 1.4);
  }
  return scaleInPlace(out, gain);
}

// Hand clap: three short noise bursts (a flam) into a tail, band-passed around 1.25 kHz.
export function clap({ gain = 1, seed = 5, tail = 0.15 } = {}) {
  const n = samples(0.32);
  const rng = new Rng(seed);
  const raw = new Float32Array(n);
  const hits = [0, 0.0105, 0.0215];
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    let env = 0;
    for (const h of hits) if (t >= h) env += Math.exp(-(t - h) / 0.0065);
    if (t >= hits[2]) env += 0.9 * Math.exp(-(t - hits[2]) / tail);
    raw[i] = rng.bipolar() * env;
  }
  return scaleInPlace(filt(raw, 'bp', 1250, 0.9), gain);
}

// Snare: a noise body with a bright top plus a short triangle-ish tone with a pitch drop.
export function snare({ gain = 1, seed = 9, decay = 0.16, tone = 0.55, len = 0.36, f0 = 190 } = {}) {
  const n = samples(len);
  const rng = new Rng(seed);
  const nz = new Float32Array(n);
  const tn = new Float32Array(n);
  let ph = 0;
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    ph += (TAU * f0 * (1 + 0.35 * Math.exp(-t / 0.025))) / SR;
    tn[i] = Math.sin(ph) * Math.exp(-t / 0.06);
    nz[i] = rng.bipolar() * Math.exp(-t / decay);
  }
  const body = filt(nz, 'hp', 1000, 0.7);
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) out[i] = (body[i] * 0.85 + tn[i] * tone) * gain;
  return out;
}

// Hi-hat: six detuned squares in the 808 style, high-passed. open = longer decay.
const HAT_HZ = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];
export function hat({ gain = 1, open = false, seed = 3 } = {}) {
  const len = open ? 0.36 : 0.07;
  const tau = open ? 0.09 : 0.021;
  const n = samples(len);
  const rng = new Rng(seed);
  const sum = new Float32Array(n);
  for (const f0 of HAT_HZ) {
    const sq = osc(n, { wave: 'square', hz: f0 * (1 + 0.002 * rng.bipolar()), pw: 0.5 });
    for (let i = 0; i < n; i++) sum[i] += sq[i] / 6;
  }
  for (let i = 0; i < n; i++) sum[i] *= Math.exp(-i / SR / tau);
  return scaleInPlace(filt(sum, 'hp', 7000, 0.7), gain);
}

// Sub boom: a sine that drops in pitch. Used for drops and the final hit.
export function boom({ gain = 1, len = 2.0, hi = 64, lo = 27, pitchTau = 0.28, decay = 0.55 } = {}) {
  const n = samples(len);
  const out = new Float32Array(n);
  let ph = 0;
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    ph += (TAU * (lo + (hi - lo) * Math.exp(-t / pitchTau))) / SR;
    out[i] = Math.tanh(Math.sin(ph) * 1.5 * Math.exp(-t / decay));
  }
  return scaleInPlace(out, gain);
}

// Noise burst that sweeps its low-pass from f0 down to f1: the "whump" of an impact.
export function impactNoise({ gain = 1, len = 1.8, seed = 21, f0 = 6000, f1 = 280, sweepTau = 0.32, decay = 0.6 } = {}) {
  const n = samples(len);
  const nz = noise(n, new Rng(seed));
  const lp = filt(nz, 'lp', (i) => f1 + (f0 - f1) * Math.exp(-i / SR / sweepTau), 0.9);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    lp[i] *= Math.min(1, t / 0.002) * Math.exp(-t / decay);
  }
  return scaleInPlace(lp, gain);
}

// Crash-like wash: high-passed noise with a long decay.
export function crash({ gain = 1, len = 3, seed = 33, decay = 1.2 } = {}) {
  const n = samples(len);
  const hp = filt(noise(n, new Rng(seed)), 'hp', 5000, 0.6);
  for (let i = 0; i < n; i++) hp[i] *= Math.min(1, (i / SR) / 0.003) * Math.exp(-i / SR / decay);
  return scaleInPlace(hp, gain);
}

// Riser: a band-pass noise sweep plus a saw whose pitch climbs, with a cubic-ish swell.
// Ends hard at len (4 ms fade) so it can be placed to land exactly on a beat.
export function riser({ gain = 1, len = 2.0, seed = 31, f0 = 260, f1 = 9000, p0 = 110, p1 = 880, noiseAmt = 0.55, toneAmt = 0.28 } = {}) {
  const n = samples(len);
  const nz = noise(n, new Rng(seed));
  const bp = filt(nz, 'bp', (i) => f0 * Math.pow(f1 / f0, i / SR / len), 2.2);
  const hzArr = new Float32Array(n);
  for (let i = 0; i < n; i++) hzArr[i] = p0 * Math.pow(p1 / p0, i / SR / len);
  const tone = filt(osc(n, { wave: 'saw', hz: hzArr }), 'lp', (i) => 600 + 4000 * (i / SR / len), 0.8);
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const u = i / SR / len;
    const fade = Math.min(1, (len - i / SR) / 0.004);
    out[i] = (bp[i] * noiseAmt + tone[i] * toneAmt) * Math.pow(u, 2.2) * fade * gain;
  }
  return out;
}

// ---------------------------------------------------------------- tonal voices

// Warm pad: detuned saws (or any wave) over several notes, slow attack, low-pass.
export function pad({ midis, dur = 2, gain = 1, attack = 0.35, release = 0.9, cut = 1500, cutAt = null, t0 = 0, q = 0.7, detune = [-7, 0, 7], wave = 'saw' } = {}) {
  const n = samples(dur + release);
  const sum = new Float32Array(n);
  const voices = midis.length * detune.length;
  for (const m of midis) {
    for (const d of detune) {
      const o = osc(n, { wave, hz: midiToHz(m) * cents(d) });
      for (let i = 0; i < n; i++) sum[i] += o[i] / voices;
    }
  }
  const env = adsr(n, { a: attack, d: 0.1, s: 1, r: release, gate: dur });
  const f = filt(sum, 'lp', cutAt ? (i) => cutAt(t0 + i / SR) : cut, q);
  for (let i = 0; i < n; i++) f[i] *= env[i] * gain;
  return f;
}

// Funk bass: saw or pulse through a low-pass with a falling filter envelope, plus a sub sine.
export function bass({ midi, dur = 0.24, gain = 1, wave = 'saw', cut0 = 1100, cut1 = 260, cutTau = 0.07, q = 1.1, decay = 0.2, sub = 0.5, t0 = 0, cutAt = null } = {}) {
  const tail = 0.12;
  const n = samples(dur + tail);
  const hz = midiToHz(midi);
  const o = osc(n, { wave, hz, pw: 0.42 });
  const s = osc(n, { wave: 'sine', hz: hz / 2 });
  const f = filt(o, 'lp', cutFn(cutAt, t0, cut0, cut1, cutTau), q);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    const rel = t > dur ? Math.max(0, 1 - (t - dur) / tail) : 1;
    const a = Math.min(1, t / 0.003) * Math.exp(-t / decay) * rel;
    f[i] = (f[i] + s[i] * sub) * a * gain;
  }
  return f;
}

// Chord stab: saw plus square per note, with a fast-closing filter (the funk "chk").
export function stab({ midis, dur = 0.22, gain = 1, cut0 = 4200, cut1 = 900, cutTau = 0.06, decay = 0.13, q = 1.3, t0 = 0, cutAt = null } = {}) {
  const n = samples(dur + 0.25);
  const sum = new Float32Array(n);
  for (const m of midis) {
    const hz = midiToHz(m);
    const a = osc(n, { wave: 'saw', hz: hz * cents(-5) });
    const b = osc(n, { wave: 'square', hz: hz * cents(5), pw: 0.5 });
    for (let i = 0; i < n; i++) sum[i] += (a[i] * 0.6 + b[i] * 0.4) / midis.length;
  }
  const f = filt(sum, 'lp', cutFn(cutAt, t0, cut0, cut1, cutTau), q);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    f[i] *= Math.min(1, t / 0.002) * Math.exp(-t / decay) * gain;
  }
  return f;
}

// Pluck: a triangle or pulse with an exponential decay. Short decay = muted pluck.
export function pluck({ midi, dur = 0.2, gain = 1, wave = 'tri', decay = 0.16, cut = 3000, pw = 0.5, q = 0.7, t0 = 0, cutAt = null } = {}) {
  const n = samples(dur + 3 * decay);
  const hz = midiToHz(midi);
  const o = osc(n, { wave, hz, pw });
  const f = filt(o, 'lp', cutAt ? (i) => cutAt(t0 + i / SR) : cut, q);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    f[i] *= Math.min(1, t / 0.002) * Math.exp(-t / decay) * gain;
  }
  return f;
}

// Lead hook voice: saw plus a detuned pulse, gentle vibrato after the attack, bright low-pass.
export function lead({ midi, dur = 0.2, gain = 1, cut0 = 1500, cut1 = 4200, cutTau = 0.12, vib = 0.0035, vibRate = 5.2, t0 = 0, cutAt = null } = {}) {
  const n = samples(dur + 0.1);
  const hz0 = midiToHz(midi);
  const hzArr = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    const ramp = Math.min(1, Math.max(0, (t - 0.08) / 0.25));
    hzArr[i] = hz0 * (1 + vib * ramp * Math.sin(TAU * vibRate * t));
  }
  const saw = osc(n, { wave: 'saw', hz: hzArr });
  const pulseHz = new Float32Array(n);
  const detuneRatio = cents(7);
  for (let i = 0; i < n; i++) pulseHz[i] = hzArr[i] * detuneRatio;
  const pulse = osc(n, { wave: 'square', hz: pulseHz, pw: 0.42 });
  const mix = new Float32Array(n);
  for (let i = 0; i < n; i++) mix[i] = saw[i] * 0.55 + pulse[i] * 0.35;
  const f = filt(mix, 'lp', cutFn(cutAt, t0, cut0, cut1, cutTau), 0.9);
  const env = adsr(n, { a: 0.006, d: 0.08, s: 0.85, r: 0.05, gate: dur });
  for (let i = 0; i < n; i++) f[i] *= env[i] * gain;
  return f;
}

// Error hit: three detuned minor-triad notes (out of tune on purpose) and a low buzz.
export function errorHit({ gain = 1, midis = [57, 60, 64], detune = [-35, 25, -20], dur = 0.7 } = {}) {
  const n = samples(dur);
  const sum = new Float32Array(n);
  for (let k = 0; k < midis.length; k++) {
    const o = osc(n, { wave: 'saw', hz: midiToHz(midis[k]) * cents(detune[k]) });
    for (let i = 0; i < n; i++) sum[i] += o[i] / midis.length;
  }
  const body = filt(sum, 'lp', (i) => 700 + 1400 * Math.exp(-i / SR / 0.25), 0.9);
  const buzz = osc(n, { wave: 'square', hz: 58, pw: 0.45 });
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    const env = Math.min(1, t / 0.002) * Math.exp(-t / 0.22);
    out[i] = (body[i] * env * 0.8 + buzz[i] * Math.exp(-t / 0.3) * 0.35) * gain;
  }
  return out;
}
