// Typing schedule for scene 1. The picture and the key-click cues both read this file, so the
// click always lands on the frame where the character appears. Deterministic: the same text
// always gives the same times.

import { hash01 } from '../engine/timeline.js';

export const TYPE_START = 1.0; // seconds: the first key press (on the beat)
export const TYPE_CPS = 14; // average characters per second

/**
 * Appearance time of every character of `text`. Indexes are UTF-16 units, the same units that
 * drawCodeBlock's visibleChars counts. Humanised: each gap is 0.72x to 1.28x of 1/cps (mean 1),
 * with a short breath after spaces and quotes and a longer one at a line break.
 */
export function typeSchedule(text, start = TYPE_START, cps = TYPE_CPS) {
  const chars = text.split('');
  const at = [];
  let t = start;
  for (let i = 0; i < chars.length; i++) {
    at.push(t);
    let d = (1 / cps) * (0.72 + 0.56 * hash01(i, 0x5a1));
    const ch = chars[i];
    if (ch === ' ') d *= 1.35;
    else if (ch === '"') d *= 1.2;
    else if (ch === '\n') d *= 2.2;
    t += d;
  }
  return { chars, at, end: at.length ? at[at.length - 1] : start };
}

/** Number of characters on screen at time t. */
export function typedCount(sched, t) {
  let n = 0;
  for (const a of sched.at) {
    if (a <= t + 1e-9) n++;
    else break;
  }
  return n;
}

/** Key-click gain for character i (0.42 to 0.56). */
export const keyGain = (i) => 0.42 + 0.14 * hash01(i, 0x5a2);
/** Key-click pan for character i (-0.25 to 0.25). */
export const keyPan = (i) => (hash01(i, 0x5a3) - 0.5) * 0.5;
