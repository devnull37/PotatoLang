// Frame compositor. renderFrame(ctx, T, data) draws one frame at global time T (seconds).
//
// 1. Every scene whose [start - 0.5, end + 0.5] covers T draws, in registry order, onto a
//    1920x1080 layer. Scenes get (ctx, t, info) with t = T - scene.start.
// 2. The layer is copied to ctx with the camera shake from info.fx (if any).
// 3. Global FX: flash from info.fx, then vignette, then film grain.
//
// ctx can be any size. The frame is always laid out in 1920x1080 logical units and scaled to
// fit ctx.canvas. Frames are deterministic: same T and data, same pixels.

import { createCanvas } from '@napi-rs/canvas';
import { SCENES } from './scenes/index.js';
import { registerFonts } from './engine/fonts.js';
import { PALETTE } from './engine/color.js';
import { W, H, FPS, hashString, makeRng } from './engine/timeline.js';
import { createFxBus, shakeOffset, drawFlash, drawVignette, drawGrain } from './engine/fx.js';

/** How far outside its [start, end] a scene is still drawn (transitions). */
export const SCENE_PAD = 0.5;

let layer = null;

/** The shared 1920x1080 layer canvas (created once). */
export function getLayer() {
  if (!layer) {
    const canvas = createCanvas(W, H);
    layer = { canvas, ctx: canvas.getContext('2d') };
  }
  return layer;
}

function resetState(c) {
  c.setTransform(1, 0, 0, 1, 0, 0);
  c.globalAlpha = 1;
  c.globalCompositeOperation = 'source-over';
  c.filter = 'none';
  c.shadowColor = 'rgba(0,0,0,0)';
  c.shadowBlur = 0;
  c.shadowOffsetX = 0;
  c.shadowOffsetY = 0;
  c.letterSpacing = '0px';
}

/**
 * Draw the frame at time T into ctx.
 * opts: { only: [sceneIds] } draws a subset (debugging), grain (opacity, default 0.04),
 *       vignette (strength, default 0.5), noFx (skip vignette and grain).
 */
export function renderFrame(ctx, T, data = {}, opts = {}) {
  registerFonts();
  const { canvas: layerCanvas, ctx: L } = getLayer();
  const frame = Math.round(T * FPS);
  const fx = createFxBus();

  resetState(L);
  L.fillStyle = PALETTE.night;
  L.fillRect(0, 0, W, H);

  for (const scene of SCENES) {
    if (T < scene.start - SCENE_PAD || T > scene.end + SCENE_PAD) continue;
    if (opts.only && !opts.only.includes(scene.id)) continue;
    const info = {
      T,
      t: T - scene.start,
      frame,
      data,
      W,
      H,
      fps: FPS,
      dur: scene.end - scene.start,
      scene: scene.id,
      rng: makeRng(hashString(scene.id)),
      fx,
    };
    L.save();
    scene.draw(L, info.t, info);
    L.restore();
    resetState(L);
  }

  // Compose onto the output canvas, scaled to fit.
  const sw = ctx.canvas.width;
  const sh = ctx.canvas.height;
  ctx.save();
  resetState(ctx);
  ctx.fillStyle = PALETTE.night;
  ctx.fillRect(0, 0, sw, sh);
  ctx.scale(sw / W, sh / H);

  // Camera shake: zoom slightly so the displaced layer never shows an edge.
  let ox = 0;
  let oy = 0;
  let zoom = 1;
  if (fx.shakeAmp > 0) {
    const o = shakeOffset(frame, fx.shakeAmp, fx.shakeSeed);
    ox = o.x;
    oy = o.y;
    zoom = 1 + (2 * fx.shakeAmp) / Math.min(W, H);
  }
  if (zoom !== 1) {
    ctx.save();
    ctx.translate(W / 2 + ox, H / 2 + oy);
    ctx.scale(zoom, zoom);
    ctx.drawImage(layerCanvas, -W / 2, -H / 2, W, H);
    ctx.restore();
  } else {
    ctx.drawImage(layerCanvas, 0, 0, W, H);
  }

  if (fx.flashAmp > 0) drawFlash(ctx, fx.flashAmp, fx.flashColor);
  if (!opts.noFx) {
    drawVignette(ctx, { strength: opts.vignette ?? 0.5 });
    drawGrain(ctx, frame, { opacity: opts.grain ?? 0.04 });
  }
  ctx.restore();
  return ctx;
}
