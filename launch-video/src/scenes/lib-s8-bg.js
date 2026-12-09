// Scene 8 background layers (helpers for s8-outro.js). Everything is a pure function of (t, args).
//
//   drawBase        soil-to-night gradient (the scene paints its own background)
//   drawGlow        warm radial glow behind the hero
//   drawShock       flat shockwave ring on the cap line of the wordmark (the final hit)
//   drawChipField   far layer: faint potato-chip wedges that drift slowly (parallax 0.15)
//   drawStars       mid layer: twinkling four-point sparkles (parallax 0.35)
//   drawSoil        near layer: the soil band along the bottom, with its potato lumps
//   drawSprout      one sprout (stem and two leaves), grows from 0 to 1

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, withAlpha, darken } from '../engine/color.js';
import { W, H, clamp, hash01, wrap } from '../engine/timeline.js';
import { outBack } from '../engine/ease.js';

const TAU = Math.PI * 2;

/** Soil-to-night vertical gradient over the whole frame. */
export function drawBase(ctx) {
  const g = ctx.createLinearGradient(0, 0, 0, H);
  g.addColorStop(0, PALETTE.soil);
  g.addColorStop(1, PALETTE.night);
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, W, H);
}

/** Warm glow: gold at the centre, ember in the middle, transparent at radius r. */
export function drawGlow(ctx, x, y, r, alpha) {
  if (alpha <= 0.002 || r <= 0) return;
  const g = ctx.createRadialGradient(x, y, 0, x, y, r);
  g.addColorStop(0, withAlpha(PALETTE.gold, alpha));
  g.addColorStop(0.32, withAlpha(PALETTE.ember, alpha * 0.42));
  g.addColorStop(1, withAlpha(PALETTE.night, 0));
  ctx.save();
  ctx.fillStyle = g;
  ctx.fillRect(x - r, y - r, 2 * r, 2 * r);
  ctx.restore();
}

/** A shockwave: an ellipse on the plane of the wordmark (ry = 0.3 rx), stroke fades as it grows. */
export function drawShock(ctx, x, y, r, alpha, width = 6) {
  if (alpha <= 0.002 || r <= 0) return;
  ctx.save();
  ctx.strokeStyle = withAlpha(PALETTE.gold, alpha);
  ctx.lineWidth = width;
  ctx.beginPath();
  ctx.ellipse(x, y, r, r * 0.3, 0, 0, TAU);
  ctx.stroke();
  ctx.restore();
}

// Scalloped chip outline centred on the origin (same silhouette as the particle chips).
function chipPath(ctx, r, wob) {
  const n = 10;
  ctx.beginPath();
  for (let i = 0; i <= n; i++) {
    const th = (i / n) * TAU;
    const rr = r * (0.84 + 0.16 * Math.sin(3 * th + wob));
    const px = Math.cos(th) * rr * 1.25;
    const py = Math.sin(th) * rr * 0.72;
    if (i === 0) ctx.moveTo(px, py);
    else ctx.lineTo(px, py);
  }
  ctx.closePath();
}

const CHIPS = 16;

/**
 * Far layer. dx is a parallax offset in px (the camera move times 0.15). alpha scales everything.
 * The chips drift with a slow spin, wrap around the frame edges and never reach full strength.
 */
export function drawChipField(ctx, t, dx = 0, alpha = 1) {
  ctx.save();
  for (let i = 0; i < CHIPS; i++) {
    const r = 20 + hash01(i, 41) * 42;
    const x = wrap(hash01(i, 42) * (W + 240) + (hash01(i, 43) - 0.5) * 18 * t + dx, W + 240) - 120;
    const y = hash01(i, 44) * H + Math.sin(t * (0.45 + 0.4 * hash01(i, 45)) + i * 1.7) * 14;
    const rot = hash01(i, 46) * TAU + (hash01(i, 47) - 0.5) * 0.6 * t;
    const a = (0.045 + 0.05 * hash01(i, 48)) * alpha;
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(rot);
    chipPath(ctx, r, hash01(i, 49) * TAU);
    ctx.fillStyle = withAlpha(PALETTE.ember, a);
    ctx.fill();
    // A thin gold rim, so each one reads as a chip rather than a rock.
    ctx.strokeStyle = withAlpha(PALETTE.gold, a * 1.8);
    ctx.lineWidth = 2;
    ctx.stroke();
    ctx.restore();
  }
  ctx.restore();
}

// Four-point sparkle centred on (x, y) with radius r. Concave sides give the twinkle shape.
function star4(ctx, x, y, r) {
  ctx.beginPath();
  ctx.moveTo(x, y - r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.quadraticCurveTo(x, y, x, y + r);
  ctx.quadraticCurveTo(x, y, x - r, y);
  ctx.quadraticCurveTo(x, y, x, y - r);
  ctx.closePath();
}

const STARS = 26;

/** Mid layer: sparkles that twinkle on their own clocks. dx is a parallax offset in px. */
export function drawStars(ctx, t, dx = 0, alpha = 1) {
  ctx.save();
  for (let i = 0; i < STARS; i++) {
    // Wrap over a range wider than the frame, so a star only ever re-enters from off-screen.
    const x = wrap(hash01(i, 61) * (W + 200) + dx, W + 200) - 100;
    const y = hash01(i, 62) * H;
    const sp = 0.9 + 1.6 * hash01(i, 63);
    const ph = hash01(i, 64) * TAU;
    const tw = Math.pow(Math.max(0, Math.sin(t * sp + ph)), 8);
    if (tw <= 0.01) continue;
    const r = (3 + 7 * hash01(i, 65)) * (0.6 + 0.6 * tw);
    const col = i % 4 === 0 ? PALETTE.cream : i % 2 ? PALETTE.gold : PALETTE.amber;
    ctx.fillStyle = withAlpha(col, tw * 0.85 * alpha);
    star4(ctx, x, y, r);
    ctx.fill();
  }
  ctx.restore();
}

// ---- soil band and sprouts ------------------------------------------------------------

export const SOIL_TOP = 1012;

/** Height of the soil surface at x (gentle hills). */
export function soilY(x) {
  return SOIL_TOP + 9 * Math.sin(x * 0.011 + 0.6) + 5 * Math.sin(x * 0.037 + 2.1);
}

// The soil band has no time dependence, so it is painted once into an offscreen canvas.
let soilCache = null;

/** The soil band, drawn from the cached offscreen canvas. alpha 0..1. */
export function drawSoil(ctx, alpha = 1) {
  if (!soilCache) {
    soilCache = createCanvas(W, H);
    paintSoil(soilCache.getContext('2d'));
  }
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.drawImage(soilCache, 0, 0, W, H);
  ctx.restore();
}

function paintSoil(ctx) {
  ctx.save();
  ctx.beginPath();
  ctx.moveTo(-20, H + 20);
  for (let x = -20; x <= W + 20; x += 12) ctx.lineTo(x, soilY(x));
  ctx.lineTo(W + 20, H + 20);
  ctx.closePath();
  const g = ctx.createLinearGradient(0, SOIL_TOP - 24, 0, H);
  g.addColorStop(0, PALETTE.loam);
  g.addColorStop(1, darken(PALETTE.loam, 0.45));
  ctx.fillStyle = g;
  ctx.fill();

  // Rim light along the surface.
  ctx.beginPath();
  for (let x = -20; x <= W + 20; x += 12) {
    if (x === -20) ctx.moveTo(x, soilY(x) + 2);
    else ctx.lineTo(x, soilY(x) + 2);
  }
  ctx.strokeStyle = withAlpha(PALETTE.ember, 0.28);
  ctx.lineWidth = 3;
  ctx.stroke();

  // Speckles of dirt and a few buried potatoes.
  for (let i = 0; i < 70; i++) {
    const x = hash01(i, 71) * W;
    const y = soilY(x) + 16 + hash01(i, 72) * (H - SOIL_TOP - 16);
    ctx.fillStyle = withAlpha(i % 3 ? PALETTE.bark : PALETTE.skin, 0.1 + 0.12 * hash01(i, 73));
    ctx.beginPath();
    ctx.arc(x, y, 1.5 + 2.5 * hash01(i, 74), 0, TAU);
    ctx.fill();
  }
  for (let i = 0; i < 7; i++) {
    const x = 120 + hash01(i, 75) * (W - 240);
    const y = 1048 + hash01(i, 76) * 26;
    ctx.fillStyle = withAlpha(PALETTE.skin, 0.05);
    ctx.beginPath();
    ctx.ellipse(x, y, 18 + hash01(i, 77) * 10, 11 + hash01(i, 78) * 5, hash01(i, 79) * 0.6 - 0.3, 0, TAU);
    ctx.fill();
  }
  ctx.restore();
}

// A leaf pointing along +x from the origin, length L.
function leafPath(ctx, L) {
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.bezierCurveTo(L * 0.3, -L * 0.36, L * 0.7, -L * 0.36, L, 0);
  ctx.bezierCurveTo(L * 0.7, L * 0.3, L * 0.3, L * 0.3, 0, 0);
  ctx.closePath();
}

/**
 * A sprout rooted at (x, baseY), height h at full growth. g in 0..1 grows the stem first, then
 * the two leaves pop open with an overshoot. lean is the stem's bend in radians (sway).
 */
export function drawSprout(ctx, x, baseY, h, g, lean = 0) {
  if (g <= 0.001) return;
  const k = clamp(g, 0, 1);
  const tipX = x + Math.sin(lean) * h * 0.4 * k;
  const tipY = baseY - h * k;
  ctx.save();
  ctx.lineCap = 'round';
  ctx.strokeStyle = PALETTE.leafDeep;
  ctx.lineWidth = 6;
  ctx.beginPath();
  ctx.moveTo(x, baseY);
  ctx.quadraticCurveTo(x + Math.sin(lean) * h * 0.05 + 6, baseY - h * k * 0.55, tipX, tipY);
  ctx.stroke();
  const leafK = outBack(clamp((k - 0.35) / 0.65, 0, 1), 1.3);
  if (leafK > 0.001) {
    const L = 46 * leafK;
    const leaves = [
      { angle: -0.62, fill: PALETTE.leaf },
      { angle: -Math.PI + 0.62, fill: PALETTE.spudLeafLight },
    ];
    for (const lf of leaves) {
      ctx.save();
      ctx.translate(tipX, tipY);
      ctx.rotate(lf.angle + lean * 0.5);
      leafPath(ctx, L);
      ctx.fillStyle = lf.fill;
      ctx.fill();
      ctx.strokeStyle = PALETTE.leafDeep;
      ctx.lineWidth = 2;
      ctx.stroke();
      ctx.restore();
    }
  }
  ctx.restore();
}
