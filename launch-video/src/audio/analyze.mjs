#!/usr/bin/env node
// Numeric check of the soundtrack: per-bar and per-section levels, DC offset, clipping,
// the silence after 71.8 s, and the quiet at 70 s. Optional --stems re-renders the score and
// prints the level of each bus (drums, music, delay, reverb) per section, for balancing.
//
//   node src/audio/analyze.mjs [file.wav] [--stems]
//
// Default file: out/soundtrack.wav. Exit code 1 if a hard check fails.

import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readWav } from './wav.js';
import { renderScore, SECTIONS } from './score.js';
import { SR } from './synth.js';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, '..', '..');

const args = process.argv.slice(2);
const withStems = args.includes('--stems');
const file = args.find((a) => !a.startsWith('--')) || join(ROOT, 'out', 'soundtrack.wav');

const db = (x) => (x > 0 ? 20 * Math.log10(x) : -Infinity);
const fmt = (x) => (Number.isFinite(x) ? x.toFixed(1).padStart(7) : '   -inf');

// RMS (both channels together) and peak over [t0, t1) seconds.
function levels(w, t0, t1) {
  const a = Math.round(t0 * SR);
  const b = Math.min(w.frames, Math.round(t1 * SR));
  let s = 0;
  let pk = 0;
  let n = 0;
  for (let i = a; i < b; i++) {
    const x = w.l[i];
    const y = w.r[i];
    s += x * x + y * y;
    n += 2;
    pk = Math.max(pk, Math.abs(x), Math.abs(y));
  }
  return { rms: db(Math.sqrt(s / Math.max(1, n))), peak: db(pk) };
}

const w = readWav(file);
const dur = w.frames / SR;
let failed = false;
console.log(`file: ${file}`);
console.log(`frames ${w.frames}  duration ${dur.toFixed(6)} s  sr ${w.sr}  channels ${w.channels}`);
if (w.sr !== SR || w.channels !== 2) {
  console.log('FAIL: expected 48 kHz stereo');
  failed = true;
}
if (Math.abs(dur - 72) > 1e-6) {
  console.log('FAIL: expected exactly 72.000000 s');
  failed = true;
}

// Per-bar table.
console.log('\nbar  time        RMS dBFS  peak dBFS');
for (let b = 0; b < 36; b++) {
  const L = levels(w, b * 2, b * 2 + 2);
  const bars = '#'.repeat(Math.max(0, Math.round((L.rms + 60) / 2)));
  console.log(`${String(b).padStart(3)}  ${(b * 2).toFixed(1).padStart(5)}-${(b * 2 + 2).toFixed(1).padEnd(5)}  ${fmt(L.rms)}  ${fmt(L.peak)}  ${bars}`);
}

// Section averages.
console.log('\nsection          time        RMS dBFS  peak dBFS');
for (const s of SECTIONS) {
  const L = levels(w, s.t[0], s.t[1]);
  console.log(`${s.name.padEnd(16)} ${String(s.t[0]).padStart(3)}-${String(s.t[1]).padEnd(4)}  ${fmt(L.rms)}  ${fmt(L.peak)}`);
}

// Hard checks.
let dcL = 0;
let dcR = 0;
let clipped = 0;
let maxTail = 0;
let maxAfter = 0;
for (let i = 0; i < w.frames; i++) {
  dcL += w.l[i];
  dcR += w.r[i];
  const a = Math.max(Math.abs(w.l[i]), Math.abs(w.r[i]));
  if (a >= 0.99997) clipped++;
  if (i >= Math.round(71.8 * SR)) maxTail = Math.max(maxTail, a);
  if (i >= Math.round(71.8 * SR)) maxAfter = Math.max(maxAfter, a);
}
dcL /= w.frames;
dcR /= w.frames;
const q70 = levels(w, 70, 71.8);
const hit = levels(w, 64, 64.5);
console.log('\nchecks');
console.log(`  DC offset     L ${dcL.toExponential(2)}  R ${dcR.toExponential(2)}  (limit 1e-3)`);
console.log(`  clipped       ${clipped} samples at full scale (limit 0)`);
console.log(`  70.0-71.8 s   RMS ${fmt(q70.rms)} dBFS  (quiet: expect below -40)`);
console.log(`  final hit     64.0-64.5 s peak ${fmt(hit.peak)} dBFS`);
console.log(`  after 71.8 s  max |sample| ${maxAfter} (must be 0)`);
const dropL = levels(w, 8, 16);
const brkL = levels(w, 28, 36);
const introL = levels(w, 0, 8);
console.log(`  drop vs intro ${(dropL.rms - introL.rms).toFixed(1)} dB (expect clearly positive)`);
console.log(`  breakdown vs drop ${(brkL.rms - dropL.rms).toFixed(1)} dB (expect negative)`);
if (dcL > 1e-3 || dcR > 1e-3) failed = true;
if (clipped > 0) failed = true;
if (maxAfter !== 0) failed = true;

if (withStems) {
  console.log('\nre-rendering score stems for the bus levels (this takes a few seconds)...');
  const s = renderScore({ seconds: 72, withStems: true });
  const busNames = ['D', 'M', 'dly', 'rev'];
  const busHead = busNames.map((x) => x.padStart(8)).join('');
  console.log(`section          ${busHead}   (RMS dBFS per bus, before the master)`);
  for (const sec of SECTIONS) {
    const row = busNames.map((name) => {
      const bus = name === 'D' || name === 'M' ? s.stems[name] : name === 'dly' ? { l: s.stems.dly.l, r: s.stems.dly.r } : { l: s.stems.rev.l, r: s.stems.rev.r };
      const a = Math.round(sec.t[0] * SR);
      const b = Math.round(sec.t[1] * SR);
      let acc = 0;
      for (let i = a; i < b; i++) acc += bus.l[i] * bus.l[i] + bus.r[i] * bus.r[i];
      return fmt(db(Math.sqrt(acc / ((b - a) * 2)))).padStart(8);
    });
    console.log(`${sec.name.padEnd(16)} ${row.join('')}`);
  }
}

console.log(failed ? '\nRESULT: FAIL' : '\nRESULT: hard checks pass');
process.exit(failed ? 1 : 0);
