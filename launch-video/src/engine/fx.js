// Full-frame and region effects: film grain, vignette, flash, camera shake, RGB split,
// glitch slices, scanlines and glow. Everything is deterministic: the same frame number and
// arguments always give the same pixels.
//
// Global FX bus: scenes receive info.fx during draw. The compositor (frame.js) reads it after
// the scenes have drawn, so a scene can ask for a shake or flash on the frame it is drawing:
//   info.fx.shake(amount, seed?)   amount in px (max over calls in one frame)
//   info.fx.flash(amount, color?)  0..1 white (or colour) overlay for this frame
// Scenes decide the envelope (e.g. shake = 10 * (1 - t / 0.15) for the first 9 frames).

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, withAlpha, hexToRgb } from './color.js';
import { W, H, FPS, clamp, hash01, mulberry32, valueNoise1 } from './timeline.js';

// ---- grain ----------------------------------------------------------------------------

let grainTiles = null;

/** Pre-generate `count` seeded noise tiles (size x size). Built once and cached. */
export function getGrainTiles(count = 4, size = 512, seed = 7) {
  if (grainTiles) return grainTiles;
  grainTiles = [];
  for (let k = 0; k < count; k++) {
    const c = createCanvas(size, size);
    const cx = c.getContext('2d');
    const img = cx.createImageData(size, size);
    const d = img.data;
    const rng = mulberry32(seed + k * 101);
    for (let p = 0; p < size * size; p++) {
      // Neutral grey with +/- 60 levels of noise: it is meant for 'overlay' blending.
      const v = 128 + (rng() * 2 - 1) * 60;
      const o = p * 4;
      d[o] = d[o + 1] = d[o + 2] = v;
      d[o + 3] = 255;
    }
    cx.putImageData(img, 0, 0);
    grainTiles.push(c);
  }
  return grainTiles;
}

/**
 * Animated film grain over the whole logical frame (W x H). Draw in logical coordinates.
 * opacity ~0.04 is subtle. Uses a tile chosen and offset per frame.
 */
export function drawGrain(ctx, frame = 0, { opacity = 0.04, blend = 'overlay', size = 512 } = {}) {
  const tiles = getGrainTiles(4, size);
  const tile = tiles[Math.abs(frame) % tiles.length];
  const ox = Math.floor(hash01(frame, 11) * size);
  const oy = Math.floor(hash01(frame, 29) * size);
  ctx.save();
  ctx.globalAlpha = opacity;
  ctx.globalCompositeOperation = blend;
  for (let y = -oy; y < H; y += size) {
    for (let x = -ox; x < W; x += size) ctx.drawImage(tile, x, y);
  }
  ctx.restore();
}

// ---- vignette, flash, scanlines -------------------------------------------------------

const vignetteCache = new Map();

/**
 * The vignette as a precomputed alpha image, built once per setting. The alpha is dithered by
 * about one 8-bit level, so smooth dark gradients do not show rings.
 */
function vignetteImage(strength, inner, color) {
  const key = `${strength}|${inner}|${color}`;
  if (vignetteCache.has(key)) return vignetteCache.get(key);
  const c = createCanvas(W, H);
  const cx = c.getContext('2d');
  const img = cx.createImageData(W, H);
  const d = img.data;
  const [r, g, b] = hexToRgb(color);
  const mx = W / 2;
  const my = H / 2;
  const R = Math.hypot(mx, my);
  const rng = mulberry32(1234);
  for (let y = 0; y < H; y++) {
    for (let x = 0; x < W; x++) {
      const dist = Math.hypot(x - mx, y - my) / R; // 0 at the centre, 1 at the corners
      const u = clamp((dist - inner) / (1 - inner), 0, 1);
      const a = strength * u * u * (3 - 2 * u);
      const o = (y * W + x) * 4;
      d[o] = r;
      d[o + 1] = g;
      d[o + 2] = b;
      d[o + 3] = clamp(Math.round(a * 255 + (rng() - 0.5) * 1.6), 0, 255);
    }
  }
  cx.putImageData(img, 0, 0);
  vignetteCache.set(key, c);
  return c;
}

/** Soft darkening toward the corners. Draw in logical coordinates. */
export function drawVignette(ctx, { strength = 0.5, inner = 0.55, color = PALETTE.night } = {}) {
  if (strength <= 0) return;
  ctx.save();
  ctx.drawImage(vignetteImage(strength, inner, color), 0, 0, W, H);
  ctx.restore();
}

/** Full-frame flash. amount 0..1. Use 2 frames for a hard hit. */
export function drawFlash(ctx, amount, color = '#FFFFFF') {
  if (amount <= 0) return;
  ctx.save();
  ctx.fillStyle = withAlpha(color, Math.min(1, amount));
  ctx.fillRect(0, 0, W, H);
  ctx.restore();
}

let scanPattern = null;

/**
 * Horizontal scanlines (CRT look). Draws a 1px line every `period` px. Logical coordinates.
 * Pass region {x, y, w, h} to limit it.
 */
export function drawScanlines(ctx, { alpha = 0.14, period = 3, color = '#000000', region = null } = {}) {
  if (!scanPattern || scanPattern.period !== period || scanPattern.color !== color) {
    const c = createCanvas(4, period);
    const cx = c.getContext('2d');
    cx.fillStyle = withAlpha(color, 1);
    cx.fillRect(0, 0, 4, 1);
    scanPattern = { canvas: c, period, color, pat: null };
  }
  const r = region ?? { x: 0, y: 0, w: W, h: H };
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.fillStyle = ctx.createPattern(scanPattern.canvas, 'repeat');
  ctx.fillRect(r.x, r.y, r.w, r.h);
  ctx.restore();
}

/** Run fn with a glow: soft coloured shadow of `blur` px around everything drawn inside. */
export function withGlow(ctx, color, blur, fn) {
  ctx.save();
  ctx.shadowColor = color;
  ctx.shadowBlur = blur;
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = 0;
  fn(ctx);
  ctx.restore();
}

// ---- camera shake and the FX bus ------------------------------------------------------

/**
 * Deterministic shake offset for a frame. amount is the peak displacement in px.
 * Returns {x, y}. Same frame and seed always give the same offset.
 */
export function shakeOffset(frame, amount, seed = 1) {
  if (!amount) return { x: 0, y: 0 };
  const t = frame * 0.9;
  return {
    x: amount * valueNoise1(t, seed * 37 + 1),
    y: amount * valueNoise1(t + 500, seed * 53 + 2),
  };
}

/** A fresh per-frame FX bus. The compositor creates one per frame. */
export function createFxBus() {
  const bus = {
    shakeAmp: 0,
    shakeSeed: 1,
    flashAmp: 0,
    flashColor: '#FFFFFF',
    shake(amount, seed = 1) {
      if (amount > bus.shakeAmp) {
        bus.shakeAmp = amount;
        bus.shakeSeed = seed;
      }
    },
    flash(amount, color = '#FFFFFF') {
      if (amount > bus.flashAmp) {
        bus.flashAmp = amount;
        bus.flashColor = color;
      }
    },
  };
  return bus;
}

// ---- RGB split and glitch -------------------------------------------------------------

let snapCanvas = null;
let tempCanvas = null;

function scratch(w, h) {
  if (!snapCanvas || snapCanvas.width !== w || snapCanvas.height !== h) {
    snapCanvas = createCanvas(w, h);
    tempCanvas = createCanvas(w, h);
  }
  return [snapCanvas.getContext('2d'), tempCanvas.getContext('2d')];
}

/**
 * RGB split: the channels are shifted apart, R to the left (-dx), G stays, B to the right (+dx).
 * Works in device space on the whole canvas (or `region`), ignoring the current transform.
 * Call it as the last thing a scene draws, after its content.
 */
export function rgbSplit(ctx, { dx = 6, dy = 0, region = null } = {}) {
  const canvas = ctx.canvas;
  const r = region ?? { x: 0, y: 0, w: canvas.width, h: canvas.height };
  const [sctx, tctx] = scratch(r.w, r.h);
  ctx.save();
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  // Snapshot the region.
  sctx.globalCompositeOperation = 'source-over';
  sctx.clearRect(0, 0, r.w, r.h);
  sctx.drawImage(canvas, r.x, r.y, r.w, r.h, 0, 0, r.w, r.h);
  // Clear the region, then add each tinted channel back at its offset.
  ctx.fillStyle = '#000000';
  ctx.fillRect(r.x, r.y, r.w, r.h);
  ctx.globalCompositeOperation = 'lighter';
  const channels = [
    ['#FF0000', -dx, -dy],
    ['#00FF00', 0, 0],
    ['#0000FF', dx, dy],
  ];
  for (const [tint, ox, oy] of channels) {
    tctx.globalCompositeOperation = 'copy';
    tctx.drawImage(snapCanvas, 0, 0);
    tctx.globalCompositeOperation = 'multiply';
    tctx.fillStyle = tint;
    tctx.fillRect(0, 0, r.w, r.h);
    ctx.drawImage(tempCanvas, 0, 0, r.w, r.h, r.x + ox, r.y + oy, r.w, r.h);
  }
  ctx.restore();
}

/**
 * Glitch: horizontal slices of the frame jump sideways, then an RGB split. Deterministic per
 * seed. amount 0..1 scales everything. Works in device space like rgbSplit.
 */
export function glitch(ctx, { seed = 1, amount = 1, bands = 10, maxShift = 60, rgb = 8 } = {}) {
  const canvas = ctx.canvas;
  const w = canvas.width;
  const h = canvas.height;
  const [sctx] = scratch(w, h);
  sctx.clearRect(0, 0, w, h);
  sctx.drawImage(canvas, 0, 0);
  ctx.save();
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  const rng = mulberry32(seed * 977 + 13);
  for (let i = 0; i < bands; i++) {
    const y = Math.floor(rng() * h);
    const bh = Math.floor(4 + rng() * 70 * amount);
    const dx = Math.round((rng() * 2 - 1) * maxShift * amount);
    ctx.drawImage(snapCanvas, 0, y, w, bh, dx, y, w, bh);
  }
  ctx.restore();
  if (rgb * amount >= 0.5) rgbSplit(ctx, { dx: Math.round(rgb * amount) });
}

/**
 * Motion blur by time sampling. drawAt(ctx, tSample) must draw the moving element at a given
 * time (it must be a pure function of tSample). The element is drawn `samples` times across
 * the shutter interval [t - shutter, t] with alpha 1 / samples, which gives a soft smear.
 * Use it for one moving element (camera push, flying Spud, speed streak), not whole scenes.
 */
export function motionSamples(ctx, drawAt, t, { samples = 6, shutter = 1 / 60 } = {}) {
  const n = Math.max(1, Math.round(samples));
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha / n;
  for (let i = 0; i < n; i++) {
    const ts = t - shutter * (n === 1 ? 0 : i / (n - 1));
    drawAt(ctx, ts);
  }
  ctx.restore();
}
