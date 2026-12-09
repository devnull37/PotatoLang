// Scene 7: "Everything in the sack." (56.0 - 64.0, bars 28-31, full groove).
//
// Beats (local t, global = 56 + t):
//   0.00  wipe in from the left (gold edge, ease-out, no blank frames), header letters drop in, pop cue, 2-frame flash
//   1.00  a light sweep crosses the settled header (0.9 s)
//   0.50 + 0.5 i   tile i pops in (i = 0..7), one per beat, with sparks and a pop cue
//   0.50 - 6.50    the cards breathe on every beat; every beat from 56.0 to 63.5 has a pop
//   6.50           COLLAPSE: whoosh and pop. The cards recoil for 0.1 s, then are pulled into the centre
//   7.10 - 7.50    the core warms up as the last cards go in
//   7.50           Spud lands in the centre (boing), sprouts, wobbles, blinks; the camera pushes in
//   8.00           cut to scene 8 (its own final hit at 64.0)
//
// Every pop, press and landing sits on the 120 BPM grid. All text comes from data/facts.json.

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, withAlpha } from '../engine/color.js';
import { FAMILY } from '../engine/fonts.js';
import { layoutLetters, radialGradient } from '../engine/draw.js';
import { W, H, clamp, lerp, beatPhase, valueNoise1 } from '../engine/timeline.js';
import { spring, outCubic, inCubic, inOutCubic } from '../engine/ease.js';
import { drawSpud } from '../engine/spud.js';
import { burst, drawBurst } from '../engine/particles.js';
import { loadFacts } from '../data.js';
import { drawBackdrop, drawSparkles, drawSpeedLines, drawHalo, drawSparkBurst, sparkle, makeSprite } from './lib-s7-bg.js';
import {
  CW,
  CH,
  readSackFacts,
  drawCardBase,
  drawCardTitle,
  heroRepl,
  heroPlayground,
  heroExamples,
  heroVscode,
  heroFormatter,
  heroErrors,
  heroFacts,
  heroArt,
} from './lib-s7-tiles.js';

const START = 56;
const END = 64;
const DUR = END - START; // 8 s

// Layout (1920 x 1080). A 4 x 2 grid of cards fills the safe area below the header.
const GX = 96;
const GY = 264;
const GAP = 24;
const HEADER_X = 96;
const HEADER_Y = 200;
const HEADER_TEXT = 'Everything in the sack.';
const HEADER_SIZE = 120;
const HEADER_DROP = 120; // px the letters fall from above
const HEADER_BOX = { x: HEADER_X - 40, y: HEADER_Y - 150, w: 1300, h: 230 }; // settled header sprite

const WIPE = 0.3; // wipe-in duration (local s)
const SETTLE = 1.0; // local s: the header becomes a sprite, and the light sweep starts
const SWEEP = 0.9; // light sweep duration (s)
const TILE_POP = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0]; // local s, one per beat
const RUN_AT = 2.0; // local s inside the playground tile: 59.0 on the global clock
const COLLAPSE = 6.5; // local s = 62.5 global
const ANTIC = 0.1; // recoil before the pull (s)
const PULL = 0.55; // each card's pull into the core (s)
const PRE_GLOW = 6.9; // local s: the core starts to warm up as the cards gather
const SPUD_AT = 7.5; // local s = 63.5 global
const HEADER_GONE = COLLAPSE + HEADER_TEXT.length * 0.012 + 0.3; // every letter has faded by then
const SPUD_X = 960;
const SPUD_FEET = 712;
const SPUD_SIZE = 460; // the same size as scene 8's Spud, so the hard cut at 64.0 holds the scale
const CORE_X = 960;
const CORE_Y = 580;

/** 0..1 ramp that starts at `start` and lasts `dur` seconds. */
const ramp = (x, start, dur) => clamp((x - start) / dur, 0, 1);

const TILES = [
  { title: 'REPL', hero: (ctx, lt) => heroRepl(ctx, lt) },
  { title: 'Web playground', hero: (ctx, lt, D) => heroPlayground(ctx, lt, D) },
  { title: 'Examples', hero: (ctx, lt, D) => heroExamples(ctx, lt, D) },
  { title: 'VS Code', subtitle: 'extension', hero: (ctx, lt, D) => heroVscode(ctx, lt, D) },
  { title: 'Formatter', hero: (ctx, lt, D) => heroFormatter(ctx, lt, D) },
  { title: 'Friendly errors', hero: (ctx, lt, D) => heroErrors(ctx, lt, D) },
  { title: 'Potato facts', hero: (ctx, lt, D) => heroFacts(ctx, lt, D) },
  { title: 'draw potato', hero: (ctx, lt, D) => heroArt(ctx, lt, D) },
];

// Card top-left corners, the collapse order (a fixed shuffle) and the stereo pan per column.
const CARD_POS = TILES.map((_, i) => ({ x: GX + (i % 4) * (CW + GAP), y: GY + Math.floor(i / 4) * (CH + GAP) }));
const COLLAPSE_ORDER = TILES.map((_, i) => (i * 5) % 8);
const PAN_COL = [-0.6, -0.2, 0.2, 0.6];

// Pop bursts: sparks and a few chips from each card's top left corner.
const POP_BURSTS = TILES.map((_, i) => {
  const p = CARD_POS[i];
  return [
    burst({ seed: 31 + i, x: p.x + 40, y: p.y + 30, count: 9, speed: 460, angle: -Math.PI / 2 + 0.3, spread: Math.PI * 0.9, kind: 'spark', gravity: 520, life: 0.5, size: 16 }),
    burst({ seed: 61 + i, x: p.x + 30, y: p.y + 40, count: 5, speed: 340, angle: -Math.PI / 2 + 0.5, spread: Math.PI * 0.7, kind: 'chip', gravity: 1100, life: 0.7, size: 9, spin: 9 }),
  ];
});
// Landing dust: sparks and chips kick up from the ground line, behind Spud's body.
const LAND_SPARKS = burst({ seed: 97, x: SPUD_X, y: SPUD_FEET - 8, count: 40, speed: 780, angle: -Math.PI / 2, spread: Math.PI * 0.95, kind: 'spark', gravity: 900, life: 0.7, size: 22 });
const LAND_CHIPS = burst({ seed: 98, x: SPUD_X, y: SPUD_FEET - 8, count: 16, speed: 640, angle: -Math.PI / 2, spread: Math.PI * 1.1, kind: 'chip', gravity: 1100, life: 0.85, size: 14, spin: 10 });
// Dust puffs at the feet: offset, relative size and start delay (local s).
const LAND_DUST = [
  { dx: -190, k: 1.0, delay: 0 },
  { dx: 170, k: 0.85, delay: 0.06 },
  { dx: -70, k: 0.7, delay: 0.12 },
  { dx: 60, k: 0.65, delay: 0.16 },
];

// ---- cues -------------------------------------------------------------------------------------

/**
 * Click cues for a typed string. The k-th character is visible from local (popLocal + startLocal
 * + k / 14), see typedChars. The cue lands on the first frame where that character shows.
 */
function typeCues(popLocal, startLocal, text, pan, gain = 0.22) {
  const out = [];
  for (let k = 1; k <= text.length; k++) {
    const T = START + popLocal + startLocal + k / 14;
    out.push({ t: Math.ceil(T * 60 - 1e-9) / 60, sfx: 'click', gain, pan });
  }
  return out;
}

function buildCues(D) {
  const cues = [];
  cues.push({ t: START, sfx: 'whoosh', gain: 0.45, pan: -0.2 }); // wipe in
  cues.push({ t: START, sfx: 'pop', gain: 0.7 }); // header lands
  TILE_POP.forEach((p, i) => cues.push({ t: START + p, sfx: 'pop', gain: 0.72, pan: PAN_COL[i % 4] }));
  // Typing: REPL (tile 1), Playground (tile 2), Formatter (tile 5).
  cues.push(...typeCues(TILE_POP[0], 0.3, 'potato repl', PAN_COL[0]));
  cues.push(...typeCues(TILE_POP[1], 0.25, D.hello.code, PAN_COL[1]));
  cues.push({ t: START + TILE_POP[1] + RUN_AT, sfx: 'click', gain: 0.55, pan: PAN_COL[1] }); // Run pressed
  cues.push({ t: START + TILE_POP[1] + RUN_AT + 0.25, sfx: 'ding', gain: 0.28, pan: PAN_COL[1] }); // output appears, on the 8th note
  cues.push(...typeCues(TILE_POP[4], 0.25, 'potato tidy', PAN_COL[0]));
  // Groove pops on the beats after the tiles (60.5, 61.0, 61.5, 62.0).
  for (const b of [4.5, 5.0, 5.5, 6.0]) cues.push({ t: START + b, sfx: 'pop', gain: 0.42 });
  // Collapse (62.5), a pop on 63.0, and the landing (63.5).
  cues.push({ t: START + COLLAPSE, sfx: 'whoosh', gain: 0.7 });
  cues.push({ t: START + COLLAPSE, sfx: 'pop', gain: 0.5 });
  cues.push({ t: START + 7.0, sfx: 'pop', gain: 0.45 });
  cues.push({ t: START + SPUD_AT, sfx: 'boing', gain: 0.8 });
  cues.push({ t: START + SPUD_AT, sfx: 'pop', gain: 0.55 });
  return cues.sort((a, b) => a.t - b.t);
}

function loadCueFacts() {
  try {
    return loadFacts();
  } catch {
    return {}; // gather not run yet: the cue text lengths fall back to the defaults
  }
}

const CUES = buildCues(readSackFacts(loadCueFacts()));

// ---- data (parsed once per facts object) -------------------------------------------------------

let factsCache = { src: null, value: null };
function sackFacts(data) {
  if (factsCache.src !== data) factsCache = { src: data, value: readSackFacts(data) };
  return factsCache.value;
}

// ---- header ------------------------------------------------------------------------------------

let headerLetters = null;
let headerSprite = null;
let sheenCanvas = null;

/** Glyph origins for the header, measured once (the engine's drawTextLetters measures every call). */
function getHeaderLetters(ctx) {
  if (!headerLetters) headerLetters = layoutLetters(ctx, HEADER_TEXT, { font: FAMILY.display, size: HEADER_SIZE });
  return headerLetters;
}

/** The letters, live: each drops in with a spring, and falls and fades during the collapse. */
function drawHeaderLetters(ctx, t) {
  const { letters } = getHeaderLetters(ctx);
  const cyOff = -HEADER_SIZE * 0.36;
  // Ember extrusion first, then the gold face on top; both use the same letter motion.
  for (const [color, dy] of [[PALETTE.ember, 8], [PALETTE.gold, 0]]) {
    letters.forEach((L, i) => {
      const k = t - i * (2 / 60); // a two-frame stagger between letters
      const alphaIn = clamp(k * 12); // about five frames of alpha in
      if (alphaIn <= 0) return;
      const s = spring(k, { freq: 2.3, damping: 0.42 });
      const o = inCubic(ramp(t, COLLAPSE + i * 0.012, 0.3));
      const sc = 0.6 + 0.4 * s;
      const cx = L.w / 2;
      ctx.save();
      ctx.globalAlpha = ctx.globalAlpha * alphaIn * (1 - o);
      ctx.font = `${HEADER_SIZE}px ${FAMILY.display}, monospace`;
      ctx.fillStyle = color;
      ctx.translate(HEADER_X + L.x, HEADER_Y + dy);
      ctx.translate(0, (1 - s) * -HEADER_DROP - o * 80);
      ctx.translate(cx, cyOff);
      ctx.rotate((1 - s) * 0.32 * (i % 2 ? -1 : 1));
      ctx.scale(sc, sc);
      ctx.translate(-cx, -cyOff);
      ctx.fillText(L.ch, 0, 0);
      ctx.restore();
    });
  }
}

/** The light sweep: a soft diagonal band of cream that crosses the settled header once (p 0..1). */
function drawSheen(ctx, p) {
  const { w, h } = HEADER_BOX;
  if (!sheenCanvas) sheenCanvas = createCanvas(w, h);
  const c = sheenCanvas.getContext('2d');
  c.globalCompositeOperation = 'source-over';
  c.clearRect(0, 0, w, h);
  c.drawImage(headerSprite, 0, 0);
  c.globalCompositeOperation = 'source-atop'; // the band only lands on the letters
  const bx = -0.2 * w + p * 1.4 * w;
  const g = c.createLinearGradient(bx - 100, 0, bx + 100, h);
  g.addColorStop(0, withAlpha(PALETTE.cream, 0));
  g.addColorStop(0.5, withAlpha(PALETTE.cream, 0.6));
  g.addColorStop(1, withAlpha(PALETTE.cream, 0));
  c.fillStyle = g;
  c.fillRect(0, 0, w, h);
  c.globalCompositeOperation = 'source-over';
  ctx.drawImage(sheenCanvas, HEADER_BOX.x, HEADER_BOX.y);
}

function drawHeader(ctx, t) {
  if (t >= SETTLE && t < COLLAPSE) {
    if (!headerSprite) {
      headerSprite = makeSprite(HEADER_BOX.w, HEADER_BOX.h, (c) => {
        c.translate(-HEADER_BOX.x, -HEADER_BOX.y);
        drawHeaderLetters(c, 2); // the settled pose: the entrance is over and the exit has not started
      });
    }
    const p = clamp((t - SETTLE) / SWEEP);
    if (p > 0 && p < 1) drawSheen(ctx, p);
    else ctx.drawImage(headerSprite, HEADER_BOX.x, HEADER_BOX.y);
    return;
  }
  drawHeaderLetters(ctx, t);
}

// ---- tiles -------------------------------------------------------------------------------------

/**
 * Pose of tile i at local time t: centre, scale, rotation, alpha, the local time since its pop and
 * q, the collapse progress (0 before COLLAPSE, 1 when the card has reached the core).
 */
function tileState(t, i) {
  const pop = TILE_POP[i];
  if (t < pop) return null;
  const lt = t - pop;
  const p = CARD_POS[i];
  const s = spring(lt, { freq: 2.5, damping: 0.4 });
  let sc = 0.5 + 0.5 * s;
  let alpha = clamp((lt * 60) / 3);
  let rot = (1 - s) * (i % 2 ? 0.06 : -0.06);
  let cx = p.x + CW / 2;
  let cy = p.y + CH / 2 + Math.sin(t * 1.7 + i * 1.3) * 2.5;
  let q = 0;

  // Beat groove: every card breathes on the beat once it is in.
  if (lt >= 0.5 && t < COLLAPSE) sc *= 1 + 0.012 * Math.exp(-beatPhase(t) * 6);

  if (t >= COLLAPSE) {
    // Anticipation: a short recoil away from the core, then the pull into it.
    const dx = cx - CORE_X;
    const dy = cy - CORE_Y;
    const len = Math.hypot(dx, dy) || 1;
    const recoil = Math.sin(Math.PI * ramp(t, COLLAPSE, ANTIC));
    cx += (dx / len) * 18 * recoil;
    cy += (dy / len) * 18 * recoil;
    sc *= 1 + 0.03 * recoil;
    q = inCubic(ramp(t, COLLAPSE + ANTIC + COLLAPSE_ORDER[i] * 0.012, PULL));
    cx = lerp(cx, CORE_X, q);
    cy = lerp(cy, CORE_Y, q);
    sc *= 1 - 0.94 * q;
    rot += q * (i % 2 ? 1.1 : -1.1);
    alpha *= 1 - clamp((q - 0.75) / 0.25);
  }
  return { lt, cx, cy, sc, rot, alpha, q };
}

function drawTile(ctx, i, st, D, k) {
  if (st.alpha <= 0.001 || st.sc <= 0.001) return;
  const tile = TILES[i];
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * st.alpha * k;
  ctx.translate(st.cx, st.cy);
  ctx.rotate(st.rot);
  ctx.scale(st.sc, st.sc);
  ctx.translate(-CW / 2, -CH / 2);
  drawCardBase(ctx);
  drawCardTitle(ctx, { index: i + 1, title: tile.title, subtitle: tile.subtitle ?? null, lt: st.lt - 0.02 });
  tile.hero(ctx, st.lt, D);
  ctx.restore();
}

function drawTiles(ctx, t, D) {
  for (let i = 0; i < TILES.length; i++) {
    const st = tileState(t, i);
    if (!st) continue;
    // Motion trail: the same card a few frames back, faint, while it is being pulled in.
    if (st.q > 0.02) {
      const ghost = tileState(t - 0.07, i);
      if (ghost && ghost.q > 0) drawTile(ctx, i, ghost, D, 0.22);
    }
    drawTile(ctx, i, st, D, 1);
  }
}

function drawPopBursts(ctx, t) {
  TILE_POP.forEach((pop, i) => {
    if (t < pop) return;
    const [sparks, chips] = POP_BURSTS[i];
    drawSparkBurst(ctx, sparks, t - pop, [PALETTE.gold, PALETTE.amber, PALETTE.skin]);
    drawBurst(ctx, chips, t - pop, { colors: [PALETTE.skin, PALETTE.amber, PALETTE.gold] });
  });
}

// ---- Spud's landing ----------------------------------------------------------------------------

/** Six slow sparkles that orbit Spud once it has landed. */
function drawCoreSparkles(ctx, t, lt) {
  for (let i = 0; i < 6; i++) {
    const ang = t * 0.6 + (i / 6) * Math.PI * 2;
    const rr = 250 + 40 * Math.sin(t * 1.3 + i);
    const grow = clamp(lt / 0.4 - i * 0.05);
    sparkle(ctx, CORE_X + Math.cos(ang) * rr, CORE_Y - 20 + Math.sin(ang) * rr * 0.55, (10 + 6 * Math.sin(t * 3 + i)) * grow, PALETTE.gold, grow);
  }
}

/** A warm pool of light on the ground under Spud. a 0..1. */
function drawLightPool(ctx, a) {
  if (a <= 0.001) return;
  ctx.save();
  ctx.translate(SPUD_X, SPUD_FEET);
  ctx.scale(1, 0.22);
  ctx.fillStyle = radialGradient(ctx, 0, 0, 0, 420, [[0, withAlpha(PALETTE.gold, 0.32 * a)], [1, withAlpha(PALETTE.gold, 0)]]);
  ctx.fillRect(-420, -420, 840, 840);
  ctx.restore();
}

/** Soft dust puffs that roll out from the feet and fade, drawn behind Spud's body. */
function drawLandingDust(ctx, lt) {
  for (const d of LAND_DUST) {
    const u = clamp((lt - d.delay) / 0.7);
    if (u <= 0 || u >= 1) continue;
    const r = (60 + 170 * outCubic(u)) * d.k;
    ctx.save();
    ctx.globalAlpha = ctx.globalAlpha * 0.45 * Math.pow(1 - u, 1.5);
    ctx.translate(SPUD_X + d.dx, SPUD_FEET - 6);
    ctx.scale(1, 0.28);
    ctx.fillStyle = radialGradient(ctx, 0, 0, 0, r, [[0, PALETTE.skin], [1, withAlpha(PALETTE.skin, 0)]]);
    ctx.fillRect(-r, -r, r * 2, r * 2);
    ctx.restore();
  }
}

/** Spud: the core warms up, then he lands with squash, a sprout, a wobble and a blink. */
function drawSpudCore(ctx, t) {
  const lt = t - SPUD_AT;
  if (lt < 0) {
    const warm = clamp((t - PRE_GLOW) / (SPUD_AT - PRE_GLOW));
    if (warm > 0) drawHalo(ctx, CORE_X, CORE_Y, 360 + 40 * warm, 0.7 * warm, t);
    return;
  }
  const land = clamp(lt / 0.3);
  drawHalo(ctx, CORE_X, CORE_Y, 400 + 40 * land, 0.7 + 0.3 * land, t);
  drawLightPool(ctx, land);
  drawLandingDust(ctx, lt);
  drawCoreSparkles(ctx, t, lt);
  drawSparkBurst(ctx, LAND_SPARKS, lt, [PALETTE.gold, PALETTE.amber, PALETTE.cream]);
  drawBurst(ctx, LAND_CHIPS, lt, { colors: [PALETTE.skin, PALETTE.amber, PALETTE.gold] });
  const grow = spring(lt, { freq: 2.8, damping: 0.3 });
  if (grow > 0.01) {
    drawSpud(ctx, {
      x: SPUD_X,
      y: SPUD_FEET,
      size: SPUD_SIZE * Math.max(0, grow),
      squash: 0.2 * Math.exp(-lt * 8), // wide and short on landing, volume kept, then relaxes
      rotation: 0.05 * Math.sin(lt * 14) * Math.exp(-lt * 4), // a small wobble after the landing
      sprout: outCubic(clamp(lt / 0.4)),
      blink: Math.sin(Math.PI * ramp(lt, 0.32, 0.14)), // blinks at 63.82-63.96
      mouth: lt < 0.25 ? 'smile' : 'grin',
      cheeks: 1,
    });
  }
}

export default {
  id: 's7-sack',
  start: START,
  end: END,
  cues: CUES,
  draw(ctx, t, info) {
    if (t < 0 || t > DUR) return;
    const D = sackFacts(info.data);

    // Wipe in from the left, an ease-out whip (BRIEF: entrances ease out). An ease-in start left
    // about four blank frames after the 56.0 flash, so the edge now moves from the first frame.
    const wipe = outCubic(clamp(t / WIPE));
    const edge = wipe >= 1 ? W + 40 : -40 + (W + 80) * wipe;

    // Camera: a slow drift for the foreground, and a push-in into the cut.
    const cam = { x: valueNoise1(t * 0.3, 4) * 16, y: valueNoise1(t * 0.27, 9) * 10 };
    const zoom = 1 + 0.12 * inCubic(ramp(t, COLLAPSE, 1.5));

    if (t < 2 / 60) info.fx.flash(0.3, PALETTE.gold);
    if (t >= SPUD_AT && t < SPUD_AT + 0.14) info.fx.shake(6 * (1 - (t - SPUD_AT) / 0.14), 5);

    ctx.save();
    if (edge < W) {
      ctx.beginPath();
      ctx.rect(0, 0, Math.max(0, edge), H);
      ctx.clip();
    }
    drawBackdrop(ctx, cam);
    drawSparkles(ctx, t, { alpha: clamp(1 - ramp(t, COLLAPSE, 0.6)) });

    ctx.save();
    ctx.translate(W / 2, H / 2);
    ctx.scale(zoom, zoom);
    ctx.translate(-W / 2 + cam.x, -H / 2 + cam.y);
    if (t < HEADER_GONE) drawHeader(ctx, t);
    if (t >= COLLAPSE && t < 7.6) drawSpeedLines(ctx, CORE_X, CORE_Y, ramp(t, COLLAPSE, 1.0), { alpha: 0.3 });
    drawTiles(ctx, t, D);
    drawPopBursts(ctx, t);
    drawSpudCore(ctx, t);
    ctx.restore();

    ctx.restore();

    // The gold leading edge of the wipe, drawn over the clipped scene.
    if (t < WIPE && edge > -20) {
      ctx.save();
      ctx.shadowColor = withAlpha(PALETTE.gold, 0.8);
      ctx.shadowBlur = 40;
      ctx.fillStyle = PALETTE.gold;
      ctx.fillRect(edge - 6, 0, 6, H);
      ctx.restore();
    }
  },
};
