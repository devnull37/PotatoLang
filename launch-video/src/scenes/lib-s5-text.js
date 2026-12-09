// Text helpers for scene 5 (s5-bake): make real program text safe for the monospace renderers,
// wrap long lines, lay out token rows for the CRT, and format numbers. Pure and deterministic.

import { highlightLines } from '../engine/highlight.js';

/**
 * Make one line safe for drawCodeBlock / drawTerminal: tabs become 4 spaces, astral characters
 * (emoji such as the 🥔 in the asm banner) are dropped because they break column maths, other
 * non-ASCII becomes '?', control characters go, and trailing spaces are trimmed.
 */
export function sanitize(line) {
  let out = '';
  for (const ch of String(line)) {
    const cp = ch.codePointAt(0);
    if (cp === 9) out += '    ';
    else if (cp === 0xfe0f || cp === 0x200d) continue; // emoji selector and joiner
    else if (cp > 0xffff) continue; // astral (emoji)
    else if (cp < 32 || cp === 127) continue;
    else if (cp > 126) out += '?';
    else out += ch;
  }
  return out.replace(/\s+$/, '');
}

/**
 * Word-wrap one plain line to `cols` characters. A comment continues with "#   " and code with
 * the same indent, so a wrapped line still reads as one thing. Returns an array of lines.
 */
export function wrapPlain(line, cols) {
  if (line.length <= cols) return [line];
  const lead = line.match(/^ */)[0];
  const isComment = /^\s*#/.test(line);
  const cont = isComment ? `${lead}#   ` : `${lead}    `;
  const words = line.trim().split(' ').filter(Boolean);
  const rows = [];
  let cur = lead + words[0];
  for (const w of words.slice(1)) {
    if (cur.length + 1 + w.length <= cols) {
      cur += ` ${w}`;
    } else {
      rows.push(cur);
      cur = cont + w;
    }
  }
  rows.push(cur);
  return rows;
}

/**
 * Lay out one line of CLI output for the terminal panel. A leading emoji (the potato) keeps its
 * own cell, and the words start at column `textCol`, so the emoji never touches the text. A
 * parenthesised remark (" (...") starts a new row when the clause before it fits, so
 * "(13744 bytes, ...)" stays together. Anything else that is too long is word-wrapped.
 * Returns [{emoji, col, text}]: emoji is set on the first row only, col is the text column
 * (0 for a line without an emoji), and text has no leading emoji. A short line comes back
 * unchanged, so its spacing is kept.
 */
export function wrapCli(line, cols, textCol = 3) {
  const m = /^(\p{Extended_Pictographic}️?)\s*/u.exec(line);
  const emoji = m ? m[1] : '';
  const col = m ? textCol : 0;
  const body = m ? line.slice(m[0].length) : line;
  const room = cols - col;
  if (body.length <= room) return [{ emoji, col, text: body }];
  const k = body.indexOf(' (');
  const clauses = k > 0 && k <= room ? [body.slice(0, k), body.slice(k + 1)] : [body];
  const rows = [];
  for (const clause of clauses) {
    let cur = null;
    for (const w of clause.split(' ')) {
      if (cur === null) cur = w;
      else if (cur.length + 1 + w.length <= room) cur += ` ${w}`;
      else {
        rows.push(cur);
        cur = w;
      }
    }
    if (cur !== null) rows.push(cur);
  }
  return rows.map((text, i) => ({ emoji: i === 0 ? emoji : '', col, text }));
}

/** First index whose line matches `re`, or `fallback` when none does. */
export function findLine(lines, re, fallback = 0) {
  const i = lines.findIndex((l) => re.test(l));
  return i < 0 ? fallback : i;
}

/** `n` lines starting at the first line that matches `re` (the line itself is the first row). */
export function sliceFrom(lines, re, n) {
  const i = findLine(lines, re, 0);
  return lines.slice(i, i + n);
}

/** Thousands separators, no locale dependence: 12345 -> "12,345". */
export function fmtInt(n) {
  return String(Math.round(n)).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
}

/**
 * Lay out syntax-highlighted lines as display rows that fit `cols` columns. Each row is
 * {segs: [{text, type}]} with adjacent characters of one token type merged. Wrapped rows start
 * with `contIndent`. Returns {rows, firstRowOf} where firstRowOf[i] is the row index of source
 * line i, so a scroll can start at a known line.
 */
export function buildCodeRows(rawLines, lang, cols, contIndent = '      ') {
  const toks = highlightLines(lang, rawLines);
  const rows = [];
  const firstRowOf = new Array(rawLines.length);
  for (let i = 0; i < rawLines.length; i++) {
    firstRowOf[i] = rows.length;
    const chars = [];
    for (const tk of toks[i] ?? []) for (const ch of tk.text) chars.push([ch, tk.type]);
    if (chars.length === 0) {
      rows.push({ segs: [] });
      continue;
    }
    let pos = 0;
    let cont = false;
    while (pos < chars.length) {
      const pre = cont ? contIndent : '';
      const room = cols - pre.length;
      const segs = [];
      if (pre) segs.push({ text: pre, type: 'plain' });
      const end = Math.min(chars.length, pos + room);
      for (let k = pos; k < end; k++) {
        const [ch, type] = chars[k];
        const last = segs[segs.length - 1];
        if (last && last.type === type) last.text += ch;
        else segs.push({ text: ch, type });
      }
      rows.push({ segs });
      pos = end;
      cont = true;
    }
  }
  return { rows, firstRowOf };
}
