// Scene: s3-english (16.0-28.0). "It reads like English." Brief section 5, scene 3.
//
// Left: tour.ptl. The real lines of snippets.english.code type in, one line per beat, whole tokens
// at a time. Right: stdout prints the real output one beat after the line that produces it, and
// Spud sits on the panel edge reading along. Keyword callouts pop on beats, one at a time, next to
// the line that uses the keyword.
//
// Local time t is seconds since 16.0. Timing and content come from lib-s3-schedule.js, which is
// computed from data.snippets.english, so the scene follows whatever the final data says.

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, darken, mix, withAlpha } from '../engine/color.js';
import { FAMILY } from '../engine/fonts.js';
import {
  clipRoundRect,
  drawText,
  drawTextLetters,
  fillBackground,
  fillRoundRect,
  groundShadow,
  linearGradient,
  measureText,
  radialGradient,
  roundRectPath,
  strokeRoundRect,
  windowChrome,
} from '../engine/draw.js';
import { drawCodeBlock, measureMono } from '../engine/code.js';
import { drawSpud } from '../engine/spud.js';
import { burst, drawBurst } from '../engine/particles.js';
import { withGlow } from '../engine/fx.js';
import { inCubic, inQuad, outCubic, outExpo, spring } from '../engine/ease.js';
import { BEAT, H, SAFE, W, blink, clamp, progress } from '../engine/timeline.js';
import { loadFacts } from '../data.js';
import { HOLD, TIMES, buildCues, buildSchedule } from './lib-s3-schedule.js';

const START = 16;
const END = 28;
const DUR = END - START;

const LAY = {
  head: { x: 96, y: 188, size: 96, text: 'It reads like English.' },
  ed: { x: 96, y: 240, w: 1000, h: 744 },
  tm: { x: 1140, y: 240, w: 684, h: 744 },
  radius: 28,
  chromeH: 56,
  statusH: 46,
  code: { size: 32, lh: 40, padTop: 16, padLeft: 24 },
  out: { size: 34, lh: 48, padTop: 22, padLeft: 36 },
  calloutSize: 110,
  calloutMinW: 300,
  captionX: 960,
  captionY: 560,
  captionRot: -0.05,
  spud: { x: 1700, size: 170, drop: 300, fallT: TIMES.typeStart - 0.5 },
};

// The panels are still from SETTLED_IN until the exit starts, so the backdrop only has to be drawn
// where no panel covers it.
const SETTLED_IN = 17.2;

// ---- cached data-derived plan --------------------------------------------------------------

let planCache = { data: null, plan: null };
/**
 * The plan for the snippet, with font sizes that fit the panels. A long line shrinks the font (28 px
 * at the least); the text is also clipped to its panel, so nothing spills out.
 */
function planFor(data) {
  if (planCache.data !== data) {
    const plan = buildSchedule(data.snippets.english);
    const maxCode = Math.max(0, ...plan.lines.map((l) => l.replace(/\t/g, '    ').length));
    const digits = String(Math.max(1, plan.lines.length)).length;
    const codeRoom = LAY.ed.w - LAY.code.padLeft - 24;
    plan.codeSize = clamp(Math.floor(codeRoom / (0.6 * (maxCode + digits + 2))), 28, LAY.code.size);
    const maxOut = Math.max(0, ...plan.outputs.map((l) => l.length));
    const outRoom = LAY.tm.w - LAY.out.padLeft - 24;
    plan.outSize = clamp(Math.floor(outRoom / (0.6 * Math.max(1, maxOut))), 28, LAY.out.size);
    planCache = { data, plan };
  }
  return planCache.plan;
}

let cueCache = null;
/** Cues are static, so they come straight from facts.json (the same file the frames use). */
function cuesFromFacts() {
  if (!cueCache) cueCache = buildCues(buildSchedule(loadFacts().snippets.english));
  return cueCache;
}

// ---- cached canvases ------------------------------------------------------------------------
//
// Per-frame cost here is dominated by pixel blending, and a blit at a fractional offset (or with a
// rotation or scale) costs several times more than one at whole pixels. So the static parts are
// rendered once into sprites, every sprite is blitted at whole pixels, and only the moving text,
// code and dots are drawn live.

const PAD = 110; // room around a panel for its shadow (blur 64, offset 28)

const plateCache = new Map();
/** A panel's static parts as one sprite: shadow, body, window chrome, status band and rim. */
function panelPlate(key, w, h, opts) {
  let p = plateCache.get(key);
  if (!p) {
    const canvas = createCanvas(w + 2 * PAD, h + 2 * PAD);
    const c = canvas.getContext('2d');
    c.translate(PAD, PAD);
    c.save();
    c.shadowColor = opts.shadow.color;
    c.shadowBlur = opts.shadow.blur;
    c.shadowOffsetY = opts.shadow.dy;
    fillRoundRect(c, 0, 0, w, h, LAY.radius, opts.body);
    c.restore();
    windowChrome(c, {
      x: 0,
      y: 0,
      w,
      h,
      title: opts.title,
      bg: opts.body,
      barColor: opts.bar,
      radius: LAY.radius,
      barH: LAY.chromeH,
      titleSize: 24,
    });
    c.save();
    clipRoundRect(c, 0, 0, w, h, LAY.radius);
    c.fillStyle = opts.status;
    c.fillRect(0, h - LAY.statusH, w, LAY.statusH);
    c.restore();
    strokeRoundRect(c, 1, 1, w - 2, h - 2, LAY.radius - 1, withAlpha(PALETTE.cream, 0.08), 2);
    p = { canvas, pad: PAD };
    plateCache.set(key, p);
  }
  return p;
}

let dotsCache = null;
/** Dots on a 48 px grid, drawn once over a canvas one grid cell larger than the frame. */
function dotsCanvas() {
  if (!dotsCache) {
    dotsCache = createCanvas(W + 48, H + 48);
    const c = dotsCache.getContext('2d');
    c.fillStyle = PALETTE.bark;
    for (let y = 24; y < H + 48; y += 48) {
      for (let x = 24; x < W + 48; x += 48) {
        c.beginPath();
        c.arc(x, y, 2.2, 0, Math.PI * 2);
        c.fill();
      }
    }
  }
  return dotsCache;
}

let glowCache = null;
/** Soil with two warm lights, drawn once. The scene moves it by a few pixels for depth. */
function glowCanvas() {
  if (!glowCache) {
    glowCache = createCanvas(W + 48, H + 48);
    const c = glowCache.getContext('2d');
    c.fillStyle = PALETTE.soil;
    c.fillRect(0, 0, W + 48, H + 48);
    c.fillStyle = radialGradient(c, 1560, 120, 0, 900, [
      [0, withAlpha(PALETTE.gold, 0.13)],
      [1, withAlpha(PALETTE.gold, 0)],
    ]);
    c.fillRect(0, 0, W + 48, H + 48);
    c.fillStyle = radialGradient(c, 160, 1000, 0, 780, [
      [0, withAlpha(PALETTE.ember, 0.1)],
      [1, withAlpha(PALETTE.ember, 0)],
    ]);
    c.fillRect(0, 0, W + 48, H + 48);
  }
  return glowCache;
}

// The header letters settle by 16.5 + 21 * 2 frames + ~0.95 s of spring ring-down.
const HEADER_SETTLED = TIMES.header + (21 * 2) / 60 + 0.95;
let headerCache = null;
/** The finished header (same letters, same extrusion) as one sprite, drawn once settled. */
function headerSprite(ctx) {
  if (!headerCache) {
    const { size, text } = LAY.head;
    const en = text.indexOf('English');
    const ox = 48;
    const oy = 130; // baseline position inside the sprite
    const width = Math.ceil(measureText(ctx, text, { font: FAMILY.display, size }).width) + 2 * ox;
    const canvas = createCanvas(width, 220);
    const c = canvas.getContext('2d');
    drawTextLetters(
      c,
      text,
      ox,
      oy,
      (cc, m) => {
        if (m.i >= en) cc.fillStyle = PALETTE.gold;
        cc.save();
        cc.globalAlpha = 0.5;
        cc.fillStyle = PALETTE.night;
        cc.fillText(m.ch, 0, 8);
        cc.restore();
      },
      { font: FAMILY.display, size, color: PALETTE.straw },
    );
    headerCache = { canvas, ox, oy };
  }
  return headerCache;
}

// A light sweep across the finished header, right after the highlighter has run under "English.".
const SHEEN = { start: TIMES.underline + 0.3, dur: 0.6 };
let sheenCanvas = null;
/** The header sprite with a slanted band of light crossing it (drawn on a copy, source-atop). */
function headerSheen(hs, p) {
  const { width: w, height: h } = hs.canvas;
  if (!sheenCanvas) sheenCanvas = createCanvas(w, h);
  const c = sheenCanvas.getContext('2d');
  c.globalCompositeOperation = 'source-over';
  c.clearRect(0, 0, w, h);
  c.drawImage(hs.canvas, 0, 0);
  c.globalCompositeOperation = 'source-atop';
  const bx = -120 + (w + 240) * p;
  c.fillStyle = linearGradient(c, bx - 80, 0, bx + 80, h, [
    [0, withAlpha(PALETTE.cream, 0)],
    [0.5, withAlpha(PALETTE.cream, 0.9)],
    [1, withAlpha(PALETTE.cream, 0)],
  ]);
  c.fillRect(0, 0, w, h);
  return sheenCanvas;
}

const calloutCache = new Map();
const captionCache = { sprite: null };

/**
 * A plate (shadow, dark fill, gold rim) with its content, rendered once as a sprite centred on its
 * own middle and turned by `rot`. Glow and shadow are blurs, so they are only paid for once.
 */
function plateSprite(pw, ph, r, drawContent, shadow, fill, rot) {
  const pad = 80;
  const cs = Math.abs(Math.cos(rot));
  const sn = Math.abs(Math.sin(rot));
  const W2 = 2 * Math.ceil((pw * cs + ph * sn) / 2 + pad);
  const H2 = 2 * Math.ceil((pw * sn + ph * cs) / 2 + pad);
  const canvas = createCanvas(W2, H2);
  const c = canvas.getContext('2d');
  c.translate(W2 / 2, H2 / 2);
  c.rotate(rot);
  // Shadow only: draw the shape with its shadow, then cut the shape out so a translucent plate
  // never shows a dark core.
  c.save();
  c.shadowColor = shadow.color;
  c.shadowBlur = shadow.blur;
  c.shadowOffsetY = shadow.dy || 0;
  c.fillStyle = '#000000';
  fillRoundRect(c, -pw / 2, -ph / 2, pw, ph, r);
  c.restore();
  c.save();
  c.globalCompositeOperation = 'destination-out';
  fillRoundRect(c, -pw / 2, -ph / 2, pw, ph, r);
  c.restore();
  fillRoundRect(c, -pw / 2, -ph / 2, pw, ph, r, fill);
  strokeRoundRect(c, -pw / 2 + 1.5, -ph / 2 + 1.5, pw - 3, ph - 3, r - 1, withAlpha(PALETTE.gold, 0.5), 3);
  drawContent(c);
  return { canvas, pw, ph };
}

const CALLOUT_SHADOW = { color: 'rgba(0,0,0,0.6)', blur: 44, dy: 18 };
const CAPTION_SHADOW = { color: 'rgba(0,0,0,0.6)', blur: 52, dy: 22 };
const EDITOR_SHADOW = { color: 'rgba(0,0,0,0.55)', blur: 64, dy: 28 };
const TERM_SHADOW = { color: 'rgba(0,0,0,0.55)', blur: 56, dy: 24 };

/** A keyword callout as one sprite: plate, rim, extruded and glowing gold text. */
function calloutSprite(ctx, c) {
  let s = calloutCache.get(c.text);
  if (!s) {
    const size = LAY.calloutSize;
    const pw = Math.max(LAY.calloutMinW, measureText(ctx, c.text, { font: FAMILY.display, size }).width + 120);
    const ph = size * 0.8 + 70;
    const base = size * 0.36;
    const rot = c.rot;
    s = plateSprite(
      pw,
      ph,
      26,
      (g) => {
        drawText(g, c.text, 0, base + 7, { font: FAMILY.display, size, color: PALETTE.ember, align: 'center' });
        withGlow(g, withAlpha(PALETTE.gold, 0.35), 36, (gg) => {
          drawText(gg, c.text, 0, base, { font: FAMILY.display, size, color: PALETTE.gold, align: 'center' });
        });
      },
      CALLOUT_SHADOW,
      withAlpha(PALETTE.night, 0.93),
      rot,
    );
    calloutCache.set(c.text, s);
  }
  return s;
}

/**
 * Where a callout sits: centred on its own code line, just past the end of the longest line it
 * overlaps, so the plate never covers code (the text it is about stays readable). Layout is fixed,
 * so this is worked out once per callout.
 */
function calloutSpot(s, c, layout, lines) {
  if (!s.spot) {
    const cy = layout.lineTop(c.line) + layout.lineHeight / 2;
    const top = cy - s.ph / 2;
    const bottom = cy + s.ph / 2;
    let endX = layout.charX(c.line, lines[c.line].length);
    lines.forEach((text, i) => {
      const t0 = layout.lineTop(i);
      if (t0 + layout.lineHeight < top || t0 > bottom) return;
      endX = Math.max(endX, layout.charX(i, text.length));
    });
    const cx = Math.min(endX + 40 + s.pw / 2, W - SAFE - s.pw / 2);
    s.spot = { cx, cy };
  }
  return s.spot;
}

const sparkCache = new Map();
/** The spark burst that goes off when a callout pops (deterministic, one per callout). */
function calloutBurst(c, spot) {
  let b = sparkCache.get(c.text);
  if (!b) {
    b = burst({
      seed: c.line + 5,
      x: spot.cx,
      y: spot.cy,
      count: 24,
      speed: 520,
      gravity: 900,
      drag: 1.4,
      life: 0.5,
      lifeJitter: 0.3,
      kind: 'spark',
      size: 14,
    });
    sparkCache.set(c.text, b);
  }
  return b;
}

/** The closing plate as one sprite. */
function captionSprite(ctx) {
  if (!captionCache.sprite) {
    const big = { font: FAMILY.display, size: 96 };
    const small = { font: FAMILY.interSemi, size: 44 };
    const l1 = 'Read it out loud.';
    const l2 = 'It still makes sense.';
    const pw = Math.max(measureText(ctx, l1, big).width, measureText(ctx, l2, small).width) + 150;
    const ph = 210;
    captionCache.sprite = plateSprite(
      pw,
      ph,
      30,
      (g) => {
        drawText(g, l1, 0, -ph / 2 + 108 + 6, { ...big, color: PALETTE.ember, align: 'center' });
        withGlow(g, withAlpha(PALETTE.gold, 0.3), 30, (gg) => {
          drawText(gg, l1, 0, -ph / 2 + 108, { ...big, color: PALETTE.gold, align: 'center' });
        });
        drawText(g, l2, 0, -ph / 2 + 166, { ...small, color: PALETTE.cream, align: 'center' });
      },
      CAPTION_SHADOW,
      withAlpha(PALETTE.night, 0.94),
      LAY.captionRot,
    );
  }
  return captionCache.sprite;
}

// ---- timing helpers -------------------------------------------------------------------------

/** What is on screen in the editor at time T: visible characters per line, and the caret. */
function typedState(plan, T) {
  const N = plan.lines.length;
  const vis = new Array(N).fill(0);
  let last = -1;
  for (let k = 0; k < N; k++) {
    const us = plan.units[k];
    let n = 0;
    while (n < us.length && plan.unitTimes[k][n] <= T) n++;
    if (n > 0) {
      vis[k] = us[n - 1].end;
      last = k;
    }
  }
  let cur;
  if (T < TIMES.typeStart) {
    cur = { line: 0, col: 0, shape: 'block', color: PALETTE.gold, on: blink(T) };
  } else if (T < plan.typeEnd) {
    const line = Math.max(0, last);
    cur = { line, col: vis[line], shape: 'block', color: PALETTE.gold, on: true };
  } else {
    cur = { line: N - 1, col: vis[N - 1], shape: 'block', color: PALETTE.gold, on: blink(T) };
  }
  return { vis, cur };
}

/** 0..1 visibility of a pop that started tt seconds ago: pops in at once, leaves after `hold`. */
function popEnvelope(tt, hold) {
  if (tt < 0) return 0;
  return clamp(tt / (2 / 60)) * (1 - inCubic(clamp((tt - hold) / 0.15)));
}

// ---- drawing --------------------------------------------------------------------------------

/**
 * Backdrop: the cached glow layer drifts a few px for depth. The dot grid stays put: a dot grid
 * that scrolls by whole pixels steps (it judders), and a sub-pixel blit costs too much per frame.
 */
function drawBackdrop(ctx, T) {
  const g = glowCanvas();
  ctx.drawImage(g, Math.round(-24 + 12 * Math.sin(T * 0.35)), Math.round(-24 + 8 * Math.cos(T * 0.27)));
  ctx.drawImage(dotsCanvas(), -24, -24);
}

/** The leading gold edge of a wipe. */
function wipeEdge(ctx, x) {
  ctx.save();
  withGlow(ctx, withAlpha(PALETTE.gold, 0.9), 36, (c) => {
    c.fillStyle = PALETTE.gold;
    c.fillRect(x - 3, 0, 6, H);
  });
  ctx.restore();
}

/** "It reads like English." Letters spring in with a 2-frame stagger; "English." is gold. */
function drawHeader(ctx, T, fade) {
  const { x, y, size, text } = LAY.head;
  const en = text.indexOf('English');
  if (T >= HEADER_SETTLED) {
    const hs = headerSprite(ctx);
    ctx.save();
    ctx.globalAlpha = fade;
    const sheen = clamp((T - SHEEN.start) / SHEEN.dur);
    if (sheen > 0 && sheen < 1) {
      ctx.drawImage(headerSheen(hs, sheen), Math.round(x - hs.ox), Math.round(y - hs.oy));
    } else {
      ctx.drawImage(hs.canvas, Math.round(x - hs.ox), Math.round(y - hs.oy));
    }
    ctx.restore();
  } else {
    drawTextLetters(
      ctx,
      text,
      x,
      y,
      (c, m) => {
        const lt = T - TIMES.header - m.i * (2 / 60);
        if (lt <= 0) return false;
        const s = spring(lt, { freq: 2.4, damping: 0.5 });
        c.globalAlpha = clamp(lt / (5 / 60)) * fade;
        c.translate(m.cx, m.cy);
        c.rotate((1 - s) * -0.12);
        c.scale(0.6 + 0.4 * s, 0.6 + 0.4 * s);
        c.translate(-m.cx, -m.cy);
        if (m.i >= en) c.fillStyle = PALETTE.gold;
        // A hard drop extrusion (cheap), in the same style as the callouts.
        c.save();
        c.globalAlpha = c.globalAlpha * 0.5;
        c.fillStyle = PALETTE.night;
        c.fillText(m.ch, 0, 8);
        c.restore();
      },
      { font: FAMILY.display, size, color: PALETTE.straw },
    );
  }
  // A highlighter bar sweeps under "English.".
  const pre = measureText(ctx, text.slice(0, en), { font: FAMILY.display, size }).width;
  const wEn = measureText(ctx, text.slice(en), { font: FAMILY.display, size }).width;
  const p = outExpo(clamp((T - TIMES.underline) / 0.3));
  if (p > 0) {
    ctx.save();
    ctx.globalAlpha = fade;
    fillRoundRect(ctx, x + pre, y + 22, wEn * p, 10, 5, PALETTE.gold);
    ctx.restore();
  }
}

/** The editor: the static plate, then the typed code, line numbers, caret and status text. */
function drawEditor(ctx, plan, T, x, y, alpha, meta) {
  if (alpha <= 0) return null;
  const { w, h } = LAY.ed;
  let layout = null;
  const xr = Math.round(x);
  const yr = Math.round(y);
  const plate = panelPlate('editor', w, h, {
    shadow: EDITOR_SHADOW,
    body: PALETTE.loam,
    bar: darken(PALETTE.loam, 0.3),
    status: darken(PALETTE.loam, 0.3),
    title: 'tour.ptl',
  });
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.drawImage(plate.canvas, xr - plate.pad, yr - plate.pad);

  const { vis, cur } = typedState(plan, T);
  const hl = [{ line: cur.line, color: withAlpha(PALETTE.gold, 0.07) }];
  for (const p of plan.prints) {
    if (T >= p.time && T < p.time + 0.5) {
      hl.push({ line: p.line, color: withAlpha(PALETTE.gold, 0.14 * (1 - progress(T, p.time, p.time + 0.5))) });
    }
  }
  ctx.save();
  ctx.beginPath();
  ctx.rect(xr, yr + LAY.chromeH, w, h - LAY.chromeH - LAY.statusH);
  ctx.clip();
  layout = drawCodeBlock(ctx, {
    lines: plan.lines,
    lang: 'potato',
    x: xr + LAY.code.padLeft,
    y: yr + LAY.chromeH + LAY.code.padTop,
    fontSize: plan.codeSize,
    lineHeight: LAY.code.lh,
    showLineNumbers: true,
    visibleChars: vis,
    cursor: cur,
    highlight: hl,
  });
  ctx.restore();

  const base = yr + h - LAY.statusH / 2 + 8;
  drawText(ctx, `Ln ${cur.line + 1}, Col ${cur.col + 1}`, xr + 26, base, {
    font: FAMILY.mono,
    size: 22,
    color: withAlpha(PALETTE.straw, 0.7),
  });
  drawText(ctx, `PotatoLang ${meta.version} · ${meta.codename}`, xr + w - 26, base, {
    font: FAMILY.mono,
    size: 22,
    color: withAlpha(PALETTE.straw, 0.55),
    align: 'right',
  });
  ctx.restore();
  return layout;
}

/** A gold frame around the keyword in its code line while its callout is up (drawn above the veil). */
function drawKeywordBox(ctx, c, layout, env) {
  if (env <= 0 || !layout) return;
  const x0 = layout.charX(c.line, c.col0) - 7;
  const x1 = layout.charX(c.line, c.col1) + 7;
  const y0 = layout.lineTop(c.line) + 4;
  const h = layout.lineHeight - 8;
  ctx.save();
  ctx.globalAlpha = env;
  fillRoundRect(ctx, x0, y0, x1 - x0, h, 8, withAlpha(PALETTE.gold, 0.14));
  strokeRoundRect(ctx, x0, y0, x1 - x0, h, 8, PALETTE.gold, 2.5);
  ctx.restore();
}

/** The terminal: the static plate, then real output lines that slide in as they print. */
function drawStdout(ctx, plan, T, x, y, alpha) {
  const { w, h } = LAY.tm;
  const xr = Math.round(x);
  const yr = Math.round(y);
  const plate = panelPlate('stdout', w, h, {
    shadow: TERM_SHADOW,
    body: PALETTE.night,
    bar: PALETTE.loam,
    status: PALETTE.loam,
    title: 'stdout',
  });
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.drawImage(plate.canvas, xr - plate.pad, yr - plate.pad);

  const { lh, padTop, padLeft } = LAY.out;
  const size = plan.outSize;
  const m = measureMono(ctx, size);
  const baseOff = (lh - (m.ascent + m.descent)) / 2 + m.ascent;
  const top = yr + LAY.chromeH + padTop;
  const x0 = xr + padLeft;

  ctx.save();
  ctx.beginPath();
  ctx.rect(xr, yr + LAY.chromeH, w, h - LAY.chromeH - LAY.statusH);
  ctx.clip();
  let printed = 0;
  plan.prints.forEach((p, i) => {
    if (T < p.time) return;
    printed = i + 1;
    const age = T - p.time;
    const s = spring(age, { freq: 2.4, damping: 0.5 });
    const a = clamp(age / (2 / 60));
    const base = top + i * lh + baseOff;
    const tint = mix(PALETTE.gold, PALETTE.cream, clamp(age / 0.35));
    let xx = x0 + (1 - s) * -28;
    for (const seg of p.text.split(/(\d+)/)) {
      if (!seg) continue;
      const col = /^\d+$/.test(seg) ? PALETTE.amber : tint;
      xx += drawText(ctx, seg, xx, base, { font: FAMILY.mono, size, color: col, alpha: a });
    }
  });

  if (blink(T)) {
    ctx.fillStyle = PALETTE.gold;
    ctx.fillRect(x0, top + printed * lh + baseOff - m.ascent, m.adv, m.ascent + m.descent);
  }
  ctx.restore();

  drawText(ctx, `${printed} of ${plan.outputs.length} lines out`, xr + w - 26, yr + h - LAY.statusH / 2 + 8, {
    font: FAMILY.mono,
    size: 22,
    color: withAlpha(PALETTE.straw, 0.7),
    align: 'right',
  });
  ctx.restore();
}

/**
 * Spud stands on the top edge of the stdout panel and reads along. He drops in so that he lands
 * on the beat when the first line types (17.0), squashes on every printed line, looks down at the
 * output, blinks, and grins once the program has finished.
 */
function drawSpudReader(ctx, plan, T, outK, fade) {
  const { x, size, drop, fallT } = LAY.spud;
  const landT = TIMES.typeStart;
  const feetY = LAY.tm.y + outK * 120;
  let y = feetY;
  let squash;
  if (T < landT) {
    const e = inQuad(clamp((T - fallT) / (landT - fallT)));
    y = feetY - drop * (1 - e);
    squash = -0.12 * progress(T, fallT, landT); // stretched while it falls
  } else {
    squash = 0.25 * (1 - spring(T - landT, { freq: 2.2, damping: 0.35 })); // squash on landing, then boing back
  }
  let last = null;
  let loud = null;
  for (const p of plan.prints) {
    if (T < p.time) break;
    last = p;
    if (/\d/.test(p.text) && T < p.time + 0.6) loud = p;
  }
  if (last) squash += 0.12 * (1 - progress(T, last.time, last.time + 0.3)); // a flick on each print
  const mouth = loud ? 'o' : last && T >= last.time + 0.5 ? 'grin' : 'smile';
  const appear = clamp((T - fallT) / 0.1) * fade;
  if (appear <= 0) return;

  // A contact shadow on the panel edge: it marks where he will land, and tightens as he falls.
  const near = progress(T, fallT, landT);
  groundShadow(ctx, x, feetY, size * (0.22 + 0.16 * near), size * 0.04 * (1 + near), 0.5 * near * fade, PALETTE.night);

  ctx.save();
  ctx.globalAlpha = appear;
  drawSpud(ctx, {
    x,
    y,
    size,
    squash,
    mouth,
    blink: blink(T, 4 * BEAT, 0.06) ? 1 : 0,
    look: { x: -0.2, y: 0.6 },
    sprout: 0.3 + 0.7 * progress(T, landT, plan.typeEnd),
    cheeks: 0.6,
  });
  ctx.restore();
}

/**
 * A keyword callout: a dark plate with gold Display text. It springs in on the beat (scale only,
 * the tilt is baked into its sprite), holds 1.5 beats and leaves.
 */
function drawCallout(ctx, c, T, fade, ed) {
  const tt = T - c.pop;
  const env = popEnvelope(tt, HOLD) * fade;
  if (env <= 0 || !ed.layout) return;
  const s = spring(tt, { freq: 2.7, damping: 0.4 });
  const k = (0.55 + 0.45 * s) * (1 - 0.2 * inCubic(clamp((tt - HOLD) / 0.15)));
  const bob = Math.sin(clamp(tt, 0, HOLD) * Math.PI * 1.2) * 6;
  const sp = calloutSprite(ctx, c);
  const spot = calloutSpot(sp, c, ed.layout, ed.lines);
  const cx = spot.cx;
  const cy = spot.cy + bob;

  ctx.save();
  ctx.globalAlpha = env;
  if (Math.abs(k - 1) < 0.002) {
    // Settled: a whole-pixel blit, which is the cheap path.
    ctx.drawImage(sp.canvas, Math.round(cx - sp.canvas.width / 2), Math.round(cy - sp.canvas.height / 2));
  } else {
    ctx.translate(cx, cy);
    ctx.scale(k, k);
    ctx.drawImage(sp.canvas, -sp.canvas.width / 2, -sp.canvas.height / 2);
  }
  ctx.restore();

  // The sparks go off on the beat, over the plate, and are gone in half a second.
  if (tt >= 0 && tt < 0.8) {
    drawBurst(ctx, calloutBurst(c, spot), tt, { colors: [PALETTE.gold, PALETTE.amber, PALETTE.straw], alpha: fade });
  }
}

/** The closing line: "Read it out loud." / "It still makes sense." */
function drawCaption(ctx, T, fade) {
  const tt = T - TIMES.caption;
  const hold = 1.5;
  const env = popEnvelope(tt, hold) * fade;
  if (env <= 0) return;
  const s = spring(tt, { freq: 2.4, damping: 0.45 });
  const k = (0.6 + 0.4 * s) * (1 - 0.15 * inCubic(clamp((tt - hold) / 0.15)));
  const sp = captionSprite(ctx);
  ctx.save();
  ctx.globalAlpha = env;
  if (Math.abs(k - 1) < 0.002) {
    ctx.drawImage(sp.canvas, Math.round(LAY.captionX - sp.canvas.width / 2), Math.round(LAY.captionY - sp.canvas.height / 2));
  } else {
    ctx.translate(LAY.captionX, LAY.captionY);
    ctx.scale(k, k);
    ctx.drawImage(sp.canvas, -sp.canvas.width / 2, -sp.canvas.height / 2);
  }
  ctx.restore();
}

// ---- scene ----------------------------------------------------------------------------------

export default {
  id: 's3-english',
  start: START,
  end: END,
  get cues() {
    return cuesFromFacts();
  },
  // t: seconds since START (negative or > DUR inside the transition pad). Draw nothing outside 0..DUR.
  draw(ctx, t, info) {
    if (t < 0 || t > DUR) return;
    const { data, T } = info;
    const plan = planFor(data);
    const meta = { version: data.version, codename: data.codename };

    // Exit: the panels drop away and the soil wipes out to the right, done by 28.0.
    const exitP = clamp((T - TIMES.exit) / 0.5);
    const outK = inCubic(exitP);
    const fade = 1 - outK;
    // Entrance: a soil wipe from the left with a gold leading edge, done by 16.35.
    const inEdge = W * outCubic(clamp((T - TIMES.wipe) / 0.35));
    const outEdge = W * outCubic(exitP);
    const panelsStill = T >= SETTLED_IN && T < TIMES.exit;

    // 1. Backdrop. While the panels are still, it is only drawn where they do not cover it.
    ctx.save();
    if (panelsStill) {
      // The panels are opaque and drawn over this, so the backdrop needs no clip here (a clip on
      // a path costs more per frame than the few covered pixels).
    } else {
      ctx.beginPath();
      ctx.rect(outEdge, 0, Math.max(0, inEdge - outEdge), H);
      ctx.clip();
    }
    drawBackdrop(ctx, T);
    ctx.restore();
    if (inEdge < W - 1) wipeEdge(ctx, inEdge);
    if (exitP > 0 && exitP < 1) wipeEdge(ctx, outEdge);

    // 2. Header.
    drawHeader(ctx, T, fade);

    // 3. Editor (slides in from the left), stdout (from the right, one 8th later), Spud on its edge.
    const sEd = spring(T - TIMES.wipe, { freq: 1.9, damping: 0.62 });
    const sTm = spring(T - TIMES.terminal, { freq: 1.9, damping: 0.62 });
    const edLayout = drawEditor(
      ctx,
      plan,
      T,
      LAY.ed.x + (1 - sEd) * -240,
      LAY.ed.y + outK * 120,
      clamp((T - TIMES.wipe) / 0.12) * fade,
      meta,
    );
    drawStdout(
      ctx,
      plan,
      T,
      LAY.tm.x + (1 - sTm) * 240,
      LAY.tm.y + outK * 120,
      clamp((T - TIMES.terminal) / 0.12) * fade,
    );
    drawSpudReader(ctx, plan, T, outK, fade);

    // 4. One focal point at a time: a soft veil over the panels under a callout or the caption.
    let calloutEnv = 0;
    for (const c of plan.callouts) calloutEnv = Math.max(calloutEnv, popEnvelope(T - c.pop, HOLD));
    const captionEnv = popEnvelope(T - TIMES.caption, 1.5);
    const veil = Math.max(calloutEnv * 0.45, captionEnv * 0.6) * fade;
    if (veil > 0.001) {
      // Only the two panels are veiled (their rounded shapes), so the backdrop keeps its glow with no edge.
      ctx.save();
      ctx.beginPath();
      roundRectPath(ctx, LAY.ed.x, LAY.ed.y, LAY.ed.w, LAY.ed.h, LAY.radius);
      roundRectPath(ctx, LAY.tm.x, LAY.tm.y, LAY.tm.w, LAY.tm.h, LAY.radius);
      ctx.clip();
      ctx.globalAlpha = veil;
      fillBackground(ctx, PALETTE.night);
      ctx.restore();
    }
    // The keyword in the code lights up in its gold frame while its callout is up.
    for (const c of plan.callouts) drawKeywordBox(ctx, c, edLayout, popEnvelope(T - c.pop, HOLD) * fade);
    const ed = { layout: edLayout, lines: plan.lines };
    for (const c of plan.callouts) drawCallout(ctx, c, T, fade, ed);
    drawCaption(ctx, T, fade);
  },
};
