// Scene: s2-title (8.0-16.0). The title drop.
//
// Local time t is seconds since 8.0 (1 beat = 0.5 s, so every key moment sits on the grid):
//   0.00  DROP: PotatoLang slams in letter by letter (2-frame stagger), shake (9 frames),
//         2-frame flash, chip and spark burst, halo boost.
//   0.25  Spud pops in at the left of the word (boing), sprout grows, waves.
//   1.00  The "1.0 RUSSET" seal slams onto the top-right corner (impact, shake, sparks).
//   1.50  Spud says hi (speech bubble), gone at 2.40, before the tagline.
//   2.00  A light sweep crosses the title.
//   2.50  The tagline comes in, one word every 4 frames.
//   4.50  The morph to "that reads like English." (12.5 s, beat 25): one 16th note per word. Each word
//         rolls up and out (the new word comes in from below) in one 16th, so the whole morph takes 0.5 s.
//         "language" rolls out on the first click, and the line re-centres smoothly as the words change.
//   5.00  "English." lands gold on the beat (13.0 s, beat 26): a squash, a ding, an underline and a sparkle.
//   7.00  Exit: everything flies up with stagger; a soil band wipes up to the editor scene.
//
// Impacts count frames (not float seconds), so every flash and shake lasts an exact number of frames.
//
// Layers, back to front: base gradient, halo, sunburst, rings and drifting chips (parallax),
// the exit band, the title, Spud, seal, tagline, glints and bursts, speech bubble.
// Imports only the engine, plus the two helpers lib-s2-title.js and lib-s2-fx.js.

import { PALETTE, mix, withAlpha } from '../engine/color.js';
import { FAMILY } from '../engine/fonts.js';
import { drawText, groundShadow, measureText } from '../engine/draw.js';
import { drawSpud } from '../engine/spud.js';
import { spring, inCubic, inQuad, outCubic } from '../engine/ease.js';
import { FPS, W, H, beatPhase, clamp, hash01, lerp, smoothstep } from '../engine/timeline.js';
import { burst, drawBurst } from '../engine/particles.js';
import { TITLE_SIZE, bakeTitle, drawGlyph, drawTitleSweep, titleLayout } from './lib-s2-title.js';
import { bakeSeal, drawBase, drawBgChip, drawBubble, drawGlint, drawHaloBoost, drawRing, drawSeal, drawSparks } from './lib-s2-fx.js';

const START = 8;
const END = 16;
const DUR = END - START;

// Key moments, local seconds.
const T = {
  spud: 0.25,
  seal: 1.0,
  bubble: 1.5,
  bubbleOut: 2.4, // the bubble starts to shrink here (0.1 s), gone before the tagline at 2.5
  bake: 1.5, // from here every letter is settled: the title is drawn as one sprite
  sweep: 2.0, // light sweep across the title, on the beat
  sweepDur: 0.6,
  tag: 2.5,
  tagStep: 4 / 60,
  flip: 4.5, // 12.5 s (beat 25): the morph starts, on the first click
  flipStep: 0.125, // one 16th note between clicks
  flipDur: 0.125, // each word rolls for one 16th, so each roll ends on the next click
  punch: 4.5 + 3 * 0.125 + 0.125, // "English." lands gold: 5.0 local = 13.0 s (beat 26)
  exit: 7.0,
  wipe: 0.95,
};
const LETTER_STAGGER = 2 / 60;
const PUNCH = 'English.';

// Layout, px.
const SPUD_SIZE = 300;
const SPUD_GAP = 44; // between Spud's body and the title
const TITLE_BASE = 572; // baseline of PotatoLang
const TITLE_CAP = 161; // cap height of the title at TITLE_SIZE (measured)
const TAG_BASE = 764; // baseline of the tagline
const TAG_SIZE = 52;
const WORD_GAP = 16;
const SEAL_R = 124;
const HALO_Y = TITLE_BASE - 90;
// The roll band: a rolling word is clipped to it. ROLL_R is the travel of one roll, which takes the ink
// (about -39..+11 px around the baseline) fully out of the band in both directions.
const ROLL_R = 62;
const BAND_TOP = TAG_BASE - 46;
const BAND_H = 66;
// Motion blur: the word again, a little earlier in its roll, fainter (seconds before the frame).
const TRAIL = [
  { dt: 2 / 120, a: 0.1 },
  { dt: 1 / 120, a: 0.22 },
];

const OLD_WORDS = ['a', 'chatty', 'little', 'programming', 'language'];
const NEW_WORDS = ['that', 'reads', 'like', PUNCH]; // the last old word has no new word: it flies out
// Which side of its slot each word hangs from. A word briefly wider than its slot (mid-morph) then spills
// into empty space: 'a' spills left, 'programming' and 'language' spill right, the middle two spill a few px.
const ANCHOR = ['right', 'center', 'center', 'left', 'left'];

// Background chips: depth z in 0..1 (0 = far and faint, 1 = near and bolder).
const CHIPS = Array.from({ length: 9 }, (_, i) => ({
  z: hash01(i, 5),
  x0: hash01(i, 13) * W,
  y0: hash01(i, 17) * H,
  rot0: hash01(i, 19) * Math.PI * 2,
  spin: (hash01(i, 23) - 0.5) * 0.3,
  phase: hash01(i, 29) * 6,
}));

// Sparkle glints: position, half-size, local time they pop in.
const GLINTS = [
  { x: 330, y: 292, s: 34, t0: 0.7 },
  { x: 1140, y: 268, s: 26, t0: 2.1 },
  { x: 1738, y: 610, s: 30, t0: 3.4 },
  { x: 438, y: 716, s: 22, t0: 4.8 },
];

const CHIP_COLOURS = [PALETTE.gold, PALETTE.amber, PALETTE.skin];
const SPARK_COLOURS = [PALETTE.gold, PALETTE.cream, PALETTE.amber];

let geo = null;
let bursts = null;

/** Positions that depend only on the fonts and constants. Computed once, on the first frame. */
function geometry(ctx) {
  if (geo) return geo;
  const tl = titleLayout(ctx);
  const bodyW = (47 / 64) * SPUD_SIZE; // Spud's body spans viewBox x 9..56
  const lockW = bodyW + SPUD_GAP + tl.total;
  const left = (W - lockW) / 2;
  const titleX = left + bodyW + SPUD_GAP;
  const measure = (w) => (w ? measureText(ctx, w, { font: FAMILY.interSemi, size: TAG_SIZE }).width : 0);
  geo = {
    tl,
    titleX,
    titleCx: titleX + tl.total / 2,
    spudX: left + (23 / 64) * SPUD_SIZE, // feet x: the body starts 23 viewBox units left of the feet
    spudFeetY: TITLE_BASE + 6,
    // Top-right corner, lifted so the seal clears the top of the 'g' (its lower edge stays above x-height).
    sealX: titleX + tl.total + 24,
    sealY: TITLE_BASE - TITLE_CAP - 98,
    oldW: OLD_WORDS.map(measure),
    newW: NEW_WORDS.map(measure),
  };
  return geo;
}

/** Bursts with fixed origins. Built once from the geometry, so every frame draws the same ones. */
function getBursts(G) {
  if (bursts) return bursts;
  const dropX = G.titleCx;
  const dropY = TITLE_BASE - 70;
  const punchX = tagline(T.punch, G)[3].cx; // where "English." sits when it lands
  bursts = {
    dropChips: burst({ seed: 21, x: dropX, y: dropY, count: 30, speed: 1000, gravity: 1500, life: 1.5, kind: 'chip', size: 17, spin: 9 }),
    dropSparks: burst({ seed: 22, x: dropX, y: dropY, count: 44, speed: 880, gravity: 700, drag: 1.2, life: 1.1, kind: 'spark', size: 18 }),
    sealChips: burst({ seed: 23, x: G.sealX, y: G.sealY, count: 16, speed: 620, gravity: 1200, life: 1.0, kind: 'chip', size: 14 }),
    sealSparks: burst({ seed: 24, x: G.sealX, y: G.sealY, count: 30, speed: 760, gravity: 500, drag: 1.5, life: 0.9, kind: 'spark', size: 16 }),
    punchSparks: burst({ seed: 25, x: punchX, y: TAG_BASE - 40, count: 16, speed: 420, gravity: 200, drag: 2, life: 0.7, kind: 'spark', size: 13 }),
  };
  return bursts;
}

/** Ease-in exit clock: 0 until the exit starts (plus delay), 1 once the item has flown off. */
const exitK = (t, delay = 0, dur = 0.4) => inCubic(clamp((t - (T.exit + delay)) / dur));

/** Version and codename from the real data: "1.0.0" becomes "1.0", and "Russet" becomes "RUSSET". */
function sealText(data) {
  const version = String(data.version ?? '1.0').split('.').slice(0, 2).join('.');
  const codename = String(data.codename ?? 'Russet').toUpperCase();
  return { version, codename };
}

/**
 * The tagline layout at local time t. Slot i shows OLD_WORDS[i] until its roll replaces it with
 * NEW_WORDS[i]. Every roll starts on the 16th-note grid (T.flipStep apart) and lasts T.flipDur, so the
 * last one ends on the beat at T.punch. The last old word has no replacement: it rolls out on the first
 * click. The slot widths and the gaps ease over the whole morph (q), so the line glides to its centre in
 * one smooth move, and no roll changes the layout. Words hang from their slots (ANCHOR), so they never
 * collide with a neighbour while they are wider than their slot.
 * Per slot: start (roll start), p (roll progress 0..1), left, w (width), cx (centre x), align.
 */
function tagline(t, G) {
  const last = OLD_WORDS.length - 1;
  const q = smoothstep(T.flip, T.punch, t); // the whole morph, 0..1
  const slots = [];
  for (let i = 0; i <= last; i++) {
    const exit = i === last;
    const start = exit ? T.flip : T.flip + i * T.flipStep;
    const p = clamp((t - start) / T.flipDur);
    const w = exit ? G.oldW[i] * (1 - q) : lerp(G.oldW[i], G.newW[i], q);
    slots.push({ i, start, p, exit, w, left: 0, cx: 0, align: ANCHOR[i] });
  }
  // The gap in front of the last word closes over the morph.
  const gaps = [WORD_GAP, WORD_GAP, WORD_GAP, WORD_GAP * (1 - q)];
  const total = slots.reduce((a, sl) => a + sl.w, 0) + gaps.reduce((a, g) => a + g, 0);
  let x = G.titleCx - total / 2;
  for (let i = 0; i < slots.length; i++) {
    slots[i].left = x;
    slots[i].cx = x + slots[i].w / 2;
    x += slots[i].w + (i < gaps.length ? gaps[i] : 0);
  }
  return slots;
}

/** Centre x of a word of width ww that hangs from its slot (see ANCHOR). Equal to sl.cx once the word fills the slot. */
function wordCx(sl, ww) {
  if (sl.align === 'left') return sl.left + ww / 2;
  if (sl.align === 'right') return sl.left + sl.w - ww / 2;
  return sl.cx;
}

/**
 * The letters of PotatoLang: stagger in with a spring drop, then rest. The exit flies them up.
 * sweepU (0..1) is the light sweep over the settled title.
 */
function drawTitleLetters(ctx, t, G, sweepU) {
  const letters = G.tl.letters;
  if (t >= T.bake && t < T.exit) {
    // Every letter has settled: one sprite draw for the whole word, plus the light sweep.
    const bt = bakeTitle(G.tl);
    const x = Math.round(G.titleX) - bt.ox;
    const y = TITLE_BASE - bt.oy;
    ctx.drawImage(bt.canvas, x, y);
    drawTitleSweep(ctx, bt, x, y, sweepU);
    return;
  }
  for (let i = 0; i < letters.length; i++) {
    const L = letters[i];
    const u = t - i * LETTER_STAGGER;
    if (u < 0) continue;
    const s = spring(u, { freq: 2.5, damping: 0.4 }); // 0 to about 1.2 (overshoot), then 1
    const sc = 0.6 + 0.4 * s;
    const drop = (1 - s) * -170;
    const rot = (i % 2 ? 1 : -1) * (1 - clamp(s, 0, 1)) * 0.16;
    const alpha = smoothstep(0, 4 / 60, u);
    const up = H * 0.6 * exitK(t, i * LETTER_STAGGER);
    ctx.save();
    if (u > 1.2 && up === 0) {
      // Settled: a whole-pixel origin keeps the letters crisp.
      ctx.translate(Math.round(G.titleX + L.x), TITLE_BASE);
      drawGlyph(ctx, L.ch, TITLE_SIZE, alpha);
    } else {
      // Pivot on the glyph centre, so the scale and the settle look like the letter's own motion.
      const cx = L.w / 2;
      const cy = -0.36 * TITLE_SIZE;
      ctx.translate(G.titleX + L.x + cx, TITLE_BASE + cy + drop - up);
      ctx.rotate(rot);
      ctx.scale(sc, sc);
      ctx.translate(-cx, -cy);
      drawGlyph(ctx, L.ch, TITLE_SIZE, alpha);
    }
    ctx.restore();
  }
}

/**
 * Spud: pop with a squash, hop, sprout, wave with the left arm, blink, look at the seal.
 * After the seal lands he keeps time with the groove: a small hop and squash on each beat (kick).
 */
function drawSpudCharacter(ctx, t, G, kick) {
  const v = t - T.spud;
  if (v < 0) return;
  const pop = Math.max(0, spring(v, { freq: 2.6, damping: 0.3 })); // overshoot, then settle
  const size = SPUD_SIZE * Math.min(pop, 1.2);
  if (size < 2) return;
  const groove = kick * smoothstep(T.seal, T.seal + 0.5, t);
  const squash = 0.2 * Math.exp(-6 * v) * Math.cos(16 * v) + 0.03 * groove; // volume kept by drawSpud
  const hop = (v < 0.5 ? 24 * Math.sin((Math.PI * v) / 0.5) : 0) + 7 * groove;
  const sprout = clamp(spring(Math.max(0, t - 0.32), { freq: 2.2, damping: 0.3 }), 0, 1);
  const armAngle = -1.02 + 0.3 * Math.sin(2 * Math.PI * 1.6 * (t - 0.5));
  const toSeal = smoothstep(T.seal - 0.1, T.seal + 0.1, t) * (1 - smoothstep(T.seal + 0.7, T.seal + 1.0, t));
  const look = { x: lerp(0.3, 0.9, toSeal), y: lerp(-0.15, -0.6, toSeal) };
  const blinking = [1.9, 4.1, 6.3].some((b) => t >= b && t < b + 0.1);
  const mouth = t < T.spud + 0.3 ? 'o' : t < T.seal ? 'smile' : 'grin';
  drawSpud(ctx, {
    x: G.spudX,
    y: G.spudFeetY - hop - H * 0.6 * exitK(t, 0.05),
    size,
    squash,
    sprout,
    blink: blinking ? 1 : 0,
    look,
    mouth,
    arm: { side: 'left', angle: armAngle },
  });
}

/** The ground shadow under Spud. It grows with the pop and fades on the exit. */
function drawSpudShadow(ctx, t, G) {
  const v = t - T.spud;
  if (v < 0) return;
  const pop = clamp(spring(v, { freq: 2.6, damping: 0.3 }), 0, 1);
  const rx = 130 * pop;
  if (rx < 2) return;
  const fade = 1 - exitK(t, 0.05);
  groundShadow(ctx, G.spudX, G.spudFeetY + 2, rx, rx * 0.2, 0.42 * fade);
}

/** The seal: falls from above the frame and lands on the beat, then bounces and squashes once. */
let sealBake = null;

function drawSealCharacter(ctx, t, G, data) {
  const fallStart = T.seal - 0.34;
  if (t < fallStart) return;
  const { version, codename } = sealText(data);
  if (t >= T.seal + 0.6 && t < T.exit) {
    // Settled: the baked seal, at its rest pose.
    if (!sealBake) sealBake = bakeSeal({ R: SEAL_R, version, codename, rot: -0.16 });
    ctx.drawImage(sealBake.canvas, Math.round(G.sealX - sealBake.ox), Math.round(G.sealY - sealBake.oy));
    return;
  }
  let x = G.sealX;
  let y = G.sealY;
  let sc = 1;
  let rot = -0.16;
  let sx = 1;
  let sy = 1;
  if (t < T.seal) {
    const f = inQuad(clamp((t - fallStart) / 0.34));
    y = G.sealY - 640 * (1 - f);
    x = G.sealX + 90 * (1 - f);
    sc = 1.3 - 0.3 * f;
    rot = -0.5 + 0.34 * f;
  } else {
    const b = t - T.seal;
    y = G.sealY - 14 * Math.exp(-b * 9) * Math.sin(b * 2 * Math.PI * 2.2);
    const q = 0.07 * Math.exp(-b * 14);
    sx = 1 + q;
    sy = 1 - q;
  }
  y -= H * 0.6 * exitK(t, 0.1);
  ctx.save();
  ctx.translate(x, y);
  ctx.rotate(rot);
  ctx.scale(sc * sx, sc * sy);
  drawSeal(ctx, { R: SEAL_R, version, codename });
  ctx.restore();
}

/** Roll offset (px) of a tagline word at local time tt: the old word leaves upward, the new one comes from below. */
function rollY(tt, start, incoming) {
  const s = smoothstep(0, 1, clamp((tt - start) / T.flipDur));
  return incoming ? ROLL_R * (1 - s) : -ROLL_R * s;
}

/** One tagline word centred on cx, its baseline at TAG_BASE + dy. o: { sx, sy, rot, alpha, color }. */
function drawTagWord(ctx, text, cx, dy, o) {
  ctx.save();
  ctx.translate(cx, TAG_BASE + dy);
  ctx.rotate(o.rot);
  ctx.scale(o.sx, o.sy);
  drawText(ctx, text, 0, 0, {
    font: FAMILY.interSemi,
    size: TAG_SIZE,
    color: o.color ?? PALETTE.cream,
    align: 'center',
    baseline: 'alphabetic',
    alpha: o.alpha,
  });
  ctx.restore();
}

/**
 * One rolling word (the old word leaving, or the new word arriving). Drawn with a short trail, so the
 * fast roll gets a little motion blur. The caller clips to the roll band.
 */
function drawRoll(ctx, t, sl, text, ww, incoming, ent) {
  const p = clamp((t - sl.start) / T.flipDur);
  const cx = wordCx(sl, ww);
  const squash = 0.06 * Math.sin(Math.PI * p); // the flap is thinnest mid-roll
  const sx = ent.sc * (1 + 0.4 * squash);
  const sy = ent.sc * (1 - squash);
  // The old word fades over the second half of its roll, the new one in over its first quarter. Without
  // this, the descenders of the old word (and the ascenders of the new one) flash at the band edge.
  const alpha = ent.alpha * (incoming ? smoothstep(0.1, 0.35, p) : 1 - smoothstep(0.45, 0.9, p));
  for (const g of TRAIL) {
    drawTagWord(ctx, text, cx, ent.dy + rollY(t - g.dt, sl.start, incoming), {
      sx,
      sy,
      rot: ent.rot,
      alpha: alpha * g.a * Math.sin(Math.PI * p),
    });
  }
  drawTagWord(ctx, text, cx, ent.dy + rollY(t, sl.start, incoming), { sx, sy, rot: ent.rot, alpha });
}

/** The tagline: kinetic words in, then the morph (each word rolls on a 16th), then "English." lands gold. */
function drawTaglineText(ctx, t, G) {
  for (const sl of tagline(t, G)) {
    const u = t - (T.tag + sl.i * T.tagStep);
    if (u < 0) continue;
    const sp = spring(u, { freq: 2.4, damping: 0.42 }); // overshoot, then settle
    const ent = {
      sc: 0.7 + 0.3 * sp,
      dy: (1 - sp) * 26 - H * 0.9 * exitK(t, sl.i * (2 / 60)),
      rot: (1 - clamp(sp, 0, 1)) * (sl.i % 2 ? 0.06 : -0.06),
      alpha: smoothstep(0, 4 / 60, u),
    };
    if (sl.p <= 0) {
      // Not rolled yet: the old word, at rest.
      drawTagWord(ctx, OLD_WORDS[sl.i], wordCx(sl, G.oldW[sl.i]), ent.dy, { sx: ent.sc, sy: ent.sc, rot: ent.rot, alpha: ent.alpha });
    } else if (sl.p < 1) {
      // Rolling: the old word goes up and out, the new word comes in from below, both inside the band.
      ctx.save();
      ctx.beginPath();
      ctx.rect(0, BAND_TOP, W, BAND_H);
      ctx.clip();
      drawRoll(ctx, t, sl, OLD_WORDS[sl.i], G.oldW[sl.i], false, ent);
      if (!sl.exit) drawRoll(ctx, t, sl, NEW_WORDS[sl.i], G.newW[sl.i], true, ent);
      ctx.restore();
    } else if (!sl.exit) {
      // Landed: the new word at rest, with a small squash on the landing. "English." turns gold on it.
      const to = NEW_WORDS[sl.i];
      const since = t - (sl.start + T.flipDur);
      const amp = to === PUNCH ? 0.07 : 0.04;
      const land = since >= 0 ? Math.exp(-since * 20) * amp : 0;
      const color = to === PUNCH ? mix(PALETTE.cream, PALETTE.gold, smoothstep(T.punch - 1 / 60, T.punch, t)) : PALETTE.cream;
      drawTagWord(ctx, to, wordCx(sl, G.newW[sl.i]), ent.dy, {
        sx: ent.sc * (1 + 0.4 * land),
        sy: ent.sc * (1 - land),
        rot: ent.rot,
        alpha: ent.alpha,
        color,
      });
    }
  }
}

/** The speech bubble: pops out of Spud's head at 1.5, holds, and shrinks away from 2.4. */
function drawHello(ctx, t, G) {
  const u = t - T.bubble;
  if (u < 0) return;
  const tipX = G.spudX + 40;
  const tipY = G.spudFeetY - SPUD_SIZE * 0.78;
  const out = inCubic(clamp((t - T.bubbleOut) / 0.1));
  const sc = clamp(spring(u, { freq: 2.8, damping: 0.35 }), 0, 1.1) * (1 - out);
  drawBubble(ctx, { x: G.spudX - 20, y: tipY - 124, w: 280, h: 86, text: "hi! i'm spud.", scale: sc, tailX: tipX, tailY: tipY, size: 40 });
}

/** Glints: pop in, twinkle on the beat, then fly off with the rest. */
function drawGlints(ctx, t, kick) {
  for (const g of GLINTS) {
    const u = t - g.t0;
    if (u < 0) continue;
    const pop = clamp(spring(u, { freq: 2.8, damping: 0.35 }), 0, 1.2);
    const twinkle = 0.7 + 0.3 * kick;
    drawGlint(ctx, g.x, g.y - H * 0.9 * exitK(t, 0.05), g.s * pop * twinkle, pop * (1 - exitK(t, 0)), PALETTE.cream, PALETTE.gold);
  }
}

/** A small spark burst and two glints when "English." lands. */
function drawPunchSparkle(ctx, t, G, B) {
  const u = t - T.punch;
  if (u < 0) return;
  drawSparks(ctx, B.punchSparks, u, SPARK_COLOURS);
  if (u >= 0.6) return;
  const cx = tagline(t, G)[3].cx;
  const k = Math.sin(Math.PI * clamp(u / 0.6));
  drawGlint(ctx, cx + 110, TAG_BASE - 70, 40 * k, 1, PALETTE.gold, PALETTE.gold);
  drawGlint(ctx, cx - 120, TAG_BASE - 58, 22 * k, 1, PALETTE.straw, PALETTE.gold);
}

/** A gold underline swipes under "English." as it lands: left to right in 0.25 s, ease-out. */
function drawPunchUnderline(ctx, t, G) {
  const u = t - T.punch;
  if (u < 0) return;
  const slot = tagline(t, G)[3];
  const len = G.newW[3] * outCubic(clamp(u / 0.25));
  if (len < 1) return;
  // It leaves with the words: the same exit as the tagline ('English.' is the fourth word).
  const y = TAG_BASE + 19 - H * 0.9 * exitK(t, 3 * (2 / 60));
  ctx.save();
  ctx.strokeStyle = PALETTE.gold;
  ctx.lineWidth = 5;
  ctx.lineCap = 'round';
  ctx.beginPath();
  const x0 = slot.cx - G.newW[3] / 2 + 2.5;
  ctx.moveTo(x0, y);
  ctx.lineTo(x0 + Math.max(0, len - 5), y);
  ctx.stroke();
  ctx.restore();
}

/** Exit wipe: a soil band rises from the bottom and covers the whole frame by the end of the scene. */
function drawExitWipe(ctx, t) {
  const e = inQuad(clamp((t - T.exit) / T.wipe)); // ease-in: the content leaves first, then the band
  if (e <= 0) return;
  const edge = H * (1 - e);
  ctx.save();
  ctx.fillStyle = PALETTE.soil;
  ctx.fillRect(0, edge, W, H - edge + 2);
  // Gold leading edge with a soft glow (plain fills: no blur).
  ctx.fillStyle = withAlpha(PALETTE.gold, 0.2);
  ctx.fillRect(0, edge - 14, W, 14);
  ctx.fillStyle = withAlpha(PALETTE.gold, 0.45);
  ctx.fillRect(0, edge - 6, W, 6);
  ctx.fillStyle = PALETTE.gold;
  ctx.fillRect(0, edge - 3, W, 3);
  ctx.restore();
}

/** The backdrop: base, halo (breathing on the beat), sunburst, rings, shockwaves and drifting chips. */
function drawBackdrop(ctx, t, info, G, kick) {
  const Tg = info.T;
  // The halo is in the cached base. Impacts add a short boost: the drop, then the seal.
  const boost = Math.exp(-t * 2.6) + (t >= T.seal ? 0.35 * Math.exp(-(t - T.seal) * 3.2) : 0);
  drawBase(ctx, G.titleCx, HALO_Y);
  drawHaloBoost(ctx, G.titleCx, HALO_Y, 0.45 * boost + 0.05 * kick);
  drawRing(ctx, G.titleCx, HALO_Y, 720 + 10 * Math.sin(Tg * 0.5), 2, PALETTE.ember, 0.22);
  drawRing(ctx, G.titleCx, HALO_Y, 960 + 12 * Math.cos(Tg * 0.4), 1.5, PALETTE.ember, 0.12);
  // Shockwave from the drop (0.8 s), and a smaller one from the seal (0.7 s).
  const u = t / 0.8;
  if (u < 1) {
    drawRing(ctx, G.titleCx, TITLE_BASE - 70, 60 + 1200 * outCubic(u), 2 + 28 * (1 - u), PALETTE.gold, 0.85 * (1 - u) * (1 - u));
  }
  const v = (t - T.seal) / 0.7;
  if (v > 0 && v < 1) {
    drawRing(ctx, G.sealX, G.sealY, 40 + 420 * outCubic(v), 2 + 12 * (1 - v), PALETTE.gold, 0.7 * (1 - v) * (1 - v));
  }
  // Chips drift up at their own speed (near ones faster), and sway a little. They fade near the
  // top and bottom edges, so the wrap-around is never a visible pop.
  const fade = 1 - exitK(t, 0.2);
  for (let i = 0; i < CHIPS.length; i++) {
    const c = CHIPS[i];
    const speed = 9 + 22 * c.z;
    const y = (((c.y0 - speed * Tg) % H) + H) % H;
    const x = c.x0 + Math.sin(Tg * 0.3 + i) * 14 * c.z;
    const edge = smoothstep(0, 140, y) * (1 - smoothstep(H - 140, H, y));
    drawBgChip(ctx, x, y, 26 + 54 * c.z, c.rot0 + c.spin * Tg, PALETTE.ember, (0.05 + 0.12 * c.z) * fade * edge, c.phase);
  }
}

export default {
  id: 's2-title',
  start: START,
  end: END,
  cues: [
    { t: 8.0, sfx: 'impact', gain: 1.0 }, // the drop
    { t: 8.25, sfx: 'boing', gain: 0.8, pan: -0.35 }, // Spud pops
    { t: 9.0, sfx: 'impact', gain: 0.8 }, // seal lands
    { t: 9.5, sfx: 'pop', gain: 0.5, pan: -0.25 }, // Spud's hello
    ...[0, 1, 2, 3, 4].map((k) => ({ t: 10.5 + k * (4 / 60), sfx: 'type', gain: 0.45 })), // tagline words
    { t: 12.5, sfx: 'whoosh', gain: 0.55 }, // the morph starts on the beat: "language" rolls out
    { t: 12.5, sfx: 'click', gain: 0.5 }, // one click per 16th: 'a' rolls to 'that'
    { t: 12.625, sfx: 'click', gain: 0.5 }, // 'chatty' to 'reads'
    { t: 12.75, sfx: 'click', gain: 0.5 }, // 'little' to 'like'
    { t: 12.875, sfx: 'click', gain: 0.5 }, // 'programming' to 'English.'
    { t: 13.0, sfx: 'ding', gain: 0.8 }, // "English." lands gold, on the beat
    { t: 15.0, sfx: 'whoosh', gain: 0.9 }, // exit
  ],
  // t: seconds since START (negative or > DUR inside the transition pad). Draw nothing outside 0..DUR.
  draw(ctx, t, info) {
    if (t < 0 || t > DUR) return;
    if (t >= T.exit + T.wipe) {
      // The wipe has covered the frame: plain soil for the editor scene, nothing else to draw.
      ctx.fillStyle = PALETTE.soil;
      ctx.fillRect(0, 0, W, H);
      return;
    }
    const G = geometry(ctx);
    const B = getBursts(G);
    const kick = Math.exp(-beatPhase(info.T) * 7); // 1 on each beat, decaying through it
    const sweepU = clamp((t - T.sweep) / T.sweepDur);
    const { fx } = info;

    // Impacts: shake and flash, counted in whole frames so they are exact on the grid.
    const f = Math.round(t * FPS);
    if (f < 9) fx.shake(10 * (1 - f / 9), 3);
    if (f < 2) fx.flash(0.9, PALETTE.cream);
    const fs = f - Math.round(T.seal * FPS);
    if (fs >= 0 && fs < 6) fx.shake(7 * (1 - fs / 6), 5);
    if (fs >= 0 && fs < 2) fx.flash(0.35, PALETTE.gold);

    drawBackdrop(ctx, t, info, G, kick);
    // The exit band sits behind the content, so the letters fly up over it and out of the frame.
    drawExitWipe(ctx, t);
    drawTitleLetters(ctx, t, G, sweepU);
    drawSpudShadow(ctx, t, G);
    drawSpudCharacter(ctx, t, G, kick);
    drawSealCharacter(ctx, t, G, info.data);
    drawTaglineText(ctx, t, G);
    drawPunchUnderline(ctx, t, G);
    drawGlints(ctx, t, kick);
    drawPunchSparkle(ctx, t, G, B);

    // Bursts, in front of the title. Chips and sparks from the drop, and from the seal.
    drawBurst(ctx, B.dropChips, t, { colors: CHIP_COLOURS });
    drawSparks(ctx, B.dropSparks, t, SPARK_COLOURS);
    if (t >= T.seal) {
      drawBurst(ctx, B.sealChips, t - T.seal, { colors: CHIP_COLOURS });
      drawSparks(ctx, B.sealSparks, t - T.seal, SPARK_COLOURS);
    }

    drawHello(ctx, t, G);
  },
};
