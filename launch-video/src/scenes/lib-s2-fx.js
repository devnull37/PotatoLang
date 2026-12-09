// Scene 2 helpers: backdrop layers (gradient, halo, sunburst, rings, drifting chips), sparkle
// glints and sparks, and the scalloped "1.0 RUSSET" seal. All functions are pure in their arguments.
//
// Performance: no live blur in the hot paths. Glows are radial gradients, the static base is a
// cached canvas, and sparks are plain circles (the engine's drawBurst blurs every spark).

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, lighten, withAlpha } from '../engine/color.js';
import { FAMILY } from '../engine/fonts.js';
import { burstPositions } from '../engine/particles.js';
import { clearShadow, drawText, linearGradient, radialGradient, setShadow } from '../engine/draw.js';
import { W, H } from '../engine/timeline.js';

const HALO_BOOST_R = 560; // radius of the impact boost, px (drawn only for ~2 s after each impact)

let baseCanvas = null;

/** Gold haze behind the title, as colour stops (intensity k scales the alpha). */
function haloStops(k) {
  return [
    [0, withAlpha(PALETTE.ember, 0.4 * k)],
    [0.38, withAlpha(PALETTE.ember, 0.13 * k)],
    [1, withAlpha(PALETTE.ember, 0)],
  ];
}

/**
 * Base: loam at the top-left, soil in the middle, night at the bottom-right, a faint sunburst of
 * gold wedges around (sunX, sunY), and the warm halo behind the title. Built once into a cached
 * canvas, because none of it moves.
 */
export function drawBase(ctx, sunX, sunY) {
  if (!baseCanvas) {
    baseCanvas = createCanvas(W, H);
    const bc = baseCanvas.getContext('2d');
    bc.fillStyle = linearGradient(bc, 0, 0, W, H, [PALETTE.loam, PALETTE.soil, PALETTE.night]);
    bc.fillRect(0, 0, W, H);
    bc.save();
    bc.translate(sunX, sunY);
    bc.rotate(0.3);
    bc.beginPath();
    const wedges = 14;
    const R = 2400;
    for (let i = 0; i < wedges; i++) {
      const a0 = ((2 * i) / (2 * wedges)) * Math.PI * 2;
      const a1 = ((2 * i + 1) / (2 * wedges)) * Math.PI * 2;
      bc.moveTo(0, 0);
      bc.lineTo(Math.cos(a0) * R, Math.sin(a0) * R);
      bc.lineTo(Math.cos(a1) * R, Math.sin(a1) * R);
      bc.closePath();
    }
    bc.fillStyle = withAlpha(PALETTE.gold, 0.022);
    bc.fill();
    bc.restore();
    bc.fillStyle = radialGradient(bc, sunX, sunY, 0, 1050, haloStops(1));
    bc.fillRect(0, 0, W, H);
  }
  ctx.drawImage(baseCanvas, 0, 0, W, H);
}

/** Extra halo on an impact (k is the boost, 0 = none). Limited to a small box, so it stays cheap. */
export function drawHaloBoost(ctx, cx, cy, k) {
  if (k <= 0.01) return;
  const R = HALO_BOOST_R;
  ctx.fillStyle = radialGradient(ctx, cx, cy, 0, R, haloStops(k));
  ctx.fillRect(cx - R, cy - R, 2 * R, 2 * R);
}

/** A thin ring (stroke). Used for background rings and shockwaves. */
export function drawRing(ctx, cx, cy, r, width, color, alpha) {
  if (alpha <= 0.001 || r <= 0 || width <= 0) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * Math.min(1, alpha);
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.stroke();
  ctx.restore();
}

/** Potato-chip outline (wobbly ellipse with a scalloped edge), centred on the origin. */
export function chipPath(ctx, r, phase = 0) {
  const n = 10;
  ctx.beginPath();
  for (let i = 0; i <= n; i++) {
    const th = (i / n) * Math.PI * 2;
    const rr = r * (0.84 + 0.16 * Math.sin(3 * th + phase));
    const px = Math.cos(th) * rr * 1.2;
    const py = Math.sin(th) * rr * 0.7;
    if (i === 0) ctx.moveTo(px, py);
    else ctx.lineTo(px, py);
  }
  ctx.closePath();
}

/** A background chip: flat colour with a thin Spud-brown edge, at a given depth alpha. */
export function drawBgChip(ctx, x, y, r, rot, color, alpha, phase = 0, edge = PALETTE.spudStroke) {
  if (alpha <= 0.001) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.translate(x, y);
  ctx.rotate(rot);
  chipPath(ctx, r, phase);
  ctx.fillStyle = color;
  ctx.fill();
  ctx.lineJoin = 'round';
  ctx.lineWidth = Math.max(2, r * 0.07);
  ctx.strokeStyle = edge;
  ctx.stroke();
  ctx.restore();
}

/** Four-point sparkle glint centred on (x, y), with a soft gradient glow. s is the half-length in px. */
export function drawGlint(ctx, x, y, s, alpha, color = PALETTE.cream, glow = PALETTE.gold) {
  if (alpha <= 0.001 || s <= 0.5) return;
  const k = s * 0.14;
  const gr = s * 2.2;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * Math.min(1, alpha);
  ctx.fillStyle = radialGradient(ctx, x, y, 0, gr, [
    [0, withAlpha(glow, 0.5)],
    [1, withAlpha(glow, 0)],
  ]);
  ctx.fillRect(x - gr, y - gr, 2 * gr, 2 * gr);
  ctx.translate(x, y);
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.moveTo(0, -s);
  ctx.quadraticCurveTo(k, -k, s, 0);
  ctx.quadraticCurveTo(k, k, 0, s);
  ctx.quadraticCurveTo(-k, k, -s, 0);
  ctx.quadraticCurveTo(-k, -k, 0, -s);
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}

/**
 * Sparks from a burst, drawn as plain circles: a soft halo, a coloured core and a cream centre.
 * Additive ('lighter') so they read as light on the dark soil, not as grey bubbles.
 * Same particle data and positions as the engine burst (burst() / burstPositions()).
 * t is the time since the burst started.
 */
export function drawSparks(ctx, b, t, colours) {
  if (t < 0) return;
  const pos = burstPositions(b, t);
  ctx.save();
  ctx.globalCompositeOperation = 'lighter';
  for (let i = 0; i < b.particles.length; i++) {
    const p = b.particles[i];
    if (t > p.L) continue;
    const u = t / p.L;
    const fade = 1 - u;
    if (fade <= 0.001) continue;
    const [x, y] = pos[i];
    const col = colours[p.color % colours.length];
    const r = Math.max(1, p.s * 0.28 * (1 - u * 0.5));
    // Soft glow: a radial gradient (a flat disc reads as a bubble).
    const hr = r * 4.5;
    ctx.globalAlpha = fade;
    ctx.fillStyle = radialGradient(ctx, x, y, 0, hr, [
      [0, withAlpha(col, 0.36)],
      [1, withAlpha(col, 0)],
    ]);
    ctx.fillRect(x - hr, y - hr, 2 * hr, 2 * hr);
    ctx.globalAlpha = fade;
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = PALETTE.cream;
    ctx.beginPath();
    ctx.arc(x, y, r * 0.45, 0, Math.PI * 2);
    ctx.fill();
  }
  ctx.restore();
}

/** Scalloped outline of radius R (16 soft bumps, like a crimped chip). */
function sealPath(ctx, R, bumps = 16, amp = 0.045) {
  const n = 256;
  ctx.beginPath();
  for (let i = 0; i <= n; i++) {
    const th = (i / n) * Math.PI * 2;
    const r = R * (1 + amp * Math.cos(bumps * th));
    const px = Math.cos(th) * r;
    const py = Math.sin(th) * r;
    if (i === 0) ctx.moveTo(px, py);
    else ctx.lineTo(px, py);
  }
  ctx.closePath();
}

/**
 * The stamp seal "1.0 / RUSSET". Centred on the origin of the current transform.
 * version: "1.0" text, codename: upper-case word. R is the radius in px.
 */
export function drawSeal(ctx, { R, version, codename, alpha = 1 }) {
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * Math.min(1, alpha);
  // Soft shadow of the whole seal.
  setShadow(ctx, { color: 'rgba(0,0,0,0.55)', blur: 40, dx: 0, dy: 18 });
  sealPath(ctx, R);
  ctx.fillStyle = linearGradient(ctx, 0, -R, 0, R, [lighten(PALETTE.gold, 0.2), PALETTE.gold, PALETTE.ember]);
  ctx.fill();
  clearShadow(ctx);
  // Rim and inner dashed ring.
  sealPath(ctx, R);
  ctx.lineJoin = 'round';
  ctx.lineWidth = Math.max(4, R * 0.045);
  ctx.strokeStyle = PALETTE.ember;
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(0, 0, R * 0.8, 0, Math.PI * 2);
  ctx.setLineDash([R * 0.07, R * 0.07]);
  ctx.lineWidth = Math.max(2, R * 0.022);
  ctx.strokeStyle = withAlpha(PALETTE.bark, 0.55);
  ctx.stroke();
  ctx.setLineDash([]);
  // Text: big version on top, codename under it.
  drawText(ctx, version, 0, R * 0.1, {
    font: FAMILY.display,
    size: R * 0.9,
    color: PALETTE.bark,
    align: 'center',
    baseline: 'alphabetic',
  });
  drawText(ctx, codename, 0, R * 0.56, {
    font: FAMILY.interBlack,
    size: R * 0.2,
    color: PALETTE.bark,
    align: 'center',
    baseline: 'alphabetic',
    letterSpacing: R * 0.025,
  });
  ctx.restore();
}

/**
 * The seal at rest (radius R, rotation rot), baked into a sprite with its shadow. Draw it with its
 * centre at (x - ox, y - oy). Used while the seal sits still; the fall and the bounce are live.
 */
export function bakeSeal({ R, version, codename, rot }) {
  const pad = Math.ceil(R * 0.5);
  const size = Math.ceil(2 * R + 2 * pad);
  const canvas = createCanvas(size, size);
  const c = canvas.getContext('2d');
  c.translate(size / 2, size / 2);
  c.rotate(rot);
  drawSeal(c, { R, version, codename });
  return { canvas, ox: size / 2, oy: size / 2, w: size, h: size };
}

/**
 * Pill-shaped speech bubble with a small tail that ends at (tailX, tailY), below the box.
 * (x, y, w, h) is the box. It scales about the tail tip, so it pops out of the speaker.
 */
export function drawBubble(ctx, { x, y, w, h, text, scale = 1, alpha = 1, tailX, tailY, size = 40 }) {
  if (alpha <= 0.001 || scale <= 0.001) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * Math.min(1, alpha);
  ctx.translate(tailX, tailY);
  ctx.scale(scale, scale);
  ctx.translate(-tailX, -tailY);
  const r = h / 2;
  const tailA = x + w * 0.18;
  const tailB = x + w * 0.42;
  setShadow(ctx, { color: 'rgba(0,0,0,0.45)', blur: 30, dx: 0, dy: 12 });
  ctx.fillStyle = PALETTE.cream;
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + w - r, y);
  ctx.arc(x + w - r, y + r, r, -Math.PI / 2, Math.PI / 2);
  ctx.lineTo(tailB, y + h);
  ctx.lineTo(tailX, tailY);
  ctx.lineTo(tailA, y + h);
  ctx.lineTo(x + r, y + h);
  ctx.arc(x + r, y + r, r, Math.PI / 2, (Math.PI * 3) / 2);
  ctx.closePath();
  ctx.fill();
  clearShadow(ctx);
  drawText(ctx, text, x + w / 2, y + h / 2, {
    font: FAMILY.interSemi,
    size,
    color: PALETTE.bark,
    align: 'center',
    baseline: 'middle',
  });
  ctx.restore();
}
