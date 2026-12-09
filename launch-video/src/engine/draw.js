// 2D drawing helpers: rounded rects, text (with letter-spacing, shadows and per-letter
// kinetic control), gradients, soft shadows, badges and window chrome.
// All coordinates are in the 1920x1080 logical space of the frame (the layer canvas).

import { PALETTE, darken, withAlpha } from './color.js';
import { font, FAMILY } from './fonts.js';
import { W, H } from './timeline.js';

// ---- shapes ---------------------------------------------------------------------------

/** Append a rounded-rectangle sub-path. Radius is clamped to half the box. Does not fill. */
export function roundRectPath(ctx, x, y, w, h, r = 0) {
  const rr = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.moveTo(x + rr, y);
  ctx.lineTo(x + w - rr, y);
  ctx.arcTo(x + w, y, x + w, y + rr, rr);
  ctx.lineTo(x + w, y + h - rr);
  ctx.arcTo(x + w, y + h, x + w - rr, y + h, rr);
  ctx.lineTo(x + rr, y + h);
  ctx.arcTo(x, y + h, x, y + h - rr, rr);
  ctx.lineTo(x, y + rr);
  ctx.arcTo(x, y, x + rr, y, rr);
  ctx.closePath();
  return ctx;
}

/** Fill a rounded rect. `fill` defaults to the current fillStyle. */
export function fillRoundRect(ctx, x, y, w, h, r, fill) {
  ctx.beginPath();
  roundRectPath(ctx, x, y, w, h, r);
  if (fill !== undefined) ctx.fillStyle = fill;
  ctx.fill();
}

/** Stroke a rounded rect (stroke is centred on the edge). */
export function strokeRoundRect(ctx, x, y, w, h, r, stroke, lineWidth = 2) {
  ctx.beginPath();
  roundRectPath(ctx, x, y, w, h, r);
  if (stroke !== undefined) ctx.strokeStyle = stroke;
  ctx.lineWidth = lineWidth;
  ctx.stroke();
}

/** Clip subsequent drawing to a rounded rect. Wrap in ctx.save()/ctx.restore(). */
export function clipRoundRect(ctx, x, y, w, h, r) {
  ctx.beginPath();
  roundRectPath(ctx, x, y, w, h, r);
  ctx.clip();
}

/** A pill: a rounded rect whose radius is half its height. Optional stroke. */
export function pill(ctx, x, y, w, h, fill, stroke = null, lineWidth = 2) {
  fillRoundRect(ctx, x, y, w, h, h / 2, fill);
  if (stroke) strokeRoundRect(ctx, x, y, w, h, h / 2, stroke, lineWidth);
}

/** Filled circle. */
export function circle(ctx, x, y, r, fill) {
  ctx.beginPath();
  ctx.arc(x, y, Math.max(0, r), 0, Math.PI * 2);
  if (fill !== undefined) ctx.fillStyle = fill;
  ctx.fill();
}

/** Straight line segment. */
export function line(ctx, x1, y1, x2, y2, color, width = 2, cap = 'round') {
  ctx.beginPath();
  ctx.moveTo(x1, y1);
  ctx.lineTo(x2, y2);
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.lineCap = cap;
  ctx.stroke();
}

/** Fill the whole logical frame (or w x h) with a colour. */
export function fillBackground(ctx, color, w = W, h = H) {
  ctx.fillStyle = color;
  ctx.fillRect(0, 0, w, h);
}

/**
 * A translucent dark plate for callouts and captions. Pass `shadow: false` to skip the drop shadow.
 * Defaults to night at 82% opacity with a soft shadow.
 */
export function plate(ctx, x, y, w, h, opts = {}) {
  const { r = 24, color = withAlpha(PALETTE.night, 0.82), shadow = true } = opts;
  ctx.save();
  if (shadow) setShadow(ctx, { color: 'rgba(0,0,0,0.45)', blur: 36, dy: 14 });
  fillRoundRect(ctx, x, y, w, h, r, color);
  ctx.restore();
}

// ---- fonts and text -------------------------------------------------------------------

/** Set ctx.font from an alias and a size in px. */
export function setFont(ctx, alias, size) {
  ctx.font = font(alias, size);
}

/** Measure a single-line string. Returns {width, ascent, descent, height} in px. */
export function measureText(ctx, text, opts = {}) {
  const { font: fam = FAMILY.inter, size = 32, letterSpacing = 0 } = opts;
  ctx.save();
  ctx.font = font(fam, size);
  ctx.letterSpacing = `${letterSpacing}px`;
  const m = ctx.measureText(text);
  ctx.restore();
  const ascent = m.fontBoundingBoxAscent ?? size * 0.8;
  const descent = m.fontBoundingBoxDescent ?? size * 0.2;
  return { width: m.width, ascent, descent, height: ascent + descent };
}

/** Family used for emoji glyphs (system Noto Color Emoji, registered by name). */
export const EMOJI_FAMILY = 'Noto Color Emoji';
const EMOJI_RE = /\p{Extended_Pictographic}️?/u;

/** Split text into runs: {text, emoji: bool}. Emoji runs use EMOJI_FAMILY. */
export function splitEmoji(text) {
  const runs = [];
  let cur = '';
  let curEmoji = false;
  for (const ch of text) {
    const isE = EMOJI_RE.test(ch);
    if (isE !== curEmoji && cur) {
      runs.push({ text: cur, emoji: curEmoji });
      cur = '';
    }
    curEmoji = isE;
    cur += ch;
  }
  if (cur) runs.push({ text: cur, emoji: curEmoji });
  return runs;
}

/** True when the string contains at least one emoji. */
export const hasEmoji = (text) => EMOJI_RE.test(text);

/**
 * Draw one line of text.
 *   font (alias, default Inter), size (px), color, align ('left'|'center'|'right'),
 *   baseline (default 'alphabetic'), letterSpacing (px), alpha (0..1, multiplies globalAlpha),
 *   shadow ({color, blur, dx, dy} or null), stroke ({color, width} or null).
 * (x, y) is the anchor: x is the left/centre/right edge per align, y is the baseline
 * (or whatever `baseline` says). Emoji in the text are drawn with Noto Color Emoji.
 * Returns the advance width in px.
 */
export function drawText(ctx, text, x, y, opts = {}) {
  const {
    font: fam = FAMILY.inter,
    size = 32,
    color = PALETTE.cream,
    align = 'left',
    baseline = 'alphabetic',
    letterSpacing = 0,
    alpha = 1,
    shadow = null,
    stroke = null,
  } = opts;
  if (hasEmoji(text)) {
    return drawTextRuns(ctx, text, x, y, { ...opts, font: fam, size, color, align, baseline, letterSpacing, alpha, shadow, stroke });
  }
  ctx.save();
  ctx.font = font(fam, size);
  ctx.textBaseline = baseline;
  ctx.textAlign = 'left';
  ctx.letterSpacing = `${letterSpacing}px`;
  const width = ctx.measureText(text).width;
  // Letter-spacing is added after every glyph, the last one too: ignore it when aligning.
  const visible = width - letterSpacing;
  let x0 = x;
  if (align === 'center') x0 = x - visible / 2;
  else if (align === 'right') x0 = x - visible;
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  if (shadow) setShadow(ctx, shadow);
  if (stroke) {
    ctx.lineWidth = stroke.width;
    ctx.strokeStyle = stroke.color;
    ctx.lineJoin = 'round';
    ctx.strokeText(text, x0, y);
  }
  ctx.fillStyle = color;
  ctx.fillText(text, x0, y);
  ctx.restore();
  return width;
}

/** drawText for strings that contain emoji: each run gets its own font. */
function drawTextRuns(ctx, text, x, y, opts) {
  const { font: fam, size, color, align, baseline, letterSpacing, alpha, shadow, stroke } = opts;
  const runs = splitEmoji(text).map((r) => ({ ...r, fam: r.emoji ? EMOJI_FAMILY : fam }));
  ctx.save();
  ctx.textBaseline = baseline;
  ctx.textAlign = 'left';
  ctx.letterSpacing = `${letterSpacing}px`;
  let total = 0;
  for (const r of runs) {
    ctx.font = font(r.fam, size);
    r.w = ctx.measureText(r.text).width;
    total += r.w;
  }
  let x0 = x;
  if (align === 'center') x0 = x - total / 2;
  else if (align === 'right') x0 = x - total;
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  if (shadow) setShadow(ctx, shadow);
  let cx = x0;
  for (const r of runs) {
    ctx.font = font(r.fam, size);
    if (stroke) {
      ctx.lineWidth = stroke.width;
      ctx.strokeStyle = stroke.color;
      ctx.lineJoin = 'round';
      ctx.strokeText(r.text, cx, y);
    }
    ctx.fillStyle = r.emoji ? '#FFFFFF' : color;
    ctx.fillText(r.text, cx, y);
    cx += r.w;
  }
  ctx.restore();
  return total;
}

/**
 * Draw one emoji centred on (cx, cy) at `size` px (Noto Color Emoji). Returns the width.
 * Use it for the rare 🥔 that the CLI prints; prefer Spud for mascot moments.
 */
export function drawEmoji(ctx, ch, cx, cy, size = 96) {
  ctx.save();
  ctx.font = font(EMOJI_FAMILY, size);
  ctx.textAlign = 'left';
  ctx.textBaseline = 'alphabetic';
  const m = ctx.measureText(ch);
  const asc = m.fontBoundingBoxAscent ?? size * 0.95;
  const desc = m.fontBoundingBoxDescent ?? size * 0.25;
  ctx.fillText(ch, cx - m.width / 2, cy + (asc - desc) / 2);
  ctx.restore();
  return m.width;
}

/**
 * Per-letter layout with kerning. Returns {letters: [{ch, x, w}], total} where x is the
 * offset of the letter's origin from the start of the string and w its advance.
 */
export function layoutLetters(ctx, text, opts = {}) {
  const { font: fam = FAMILY.display, size = 120, letterSpacing = 0 } = opts;
  ctx.save();
  ctx.font = font(fam, size);
  ctx.letterSpacing = `${letterSpacing}px`;
  const chars = Array.from(text); // code-point safe
  const xs = [0];
  let acc = '';
  for (const ch of chars) {
    acc += ch;
    xs.push(ctx.measureText(acc).width);
  }
  ctx.restore();
  const letters = chars.map((ch, i) => ({ ch, x: xs[i], w: xs[i + 1] - xs[i] }));
  return { letters, total: xs[xs.length - 1] };
}

/**
 * Kinetic type. Calls `fn(ctx, meta)` once per letter, inside save/restore, with the
 * canvas translated so (0, 0) is that letter's baseline-left origin. The callback may
 * transform or change alpha/filter. The letter is then drawn at (0, 0) unless the
 * callback returns false.
 *
 * meta: { i, n, ch, text, x, y (absolute origin), w (advance), cx, cy (glyph centre
 *         relative to the origin), size, total (string width), font, color }
 *
 * Options: font, size, color, letterSpacing, align ('left'|'center'|'right'), baseline.
 * Returns the total advance width.
 *
 * Example: drawTextLetters(ctx, 'PotatoLang', 960, 600, (c, m) => {
 *   const s = spring(t - m.i * 2 / 60, { freq: 2.2, damping: 0.4 });
 *   c.globalAlpha = clamp(s * 2);
 *   c.translate(m.cx, m.cy); c.scale(s, s); c.translate(-m.cx, -m.cy);
 * }, { font: 'Display', size: 230, align: 'center' });
 */
export function drawTextLetters(ctx, text, x, y, fn, opts = {}) {
  const {
    font: fam = FAMILY.display,
    size = 120,
    color = PALETTE.gold,
    letterSpacing = 0,
    align = 'left',
    baseline = 'alphabetic',
  } = opts;
  const { letters, total } = layoutLetters(ctx, text, { font: fam, size, letterSpacing });
  const visible = total - letterSpacing;
  let x0 = x;
  if (align === 'center') x0 = x - visible / 2;
  else if (align === 'right') x0 = x - visible;
  const n = letters.length;
  const cy = -size * 0.36;
  for (let i = 0; i < n; i++) {
    const L = letters[i];
    const meta = {
      i,
      n,
      ch: L.ch,
      text,
      x: x0 + L.x,
      y,
      w: L.w,
      cx: L.w / 2,
      cy,
      size,
      total,
      font: fam,
      color,
    };
    ctx.save();
    ctx.font = font(fam, size);
    ctx.textBaseline = baseline;
    ctx.textAlign = 'left';
    ctx.letterSpacing = '0px';
    ctx.fillStyle = color;
    ctx.translate(meta.x, meta.y);
    const keep = fn(ctx, meta);
    if (keep !== false) ctx.fillText(L.ch, 0, 0);
    ctx.restore();
  }
  return total;
}

/** Word-wrap text to maxWidth. Returns an array of lines. Words longer than maxWidth are kept whole. */
export function wrapText(ctx, text, opts = {}) {
  const { font: fam = FAMILY.inter, size = 32, maxWidth = 800, letterSpacing = 0 } = opts;
  const words = text.split(/\s+/).filter(Boolean);
  const lines = [];
  let cur = '';
  for (const word of words) {
    const trial = cur ? `${cur} ${word}` : word;
    if (cur && measureText(ctx, trial, { font: fam, size, letterSpacing }).width > maxWidth) {
      lines.push(cur);
      cur = word;
    } else {
      cur = trial;
    }
  }
  if (cur) lines.push(cur);
  return lines;
}

/** Largest font size in [minSize, maxSize] whose width fits maxWidth (step of 1 px). */
export function fitFontSize(ctx, text, opts = {}) {
  const { font: fam = FAMILY.display, maxSize = 240, minSize = 12, maxWidth = 1600, letterSpacing = 0 } = opts;
  let lo = minSize;
  let hi = maxSize;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (measureText(ctx, text, { font: fam, size: mid, letterSpacing }).width <= maxWidth) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

// ---- shadows and gradients ------------------------------------------------------------

/** Set the shadow state. Units are device px (the layer is always 1920x1080, so that is logical px). */
export function setShadow(ctx, { color = 'rgba(0,0,0,0.5)', blur = 24, dx = 0, dy = 12 } = {}) {
  ctx.shadowColor = color;
  ctx.shadowBlur = blur;
  ctx.shadowOffsetX = dx;
  ctx.shadowOffsetY = dy;
}

/** Turn shadows off. */
export function clearShadow(ctx) {
  ctx.shadowColor = 'rgba(0,0,0,0)';
  ctx.shadowBlur = 0;
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = 0;
}

/** Soft drop shadow for the next draw calls (same as setShadow with softer defaults). */
export function softShadow(ctx, opts = {}) {
  setShadow(ctx, { color: 'rgba(0,0,0,0.55)', blur: 40, dx: 0, dy: 18, ...opts });
}

/** Run fn with a shadow applied, then restore the previous state. */
export function withShadow(ctx, shadowOpts, fn) {
  ctx.save();
  setShadow(ctx, shadowOpts);
  fn(ctx);
  ctx.restore();
}

/** Soft elliptical contact shadow on the ground (centre cx, cy; radii rx, ry). */
export function groundShadow(ctx, cx, cy, rx, ry, alpha = 0.4, color = PALETTE.night) {
  ctx.save();
  ctx.translate(cx, cy);
  ctx.scale(1, ry / rx);
  const g = ctx.createRadialGradient(0, 0, 0, 0, 0, rx);
  g.addColorStop(0, withAlpha(color, alpha));
  g.addColorStop(0.6, withAlpha(color, alpha * 0.6));
  g.addColorStop(1, withAlpha(color, 0));
  ctx.fillStyle = g;
  ctx.beginPath();
  ctx.arc(0, 0, rx, 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

/** Linear gradient. stops: array of colours (evenly spaced) or [[offset, colour], ...]. */
export function linearGradient(ctx, x0, y0, x1, y1, stops) {
  const g = ctx.createLinearGradient(x0, y0, x1, y1);
  addStops(g, stops);
  return g;
}

/** Radial gradient from (x, y, r0) to (x2, y2, r1). stops as in linearGradient. */
export function radialGradient(ctx, x, y, r0, r1, stops, x2 = x, y2 = y) {
  const g = ctx.createRadialGradient(x, y, r0, x2, y2, r1);
  addStops(g, stops);
  return g;
}

function addStops(g, stops) {
  if (typeof stops[0] === 'string') {
    stops.forEach((c, i) => g.addColorStop(stops.length === 1 ? 0 : i / (stops.length - 1), c));
  } else {
    for (const [o, c] of stops) g.addColorStop(o, c);
  }
}

// ---- badges, pills and window chrome --------------------------------------------------

/**
 * A stamp badge (e.g. "1.0 RUSSET") centred on (cx, cy). Rotation is in radians about the
 * centre. Returns {w, h} of the plate. Options: font (default Display), size (default 96),
 * color (text), bg (plate fill, default gold), border (colour, default ember), borderWidth,
 * radius, padX, padY, rotation, letterSpacing, shadow (default true).
 */
export function badge(ctx, text, cx, cy, opts = {}) {
  const {
    font: fam = FAMILY.display,
    size = 96,
    color = PALETTE.bark,
    bg = PALETTE.gold,
    border = PALETTE.ember,
    borderWidth = 8,
    radius = 24,
    padX = 40,
    padY = 18,
    rotation = 0,
    letterSpacing = 0,
    shadow = true,
  } = opts;
  const m = measureText(ctx, text, { font: fam, size, letterSpacing });
  const w = m.width + padX * 2;
  const h = m.height + padY * 2;
  ctx.save();
  ctx.translate(cx, cy);
  ctx.rotate(rotation);
  if (shadow) setShadow(ctx, { color: 'rgba(0,0,0,0.5)', blur: 30, dy: 12 });
  fillRoundRect(ctx, -w / 2, -h / 2, w, h, radius, bg);
  clearShadow(ctx);
  if (border && borderWidth > 0) strokeRoundRect(ctx, -w / 2 + borderWidth / 2, -h / 2 + borderWidth / 2, w - borderWidth, h - borderWidth, Math.max(0, radius - borderWidth / 2), border, borderWidth);
  drawText(ctx, text, 0, m.ascent - m.height / 2 , {
    font: fam,
    size,
    color,
    align: 'center',
    letterSpacing,
  });
  ctx.restore();
  return { w, h };
}

/**
 * Window chrome for editor and terminal panels: a rounded panel with a dark title bar,
 * three macOS-style dots and a file-name tab. Returns the content rect below the bar:
 * {x, y, w, h, barH}. Clip to the panel with clipRoundRect if you draw past the edges.
 */
export function windowChrome(ctx, opts = {}) {
  const {
    x,
    y,
    w,
    h,
    title = '',
    radius = 28,
    bg = PALETTE.loam,
    barColor = darken(PALETTE.loam, 0.3),
    dots = [PALETTE.blush, PALETTE.gold, PALETTE.leaf],
    dotR = 9,
    barH = 56,
    tab = true,
    titleFont = FAMILY.mono,
    titleSize = 24,
    titleColor = PALETTE.straw,
  } = opts;
  ctx.save();
  if (radius > 0) {
    ctx.beginPath();
    roundRectPath(ctx, x, y, w, h, radius);
    ctx.clip();
  }
  ctx.fillStyle = bg;
  ctx.fillRect(x, y, w, h);
  ctx.fillStyle = barColor;
  ctx.fillRect(x, y, w, barH);
  dots.forEach((c, i) => circle(ctx, x + 30 + i * 26, y + barH / 2, dotR, c));
  if (tab && title) {
    const m = measureText(ctx, title, { font: titleFont, size: titleSize });
    const tw = m.width + 56;
    const tx = x + 30 + dots.length * 26 + 14;
    fillRoundRect(ctx, tx, y + 12, tw, barH - 12, 14, bg);
    drawText(ctx, title, tx + 28, y + barH / 2 + (m.ascent - m.descent) / 2, {
      font: titleFont,
      size: titleSize,
      color: titleColor,
    });
  } else if (title) {
    drawText(ctx, title, x + w / 2, y + barH / 2 + titleSize * 0.35, {
      font: titleFont,
      size: titleSize,
      color: titleColor,
      align: 'center',
    });
  }
  ctx.restore();
  return { x, y: y + barH, w, h: h - barH, barH };
}
