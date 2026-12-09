#!/usr/bin/env node
// Renders the soundtrack: score (score.js) + scene SFX cues (sfx.js) -> out/soundtrack.wav.
//
//   node src/audio/render-audio.mjs [--out out/soundtrack.wav] [--test-cues] [--no-cues]
//                                   [--target -14] [--tp -1]
//
//   --test-cues  add one demo cue of every SFX (1.5 s apart, from 1.0 s). Writes to
//                out/soundtrack-test-cues.wav by default, so the real file is not touched.
//   --no-cues    score only (no SFX from the scenes)
//   --target     integrated loudness target in LUFS (default -14)
//   --tp         maximum true peak in dBTP (default -1)
//
// Scene cues come from SCENES in src/scenes/index.js (each scene's `cues`). If the registry
// cannot be loaded, a warning is printed and the score is rendered alone.
// Loudness is measured with ffmpeg's ebur128 filter (peak=true) and the master gain is
// corrected in a short loop. The result is 48 kHz stereo, 16-bit PCM, exactly 72.0 s.

import { spawnSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { SR, stereo, addStereo, dcBlock, clamp } from './synth.js';
import { renderScore, DURATION } from './score.js';
import { renderSfx, SFX_NAMES } from './sfx.js';
import { masterChain } from './master.js';
import { writeWav16 } from './wav.js';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, '..', '..');
const FFMPEG = process.env.FFMPEG || '/usr/bin/ffmpeg';

function parseArgs(argv) {
  const a = { out: null, testCues: false, noCues: false, target: -14, tp: -1 };
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i];
    const next = () => {
      const v = argv[++i];
      if (v === undefined) throw new Error(`${k} needs a value`);
      return v;
    };
    if (k === '--out') a.out = resolve(next());
    else if (k === '--test-cues') a.testCues = true;
    else if (k === '--no-cues') a.noCues = true;
    else if (k === '--target') a.target = Number(next());
    else if (k === '--tp') a.tp = Number(next());
    else if (k === '-h' || k === '--help') {
      console.log('usage: node src/audio/render-audio.mjs [--out FILE] [--test-cues] [--no-cues] [--target -14] [--tp -1]');
      process.exit(0);
    } else throw new Error(`unknown option ${k}`);
  }
  if (!a.out) a.out = join(ROOT, 'out', a.testCues ? 'soundtrack-test-cues.wav' : 'soundtrack.wav');
  return a;
}

// Collect every scene's cues. Invalid cues are reported and skipped. Sorted by time, then scene id.
async function loadSceneCues() {
  let mod;
  try {
    mod = await import(new URL('../scenes/index.js', import.meta.url).href);
  } catch (e) {
    console.warn(`WARNING: scene registry did not load (${String(e.message).split('\n')[0]}). Rendering the score without scene cues.`);
    return [];
  }
  const scenes = mod.SCENES || [];
  const cues = [];
  for (const s of scenes) {
    for (const c of s.cues || []) {
      if (!SFX_NAMES.includes(c.sfx)) {
        console.warn(`WARNING: ${s.id}: unknown sfx '${c.sfx}' skipped`);
        continue;
      }
      if (!(typeof c.t === 'number' && c.t >= 0 && c.t < DURATION)) {
        console.warn(`WARNING: ${s.id}: cue ${c.sfx} at t=${c.t} is outside 0..${DURATION} s and was skipped`);
        continue;
      }
      cues.push({ t: c.t, sfx: c.sfx, gain: clamp(c.gain ?? 1, 0, 2), pan: clamp(c.pan ?? 0, -1, 1), scene: s.id });
    }
  }
  cues.sort((a, b) => a.t - b.t || (a.scene < b.scene ? -1 : a.scene > b.scene ? 1 : 0));
  console.log(`scene cues: ${cues.length} from ${scenes.length} scenes`);
  return cues;
}

// Demo cues for listening and for the spectrogram check: every SFX once, 1.5 s apart.
function testCueList() {
  return SFX_NAMES.map((sfx, i) => ({ t: 1.0 + i * 1.5, sfx, gain: 1, pan: i % 2 ? 0.4 : -0.4, scene: 'test-cues' }));
}

function renderCues(cues, n) {
  const out = stereo(n);
  cues.forEach((c, k) => {
    const s = renderSfx(c.sfx, { gain: c.gain, pan: c.pan, index: k, seed: 1000 + k });
    addStereo(out, s, Math.round(c.t * SR));
  });
  return out;
}

// Loudness and peaks from ffmpeg (ebur128 with true peak). Input: stereo Float32 arrays.
function ebur128(l, r) {
  const n = l.length;
  const inter = new Float32Array(n * 2);
  for (let i = 0; i < n; i++) {
    inter[2 * i] = l[i];
    inter[2 * i + 1] = r[i];
  }
  const res = spawnSync(
    FFMPEG,
    ['-hide_banner', '-nostats', '-f', 'f32le', '-ar', String(SR), '-ac', '2', '-i', 'pipe:0', '-af', 'ebur128=peak=sample+true', '-f', 'null', '-'],
    { input: Buffer.from(inter.buffer), maxBuffer: 64 * 1024 * 1024 },
  );
  if (res.status !== 0) throw new Error(`ffmpeg ebur128 failed: ${String(res.stderr).slice(-400)}`);
  return parseEbur(String(res.stderr));
}

function parseEbur(txt) {
  const summary = txt.slice(txt.lastIndexOf('Summary:'));
  const I = /Integrated loudness:\s*\n\s*I:\s*(-?[\d.]+|-inf)\s*LUFS/.exec(summary);
  const LRA = /LRA:\s*(-?[\d.]+)\s*LU/.exec(summary);
  const TP = /True peak:\s*\n\s*Peak:\s*(-?[\d.]+|-inf)\s*dBFS/.exec(summary);
  const SP = /Sample peak:\s*\n\s*Peak:\s*(-?[\d.]+|-inf)\s*dBFS/.exec(summary);
  if (!I || !TP) throw new Error(`could not parse ebur128 output:\n${summary.slice(0, 600)}`);
  return {
    I: Number(I[1]),
    LRA: LRA ? Number(LRA[1]) : NaN,
    TP: Number(TP[1]),
    SP: SP ? Number(SP[1]) : NaN,
  };
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const t0 = performance.now();
  const lap = (label, since) => console.log(`  ${label}: ${((performance.now() - since) / 1000).toFixed(2)} s`);

  let cues = args.noCues ? [] : await loadSceneCues();
  if (args.testCues) {
    cues = cues.concat(testCueList());
    console.log(`test cues: ${SFX_NAMES.length} demo cues added (${SFX_NAMES.join(', ')})`);
  }

  let ts = performance.now();
  const score = renderScore({ seconds: DURATION });
  lap('score', ts);
  const n = score.l.length;

  ts = performance.now();
  const sfx = renderCues(cues, n);
  lap(`sfx (${cues.length} cues)`, ts);
  for (let i = 0; i < n; i++) {
    score.l[i] += sfx.l[i];
    score.r[i] += sfx.r[i];
  }
  const pre = { l: dcBlock(score.l), r: dcBlock(score.r) };

  // Loudness loop: adjust the master gain to the target; lower the ceiling if the true peak is high.
  const tpMax = args.tp - 0.05;
  let gainDb = 0;
  let ceilDb = -1.5;
  let chosen = null;
  ts = performance.now();
  for (let pass = 1; pass <= 6; pass++) {
    const m = masterChain(pre, { gainDb, ceilingDb: ceilDb });
    const meas = ebur128(m.l, m.r);
    console.log(
      `  pass ${pass}: master gain ${gainDb.toFixed(2)} dB, ceiling ${ceilDb.toFixed(2)} dBFS -> I ${meas.I.toFixed(2)} LUFS, TP ${meas.TP.toFixed(2)} dBTP, LRA ${meas.LRA.toFixed(1)} LU`,
    );
    const okTp = meas.TP <= tpMax;
    const okI = Math.abs(meas.I - args.target) <= 0.05;
    if (okTp && (!chosen || Math.abs(meas.I - args.target) < Math.abs(chosen.meas.I - args.target))) {
      chosen = { m, meas, gainDb, ceilDb };
    }
    if (okTp && okI) break;
    if (!okTp) ceilDb -= meas.TP - tpMax + 0.1;
    gainDb += args.target - meas.I;
  }
  lap('master + loudness passes', ts);
  if (!chosen) throw new Error('could not meet the true-peak limit; lower --target or raise the limiter headroom');

  mkdirSync(dirname(args.out), { recursive: true });
  ts = performance.now();
  const wr = writeWav16(args.out, chosen.m.l, chosen.m.r, { seed: 7 });
  lap('write wav', ts);

  // Measure the file that was written (16-bit, dithered).
  const check = ebur128FromFile(args.out);
  const secs = wr.frames / SR;
  console.log(`wrote ${args.out}`);
  console.log(`  duration ${secs.toFixed(3)} s, ${SR} Hz, 2 ch, 16-bit PCM, ${wr.frames} frames`);
  console.log(`  integrated loudness ${check.I.toFixed(2)} LUFS (target ${args.target}), LRA ${check.LRA.toFixed(1)} LU`);
  console.log(`  true peak ${check.TP.toFixed(2)} dBTP (limit ${args.tp}), sample peak ${check.SP.toFixed(2)} dBFS`);
  console.log(`  master gain ${chosen.gainDb.toFixed(2)} dB, limiter ceiling ${chosen.ceilDb.toFixed(2)} dBFS`);
  console.log(`  total render time ${((performance.now() - t0) / 1000).toFixed(2)} s`);
}

function ebur128FromFile(path) {
  const res = spawnSync(FFMPEG, ['-hide_banner', '-nostats', '-i', path, '-af', 'ebur128=peak=sample+true', '-f', 'null', '-'], {
    maxBuffer: 64 * 1024 * 1024,
  });
  if (res.status !== 0) throw new Error(`ffmpeg failed on ${path}`);
  return parseEbur(String(res.stderr));
}

main().catch((e) => {
  console.error(e.stack || e.message);
  process.exit(1);
});
