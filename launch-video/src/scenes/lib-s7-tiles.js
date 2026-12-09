// Scene 7 tiles: the card base, the title block and the eight hero visuals. Every piece of text
// comes from data/facts.json (readSackFacts below). Each hero is drawn in card-local coordinates
// (0,0 is the card's top left) and takes lt, the seconds since that tile popped in.

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE, withAlpha, mix } from '../engine/color.js';
import { FAMILY, font as fontCss } from '../engine/fonts.js';
import {
  drawText,
  hasEmoji,
  fillRoundRect,
  strokeRoundRect,
  clipRoundRect,
  softShadow,
  clearShadow,
  wrapText,
  fitFontSize,
  measureText,
  circle,
  line,
  linearGradient,
} from '../engine/draw.js';
import { drawCodeBlock, drawTerminal } from '../engine/code.js';
import { clamp, typedChars, blink, beatPhase, BEAT } from '../engine/timeline.js';
import { spring, outCubic } from '../engine/ease.js';
import { panel } from './lib-s7-bg.js';
import { drawSpud } from '../engine/spud.js';

export const CW = 414; // card width
export const CH = 348; // card height
const R = 28; // card corner radius
export const PAD = 26; // inner padding
const BX = PAD; // body rect (card-local)
const BY = 118;
const BW = CW - PAD * 2; // 362
const BH = CH - BY - 18; // 212
const MONO = 28; // code size (BRIEF: code >= 28 px)
const BODY = 34; // body text size (BRIEF: body >= 34 px)
const EPS = 1e-7; // keeps frame-quantised typing exact (see s7-sack.js typeCues)

// ---- text ----------------------------------------------------------------------------------

const ADV = 0.6 * MONO; // JetBrains Mono advance per character (600 / 1000 em)
const fontStrings = new Map();

/**
 * Plain text, the same call shape as drawText but with less overhead (no letter-spacing reset,
 * and no measuring unless the text is centred or right aligned). Emoji text goes to drawText.
 */
export function txt(ctx, str, x, y, o = {}) {
  if (hasEmoji(str)) return drawText(ctx, str, x, y, o);
  const { font: fam = FAMILY.inter, size = 32, color = PALETTE.cream, align = 'left', alpha = 1 } = o;
  const key = `${fam}|${size}`;
  if (!fontStrings.has(key)) fontStrings.set(key, fontCss(fam, size));
  ctx.save();
  ctx.font = fontStrings.get(key);
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  let x0 = x;
  if (align !== 'left') {
    const w = ctx.measureText(str).width;
    x0 = align === 'center' ? x - w / 2 : x - w;
  }
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.fillStyle = color;
  ctx.fillText(str, x0, y);
  ctx.restore();
}

// ---- data ------------------------------------------------------------------------------------

function firstLineIndex(lines, re) {
  return lines.findIndex((l) => re.test(l));
}

/**
 * Pulls the facts used by this scene out of facts.json. Missing values fall back to safe
 * defaults, so the scene still renders (the orchestrator re-runs gather before the final render).
 */
export function readSackFacts(data = {}) {
  const snip = data.snippets ?? {};
  const names = Array.isArray(data.examples?.names) ? data.examples.names : [];
  const artText = snip.draw_potato?.output ?? '';
  const artLines = artText.replace(/\s+$/, '').split('\n');

  // English snippet: a window of whole lines that fit a 362 px body (about 20 columns).
  const eng = (snip.english?.code ?? '').split('\n');
  const start = Math.max(0, firstLineIndex(eng, /^new var /));
  const editorLines = eng.slice(start, start + 4).map((l) => l.replace(/\s+$/, ''));
  const tidyStart = Math.max(0, firstLineIndex(eng, /^repeat \d+ times/));
  const tidyLines = eng.slice(tidyStart, tidyStart + 3).map((l) => l.replace(/\s+$/, ''));

  return {
    count: data.examples?.count ?? names.length,
    names,
    hello: { code: snip.hello?.code ?? 'say "hello world"', output: (snip.hello?.output ?? 'hello world\n').replace(/\n+$/, '') },
    editorLines: editorLines.length ? editorLines : ['new var total = 0'],
    editorName: 'english.ptl',
    tidyLines: tidyLines.length ? tidyLines : ['repeat 3 times', '    say "mash!"', 'end'],
    error: parseError(snip.error?.stderr ?? '', snip.error?.code ?? ''),
    fact: data.facts?.potato_fact ?? '',
    artLines,
    artCommand: snip.draw_potato?.code ?? 'draw potato',
  };
}

/**
 * Reads the real error text. Returns the header (the title "Potato problem" and the rest of the
 * real header, "in farm.ptl, line 2", without the "(while running)" note), the code line with the
 * leading statement keyword trimmed, the caret column and length, and the hint line.
 */
export function parseError(stderr, code) {
  const lines = stderr.split('\n');
  const headerLine = lines.find((l) => /Potato problem/.test(l)) ?? '';
  const title = 'Potato problem';
  const at = headerLine.indexOf(title);
  const where = at >= 0 ? headerLine.slice(at + title.length).trim().replace(/\s*\([^)]*\)\s*$/, '') : '';

  const srcMatch = /^\s*\d+ \| (.*)$/.exec(lines.find((l) => /^\s*\d+ \| /.test(l)) ?? '');
  const src = srcMatch ? srcMatch[1] : (code.split('\n')[1] ?? code.split('\n')[0] ?? '');
  const prefix = srcMatch ? srcMatch[0].length - srcMatch[1].length : 5;

  const caretLine = lines.find((l) => l.includes('^')) ?? '';
  const caretAt = caretLine.indexOf('^');
  let col = caretAt >= 0 ? caretAt - prefix : 0;
  const len = caretAt >= 0 ? (/^\^+/.exec(caretLine.slice(caretAt))?.[0].length ?? 1) : 0;

  // Trim the leading keyword so the typo sits near the start of the visible code.
  let shownFrom = 0;
  const quote = src.indexOf('"');
  if (quote > 0 && quote <= col) shownFrom = quote;
  let shown = src.slice(shownFrom);
  col -= shownFrom;
  const MAX = 22;
  if (shown.length > MAX) {
    const cut = Math.max(0, shown.length - (MAX - 1));
    shown = '…' + shown.slice(cut);
    col = col - cut + 1;
  }

  const hintLine = lines.find((l) => /hint:/.test(l)) ?? '';
  const hint = hintLine.trim();
  return { title, where, shown, col: Math.max(0, col), len, hint };
}

// Wrapped text is measured once per string and box, not once per frame.
const wrapCache = new Map();
function cachedWrap(ctx, text, opts) {
  const key = `${opts.font}|${opts.size}|${opts.maxWidth}|${text}`;
  let v = wrapCache.get(key);
  if (!v) {
    v = wrapText(ctx, text, opts);
    wrapCache.set(key, v);
  }
  return v;
}


// ---- card -----------------------------------------------------------------------------------

const CARD_M = 80; // margin around the card in the sprite, room for the shadow (blur 48, offset 22)
let cardSprite = null;

function buildCardSprite() {
  const c = createCanvas(CW + CARD_M * 2, CH + CARD_M * 2);
  const ctx = c.getContext('2d');
  ctx.translate(CARD_M, CARD_M);
  ctx.save();
  softShadow(ctx, { color: 'rgba(0,0,0,0.55)', blur: 48, dy: 22 });
  const g = ctx.createLinearGradient(0, 0, 0, CH);
  g.addColorStop(0, PALETTE.loam);
  g.addColorStop(1, mix(PALETTE.loam, PALETTE.soil, 0.6));
  fillRoundRect(ctx, 0, 0, CW, CH, R, g);
  clearShadow(ctx);
  strokeRoundRect(ctx, 1.5, 1.5, CW - 3, CH - 3, R - 1.5, withAlpha(PALETTE.cream, 0.09), 3);
  ctx.restore();
  return c;
}

/** The card face: a soft shadow, a loam-to-soil gradient and a faint cream bevel (cached sprite). */
export function drawCardBase(ctx) {
  if (!cardSprite) cardSprite = buildCardSprite();
  ctx.drawImage(cardSprite, -CARD_M, -CARD_M);
}

/** Index label and title, animated in over the first few frames after the pop. */
const titleSizes = new Map();

export function drawCardTitle(ctx, { index, title, subtitle = null, lt }) {
  const a = clamp(lt / 0.12);
  const slide = (1 - outCubic(a)) * -14;
  drawText(ctx, String(index).padStart(2, '0'), PAD, 40, {
    font: FAMILY.monoBold,
    size: MONO,
    color: PALETTE.gold,
    alpha: a,
  });
  if (!titleSizes.has(title)) titleSizes.set(title, fitFontSize(ctx, title, { font: FAMILY.display, maxSize: 50, minSize: 36, maxWidth: BW }));
  const size = titleSizes.get(title);
  const w = drawText(ctx, title, PAD + slide, 98, { font: FAMILY.display, size, color: PALETTE.cream, alpha: a });
  if (subtitle) {
    drawText(ctx, subtitle, PAD + w + 14 + slide, 98, { font: FAMILY.inter, size: BODY, color: PALETTE.straw, alpha: a * 0.75 });
  }
}

// ---- heroes ---------------------------------------------------------------------------------

/** REPL: a terminal with `potato repl` typed on it and a gold caret on the beat. */
export function heroRepl(ctx, lt) {
  const cmd = 'potato repl';
  const n = typedChars(lt - 0.3 + EPS, 0, 14);
  panel(ctx, BX, BY, BW, BH, 20, PALETTE.night, PALETTE.bark);
  drawTerminal(ctx, {
    lines: [cmd],
    x: BX + 26,
    y: BY + 40,
    fontSize: 36,
    lineHeight: 50,
    prompt: '$ ',
    promptColor: PALETTE.leaf,
    color: PALETTE.amber,
    visibleChars: 2 + n,
    caret: { on: n < cmd.length ? true : blink(lt), color: PALETTE.gold },
  });
  txt(ctx, 'one line at a time', BX + 26, BY + BH - 34, { font: FAMILY.inter, size: BODY, color: PALETTE.straw, alpha: clamp((lt - 0.9) / 0.3) * 0.8 });
}

/** Playground: a little browser editor. The code types in, Run presses on a beat, output appears. */
export function heroPlayground(ctx, lt, D) {
  const x = BX;
  const y = BY;
  const w = BW;
  const h = BH;
  panel(ctx, x, y, w, h, 20, PALETTE.night, PALETTE.bark);
  ctx.save();
  clipRoundRect(ctx, x, y, w, h, 20);
  ctx.fillStyle = PALETTE.bark;
  ctx.fillRect(x, y, w, 40);
  ctx.restore();
  [PALETTE.blush, PALETTE.gold, PALETTE.leaf].forEach((c, i) => circle(ctx, x + 20 + i * 18, y + 20, 6, c));

  const code = D.hello.code;
  const n = typedChars(lt - 0.25 + EPS, 0, 14);
  drawCodeBlock(ctx, {
    lines: [code],
    lang: 'potato',
    x: x + 22,
    y: y + 56,
    fontSize: MONO + 2,
    lineHeight: 40,
    visibleChars: n,
    cursor: { line: 0, col: Math.min(n, code.length), shape: 'bar', color: PALETTE.gold, on: n < code.length ? true : blink(lt) },
  });

  // The Run pill is pressed on the beat (local 2.0 s, which is 59.0 on the global clock).
  const runAt = 2.0;
  const k = lt - runAt;
  const press = k >= 0 ? 1 - 0.14 * Math.exp(-k * 16) : 1;
  const pw = 130;
  const ph = 54;
  const px = x + 22;
  const py = y + 104;
  ctx.save();
  ctx.translate(px + pw / 2, py + ph / 2);
  ctx.scale(press, press);
  fillRoundRect(ctx, -pw / 2, -ph / 2, pw, ph, ph / 2, PALETTE.leaf);
  txt(ctx, 'Run', 0, 12, { font: FAMILY.interBold, size: BODY, color: PALETTE.soil, align: 'center' });
  ctx.restore();

  const o = clamp((lt - runAt - 0.25) / 0.22);
  txt(ctx, D.hello.output, x + 22, y + 190 + (1 - outCubic(o)) * 10, { font: FAMILY.mono, size: MONO + 2, color: PALETTE.amber, alpha: o });
}

/** Examples: the real count, a count-up on pop, and the example names scrolling one per beat. */
export function heroExamples(ctx, lt, D) {
  const shown = Math.round(D.count * outCubic(clamp(lt / 0.5)));
  const num = String(shown);
  txt(ctx, num, BX + 6, BY + 122, { font: FAMILY.display, size: 160, color: PALETTE.ember });
  txt(ctx, num, BX + 6, BY + 116, { font: FAMILY.display, size: 160, color: PALETTE.gold });
  txt(ctx, 'example', BX + 196, BY + 52, { font: FAMILY.interSemi, size: 36, color: PALETTE.cream, alpha: clamp((lt - 0.1) / 0.2) });
  txt(ctx, 'games', BX + 196, BY + 96, { font: FAMILY.interSemi, size: 36, color: PALETTE.cream, alpha: clamp((lt - 0.1) / 0.2) });

  // Marquee strip: one name per beat, clipped to a rounded window, faded at both ends.
  const sy = BY + 134;
  const sh = BH - 134;
  panel(ctx, BX, sy, BW, sh, 16, PALETTE.soil, PALETTE.bark);
  const names = D.names.length ? D.names : ['hello'];
  const adv = ADV;
  const widthOf = (nm) => (nm.length + 3) * adv + 34;
  const stepsF = Math.max(0, (lt - 0.5) / BEAT);
  const k = Math.floor(stepsF);
  const f = stepsF - k;
  let base = 0;
  for (let j = 0; j < k; j++) base += widthOf(names[j % names.length]);
  const offset = base + widthOf(names[k % names.length]) * outCubic(clamp(f / 0.45));

  ctx.save();
  clipRoundRect(ctx, BX, sy, BW, sh, 16);
  let pos = 0;
  for (let j = 0; j < 80; j++) {
    const nm = names[j % names.length];
    const x = BX + 22 + pos - offset;
    if (x > BX + BW) break;
    if (x + nm.length * adv > BX) {
      txt(ctx, nm, x, sy + sh / 2 + 10, { font: FAMILY.mono, size: MONO, color: PALETTE.amber });
      circle(ctx, x + nm.length * adv + adv * 1.5, sy + sh / 2, 4, PALETTE.gold);
    }
    pos += widthOf(nm);
  }
  ctx.restore();
  // Soft edges so the names fade in and out of the window.
  ctx.save();
  clipRoundRect(ctx, BX, sy, BW, sh, 16);
  ctx.fillStyle = linearGradient(ctx, BX, 0, BX + 46, 0, [[0, PALETTE.soil], [1, withAlpha(PALETTE.soil, 0)]]);
  ctx.fillRect(BX, sy, 46, sh);
  ctx.fillStyle = linearGradient(ctx, BX + BW, 0, BX + BW - 46, 0, [[0, PALETTE.soil], [1, withAlpha(PALETTE.soil, 0)]]);
  ctx.fillRect(BX + BW - 46, sy, 46, sh);
  ctx.restore();
}

/** VS Code: an editor with the English snippet, highlighted, plus a status bar. */
export function heroVscode(ctx, lt, D) {
  const x = 8;
  const y = BY - 6;
  const w = CW - 16;
  const h = CH - y - 16;
  panel(ctx, x, y, w, h, 18, PALETTE.night, PALETTE.bark);
  ctx.save();
  clipRoundRect(ctx, x, y, w, h, 18);
  ctx.fillStyle = PALETTE.bark;
  ctx.fillRect(x, y, w, 42);
  ctx.restore();
  // Tab with the file name.
  const tabW = 22 + D.editorName.length * 17 + 22;
  fillRoundRect(ctx, x + 12, y + 7, tabW, 36, 10, PALETTE.night);
  txt(ctx, D.editorName, x + 12 + 22, y + 33, { font: FAMILY.mono, size: MONO, color: PALETTE.straw });

  const lines = D.editorLines;
  const last = lines.length - 1;
  drawCodeBlock(ctx, {
    lines,
    lang: 'potato',
    x: x + 18,
    y: y + 48,
    fontSize: MONO,
    lineHeight: 32,
    visibleChars: Infinity,
    cursor: { line: last, col: lines[last].length, shape: 'bar', color: PALETTE.gold, on: blink(lt) },
  });

  // Status bar with the pulsing dot.
  const sy = y + h - 34;
  ctx.save();
  clipRoundRect(ctx, x, y, w, h, 18);
  ctx.fillStyle = PALETTE.bark;
  ctx.fillRect(x, sy, w, 34);
  ctx.restore();
  const pulse = 0.55 + 0.45 * Math.exp(-beatPhase(lt) * 6);
  circle(ctx, x + 22, sy + 17, 6 + 2 * pulse, PALETTE.leaf);
  txt(ctx, 'PotatoLang', x + 40, sy + 24, { font: FAMILY.inter, size: 28, color: PALETTE.straw });
}

/** Formatter: the tidy command, then three real lines that snap into place, with a scan bar. */
export function heroFormatter(ctx, lt, D) {
  const cmd = 'potato tidy';
  const n = typedChars(lt - 0.25 + EPS, 0, 14);
  drawTerminal(ctx, {
    lines: [cmd],
    x: BX,
    y: BY - 6,
    fontSize: 32,
    lineHeight: 44,
    prompt: '$ ',
    promptColor: PALETTE.leaf,
    color: PALETTE.amber,
    visibleChars: 2 + n,
    caret: { on: n < cmd.length ? true : blink(lt), color: PALETTE.gold },
  });

  const py = BY + 52;
  const ph = BH - 52;
  panel(ctx, BX, py, BW, ph, 18, PALETTE.night, PALETTE.bark);
  const lh = 40;
  const codeX = BX + 22;
  const codeY = py + 20;
  const adv = ADV;

  // Scan bar: one row per beat, looping over the lines.
  const rows = D.tidyLines.length;
  const beatIdx = Math.floor(lt / BEAT);
  const row = ((beatIdx % rows) + rows) % rows;
  ctx.save();
  clipRoundRect(ctx, BX, py, BW, ph, 18);
  ctx.fillStyle = withAlpha(PALETTE.gold, 0.1);
  ctx.fillRect(BX + 6, codeY - 8 + row * lh, BW - 12, lh);
  ctx.restore();

  // Each line starts flush left and slides to its indent, one line after another.
  D.tidyLines.forEach((ln, i) => {
    const indent = ln.length - ln.replace(/^\s+/, '').length;
    const k = outCubic(clamp((lt - 0.7 - i * 0.12) / 0.45));
    const body = ln.replace(/^\s+/, '');
    const x = codeX + indent * adv * k;
    drawCodeBlock(ctx, { lines: [body], lang: 'potato', x, y: codeY + i * lh, fontSize: MONO, lineHeight: lh, visibleChars: Infinity });
    if (indent > 0 && k > 0.05) {
      ctx.save();
      ctx.globalAlpha = k * 0.22;
      line(ctx, codeX + (indent * adv * k) - 9, codeY + i * lh + 4, codeX + (indent * adv * k) - 9, codeY + i * lh + lh - 4, PALETTE.straw, 1.5);
      ctx.restore();
    }
  });
}

/** Errors: the real header, the code with the typo, a caret that draws in, and the real hint. */
export function heroErrors(ctx, lt, D) {
  const E = D.error;
  // The panel sits 8 px outside the text column (the real code line is 21 columns wide).
  const px = 18;
  const pw = CW - 36;
  const tx = px + 14;
  panel(ctx, px, BY, pw, BH, 20, PALETTE.night, PALETTE.bark);
  const a = clamp(lt / 0.2);
  const wob = 0.035 * Math.exp(-beatPhase(lt) * 7) * (Math.floor(lt / BEAT) % 2 ? -1 : 1);

  // Header: the CLI's potato icon (the vector Spud, worried) and the real header in two lines.
  ctx.save();
  ctx.translate(tx, BY + 40);
  ctx.rotate(wob);
  ctx.translate(-tx, -(BY + 40));
  drawSpud(ctx, { x: tx + 22, y: BY + 66, size: 52, mouth: 'worry', cheeks: 0.6, look: { x: -0.4, y: 0.1 }, alpha: a });
  txt(ctx, E.title, tx + 52, BY + 38, { font: FAMILY.interSemi, size: BODY, color: PALETTE.blush, alpha: a });
  txt(ctx, E.where, tx + 52, BY + 72, { font: FAMILY.inter, size: BODY, color: PALETTE.straw, alpha: a * 0.9 });
  ctx.restore();

  const adv = ADV;
  txt(ctx, E.shown, tx, BY + 108, { font: FAMILY.mono, size: MONO, color: PALETTE.cream, alpha: a });
  const nC = Math.min(E.len, Math.max(0, Math.floor((lt - 0.55) * 24)));
  if (nC > 0) {
    txt(ctx, '^'.repeat(nC), tx + E.col * adv, BY + 132, { font: FAMILY.mono, size: MONO, color: PALETTE.blush, alpha: a });
  }

  // The real hint springs in on the 60.2 s beat (1.2 s after the pop).
  const hp = spring(lt - 1.2, { freq: 2.4, damping: 0.5 });
  const hintLines = cachedWrap(ctx, E.hint, { font: FAMILY.inter, size: BODY, maxWidth: pw - 28 });
  hintLines.forEach((ln, i) => {
    txt(ctx, ln, tx, BY + 166 + i * 36 + (1 - clamp(hp)) * 18, { font: FAMILY.inter, size: BODY, color: PALETTE.gold, alpha: clamp(hp * 1.5) });
  });
}

/** The fact in at most five lines (cached per fact). */
const factCache = new Map();
function factLines(ctx, fact) {
  let lines = factCache.get(fact);
  if (!lines) {
    lines = cachedWrap(ctx, fact, { font: FAMILY.inter, size: BODY, maxWidth: BW - 8 });
    if (lines.length > 5) {
      lines = lines.slice(0, 5);
      lines[4] = lines[4].replace(/\s*\S*$/, '') + '…';
    }
    factCache.set(fact, lines);
  }
  return lines;
}

/** Potato facts: the real fact, set in lines that rise in one after another, then a beat caret. */
export function heroFacts(ctx, lt, D) {
  const lines = factLines(ctx, D.fact);
  const lh = 40;
  lines.forEach((ln, i) => {
    const a = clamp((lt - 0.15 - i * 0.12) / 0.3);
    txt(ctx, ln, BX + 4, BY + 34 + i * lh + (1 - outCubic(a)) * 14, { font: FAMILY.inter, size: BODY, color: PALETTE.straw, alpha: a });
  });
  // A living caret after the last word, once the lines have landed. It blinks on the beat.
  const last = lines.length - 1;
  if (last >= 0 && lt > 0.15 + last * 0.12 + 0.3 && blink(lt)) {
    const w = measureText(ctx, lines[last], { font: FAMILY.inter, size: BODY }).width;
    ctx.save();
    ctx.fillStyle = PALETTE.gold;
    ctx.fillRect(BX + 4 + w + 8, BY + 34 + last * lh - 28, 4, 32);
    ctx.restore();
  }
}

/** draw potato: the real ASCII Spud. Each line appears in turn; the o spots are tinted skin. */
export function heroArt(ctx, lt, D) {
  const lines = D.artLines;
  const adv = ADV;
  const maxLen = lines.reduce((m, l) => Math.max(m, l.length), 0);
  const x0 = CW / 2 - (maxLen * adv) / 2;
  const lh = Math.min(26, (BH + 10) / Math.max(1, lines.length));
  lines.forEach((ln, row) => {
    const a = clamp((lt - 0.12 - row * 0.05) / 0.2);
    const y = BY + 22 + row * lh;
    // Same monospace grid: the spots are the o characters, everything else is straw.
    txt(ctx, ln.replace(/o/g, ' '), x0, y, { font: FAMILY.mono, size: MONO, color: PALETTE.straw, alpha: a });
    // Living detail: the spots glint in a slow wave across the potato.
    for (let col = 0; col < ln.length; col++) {
      if (ln[col] !== 'o') continue;
      const g = 0.5 + 0.5 * Math.sin(lt * 2.6 - row * 0.55 - col * 0.3);
      txt(ctx, 'o', x0 + col * adv, y, { font: FAMILY.mono, size: MONO, color: mix(PALETTE.skin, PALETTE.cream, 0.55 * g), alpha: a });
    }
  });
}
