// Scene 5: "Bake it into anything (+ ASM)". Global 36.0 to 48.0 (BRIEF section 5).
//
//   36.0  header kinetic-types in; the program card lands on the same beat, and its lines print in
//   37.0  oven glow pulses on every beat (gold core, ember rim) with a heat ring and steam sparks
//   37.5  the card splits: Rust, JavaScript, Python, then x86-64 Assembly fan out, one per beat
//   39.5  the assembly card glows and a NEW stamp slams into its title bar; the rest dim at 39.75
//   40.0  GLITCH (RGB split, slice displacement, 8 frames): the card opens to the full screen as a
//         CRT terminal and the real `bake.asm_full` scrolls with phosphor glow and scanlines
//   41.5  a prompt band rises from the bottom; `potato bake hello.ptl --to exe` is typed
//   43.0  Enter: the real CLI output springs onto a plate above the band; four stats slam in to 44.5;
//         the scrolling code dims to 40 % behind them (a soft haze over it, 43.0 to 43.2)
//   47.0  the CRT powers off into a line (it holds), then a dot, and the frame is empty for scene 6
//
// Stats, CLI panel and prompt are opaque plates (near-black at 94 %, amber border) drawn on their
// own layer after the phosphor bloom, so no code light shows through them.
//
// Every number, line of code and output string comes from info.data (data/facts.json).
// Everything is a pure function of (T, data): springs, seeded noise, no Math.random().
//
// Performance: pattern fills and blurred shadows on large areas are the expensive operations on
// this canvas, so the static layers (background, oven glow, card bodies with their shadows, glow
// ring) are built once into offscreen canvases and drawn with transforms. The CRT glow is a
// quarter-resolution, blurred copy of the frame added back with bilinear upscaling. From 41.5 the
// stats, CLI panel and prompt draw on one full-size layer that has its own quarter-resolution glow;
// from 43.0 the same blurred copy also gives the dimmed code its soft-focus haze.

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, withAlpha, darken, mix } from '../engine/color.js';
import { FAMILY, font } from '../engine/fonts.js';
import {
  drawText,
  drawTextLetters,
  fillRoundRect,
  strokeRoundRect,
  clipRoundRect,
  measureText,
  setShadow,
  clearShadow,
  windowChrome,
  badge,
  linearGradient,
  EMOJI_FAMILY,
} from '../engine/draw.js';
import { drawCodeBlock, drawTerminal, measureMono } from '../engine/code.js';
import { spring, outCubic, inQuad, inCubic, inOutCubic } from '../engine/ease.js';
import { W, H, clamp, lerp, progress, blink, beatPhase, valueNoise1, typedChars } from '../engine/timeline.js';
import { burst, drawBurst } from '../engine/particles.js';
import { glitch } from '../engine/fx.js';
import { sanitize, wrapPlain, wrapCli, sliceFrom, findLine, fmtInt, buildCodeRows } from './lib-s5-text.js';

const START = 36;
const END = 48;
const DUR = END - START;

// ---- layout (logical 1920 x 1080; 96 px safe margin) ----------------------------------------

const SAFE = 96;
const GAP = 24;
const HEAD_TEXT = 'Bake it into anything.';
const HEAD_SIZE = 120; // BRIEF: titles 120 to 260 px
const HEAD_BASE = 190; // baseline: ink top about y 105, descenders about y 213
const GRID_TOP = 252;
const GRID_BOTTOM = H - SAFE; // 984
const CARD_W = (W - 2 * SAFE - GAP) / 2; // 852
const CARD_H = (GRID_BOTTOM - GRID_TOP - GAP) / 2; // 354
const SLOT = {
  rust: { x: SAFE, y: GRID_TOP },
  js: { x: SAFE + CARD_W + GAP, y: GRID_TOP },
  py: { x: SAFE, y: GRID_TOP + CARD_H + GAP },
  asm: { x: SAFE + CARD_W + GAP, y: GRID_TOP + CARD_H + GAP },
};
// The source card sits in the centre of the grid, the same size as one slot, so the split
// happens without any scale jump.
const CENTRE = { x: (W - CARD_W) / 2, y: (GRID_TOP + GRID_BOTTOM) / 2 - CARD_H / 2 };
const SHADOW_M = 80; // margin around a cached card sprite, for its blurred shadow
const OVEN_R = 720; // radius of the cached oven glow sprite

const BAR_H = 56;
const PAD_X = 30;
const CODE_Y = BAR_H + 12; // code top inside a card
const FS = 28; // code font size (BRIEF: code >= 28 px)
const LH = 38; // card code line height
const ROWS = 7; // code rows per card
const CODE_H = ROWS * LH;
const FONT_REG = font(FAMILY.mono, FS);
const FONT_BOLD = font(FAMILY.monoBold, FS);

// The NEW stamp sits in the card's title bar, just left of the language pill.
const STAMP = { text: 'NEW', size: 38, padX: 20, padY: 4, border: 5, rot: -0.16, letterSpacing: 2 };

// CRT layout
const CRT_LH = 34;
const CRT_TOP = 110; // first text row on the full screen
const BAND_Y = 896; // prompt band top (the band runs to the bottom edge)
const STAT_SIZE = 116;
const STAT_BASE = [218, 358, 498, 638]; // baselines of the four stat rows (pitch 140)
const STAT_X = 120; // left edge of every stat plate and of the CLI panel (one column)
const STAT_PAD = 30; // inner padding of a stat plate, left and right
const STAT_DROP = 36; // px a stat plate starts above its place (kept clear of its neighbours)
// Plate, relative to the baseline. The digits rise 82 px above the baseline and sit 18 px below
// it (plus a comma), so 18 px of air is left on top and below: the number is centred in its plate.
const STAT_PLATE = { top: -100, h: 118 };
const OUT_FS = 34; // CLI panel font size
const OUT_LH = 46; // CLI panel row pitch (the rows shrink only if there are more than three)
const OUT_SPAN = 104; // px for all row pitches from the first row to the last (3 rows: 2 pitches, 92 px)
const OUT_X = 150; // text left edge of the CLI panel (the plate starts at STAT_X)
const OUT_COLS = 80; // longest CLI row in cells: 150 + 80 * 20.4 stays inside the 96 px margin
const CLI_TEXT_COL = 3; // the words after the emoji start in this cell (the emoji ink is 2.1 cells)
const OUT_BOTTOM = 846; // baseline of the last output line
const SCROLL_RAMP = 0.6; // s, the scroll speeds up from rest
const SCROLL_SPEED = 22; // rows per second, steady after the ramp

// ---- timeline (global seconds) ---------------------------------------------------------------

const T_HEAD = 36.0;
const T_CARD = 36.0; // the program card lands with the header, on the same beat
const T_OVEN = 37.0;
const T_SPLIT = 37.5;
const FLY = { rust: 37.5, js: 38.0, py: 38.5, asm: 39.0 };
const T_SHEEN = 38.0; // a light sweep crosses the header once the cards are in flight
const SHEEN_DUR = 0.9;
const T_STAMP = 39.5;
const T_DIM = 39.75;
const T_CRT = 40.0;
const T_OPEN = 40.45;
const T_PROMPT = 41.5;
const CMD = 'potato bake hello.ptl --to exe';
const CMD_CPS = 25;
const T_ENTER = 43.0;
const STAT_T = [43.0, 43.5, 44.0, 44.5];
const DIM_T = STAT_T[0]; // the scrolling code dims as the stats come in
const DIM_DUR = 0.2; // s, the dim eases in over 12 frames
const DIM_LEVEL = 0.4; // the code keeps 40 % of its alpha while the stats are up
const HAZE = 0.5; // strength of the soft-focus haze over the dimmed code (0 to 1)
const T_OFF = 47.0; // vertical collapse to a slit
const T_OFF_LINE = 47.2; // the bright slit holds
const T_OFF_SHRINK = 47.5; // the slit shrinks to a dot
const T_OFF_DOT = 47.7;
const T_OFF_END = 47.86;

// CRT inks: mnemonics are the bold, brightest ink; registers are cream; the rest is phosphor amber.
const CRT_INK = {
  kw: '#FFD86B', // mnemonics (bold)
  reg: '#FFF6DC', // registers
  num: '#FFB347',
  str: '#FFC870',
  comment: '#8F6C2A',
  label: '#FFE08A',
  directive: '#E9A23B',
  type: '#D99A2B', // QWORD PTR and friends: dimmer, so they do not compete with mnemonics
  punct: '#E0A030',
  ident: '#FFB000',
  plain: '#F0A820',
  fn: '#FFCB5C',
  literal: '#FFB000',
  interp: '#FFE08A',
};
const PHOS = PALETTE.phosphor;
const PHOS_SOFT = '#FFC24A';
const HEAD_SHEEN = '#FFF4E0';

// ---- data preparation (once per process) -----------------------------------------------------

let PREP = null;

function prep(data) {
  if (PREP) return PREP;
  const b = data.snippets.bake;
  const lines = (src) => String(src ?? '').split('\n').map(sanitize);

  // Source card: the long comment wraps to two rows (40 columns, so no word sits in the fade).
  const source = lines(b.source).flatMap((l) => wrapPlain(l, 40));
  const rust = lines(b.rust);
  const js = lines(b.js);
  const py = lines(b.python);
  const asm = lines(b.asm);
  const asmFull = lines(b.asm_full);

  // Every card shows the same weigh() function in its own language, cut from the real output.
  const cards = {
    rust: { tab: 'bake.rs', badge: 'Rust', lang: 'rust', lines: sliceFrom(rust, /^fn f_weigh/, ROWS), pillFill: PALETTE.straw },
    js: { tab: 'bake.js', badge: 'JavaScript', lang: 'js', lines: sliceFrom(js, /^function f_weigh/, ROWS), pillFill: PALETTE.straw },
    py: { tab: 'bake.py', badge: 'Python', lang: 'python', lines: sliceFrom(py, /^def f_weigh/, ROWS), pillFill: PALETTE.straw },
    asm: { tab: 'bake.s', badge: 'x86-64 Assembly', lang: 'asm', lines: sliceFrom(asm, /^# func weigh/, ROWS), pillFill: PALETTE.gold },
  };
  const sourceCard = { tab: 'bake.ptl', badge: 'PotatoLang', lang: 'potato', lines: source, pillFill: PALETTE.gold };

  // Stamp position (card space): right-aligned to the pill, so "x86-64 Assembly NEW" reads as one label.
  const probe = createCanvas(8, 8).getContext('2d');
  const pillW = measureText(probe, cards.asm.badge, { font: FAMILY.display, size: 28 }).width + 40;
  const stampW = measureText(probe, STAMP.text, { font: FAMILY.display, size: STAMP.size, letterSpacing: STAMP.letterSpacing }).width + 2 * STAMP.padX;
  const stamp = { x: CARD_W - 22 - pillW - 14 - stampW / 2, y: BAR_H / 2 };

  // The CRT shows the whole generated file, starting at the weigh() function.
  const crt = buildCodeRows(asmFull, 'asm', 100);
  const scrollFrom = crt.firstRowOf[findLine(asmFull, /^# func weigh/, 0)] ?? 0;

  // Real CLI output, one entry per terminal row (see wrapCli). Every row is kept: nothing is cut.
  // Trailing empty lines are dropped.
  const cli = [];
  for (const raw of String(b.exe_cli_output ?? '').split('\n')) {
    const line = raw.replace(/\r$/, '');
    if (line === '') cli.push({ emoji: '', col: 0, text: '' });
    else cli.push(...wrapCli(line, OUT_COLS, CLI_TEXT_COL));
  }
  while (cli.length > 0 && cli[cli.length - 1].emoji === '' && cli[cli.length - 1].text === '') cli.pop();

  // Stats. The asm numbers are only shown when the data is real, not a placeholder.
  const asm_ = data.asm ?? {};
  const bytesOk = !data.placeholder && asm_.available === true && Number.isFinite(asm_.binary_bytes);
  const stats = [
    { t: STAT_T[0], parts: [bytesOk ? { big: true, num: asm_.binary_bytes } : { big: true, text: 'TBD' }, { big: false, text: 'byte binary' }] },
    { t: STAT_T[1], parts: [{ big: true, text: '0' }, { big: false, text: 'dependencies' }] },
    { t: STAT_T[2], parts: [{ big: true, text: 'no' }, { big: false, text: 'libc' }] },
    { t: STAT_T[3], parts: [{ big: false, text: 'talks straight to the' }, { big: true, text: 'Linux kernel' }] },
  ];

  PREP = { source: sourceCard, cards, crt, scrollFrom, cli, stats, bytesOk, stamp };
  return PREP;
}

// ---- cached layers ---------------------------------------------------------------------------

let BUF = null;

/** Soil, a 48 px dot grid and a far ring: built once, drawn with a small drift (parallax). */
function buildBackground() {
  const c = createCanvas(W + 48, H + 48);
  const x = c.getContext('2d');
  x.fillStyle = PALETTE.soil;
  x.fillRect(0, 0, W + 48, H + 48);
  x.fillStyle = withAlpha(PALETTE.gold, 0.13);
  x.beginPath();
  for (let y = 24; y < H + 48; y += 48) for (let px = 24; px < W + 48; px += 48) x.rect(px - 1.5, y - 1.5, 3, 3);
  x.fill();
  x.strokeStyle = withAlpha(PALETTE.ember, 0.05);
  x.lineWidth = 3;
  x.beginPath();
  x.arc(W / 2, CENTRE.y + CARD_H / 2, 860, 0, Math.PI * 2);
  x.stroke();
  return c;
}

/** The oven glow: gold at the core, ember at the rim, transparent at the edge. */
function buildOven() {
  const c = createCanvas(2 * OVEN_R, 2 * OVEN_R);
  const x = c.getContext('2d');
  const g = x.createRadialGradient(OVEN_R, OVEN_R, 0, OVEN_R, OVEN_R, OVEN_R);
  g.addColorStop(0, withAlpha(PALETTE.gold, 0.5));
  g.addColorStop(0.42, withAlpha(PALETTE.ember, 0.2));
  g.addColorStop(1, withAlpha(PALETTE.ember, 0));
  x.fillStyle = g;
  x.fillRect(0, 0, 2 * OVEN_R, 2 * OVEN_R);
  return c;
}

function buffers() {
  if (!BUF) {
    BUF = {
      bg: buildBackground(),
      oven: buildOven(),
      quarter: createCanvas(W / 4, H / 4), // the bloom source
      overlay: createCanvas(W, H), // the stats, CLI panel and prompt, on their own layer
      cards: {}, // card key -> sprite (card body with its shadow), built on first use
      glow: null, // the assembly card's glow ring
    };
  }
  return BUF;
}

function cardSprite(B, key, card) {
  if (!B.cards[key]) {
    const c = createCanvas(CARD_W + 2 * SHADOW_M, CARD_H + 2 * SHADOW_M);
    const x = c.getContext('2d');
    x.translate(SHADOW_M, SHADOW_M);
    drawCard(x, card, {});
    B.cards[key] = c;
  }
  return B.cards[key];
}

function glowSprite(B) {
  if (!B.glow) {
    const c = createCanvas(CARD_W + 2 * SHADOW_M, CARD_H + 2 * SHADOW_M);
    const x = c.getContext('2d');
    x.translate(SHADOW_M, SHADOW_M);
    setShadow(x, { color: withAlpha(PALETTE.gold, 0.75), blur: 54, dx: 0, dy: 0 });
    strokeRoundRect(x, 0, 0, CARD_W, CARD_H, 26, PALETTE.gold, 4);
    B.glow = c;
  }
  return B.glow;
}

// ---- helpers ---------------------------------------------------------------------------------

/** Draw fn with the card's top-left at (x, y), scale (sx, sy) and rotation about its centre. */
function placed(ctx, x, y, sx, sy, rot, fn) {
  ctx.save();
  ctx.translate(x + CARD_W / 2, y + CARD_H / 2);
  ctx.rotate(rot);
  ctx.scale(sx, sy);
  ctx.translate(-CARD_W / 2, -CARD_H / 2);
  fn(ctx);
  ctx.restore();
}

function lerpRect(a, b, k) {
  return { x: lerp(a.x, b.x, k), y: lerp(a.y, b.y, k), w: lerp(a.w, b.w, k), h: lerp(a.h, b.h, k), r: lerp(a.r, b.r, k) };
}

function ring(ctx, cx, cy, r, color, alpha, width) {
  if (alpha <= 0.002 || r <= 0) return;
  ctx.save();
  ctx.globalAlpha *= alpha;
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.stroke();
  ctx.restore();
}

/** A small language pill in the card chrome. rightX is the right edge. Returns its width. */
function pill(ctx, text, rightX, cy, fill, ink) {
  const m = measureText(ctx, text, { font: FAMILY.display, size: 28 });
  const w = m.width + 40;
  const h = 42;
  const x = rightX - w;
  fillRoundRect(ctx, x, cy - h / 2, w, h, h / 2, fill);
  drawText(ctx, text, x + w / 2, cy + (m.ascent - m.descent) / 2, {
    font: FAMILY.display,
    size: 28,
    color: ink,
    align: 'center',
  });
  return w;
}

// ---- stage 1: header, background, cards -----------------------------------------------------

function drawBackground(ctx, T, B) {
  // Far layer drifts slowly (parallax depth). Whole-pixel offsets keep the blit on the fast path.
  const drift = (T - START) * 9;
  ctx.drawImage(B.bg, -(Math.round(drift) % 48), -(Math.round(drift * 0.6) % 48));
}

function drawOven(ctx, T, B) {
  const up = clamp(spring(T - T_OVEN, { freq: 2.4, damping: 0.36 }), 0, 1.15);
  const after = 1 - 0.35 * progress(T, T_SPLIT, 39.5);
  const off = 1 - progress(T, 39.9, T_CRT + 0.05);
  // One flare per beat from 37.0: bright on the beat, falling away before the next. It fades out
  // over 39.0 to 39.5 so the glow settles into the split state without a jump.
  const flare = T >= T_OVEN && T < 39.5 ? (1 - beatPhase(T)) ** 2 * (1 - progress(T, 39.0, 39.5)) : 0;
  const I = up * after * off * (0.7 + 0.3 * flare);
  const cx = W / 2;
  const cy = CENTRE.y + CARD_H / 2;
  if (I > 0.001) {
    ctx.save();
    ctx.globalAlpha *= I;
    ctx.translate(cx, cy);
    ctx.scale(1 + 0.03 * flare, 1 + 0.03 * flare);
    ctx.drawImage(B.oven, -OVEN_R, -OVEN_R);
    ctx.restore();
  }
  // Two heat rings from the oven, each starting on its own beat (progress() is 0 before a start,
  // so the start check is what keeps them off the screen until then).
  if (T >= T_OVEN) {
    const k1 = progress(T, T_OVEN, T_OVEN + 0.9);
    ring(ctx, cx, cy, lerp(360, 1200, outCubic(k1)), PALETTE.gold, 0.4 * (1 - k1), 6);
  }
  if (T >= T_SPLIT) {
    const k2 = progress(T, T_SPLIT, T_SPLIT + 0.7);
    ring(ctx, cx, cy, lerp(300, 1000, outCubic(k2)), PALETTE.amber, 0.3 * (1 - k2), 4);
  }
}

const HEADER_CHARS = HEAD_TEXT;

function drawHeader(ctx, T) {
  const tl = T - T_HEAD;
  drawTextLetters(
    ctx,
    HEADER_CHARS,
    SAFE,
    HEAD_BASE,
    (c, m) => {
      const k = tl - m.i * (2 / 60); // per-letter clock, 2 frames apart
      if (k < 0) return false;
      const s = Math.max(0.001, spring(k, { freq: 2.3, damping: 0.42 }));
      const exitK = inCubic(progress(T, T_DIM + m.i / 60, T_DIM + m.i / 60 + 0.18));
      c.globalAlpha = clamp(k / (4 / 60)) * (1 - exitK);
      c.translate(0, (1 - s) * -70 + exitK * 80);
      c.translate(m.cx, m.cy);
      c.rotate((1 - clamp(k / 0.5)) * -0.1);
      c.scale(s, s);
      c.translate(-m.cx, -m.cy);
      c.shadowColor = PALETTE.ember;
      c.shadowOffsetX = 0;
      c.shadowOffsetY = 9;
      c.shadowBlur = 0;
    },
    { font: FAMILY.display, size: HEAD_SIZE, color: PALETTE.gold, align: 'left' }
  );
  drawHeaderSheen(ctx, T);
}

/** A soft light band that sweeps across the settled header (secondary polish, 38.0 to 38.9). */
function drawHeaderSheen(ctx, T) {
  if (T < T_SHEEN || T >= T_SHEEN + SHEEN_DUR) return;
  const k = inOutCubic(progress(T, T_SHEEN, T_SHEEN + SHEEN_DUR));
  const band = 320;
  const x = lerp(SAFE - band, SAFE + 1150, k);
  const g = linearGradient(ctx, x, 0, x + band, 0, [
    [0, withAlpha(HEAD_SHEEN, 0)],
    [0.5, withAlpha(HEAD_SHEEN, 0.65)],
    [1, withAlpha(HEAD_SHEEN, 0)],
  ]);
  drawTextLetters(ctx, HEADER_CHARS, SAFE, HEAD_BASE, () => {}, { font: FAMILY.display, size: HEAD_SIZE, color: g, align: 'left' });
}

/** One language card at (0, 0) of ctx. Used live for the source card and as a cached sprite. */
function drawCard(ctx, card, o) {
  const { alpha = 1, caret = null, visibleChars = undefined, fadeBottom = false } = o;
  const w = CARD_W;
  const h = CARD_H;
  ctx.save();
  ctx.globalAlpha *= alpha;
  setShadow(ctx, { color: 'rgba(0,0,0,0.5)', blur: 46, dx: 0, dy: 22 });
  fillRoundRect(ctx, 0, 0, w, h, 26, PALETTE.loam);
  clearShadow(ctx);
  windowChrome(ctx, {
    x: 0,
    y: 0,
    w,
    h,
    title: card.tab,
    radius: 26,
    bg: PALETTE.loam,
    barColor: darken(PALETTE.loam, 0.3),
    barH: BAR_H,
    titleFont: FAMILY.mono,
    titleSize: 26,
    titleColor: PALETTE.straw,
  });
  pill(ctx, card.badge, w - 22, BAR_H / 2, card.pillFill, PALETTE.bark);

  // Code, clipped to the rows of the card. Long lines run off the right edge and fade out.
  ctx.save();
  ctx.beginPath();
  ctx.rect(PAD_X, CODE_Y, w - PAD_X * 2, CODE_H);
  ctx.clip();
  drawCodeBlock(ctx, {
    lines: card.lines,
    lang: card.lang,
    x: PAD_X,
    y: CODE_Y,
    fontSize: FS,
    lineHeight: LH,
    font: FAMILY.mono,
    visibleChars,
    cursor: caret,
  });
  const fadeW = 150;
  const fr = ctx.createLinearGradient(w - PAD_X - fadeW, 0, w - PAD_X + 4, 0);
  fr.addColorStop(0, withAlpha(PALETTE.loam, 0));
  fr.addColorStop(1, withAlpha(PALETTE.loam, 1));
  ctx.fillStyle = fr;
  ctx.fillRect(w - PAD_X - fadeW, CODE_Y, fadeW + 8, CODE_H);
  if (fadeBottom) {
    const fb = ctx.createLinearGradient(0, CODE_Y + CODE_H - 50, 0, CODE_Y + CODE_H);
    fb.addColorStop(0, withAlpha(PALETTE.loam, 0));
    fb.addColorStop(1, withAlpha(PALETTE.loam, 1));
    ctx.fillStyle = fb;
    ctx.fillRect(PAD_X, CODE_Y + CODE_H - 50, w - PAD_X * 2, 50);
  }
  ctx.restore();
  ctx.restore();
}

/** Block caret at (line, col) inside a card. Drawn live, so it can blink. */
function drawBlockCaret(ctx, line, col, on) {
  if (!on) return;
  const { adv, ascent, descent } = measureMono(ctx, FS);
  ctx.save();
  ctx.fillStyle = PALETTE.gold;
  ctx.fillRect(PAD_X + col * adv, CODE_Y + line * LH + (LH - (ascent + descent)) / 2, adv, ascent + descent);
  ctx.restore();
}

/** The last non-empty row among the first `ROWS` rows, and how many of its characters are shown. */
function caretAt(lines, vis) {
  let line = 0;
  for (let i = 0; i < Math.min(ROWS, lines.length); i++) if (lines[i] && (vis === undefined || vis[i] > 0)) line = i;
  const len = vis === undefined ? lines[line].length : vis[line];
  return { line, col: len };
}

/** The NEW stamp in card space. It slams from 2.3x on the beat, then holds. */
function drawNewStamp(c, T, P, alpha) {
  const tau = T - T_STAMP;
  if (tau < 0) return;
  const s = spring(tau, { freq: 2.6, damping: 0.4 });
  const sc = 1 + (1 - s) * 1.3;
  const { x, y } = P.stamp;
  c.save();
  c.globalAlpha *= alpha;
  c.translate(x, y);
  c.scale(sc, sc);
  c.translate(-x, -y);
  badge(c, STAMP.text, x, y, {
    size: STAMP.size,
    bg: PALETTE.leaf,
    border: PALETTE.leafDeep,
    color: PALETTE.bark,
    borderWidth: STAMP.border,
    radius: 14,
    padX: STAMP.padX,
    padY: STAMP.padY,
    rotation: STAMP.rot,
    letterSpacing: STAMP.letterSpacing,
  });
  c.restore();
}

/** Sparks off the stamp (card space), on the stamp beat. */
function drawStampSparks(c, T, P, alpha) {
  const b = burst({ seed: 9, x: P.stamp.x, y: P.stamp.y, count: 18, speed: 620, kind: 'spark', size: 12, gravity: 500, life: 0.7 });
  drawBurst(c, b, T - T_STAMP, { colors: [PALETTE.gold, PALETTE.amber, PALETTE.cream], alpha });
}

/** The program card before the split (36.0 to 37.5), and the four cards after it. */
function drawCards(ctx, T, P, cardsAlpha, B) {
  const { source, cards } = P;
  // The source card: it lands on the header's beat at full opacity (a hard cut), then its lines print.
  // Drawn live (it changes).
  if (T >= T_CARD && T < T_SPLIT) {
    const tau = T - T_CARD;
    const s = 1.08 - 0.08 * spring(tau, { freq: 2.4, damping: 0.5 }); // 8 % punch that settles
    // Each line prints in about 3 frames, one line every 2 frames.
    const vis = source.lines.map((l, i) => Math.min(l.length, Math.max(0, Math.floor((T - (T_CARD + i * (2 / 60))) * 300))));
    const k = caretAt(source.lines, vis);
    placed(ctx, CENTRE.x, CENTRE.y, s, s, 0, (c) =>
      drawCard(c, source, {
        alpha: cardsAlpha,
        visibleChars: vis,
        caret: { line: k.line, col: k.col, shape: 'block', color: PALETTE.gold, on: blink(T) },
        fadeBottom: true,
      })
    );
    return;
  }
  if (T < T_SPLIT) return;

  // The four cards, drawn back to front: the one that launches first is on top of the stack.
  const order = ['asm', 'py', 'js', 'rust'];
  for (const key of order) {
    const card = cards[key];
    const slot = SLOT[key];
    const t0 = FLY[key];
    const tau = T - t0;
    let x = CENTRE.x;
    let y = CENTRE.y;
    let rot = 0;
    let float = 0;
    if (tau > 0) {
      const p = spring(tau, { freq: 2.0, damping: 0.5 });
      x = lerp(CENTRE.x, slot.x, p);
      y = lerp(CENTRE.y, slot.y, p);
      rot = Math.sin(Math.PI * clamp(tau / 0.5)) * (slot.x < W / 2 ? -0.07 : 0.07);
      // The idle bob starts from zero, so the card does not jump when it arrives.
      float = Math.sin(((T - t0) * 2 * Math.PI) / 3 + key.length) * 2.5 * clamp((tau - 0.5) / 0.4);
    }
    // Everything except the assembly card dims once the assembly card takes focus.
    const dim = key === 'asm' ? 1 : lerp(1, 0.45, progress(T, T_DIM, T_DIM + 0.15));
    const alpha = dim * cardsAlpha;
    if (alpha <= 0.001) continue;
    const glowK = key === 'asm' ? progress(T, T_STAMP, T_STAMP + 0.3) : 0;
    const pulse = 0.6 + 0.4 * (0.5 + 0.5 * Math.sin(((T - T_STAMP) * 2 * Math.PI) / 1.0));
    const glowA = alpha * glowK * pulse;
    const sprite = cardSprite(B, key, card);
    const caret = key === 'asm' && T >= T_STAMP ? caretAt(card.lines) : null;
    const isAsm = key === 'asm';
    placed(ctx, x, y + float, 1, 1, rot, (c) => {
      if (glowA > 0.001) {
        c.save();
        c.globalAlpha *= glowA;
        c.drawImage(glowSprite(B), -SHADOW_M, -SHADOW_M);
        c.restore();
      }
      c.save();
      c.globalAlpha *= alpha;
      c.drawImage(sprite, -SHADOW_M, -SHADOW_M);
      c.restore();
      if (caret) drawBlockCaret(c, caret.line, caret.col, blink(T));
      // The stamp and its sparks live in card space, so they ride with the card's bob.
      if (isAsm && T >= T_STAMP && T < T_CRT) {
        drawStampSparks(c, T, P, alpha);
        drawNewStamp(c, T, P, alpha);
      }
    });
  }
}

/** Stage 1 (36.0 to 40.0, and the cards under the opening CRT window). */
function drawStage1(ctx, T, P, cardsAlpha = 1) {
  const B = buffers();
  drawBackground(ctx, T, B);
  drawOven(ctx, T, B);
  if (cardsAlpha > 0.02) {
    // Steam sparks from the oven at 37.0, a chip burst on the split.
    if (T >= T_OVEN && T < T_CRT) {
      const steam = burst({ seed: 4, x: W / 2, y: CENTRE.y + CARD_H, count: 16, speed: 240, angle: -Math.PI / 2, spread: 1.1, gravity: -140, kind: 'spark', size: 12, life: 1.1 });
      drawBurst(ctx, steam, T - T_OVEN, { colors: [PALETTE.gold, PALETTE.amber, PALETTE.skin], alpha: 0.7 * cardsAlpha });
    }
    if (T >= T_SPLIT && T < T_CRT) {
      const chips = burst({ seed: 11, x: W / 2, y: CENTRE.y + CARD_H / 2, count: 22, speed: 820, angle: -Math.PI / 2, spread: Math.PI * 2, gravity: 1400, kind: 'chip', size: 15, spin: 9, life: 1.1 });
      drawBurst(ctx, chips, T - T_SPLIT, { colors: [PALETTE.gold, PALETTE.amber, PALETTE.skin], alpha: cardsAlpha });
    }
  }
  if (T < T_CRT) {
    ctx.save();
    ctx.globalAlpha *= cardsAlpha;
    drawHeader(ctx, T);
    ctx.restore();
  }
  if (cardsAlpha > 0.02) drawCards(ctx, T, P, cardsAlpha, B);
}

// ---- stage 2: the CRT ------------------------------------------------------------------------

/** Scroll position in display rows. Starts at weigh(), ramps up, then runs at a steady speed. */
function scrollPos(tau, from) {
  if (tau <= 0) return from;
  if (tau < SCROLL_RAMP) return from + (SCROLL_SPEED * tau * tau) / (2 * SCROLL_RAMP);
  return from + SCROLL_SPEED * (tau - SCROLL_RAMP / 2);
}

function drawCodeRows(c, rows, pos, x0, y0, clipTop, clipBottom, alpha) {
  const { adv, ascent, descent } = measureMono(c, FS);
  const baseOff = (CRT_LH - (ascent + descent)) / 2 + ascent;
  const first = Math.max(0, Math.floor(pos - (y0 - clipTop) / CRT_LH) - 1);
  const last = Math.min(rows.length - 1, Math.ceil(pos + (clipBottom - y0) / CRT_LH) + 1);
  c.save();
  c.textBaseline = 'alphabetic';
  c.textAlign = 'left';
  c.globalAlpha *= alpha;
  let curFont = '';
  for (let i = first; i <= last; i++) {
    const top = y0 + (i - pos) * CRT_LH;
    if (top + CRT_LH < clipTop || top > clipBottom) continue;
    let col = 0;
    for (const seg of rows[i].segs) {
      const f = seg.type === 'kw' ? FONT_BOLD : FONT_REG;
      if (f !== curFont) {
        c.font = f; // only switch when needed: font changes are the costly part
        curFont = f;
      }
      c.fillStyle = CRT_INK[seg.type] ?? PHOS;
      c.fillText(seg.text, x0 + col * adv, top + baseOff);
      col += seg.text.length;
    }
  }
  c.restore();
}

/** A solid CRT plate: near-black at 94 %, with an amber phosphor border. */
function plateFill(ctx, x, y, w, h, r) {
  fillRoundRect(ctx, x, y, w, h, r, withAlpha(PALETTE.crt, 0.94));
  strokeRoundRect(ctx, x, y, w, h, r, withAlpha(PHOS, 0.8), 2.5);
}

/** 0 before 43.0, rising to 1 by 43.2: how far the scrolling code has dimmed. */
function dimK(T) {
  return outCubic(progress(T, DIM_T, DIM_T + DIM_DUR));
}

/**
 * The stats, the CLI panel and the prompt, drawn on their own layer. The layer glows from its own
 * ink only (so the code's light does not reach the plates), then it is laid on top of the scene.
 */
function drawCrtOverlayLayer(ctx, T, P, B) {
  const o = B.overlay.getContext('2d');
  o.setTransform(1, 0, 0, 1, 0, 0);
  o.globalAlpha = 1;
  o.globalCompositeOperation = 'source-over';
  o.clearRect(0, 0, W, H);
  drawCrtOverlays(o, T, P);

  const q = B.quarter.getContext('2d');
  q.setTransform(1, 0, 0, 1, 0, 0);
  q.globalCompositeOperation = 'source-over';
  q.clearRect(0, 0, W / 4, H / 4);
  q.filter = 'blur(3px)';
  q.drawImage(B.overlay, 0, 0, W / 4, H / 4);
  q.filter = 'none';

  ctx.save();
  ctx.globalCompositeOperation = 'lighter';
  ctx.globalAlpha = 0.4;
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(B.quarter, 0, 0, W, H);
  ctx.restore();
  ctx.save();
  ctx.globalAlpha = 1;
  ctx.globalCompositeOperation = 'source-over';
  ctx.drawImage(B.overlay, 0, 0);
  ctx.restore();
}

/** The prompt band, the typed command, the CLI output and the four stats. Full screen only. */
function drawCrtOverlays(ctx, T, P) {
  // Stats: solid plates on one left edge, with equal gaps. The code behind them is dimmed.
  for (let k = 0; k < P.stats.length; k++) {
    const st = P.stats[k];
    const tau = T - st.t;
    if (tau < 0) continue;
    const s = spring(tau, { freq: 2.8, damping: 0.42 });
    const alpha = clamp(tau / (2 / 60));
    const sc = 1 + (1 - s) * 0.12;
    const base = STAT_BASE[k];

    // Measure with the final text, so the plate does not jitter while a number counts up.
    let total = 0;
    const parts = st.parts.map((p, i) => {
      const finalText = p.num !== undefined ? fmtInt(p.num) : p.text;
      const spec = p.big ? { font: FAMILY.display, size: STAT_SIZE } : { font: FAMILY.mono, size: 40 };
      const w = measureText(ctx, finalText, spec).width;
      const gap = i > 0 ? 28 : 0;
      const start = total + gap;
      total = start + w;
      return { ...p, startX: start, finalText };
    });
    const plateX = STAT_X;
    const plateW = 2 * STAT_PAD + total;
    const plateH = STAT_PLATE.h;
    const plateY = base + STAT_PLATE.top;
    const cx = plateX + plateW / 2;
    const cy = plateY + plateH / 2;
    const drop = (1 - s) * -STAT_DROP;

    ctx.save();
    ctx.globalAlpha *= alpha;
    ctx.translate(cx, cy + drop);
    ctx.scale(sc, sc);
    ctx.translate(-cx, -cy);
    plateFill(ctx, plateX, plateY, plateW, plateH, 22);
    for (const p of parts) {
      let text = p.finalText;
      if (p.num !== undefined) {
        const v = Math.round(p.num * outCubic(progress(T, st.t, st.t + 0.6)));
        text = fmtInt(v);
      }
      const x = plateX + STAT_PAD + p.startX;
      if (p.big) {
        drawText(ctx, text, x, base, { font: FAMILY.display, size: STAT_SIZE, color: '#FFD27A' });
      } else {
        drawText(ctx, text, x, base, { font: FAMILY.mono, size: 40, color: PHOS });
      }
    }
    ctx.restore();
  }

  // Output of the real CLI: springs onto a plate above the prompt band, all rows at once. Nothing is
  // typed out, so no row is ever seen half-written, and the plate is sized to the widest row.
  const rows = P.cli;
  if (T >= T_ENTER && rows.length > 0) {
    const dt = T - T_ENTER;
    const k = spring(dt, { freq: 2.6, damping: 0.5 });
    const m = measureMono(ctx, OUT_FS);
    const n = rows.length;
    const lh = Math.min(OUT_LH, Math.floor(OUT_SPAN / Math.max(1, n - 1)));
    const lines = rows.map((r) => ' '.repeat(r.col) + r.text);
    const cols = Math.max(...lines.map((l) => l.length), 1);
    const baseOff = (lh - (m.ascent + m.descent)) / 2 + m.ascent;
    const top = OUT_BOTTOM - lh * (n - 1) - baseOff; // drawTerminal's y: the last row sits on OUT_BOTTOM
    const baseline = (i) => top + i * lh + baseOff;
    const plateY0 = baseline(0) - m.ascent - 18;
    const plateY1 = baseline(n - 1) + m.descent + 18;
    const plateW = 2 * STAT_PAD + cols * m.adv;
    ctx.save();
    ctx.globalAlpha *= clamp(dt * 12); // fades in over about 5 frames
    ctx.translate(0, -(1 - k) * 26); // enters from above, so it never slides under the prompt band
    plateFill(ctx, STAT_X, plateY0, plateW, plateY1 - plateY0, 22);
    drawTerminal(ctx, {
      lines,
      x: OUT_X,
      y: top,
      fontSize: OUT_FS,
      lineHeight: lh,
      font: FAMILY.mono,
      color: PHOS_SOFT,
    });
    // The potato has its own cell (its ink is about 2 cells wide), so it is drawn here, not by
    // drawTerminal, and the words after it start at CLI_TEXT_COL.
    ctx.save();
    ctx.font = font(EMOJI_FAMILY, OUT_FS);
    ctx.textAlign = 'left';
    ctx.textBaseline = 'alphabetic';
    ctx.fillStyle = '#FFFFFF';
    rows.forEach((r, i) => {
      if (r.emoji) ctx.fillText(r.emoji, OUT_X, baseline(i));
    });
    ctx.restore();
    ctx.restore();
  }

  // Prompt band: rises from the bottom edge on 41.5 with a spring, then the command is typed.
  if (T >= T_PROMPT) {
    const k = spring(T - T_PROMPT, { freq: 2.2, damping: 0.5 });
    const y = lerp(H + 4, BAND_Y, k);
    ctx.save();
    ctx.fillStyle = PALETTE.crt;
    ctx.fillRect(0, y, W, H - y);
    ctx.fillStyle = withAlpha(PHOS, 0.5);
    ctx.fillRect(0, y, W, 2);
    ctx.restore();
    drawTerminal(ctx, {
      lines: [CMD],
      x: SAFE,
      y: y + 22,
      fontSize: 34,
      lineHeight: 46,
      font: FAMILY.mono,
      color: '#FFE08A',
      prompt: '$ ',
      promptColor: PHOS,
      visibleChars: 2 + typedChars(T, T_PROMPT, CMD_CPS),
      caret: { on: blink(T), color: PHOS },
    });
  }
}

/**
 * Phosphor glow: the frame so far, copied at quarter resolution, blurred, and added back on top
 * (bilinear upscale). It gives a soft halo around the bright ink rather than a blocky one.
 */
function bloom(ctx, B, e, haze = 0) {
  const q = B.quarter.getContext('2d');
  q.setTransform(1, 0, 0, 1, 0, 0);
  q.clearRect(0, 0, W / 4, H / 4);
  q.imageSmoothingEnabled = true;
  q.imageSmoothingQuality = 'high';
  q.filter = 'blur(3px)'; // a wide blur keeps the 4 px upscale steps too soft to see
  q.drawImage(ctx.canvas, 0, 0, W / 4, H / 4);
  q.filter = 'none';
  ctx.save();
  ctx.globalCompositeOperation = 'lighter';
  ctx.imageSmoothingEnabled = false; // nearest is about half the cost of a smoothed full-frame upscale
  ctx.globalAlpha = 0.35 * e;
  ctx.drawImage(B.quarter, 0, 0, W, H);
  ctx.restore();
  // Soft-focus haze: the same blurred copy laid over the frame, so the dimmed code reads as out of
  // focus rather than as flat grey text. B.quarter still holds the blurred frame from above.
  if (haze > 0.002) {
    ctx.save();
    ctx.imageSmoothingEnabled = true;
    ctx.globalAlpha = haze;
    ctx.drawImage(B.quarter, 0, 0, W, H);
    ctx.restore();
  }
}

/**
 * The CRT window: R (x, y, w, h, r) is the card (e = 0) growing to the full screen (e = 1).
 * Inside: the asm rows scroll, the stats and prompt sit on top (full screen only), then the
 * phosphor bloom, scanlines, a rolling bar, the top fade and the title bar.
 */
function drawCrtWindow(ctx, T, P, R, e, full) {
  const B = buffers();
  const flick = 0.97 + 0.03 * valueNoise1(T * 37, 5);
  const x0 = lerp(R.x + PAD_X, SAFE, e);
  const y0 = lerp(R.y + BAR_H + 16, CRT_TOP, e);
  const dk = dimK(T); // 0 before the stats, 1 once the code is dimmed

  ctx.save();
  clipRoundRect(ctx, R.x, R.y, R.w, R.h, R.r);
  ctx.fillStyle = PALETTE.crt;
  ctx.fillRect(R.x, R.y, R.w, R.h);
  // The scrolling code: full strength until the stats come in, then 40 % and a soft-focus haze.
  drawCodeRows(ctx, P.crt.rows, scrollPos(T - T_CRT, P.scrollFrom), x0, y0, R.y + BAR_H, R.y + R.h, flick * lerp(1, DIM_LEVEL, dk));
  bloom(ctx, B, e, HAZE * dk);

  // Scanlines (one path), the rolling bar (fades in while the window opens).
  ctx.save();
  ctx.globalAlpha = 0.2 * e;
  ctx.fillStyle = '#000000';
  ctx.beginPath();
  for (let y = Math.floor(R.y); y < R.y + R.h; y += 3) ctx.rect(R.x, y, R.w, 1);
  ctx.fill();
  ctx.restore();
  const rollH = 170;
  const rollY = R.y + (((T - T_CRT) * 220) % (R.h + rollH)) - rollH;
  ctx.save();
  ctx.globalAlpha = e;
  ctx.fillStyle = linearGradient(ctx, 0, rollY, 0, rollY + rollH, [
    [0, withAlpha(PHOS, 0)],
    [0.5, withAlpha(PHOS, 0.09)],
    [1, withAlpha(PHOS, 0)],
  ]);
  ctx.fillRect(R.x, rollY, R.w, rollH);
  ctx.restore();

  // Top fade so the scroll tucks under the title bar.
  ctx.save();
  ctx.fillStyle = linearGradient(ctx, 0, R.y + BAR_H, 0, R.y + BAR_H + 90, [
    [0, PALETTE.crt],
    [1, withAlpha(PALETTE.crt, 0)],
  ]);
  ctx.fillRect(R.x, R.y + BAR_H, R.w, 90);
  ctx.restore();

  // Title bar of the window (the card's chrome, now the terminal's).
  ctx.save();
  ctx.fillStyle = mix(PALETTE.crt, PALETTE.loam, 0.45);
  ctx.fillRect(R.x, R.y, R.w, BAR_H);
  ctx.globalAlpha = e;
  [PALETTE.blush, PALETTE.gold, PALETTE.leaf].forEach((col, i) => {
    ctx.fillStyle = col;
    ctx.beginPath();
    ctx.arc(R.x + 30 + i * 26, R.y + BAR_H / 2, 9, 0, Math.PI * 2);
    ctx.fill();
  });
  ctx.restore();
  drawText(ctx, 'bake.s', R.x + 130, R.y + BAR_H / 2 + 9, { font: FAMILY.mono, size: 26, color: PHOS, alpha: clamp(e * 1.5) });

  // The stats, the CLI panel and the prompt go last: opaque plates over the glow and the lines.
  if (full) drawCrtOverlayLayer(ctx, T, P, B);

  ctx.restore();
}

/** Stage 2: opening (40.0 to 40.45), the full CRT (to 47.0), and the power-off (47.0 to 47.86). */
function drawStage2(ctx, T, P) {
  const e = outCubic(progress(T, T_CRT, T_OPEN));
  const from = { x: SLOT.asm.x, y: SLOT.asm.y, w: CARD_W, h: CARD_H, r: 26 };
  const full = { x: 0, y: 0, w: W, h: H, r: 0 };

  if (T < T_OPEN) {
    // The cards fade under the opening window.
    drawStage1(ctx, T, P, 1 - e);
    drawCrtWindow(ctx, T, P, lerpRect(from, full, e), e, false);
    return;
  }

  if (T < T_OFF) {
    drawCrtWindow(ctx, T, P, full, 1, true);
    return;
  }

  // Power-off: the picture collapses to a bright slit, the slit holds, shrinks to a dot, and fades.
  if (T >= T_OFF_DOT) {
    if (T < T_OFF_END) {
      const a = 1 - progress(T, T_OFF_DOT, T_OFF_END);
      ctx.save();
      ctx.globalAlpha = a;
      setShadow(ctx, { color: withAlpha(PHOS, 0.9), blur: 24, dx: 0, dy: 0 });
      ctx.fillStyle = PALETTE.cream;
      ctx.beginPath();
      ctx.arc(W / 2, H / 2, 4, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }
    return;
  }
  // The collapse: the whole picture is squeezed vertically about the centre line into a 16 px line.
  // A squeeze keeps every row whole (a clip would cut the CLI rows at the edges), and it starts at
  // scale 1, so there is no jump at 47.0.
  if (T < T_OFF_LINE) {
    const k = lerp(1, 16 / H, inQuad(progress(T, T_OFF, T_OFF_LINE)));
    ctx.save();
    ctx.translate(0, H / 2);
    ctx.scale(1, k);
    ctx.translate(0, -H / 2);
    drawCrtWindow(ctx, T, P, full, 1, true);
    ctx.restore();
    return;
  }
  // The bright slit that remains: only the phosphor line is drawn (no content, so no clipped
  // fragments show in the slit). It holds, then shrinks to a dot.
  const SLIT = 16;
  let x = 0;
  let w = W;
  if (T >= T_OFF_SHRINK) {
    w = lerp(W, 8, inOutCubic(progress(T, T_OFF_SHRINK, T_OFF_DOT)));
    x = (W - w) / 2;
  }
  ctx.save();
  ctx.fillStyle = linearGradient(ctx, 0, H / 2 - 60, 0, H / 2 + 60, [
    [0, withAlpha(PHOS, 0)],
    [0.5, withAlpha(PHOS, 0.22)],
    [1, withAlpha(PHOS, 0)],
  ]);
  ctx.fillRect(x, H / 2 - 60, w, 120); // soft outer glow
  ctx.fillStyle = withAlpha(PHOS, 0.4); // phosphor halo
  ctx.fillRect(x, H / 2 - SLIT / 2, w, SLIT);
  ctx.fillStyle = withAlpha(PALETTE.cream, 0.95); // white-hot core
  ctx.fillRect(x, H / 2 - 3, w, 6);
  ctx.restore();
}

// ---- cues ------------------------------------------------------------------------------------

const q = (t) => Math.round(t * 60) / 60; // every cue on the frame grid

function buildCues() {
  const list = [
    { t: T_HEAD, sfx: 'impact', gain: 0.8 }, // header slams in
    { t: T_CARD, sfx: 'pop', gain: 0.5 }, // program card lands
    { t: T_OVEN, sfx: 'whoosh', gain: 0.35, pan: 0 }, // oven glow pulse
    { t: T_SPLIT, sfx: 'impact', gain: 0.6 }, // the card splits
    { t: FLY.rust, sfx: 'whoosh', gain: 0.55, pan: -0.25 },
    { t: FLY.js, sfx: 'whoosh', gain: 0.5, pan: 0.25 },
    { t: FLY.py, sfx: 'whoosh', gain: 0.5, pan: -0.25 },
    { t: FLY.asm, sfx: 'whoosh', gain: 0.55, pan: 0.25 },
    { t: T_STAMP, sfx: 'impact', gain: 0.7 }, // NEW stamp
    { t: T_CRT, sfx: 'glitch', gain: 0.9 }, // the glitch into the CRT
    { t: T_PROMPT, sfx: 'pop', gain: 0.5 }, // the prompt band rises
    { t: T_ENTER, sfx: 'click', gain: 0.55 }, // Enter
    { t: T_ENTER, sfx: 'pop', gain: 0.35 },
  ];
  // One key click per typed character (spaces are silent), panned slightly left and right.
  let n = 0;
  for (let i = 0; i < CMD.length; i++) {
    if (CMD[i] === ' ') continue;
    list.push({ t: q(T_PROMPT + (i + 1) / CMD_CPS), sfx: 'click', gain: 0.2, pan: n % 2 ? 0.18 : -0.18 });
    n++;
  }
  STAT_T.forEach((t, k) => list.push({ t, sfx: 'impact', gain: 0.55, pan: k % 2 ? 0.2 : -0.2 }));
  list.push({ t: T_OFF, sfx: 'tvoff', gain: 0.8 });
  return list.map((c) => ({ ...c, t: q(c.t) })).sort((a, b) => a.t - b.t);
}

// ---- the scene -------------------------------------------------------------------------------

export default {
  id: 's5-bake',
  start: START,
  end: END,
  cues: buildCues(),
  // t: seconds since START. Nothing outside 0..DUR (scene 4 and scene 6 own the pads).
  draw(ctx, t, info) {
    if (t < 0 || t > DUR) return;
    const P = prep(info.data);
    const T = info.T;
    const f = info.frame;

    if (T < T_CRT) {
      drawStage1(ctx, T, P, 1);
    } else {
      drawStage2(ctx, T, P);
    }

    // Impacts: shake (decaying, deterministic), flash, and the glitch.
    if (T >= T_HEAD && T < T_HEAD + 0.12) info.fx.shake(8 * (1 - (T - T_HEAD) / 0.12), 2);
    if (T >= T_STAMP && T < T_STAMP + 0.1) info.fx.shake(6 * (1 - (T - T_STAMP) / 0.1), 5);
    for (const t0 of STAT_T) if (T >= t0 && T < t0 + 0.1) info.fx.shake(5 * (1 - (T - t0) / 0.1), 4);
    if (T >= T_CRT && T < T_CRT + 0.15) info.fx.shake(12 * (1 - (T - T_CRT) / 0.15), 3);
    if (T >= T_CRT && T < T_CRT + 2 / 60) info.fx.flash(0.6);

    // The glitch: 8 frames, the strength falls off. Called last, it displaces the whole layer.
    const g = f - Math.round(T_CRT * 60);
    if (g >= 0 && g < 8) {
      glitch(ctx, { seed: 7 + g * 5, amount: 1 - g * 0.09, bands: 14, maxShift: 84, rgb: 10 });
    }
  },
};
