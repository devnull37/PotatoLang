// Scene 6: "The race" (48.0 to 56.0, BRIEF section 5).
//
//   48.0  "Fast." slams in; 48.25 the lanes slide in (3-frame stagger, one per lane)
//   48.5  "Potato-cannon fast." slides in; the runners crouch and the footer fades in
//   48.75 a last tick; 49.0 GO: impact, shake, a 2-frame flash, chips, sparks, a shock ring
//   49.0-54.5 the runners race: each finishes at GO + 5.5 s * ms / slowest ms (real data)
//         each finish label pops on the next 8th note; the fastest lane has speed lines and a smear
//   54.5  the slowest lane lands; the callout "{speedup}x faster than the interpreter" slams in
//   55.0  the callout line slides up; 55.5 everything leaves (ease-in), 56.0 is the cut to scene 7
//
// The bottom-right stopwatch counts real ms from GO and stops at the slowest lane's ms.
// Everything shown comes from info.data (data/facts.json). While the x86-64 ASM lane is a
// placeholder it is drawn as "not verified yet" and the callout reads PENDING.
//
// Cues are computed from the same data at import (finish pops move with the real ms).

import { PALETTE } from '../engine/color.js';
import { loadFacts } from '../data.js';
import { buildModel, buildCues, START, END, DUR, GO_T } from './lib-s6-model.js';
import {
  drawBackground,
  drawLanes,
  drawRunners,
  drawHeader,
  drawGo,
  drawFooter,
  drawStopwatch,
  drawCallout,
} from './lib-s6-draw.js';

function cuesFromData() {
  try {
    return buildCues(buildModel(loadFacts()));
  } catch (e) {
    console.warn(`s6-race: no benchmark data for the finish cues (${String(e.message).split('\n')[0]})`);
    return buildCues(buildModel({}));
  }
}

// The model is a pure function of the data object: rebuild it only when the data changes.
let cachedData = null;
let cachedModel = null;
function modelFor(data) {
  if (data !== cachedData) {
    cachedData = data;
    cachedModel = buildModel(data);
  }
  return cachedModel;
}

export default {
  id: 's6-race',
  start: START,
  end: END,
  cues: cuesFromData(),
  // t: seconds since START. Draw nothing outside 0..DUR (scene 5 leaves an empty frame, scene 7 starts at 56).
  draw(ctx, t, info) {
    if (t < 0 || t >= DUR) return;
    const T = info.T;
    const model = modelFor(info.data);

    // GO impact: a shake that decays over 9 frames, and a 2-frame cream flash.
    const g = T - GO_T;
    if (g >= 0 && g < 0.15) info.fx.shake(10 * (1 - g / 0.15), 3);
    if (g >= -1e-9 && g < 2 / 60 - 1e-9) info.fx.flash(0.5, PALETTE.cream);

    drawBackground(ctx, T);
    drawLanes(ctx, T, model);
    drawRunners(ctx, T, model);
    drawHeader(ctx, T);
    drawGo(ctx, T);
    drawFooter(ctx, T, model);
    drawStopwatch(ctx, T, model);
    drawCallout(ctx, T, model);
  },
};
