// Scene 3 ("It reads like English", 16.0-28.0): the content plan and the timing.
//
// Everything here is a pure function of data.snippets.english (real output of `potato run`), so
// the same data always gives the same frames and the same cues. All times are global seconds.
//
// Rhythm (120 BPM, 1 beat = 0.5 s):
//   16.0  wipe-in edge, editor and terminal slide in
//   16.5  header lands
//   17.0  line 1 starts typing; then one line per beat (whole tokens appear inside the beat)
//   ....  a callout pops on a beat near its line, holds 1.5 beats, leaves
//   +1 b  the output of a line prints one beat after the line starts (once per loop run)
//   24.5  header underline swipe under "English."
//   25.5  closing caption ("Read it out loud. It still makes sense.")
//   27.5  exit: panels drop away, soil wipes out to the right

import { highlightLines } from '../engine/highlight.js';
import { BEAT, hash01, nextBeat } from '../engine/timeline.js';

export const TIMES = Object.freeze({
  wipe: 16.0,
  terminal: 16.25,
  header: 16.5,
  typeStart: 17.0, // beat 34
  underline: 24.5, // beat 49
  caption: 25.5, // beat 51
  exit: 27.5, // beat 55
});

export const TYPE_START = TIMES.typeStart;
export const PRINT_DELAY = 1; // beats after its line starts before an output line prints
export const HOLD = 1.5 * BEAT; // a callout stays for 1.5 beats, then leaves
export const CALLOUT_GAP = 2 * BEAT; // callouts pop at least 2 beats apart: one at a time

// Keyword callouts. `re` finds the first line that uses the keyword; `text` gives the label.
const KEYWORDS = [
  { re: /^\s*say\b/, text: () => 'say' },
  { re: /^\s*yell\b/, text: () => 'yell' },
  { re: /^\s*repeat\s+\d+\s+times\b/, text: (m) => m[0].trim() },
  { re: /^\s*for each\b/, text: () => 'for each' },
  { re: /^\s*count\s+\w+\s+from\s+-?\d+\s+to\s+-?\d+/, text: (m) => m[0].trim() },
  { re: /^\s*give back\b/, text: () => 'give back' },
];

// Block openers: how many times the block body runs (0 = never; a function body runs when called).
const OPENERS = [
  { re: /^repeat\s+(\d+)\s+times$/, runs: (m) => Number(m[1]) },
  { re: /^count\s+\w+\s+from\s+(-?\d+)\s+to\s+(-?\d+)$/, runs: (m) => Math.max(0, Number(m[2]) - Number(m[1]) + 1) },
  { re: /^for each\s+\w+\s+in\s+\[(.*)\]$/, runs: (m) => m[1].split(',').filter((s) => s.trim() !== '').length },
  { re: /^func\b/, runs: () => 0 },
  { re: /^(if|while)\b/, runs: () => 1 },
];
const PRINT_RE = /^(say|yell)\b/;

/** Source lines (no trailing blank lines). */
export function codeLines(code) {
  const lines = String(code ?? '').split('\n');
  while (lines.length > 1 && lines[lines.length - 1].trim() === '') lines.pop();
  return lines;
}

/** Output lines (the final newline does not start a new line). */
export function outputLines(output) {
  const s = String(output ?? '').replace(/\n$/, '');
  return s === '' ? [] : s.split('\n');
}

/**
 * Typing units per line: whole highlight tokens. Whitespace joins the token after it, so the
 * indent appears with the first word. Units cover the line exactly: [{start, end, type}].
 */
export function typingUnits(lines) {
  const toks = highlightLines('potato', lines);
  return lines.map((line, i) => {
    const units = [];
    let col = 0;
    let prevEnd = 0;
    for (const tok of toks[i] ?? []) {
      const len = tok.text.length;
      if (tok.text.trim() !== '') {
        units.push({ start: prevEnd, end: col + len, type: tok.type });
        prevEnd = col + len;
      }
      col += len;
    }
    if (units.length && prevEnd < line.length) units[units.length - 1].end = line.length;
    return units;
  });
}

/**
 * Which code line prints which output line. Walks the blocks: a `repeat N times`, a
 * `count i from A to B` and a `for each x in [a, b]` run their body that many times, a `func`
 * body never runs here. Returns {ok, events:[{line, copy}]}; ok is false when the counted
 * prints do not match the real output, so the caller falls back to an even spread.
 */
export function printPlan(lines, outputs) {
  const stack = [];
  const sites = [];
  lines.forEach((raw, i) => {
    const s = raw.trim();
    if (s === 'end') {
      stack.pop();
      return;
    }
    const op = OPENERS.find((o) => o.re.test(s));
    if (op) {
      stack.push(op.runs(s.match(op.re)));
      return;
    }
    if (PRINT_RE.test(s)) {
      const runs = stack.reduce((a, b) => a * b, 1);
      if (runs > 0) sites.push({ line: i, runs });
    }
  });
  const expected = sites.reduce((a, s) => a + s.runs, 0);
  if (expected !== outputs.length) return { ok: false, events: [] };
  const events = [];
  for (const s of sites) for (let copy = 0; copy < s.runs; copy++) events.push({ line: s.line, copy });
  return { ok: true, events };
}

/** Keyword callouts in line order, each with its pop time on the beat grid. */
export function calloutPlan(lines, lineStart) {
  const found = [];
  for (const kw of KEYWORDS) {
    const idx = lines.findIndex((l) => kw.re.test(l));
    if (idx < 0) continue;
    const text = kw.text(lines[idx].match(kw.re));
    const col0 = lines[idx].indexOf(text);
    found.push({ text, line: idx, col0, col1: col0 + text.length });
  }
  found.sort((a, b) => a.line - b.line);
  let prev = -Infinity;
  for (const c of found) {
    c.pop = nextBeat(Math.max(lineStart(c.line), prev + CALLOUT_GAP));
    c.rot = c.line % 2 ? -0.045 : 0.035; // alternate tilt, a little life
    prev = c.pop;
  }
  return found;
}

/** The whole plan for one snippet: typing, prints, callouts and the end of typing. */
export function buildSchedule(snippet) {
  const lines = codeLines(snippet?.code);
  const outputs = outputLines(snippet?.output);
  const N = Math.max(1, lines.length);
  // One line per beat while the lines fit in the window (17.0 to 25.0). Longer snippets go faster.
  const perLine = N <= 16 ? 1 : N <= 32 ? 0.5 : 0.25;
  const slot = perLine * BEAT;
  const lineStart = (k) => TYPE_START + k * slot;

  const units = typingUnits(lines);
  const unitTimes = units.map((us, k) => us.map((_, j) => lineStart(k) + 0.02 + (j / us.length) * slot * 0.8));
  const typeEnd = lineStart(N - 1) + slot;

  const plan = printPlan(lines, outputs);
  let prints;
  if (plan.ok) {
    prints = plan.events.map((e, i) => ({
      line: e.line,
      text: outputs[i],
      time: lineStart(e.line) + (PRINT_DELAY + e.copy) * BEAT,
    }));
  } else {
    // The counted prints do not match the output: spread the lines evenly over the run.
    prints = outputs.map((text, i) => ({
      line: Math.min(N - 1, Math.floor((i * N) / Math.max(1, outputs.length))),
      text,
      time: TYPE_START + 4 + i * 0.5,
    }));
  }
  prints.sort((a, b) => a.time - b.time);

  return {
    lines,
    outputs,
    units,
    unitTimes,
    perLine,
    slot,
    lineStart,
    typeEnd,
    prints,
    printsExact: plan.ok,
    callouts: calloutPlan(lines, lineStart),
  };
}

/** Cue times rounded to the microsecond, so the same plan always gives the same numbers. */
const at = (t) => Math.round(t * 1e6) / 1e6;

/** Cues for the sound effects the scene implies. Static: a function of the plan only. */
export function buildCues(s) {
  const cues = [];
  cues.push({ t: at(TIMES.wipe), sfx: 'whoosh', gain: 0.35 });
  cues.push({ t: at(TIMES.header), sfx: 'pop', gain: 0.5, pan: -0.2 });
  cues.push({ t: at(TIMES.typeStart), sfx: 'boing', gain: 0.5, pan: 0.45 }); // Spud lands on the first line
  s.units.forEach((us, k) =>
    us.forEach((_, j) =>
      cues.push({
        t: at(s.unitTimes[k][j]),
        sfx: 'click',
        gain: 0.3 + 0.12 * hash01(k, j, 3),
        pan: (hash01(k, j, 9) - 0.5) * 0.5,
      }),
    ),
  );
  for (const c of s.callouts) cues.push({ t: at(c.pop), sfx: 'pop', gain: 0.8 });
  for (const p of s.prints) {
    const numeric = /\d/.test(p.text);
    cues.push({ t: at(p.time), sfx: numeric ? 'ding' : 'click', gain: numeric ? 0.5 : 0.55 });
  }
  cues.push({ t: at(TIMES.underline), sfx: 'ding', gain: 0.35 });
  cues.push({ t: at(TIMES.caption), sfx: 'pop', gain: 0.6 });
  cues.push({ t: at(TIMES.exit), sfx: 'whoosh', gain: 0.5 });
  return cues.sort((a, b) => a.t - b.t);
}
