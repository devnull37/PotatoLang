// Background set for scene 1: a soft backdrop, out-of-focus potatoes and drifting dust, with
// depth. Each layer moves outward from the camera's focal point by its own amount when the
// camera pushes in (parallax). Every picture is a pure function of (t, zoom), so frames are
// deterministic. Sprites and the resting backdrop are built once and cached.
//
// Costs (measured on this VPS, 1920x1080): a full-frame 1:1 blit is about 4 ms, a rotated
// or scaled sprite is several times that, and a full-frame gradient fill is about 7 ms. So the
// potatoes only translate (no rotation, no scale), and before the push the whole resting
// backdrop (gradient plus potatoes) is one cached blit. Their drift is tiny (periods of 70 s
// and more), so the resting picture is the same as drawing them each frame.

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, withAlpha } from '../engine/color.js';
import { W, H, hash01 } from '../engine/timeline.js';

// Potato tones (dark soil, a little lighter for the middle layers).
const TONES = [
  { light: '#33231A', mid: '#26190F', dark: '#170F09' },
  { light: '#3D2A19', mid: '#2C1E12', dark: '#1B120B' },
  { light: '#4A3420', mid: '#34240F', dark: '#22160C' },
];

// Rest centre x, y, radii rx, ry, blur px (out of focus), depth 0 (far) .. 1 (near), alpha.
const POTATOES = [
  { x: 210, y: 230, rx: 150, ry: 104, blur: 7, depth: 0.15, alpha: 0.55, seed: 11, tone: 0 },
  { x: 1700, y: 205, rx: 128, ry: 92, blur: 6, depth: 0.2, alpha: 0.5, seed: 12, tone: 0 },
  { x: 1650, y: 820, rx: 220, ry: 152, blur: 2, depth: 0.5, alpha: 0.8, seed: 13, tone: 1 },
  { x: 270, y: 840, rx: 190, ry: 132, blur: 2, depth: 0.45, alpha: 0.75, seed: 14, tone: 1 },
  { x: 1810, y: 1010, rx: 340, ry: 236, blur: 12, depth: 0.9, alpha: 0.5, seed: 15, tone: 2 },
  { x: 40, y: 1000, rx: 300, ry: 208, blur: 12, depth: 1, alpha: 0.42, seed: 16, tone: 2 },
  { x: 980, y: 1060, rx: 150, ry: 100, blur: 6, depth: 0.1, alpha: 0.38, seed: 17, tone: 0 },
];

const DUST_N = 48;
const DUST = Array.from({ length: DUST_N }, (_, i) => {
  const d = hash01(i, 7); // depth
  return {
    x: hash01(i, 5) * W,
    y0: hash01(i, 6) * H,
    d,
    r: 1.1 + 2.6 * d * d,
    alpha: 0.12 + 0.4 * d,
    speed: 14 + 60 * d, // px/s upward
    drift: 8 + 26 * d,
    fq: 0.25 + 0.6 * hash01(i, 9),
    ph: hash01(i, 10) * Math.PI * 2,
    colour: hash01(i, 8) < 0.6 ? PALETTE.gold : PALETTE.amber,
  };
});

// Lumpy potato outline: an ellipse with a few low harmonics.
function potatoPath(g, rx, ry, seed) {
  const p1 = hash01(seed, 1) * Math.PI * 2;
  const p2 = hash01(seed, 2) * Math.PI * 2;
  const p3 = hash01(seed, 3) * Math.PI * 2;
  const N = 72;
  g.beginPath();
  for (let i = 0; i <= N; i++) {
    const th = (i / N) * Math.PI * 2;
    const k = 1 + 0.05 * Math.sin(3 * th + p1) + 0.03 * Math.sin(5 * th + p2) + 0.018 * Math.sin(8 * th + p3);
    const x = Math.cos(th) * rx * k;
    const y = Math.sin(th) * ry * k;
    if (i === 0) g.moveTo(x, y);
    else g.lineTo(x, y);
  }
  g.closePath();
}

// One potato as a cached sprite. The blur is baked in, so drawing it costs one blit.
function makePotato(spec) {
  const { seed, rx, ry, blur, tone } = spec;
  const pad = Math.ceil(blur * 3 + 12);
  const w = Math.ceil(rx * 2 + pad * 2);
  const h = Math.ceil(ry * 2 + pad * 2);
  const canvas = createCanvas(w, h);
  const g = canvas.getContext('2d');
  g.translate(w / 2, h / 2);
  if (blur > 0) g.filter = `blur(${blur}px)`;
  const T = TONES[tone];
  potatoPath(g, rx, ry, seed);
  const grad = g.createLinearGradient(-rx * 0.6, -ry * 0.9, rx * 0.4, ry * 0.9);
  grad.addColorStop(0, T.light);
  grad.addColorStop(0.5, T.mid);
  grad.addColorStop(1, T.dark);
  g.fillStyle = grad;
  g.fill();
  for (let j = 0; j < 10; j++) {
    const a = hash01(seed, 40 + j) * Math.PI * 2;
    const d = Math.sqrt(hash01(seed, 60 + j)) * 0.7;
    const s = rx * (0.03 + 0.05 * hash01(seed, 80 + j));
    g.fillStyle = withAlpha(T.dark, 0.55);
    g.beginPath();
    g.ellipse(Math.cos(a) * rx * d, Math.sin(a) * ry * d, s, s * 0.7, a, 0, Math.PI * 2);
    g.fill();
  }
  // A soft rim light on the upper-left edge (the same side as Spud's shine), so the lumpy
  // outline reads as a potato and not as a grey boulder.
  g.save();
  potatoPath(g, rx, ry, seed);
  g.clip();
  g.translate(rx * 0.05, ry * 0.07); // the outline is shifted down-right: only the inside top-left edge is lit
  potatoPath(g, rx, ry, seed);
  g.lineWidth = Math.max(4, rx * 0.1);
  g.strokeStyle = withAlpha(T.light, 0.9);
  g.stroke();
  g.restore();
  return { canvas, w, h };
}

let assets = null;

function getAssets() {
  if (assets) return assets;
  // The static backdrop: a warm pool of light in the middle, falling off to night.
  const grad = createCanvas(W, H);
  const b = grad.getContext('2d');
  const rg = b.createRadialGradient(W / 2, H * 0.42, 40, W / 2, H * 0.42, 1150);
  rg.addColorStop(0, PALETTE.loam);
  rg.addColorStop(0.45, PALETTE.soil);
  rg.addColorStop(1, PALETTE.night);
  b.fillStyle = rg;
  b.fillRect(0, 0, W, H);
  const potatoes = POTATOES.map((p) => ({ ...p, sprite: makePotato(p) }));

  // The resting backdrop: the gradient with every potato at its rest position, baked once.
  const rest = createCanvas(W, H);
  const r = rest.getContext('2d');
  r.drawImage(grad, 0, 0, W, H);
  for (const p of potatoes) {
    r.globalAlpha = p.alpha;
    r.drawImage(p.sprite.canvas, Math.round(p.x - p.sprite.w / 2), Math.round(p.y - p.sprite.h / 2));
  }
  r.globalAlpha = 1;

  assets = { grad, rest, potatoes };
  return assets;
}

/**
 * Draw the backdrop into ctx (opaque: it fills the whole frame). `zoom` is the camera zoom about
 * the focal point F = {x, y}. At zoom 1 the baked resting backdrop is used. During the push each
 * potato and dust speck moves away from F by its own depth. `halo` = {alpha} is a soft gold light
 * centred on F, in screen space (not zoomed).
 */
export function drawBackdrop(ctx, t, zoom, F, halo = null) {
  const A = getAssets();
  ctx.save();
  if (zoom <= 1) {
    ctx.drawImage(A.rest, 0, 0, W, H);
  } else {
    ctx.drawImage(A.grad, 0, 0, W, H);
    for (const p of A.potatoes) {
      const zp = 1 + (zoom - 1) * (0.25 + 0.6 * p.depth);
      const px = F.x + (p.x - F.x) * zp;
      const py = F.y + (p.y - F.y) * zp;
      ctx.globalAlpha = p.alpha;
      ctx.drawImage(p.sprite.canvas, Math.round(px - p.sprite.w / 2), Math.round(py - p.sprite.h / 2));
    }
    ctx.globalAlpha = 1;
  }

  if (halo && halo.alpha > 0.001) {
    const R = 340;
    const g = ctx.createRadialGradient(F.x, F.y, 0, F.x, F.y, R);
    g.addColorStop(0, withAlpha(PALETTE.gold, halo.alpha));
    g.addColorStop(1, withAlpha(PALETTE.gold, 0));
    ctx.fillStyle = g;
    ctx.fillRect(F.x - R, F.y - R, 2 * R, 2 * R);
  }

  for (const d of DUST) {
    const zd = 1 + (zoom - 1) * (0.3 + 0.9 * d.d);
    const x = d.x + Math.sin(t * d.fq + d.ph) * d.drift;
    const span = H + 80;
    const y = (((d.y0 - t * d.speed) % span) + span) % span - 40;
    const px = F.x + (x - F.x) * zd;
    const py = F.y + (y - F.y) * zd;
    ctx.globalAlpha = d.alpha;
    ctx.fillStyle = d.colour;
    ctx.beginPath();
    ctx.arc(px, py, d.r * (1 + (zd - 1) * 0.5), 0, Math.PI * 2);
    ctx.fill();
  }
  ctx.restore();
}

/** The nearest dust specks, drawn in front of the foreground (very soft). */
export function drawFrontDust(ctx, t) {
  ctx.save();
  for (const d of DUST) {
    if (d.d < 0.8) continue;
    const x = d.x + Math.sin(t * d.fq + d.ph) * d.drift;
    const span = H + 80;
    const y = (((d.y0 - t * d.speed) % span) + span) % span - 40;
    ctx.globalAlpha = d.alpha * 0.55;
    ctx.fillStyle = d.colour;
    ctx.beginPath();
    ctx.arc(x, y, d.r * 1.8, 0, Math.PI * 2);
    ctx.fill();
  }
  ctx.restore();
}

let scratch = null;

/**
 * Two reusable full-frame transparent canvases for the motion-blur path: `fg` holds one
 * zoom sample of the foreground, `acc` accumulates the averaged samples (premultiplied).
 */
export function getScratch() {
  if (!scratch) {
    const fgCanvas = createCanvas(W, H);
    const accCanvas = createCanvas(W, H);
    scratch = {
      fg: { canvas: fgCanvas, ctx: fgCanvas.getContext('2d') },
      acc: { canvas: accCanvas, ctx: accCanvas.getContext('2d') },
    };
  }
  return scratch;
}
