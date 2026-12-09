// Scene 7 backdrop: soil base, warm glows, a faint sack weave, drifting bokeh (parallax),
// twinkling sparkles and the radial speed lines used during the collapse.
// Everything is a pure function of time, so a frame always renders the same pixels.

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, withAlpha } from '../engine/color.js';
import { W, H, clamp, hash01, beatPhase, BEAT } from '../engine/timeline.js';
import { radialGradient, fillRoundRect, strokeRoundRect } from '../engine/draw.js';
import { outCubic } from '../engine/ease.js';
import { burstPositions } from '../engine/particles.js';

// Weave: long diagonal strokes every PERIOD px, both directions, drawn as one path.
const WEAVE_PERIOD = 26;

function drawWeave(ctx) {
  ctx.save();
  ctx.strokeStyle = withAlpha(PALETTE.ember, 0.045);
  ctx.lineWidth = 2;
  ctx.beginPath();
  for (let k = -H; k < W + H; k += WEAVE_PERIOD) {
    ctx.moveTo(k, 0);
    ctx.lineTo(k + H, H);
    ctx.moveTo(k, H);
    ctx.lineTo(k + H, 0);
  }
  ctx.stroke();
  ctx.restore();
}

// Large soft discs at three depths. `depth` 0 (far, slow) .. 1 (near, fast).
const BOKEH = [
  { x: 260, y: 180, r: 420, depth: 0.25, color: PALETTE.gold, a: 0.1, seed: 3 },
  { x: 1700, y: 120, r: 360, depth: 0.45, color: PALETTE.ember, a: 0.12, seed: 8 },
  { x: 1560, y: 1010, r: 520, depth: 0.2, color: PALETTE.ember, a: 0.1, seed: 13 },
  { x: 120, y: 960, r: 300, depth: 0.6, color: PALETTE.gold, a: 0.07, seed: 21 },
  { x: 960, y: 1120, r: 480, depth: 0.35, color: PALETTE.ember, a: 0.08, seed: 34 },
];

// The backdrop is built once into an overscanned layer (soil, warm glows, weave, bokeh). Each frame
// is then a single blit, shifted by the camera drift. Every full-frame blit costs real time, so
// the parallax comes from one shift of the far layer against the cards, not from several layers.
const OVERSCAN = 32; // px of spare edge, so a small shift never shows an edge

function makeCanvas(w, h, draw) {
  const c = createCanvas(w, h);
  draw(c.getContext('2d'), w, h);
  return c;
}

/** An offscreen sprite drawn once with `draw(ctx)`. */
export function makeSprite(w, h, draw) {
  return makeCanvas(w, h, (ctx) => draw(ctx));
}

let baseLayer = null;

function getBaseLayer() {
  if (baseLayer) return baseLayer;
  baseLayer = makeCanvas(W + OVERSCAN * 2, H + OVERSCAN * 2, (ctx) => {
    ctx.fillStyle = PALETTE.soil;
    ctx.fillRect(0, 0, W + OVERSCAN * 2, H + OVERSCAN * 2);
    ctx.translate(OVERSCAN, OVERSCAN);
    // Warm light from the top left and the bottom right.
    ctx.fillStyle = radialGradient(ctx, 380, 120, 0, 1100, [[0, withAlpha(PALETTE.gold, 0.16)], [1, withAlpha(PALETTE.gold, 0)]]);
    ctx.fillRect(0, 0, 1480, 1220);
    ctx.fillStyle = radialGradient(ctx, 1640, 1000, 0, 950, [[0, withAlpha(PALETTE.ember, 0.14)], [1, withAlpha(PALETTE.ember, 0)]]);
    ctx.fillRect(690, 50, 1230, 1030);
    drawWeave(ctx);
    // Bokeh discs: large, soft and faint, at a few depths.
    for (const b of BOKEH) {
      ctx.fillStyle = radialGradient(ctx, b.x, b.y, 0, b.r, [[0, withAlpha(b.color, b.a)], [1, withAlpha(b.color, 0)]]);
      ctx.fillRect(b.x - b.r, b.y - b.r, b.r * 2, b.r * 2);
    }
  });
  return baseLayer;
}

/**
 * Full backdrop. cam = {x, y} is the slow drift of the camera (px). The backdrop follows the
 * camera at 0.2, so the cards (which follow it at 1) move past it: a subtle parallax.
 */
export function drawBackdrop(ctx, cam) {
  ctx.drawImage(getBaseLayer(), -OVERSCAN + Math.round(cam.x * 0.2), -OVERSCAN + Math.round(cam.y * 0.2));
}

/** A four-point sparkle centred on (x, y), radius r. Fill colour set by the caller. */
export function sparkle(ctx, x, y, r, color, alpha = 1) {
  if (r <= 0.2 || alpha <= 0) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.translate(x, y);
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.moveTo(0, -r);
  ctx.quadraticCurveTo(0, 0, r, 0);
  ctx.quadraticCurveTo(0, 0, 0, r);
  ctx.quadraticCurveTo(0, 0, -r, 0);
  ctx.quadraticCurveTo(0, 0, 0, -r);
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}

// Fixed sparkle positions, all outside the card grid (the grid sits in x 96..1824, y 264..984).
const SPARKLE_SPOTS = [
  [44, 150, 9], [1872, 118, 12], [1868, 470, 9], [1880, 905, 11], [40, 640, 10], [64, 1012, 12],
  [560, 1044, 8], [1340, 1040, 10], [1706, 1032, 9], [1500, 236, 7], [1290, 70, 6], [700, 70, 7],
];
const SPARKLES = SPARKLE_SPOTS.map(([x, y, r], i) => ({ x, y, r, phase: hash01(i, 101) }));

/** Twinkling sparkles. They pulse on the beat, each with its own phase offset. */
export function drawSparkles(ctx, t, { alpha = 1, color = PALETTE.gold } = {}) {
  for (const s of SPARKLES) {
    const beats = t / BEAT + s.phase * 4;
    const pulse = Math.exp(-(((beats % 1) + 1) % 1) * 5);
    const twinkle = 0.5 + 0.5 * Math.sin(t * 2.1 + s.phase * 20);
    sparkle(ctx, s.x, s.y, s.r * (0.7 + 0.5 * pulse), color, alpha * (0.2 + 0.5 * twinkle) * (0.6 + 0.4 * pulse));
  }
}

/**
 * Radial speed lines around (cx, cy). p 0..1 is the collapse progress; the lines fly out and fade
 * in the middle of the move.
 */
export function drawSpeedLines(ctx, cx, cy, p, { alpha = 0.3, color = PALETTE.gold } = {}) {
  const a = alpha * Math.sin(Math.PI * clamp(p, 0, 1));
  if (a <= 0.01) return;
  ctx.save();
  ctx.strokeStyle = withAlpha(color, a);
  ctx.lineCap = 'round';
  const n = 18;
  const push = outCubic(clamp(p, 0, 1));
  for (let i = 0; i < n; i++) {
    const ang = (i / n) * Math.PI * 2 + hash01(i, 5) * 0.2;
    const r0 = 380 + 380 * push + hash01(i, 9) * 80;
    const len = 90 + hash01(i, 13) * 180;
    ctx.lineWidth = 1.5 + hash01(i, 17) * 3;
    ctx.beginPath();
    ctx.moveTo(cx + Math.cos(ang) * r0, cy + Math.sin(ang) * r0);
    ctx.lineTo(cx + Math.cos(ang) * (r0 + len), cy + Math.sin(ang) * (r0 + len));
    ctx.stroke();
  }
  ctx.restore();
}

/** Soft gold glow behind Spud. strength 0..1. Pulses on the beat. */
export function drawHalo(ctx, cx, cy, r, strength, t) {
  if (strength <= 0.001) return;
  const pulse = 0.94 + 0.06 * Math.exp(-6 * beatPhase(t)); // a soft pump on the beat, not a snap
  ctx.save();
  ctx.fillStyle = radialGradient(ctx, cx, cy, 0, r * pulse, [
    [0, withAlpha(PALETTE.gold, 0.55 * strength)],
    [0.45, withAlpha(PALETTE.ember, 0.22 * strength)],
    [1, withAlpha(PALETTE.ember, 0)],
  ]);
  ctx.fillRect(cx - r, cy - r, r * 2, r * 2); // the gradient ends at r * pulse <= r, so this covers it all
  ctx.restore();
}

/**
 * Pop and landing sparks drawn as four-point sparkles (no shadow blur, which is costly per
 * particle). Uses the particle positions from engine/particles.js. colors: hex list.
 */
export function drawSparkBurst(ctx, b, t, colors) {
  if (t < 0) return;
  const pos = burstPositions(b, t);
  b.particles.forEach((p, i) => {
    if (t > p.L) return;
    const u = t / p.L;
    const [x, y] = pos[i];
    sparkle(ctx, x, y, Math.max(2.5, p.s * 0.45) * (1 - u * 0.5), colors[p.color % colors.length], 1 - u);
  });
}

/** A filled rounded panel with an optional 2 px inner stroke. Used by the tile heroes. */
export function panel(ctx, x, y, w, h, r, fill, stroke = null) {
  ctx.save();
  fillRoundRect(ctx, x, y, w, h, r, fill);
  if (stroke) strokeRoundRect(ctx, x + 1, y + 1, w - 2, h - 2, Math.max(0, r - 1), stroke, 2);
  ctx.restore();
}
