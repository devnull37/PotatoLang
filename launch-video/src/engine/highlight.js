// Syntax highlighting for code on screen. Each tokenizer returns tokens whose texts
// concatenate back to the exact input line, so monospace columns stay exact.
//
//   highlightLines('potato', lines) -> [[{text, color, type}, ...], ...]   one array per line
//   tokenizeLine(lang, line, state) -> {tokens, state}                      low-level, stateful
//
// Languages: 'potato' (aliases: ptl, potatolang), 'rust' (rs), 'js' (javascript, node, ts),
// 'python' (py), 'asm' (x86, x86-64, nasm, gas, intel).
// Token types: kw str num comment fn literal ident punct type reg label interp directive plain.

import { SYNTAX } from './color.js';

export const TOKEN_COLORS = Object.freeze({
  kw: SYNTAX.kw,
  str: SYNTAX.str,
  num: SYNTAX.num,
  comment: SYNTAX.comment,
  fn: SYNTAX.fn,
  literal: SYNTAX.literal,
  ident: SYNTAX.ident,
  punct: SYNTAX.punct,
  type: SYNTAX.type,
  reg: SYNTAX.reg,
  label: SYNTAX.label,
  interp: SYNTAX.interp,
  directive: SYNTAX.literal,
  plain: SYNTAX.ident,
});

export const LANG_ALIASES = Object.freeze({
  potato: 'potato',
  ptl: 'potato',
  potatolang: 'potato',
  rust: 'rust',
  rs: 'rust',
  js: 'js',
  javascript: 'js',
  node: 'js',
  ts: 'js',
  python: 'python',
  py: 'python',
  asm: 'asm',
  x86: 'asm',
  'x86-64': 'asm',
  nasm: 'asm',
  gas: 'asm',
  intel: 'asm',
});

// ---- word lists -----------------------------------------------------------------------

/** PotatoLang keywords and statement words (from lexer.rs / parser.rs / LANGUAGE.md). */
export const POTATO_KEYWORDS = new Set(
  (
    'say print yell whisper write new var set to add subtract from remove if otherwise else ' +
    'while loop do forever repeat times count by for each in func give back return end endfunc ' +
    'endif endwhile endloop endrepeat endcount endfor call with ask into as number stop break ' +
    'skip continue and or not is then quit_loop clear screen draw potato sleep nap exit goodbye ' +
    'console con terminal seconds second minutes minute milliseconds millisecond ms secs sec'
  ).split(' ')
);
/** Words that are values. */
export const POTATO_LITERALS = new Set(['true', 'false', 'yes', 'no', 'nothing']);
/** Type words used after `in con x` / `ask ... as`. */
export const POTATO_TYPES = new Set(['int', 'float', 'str', 'text']);
/** Built-in functions (builtins.rs, the Pantry). */
export const POTATO_BUILTINS = new Set(
  (
    'length len upper lower trim split join contains replace starts_with ends_with chars index_of ' +
    'slice number int float text round floor ceil abs sqrt min max random time range sort reverse ' +
    'copy pop pick shuffle sum type_of potato potato_fact mash chips peel spud'
  ).split(' ')
);

export const RUST_KEYWORDS = new Set(
  'as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type unsafe use where while'.split(' ')
);
export const RUST_LITERALS = new Set(['true', 'false']);
export const RUST_TYPES = new Set(
  'i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 bool char str String Vec Option Result Box Some None Ok Err'.split(' ')
);

export const JS_KEYWORDS = new Set(
  'break case catch class const continue debugger default delete do else export extends finally for function if import in instanceof let new return super switch this throw try typeof var void while with yield async await of static get set'.split(' ')
);
export const JS_LITERALS = new Set(['true', 'false', 'null', 'undefined', 'NaN', 'Infinity']);
export const JS_GLOBALS = new Set(
  'console Math JSON Object Array String Number Boolean Promise Map Set Date process require BigInt Symbol Error'.split(' ')
);

export const PY_KEYWORDS = new Set(
  'and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield'.split(' ')
);
export const PY_LITERALS = new Set(['True', 'False', 'None']);
export const PY_BUILTINS = new Set(
  'print len range int str float list dict set tuple bool sum min max abs sorted enumerate zip map filter open type isinstance input round'.split(' ')
);

export const ASM_DIRECTIVE = /^\.[A-Za-z_][\w.]*/;
const ASM_REG =
  /^(?:r(?:ax|bx|cx|dx|si|di|bp|sp|ip|flags)|r(?:8|9|1[0-5])[dwb]?|e(?:ax|bx|cx|dx|si|di|bp|sp|ip|flags)|[abcd][xlh]|[sd]il|[sd]i|[bs]pl|[bs]p|[abcd]l|[abcd]h|[cdefgs]s|xmm\d+|ymm\d+|zmm\d+|st\d?)(?![\w.])/i;
const ASM_SIZE = /^(?:byte|word|dword|qword|tbyte|xmmword|ptr|offset|short|near|far|rel|abs)(?![\w.])/i;
const ASM_MNEMONIC_CALLS = /^(?:call|jmp|j[a-z]+|loop[a-z]*)$/i;

// ---- scanner helpers ------------------------------------------------------------------

const isIdStart = (c) => /[A-Za-z_]/.test(c);
const isIdChar = (c) => /[A-Za-z0-9_]/.test(c);
const isDigit = (c) => /[0-9]/.test(c);
const isSpace = (c) => c === ' ' || c === '\t';

/** Next non-space character at or after j, or '' at end of line. */
function nextChar(src, j) {
  let k = j;
  while (k < src.length && isSpace(src[k])) k++;
  return src[k] ?? '';
}

/** Scan a number starting at i. Returns its length (0 if none). */
function numberLen(src, i) {
  const m = /^(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?[nNjJ]?|\.\d+)/.exec(src.slice(i));
  return m ? m[0].length : 0;
}

/** Scan a double-quoted string starting at i (src[i] === '"'). Returns end index (exclusive). */
function dqEnd(src, i) {
  let j = i + 1;
  while (j < src.length) {
    if (src[j] === '\\') j += 2;
    else if (src[j] === '"') return j + 1;
    else j++;
  }
  return src.length;
}

/** Push token, merging with the previous token when the type matches. */
function push(out, text, type) {
  if (!text) return;
  const last = out[out.length - 1];
  if (last && last.type === type) last.text += text;
  else out.push({ text, type, color: TOKEN_COLORS[type] ?? TOKEN_COLORS.plain });
}

// ---- PotatoLang -----------------------------------------------------------------------

/**
 * Highlight the inside of a {interpolation} in a potato string. Returns the new index after
 * the closing brace. Tokens go into `out`.
 */
function potatoInterp(src, i, out) {
  // src[i] === '{'
  push(out, '{', 'interp');
  let depth = 1;
  let j = i + 1;
  let start = j;
  let inStr = false;
  while (j < src.length && depth > 0) {
    const c = src[j];
    if (inStr) {
      if (c === '\\' && src[j + 1] === '"') j += 1;
      else if (c === '"') inStr = false;
    } else if (c === '"') inStr = true;
    else if (c === '{') depth++;
    else if (c === '}') {
      depth--;
      if (depth === 0) break;
    }
    j++;
  }
  const code = src.slice(start, j);
  const sub = scanPotato(code, { inInterp: true });
  for (const t of sub) push(out, t.text, t.type);
  if (j < src.length) {
    push(out, '}', 'interp');
    return j + 1;
  }
  return j;
}

function scanPotato(src, opts = {}) {
  const out = [];
  let i = 0;
  let prevWord = '';
  const n = src.length;
  while (i < n) {
    const c = src[i];
    if (isSpace(c)) {
      push(out, c, 'plain');
      i++;
      continue;
    }
    if (!opts.inInterp && (c === '#' || (c === '/' && src[i + 1] === '/'))) {
      push(out, src.slice(i), 'comment');
      break;
    }
    if (c === '"') {
      // Walk the string, colouring escapes, text, and {interpolations}.
      push(out, '"', 'str');
      let j = i + 1;
      while (j < n && src[j] !== '"') {
        if (src[j] === '\\' && j + 1 < n) {
          push(out, src.slice(j, j + 2), 'literal');
          j += 2;
        } else if (src[j] === '{' && src[j + 1] !== '{') {
          j = potatoInterp(src, j, out);
        } else if ((src[j] === '{' || src[j] === '}') && src[j + 1] === src[j]) {
          push(out, src.slice(j, j + 2), 'str');
          j += 2;
        } else {
          push(out, src[j], 'str');
          j++;
        }
      }
      if (j < n) {
        push(out, '"', 'str');
        j++;
      }
      i = j;
      prevWord = '';
      continue;
    }
    if (c === "'") {
      const close = src.indexOf("'", i + 1);
      const end = close === -1 ? n : close + 1;
      push(out, src.slice(i, end), 'str');
      i = end;
      continue;
    }
    if (isDigit(c)) {
      const len = numberLen(src, i);
      push(out, src.slice(i, i + len), 'num');
      i += len;
      prevWord = '';
      continue;
    }
    if (isIdStart(c)) {
      let j = i + 1;
      while (j < n && isIdChar(src[j])) j++;
      const word = src.slice(i, j);
      const after = nextChar(src, j);
      let type;
      if (word === 'potato' && after === '(') type = 'fn';
      else if (POTATO_LITERALS.has(word)) type = 'literal';
      else if (after === '(' && (POTATO_BUILTINS.has(word) || !POTATO_KEYWORDS.has(word))) type = 'fn';
      else if (prevWord === 'func' || prevWord === 'call') type = 'fn';
      else if (POTATO_BUILTINS.has(word) && nextWordIs(src, j, 'of')) type = 'fn';
      else if (POTATO_TYPES.has(word) && !POTATO_KEYWORDS.has(word)) type = 'type';
      else if (POTATO_KEYWORDS.has(word)) type = 'kw';
      else type = 'ident';
      push(out, word, type);
      prevWord = word;
      i = j;
      continue;
    }
    const two = src.slice(i, i + 2);
    if (['==', '!=', '<=', '>=', '+=', '-=', '*=', '/=', '&&', '||'].includes(two)) {
      push(out, two, 'punct');
      i += 2;
      continue;
    }
    if ('+-*/%^=<>!()[],{}'.includes(c)) {
      push(out, c, 'punct');
      i++;
      continue;
    }
    push(out, c, 'plain');
    i++;
  }
  return out;
}

function nextWordIs(src, j, word) {
  const m = /^\s+([A-Za-z_]\w*)/.exec(src.slice(j));
  return !!m && m[1] === word;
}

// ---- Rust -----------------------------------------------------------------------------

function scanRust(src, state) {
  const out = [];
  let i = 0;
  const n = src.length;
  if (state.inBlock) {
    const end = src.indexOf('*/', i);
    if (end === -1) {
      push(out, src, 'comment');
      return out;
    }
    push(out, src.slice(0, end + 2), 'comment');
    i = end + 2;
    state.inBlock = false;
  }
  while (i < n) {
    const c = src[i];
    if (isSpace(c)) {
      push(out, c, 'plain');
      i++;
    } else if (c === '/' && src[i + 1] === '/') {
      push(out, src.slice(i), 'comment');
      break;
    } else if (c === '/' && src[i + 1] === '*') {
      const end = src.indexOf('*/', i + 2);
      if (end === -1) {
        push(out, src.slice(i), 'comment');
        state.inBlock = true;
        break;
      }
      push(out, src.slice(i, end + 2), 'comment');
      i = end + 2;
    } else if (c === '#' && (src[i + 1] === '[' || (src[i + 1] === '!' && src[i + 2] === '['))) {
      const end = src.indexOf(']', i);
      const e = end === -1 ? n : end + 1;
      push(out, src.slice(i, e), 'literal');
      i = e;
    } else if (c === '"') {
      const e = dqEnd(src, i);
      push(out, src.slice(i, e), 'str');
      i = e;
    } else if (c === "'") {
      const m = /^'(?:\\.[^']*|[^\\'])'/.exec(src.slice(i));
      if (m) {
        push(out, m[0], 'str');
        i += m[0].length;
      } else {
        const lt = /^'[A-Za-z_]\w*/.exec(src.slice(i));
        const len = lt ? lt[0].length : 1;
        push(out, src.slice(i, i + len), 'literal');
        i += len;
      }
    } else if (isDigit(c)) {
      const m = /^(?:0[xob][0-9a-fA-F_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)(?:[iuf](?:8|16|32|64|128|size))?/.exec(src.slice(i));
      const len = m ? m[0].length : 1;
      push(out, src.slice(i, i + len), 'num');
      i += len;
    } else if (isIdStart(c)) {
      let j = i + 1;
      while (j < n && isIdChar(src[j])) j++;
      const word = src.slice(i, j);
      const after = src[j];
      let type;
      if (RUST_LITERALS.has(word)) type = 'literal';
      else if (RUST_KEYWORDS.has(word)) type = 'kw';
      else if (RUST_TYPES.has(word)) type = 'type';
      else if (after === '!' || nextChar(src, j) === '(') type = 'fn';
      else if (/^[A-Z]/.test(word)) type = 'type';
      else type = 'ident';
      push(out, word, type);
      i = j;
    } else {
      const two = src.slice(i, i + 2);
      if (['->', '=>', '::', '==', '!=', '<=', '>=', '&&', '||', '+=', '-=', '*=', '/=', '..'].includes(two)) {
        push(out, two, 'punct');
        i += 2;
      } else {
        push(out, c, /[-+*/%^=<>!&|()[\]{},;:.?]/.test(c) ? 'punct' : 'plain');
        i++;
      }
    }
  }
  return out;
}

// ---- JavaScript -----------------------------------------------------------------------

function scanJs(src, state) {
  const out = [];
  let i = 0;
  const n = src.length;
  if (state.inBlock) {
    const end = src.indexOf('*/', i);
    if (end === -1) {
      push(out, src, 'comment');
      return out;
    }
    push(out, src.slice(0, end + 2), 'comment');
    i = end + 2;
    state.inBlock = false;
  }
  while (i < n) {
    const c = src[i];
    if (isSpace(c)) {
      push(out, c, 'plain');
      i++;
    } else if (c === '/' && src[i + 1] === '/') {
      push(out, src.slice(i), 'comment');
      break;
    } else if (c === '/' && src[i + 1] === '*') {
      const end = src.indexOf('*/', i + 2);
      if (end === -1) {
        push(out, src.slice(i), 'comment');
        state.inBlock = true;
        break;
      }
      push(out, src.slice(i, end + 2), 'comment');
      i = end + 2;
    } else if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < n && src[j] !== c) j += src[j] === '\\' ? 2 : 1;
      const e = Math.min(n, j + 1);
      push(out, src.slice(i, e), 'str');
      i = e;
    } else if (c === '`') {
      let j = i + 1;
      while (j < n && src[j] !== '`') j += src[j] === '\\' ? 2 : 1;
      const e = Math.min(n, j + 1);
      push(out, src.slice(i, e), 'str');
      i = e;
    } else if (isDigit(c)) {
      const len = numberLen(src, i);
      push(out, src.slice(i, i + len), 'num');
      i += len;
    } else if (isIdStart(c) || c === '$') {
      let j = i + 1;
      while (j < n && (isIdChar(src[j]) || src[j] === '$')) j++;
      const word = src.slice(i, j);
      let type;
      if (JS_LITERALS.has(word)) type = 'literal';
      else if (JS_KEYWORDS.has(word)) type = 'kw';
      else if (JS_GLOBALS.has(word)) type = 'type';
      else if (nextChar(src, j) === '(') type = 'fn';
      else type = 'ident';
      push(out, word, type);
      i = j;
    } else {
      const three = src.slice(i, i + 3);
      const two = src.slice(i, i + 2);
      if (['===', '!==', '**=', '...'].includes(three)) {
        push(out, three, 'punct');
        i += 3;
      } else if (['=>', '==', '!=', '<=', '>=', '&&', '||', '??', '?.', '++', '--', '+=', '-=', '*=', '/=', '**'].includes(two)) {
        push(out, two, 'punct');
        i += 2;
      } else {
        push(out, c, /[-+*/%^=<>!&|()[\]{},;:.?~]/.test(c) ? 'punct' : 'plain');
        i++;
      }
    }
  }
  return out;
}

// ---- Python ---------------------------------------------------------------------------

function scanPython(src, state) {
  const out = [];
  let i = 0;
  const n = src.length;
  let prevWord = '';
  while (i < n) {
    const c = src[i];
    if (isSpace(c)) {
      push(out, c, 'plain');
      i++;
    } else if (c === '#') {
      push(out, src.slice(i), 'comment');
      break;
    } else if (c === '@' && (i === 0 || /^\s*$/.test(src.slice(0, i)))) {
      const m = /^@[\w.]+/.exec(src.slice(i));
      push(out, m[0], 'literal');
      i += m[0].length;
    } else if (/[rbfuRBFU]/.test(c) && /^[rbfuRBFU]{0,2}['"]/.test(src.slice(i, i + 3))) {
      const pre = /^[rbfuRBFU]{0,2}/.exec(src.slice(i))[0];
      const q = src[i + pre.length];
      let j = i + pre.length + 1;
      while (j < n && src[j] !== q) j += src[j] === '\\' ? 2 : 1;
      const e = Math.min(n, j + 1);
      push(out, src.slice(i, e), 'str');
      i = e;
    } else if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < n && src[j] !== c) j += src[j] === '\\' ? 2 : 1;
      const e = Math.min(n, j + 1);
      push(out, src.slice(i, e), 'str');
      i = e;
    } else if (isDigit(c)) {
      const m = /^(?:0[xXoObB][0-9a-fA-F_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?j?)/.exec(src.slice(i));
      const len = m ? m[0].length : 1;
      push(out, src.slice(i, i + len), 'num');
      i += len;
    } else if (isIdStart(c)) {
      let j = i + 1;
      while (j < n && isIdChar(src[j])) j++;
      const word = src.slice(i, j);
      const after = nextChar(src, j);
      let type;
      if (PY_LITERALS.has(word)) type = 'literal';
      else if (PY_KEYWORDS.has(word)) type = 'kw';
      else if (prevWord === 'def') type = 'fn';
      else if (prevWord === 'class') type = 'type';
      else if (after === '(' && PY_BUILTINS.has(word)) type = 'fn';
      else if (PY_BUILTINS.has(word)) type = 'type';
      else if (after === '(') type = 'fn';
      else type = 'ident';
      push(out, word, type);
      prevWord = word;
      i = j;
      continue;
    } else {
      const two = src.slice(i, i + 2);
      if (['**', '//', '==', '!=', '<=', '>=', '+=', '-=', '*=', '/=', '->', ':=', '<<', '>>'].includes(two)) {
        push(out, two, 'punct');
        i += 2;
      } else {
        push(out, c, /[-+*/%^=<>!&|()[\]{},:.@~]/.test(c) ? 'punct' : 'plain');
        i++;
      }
    }
    prevWord = '';
  }
  return out;
}

// ---- x86-64 assembly (GNU as, Intel syntax) -------------------------------------------

function scanAsm(src, state) {
  const out = [];
  const n = src.length;
  let i = 0;
  // Leading label "name:" on the line.
  const lab = /^(\s*)([A-Za-z_.$][\w.$]*)(:)/.exec(src);
  if (lab) {
    push(out, lab[1], 'plain');
    push(out, lab[2], 'label');
    push(out, lab[3], 'punct');
    i = lab[0].length;
  }
  let sawMnemonic = false;
  while (i < n) {
    const c = src[i];
    if (isSpace(c)) {
      push(out, c, 'plain');
      i++;
    } else if (c === '#' || c === ';' || (c === '/' && src[i + 1] === '/')) {
      push(out, src.slice(i), 'comment');
      break;
    } else if (c === '"') {
      const e = dqEnd(src, i);
      push(out, src.slice(i, e), 'str');
      i = e;
    } else if (c === "'") {
      const m = /^'(?:\\.|[^'\\])'/.exec(src.slice(i));
      const len = m ? m[0].length : 1;
      push(out, src.slice(i, i + len), 'str');
      i += len;
    } else if (isDigit(c) || (c === '-' && isDigit(src[i + 1] ?? ''))) {
      const m = /^-?(?:0[xX][0-9a-fA-F]+|0[bB][01]+|\d+)/.exec(src.slice(i));
      const len = m ? m[0].length : 1;
      push(out, src.slice(i, i + len), 'num');
      i += len;
    } else if (c === '%' || c === '$') {
      // AT&T-style register or immediate; highlight the name.
      const m = /^[%$][A-Za-z_][\w]*/.exec(src.slice(i));
      const len = m ? m[0].length : 1;
      push(out, src.slice(i, i + len), 'reg');
      i += len;
    } else if (isIdStart(c) || c === '.') {
      const rest = src.slice(i);
      const dir = ASM_DIRECTIVE.exec(rest);
      const word = /^[A-Za-z_.$][\w.$]*/.exec(rest)[0];
      let type;
      if (dir && !sawMnemonic) {
        type = 'directive';
        sawMnemonic = true; // the rest of a directive line is operands, not mnemonics
      } else if (ASM_REG.test(rest)) {
        type = 'reg';
      } else if (ASM_SIZE.test(rest)) {
        type = 'type';
      } else if (!sawMnemonic) {
        type = 'kw';
        sawMnemonic = true;
      } else if (ASM_MNEMONIC_CALLS.test(word)) {
        type = 'label';
      } else {
        type = 'ident';
      }
      push(out, word, type);
      i += word.length;
    } else if (c === '.') {
      push(out, c, 'directive');
      i++;
    } else if ('[]+*,:()-<>='.includes(c)) {
      push(out, c, 'punct');
      i++;
    } else {
      push(out, c, 'plain');
      i++;
    }
  }
  return out;
}

// ---- dispatch -------------------------------------------------------------------------

const SCANNERS = {
  potato: (src) => scanPotato(src),
  rust: scanRust,
  js: scanJs,
  python: scanPython,
  asm: scanAsm,
};

/** Resolve a language name or alias. Unknown names fall back to 'potato'. */
export function resolveLang(lang = 'potato') {
  return LANG_ALIASES[String(lang).toLowerCase()] ?? 'potato';
}

/**
 * Tokenize one line. `state` carries multi-line comment state between lines; pass the same
 * object for successive lines (it is mutated and returned as `state`).
 */
export function tokenizeLine(lang, line, state = {}) {
  const L = resolveLang(lang);
  const tokens = SCANNERS[L](line, state);
  return { tokens, state };
}

/**
 * Highlight an array of lines. Returns one token array per line:
 *   [[{text, color, type}, ...], ...]
 * Concatenating each line's token texts gives back the original line exactly.
 */
export function highlightLines(lang, lines) {
  const L = resolveLang(lang);
  const state = {};
  return lines.map((line) => {
    if (L === 'potato' && isPotatoCommentLine(line)) {
      return [{ text: line, type: 'comment', color: TOKEN_COLORS.comment }];
    }
    return SCANNERS[L](line, state);
  });
}

/** Highlight a block of text (split on \n). */
export function highlight(lang, text) {
  return highlightLines(lang, text.split('\n'));
}

/** Whole-line comments in PotatoLang: '#...', '//...', 'btw ...' or a blank line. */
export function isPotatoCommentLine(line) {
  const t = line.trim();
  return t.startsWith('#') || t.startsWith('//') || t === 'btw' || t.startsWith('btw ');
}
