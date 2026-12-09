// Scene 8 terminal helpers (for s8-outro.js): humanised typing schedules, the pill-shaped
// terminal, typed lines on the monospace grid and the caret.
//
//   typeTimes(text, start, cps, seed)   reveal time of every character (deterministic jitter)
//   visibleAt(sched, t)                 characters typed by time t
//   charColors(segments)                one colour per character from [text, colour] pairs
//   drawPill(ctx, x, y, w, h, alpha)    the pill-shaped terminal body
//   drawLine(ctx, text, colors, n, x, y) the first n characters, coloured, on the mono grid
//   drawCaret(ctx, x, y)                block caret at a character cell

import { PALETTE, withAlpha, darken, lighten } from '../engine/color.js';
import { FAMILY, font } from '../engine/fonts.js';
import { hash01 } from '../engine/timeline.js';
import { fillRoundRect, strokeRoundRect, setShadow, clearShadow } from '../engine/draw.js';

/** JetBrains Mono: the advance is 0.6 em. */
export const TERM_SIZE = 34;
export const TERM_ADV = 0.6 * TERM_SIZE;

/**
 * Reveal time of each character, starting at `start` (seconds on the caller's clock). A character
 * takes 1/cps seconds, scaled by a deterministic jitter of +-20 percent, plus a short pause after
 * each space. Returns { times, end } where end is the time the last character appears.
 */
export function typeTimes(text, start, cps = 27, seed = 1) {
  const times = [];
  let t = start;
  for (let i = 0; i < text.length; i++) {
    times.push(t);
    const jitter = 0.8 + 0.4 * hash01(i, seed * 977 + 3);
    t += (1 / cps) * jitter + (text[i] === ' ' ? 0.035 : 0);
  }
  return { times, end: t };
}

/** Number of characters whose reveal time has passed by t. */
export function visibleAt(sched, t) {
  let n = 0;
  const T = sched.times;
  while (n < T.length && T[n] <= t) n++;
  return n;
}

/** One colour per character, from [text, colour] segments. */
export function charColors(segments) {
  const out = [];
  for (const [text, color] of segments) for (let i = 0; i < text.length; i++) out.push(color);
  return out;
}

/** The pill-shaped terminal: a loam gradient, an ember rim and a soft drop shadow. */
export function drawPill(ctx, x, y, w, h, alpha = 1) {
  if (alpha <= 0.002) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  setShadow(ctx, { color: 'rgba(0,0,0,0.55)', blur: 44, dy: 20 });
  const g = ctx.createLinearGradient(0, y, 0, y + h);
  g.addColorStop(0, lighten(PALETTE.loam, 0.07));
  g.addColorStop(1, darken(PALETTE.loam, 0.18));
  fillRoundRect(ctx, x, y, w, h, h / 2, g);
  clearShadow(ctx);
  // A thin light line just inside the top edge: the glass gleam.
  strokeRoundRect(ctx, x + 14, y + 7, w - 28, h - 14, (h - 14) / 2, withAlpha(PALETTE.cream, 0.05), 2);
  strokeRoundRect(ctx, x + 1.5, y + 1.5, w - 3, h - 3, (h - 3) / 2, withAlpha(PALETTE.ember, 0.7), 3);
  ctx.restore();
}

/**
 * The first n characters of `text`, drawn on the monospace grid starting at (x, y) (baseline).
 * colors[i] is the colour of character i. Runs of one colour are drawn in one call.
 */
export function drawLine(ctx, text, colors, n, x, y, alpha = 1) {
  if (n <= 0) return;
  ctx.save();
  ctx.font = font(FAMILY.mono, TERM_SIZE);
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  ctx.letterSpacing = '0px';
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  let i = 0;
  while (i < n) {
    const c = colors[i];
    let j = i + 1;
    while (j < n && colors[j] === c) j++;
    ctx.fillStyle = c;
    ctx.fillText(text.slice(i, j), x + i * TERM_ADV, y);
    i = j;
  }
  ctx.restore();
}

/** A block caret covering one character cell, with its baseline at y. */
export function drawCaret(ctx, x, y, color = PALETTE.gold, alpha = 1) {
  if (alpha <= 0.002) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.fillStyle = color;
  ctx.fillRect(x, y - TERM_SIZE * 0.74, TERM_ADV, TERM_SIZE * 0.98);
  ctx.restore();
}
