// src/audio/score.js
// The 72 s score: 36 bars at 120 BPM in A minor (bright, playful electro-funk with a chiptune
// breakdown). Every musical event is placed on the 16th-note grid (0.125 s), so all hits land
// on exact sample positions at 48 kHz.
//
// Bus structure (see Mix below)
//   D   drums and FX (kick, clap, snare, hats, boom, riser, impacts): never ducked
//   M   music (bass, pads, stabs, lead, arps): ducked by the kick (sidechain)
//   revD / revM   reverb sends; revM is ducked too
//   dly  delay send (music only, ducked)
// The kick stem drives the sidechain envelope. Reverb is one Freeverb, delay one ping-pong.
// The glitch section ends with a tape stop (varispeed to silence) from 47.0 to 48.0 s.
//
// renderScore({ seconds }) returns stereo { l, r } as Float32Array at 48 kHz.

import { SR, stereo, pingPong, freeverb, envFollower, crush, clamp } from './synth.js';
import * as I from './instruments.js';

export const DURATION = 72;
const STEP = 0.125; // 16th note at 120 BPM
const BAR = 2; // seconds per bar (4/4 at 120 BPM)
const at = (bar, step = 0) => bar * BAR + step * STEP; // seconds on the global timeline
const DELAY_SAMPLES = 18000; // dotted 8th at 120 BPM (0.375 s)
const REV_GAIN = 1.0;
const DUCK_DEPTH = 0.62;

// Section map for the README and the analyser. Times are seconds.
export const SECTIONS = [
  { name: 'intro', bars: [0, 4], t: [0, 8], what: 'warm pad, plucked arp with a slowly opening filter, soft hats from bar 2, riser 6.0 to 8.0' },
  { name: 'drop', bars: [4, 8], t: [8, 16], what: 'DROP at 8.0: sub boom and noise burst, four-on-the-floor, claps, open hats, bouncy bass, hook' },
  { name: 'groove', bars: [8, 14], t: [16, 28], what: 'groove with hook answers and fills at bars 7 and 11' },
  { name: 'breakdown', bars: [14, 18], t: [28, 36], what: 'half-time, big snare on 3, filtered bass, muted hook, error stab at 30.0' },
  { name: 'build', bars: [18, 20], t: [36, 40], what: 'snare crescendo and riser into the glitch at 40.0' },
  { name: 'glitch', bars: [20, 24], t: [40, 48], what: 'square-wave arps, bit-crushed drums, stutter edits at 43.0 and 45.5, tape stop 47.0 to 48.0' },
  { name: 'race', bars: [24, 28], t: [48, 56], what: '16th hats, driving bass, rising filter, riser 52.0 to 56.0' },
  { name: 'final-groove', bars: [28, 32], t: [56, 64], what: 'full groove with hook, impact at 56.0' },
  { name: 'ring-out', bars: [32, 36], t: [64, 72], what: 'final hit at 64.0 (A major, boom, crash), pad ring-out, mastering fade from 66.5' },
];

// ---------------------------------------------------------------- musical material

// Chords: root (bass, MIDI), pad voicing, stab voicing, arp tones.
const CH = {
  Am: { root: 45, pad: [57, 60, 64, 69], stab: [60, 64, 69], arp: [57, 64, 69, 72] },
  F: { root: 41, pad: [53, 57, 60, 65], stab: [60, 65, 69], arp: [53, 60, 65, 69] },
  C: { root: 36, pad: [48, 55, 60, 64], stab: [60, 64, 67], arp: [48, 55, 60, 64] },
  G: { root: 43, pad: [55, 59, 62, 67], stab: [59, 62, 67], arp: [55, 59, 62, 67] },
  A: { root: 45, pad: [57, 61, 64, 69], stab: [61, 64, 69], arp: [57, 61, 64, 69] },
};
const PROG_MAIN = ['Am', 'F', 'C', 'G']; // one chord per bar, 8 s loop
const PROG_BREAK = ['F', 'C', 'G', 'Am']; // breakdown, bars 14 to 17

// Lead hook, 2 bars = 32 sixteenths: [step, MIDI, length in steps]. Call and answer.
const HOOK_CALL = [
  [0, 76, 2], [2, 79, 2], [4, 81, 4], [8, 76, 2], [10, 74, 2], [12, 72, 2], [14, 74, 2],
  [16, 69, 2], [18, 72, 2], [20, 76, 4], [24, 79, 2], [26, 76, 2], [28, 69, 4],
];
const HOOK_ANSWER = [
  [0, 76, 2], [2, 79, 2], [4, 81, 4], [8, 76, 2], [10, 74, 2], [12, 72, 2], [14, 74, 2],
  [16, 74, 2], [18, 76, 2], [20, 79, 4], [24, 81, 2], [26, 79, 2], [28, 76, 4],
];

// Bass patterns per bar: [step, semitones above the chord root, length in steps].
const BASS_A = [[0, 0, 2], [2, 12, 1], [3, 0, 1], [4, 0, 2], [6, 7, 1], [7, 0, 1], [8, 0, 2], [10, 12, 1], [11, 0, 1], [12, 7, 2], [14, 0, 1], [15, 12, 1]];
const BASS_B = [[0, 0, 2], [3, 12, 1], [4, 0, 2], [7, 7, 1], [8, 0, 2], [10, 12, 1], [11, 0, 1], [12, 7, 2], [15, 12, 1]];
const BASS_HALF = [[0, 0, 6], [8, 0, 4], [14, 7, 2]];

// Arp order over a chord: up and down with an octave.
function arpTone(c, k) {
  const a = c.arp;
  const seq = [a[0], a[2], a[1], a[3], a[0] + 12, a[2] + 12, a[1] + 12, a[3] + 12];
  return seq[((k % 8) + 8) % 8];
}

// ---------------------------------------------------------------- mixer

class Mix {
  constructor(n) {
    this.n = n;
    this.D = stereo(n);
    this.M = stereo(n);
    this.revD = stereo(n);
    this.revM = stereo(n);
    this.dly = stereo(n);
    this.kick = new Float32Array(n);
  }

  // Place a mono source at time t (seconds). Options: gain, pan (-1..1), rev, dly, kick (stem flag).
  put(bus, src, t, o = {}) {
    const at0 = Math.round(t * SR);
    const g = o.gain ?? 1;
    const a = ((clamp(o.pan ?? 0, -1, 1) + 1) * Math.PI) / 4;
    const gl = Math.cos(a);
    const gr = Math.sin(a);
    const dst = bus === 'D' ? this.D : this.M;
    const rvDst = bus === 'D' ? this.revD : this.revM;
    const rv = o.rev ?? 0;
    const dl = bus === 'M' ? o.dly ?? 0 : 0;
    const isKick = o.kick === true;
    const i0 = Math.max(0, -at0);
    for (let i = i0; i < src.length; i++) {
      const j = at0 + i;
      if (j >= this.n) break;
      const v = src[i] * g;
      dst.l[j] += v * gl;
      dst.r[j] += v * gr;
      if (rv) {
        rvDst.l[j] += v * rv * gl;
        rvDst.r[j] += v * rv * gr;
      }
      if (dl) {
        this.dly.l[j] += v * dl * gl;
        this.dly.r[j] += v * dl * gr;
      }
      if (isKick) this.kick[j] += v;
    }
  }

  // Sidechain, delay, reverb and the bus sum. Returns stereo of length n.
  // With keepStems, the returned object also carries the separate buses (for analysis).
  finish(keepStems = false) {
    const n = this.n;
    const env = envFollower(this.kick, { attack: 0.001, release: 0.14 });
    const duck = new Float32Array(n);
    for (let j = 0; j < n; j++) duck[j] = 1 - DUCK_DEPTH * Math.min(1, env[j]);

    const dlyL = new Float32Array(n);
    const dlyR = new Float32Array(n);
    const revL = new Float32Array(n);
    const revR = new Float32Array(n);
    for (let j = 0; j < n; j++) {
      const d = duck[j];
      dlyL[j] = this.dly.l[j] * d;
      dlyR[j] = this.dly.r[j] * d;
      revL[j] = this.revM.l[j] * d + this.revD.l[j];
      revR[j] = this.revM.r[j] * d + this.revD.r[j];
    }
    const dl = pingPong(dlyL, dlyR, { delay: DELAY_SAMPLES, fb: 0.42, lp: 4500 });
    const rv = freeverb(revL, revR, { room: 0.88, damp: 0.3, width: 1, gain: REV_GAIN });

    const out = stereo(n);
    for (let j = 0; j < n; j++) {
      const d = duck[j];
      out.l[j] = this.D.l[j] + this.M.l[j] * d + dl.l[j] + rv.l[j];
      out.r[j] = this.D.r[j] + this.M.r[j] * d + dl.r[j] + rv.r[j];
    }
    tapeStop(out.l, out.r, 47, 48);
    if (keepStems) {
      out.stems = { D: this.D, M: this.M, dly: dl, rev: rv, duck };
    }
    return out;
  }
}

// Tape stop: varispeed from full speed to zero between t0 and t1, with a matching fade.
// Read position follows rate (1 - u)^2, so the read head advances 1/3 s in total.
function tapeStop(l, r, t0, t1) {
  const a = Math.round(t0 * SR);
  const len = Math.round(t1 * SR) - a;
  const readLen = Math.ceil(SR / 3) + 4;
  const srcL = l.slice(a, a + readLen);
  const srcR = r.slice(a, a + readLen);
  for (let i = 0; i < len; i++) {
    const u = i / len;
    const pos = ((1 - Math.pow(1 - u, 3)) / 3) * SR;
    const i0 = Math.floor(pos);
    const f = pos - i0;
    const g = Math.pow(1 - u, 2);
    l[a + i] = g * (srcL[i0] * (1 - f) + srcL[i0 + 1] * f);
    r[a + i] = g * (srcR[i0] * (1 - f) + srcR[i0 + 1] * f);
  }
}

// ---------------------------------------------------------------- building blocks

function grooveBar(mx, V, b, o = {}) {
  const c = CH[PROG_MAIN[b % 4]];
  const lvl = o.level ?? 1;
  // drums: four on the floor, claps on 2 and 4, open hats on the offbeats
  for (const s of [0, 4, 8, 12]) mx.put('D', V.kick, at(b, s), { kick: true, gain: lvl });
  for (const s of [4, 12]) mx.put('D', V.clap, at(b, s), { gain: 0.9 * lvl, rev: 0.22 });
  [2, 6, 10, 14].forEach((s, k) =>
    mx.put('D', V.hatO, at(b, s), { gain: lvl * (k % 2 ? 0.8 : 1), pan: k % 2 ? 0.25 : -0.25, rev: 0.05 }),
  );
  if (o.ghost) {
    for (let s = 1; s < 16; s += 2) mx.put('D', V.hatC, at(b, s), { gain: 0.7 * lvl, pan: s % 4 === 1 ? -0.2 : 0.2 });
  }
  // bass
  const bassPat = o.bass ?? BASS_A;
  for (const [s, off, len] of bassPat) {
    mx.put('M', I.bass({ midi: c.root + off, dur: len * STEP, gain: 0.85 * lvl, cut0: o.bassCut0 ?? 1100, cut1: 260, decay: 0.2 }), at(b, s));
  }
  // chord stabs on the offbeats
  if (o.stab) {
    [2, 6, 10, 14].forEach((s, k) =>
      mx.put('M', I.stab({ midis: c.stab, dur: 0.2, gain: o.stab * lvl }), at(b, s), { pan: k % 2 ? 0.2 : -0.2, rev: 0.25, dly: 0.1 }),
    );
  }
  if (o.pad) mx.put('M', I.pad({ midis: c.pad, dur: 2, gain: o.pad * lvl, cut: 1700 }), at(b, 0), { rev: 0.55 });
}

// Hook phrase over 2 bars (32 sixteenths) starting at bar b0.
function hookPhrase(mx, b0, pattern, o = {}) {
  for (const [s, midi, len] of pattern) {
    const b = b0 + Math.floor(s / 16);
    const st = s % 16;
    const dur = len * STEP - 0.02;
    const m = midi + (o.oct ?? 0);
    if (o.muted) {
      mx.put('M', I.pluck({ midi: m, dur, wave: 'tri', decay: 0.09, cut: 1900, gain: o.gain ?? 0.5 }), at(b, st), { pan: o.pan ?? 0, rev: o.rev ?? 0, dly: 0.2 });
    } else {
      mx.put('M', I.lead({ midi: m, dur, gain: o.gain ?? 0.5, cut0: 1600, cut1: 4800, cutTau: 0.12 }), at(b, st), { pan: o.pan ?? 0, rev: o.rev ?? 0.3, dly: 0.35 });
    }
  }
}

// Snare roll over steps 8..15 of bar b, crescendo.
function fill(mx, V, b, vel) {
  for (let s = 8; s < 16; s++) mx.put('D', V.snare, at(b, s), { gain: vel * (0.35 + (0.65 * (s - 8)) / 7), rev: 0.2 });
}

// Stutter edit: `count` short square ticks spaced `slice` seconds apart, starting at t0.
function stutterEdit(mx, t0, dur, slice, midi) {
  const count = Math.round(dur / slice);
  for (let k = 0; k < count; k++) {
    mx.put('M', I.pluck({ midi, dur: 0.06, wave: 'square', pw: 0.5, decay: 0.035, cut: 6000, gain: 0.5 * (1 - (0.5 * k) / count) }), t0 + k * slice, { dly: 0.2, pan: k % 2 ? 0.3 : -0.3 });
  }
}

// ---------------------------------------------------------------- sections

function sectionIntro(mx, V) {
  // Filter opens from 350 Hz to 9 kHz across the 8 s intro (absolute time).
  const introCut = (t) => 350 * Math.pow(9000 / 350, clamp(t / 8, 0, 1));
  for (let b = 0; b < 4; b++) {
    const c = CH[PROG_MAIN[b]];
    mx.put('M', I.pad({ midis: c.pad, dur: 2, gain: 0.55, cut: 900, attack: 0.6, release: 1.0 }), at(b, 0), { rev: 0.7 });
    for (let k = 0; k < 8; k++) {
      const s = k * 2;
      const idx = b * 8 + k;
      mx.put('M', I.pluck({ midi: arpTone(c, idx), dur: 0.2, wave: 'tri', decay: 0.16, gain: 0.5, cutAt: introCut, t0: at(b, s) }), at(b, s), {
        dly: 0.5,
        rev: 0.25,
        pan: k % 2 ? 0.35 : -0.35,
      });
    }
    if (b >= 2) {
      for (const s of [2, 6, 10, 14]) mx.put('D', V.hatSoft, at(b, s), { gain: 0.9, pan: s % 4 === 2 ? -0.25 : 0.25 });
    }
  }
  mx.put('D', V.riser, at(3, 0), { rev: 0.25 }); // 6.0 to 8.0
}

function sectionDrop(mx, V) {
  mx.put('D', I.boom({ len: 2.6, gain: 1.0 }), at(4), {});
  mx.put('D', I.impactNoise({ len: 2.2, gain: 0.8, seed: 21 }), at(4), { rev: 0.5 });
  for (let b = 4; b < 8; b++) grooveBar(mx, V, b, { level: 1.0, ghost: true, bass: BASS_A, stab: 0.36, pad: 0.22 });
  hookPhrase(mx, 4, HOOK_CALL, { gain: 0.5, rev: 0.3, pan: 0.15 });
  hookPhrase(mx, 6, HOOK_ANSWER, { gain: 0.5, rev: 0.3, pan: 0.15 });
  fill(mx, V, 7, 0.9);
}

function sectionGroove(mx, V) {
  for (let b = 8; b < 14; b++) {
    grooveBar(mx, V, b, { level: 1.0, ghost: true, bass: b % 4 < 2 ? BASS_A : BASS_B, stab: 0.34, pad: 0.22 });
    // light octave-up 8th-note plucks for texture
    const c = CH[PROG_MAIN[b % 4]];
    for (let k = 0; k < 8; k++) {
      mx.put('M', I.pluck({ midi: arpTone(c, k) + 12, dur: 0.2, wave: 'tri', decay: 0.12, gain: 0.22, cut: 3500 }), at(b, k * 2), { dly: 0.5, pan: k % 2 ? 0.3 : -0.3 });
    }
  }
  hookPhrase(mx, 8, HOOK_CALL, { gain: 0.5, rev: 0.3 });
  hookPhrase(mx, 10, HOOK_ANSWER, { gain: 0.5, rev: 0.3 });
  hookPhrase(mx, 12, HOOK_ANSWER, { gain: 0.52, rev: 0.3 });
  fill(mx, V, 11, 0.95);
}

function sectionBreakdown(mx, V) {
  for (let b = 14; b < 18; b++) {
    const c = CH[PROG_BREAK[b - 14]];
    mx.put('D', V.kick, at(b, 0), { kick: true, gain: 0.6 }); // kick on 1
    mx.put('D', V.kick, at(b, 6), { kick: true, gain: 0.45 }); // and of 2
    mx.put('D', V.snareBig, at(b, 8), { gain: 0.75, rev: 0.4 }); // big snare on 3
    for (const s of [2, 6, 10, 14]) mx.put('D', V.hatC, at(b, s), { gain: 0.3, pan: s % 4 === 2 ? -0.2 : 0.2 });
    for (const [s, off, len] of BASS_HALF) {
      mx.put('M', I.bass({ midi: c.root + off, dur: len * STEP, gain: 0.6, cut0: 520, cut1: 240, cutTau: 0.2, decay: 0.35, q: 1.6 }), at(b, s));
    }
    mx.put('M', I.pad({ midis: c.pad, dur: 2, gain: 0.08, cut: 900 }), at(b, 0), { rev: 0.5 });
  }
  hookPhrase(mx, 14, HOOK_CALL, { oct: -12, muted: true, gain: 0.6, rev: 0.2 });
  hookPhrase(mx, 16, HOOK_ANSWER, { oct: -12, muted: true, gain: 0.6, rev: 0.2 });
  mx.put('M', I.errorHit({ gain: 0.55 }), at(15, 0), { rev: 0.35 }); // error stab at 30.0
}

function sectionBuild(mx, V) {
  mx.put('D', I.riser({ len: 4.0, gain: 0.55, f0: 200, f1: 8000, p0: 110, p1: 660, noiseAmt: 0.6, toneAmt: 0.22 }), at(18, 0), { rev: 0.25 });
  for (let k = 0; k < 32; k++) {
    const b = 18 + Math.floor(k / 16);
    mx.put('D', V.snare, at(b, k % 16), { gain: 0.25 + (0.75 * k) / 31, rev: 0.2, pan: (k % 2) * 0.3 - 0.15 });
  }
  mx.put('M', I.pad({ midis: CH.Am.pad, dur: 4, gain: 0.3, cut: 900, attack: 1.0 }), at(18, 0), { rev: 0.5 });
  mx.put('M', I.pad({ midis: CH.F.pad, dur: 2, gain: 0.34, cut: 1200, attack: 0.5 }), at(19, 0), { rev: 0.5 });
  for (const s of [0, 4, 8, 12]) mx.put('D', V.kick, at(19, s), { kick: true, gain: 0.5 + (0.1 * s) / 4 });
}

function sectionGlitch(mx, V) {
  // Glitch hit at 40.0: crushed noise and crushed kick.
  const hitNoise = crush(I.impactNoise({ len: 0.5, f0: 9000, f1: 600, sweepTau: 0.1, decay: 0.14, seed: 41 }), { bits: 4, div: 4 });
  mx.put('D', hitNoise, at(20, 0), { gain: 0.9 });
  for (let b = 20; b < 24; b++) {
    const c = CH[b < 22 ? 'Am' : b === 22 ? 'F' : 'G'];
    for (const s of [0, 4, 8, 12]) {
      if (b === 20 && s === 0) continue; // the glitch hit already has the kick
      mx.put('D', V.kickC, at(b, s), { kick: true, gain: 0.95 });
    }
    for (const s of [4, 12]) mx.put('D', V.clapC, at(b, s), { gain: 0.7, rev: 0.1 });
    for (let s = 1; s < 16; s += 2) mx.put('D', V.hatCC, at(b, s), { gain: 0.5, pan: s % 4 === 1 ? -0.3 : 0.3 });
    // square-wave chiptune arp, 16ths, pulse width 25 %
    for (let s = 0; s < 16; s++) {
      const midi = arpTone(c, s);
      mx.put('M', I.pluck({ midi, dur: 0.12, wave: 'square', pw: 0.25, decay: 0.07, cut: 5200, gain: 0.32 }), at(b, s), {
        dly: 0.35,
        rev: 0.12,
        pan: s % 2 ? 0.3 : -0.3,
      });
    }
    // triangle bass on the 8ths, octave jump on the last 8th of every bar
    for (let s = 0; s < 16; s += 2) {
      mx.put('M', I.bass({ midi: c.root + (s === 14 ? 12 : 0), dur: 0.2, wave: 'tri', gain: 0.9, cut0: 1200, cut1: 400, decay: 0.12 }), at(b, s));
    }
  }
  // stutter edits (1/32 repeats)
  stutterEdit(mx, 43.0, 0.5, 0.0625, 69 + 12);
  stutterEdit(mx, 45.5, 0.5, 0.0625, 76);
}

function sectionRace(mx, V) {
  // Rising filter from 260 Hz to 7 kHz across the race (absolute time).
  const cutRise = (t) => 260 * Math.pow(7000 / 260, clamp((t - 48) / 8, 0, 1));
  for (let b = 24; b < 28; b++) {
    const c = CH[PROG_MAIN[b % 4]];
    for (const s of [0, 4, 8, 12]) mx.put('D', V.kick, at(b, s), { kick: true, gain: 1.0 });
    for (const s of [4, 12]) mx.put('D', V.clap, at(b, s), { gain: 0.95, rev: 0.2 });
    for (let s = 0; s < 16; s++) mx.put('D', V.hatC, at(b, s), { gain: s % 2 ? 0.28 : 0.42, pan: s % 4 < 2 ? -0.2 : 0.2 });
    for (const s of [2, 6, 10, 14]) mx.put('D', V.hatO, at(b, s), { gain: 0.5, pan: 0.1 });
    for (let s = 0; s < 16; s++) {
      mx.put('M', I.bass({ midi: c.root + (s % 2 ? 12 : 0), dur: 0.1, gain: 0.7, wave: 'saw', decay: 0.1, cutAt: cutRise, t0: at(b, s) }), at(b, s));
    }
    for (const s of [2, 6, 10, 14]) {
      mx.put('M', I.stab({ midis: c.stab, dur: 0.18, gain: 0.42, decay: 0.1, cutAt: cutRise, t0: at(b, s) }), at(b, s), { rev: 0.2, dly: 0.2 });
    }
    for (let s = 0; s < 16; s++) {
      mx.put('M', I.pluck({ midi: arpTone(c, s), dur: 0.1, gain: 0.3, wave: 'saw', decay: 0.06, cutAt: cutRise, t0: at(b, s) }), at(b, s), {
        dly: 0.3,
        pan: s % 2 ? 0.3 : -0.3,
      });
    }
  }
  mx.put('D', I.riser({ len: 4.0, gain: 0.7, f0: 200, f1: 9000 }), at(26, 0), { rev: 0.35 }); // 52.0 to 56.0
  for (let k = 0; k < 24; k++) {
    const b = 26 + Math.floor((k + 8) / 16);
    mx.put('D', V.snare, at(b, (k + 8) % 16), { gain: 0.3 + (0.7 * k) / 23, rev: 0.2 });
  }
}

function sectionFinalGroove(mx, V) {
  mx.put('D', I.boom({ len: 2.4, gain: 1.0 }), at(28), {}); // 56.0 impact
  mx.put('D', I.impactNoise({ len: 2.0, gain: 0.8, seed: 51 }), at(28), { rev: 0.5 });
  for (let b = 28; b < 32; b++) {
    grooveBar(mx, V, b, { level: 1.12, ghost: true, bass: b % 4 < 2 ? BASS_B : BASS_A, stab: 0.42, pad: 0.26, bassCut0: 1600 });
  }
  hookPhrase(mx, 28, HOOK_CALL, { oct: 12, gain: 0.6, rev: 0.3, pan: 0.15 });
  hookPhrase(mx, 30, HOOK_ANSWER, { oct: 12, gain: 0.6, rev: 0.3, pan: 0.15 });
  fill(mx, V, 31, 1.0);
  for (let b = 30; b < 32; b++) {
    const c = CH[PROG_MAIN[b % 4]];
    for (let k = 0; k < 8; k++) {
      mx.put('M', I.pluck({ midi: arpTone(c, k) + 12, dur: 0.2, wave: 'tri', decay: 0.12, gain: 0.2, cut: 4000 }), at(b, k * 2), { dly: 0.5, pan: k % 2 ? 0.3 : -0.3 });
    }
  }
}

function sectionRingOut(mx) {
  // Final hit at 64.0: big A major chord, sub boom, noise impact and a crash, all with reverb.
  mx.put('M', I.pad({ midis: [45, 57, 61, 64, 69, 76], dur: 1.5, gain: 0.8, attack: 0.004, release: 5.0, cut: 7000, detune: [-9, 0, 9] }), at(32), { rev: 0.6, dly: 0.15 });
  mx.put('D', I.boom({ len: 3.0, gain: 1.0, hi: 70, lo: 30, decay: 0.8 }), at(32), {});
  mx.put('D', I.impactNoise({ len: 3.0, gain: 1.0, seed: 61, f0: 9000, f1: 300, decay: 0.9 }), at(32), { rev: 0.6 });
  mx.put('D', I.crash({ len: 5.0, gain: 0.45, seed: 71, decay: 1.6 }), at(32), { rev: 0.7 });
  // Ring-out: soft A major pads for bars 33 and 34.
  mx.put('M', I.pad({ midis: CH.A.pad, dur: 3, gain: 0.45, attack: 0.05, release: 3.0, cut: 3000 }), at(33), { rev: 0.6 });
  mx.put('M', I.pad({ midis: CH.A.pad, dur: 3, gain: 0.25, attack: 0.05, release: 3.0, cut: 2000 }), at(34), { rev: 0.6 });
}

// ---------------------------------------------------------------- entry point

function sharedVoices() {
  const kick = I.kick({ gain: 1.0 });
  const clap = I.clap({ gain: 0.8 });
  const hatC = I.hat({ gain: 0.32, open: false, seed: 3 });
  return {
    kick,
    kickC: crush(kick, { bits: 5, div: 3 }),
    clap,
    clapC: crush(clap, { bits: 4, div: 4 }),
    snare: I.snare({ gain: 0.7 }),
    snareBig: I.snare({ gain: 1.0, decay: 0.24, tone: 0.7, len: 0.42 }),
    hatC,
    hatCC: crush(hatC, { bits: 4, div: 3 }),
    hatO: I.hat({ gain: 0.34, open: true, seed: 4 }),
    hatSoft: I.hat({ gain: 0.22, open: false, seed: 5 }),
    riser: I.riser({ len: 2.0, gain: 0.7, seed: 31 }),
  };
}

// Render the whole score. Returns stereo {l, r} of `seconds` length at 48 kHz.
// withStems: also return out.stems (D, M, dly, rev, duck) for analysis.
export function renderScore({ seconds = DURATION, withStems = false } = {}) {
  const n = Math.round(seconds * SR);
  const V = sharedVoices();
  const mx = new Mix(n);
  sectionIntro(mx, V);
  sectionDrop(mx, V);
  sectionGroove(mx, V);
  sectionBreakdown(mx, V);
  sectionBuild(mx, V);
  sectionGlitch(mx, V);
  sectionRace(mx, V);
  sectionFinalGroove(mx, V);
  sectionRingOut(mx);
  return mx.finish(withStems);
}

// Named sound offsets used by the analyser and the README: absolute times in seconds.
export const KEY_TIMES = {
  dropImpact: 8.0,
  breakdown: 28.0,
  errorStab: 30.0,
  glitchStart: 40.0,
  tapeStopStart: 47.0,
  tapeStopEnd: 48.0,
  race: 48.0,
  riserEnd: 56.0,
  finalHit: 64.0,
  quietBy: 70.0,
  silenceFrom: 71.8,
};
