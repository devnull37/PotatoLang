// Code blocks and terminal text, drawn on a monospace grid so every column lines up exactly.
//
// drawCodeBlock(ctx, opts) -> layout
//   lines            string[] (tabs become 4 spaces; keep astral emoji out of code)
//   lang             'potato' | 'rust' | 'js' | 'python' | 'asm' (see highlight.js)
//   x, y             top-left of the first line box (y = top, not baseline)
//   fontSize         px (default 28). Advance is 0.6 * fontSize for JetBrains Mono.
//   lineHeight       px (default round(fontSize * 1.5))
//   font             alias (default 'Mono'; use 'MonoBold' or 'MonoExtra' for emphasis)
//   visibleChars     Infinity (default, all) | N (characters typed so far, across all lines)
//                    | number[] (per-line visible characters; missing entries are 0)
//   showLineNumbers  bool. Numbers are right-aligned in a gutter. The line being typed is gold.
//   cursor           null | true (caret after the last visible character) |
//                    {line, col, shape: 'block'|'bar'|'underscore', color, on: bool}
//   cursorColor      default gold
//   highlight        null | {line, color} | [{line, color}]: full-width plate behind lines
//   colors           {kw, str, ...} overrides for token colours
//   alpha            0..1
// Returns: {x0, y0, adv, lineHeight, width, height, gutter, visible, lastLine,
//           baseline(i), lineTop(i), charX(line, col)}
//
// drawTerminal(ctx, opts) -> layout
//   lines            (string | {text, color} | {text, color}[])[] plain coloured output lines
//   x, y, fontSize (34), lineHeight, font ('Mono'), color (cream), alpha
//   visibleChars     same semantics as drawCodeBlock (counted in characters)
//   caret            null | true (blinking caret after the last visible character) | {on, color}
//   prompt           null | string printed before every line (e.g. '$ ') in promptColor
//   promptColor      default leaf
//   Emoji in terminal lines are drawn with Noto Color Emoji and take one cell.

import { PALETTE, SYNTAX, withAlpha } from './color.js';
import { font as fontCss, FAMILY } from './fonts.js';
import { highlightLines, TOKEN_COLORS } from './highlight.js';
import { EMOJI_FAMILY } from './draw.js';

/** Advance width and vertical metrics of a monospace font at a given size. */
export function measureMono(ctx, fontSize = 28, alias = FAMILY.mono) {
  ctx.save();
  ctx.font = fontCss(alias, fontSize);
  const m = ctx.measureText('M');
  const ref = ctx.measureText('Mgjy');
  ctx.restore();
  return {
    adv: m.width,
    ascent: ref.fontBoundingBoxAscent ?? fontSize * 0.95,
    descent: ref.fontBoundingBoxDescent ?? fontSize * 0.3,
  };
}

/** Visible character counts per line for a visibleChars spec. */
function visibleCounts(lines, visibleChars) {
  const lens = lines.map((l) => l.length);
  if (Array.isArray(visibleChars)) {
    return lens.map((len, i) => Math.max(0, Math.min(len, visibleChars[i] ?? 0)));
  }
  if (visibleChars === undefined || visibleChars === null || visibleChars === Infinity) {
    return lens.slice();
  }
  let left = Math.max(0, visibleChars);
  return lens.map((len) => {
    const v = Math.min(len, left);
    left -= len + 1; // +1 for the newline between lines
    return Math.max(0, v);
  });
}

/** Draw the caret. `under` is the character to show inside a block caret, or null. */
function drawCaret(ctx, shape, x, top, baseline, adv, asc, desc, color, under, nightColor) {
  ctx.save();
  ctx.fillStyle = color;
  if (shape === 'bar') {
    ctx.fillRect(x - 1.5, top, 3, asc + desc);
  } else if (shape === 'underscore') {
    ctx.fillRect(x, baseline + 4, adv, 4);
  } else {
    ctx.fillRect(x, top, adv, asc + desc);
    if (under && under !== ' ') {
      ctx.fillStyle = nightColor;
      ctx.fillText(under, x, baseline);
    }
  }
  ctx.restore();
}

/** Draw syntax-coloured code. See the header comment for options. */
export function drawCodeBlock(ctx, opts = {}) {
  const {
    lines: rawLines = [],
    lang = 'potato',
    x = 0,
    y = 0,
    fontSize = 28,
    lineHeight = Math.round(fontSize * 1.5),
    font: alias = FAMILY.mono,
    visibleChars = Infinity,
    showLineNumbers = false,
    cursor = null,
    cursorColor = PALETTE.gold,
    highlight = null,
    colors = {},
    alpha = 1,
  } = opts;

  const lines = rawLines.map((l) => l.replace(/\t/g, '    '));
  const { adv, ascent: asc, descent: desc } = measureMono(ctx, fontSize, alias);
  const baseOff = (lineHeight - (asc + desc)) / 2 + asc;
  const vis = visibleCounts(lines, visibleChars);
  let lastStarted = -1;
  vis.forEach((v, i) => {
    if (v > 0) lastStarted = i;
  });

  const digits = String(Math.max(1, lines.length)).length;
  const gutter = showLineNumbers ? (digits + 2) * adv : 0;
  const x0 = x + gutter;
  const baselineOf = (i) => y + i * lineHeight + baseOff;
  const lineTop = (i) => y + i * lineHeight;
  const maxLen = lines.reduce((m, l) => Math.max(m, l.length), 0);
  const width = gutter + maxLen * adv;
  const height = lines.length * lineHeight;
  const layout = {
    x0,
    y0: y,
    adv,
    lineHeight,
    width,
    height,
    gutter,
    visible: vis,
    lastLine: lastStarted,
    baseline: baselineOf,
    lineTop,
    charX: (line, col) => x0 + col * adv,
  };

  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  ctx.letterSpacing = '0px';

  // Highlight plates.
  const hl = highlight ? (Array.isArray(highlight) ? highlight : [highlight]) : [];
  for (const h of hl) {
    ctx.fillStyle = h.color ?? withAlpha(PALETTE.gold, 0.12);
    ctx.fillRect(x - 16, lineTop(h.line), width + 32, lineHeight);
  }

  ctx.font = fontCss(alias, fontSize);

  // Line numbers: all lines when everything is visible, otherwise up to the line being typed.
  if (showLineNumbers) {
    for (let i = 0; i < lines.length; i++) {
      if (visibleChars !== Infinity && i > lastStarted + 1) continue;
      const isCurrent = i === lastStarted;
      ctx.fillStyle = isCurrent ? PALETTE.gold : colors.lineNumber ?? SYNTAX.comment;
      const label = String(i + 1);
      ctx.fillText(label, x + gutter - adv * 1.5 - label.length * adv, baselineOf(i));
    }
  }

  // Code tokens, clipped to the visible count per line.
  const tokenized = highlightLines(lang, lines);
  for (let i = 0; i < lines.length; i++) {
    const limit = vis[i];
    if (limit <= 0) continue;
    let col = 0;
    for (const tok of tokenized[i]) {
      const n = Math.min(tok.text.length, Math.max(0, limit - col));
      if (n > 0) {
        ctx.fillStyle = colors[tok.type] ?? TOKEN_COLORS[tok.type] ?? TOKEN_COLORS.plain;
        ctx.fillText(tok.text.slice(0, n), x0 + col * adv, baselineOf(i));
      }
      col += tok.text.length;
      if (col >= limit) break;
    }
  }

  // Cursor. The block caret only shows a character that is already visible.
  let cur = null;
  if (cursor === true) {
    const line = lastStarted < 0 ? 0 : lastStarted;
    cur = { line, col: lastStarted < 0 ? 0 : vis[line], shape: 'block', color: cursorColor, on: true };
  } else if (cursor && typeof cursor === 'object') {
    cur = { line: 0, col: 0, shape: 'block', color: cursorColor, on: true, ...cursor };
  }
  if (cur && cur.on !== false) {
    const cx = x0 + cur.col * adv;
    const under = cur.col < vis[cur.line] ? lines[cur.line][cur.col] : null;
    drawCaret(ctx, cur.shape, cx, lineTop(cur.line) + baseOff - asc, baselineOf(cur.line), adv, asc, desc, cur.color, under, colors.night ?? PALETTE.night);
  }

  ctx.restore();
  return layout;
}

const UNIT_RE = /\p{Extended_Pictographic}️?|[\s\S]/gu;

/**
 * Plain coloured terminal output. Lines may be strings, {text, color} objects, or arrays of
 * {text, color} segments. Returns the same layout shape as drawCodeBlock.
 */
export function drawTerminal(ctx, opts = {}) {
  const {
    lines: rawLines = [],
    x = 0,
    y = 0,
    fontSize = 34,
    lineHeight = Math.round(fontSize * 1.45),
    font: alias = FAMILY.mono,
    color = PALETTE.cream,
    visibleChars = Infinity,
    caret = null,
    prompt = null,
    promptColor = PALETTE.leaf,
    alpha = 1,
  } = opts;

  // Flatten every line into visible units: {ch, color}. Prompt units come first.
  const promptUnits = prompt ? Array.from(prompt.match(UNIT_RE) ?? []).map((ch) => ({ ch, color: promptColor })) : [];
  const parts = rawLines.map((l) => {
    const segs = typeof l === 'string' ? [{ text: l, color }] : Array.isArray(l) ? l.map((s) => ({ color, ...s })) : [{ color, ...l }];
    const units = [...promptUnits];
    for (const seg of segs) {
      for (const ch of seg.text.match(UNIT_RE) ?? []) units.push({ ch, color: seg.color ?? color });
    }
    return units;
  });

  const { adv, ascent: asc, descent: desc } = measureMono(ctx, fontSize, alias);
  const baseOff = (lineHeight - (asc + desc)) / 2 + asc;
  const lens = parts.map((p) => p.length);
  const vis = (() => {
    if (Array.isArray(visibleChars)) return lens.map((len, i) => Math.max(0, Math.min(len, visibleChars[i] ?? 0)));
    if (visibleChars === Infinity || visibleChars === undefined) return lens.slice();
    let left = Math.max(0, visibleChars);
    return lens.map((len) => {
      const v = Math.min(len, left);
      left -= len + 1;
      return Math.max(0, v);
    });
  })();
  let lastStarted = -1;
  vis.forEach((v, i) => {
    if (v > 0) lastStarted = i;
  });

  const baselineOf = (i) => y + i * lineHeight + baseOff;
  const lineTop = (i) => y + i * lineHeight;
  const maxLen = lens.reduce((m, l) => Math.max(m, l), 0);
  const layout = {
    x0: x,
    y0: y,
    adv,
    lineHeight,
    width: maxLen * adv,
    height: rawLines.length * lineHeight,
    gutter: 0,
    visible: vis,
    lastLine: lastStarted,
    baseline: baselineOf,
    lineTop,
    charX: (line, col) => x + col * adv,
  };

  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  ctx.letterSpacing = '0px';
  const monoCss = fontCss(alias, fontSize);
  const emojiCss = fontCss(EMOJI_FAMILY, fontSize);

  for (let i = 0; i < parts.length; i++) {
    const limit = vis[i];
    if (limit <= 0) continue;
    let cx = x;
    const by = baselineOf(i);
    for (let k = 0; k < limit; k++) {
      const { ch, color: c } = parts[i][k];
      if (/\p{Extended_Pictographic}/u.test(ch)) {
        ctx.font = emojiCss;
        ctx.fillStyle = '#FFFFFF';
        ctx.fillText(ch, cx, by);
        cx += adv;
      } else {
        if (ch !== ' ') {
          ctx.font = monoCss;
          ctx.fillStyle = c;
          ctx.fillText(ch, cx, by);
        }
        cx += adv;
      }
    }
  }

  if (caret) {
    const line = lastStarted < 0 ? 0 : lastStarted;
    const col = lastStarted < 0 ? 0 : vis[line];
    const on = typeof caret === 'object' && caret.on !== undefined ? caret.on : true;
    if (on) {
      const c = typeof caret === 'object' && caret.color ? caret.color : PALETTE.gold;
      drawCaret(ctx, 'block', x + col * adv, lineTop(line) + baseOff - asc, baselineOf(line), adv, asc, desc, c, null, PALETTE.night);
    }
  }

  ctx.restore();
  return layout;
}
