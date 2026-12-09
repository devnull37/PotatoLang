// Scene 6 ("The race", 48.0 to 56.0): timeline constants, the data model and the cue list.
// Pure functions of data/facts.json (bench.results, bench.speedup, ...). No drawing here.
//
// Race rule (BRIEF 5): GO at 49.0. Each lane finishes at GO + RACE_LEN * ms / maxMs, so the
// slowest measured lane lands at 54.5 and every other lane lands in proportion to its real time.
// The finish label pops on the next 8th note after the landing (quant8), so the pops stay on the grid.

import { BEAT } from '../engine/timeline.js';

export const START = 48;
export const END = 56;
export const DUR = END - START;

// Global seconds. Every one of these is on the 8th-note grid (15 frames).
export const HEAD1_T = 48.0; // "Fast." slams in
export const HEAD2_T = 48.5; // "Potato-cannon fast." slides in
export const LANES_T = 48.25; // the first lane slides in (3-frame stagger per lane)
export const LANE_STEP = 0.05;
export const READY_CLICK_T = 48.75; // the last tick before GO
export const GO_T = 49.0; // GO (impact)
export const RACE_LEN = 5.5; // GO to the slowest finish (54.5)
export const CALL_T = 54.5; // the callout slams in as the slowest lane lands
export const CALL_SUB_T = 55.0; // the callout line slides up on the beat
export const EXIT_T = 55.5; // everything leaves; scene 7 takes over at 56.0
export const EIGHTH = BEAT / 2;

/** Round up to the next 8th note (0.25 s). quant8(54.5) === 54.5, quant8(49.13) === 49.25. */
export const quant8 = (x) => Math.ceil(x / EIGHTH - 1e-9) * EIGHTH;

const isAsmName = (name) => /asm/i.test(name ?? '');
const isInterpName = (name) => /interp/i.test(name ?? '');

/**
 * Build the scene model from data/facts.json. Lanes are the rows of bench.results, in data order.
 * A lane is "measured" when it has a positive ms. The x86-64 ASM lane is shown as pending while
 * facts.placeholder is true (or asm.available is false): its numbers are never shown then.
 */
export function buildModel(data = {}) {
  const bench = data?.bench ?? {};
  const results = Array.isArray(bench.results) ? bench.results : [];
  const placeholder = Boolean(data?.placeholder) || Boolean(bench.placeholder);
  const asmAvailable = !placeholder && data?.asm?.available !== false;

  const lanes = results.map((r, index) => {
    const asm = isAsmName(r?.name);
    const ms = Number.isFinite(r?.ms) && r.ms > 0 ? r.ms : null;
    const measured = ms !== null && !r?.placeholder && !(asm && !asmAvailable);
    return {
      index,
      name: String(r?.name ?? `Lane ${index + 1}`),
      asm,
      ms: measured ? ms : null,
      measured,
      finishT: null,
      labelT: null,
      fastest: false,
      slowest: false,
    };
  });

  const measured = lanes.filter((l) => l.measured);
  const maxMs = measured.reduce((m, l) => Math.max(m, l.ms), 0);
  const minMs = measured.reduce((m, l) => Math.min(m, l.ms), Infinity);
  const fastestIndex = measured.find((l) => l.ms === minMs)?.index ?? -1;
  for (const l of measured) {
    l.finishT = GO_T + (l.ms / maxMs) * RACE_LEN;
    l.labelT = quant8(l.finishT);
    l.fastest = l.index === fastestIndex;
    l.slowest = l.ms === maxMs;
  }

  // Speedup: native ASM vs the interpreter, one decimal. Null while the ASM lane is pending.
  const interp = lanes.find((l) => isInterpName(l.name) && l.measured);
  const asm = lanes.find((l) => l.asm && l.measured);
  let speedup = null;
  if (asm && interp) {
    const raw = Number.isFinite(bench.speedup) ? bench.speedup : interp.ms / asm.ms;
    speedup = Math.round(raw * 10) / 10;
  }

  const runs = Number.isFinite(bench.runs_per_backend)
    ? bench.runs_per_backend
    : results[0]?.runs?.length ?? null;

  return {
    placeholder,
    asmAvailable,
    lanes,
    maxMs: measured.length ? maxMs : null,
    fastestIndex,
    speedup,
    program: String(bench.program ?? 'benchmark'),
    runs,
  };
}

/** The scene's cue list (global seconds). Finish cues follow the lane landings, on the 8th grid. */
export function buildCues(model) {
  const cues = [
    { t: HEAD1_T, sfx: 'whoosh', gain: 0.5 }, // header slam (air, the score has the kick)
    { t: LANES_T, sfx: 'whoosh', gain: 0.3, pan: -0.3 }, // lanes slide in
    { t: HEAD2_T, sfx: 'pop', gain: 0.5 }, // second half of the header
    { t: READY_CLICK_T, sfx: 'click', gain: 0.35 }, // last tick before GO
    { t: GO_T, sfx: 'impact', gain: 1.0 }, // GO
    { t: CALL_T, sfx: 'impact', gain: 0.6 }, // the callout slams in
    { t: CALL_SUB_T, sfx: 'pop', gain: 0.35 }, // the callout line
    { t: EXIT_T, sfx: 'whoosh', gain: 0.5 }, // exit
  ];
  const n = model.lanes.length;
  for (const l of model.lanes) {
    if (!l.measured) continue;
    const pan = Math.round((l.index - (n - 1) / 2) * 0.2 * 100) / 100;
    cues.push({
      t: l.labelT,
      sfx: l.fastest ? 'ding' : 'pop',
      gain: l.fastest ? 0.5 : 0.4,
      pan,
    });
  }
  return cues
    .map((c) => ({ ...c, t: Math.round(c.t * 60) / 60 }))
    .sort((a, b) => a.t - b.t);
}
