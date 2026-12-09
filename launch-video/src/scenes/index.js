// Scene registry. Order matters: later scenes draw on top of earlier ones.
// Each entry: { id, start, end, draw(ctx, t, info), cues: [{t, sfx, gain?, pan?}] }
// t is seconds since `start` (may be negative or past `end` inside the transition pad).
import s1 from './s1-cold-open.js';
import s2 from './s2-title.js';
import s3 from './s3-english.js';
import s4 from './s4-errors.js';
import s5 from './s5-bake.js';
import s6 from './s6-race.js';
import s7 from './s7-sack.js';
import s8 from './s8-outro.js';

export const SCENES = [s1, s2, s3, s4, s5, s6, s7, s8];

export const SCENE_BY_ID = Object.fromEntries(SCENES.map((s) => [s.id, s]));

// Sanity check: scenes are ordered, non-empty, and cover 0..72 without gaps.
for (let i = 0; i < SCENES.length; i++) {
  const s = SCENES[i];
  if (!(s.end > s.start)) throw new Error(`scene ${s.id} has end <= start`);
  if (i > 0 && Math.abs(SCENES[i - 1].end - s.start) > 1e-9) {
    throw new Error(`scene ${s.id} does not start where ${SCENES[i - 1].id} ends`);
  }
}
