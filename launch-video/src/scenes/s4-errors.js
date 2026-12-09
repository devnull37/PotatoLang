// Scene: s4-errors (28.0-36.0). "Errors that actually help."
//
// Beats (global seconds, all on the 120 BPM grid):
//   28.0  header letters spring in, the editor slides up (whoosh)
//   28.5  the terminal slides up with an idle prompt
//   28.6  a pointer glides to Run; 29.0 click, the button squeezes
//   29.2  "$ potato run farm.ptl" is typed (the real command)
//   30.0  error stab: flash and shake, the REAL CLI error prints, the carets draw
//         left to right under the typo, a coral squiggle, Spud rises at the panel edge
//   30.5  the hint pops in on a gold plate; Spud: "Ooh, a typo!"
//   31.0  Spud points at the hint
//   33.0  the letters t and s swap places on two little arcs (lands at 33.5)
//   33.5  green check pops (ding), sparks, Spud hops over and cheers; "help." bounces
//   34.0  the REAL fixed output appears, Spud: "Ta-da!"; a prompt returns at 34.5
//   35.5  soil wipe to scene 5 (covers the frame at 36.0)
//
// Every code line, error line and output line comes from data.snippets.error.
// The layout follows the number of lines in the data, so other values still fit.
// Cost: the static layers (glow, dot grid, window shadows, the settled header) are painted
// once into offscreen canvases. Text is drawn in runs of equal colour, not per character.

import { createCanvas, Path2D } from '@napi-rs/canvas';
import { PALETTE, SYNTAX, withAlpha, darken } from '../engine/color.js';
import { FAMILY, font } from '../engine/fonts.js';
import {
  fillBackground,
  fillRoundRect,
  strokeRoundRect,
  roundRectPath,
  drawText,
  drawTextLetters,
  drawEmoji,
  softShadow,
  clearShadow,
  windowChrome,
  groundShadow,
} from '../engine/draw.js';
import { measureMono } from '../engine/code.js';
import { highlightLines } from '../engine/highlight.js';
import { spring, eased, outCubic, inCubic, inOutCubic } from '../engine/ease.js';
import { drawSpud } from '../engine/spud.js';
import { burst, drawBurst } from '../engine/particles.js';
import { withGlow } from '../engine/fx.js';
import { W, H, BEAT, clamp, progress, hash01, blink } from '../engine/timeline.js';

const START = 28;
const END = 36;
const DUR = END - START;

// Global beats used by the draw code.
const T_EDITOR = 28.0;
const T_TERM = 28.5;
const T_RUN = 29.0;
const T_TYPE = 29.2;
const T_ERR = 30.0;
const T_HINT = 30.5;
const T_POINT = 31.0;
const T_SWAP = 33.0;
const T_CHECK = 33.5;
const T_FIXED = 34.0;
const T_WIPE = 35.5;

/**
 * The click envelope of the Run press (0..1): down in 2 frames at 29.0, back up by 29.2.
 * The button and the pointer both read it, so they press together.
 */
function pressEnvelope(T) {
  if (T < T_RUN || T > T_RUN + 0.22) return 0;
  const down = clamp((T - T_RUN) / (2 / 60));
  const up = 1 - clamp((T - T_RUN - 2 / 60) / 0.16);
  return Math.min(down, up);
}

const LAY = {
  hdr: { x: 96, base: 214, size: 132 },
  ed: { x: 300, y: 276, w: 1524, bar: 56, padX: 60, padY: 26, size: 52, lh: 78 },
  term: { gap: 30, bar: 52, padX: 40, padY: 22, size: 34, lh: 48, chrome: 28 },
  run: { w: 168, h: 44, right: 26 },
  // Spud stands clear of the terminal edge (x 300) and hops left to cheerX (body edge stays inside the margin).
  spud: { size: 240, x: 196, y: 975, cheerX: 148 },
};

const EMOJI_RE = /\p{Extended_Pictographic}/u;
const trimEnd = (s) => String(s ?? '').replace(/\s+$/, '');
const lerp2 = (a, b, k) => a + (b - a) * k;

// ---- offscreen sprites (painted once per process) --------------------------------------

const SPRITES = new Map();

/** A cached offscreen canvas. paint(g) draws it the first time only. */
function sprite(key, w, h, paint) {
  let c = SPRITES.get(key);
  if (!c) {
    c = createCanvas(w, h);
    paint(c.getContext('2d'));
    SPRITES.set(key, c);
  }
  return c;
}

/** A window body with its drop shadow, blitted from a cached sprite (a big blur is slow per frame). */
function windowBody(ctx, box, { blur, dy, color, fill, r }) {
  const m = Math.ceil(blur * 1.6);
  const key = `win|${box.w}|${box.h}|${blur}|${dy}|${color}|${fill}|${r}`;
  const c = sprite(key, box.w + 2 * m, box.h + 2 * m + dy, (g) => {
    g.translate(m, m);
    softShadow(g, { color, blur, dx: 0, dy });
    fillRoundRect(g, 0, 0, box.w, box.h, r, fill);
    clearShadow(g);
  });
  ctx.drawImage(c, box.x - m, box.y - m);
}

// ---- data model (parsed once per data object) ----------------------------------------

/** Adjacent-letter swap between two strings, as [i, i + 1], or null. */
function swapOf(a, b) {
  if (a === b || a.length !== b.length) return null;
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  if (i + 1 >= a.length) return null;
  if (a[i] === b[i + 1] && a[i + 1] === b[i] && a.slice(i + 2) === b.slice(i + 2)) return [i, i + 1];
  return null;
}

/** The span [i, j) that differs between two strings of equal length. */
function diffSpan(a, b) {
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  let j = a.length;
  while (j > i && a[j - 1] === b[j - 1]) j--;
  return { i, j };
}

/** Cells {ch, col, color, font, emoji, kind, k} from [text, colour, font?, kind?] segments. */
function cellsFromSegments(segs) {
  const out = [];
  let col = 0;
  for (const [text, color, fam = FAMILY.mono, kind = 'text'] of segs) {
    for (const ch of Array.from(text)) {
      const emoji = EMOJI_RE.test(ch);
      out.push({ ch, col, color, font: fam, emoji, kind, k: 0 });
      col += emoji ? 2 : 1; // the CLI prints the potato in two terminal cells
    }
  }
  return out;
}

/** Split text into [text, colour] runs, colouring each quoted 'name' with quoteColor. */
function quotedSegments(text, base, quoteColor) {
  const segs = [];
  const re = /'[^']*'/g;
  let last = 0;
  let m;
  while ((m = re.exec(text))) {
    if (m.index > last) segs.push([text.slice(last, m.index), base]);
    segs.push([m[0], quoteColor]);
    last = m.index + m[0].length;
  }
  if (last < text.length) segs.push([text.slice(last), base]);
  return segs;
}

/** Cells for code lines (one cell per character, syntax coloured). */
function codeCellsOf(lines) {
  return highlightLines('potato', lines).map((toks) => {
    const cells = [];
    let col = 0;
    for (const tok of toks) {
      for (const ch of Array.from(tok.text)) {
        cells.push({ ch, col: col++, color: tok.color, font: FAMILY.mono, emoji: false, kind: 'code', k: 0 });
      }
    }
    return cells;
  });
}

/** One CLI line -> cells. Row 0 is the header. The source echo keeps the source columns. */
function errorRowCells(raw, r, srcStart, typo, caretIdx) {
  if (r === 0) {
    const k = raw.indexOf('Potato problem');
    if (k >= 0) {
      return cellsFromSegments([
        [raw.slice(0, k), PALETTE.straw],
        ['Potato problem', PALETTE.blush, FAMILY.monoBold],
        [raw.slice(k + 'Potato problem'.length), PALETTE.straw],
      ]);
    }
  }
  if (/^\s*\d+ \| /.test(raw)) {
    // Source echo: gutter in comment colour, the source with syntax colours, the typo in coral.
    const cells = [];
    let col = 0;
    for (const ch of Array.from(raw.slice(0, srcStart))) {
      cells.push({ ch, col: col++, color: SYNTAX.comment, font: FAMILY.mono, emoji: false, kind: 'gutter', k: 0 });
    }
    const toks = highlightLines('potato', [raw.slice(srcStart)])[0] ?? [];
    let k = 0;
    for (const tok of toks) {
      for (const ch of Array.from(tok.text)) {
        const inTypo = typo && k >= typo.start && k < typo.start + typo.len;
        cells.push({
          ch,
          col: col++,
          color: inTypo ? PALETTE.blush : tok.color,
          font: inTypo ? FAMILY.monoBold : FAMILY.mono,
          emoji: false,
          kind: inTypo ? 'typo' : 'src',
          k: 0,
        });
        k++;
      }
    }
    return cells;
  }
  if (r === caretIdx) {
    // Gutter, then the carets (drawn one by one), then the message (typed out).
    const firstCaret = raw.indexOf('^');
    const caretEnd = raw.lastIndexOf('^') + 1;
    const segs = Array.from(raw).map((ch, i) => {
      if (i < firstCaret) return [ch, SYNTAX.comment, FAMILY.mono, 'gutter'];
      if (i < caretEnd) return [ch, PALETTE.blush, FAMILY.mono, 'caret'];
      return [ch, PALETTE.cream, FAMILY.mono, 'msg'];
    });
    let inQuote = false;
    for (const seg of segs) {
      if (seg[3] !== 'msg') continue;
      if (seg[0] === "'") {
        inQuote = !inQuote;
        seg[1] = PALETTE.amber;
      } else if (inQuote) seg[1] = PALETTE.amber;
    }
    const cells = cellsFromSegments(segs);
    let kc = 0;
    let km = 0;
    for (const c of cells) {
      if (c.kind === 'caret') c.k = kc++;
      if (c.kind === 'msg') c.k = km++;
    }
    return cells;
  }
  const hi = raw.indexOf('hint:');
  if (hi >= 0) {
    const segs = [
      [raw.slice(0, hi), SYNTAX.comment],
      ['hint:', PALETTE.gold, FAMILY.monoBold],
      ...quotedSegments(raw.slice(hi + 5), PALETTE.straw, PALETTE.leaf),
    ];
    return cellsFromSegments(segs);
  }
  return cellsFromSegments([[raw, PALETTE.cream]]);
}

function buildModel(data) {
  const e = data.snippets.error;
  const codeLines = trimEnd(e.code).split('\n');
  const fixedLines = trimEnd(e.fixed_code).split('\n');
  const errLines = trimEnd(e.stderr).split('\n');
  const fixedOut = trimEnd(e.fixed_output).split('\n');

  // The source echo (" 2 | ...") gives the failing line and the column where the source starts.
  const echoIdx = errLines.findIndex((l) => /^\s*\d+ \| /.test(l));
  const echo = echoIdx >= 0 ? errLines[echoIdx] : '';
  const srcStart = echoIdx >= 0 ? echo.indexOf('| ') + 2 : 0;
  const lineIdx = echoIdx >= 0 ? Math.max(0, parseInt(echo, 10) - 1) : 0;

  // The caret line marks the typo. Its columns are absolute in the CLI line, so remove the gutter.
  const caretIdx = errLines.findIndex((l) => l.includes('^'));
  const caretLine = caretIdx >= 0 ? errLines[caretIdx] : '';
  const cStart = caretLine.indexOf('^');
  const cLen = cStart >= 0 ? caretLine.match(/\^+/)[0].length : 0;
  const typo = cStart >= 0 ? { start: cStart - srcStart, len: cLen } : null;

  const buggy = codeLines[lineIdx] ?? '';
  const fixed = fixedLines[lineIdx] ?? buggy;
  const swap = swapOf(buggy, fixed);
  const span = swap ? null : diffSpan(buggy, fixed);

  // The command the terminal shows is the one the real run used (the file name comes from the data).
  const cmd = `potato run ${e.file || 'farm.ptl'}`;

  return {
    codeLines,
    lineIdx,
    typo,
    swap,
    span,
    cmd,
    cmdCells: cellsFromSegments([
      ['$', PALETTE.leaf],
      [' ', PALETTE.cream],
      [cmd, PALETTE.cream],
    ]),
    errRows: errLines.map((raw, r) => errorRowCells(raw, r, srcStart, typo, caretIdx)),
    hintIdx: errLines.findIndex((l) => l.includes('hint:')),
    fixedRows: fixedOut.map((raw) =>
      cellsFromSegments(
        raw
          .split(/(\d+)/)
          .filter((s) => s.length)
          .map((s) => [s, /^\d+$/.test(s) ? SYNTAX.num : PALETTE.cream]),
      ),
    ),
    codeCells: codeCellsOf(codeLines),
    fixedCodeCells: codeCellsOf(fixedLines),
    exitCode: e.exit_code,
  };
}

const MODELS = new WeakMap();
function modelFor(data) {
  let m = MODELS.get(data);
  if (!m) {
    m = buildModel(data);
    MODELS.set(data, m);
  }
  return m;
}

// Sparks at the check. Positions are set per frame.
const SPARKS = burst({ seed: 4, count: 26, speed: 640, gravity: 760, life: 0.9, kind: 'spark', size: 9, spin: 0 });

// ---- drawing helpers ------------------------------------------------------------------

/** Baseline offset inside a line box of height lh (same formula as engine/code.js). */
const baseOffset = (mm, lh) => (lh - (mm.ascent + mm.descent)) / 2 + mm.ascent;

const MONO = new Map();
/** Monospace metrics per font size (they never change, so measure once). */
function monoMetrics(ctx, size) {
  if (!MONO.has(size)) MONO.set(size, measureMono(ctx, size));
  return MONO.get(size);
}

/** Draw cells one by one. fx(cell, index) returns false to hide, or {a, dx, dy, s, color}. */
function drawCells(ctx, cells, o) {
  const { x0, base, adv, size, alpha = 1, fx = null } = o;
  ctx.save();
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  let fam = '';
  for (let i = 0; i < cells.length; i++) {
    const c = cells[i];
    if (c.ch === ' ') continue;
    let a = alpha;
    let ox = 0;
    let oy = 0;
    let s = 1;
    let color = c.color;
    if (fx) {
      const m = fx(c, i);
      if (m === false) continue;
      if (m) {
        a *= m.a ?? 1;
        ox = m.dx ?? 0;
        oy = m.dy ?? 0;
        s = m.s ?? 1;
        if (m.color) color = m.color;
      }
    }
    if (a <= 0.003) continue;
    const px = x0 + c.col * adv + ox;
    const py = base + oy;
    ctx.globalAlpha = a;
    if (c.emoji) {
      drawEmoji(ctx, c.ch, px + adv, py - size * 0.36, size * 1.05);
      continue;
    }
    if (c.font !== fam) {
      ctx.font = font(c.font, size);
      fam = c.font;
    }
    ctx.fillStyle = color;
    if (s !== 1) {
      ctx.save();
      ctx.translate(px + adv / 2, py - size * 0.35);
      ctx.scale(s, s);
      ctx.fillText(c.ch, -adv / 2, size * 0.35);
      ctx.restore();
    } else {
      ctx.fillText(c.ch, px, py);
    }
  }
  ctx.restore();
}

/**
 * Runs of cells with the same font and colour (a monospace advance keeps the columns exact).
 * Cached on the cells array, because the static rows are drawn every frame.
 */
function runsOf(cells) {
  if (cells.runs) return cells.runs;
  const runs = [];
  let cur = null;
  for (const c of cells) {
    if (c.emoji) {
      runs.push({ emoji: true, text: c.ch, col: c.col, font: c.font, color: c.color });
      cur = null;
      continue;
    }
    if (cur && cur.font === c.font && cur.color === c.color && cur.col + cur.text.length === c.col) {
      cur.text += c.ch;
    } else {
      cur = { emoji: false, text: c.ch, col: c.col, font: c.font, color: c.color };
      runs.push(cur);
    }
  }
  cells.runs = runs;
  return runs;
}

/** Draw static cells in runs (same look as drawCells with no per-cell effects, far fewer calls). */
function drawRuns(ctx, cells, o) {
  const { x0, base, adv, size, alpha = 1 } = o;
  if (alpha <= 0.003) return;
  ctx.save();
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  ctx.globalAlpha = alpha;
  let fam = '';
  for (const r of runsOf(cells)) {
    if (r.emoji) {
      drawEmoji(ctx, r.text, x0 + r.col * adv + adv, base - size * 0.36, size * 1.05);
      continue;
    }
    if (r.font !== fam) {
      ctx.font = font(r.font, size);
      fam = r.font;
    }
    ctx.fillStyle = r.color;
    ctx.fillText(r.text, x0 + r.col * adv, base);
  }
  ctx.restore();
}

/** A ring that expands and fades (used on the check pop). */
function ring(ctx, x, y, r, a, color, width) {
  if (a <= 0.003) return;
  ctx.save();
  ctx.globalAlpha = a;
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.beginPath();
  ctx.arc(x, y, r, 0, Math.PI * 2);
  ctx.stroke();
  ctx.restore();
}

/** Speech bubble with a tail. It scales about the tail point. */
function bubble(ctx, box, tail, lines, k, alpha) {
  if (k <= 0.01 || alpha <= 0.003) return;
  const { x, y, w, h } = box;
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.translate(tail.x, tail.y);
  ctx.scale(k, k);
  ctx.translate(-tail.x, -tail.y);
  softShadow(ctx, { color: 'rgba(0,0,0,0.5)', blur: 30, dy: 10 });
  ctx.beginPath();
  roundRectPath(ctx, x, y, w, h, 26);
  ctx.fillStyle = PALETTE.cream;
  ctx.fill();
  ctx.beginPath();
  ctx.moveTo(tail.x - 20, y + h - 8);
  ctx.lineTo(tail.x, tail.y);
  ctx.lineTo(tail.x + 20, y + h - 8);
  ctx.closePath();
  ctx.fill();
  clearShadow(ctx);
  lines.forEach((ln, i) => {
    drawText(ctx, ln, x + w / 2, y + 56 + i * 52, { font: FAMILY.display, size: 46, color: PALETTE.bark, align: 'center' });
  });
  ctx.restore();
}

/** Teardrop sweat drop, tip up. */
function drop(ctx, x, y, r, color, alpha) {
  if (alpha <= 0.003) return;
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.arc(x, y, r, 0, Math.PI, false);
  ctx.quadraticCurveTo(x - r, y - r * 1.2, x, y - r * 2.4);
  ctx.quadraticCurveTo(x + r, y - r * 1.2, x + r, y);
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}

/** The green check badge, popped in at scale k. */
function checkBadge(ctx, x, y, k) {
  if (k <= 0.01) return;
  ctx.save();
  ctx.translate(x, y);
  ctx.scale(k, k);
  withGlow(ctx, PALETTE.leaf, 42, (c) => {
    c.beginPath();
    c.arc(0, 0, 30, 0, Math.PI * 2);
    c.fillStyle = PALETTE.leaf;
    c.fill();
  });
  ctx.beginPath();
  ctx.arc(0, 0, 30, 0, Math.PI * 2);
  ctx.fillStyle = PALETTE.leaf;
  ctx.fill();
  ctx.strokeStyle = PALETTE.cream;
  ctx.lineWidth = 8;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.beginPath();
  ctx.moveTo(-12, 1);
  ctx.lineTo(-4, 9);
  ctx.lineTo(12, -8);
  ctx.stroke();
  ctx.restore();
}

/** The mouse pointer, tip at (x, y). */
function pointer(ctx, x, y, alpha, scale) {
  if (alpha <= 0.003) return;
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.translate(x, y);
  ctx.scale(scale, scale);
  softShadow(ctx, { color: 'rgba(0,0,0,0.5)', blur: 14, dy: 6 });
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.lineTo(0, 34);
  ctx.lineTo(9, 26);
  ctx.lineTo(16, 40);
  ctx.lineTo(22, 37);
  ctx.lineTo(15, 24);
  ctx.lineTo(27, 24);
  ctx.closePath();
  ctx.fillStyle = PALETTE.cream;
  ctx.fill();
  clearShadow(ctx);
  ctx.strokeStyle = PALETTE.night;
  ctx.lineWidth = 3;
  ctx.lineJoin = 'round';
  ctx.stroke();
  ctx.restore();
}

/** Spud's body outline in viewBox units (from docs/spud.svg), and "everything but the body". */
const SPUD_BODY_D = 'M9 37 C7 25 19 17 33 17.5 C47 18 56.5 26 55.5 37.5 C54.5 49 43.5 56 31 55.5 C18 55 10.5 47.5 9 37 Z';
const OUTSIDE_SPUD = new Path2D(`M-100 -100 H200 V200 H-100 Z ${SPUD_BODY_D}`);

/**
 * Spud's arm from a shoulder to a hand (both px): a soft, tapered cartoon limb with a round mitten
 * hand, a little thumb and (while pointing) a short finger. finger (0..1) is how far the finger is
 * out: 1 when pointing, 0 for an open cheer hand. The outline is only drawn outside Spud's body,
 * so the arm grows out of the body edge with no line across his tummy. `pose` places the body.
 */
function armTo(ctx, sx, sy, hx, hy, thick, handR, finger, pose) {
  const dx = hx - sx;
  const dy = hy - sy;
  const len = Math.hypot(dx, dy) || 1;
  const ux = dx / len;
  const uy = dy / len;
  // A soft bend: the control point sits to the "elbow" side of the straight line.
  const bend = Math.min(34, len * 0.24);
  const cx = (sx + hx) / 2 + (-dy / len) * bend;
  const cy = (sy + hy) / 2 + (dx / len) * bend;
  // Sample the curve and build the tapered limb outline (thick at the shoulder, slim at the wrist).
  const N = 24;
  const left = [];
  const right = [];
  const spine = [];
  for (let i = 0; i <= N; i++) {
    const t = i / N;
    const a = (1 - t) * (1 - t);
    const b = 2 * (1 - t) * t;
    const c = t * t;
    const x = a * sx + b * cx + c * hx;
    const y = a * sy + b * cy + c * hy;
    let tx = 2 * (1 - t) * (cx - sx) + 2 * t * (hx - cx);
    let ty = 2 * (1 - t) * (cy - sy) + 2 * t * (hy - cy);
    const tl = Math.hypot(tx, ty) || 1;
    tx /= tl;
    ty /= tl;
    const w = (thick * (1.45 - 0.6 * t)) / 2;
    left.push([x - ty * w, y + tx * w]);
    right.push([x + ty * w, y - tx * w]);
    spine.push([x, y, -ty, tx, w]);
  }
  const limb = new Path2D();
  limb.moveTo(left[0][0], left[0][1]);
  for (const [x, y] of left) limb.lineTo(x, y);
  for (let i = right.length - 1; i >= 0; i--) limb.lineTo(right[i][0], right[i][1]);
  limb.closePath();
  // The mitten sits just past the wrist; the thumb on the upper side, tucked back toward the arm.
  const hcx = hx + ux * handR * 0.35;
  const hcy = hy + uy * handR * 0.35;
  const side = uy <= 0 ? 1 : -1; // keep the thumb on the top side of the hand
  const px = -uy * side;
  const py = ux * side;
  const hand = new Path2D();
  hand.ellipse(hcx, hcy, handR * 1.08, handR * 0.95, Math.atan2(uy, ux), 0, Math.PI * 2);
  const thumb = new Path2D();
  thumb.arc(hcx - px * handR * 0.78 - ux * handR * 0.25, hcy - py * handR * 0.78 - uy * handR * 0.25, handR * 0.42, 0, Math.PI * 2);
  let fingerPath = null;
  if (finger > 0.02) {
    const fl = handR * (0.6 + 0.9 * finger);
    const fw = handR * 0.36;
    const bx = hcx + ux * handR * 0.55;
    const by = hcy + uy * handR * 0.55;
    const tx = bx + ux * fl;
    const ty = by + uy * fl;
    fingerPath = new Path2D();
    fingerPath.moveTo(bx - uy * fw, by + ux * fw);
    fingerPath.lineTo(tx - uy * fw, ty + ux * fw);
    fingerPath.arc(tx, ty, fw, Math.atan2(ux, -uy), Math.atan2(ux, -uy) + Math.PI, true);
    fingerPath.lineTo(bx + uy * fw, by - ux * fw);
    fingerPath.closePath();
  }
  const outline = Math.max(3, pose.s * 4); // the body's 2-unit outline, doubled: the fill covers half
  ctx.save();
  // 1. The outline, only outside the body.
  ctx.save();
  ctx.translate(pose.x, pose.y);
  ctx.scale(pose.sx * pose.s, pose.sy * pose.s);
  ctx.translate(-32, -56);
  ctx.clip(OUTSIDE_SPUD, 'evenodd');
  ctx.setTransform(pose.base);
  ctx.strokeStyle = PALETTE.spudStroke;
  ctx.fillStyle = PALETTE.spudStroke;
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';
  ctx.lineWidth = outline;
  for (const part of [limb, hand, thumb, fingerPath]) {
    if (!part) continue;
    ctx.stroke(part);
  }
  ctx.restore();
  // 2. The skin on top (it covers the inner half of the outline and the body edge under the arm).
  ctx.fillStyle = PALETTE.skin;
  ctx.fill(limb);
  if (fingerPath) ctx.fill(fingerPath);
  ctx.fill(thumb);
  ctx.fill(hand);
  // The seam between thumb and hand, so the thumb reads as a thumb.
  ctx.save();
  ctx.clip(hand);
  ctx.strokeStyle = PALETTE.spudStroke;
  ctx.lineWidth = outline * 0.5;
  ctx.stroke(thumb);
  ctx.restore();
  // 3. A soft highlight along the top of the limb and on the hand.
  ctx.strokeStyle = 'rgba(240, 203, 138, 0.55)';
  ctx.lineWidth = Math.max(2, thick * 0.16);
  ctx.beginPath();
  for (let i = 3; i <= 15; i++) {
    const [x, y, nx, ny, w] = spine[i];
    const ox = x - nx * w * 0.45 * side;
    const oy = y - ny * w * 0.45 * side;
    if (i === 3) ctx.moveTo(ox, oy);
    else ctx.lineTo(ox, oy);
  }
  ctx.stroke();
  ctx.fillStyle = 'rgba(240, 203, 138, 0.6)';
  ctx.beginPath();
  ctx.ellipse(hcx - px * handR * 0.3, hcy - py * handR * 0.3, handR * 0.32, handR * 0.2, Math.atan2(uy, ux), 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

// ---- layers ---------------------------------------------------------------------------

const BG_PAD = 40;

/** Soil, the warm glow, two soft blobs and the dot grid, painted once (a little larger than the frame for the drift). */
function bgSprite() {
  return sprite('bg', W + 2 * BG_PAD, H + 2 * BG_PAD, (g) => {
    g.translate(BG_PAD, BG_PAD);
    g.fillStyle = PALETTE.soil;
    g.fillRect(-BG_PAD, -BG_PAD, W + 2 * BG_PAD, H + 2 * BG_PAD);
    const glow = g.createRadialGradient(1400, 300, 0, 1400, 300, 1000);
    glow.addColorStop(0, withAlpha(PALETTE.gold, 0.1));
    glow.addColorStop(1, withAlpha(PALETTE.gold, 0));
    g.fillStyle = glow;
    g.fillRect(-BG_PAD, -BG_PAD, W + 2 * BG_PAD, H + 2 * BG_PAD);
    for (const [x, y, r] of [
      [380, 1010, 620],
      [1640, 90, 470],
    ]) {
      const b = g.createRadialGradient(x, y, 0, x, y, r);
      b.addColorStop(0, withAlpha(PALETTE.loam, 0.95));
      b.addColorStop(0.7, withAlpha(PALETTE.loam, 0.45));
      b.addColorStop(1, withAlpha(PALETTE.loam, 0));
      g.fillStyle = b;
      g.fillRect(-BG_PAD, -BG_PAD, W + 2 * BG_PAD, H + 2 * BG_PAD);
    }
    // Dot grid. (A canvas pattern fill is far slower here than a few hundred small rectangles.)
    g.fillStyle = withAlpha(PALETTE.bark, 0.7);
    for (let x = -56; x < W + 56; x += 56) {
      for (let y = -56; y < H + 56; y += 56) g.fillRect(x - 1.5, y - 1.5, 3, 3);
    }
  });
}

/** Background: the cached sprite (soil, glow, blobs, dots) with a slow drift, then the motes. */
function drawBackground(ctx, T) {
  // Whole-pixel offsets only: a fractional offset makes the full-frame blit several times slower.
  ctx.drawImage(bgSprite(), Math.round(-BG_PAD + Math.sin(T * 0.45) * 18), -BG_PAD);

  // Motes (parallax 0.6): slow gold dust floating up.
  for (let i = 0; i < 24; i++) {
    const speed = 10 + hash01(i, 17) * 22;
    const y = ((hash01(i, 13) * H - speed * T) % H + H) % H;
    const x = hash01(i, 11) * W + Math.sin(T * 0.8 + i) * 8;
    const r = 1.2 + hash01(i, 19) * 2.4;
    const a = (0.2 + hash01(i, 23) * 0.4) * (0.7 + 0.3 * Math.sin(T * 2.2 + i * 1.7));
    ctx.fillStyle = withAlpha(i % 3 === 0 ? PALETTE.amber : PALETTE.gold, clamp(a, 0, 0.8));
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    ctx.fill();
  }
}

// The header is "Errors that actually help." Letters 0..20 are static once they settle; "help." bounces.
const HDR_TEXT = 'Errors that actually help.';
const HDR_STATIC = 21;
const HDR_SETTLED_T = 29.8; // every static letter has settled by here
const HDR_BOX = { x0: 60, y0: 40, w: 1560, h: 240 };

/** Letter transform (entrance, bounce) and ember extrusion, evaluated at global time T. */
function headerLetterFn(T) {
  return (c, m) => {
    // The first letter starts one frame early, so the hard cut at 28.0 already shows the header.
    const local = T - (T_EDITOR - 1 / 60 + m.i * (2 / 60));
    if (local <= 0) return false;
    const s = Math.min(1, spring(local, { freq: 2.4, damping: 0.4 }));
    const k = 0.6 + 0.4 * spring(local, { freq: 2.4, damping: 0.4 });
    // "help." bounces when the typo is fixed.
    const bumpLocal = T - T_CHECK - (m.i - HDR_STATIC) * (2 / 60);
    const bump = m.i >= HDR_STATIC && bumpLocal > 0 ? 1 + 0.12 * Math.sin(Math.PI * Math.min(1, bumpLocal / 0.4)) : 1;
    c.globalAlpha = clamp(local / 0.09, 0, 1);
    c.translate(m.cx, m.cy + (1 - s) * 24);
    c.rotate((1 - s) * -0.14);
    c.scale(k * bump, k * bump);
    c.translate(-m.cx, -m.cy);
    // Ember extrusion, drawn under the gold letter.
    c.fillStyle = PALETTE.ember;
    for (let d = 1; d <= 4; d++) c.fillText(m.ch, d * 1.6, d * 2.0);
    c.fillStyle = PALETTE.gold;
    return undefined;
  };
}

/** The fully settled header (every letter at rest), painted once into a sprite. */
function headerSprite() {
  return sprite('header-static', HDR_BOX.w, HDR_BOX.h, (g) => {
    g.translate(-HDR_BOX.x0, -HDR_BOX.y0);
    const { x, base, size } = LAY.hdr;
    drawTextLetters(g, HDR_TEXT, x, base, headerLetterFn(60), { font: FAMILY.display, size, color: PALETTE.gold, align: 'left' });
  });
}

// A light sweep across the header on the success beat (on the 34.0 beat, 0.75 s long).
const SHEEN_T0 = 34.0;
const SHEEN_T1 = 34.75;
let HDR_LAYER = null;

/**
 * Live while the letters enter, while "help." bounces (33.5-34.1) and during the sheen;
 * the sprite otherwise. The sheen is painted into a small layer and only lands on the glyphs
 * (source-atop), so the background never gets a band.
 */
function drawHeader(ctx, T) {
  const { x, base, size } = LAY.hdr;
  const sheenK = progress(T, SHEEN_T0, SHEEN_T1);
  const opts = { font: FAMILY.display, size, color: PALETTE.gold, align: 'left' };
  if (sheenK > 0 && sheenK < 1) {
    if (!HDR_LAYER) HDR_LAYER = createCanvas(HDR_BOX.w, HDR_BOX.h);
    const g = HDR_LAYER.getContext('2d');
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.globalCompositeOperation = 'source-over';
    g.clearRect(0, 0, HDR_BOX.w, HDR_BOX.h);
    g.save();
    g.translate(-HDR_BOX.x0, -HDR_BOX.y0);
    drawTextLetters(g, HDR_TEXT, x, base, headerLetterFn(T), opts);
    g.restore();
    // The band leans to the right (skew), so it reads as a light sweep rather than a wipe.
    const sx = lerp2(-260, HDR_BOX.w + 260, outCubic(sheenK));
    g.globalCompositeOperation = 'source-atop';
    g.setTransform(1, 0, -0.3, 1, 0, 0);
    const band = g.createLinearGradient(sx - 150, 0, sx + 150, 0);
    band.addColorStop(0, withAlpha(PALETTE.cream, 0));
    band.addColorStop(0.5, withAlpha(PALETTE.cream, 0.75));
    band.addColorStop(1, withAlpha(PALETTE.cream, 0));
    g.fillStyle = band;
    g.fillRect(-400, -40, HDR_BOX.w + 800, HDR_BOX.h + 80);
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.globalCompositeOperation = 'source-over';
    ctx.drawImage(HDR_LAYER, HDR_BOX.x0, HDR_BOX.y0);
    return;
  }
  const bouncing = T >= T_CHECK && T < T_CHECK + 0.6;
  if (T >= HDR_SETTLED_T && !bouncing) {
    ctx.drawImage(headerSprite(), HDR_BOX.x0, HDR_BOX.y0);
    return;
  }
  drawTextLetters(ctx, HDR_TEXT, x, base, headerLetterFn(T), opts);
}

/** Layout: the editor and terminal heights follow the number of lines in the data. */
function geometry(ctx, m) {
  const ed = LAY.ed;
  const tm = LAY.term;
  const edMM = monoMetrics(ctx, ed.size);
  const termMM = monoMetrics(ctx, tm.size);
  const digits = String(Math.max(1, m.codeLines.length)).length;
  const gutter = (digits + 2) * edMM.adv;
  const edH = ed.bar + ed.padY * 2 + m.codeLines.length * ed.lh;
  const termY = ed.y + edH + tm.gap;
  const termRows = m.errRows.length + 1; // +1 for the prompt row
  const termH = tm.bar + tm.padY * 2 + termRows * tm.lh;
  const codeTop = ed.y + ed.bar + ed.padY;
  const hintRow = m.hintIdx >= 0 ? m.hintIdx + 1 : termRows - 1;
  const G = {
    adv: edMM.adv,
    tadv: termMM.adv,
    ed: { x: ed.x, y: ed.y, w: ed.w, h: edH },
    term: { x: ed.x, y: termY, w: ed.w, h: termH },
    codeX0: ed.x + ed.padX + gutter,
    codeLineTop: (i) => codeTop + i * ed.lh,
    codeBase: (i) => codeTop + i * ed.lh + baseOffset(edMM, ed.lh),
    termX0: ed.x + tm.padX,
    rowTop: (r) => termY + tm.bar + tm.padY + r * tm.lh,
    rowBase: (r) => termY + tm.bar + tm.padY + r * tm.lh + baseOffset(termMM, tm.lh),
    hintRow,
    runBox: {
      x: ed.x + ed.w - LAY.run.right - LAY.run.w,
      y: ed.y + (ed.bar - LAY.run.h) / 2,
      w: LAY.run.w,
      h: LAY.run.h,
    },
  };
  // The check badge sits just after the end of the failing line.
  const failLen = (m.codeLines[m.lineIdx] ?? '').length;
  G.check = { x: G.codeX0 + failLen * G.adv + 60, y: G.codeLineTop(m.lineIdx) + ed.lh / 2 };
  return G;
}

/** The editor window with the typed program, line numbers, the Run button and the swap. */
function drawEditor(ctx, T, m, G) {
  const enter = spring(T - T_EDITOR, { freq: 2.0, damping: 0.6 });
  const a = eased(T, T_EDITOR - 1 / 60, 0.14, outCubic);
  if (a <= 0.003) return;
  const { ed } = G;

  ctx.save();
  ctx.translate(0, (1 - enter) * 90);
  ctx.globalAlpha = a;

  windowBody(ctx, ed, { blur: 70, dy: 30, color: 'rgba(0,0,0,0.6)', fill: PALETTE.loam, r: 28 });
  windowChrome(ctx, {
    x: ed.x,
    y: ed.y,
    w: ed.w,
    h: ed.h,
    title: 'farm.ptl',
    radius: 28,
    bg: PALETTE.loam,
    barColor: darken(PALETTE.loam, 0.3),
    titleFont: FAMILY.mono,
    titleSize: 28,
    titleColor: PALETTE.straw,
  });

  const { adv } = G;
  const size = LAY.ed.size;
  const errLine = m.lineIdx;
  const errorOn = T >= T_ERR;
  const fixedOn = T >= T_SWAP;
  const swapP = inOutCubic(progress(T, T_SWAP, T_CHECK));
  const archH = 44;

  // Coral plate behind the failing line: on at the error, off at the swap.
  const plateA = eased(T, T_ERR, 0.1, outCubic) * (1 - eased(T, T_SWAP, 0.18, outCubic));
  if (plateA > 0.003) {
    ctx.save();
    ctx.globalAlpha = a * plateA * 0.16;
    ctx.fillStyle = PALETTE.blush;
    ctx.fillRect(ed.x + 20, G.codeLineTop(errLine), ed.w - 40, LAY.ed.lh);
    ctx.restore();
  }

  // Line numbers. The failing line turns coral.
  ctx.save();
  ctx.font = font(FAMILY.mono, size);
  m.codeLines.forEach((_, i) => {
    const label = String(i + 1);
    ctx.fillStyle = i === errLine && errorOn && !fixedOn ? PALETTE.blush : SYNTAX.comment;
    ctx.globalAlpha = a;
    ctx.fillText(label, G.codeX0 - adv * 1.5 - label.length * adv, G.codeBase(i));
  });
  ctx.restore();

  // Code lines. Each line slides in a little. The swap moves the two letters on arcs.
  m.codeLines.forEach((_, i) => {
    const lineIn = eased(T, T_EDITOR + 0.2 + i * 0.3, 0.2, outCubic);
    const base = G.codeBase(i) + (1 - lineIn) * 18;
    const swapping = i === errLine && fixedOn && T < T_CHECK;
    const done = fixedOn && T >= T_CHECK;
    const cells = done ? m.fixedCodeCells[i] : m.codeCells[i];

    if (swapping && m.swap) {
      const [p, q] = m.swap;
      drawCells(ctx, cells, {
        x0: G.codeX0,
        base,
        adv,
        size,
        alpha: lineIn,
        fx: (c) => {
          if (c.col === p) return { dx: (q - p) * adv * swapP, dy: -archH * Math.sin(Math.PI * swapP) };
          if (c.col === q) return { dx: (p - q) * adv * swapP, dy: archH * Math.sin(Math.PI * swapP) };
          return null;
        },
      });
      return;
    }
    if (swapping && m.span) {
      // Generic fallback (not used by the current data): the span fades out, then the new text fades in.
      const { i: si, j: sj } = m.span;
      const oldA = 1 - eased(T, T_SWAP, 0.12, outCubic);
      const newA = eased(T, T_SWAP + 0.12, 0.2, outCubic);
      drawCells(ctx, cells, {
        x0: G.codeX0,
        base,
        adv,
        size,
        alpha: lineIn,
        fx: (c, idx) => (idx >= si && idx < sj ? { a: oldA } : null),
      });
      drawCells(ctx, m.fixedCodeCells[i], {
        x0: G.codeX0,
        base,
        adv,
        size,
        alpha: lineIn * newA,
        fx: (c, idx) => (idx >= si && idx < sj ? null : false),
      });
      return;
    }
    drawRuns(ctx, cells, { x0: G.codeX0, base, adv, size, alpha: lineIn });
  });

  // Squiggle under the typo: draws left to right at the error, gone at the swap.
  if (m.typo && errorOn) {
    const reveal = eased(T, T_ERR, 0.25, outCubic);
    const fade = 1 - eased(T, T_SWAP, 0.12, outCubic);
    const xs = G.codeX0 + m.typo.start * adv;
    const xe = xs + m.typo.len * adv;
    const yb = G.codeBase(errLine) + 14;
    const end = xs + (xe - xs) * reveal;
    ctx.save();
    ctx.globalAlpha = a * fade;
    ctx.strokeStyle = PALETTE.blush;
    ctx.lineWidth = 4;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.beginPath();
    let k = 0;
    for (let x = xs; x <= end; x += 4, k++) {
      const y = yb + (k % 2 === 0 ? 0 : -6);
      if (k === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.stroke();
    ctx.restore();
  }

  // Run button in the window bar: pops in, squeezes on the click at 29.0 (ember while pressed).
  const rb = G.runBox;
  const squeeze = pressEnvelope(T);
  const btnIn = eased(T, T_EDITOR + 0.5, 0.3, outCubic);
  if (btnIn > 0.003) {
    ctx.save();
    ctx.globalAlpha = a * btnIn;
    ctx.translate(rb.x + rb.w / 2, rb.y + rb.h / 2);
    ctx.scale(1 - 0.12 * squeeze, 1 - 0.12 * squeeze);
    softShadow(ctx, { color: 'rgba(0,0,0,0.45)', blur: 18, dy: 6 });
    fillRoundRect(ctx, -rb.w / 2, -rb.h / 2, rb.w, rb.h, rb.h / 2, squeeze > 0.4 ? PALETTE.ember : PALETTE.gold);
    clearShadow(ctx);
    ctx.fillStyle = PALETTE.bark;
    ctx.beginPath();
    ctx.moveTo(-rb.w / 2 + 30, -9);
    ctx.lineTo(-rb.w / 2 + 30, 9);
    ctx.lineTo(-rb.w / 2 + 42, 0);
    ctx.closePath();
    ctx.fill();
    drawText(ctx, 'Run', -rb.w / 2 + 52, 11, { font: FAMILY.display, size: 30, color: PALETTE.bark });
    ctx.restore();
  }

  ctx.restore();
}

/** The check badge and sparks on the fixed line (drawn over the editor). */
function drawCheck(ctx, T, G) {
  const pop = spring(T - T_CHECK, { freq: 3.2, damping: 0.42 });
  checkBadge(ctx, G.check.x, G.check.y, Math.max(0, pop));
  const rr = T - T_CHECK;
  if (rr >= 0 && rr < 0.45) {
    const k = eased(rr, 0, 0.4, outCubic);
    ring(ctx, G.check.x, G.check.y, 30 + k * 80, 0.9 * (1 - k), PALETTE.leaf, 6);
  }
  if (rr >= 0 && rr <= 1.2) {
    const b = { ...SPARKS, x: G.check.x, y: G.check.y };
    drawBurst(ctx, b, rr, { colors: [PALETTE.gold, PALETTE.amber, PALETTE.leaf, PALETTE.cream] });
  }
}

/** The terminal sheet overlapping the bottom of the editor. */
function drawTerminal(ctx, T, m, G) {
  const enter = spring(T - T_TERM, { freq: 2.2, damping: 0.62 });
  const a = eased(T, T_TERM - 1 / 60, 0.16, outCubic);
  if (a <= 0.003) return;
  const term = G.term;
  const adv = G.tadv;
  const size = LAY.term.size;

  ctx.save();
  ctx.translate(0, (1 - enter) * 120);
  ctx.globalAlpha = a;

  windowBody(ctx, term, { blur: 80, dy: 34, color: 'rgba(0,0,0,0.65)', fill: PALETTE.night, r: 28 });
  windowChrome(ctx, {
    x: term.x,
    y: term.y,
    w: term.w,
    h: term.h,
    title: 'terminal',
    radius: 28,
    bg: PALETTE.night,
    barColor: PALETTE.loam,
    barH: LAY.term.bar,
    titleFont: FAMILY.mono,
    titleSize: LAY.term.chrome,
    titleColor: PALETTE.straw,
  });

  // Prompt row: the "$" is there from the start, then the real command is typed.
  const cmd = m.cmdCells;
  const typed = 2 + Math.floor(clamp((T - T_TYPE) * 30, 0, m.cmd.length));
  drawCells(ctx, cmd, {
    x0: G.termX0,
    base: G.rowBase(0),
    adv,
    size,
    alpha: a,
    fx: (c, i) => (i < typed ? null : false),
  });
  if (T >= T_TERM && T < T_ERR && blink(T, BEAT, 0.5)) {
    ctx.save();
    ctx.globalAlpha = a;
    ctx.fillStyle = PALETTE.gold;
    ctx.fillRect(G.termX0 + typed * adv, G.rowTop(0) + 8, adv, LAY.term.lh - 14);
    ctx.restore();
  }

  // Error rows (terminal rows 1..n). They print at 30.0 with a 2-frame stagger.
  // They dim during the swap and are gone before the fixed output appears at 34.0.
  const outA = (1 - 0.7 * eased(T, T_SWAP, 0.16, outCubic)) * (1 - eased(T, T_CHECK, 0.22, outCubic));
  const outY = eased(T, T_SWAP, 0.2, inCubic) * 12;
  m.errRows.forEach((cells, i) => {
    const r = i + 1;
    const start = T_ERR + i * (2 / 60);
    if (T < start) return;
    const ra = clamp((T - start) / 0.07, 0, 1) * outA;
    if (ra <= 0.003) return;
    const rowIn = Math.min(1, spring(T - start, { freq: 3.0, damping: 0.6 }));
    const base = G.rowBase(r) + outY + (1 - rowIn) * 16;
    if (cells.some((c) => c.kind === 'caret')) {
      // The carets draw left to right (a pop each, 35 ms apart). The message types out after.
      const msgCells = cells.filter((c) => c.kind === 'msg').length;
      const msgVisible = Math.floor(clamp((T - (T_ERR + 0.37)) * 110, 0, msgCells));
      drawCells(ctx, cells, {
        x0: G.termX0,
        base,
        adv,
        size,
        alpha: ra,
        fx: (c) => {
          if (c.kind === 'msg') return c.k < msgVisible ? null : false;
          if (c.kind === 'caret') {
            const local = T - (T_ERR + 0.12 + c.k * 0.035);
            if (local < 0) return false;
            const s = Math.min(1.1, spring(local, { freq: 3.4, damping: 0.5 }));
            return { s: 1.7 - 0.7 * s, a: clamp(local / 0.03, 0, 1) };
          }
          return null;
        },
      });
      return;
    }
    drawRuns(ctx, cells, { x0: G.termX0, base, adv, size, alpha: ra });
  });

  // The hint row gets a gold plate that pops in at 30.5.
  if (m.hintIdx >= 0 && T >= T_HINT && T < T_FIXED) {
    const p = Math.min(1.08, spring(T - T_HINT, { freq: 2.8, damping: 0.45 }));
    const plateA = clamp((T - T_HINT) / 0.06, 0, 1) * outA;
    const pw = (m.errRows[m.hintIdx].length + 1) * adv + 24;
    const ph = LAY.term.lh - 6;
    const px = G.termX0 - 16;
    const py = G.rowTop(G.hintRow) + 3;
    ctx.save();
    ctx.globalAlpha = a * plateA;
    ctx.translate(px + pw / 2, py + ph / 2);
    ctx.scale(0.8 + 0.2 * p, 0.8 + 0.2 * p);
    ctx.translate(-(px + pw / 2), -(py + ph / 2));
    fillRoundRect(ctx, px, py, pw, ph, 12, withAlpha(PALETTE.gold, 0.2));
    strokeRoundRect(ctx, px + 1, py + 1, pw - 2, ph - 2, 11, withAlpha(PALETTE.gold, 0.6), 2);
    ctx.restore();
  }

  // The real fixed output appears at 34.0, then the shell is back at a prompt.
  if (T >= T_FIXED) {
    const fp = Math.min(1, spring(T - T_FIXED, { freq: 2.6, damping: 0.5 }));
    const fa = clamp((T - T_FIXED) / 0.08, 0, 1) * a;
    m.fixedRows.forEach((cells, i) => {
      drawRuns(ctx, cells, { x0: G.termX0, base: G.rowBase(i + 1) + (1 - fp) * 14, adv, size, alpha: fa });
    });
    if (T >= T_FIXED + 0.5) {
      const pr = m.fixedRows.length + 1;
      const pa = clamp((T - T_FIXED - 0.5) / 0.1, 0, 1) * a;
      drawRuns(ctx, [{ ch: '$', col: 0, color: PALETTE.leaf, font: FAMILY.mono, emoji: false, kind: 'text', k: 0 }], {
        x0: G.termX0,
        base: G.rowBase(pr),
        adv,
        size,
        alpha: pa,
      });
      if (blink(T, BEAT, 0.5)) {
        ctx.save();
        ctx.globalAlpha = pa;
        ctx.fillStyle = PALETTE.gold;
        ctx.fillRect(G.termX0 + 2 * adv, G.rowTop(pr) + 8, adv, LAY.term.lh - 14);
        ctx.restore();
      }
    }
  }

  // Exit code pill (data: exit_code). It turns into a green check at the swap.
  const pillW = 170;
  const pillH = 38;
  const pillX = term.x + term.w - 30 - pillW;
  const pillY = term.y + (LAY.term.bar - pillH) / 2;
  const errPill = clamp(spring(T - T_ERR, { freq: 3.0, damping: 0.5 }), 0, 1.1) * (1 - eased(T, T_CHECK, 0.14, outCubic));
  if (T >= T_ERR && errPill > 0.01) {
    ctx.save();
    ctx.globalAlpha = a * clamp(errPill, 0, 1);
    ctx.translate(pillX + pillW / 2, pillY + pillH / 2);
    ctx.scale(errPill, errPill);
    ctx.translate(-(pillX + pillW / 2), -(pillY + pillH / 2));
    fillRoundRect(ctx, pillX, pillY, pillW, pillH, pillH / 2, PALETTE.blush);
    drawText(ctx, `exit ${m.exitCode}`, pillX + pillW / 2, pillY + pillH / 2, {
      font: FAMILY.monoBold,
      size: 28,
      color: PALETTE.night,
      align: 'center',
      baseline: 'middle',
    });
    ctx.restore();
  }
  const okPop = clamp(spring(T - T_CHECK, { freq: 3.2, damping: 0.45 }), 0, 1.1);
  if (T >= T_CHECK && okPop > 0.01) {
    const ox = pillX + pillW - pillH / 2;
    const oy = pillY + pillH / 2;
    ctx.save();
    ctx.globalAlpha = a * clamp(okPop, 0, 1);
    ctx.translate(ox, oy);
    ctx.scale(okPop, okPop);
    fillRoundRect(ctx, -pillH / 2, -pillH / 2, pillH, pillH, pillH / 2, PALETTE.leaf);
    ctx.strokeStyle = PALETTE.night;
    ctx.lineWidth = 4;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.beginPath();
    ctx.moveTo(-8, 0);
    ctx.lineTo(-2, 6);
    ctx.lineTo(9, -6);
    ctx.stroke();
    ctx.restore();
  }

  ctx.restore();
}

/** Spud's pose: rises at the error, hops to the left and cheers after the check. */
function spudPose(T) {
  const S = LAY.spud;
  const rise = (1 - clamp(spring(T - T_ERR, { freq: 2.5, damping: 0.5 }), 0, 1)) * 150;
  const hopP = progress(T, T_CHECK, T_FIXED);
  const x = lerp2(S.x, S.cheerX, inOutCubic(hopP));
  const air = Math.sin(Math.PI * hopP);
  const hop = T >= T_CHECK && T < T_FIXED ? air * 110 : 0;
  const land = T >= T_FIXED && T < T_FIXED + 0.3 ? Math.exp(-(T - T_FIXED) * 16) : 0;
  // Stretch in the air (volume kept by drawSpud), squash on the landing.
  return { x, y: S.y + rise - hop, squash: 0.14 * land - 0.1 * air };
}

/** Blink pulse (0..1) around t0 (60 ms). */
function blinkAt(T, t0) {
  const d = Math.abs(T - (t0 + 0.06));
  return d < 0.06 ? 1 - d / 0.06 : 0;
}

/** Spud's body and face. Drawn BEFORE the terminal, so the terminal edge hides his right side. */
function drawSpudBody(ctx, T) {
  if (T < T_ERR) return null;
  const S = LAY.spud;
  const p = spudPose(T);
  const cheering = T >= T_CHECK;
  const look = cheering ? { x: 0, y: -0.6 } : T < T_POINT ? { x: 0.3, y: -0.25 } : { x: 0.9, y: 0.35 };
  const mouth = cheering ? 'grin' : T < T_SWAP ? 'worry' : 'o';
  const blinkAmt = Math.max(blinkAt(T, 30.8), blinkAt(T, 32.4), blinkAt(T, 34.6));
  const bob = T < T_POINT ? Math.sin((T - T_ERR) * 6) * 2 : T >= T_FIXED + 0.3 ? Math.sin((T - T_FIXED) * 3.2) * 3 : 0;
  groundShadow(ctx, p.x, S.y + 4, 120, 16, 0.5);
  p.drawY = p.y + bob; // the arm follows the body exactly (bob and squash included)
  drawSpud(ctx, {
    x: p.x,
    y: p.y + bob,
    size: S.size,
    squashX: 1 + p.squash,
    squashY: 1 / (1 + p.squash),
    mouth,
    look,
    blink: blinkAmt,
    squint: 0,
    sprout: cheering ? 1 : 0.7,
    cheeks: 1,
  });
  return p;
}

/** Spud's arm. Drawn AFTER the terminal, so the hand can reach the hint. */
function drawSpudArm(ctx, T, p, G) {
  if (!p) return;
  if (T < T_POINT - 0.2 && T < T_CHECK) return; // the arm rests on the body until it points
  const s = LAY.spud.size / 64;
  const bx = 1 + p.squash;
  const by = 1 / (1 + p.squash);
  const y0 = p.drawY ?? p.y;
  const shoulder = { x: p.x + (52.5 - 32) * s * bx, y: y0 + (41 - 56) * s * by };
  // The hand stops just short of the hint's first column (the "=" is at column 3), so it never covers text.
  const target = { x: G.termX0 + 1.0 * G.tadv, y: G.rowBase(G.hintRow) - 10 };
  const rest = { x: shoulder.x + 30, y: shoulder.y + 70 };
  const pointK = clamp(spring(T - T_POINT, { freq: 2.8, damping: 0.5 }), 0, 1.1);
  const cheerK = T >= T_CHECK ? clamp(spring(T - T_CHECK, { freq: 3.0, damping: 0.5 }), 0, 1.1) : 0;
  const wave = T >= T_FIXED ? Math.sin((T - T_FIXED) * 12) * 8 : 0;
  const up = { x: shoulder.x + 46 + wave, y: shoulder.y - 118 };
  let hx = lerp2(rest.x, target.x, pointK);
  let hy = lerp2(rest.y, target.y, pointK);
  if (cheerK > 0) {
    hx = lerp2(hx, up.x, cheerK);
    hy = lerp2(hy, up.y, cheerK);
  }
  // The finger points only while the arm points; the cheer is an open hand.
  const finger = clamp(pointK * (1 - cheerK), 0, 1);
  armTo(ctx, shoulder.x, shoulder.y, hx, hy, 6.5 * s, 6.2 * s, finger, { x: p.x, y: y0, s, sx: bx, sy: by, base: ctx.getTransform() });
}

/** Speech bubbles and the sweat drop. */
function drawSpudTalk(ctx, T, p) {
  if (!p) return;
  const s = LAY.spud.size / 64;
  const headY = p.y - 52 * s;
  const tail = { x: p.x - 20, y: headY + 4 };
  const k1 = clamp(spring(T - T_HINT, { freq: 3.0, damping: 0.42 }), 0, 1.12);
  const a1 = clamp((T - T_HINT) / 0.05, 0, 1) * (1 - clamp((T - 32.8) / 0.12, 0, 1));
  bubble(ctx, { x: 104, y: 606, w: 180, h: 120 }, tail, ['Ooh,', 'a typo!'], k1, a1);

  // Sweat drop while worried.
  if (T >= T_HINT && T < T_CHECK) {
    const dropA = clamp((T - T_HINT) / 0.05, 0, 1);
    const bounce = Math.abs(Math.sin((T - T_HINT) * 5)) * 6;
    drop(ctx, p.x - 78, headY + 36 + bounce, 11, SYNTAX.type, dropA);
  }

  const k2 = clamp(spring(T - T_FIXED, { freq: 3.0, damping: 0.42 }), 0, 1.12);
  const a2 = clamp((T - T_FIXED) / 0.05, 0, 1) * (1 - clamp((T - 35.5) / 0.15, 0, 1));
  bubble(ctx, { x: 104, y: 640, w: 180, h: 84 }, tail, ['Ta-da!'], k2, a2);
}

/** The pointer that clicks Run at 29.0, then leaves. */
function drawPointer(ctx, T, G) {
  if (T < 28.55 || T > 29.5) return;
  const rb = G.runBox;
  const tipX = rb.x + rb.w - 14;
  const tipY = rb.y + rb.h * 0.55;
  const p = inOutCubic(progress(T, 28.6, T_RUN));
  const leave = eased(T, 29.25, 0.25, inCubic);
  const x = lerp2(1950, tipX, p) + leave * 40;
  const y = lerp2(1010, tipY, p) + leave * 40;
  // The click ripple leaves from the tip at 29.0 (the same press as the button).
  const rk = clamp((T - T_RUN) / 0.35);
  if (T >= T_RUN && rk < 1) {
    ring(ctx, tipX, tipY, 8 + 42 * outCubic(rk), 0.6 * (1 - rk), PALETTE.cream, 3 * (1 - rk) + 1);
  }
  pointer(ctx, x, y, clamp(1 - leave, 0, 1), 1 - 0.12 * pressEnvelope(T));
}

/** Wipe into scene 5 from the left: a gold band leads, soil follows, and the frame is soil at 36.0. */
function drawWipe(ctx, T) {
  if (T < T_WIPE) return;
  const p = outCubic(clamp((T - T_WIPE) / 0.5));
  const band = 150; // width of the gold band
  const slant = 260; // horizontal lean of the edges
  const span = W + 2 * (band + slant) + 40;
  const front = -(band + slant) - 20 + span * p; // leading edge of the band, at the top
  ctx.save();
  // Soil behind the band.
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.lineTo(front - band, 0);
  ctx.lineTo(front - band - slant, H);
  ctx.lineTo(0, H);
  ctx.closePath();
  ctx.fillStyle = PALETTE.soil;
  ctx.fill();
  // The gold band itself.
  ctx.beginPath();
  ctx.moveTo(front - band, 0);
  ctx.lineTo(front, 0);
  ctx.lineTo(front - slant, H);
  ctx.lineTo(front - band - slant, H);
  ctx.closePath();
  ctx.fillStyle = PALETTE.gold;
  ctx.fill();
  ctx.restore();
}

/** Camera shake and flash: the error stab, and a small thump at the check. */
function fxFor(T, info) {
  if (T >= T_ERR && T < T_ERR + 9 / 60) info.fx.shake(10 * (1 - (T - T_ERR) / 0.15), 3);
  if (T >= T_ERR && T < T_ERR + 2 / 60) info.fx.flash(0.32, PALETTE.blush);
  if (T >= T_CHECK && T < T_CHECK + 6 / 60) info.fx.shake(4 * (1 - (T - T_CHECK) / 0.1), 5);
}

// ---- scene ----------------------------------------------------------------------------

export default {
  id: 's4-errors',
  start: START,
  end: END,
  cues: [
    { t: 28.0, sfx: 'whoosh', gain: 0.6 },
    { t: 28.5, sfx: 'pop', gain: 0.45 },
    { t: 29.0, sfx: 'click', gain: 1.0 },
    // Typing the command: a soft click every third character (19 characters from 29.2).
    { t: 29.3, sfx: 'click', gain: 0.2, pan: -0.1 },
    { t: 29.4, sfx: 'click', gain: 0.2, pan: 0.1 },
    { t: 29.5, sfx: 'click', gain: 0.2, pan: -0.1 },
    { t: 29.6, sfx: 'click', gain: 0.2, pan: 0.1 },
    { t: 29.7, sfx: 'click', gain: 0.2, pan: -0.1 },
    { t: 29.8, sfx: 'click', gain: 0.2, pan: 0.1 },
    { t: 30.0, sfx: 'error', gain: 1.0 },
    { t: 30.5, sfx: 'pop', gain: 0.7 },
    { t: 31.0, sfx: 'boing', gain: 0.6, pan: -0.35 },
    { t: 33.0, sfx: 'whoosh', gain: 0.5 },
    { t: 33.5, sfx: 'ding', gain: 0.9 },
    { t: 33.5, sfx: 'boing', gain: 0.55, pan: -0.35 },
    { t: 34.0, sfx: 'pop', gain: 0.6 },
    { t: 35.5, sfx: 'whoosh', gain: 0.6 },
  ],
  // t: seconds since START (negative or > DUR inside the transition pad).
  draw(ctx, t, info) {
    if (t < 0) return;
    if (t > DUR) {
      // Tail: keep the frame soil-coloured while scene 5 takes over.
      fillBackground(ctx, PALETTE.soil);
      return;
    }
    const T = START + t;
    const m = modelFor(info.data);
    fxFor(T, info);

    // The hard cut in at 28.0 (bar 14) is a full background paint.
    drawBackground(ctx, T);

    const G = geometry(ctx, m);
    // Two depth layers drift a little differently: the header and editor sit further back.
    // The header is text only, so it takes sub-pixel offsets. The editor and terminal are big
    // window sprites: whole-pixel offsets keep the blits cheap (sub-pixel costs about 12 ms a frame).
    const farDx = Math.sin(T * 0.7) * 1.5;
    const nearDx = Math.round(Math.sin(T * 0.7) * 4);
    ctx.save();
    ctx.translate(farDx, 0);
    drawHeader(ctx, T);
    ctx.translate(Math.round(farDx) - farDx, 0);
    drawEditor(ctx, T, m, G);
    ctx.restore();
    ctx.save();
    ctx.translate(nearDx, 0);
    const spud = drawSpudBody(ctx, T);
    drawTerminal(ctx, T, m, G);
    drawSpudArm(ctx, T, spud, G);
    drawSpudTalk(ctx, T, spud);
    drawCheck(ctx, T, G);
    drawPointer(ctx, T, G);
    ctx.restore();
    drawWipe(ctx, T);
  },
};
