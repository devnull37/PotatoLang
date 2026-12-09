// Scene 2 helpers: the big extruded PotatoLang letters (gold face, ember side walls).
// Pure drawing functions: the caller sets the transform and alpha, this draws one glyph
// at the origin (baseline-left) of the current transform.
//
// Performance: the soft drop shadow of each glyph is a blurred sprite baked once per glyph,
// so a frame draws it with one drawImage instead of a live blur.

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, lighten, mix, withAlpha } from '../engine/color.js';
import { FAMILY, font } from '../engine/fonts.js';
import { layoutLetters, linearGradient } from '../engine/draw.js';

export const TITLE_TEXT = 'PotatoLang';
export const TITLE_SIZE = 230;

// Extrusion: DEPTH solid copies, stepped down and to the right. Far copies are darker.
const DEPTH = 14;
const STEP_X = 0.75;
const STEP_Y = 1.05;
const SIDE_COLOURS = Array.from({ length: DEPTH }, (_, i) => mix(PALETTE.ember, PALETTE.bark, (i + 0.5) / DEPTH));
const FACE_STOPS = [
  [0, lighten(PALETTE.gold, 0.22)],
  [0.5, PALETTE.gold],
  [1, PALETTE.ember],
];

// Soft shadow: blur radius, drop, and strength (black at this alpha).
const SHADOW_BLUR = 34;
const SHADOW_DROP = 24;
const SHADOW_ALPHA = 0.6;
const PAD = 50; // room around a glyph for its blur

let layoutCache = null;
const spriteCache = new Map();
const scratch = createCanvas(4, 4).getContext('2d');

/** Per-letter layout of the title at TITLE_SIZE (kerning-aware). Memoised: fonts never change. */
export function titleLayout(ctx) {
  if (!layoutCache) {
    layoutCache = layoutLetters(ctx, TITLE_TEXT, { font: FAMILY.display, size: TITLE_SIZE, letterSpacing: 0 });
  }
  return layoutCache;
}

/**
 * One glyph, fully baked into a sprite: soft drop shadow, extruded side walls, gold face and
 * rim. The glyph origin (baseline-left) sits at (ox, oy) inside the sprite, so drawing the sprite
 * at (-ox, -oy) puts the glyph origin at the current transform's origin.
 * Baked once per glyph and size. Glyph shapes never change, so the bake is exact.
 */
function bakeGlyph(ch, size) {
  const key = `${ch}|${size}`;
  let sp = spriteCache.get(key);
  if (sp) return sp;
  scratch.font = font(FAMILY.display, size);
  const adv = scratch.measureText(ch).width;
  const m = scratch.measureText('H');
  const asc = m.fontBoundingBoxAscent ?? size * 0.92;
  const desc = m.fontBoundingBoxDescent ?? size * 0.22;
  const w = Math.ceil(adv + 2 * PAD + STEP_X * DEPTH);
  const h = Math.ceil(asc + desc + 2 * PAD + STEP_Y * DEPTH);
  const canvas = createCanvas(w, h);
  const c = canvas.getContext('2d');
  const ox = PAD;
  const oy = PAD + asc;
  const drop = SHADOW_DROP * (size / TITLE_SIZE);
  c.font = font(FAMILY.display, size);
  c.textAlign = 'left';
  c.textBaseline = 'alphabetic';
  // Shadow: the glyph is drawn far to the left and its shadow is offset back, so only the blur shows.
  const OFF = 4000;
  c.save();
  c.shadowColor = withAlpha('#000000', SHADOW_ALPHA);
  c.shadowBlur = SHADOW_BLUR;
  c.shadowOffsetX = OFF;
  c.shadowOffsetY = drop;
  c.fillStyle = '#000000';
  c.fillText(ch, ox - OFF, oy);
  c.restore();
  // Side walls: far copies first, so the near ones overlap them.
  for (let k = DEPTH; k >= 1; k--) {
    c.fillStyle = SIDE_COLOURS[k - 1];
    c.fillText(ch, ox + k * STEP_X, oy + k * STEP_Y);
  }
  // Face: vertical gradient in glyph space, then a faint rim.
  c.fillStyle = linearGradient(c, ox, oy - 0.76 * size, ox, oy + 0.02 * size, FACE_STOPS);
  c.fillText(ch, ox, oy);
  c.lineJoin = 'round';
  c.lineWidth = Math.max(1.5, size * 0.011);
  c.strokeStyle = withAlpha(PALETTE.straw, 0.3);
  c.strokeText(ch, ox, oy);
  sp = { canvas, ox, oy, w, h };
  spriteCache.set(key, sp);
  return sp;
}

let titleBake = null;

/**
 * The whole title at rest, as one sprite. While every letter is settled and unmoving, the title is
 * drawn with one drawImage. Its origin is at (PAD, oy) in the sprite, so draw it at (x - PAD, y - oy).
 */
export function bakeTitle(layout) {
  if (titleBake) return titleBake;
  const first = bakeGlyph(layout.letters[0].ch, TITLE_SIZE);
  const w = Math.ceil(layout.total + 2 * PAD + STEP_X * DEPTH);
  const canvas = createCanvas(w, first.h);
  const c = canvas.getContext('2d');
  for (const L of layout.letters) {
    const sp = bakeGlyph(L.ch, TITLE_SIZE);
    c.drawImage(sp.canvas, L.x, first.oy - sp.oy);
  }
  // Coverage of the letter faces only (no shadow, no side walls). The light sweep is clipped to it.
  const mask = createCanvas(w, first.h);
  const mc = mask.getContext('2d');
  mc.font = font(FAMILY.display, TITLE_SIZE);
  mc.textAlign = 'left';
  mc.textBaseline = 'alphabetic';
  mc.fillStyle = '#ffffff';
  for (const L of layout.letters) mc.fillText(L.ch, L.x + PAD, first.oy);
  titleBake = { canvas, mask, sweep: createCanvas(w, first.h), ox: PAD, oy: first.oy, w, h: first.h };
  return titleBake;
}

/**
 * A soft light sweep across the title faces: a cream band that travels left to right as u goes
 * 0 to 1 (eased). Drawn over the baked title at (x, y), clipped to the letter faces.
 */
export function drawTitleSweep(ctx, bt, x, y, u) {
  if (!bt || u <= 0 || u >= 1) return;
  const c = bt.sweep.getContext('2d');
  const e = 0.5 - 0.5 * Math.cos(Math.PI * u);
  const cx = -120 + (bt.w + 240) * e;
  c.globalCompositeOperation = 'source-over';
  c.clearRect(0, 0, bt.w, bt.h);
  const g = c.createLinearGradient(cx - 90, 0, cx + 90, 0);
  g.addColorStop(0, withAlpha(PALETTE.cream, 0));
  g.addColorStop(0.5, withAlpha(PALETTE.cream, 0.95));
  g.addColorStop(1, withAlpha(PALETTE.cream, 0));
  c.fillStyle = g;
  c.fillRect(0, 0, bt.w, bt.h);
  c.globalCompositeOperation = 'destination-in';
  c.drawImage(bt.mask, 0, 0);
  c.globalCompositeOperation = 'source-over';
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * 0.75;
  ctx.drawImage(bt.sweep, x, y);
  ctx.restore();
}

/**
 * Draw one extruded glyph at the origin of the current transform. Fast: one drawImage.
 * alpha multiplies the sprite (the glyph fades in as a whole).
 */
export function drawGlyph(c, ch, size = TITLE_SIZE, alpha = 1) {
  if (alpha <= 0.001) return;
  const sp = bakeGlyph(ch, size);
  c.save();
  c.globalAlpha = c.globalAlpha * Math.min(1, alpha);
  c.drawImage(sp.canvas, -sp.ox, -sp.oy, sp.w, sp.h);
  c.restore();
}
