// Colour helpers and the BRIEF palette (docs/style.css). Hex strings everywhere.

/** Palette tokens from BRIEF section 4. Use these names, never raw hex in scenes. */
export const PALETTE = Object.freeze({
  night: '#140D08', // deepest background
  soil: '#1E150E', // main dark background
  loam: '#2B1D12', // panels / terminal on dark
  bark: '#3B2A1A', // ink on light scenes
  cream: '#FFF4E0', // light background / ink on dark
  paper: '#FFFBF2', // light panels
  straw: '#F7E8C8', // light secondary
  gold: '#E8B945', // THE accent: titles, highlights, cursor
  amber: '#F2C46D', // terminal text, numbers
  ember: '#C8861F', // deep accent, gold shadows
  leaf: '#7DBA4A', // success
  leafDeep: '#4E7F2E', // Spud's sprout stroke, deep green
  blush: '#E98A6B', // errors, Spud's cheeks
  coral: '#F08A6C', // error alternative
  skin: '#D9A55B', // Spud's body
  lilac: '#C9A8F0', // function names in code
  // Spud details (from docs/spud.svg)
  spudStroke: '#7A4E24',
  spudEye: '#3B2A1A',
  spudSpot: '#A8703A',
  spudShine: '#F0CB8A',
  spudLeafLight: '#8FCB5A',
  // CRT assembly look
  crt: '#0B0805',
  phosphor: '#FFB000',
});

/** Syntax colours on dark backgrounds (BRIEF section 4), plus a few extra token types. */
export const SYNTAX = Object.freeze({
  kw: '#F0A06A', // keywords
  str: '#A8D58A', // strings
  num: '#F2C46D', // numbers
  comment: '#8C7A66', // comments
  fn: '#C9A8F0', // function names (lilac)
  literal: '#F28C6B', // true/false/nothing, decorators, directives
  ident: '#FFF4E0', // plain identifiers and text
  punct: '#CDB89A', // operators and punctuation
  type: '#8FD3C8', // type names (Rust/JS/Python builtins)
  reg: '#C9A8F0', // asm registers (same family as fn)
  label: '#E8B945', // asm labels (gold)
  interp: '#E8B945', // {interpolation} braces inside potato strings
});

/** '#rgb' / '#rrggbb' -> [r, g, b] in 0..255. */
export function hexToRgb(hex) {
  let h = hex.replace('#', '');
  if (h.length === 3) h = h.split('').map((c) => c + c).join('');
  const n = parseInt(h.slice(0, 6), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** [r, g, b] (0..255, rounded and clamped) -> '#rrggbb'. */
export function rgbToHex([r, g, b]) {
  const c = (v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0');
  return `#${c(r)}${c(g)}${c(b)}`;
}

/** Linear sRGB mix of two hex colours. t=0 gives a, t=1 gives b. Returns '#rrggbb'. */
export function mix(a, b, t) {
  const A = hexToRgb(a);
  const B = hexToRgb(b);
  return rgbToHex([A[0] + (B[0] - A[0]) * t, A[1] + (B[1] - A[1]) * t, A[2] + (B[2] - A[2]) * t]);
}

/** Hex colour with alpha -> 'rgba(r, g, b, a)' string, usable as fillStyle. */
export function withAlpha(hex, a) {
  const [r, g, b] = hexToRgb(hex);
  return `rgba(${r}, ${g}, ${b}, ${Math.max(0, Math.min(1, a))})`;
}

/** Alias of withAlpha. */
export const rgba = withAlpha;

/** Move a colour toward white by t (0..1). */
export const lighten = (hex, t) => mix(hex, '#FFFFFF', t);
/** Move a colour toward black by t (0..1). */
export const darken = (hex, t) => mix(hex, '#000000', t);
