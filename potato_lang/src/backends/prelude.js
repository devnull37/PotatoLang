// ---- PotatoLang runtime for JavaScript (Node.js). You can skip this part. ----
const p_fs = require("fs");
const I64_MIN = -(2n ** 63n), I64_MAX = 2n ** 63n - 1n;
let p_line = 0;
function p_back(v, n) { p_line = n; return v; } // back from a user function: errors belong to the caller's line
class PotatoProblem extends Error { constructor(msg, hint) { super(msg); this.hint = hint; } }
function p_fail(msg, hint) { throw new PotatoProblem(msg, hint); }
function p_too_big() { p_fail("That number got too big for a potato.", "Whole numbers can go up to 9223372036854775807. Use a float (like 1.0) for bigger, rougher numbers."); }
function p_write(s) { p_fs.writeSync(1, s); }
function p_isint(v) { return typeof v === "bigint"; }
function p_isnum(v) { return typeof v === "bigint" || typeof v === "number"; }
function p_num(v) { return typeof v === "bigint" ? Number(v) : v; }
function p_int(n) { if (n < I64_MIN || n > I64_MAX) p_too_big(); return n; }
function p_flt(f) { if (!Number.isFinite(f)) p_too_big(); return f; }
function p_fmt_float(f) {
  const a = Math.abs(f);
  if (a >= 1e16 || (a < 1e-4 && a !== 0)) return f.toExponential();
  if (Number.isInteger(f)) return Object.is(f, -0) ? "-0.0" : f.toFixed(1);
  return String(f);
}
function p_str(v) {
  switch (typeof v) {
    case "bigint": return v.toString();
    case "number": return p_fmt_float(v);
    case "string": return v;
    case "boolean": return v ? "true" : "false";
  }
  if (v === null || v === undefined) return "nothing";
  if (Array.isArray(v)) return "[" + v.map(p_repr).join(", ") + "]";
  return String(v);
}
function p_repr(v) { return typeof v === "string" ? '"' + v + '"' : p_str(v); }
function p_type(v) {
  switch (typeof v) { case "bigint": return "int"; case "number": return "float"; case "string": return "text"; case "boolean": return "truth"; }
  return Array.isArray(v) ? "list" : "nothing";
}
function p_desc(v) {
  if (p_isnum(v)) return "the number " + p_str(v);
  if (typeof v === "string") return 'the text "' + Array.from(v).slice(0, 30).join("") + '"';
  if (typeof v === "boolean") return p_str(v);
  if (Array.isArray(v)) return "a list of " + v.length + " item" + (v.length === 1 ? "" : "s");
  return "nothing";
}
function p_cat(parts) { return parts.map(p_str).join(""); }
function p_truth(v) {
  if (typeof v === "boolean") return v;
  p_fail("This needs to be true or false, but it was " + p_desc(v) + ".", 'Compare it to something, like:  x > 0  or  name == "Spud"');
}
function p_add(a, b) {
  if (p_isint(a) && p_isint(b)) return p_int(a + b);
  if (typeof a === "string" || typeof b === "string") return p_str(a) + p_str(b);
  if (Array.isArray(a) && Array.isArray(b)) return a.concat(b);
  if (p_isnum(a) && p_isnum(b)) return p_flt(p_num(a) + p_num(b));
  p_fail("I can't add " + p_desc(a) + " and " + p_desc(b) + ".");
}
function p_sub(a, b) {
  if (p_isint(a) && p_isint(b)) return p_int(a - b);
  if (p_isnum(a) && p_isnum(b)) return p_flt(p_num(a) - p_num(b));
  if (typeof a === "string") p_fail("I can't take " + p_desc(b) + " away from " + p_desc(a) + ".");
  p_fail("I can't subtract " + p_desc(b) + " from " + p_desc(a) + ".");
}
function p_mul(a, b) {
  if (p_isint(a) && p_isint(b)) return p_int(a * b);
  if ((typeof a === "string" && p_isint(b)) || (p_isint(a) && typeof b === "string")) {
    const s = typeof a === "string" ? a : b, n = typeof a === "string" ? b : a;
    if (n < 0n) p_fail("I can't repeat text a negative number of times.");
    if (n * BigInt(Buffer.byteLength(s)) > 100000000n) p_fail("That much repeated text would fill the whole potato field.");
    return s.repeat(Number(n));
  }
  if (p_isnum(a) && p_isnum(b)) return p_flt(p_num(a) * p_num(b));
  p_fail("I can't multiply " + p_desc(a) + " by " + p_desc(b) + ".");
}
function p_div(a, b) {
  if (p_isint(a) && p_isint(b)) { if (b === 0n) p_fail("You divided by zero.", "No potato can be split into zero pieces."); return p_int(a / b); }
  if (p_isnum(a) && p_isnum(b)) { if (p_num(b) === 0) p_fail("You divided by zero.", "No potato can be split into zero pieces."); return p_flt(p_num(a) / p_num(b)); }
  p_fail("I can't divide " + p_desc(a) + " by " + p_desc(b) + ".");
}
function p_mod(a, b) {
  if (p_isint(a) && p_isint(b)) { if (b === 0n) p_fail("You asked for the remainder after dividing by zero."); return a % b; }
  if (p_isnum(a) && p_isnum(b)) { if (p_num(b) === 0) p_fail("You asked for the remainder after dividing by zero."); return p_flt(p_num(a) % p_num(b)); }
  p_fail("I can't do " + p_desc(a) + " % " + p_desc(b) + ".");
}
function p_pow(a, b) {
  if (p_isint(a) && p_isint(b) && b >= 0n) {
    if (a === 0n || a === 1n) return b === 0n ? 1n : a;
    if (a === -1n) return b % 2n === 0n ? 1n : -1n;
    if (b > 64n) p_too_big();
    return p_int(a ** b);
  }
  if (p_isnum(a) && p_isnum(b)) {
    const r = Math.pow(p_num(a), p_num(b));
    if (Number.isNaN(r)) p_fail("That power doesn't have a real answer.");
    return p_flt(r);
  }
  p_fail("I can't raise " + p_desc(a) + " to the power of " + p_desc(b) + ".");
}
function p_neg(a) {
  if (p_isint(a)) return p_int(-a);
  if (typeof a === "number") return -a;
  p_fail("I can't put a minus sign in front of " + p_desc(a) + ".");
}
function p_eq(a, b) {
  if (p_isint(a) && p_isint(b)) return a === b;
  if (p_isnum(a) && p_isnum(b)) return p_num(a) === p_num(b);
  if (Array.isArray(a) && Array.isArray(b)) return a === b || (a.length === b.length && a.every((x, i) => p_eq(x, b[i])));
  if ((a === null || a === undefined) && (b === null || b === undefined)) return true;
  return typeof a === typeof b && a === b;
}
function p_strcmp(a, b) { const x = Array.from(a), y = Array.from(b); for (let i = 0; i < Math.min(x.length, y.length); i++) { const c = x[i].codePointAt(0) - y[i].codePointAt(0); if (c !== 0) return c; } return x.length - y.length; }
function p_order(a, b, op) {
  if (p_isint(a) && p_isint(b)) return a < b ? -1 : a > b ? 1 : 0;
  if (p_isnum(a) && p_isnum(b)) { const x = p_num(a), y = p_num(b); return x < y ? -1 : x > y ? 1 : 0; }
  if (typeof a === "string" && typeof b === "string") return p_strcmp(a, b);
  p_fail("I can't compare " + p_desc(a) + " with " + p_desc(b) + " using '" + op + "'.");
}
function p_cmp(op, a, b) {
  const o = p_order(a, b, op);
  return op === "<" ? o < 0 : op === ">" ? o > 0 : op === "<=" ? o <= 0 : o >= 0;
}
function p_in(a, b) {
  if (Array.isArray(b)) return b.some(x => p_eq(x, a));
  if (typeof b === "string") { if (typeof a !== "string") p_fail("I can only look for text inside text, not " + p_desc(a) + "."); return b.includes(a); }
  p_fail("I can't look inside " + p_desc(b) + ". 'in' works with lists and text.");
}
function p_pos(len, idx, what) {
  if (!p_isint(idx)) p_fail("Positions have to be whole numbers, not " + p_desc(idx) + ".");
  let i = Number(idx); if (i < 0) i += len;
  if (i < 0 || i >= len) {
    if (len === 0) p_fail("This " + what + " is empty, so there is nothing at position " + idx + ".");
    p_fail("This " + what + " only has " + len + " item" + (len === 1 ? "" : "s") + ", so there is nothing at position " + idx + ".", "Positions start at 0, so the last one is " + (len - 1) + ". You can also use -1 for the last one.");
  }
  return i;
}
function p_index(x, i) {
  if (Array.isArray(x)) return x[p_pos(x.length, i, "list")];
  if (typeof x === "string") { const cs = Array.from(x); return cs[p_pos(cs.length, i, "text")]; }
  p_fail("I can only use [ ] on lists and text, not on " + p_desc(x) + ".");
}
function p_set_index(x, i, v) {
  if (Array.isArray(x)) { x[p_pos(x.length, i, "list")] = v; return; }
  if (typeof x === "string") p_fail("Text can't be changed one letter at a time.", "Build new text instead, for example with slice() and +.");
  p_fail("I can only use [ ] on lists, not on " + p_desc(x) + ".");
}
function p_add_to(cur, v) { if (Array.isArray(cur)) { cur.push(v); return cur; } return p_add(cur, v); }
function p_remove_from(cur, v) {
  if (!Array.isArray(cur)) p_fail("I can only remove things from lists, not from " + p_desc(cur) + ".");
  const i = cur.findIndex(x => p_eq(x, v));
  if (i < 0) p_fail("I can't remove " + p_desc(v) + " because it isn't in the list.");
  cur.splice(i, 1);
}
function p_print(args, style) {
  let t = args.map(p_str).join(" ");
  if (style === 1) t = t.toUpperCase(); else if (style === 2) t = t.toLowerCase();
  p_write(style === 3 ? t : t + "\n");
}
let p_stdin_buf = Buffer.alloc(0), p_stdin_eof = false;
function p_read_line() {
  for (;;) {
    const nl = p_stdin_buf.indexOf(10);
    if (nl >= 0) { const line = p_stdin_buf.subarray(0, nl).toString("utf8"); p_stdin_buf = p_stdin_buf.subarray(nl + 1); return line.replace(/\r$/, ""); }
    if (p_stdin_eof) { if (p_stdin_buf.length === 0) return null; const line = p_stdin_buf.toString("utf8"); p_stdin_buf = Buffer.alloc(0); return line; }
    const chunk = Buffer.alloc(4096); let n = 0;
    try { n = p_fs.readSync(0, chunk, 0, chunk.length, null); } catch (e) { if (e.code === "EAGAIN") continue; if (e.code === "EOF") n = 0; else throw e; }
    if (n === 0) p_stdin_eof = true; else p_stdin_buf = Buffer.concat([p_stdin_buf, chunk.subarray(0, n)]);
  }
}
function p_ask(number, prompt) {
  const text = prompt === undefined ? "" : p_str(prompt);
  for (;;) {
    p_write(text);
    const raw = p_read_line();
    if (raw === null) p_fail("The program asked for input, but there is no more.", "If you piped input in, add one more line. In the playground, use the input box.");
    const t = raw.trim();
    if (!number) return t;
    const n = p_parse_number(t);
    if (n !== null) return n;
    p_write("🥔 That's not a number. Try again!\n");
  }
}
function p_parse_number(s) {
  const t = s.trim();
  if (/^[+-]?\d+$/.test(t)) { const n = BigInt(t); return n < I64_MIN || n > I64_MAX ? null : n; }
  if (/^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(t)) { const f = Number(t); return Number.isFinite(f) ? f : null; }
  return null;
}
const p_no_sleep = process.env.POTATO_NO_SLEEP === "1";
function p_sleep(v) {
  if (!p_isnum(v)) p_fail("'sleep' needs a number, not " + p_desc(v) + ".");
  const ms = Math.max(0, p_num(v));
  if (!p_no_sleep && ms > 0) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, Math.floor(ms));
}
function p_exit(code) { if (!p_isint(code)) p_fail("'exit' wants a whole number, but got " + p_desc(code) + "."); process.exit(Number(code)); }
let p_depth = 0;
function p_enter(name) { if (++p_depth > 3000) p_fail("'" + name + "' went 3000 calls deep and I ran out of room.", "A function that calls itself needs an 'if' that makes it stop."); }
function p_undef(name) { p_fail("There is no variable called '" + name + "'.", "Make it first with:  var " + name + " = ..."); }
let p_rng = 0;
(function () {
  const env = process.env.POTATO_SEED;
  let s = env !== undefined && /^\d+$/.test(env) ? BigInt(env) : BigInt(Date.now()) ^ 0x5DEECE66Dn;
  s = BigInt.asUintN(64, s);
  let x = Number(BigInt.asUintN(32, s) ^ BigInt.asUintN(32, s >> 32n));
  p_rng = x === 0 ? 0x9E3779B9 : x >>> 0;
})();
function p_next() { let x = p_rng; x = (x ^ (x << 13)) >>> 0; x = (x ^ (x >>> 17)) >>> 0; x = (x ^ (x << 5)) >>> 0; p_rng = x; return x; }
function p_rand(a, b) { return a + BigInt(p_next()) % (b - a + 1n); }
function p_count(a, b) {
  if (!p_isint(a)) p_fail("'for' wants a whole number, but got " + p_desc(a) + ".");
  if (!p_isint(b)) p_fail("'for' wants a whole number, but got " + p_desc(b) + ".");
  return (function* () { for (let c = a; c < b; c++) yield c; })();
}
function p_assert(ok, src) { if (!p_truth(ok)) p_fail("This assert failed: " + src); }
function p_repeat(n) { if (!p_isint(n)) p_fail("'repeat' needs a whole number of times, not " + p_desc(n) + "."); return n; }
function p_items(x) {
  if (Array.isArray(x)) return x.slice();
  if (typeof x === "string") return Array.from(x);
  p_fail("'for' needs a list or text, not " + p_desc(x) + ".");
}
const p_spud = /*SPUD*/;
const p_varieties = /*VARIETIES*/;
const p_facts = /*FACTS*/;
function p_want_text(v, f) { if (typeof v !== "string") p_fail("'" + f + "' wants text, but got " + p_desc(v) + "."); return v; }
function p_want_list(v, f) { if (!Array.isArray(v)) p_fail("'" + f + "' wants a list, but got " + p_desc(v) + "."); return v; }
function p_want_int(v, f) { if (!p_isint(v)) p_fail("'" + f + "' wants a whole number, but got " + p_desc(v) + "."); return v; }
function p_to_int(f) { if (!Number.isFinite(f) || f < -9.223372036854776e18 || f >= 9.223372036854776e18) p_too_big(); return BigInt(Math.trunc(f)); }
function p_slice_bounds(len, from, to) {
  const fix = i => { let r = Number(i); if (r < 0) r += len; return Math.min(Math.max(r, 0), len); };
  const a = fix(from), b = fix(to); return a > b ? [a, a] : [a, b];
}
function p_is_punct(c) { return /^[!-\/:-@\[-`{-~]$/.test(c); }
function p_minmax(args, wantMax, f) {
  const items = args.length === 1 ? (Array.isArray(args[0]) ? args[0] : [args[0]]) : args;
  if (items.length === 0) p_fail("'" + f + "' needs at least one value, but the list is empty.");
  let best = items[0];
  for (const x of items.slice(1)) if (p_cmp(wantMax ? ">" : "<", x, best)) best = x;
  return best;
}
function p_round_half_away(f) { return f < 0 ? -Math.round(-f) : Math.round(f); }
function p_builtin(name, a) {
  switch (name) {
    case "len":
      if (Array.isArray(a[0])) return BigInt(a[0].length);
      if (typeof a[0] === "string") return BigInt(Array.from(a[0]).length);
      p_fail("'" + name + "' works on lists and text, not " + p_desc(a[0]) + ".");
    case "upper": return p_want_text(a[0], name).toUpperCase();
    case "lower": return p_want_text(a[0], name).toLowerCase();
    case "trim": return p_want_text(a[0], name).trim();
    case "peel": { const cs = Array.from(p_want_text(a[0], name)); let s = 0, e = cs.length; const strip = c => /\s/.test(c) || p_is_punct(c); while (s < e && strip(cs[s])) s++; while (e > s && strip(cs[e - 1])) e--; return cs.slice(s, e).join(""); }
    case "split": {
      const t = p_want_text(a[0], name);
      if (a.length === 1) return t.split(/\s+/).filter(x => x.length > 0);
      const sep = p_want_text(a[1], name);
      return sep === "" ? Array.from(t) : t.split(sep);
    }
    case "join": case "mash": { const xs = p_want_list(a[0], name); const sep = a.length > 1 ? p_want_text(a[1], name) : ""; return xs.map(p_str).join(sep); }
    case "contains": return p_in(a[1], a[0]);
    case "replace": {
      const t = p_want_text(a[0], name), o = p_want_text(a[1], name), n = p_want_text(a[2], name);
      if (o === "") return n + Array.from(t).join(n) + (t.length ? n : "");
      return t.split(o).join(n);
    }
    case "starts_with": return p_want_text(a[0], name).startsWith(p_want_text(a[1], name));
    case "ends_with": return p_want_text(a[0], name).endsWith(p_want_text(a[1], name));
    case "chars": return Array.from(p_want_text(a[0], name));
    case "index_of":
      if (Array.isArray(a[0])) return BigInt(a[0].findIndex(x => p_eq(x, a[1])));
      if (typeof a[0] === "string") { const i = a[0].indexOf(p_want_text(a[1], name)); return i < 0 ? -1n : BigInt(Array.from(a[0].slice(0, i)).length); }
      p_fail("'index_of' works on lists and text, not " + p_desc(a[0]) + ".");
    case "slice": {
      const from = p_want_int(a[1], name);
      if (Array.isArray(a[0])) { const to = a.length > 2 ? p_want_int(a[2], name) : BigInt(a[0].length); const [s, e] = p_slice_bounds(a[0].length, from, to); return a[0].slice(s, e); }
      if (typeof a[0] === "string") { const cs = Array.from(a[0]); const to = a.length > 2 ? p_want_int(a[2], name) : BigInt(cs.length); const [s, e] = p_slice_bounds(cs.length, from, to); return cs.slice(s, e).join(""); }
      p_fail("'slice' works on lists and text, not " + p_desc(a[0]) + ".");
    }
    case "number":
      if (p_isnum(a[0])) return a[0];
      if (typeof a[0] === "string") { const n = p_parse_number(a[0]); if (n === null) p_fail('I can\'t turn "' + a[0] + '" into a number.'); return n; }
      p_fail("I can't turn " + p_desc(a[0]) + " into a number.");
    case "int":
      if (p_isint(a[0])) return a[0];
      if (typeof a[0] === "number") return p_to_int(Math.trunc(a[0]));
      if (typeof a[0] === "string") { const n = p_parse_number(a[0]); if (n === null) p_fail('I can\'t turn "' + a[0] + '" into a whole number.'); return p_isint(n) ? n : p_to_int(Math.trunc(n)); }
      p_fail("I can't turn " + p_desc(a[0]) + " into a whole number.");
    case "float":
      if (p_isnum(a[0])) return p_num(a[0]);
      if (typeof a[0] === "string") { const n = p_parse_number(a[0]); if (n === null) p_fail('I can\'t turn "' + a[0] + '" into a number.'); return p_num(n); }
      p_fail("I can't turn " + p_desc(a[0]) + " into a number.");
    case "text": return p_str(a[0]);
    case "round": case "floor": case "ceil":
      if (p_isint(a[0])) return a[0];
      if (typeof a[0] === "number") return p_to_int(name === "round" ? p_round_half_away(a[0]) : name === "floor" ? Math.floor(a[0]) : Math.ceil(a[0]));
      p_fail("'" + name + "' wants a number, but got " + p_desc(a[0]) + ".");
    case "abs":
      if (p_isint(a[0])) return p_int(a[0] < 0n ? -a[0] : a[0]);
      if (typeof a[0] === "number") return Math.abs(a[0]);
      p_fail("'abs' wants a number, but got " + p_desc(a[0]) + ".");
    case "sqrt": { if (!p_isnum(a[0])) p_fail("'sqrt' wants a number, but got " + p_desc(a[0]) + "."); const f = p_num(a[0]); if (f < 0) p_fail("Negative numbers don't have a real square root."); return Math.sqrt(f); }
    case "min": return p_minmax(a, false, name);
    case "max": return p_minmax(a, true, name);
    case "random": {
      if (a.length === 0) return p_next() / 4294967296;
      if (a.length === 1) p_fail("'random' wants two numbers (a smallest and a biggest), or none at all.");
      const lo = p_want_int(a[0], name), hi = p_want_int(a[1], name);
      if (lo > hi) p_fail("random(" + lo + ", " + hi + ") is backwards: the first number has to be the smaller one.");
      return p_rand(lo, hi);
    }
    case "time": return BigInt(Date.now());
    case "range": {
      const lo = p_want_int(a[0], name), hi = p_want_int(a[1], name);
      const st = a.length > 2 ? p_want_int(a[2], name) : 1n;
      if (st === 0n) p_fail("range's step can't be 0.");
      let n = st > 0n ? (hi - lo + st - 1n) / st : (lo - hi - st - 1n) / (-st);
      if (n < 0n) n = 0n;
      if (n > 10000000n) p_fail("That range is too big. A potato sack only holds ten million things.");
      const out = []; for (let k = 0n; k < n; k++) out.push(lo + k * st); return out;
    }
    case "ask": return p_ask(false, a[0]);
    case "ask_num": return p_ask(true, a[0]);
    case "sort": {
      const xs = p_want_list(a[0], name).slice();
      const allNum = xs.every(p_isnum), allText = xs.every(x => typeof x === "string");
      if (!allNum && !allText) p_fail("'sort' needs a list of only numbers or only text.");
      return xs.sort((x, y) => p_order(x, y, "<"));
    }
    case "reverse":
      if (Array.isArray(a[0])) return a[0].slice().reverse();
      if (typeof a[0] === "string") return Array.from(a[0]).reverse().join("");
      p_fail("'reverse' works on lists and text, not " + p_desc(a[0]) + ".");
    case "copy": return Array.isArray(a[0]) ? a[0].slice() : a[0];
    case "pop": { if (!Array.isArray(a[0])) p_fail("'pop' wants a list, but got " + p_desc(a[0]) + "."); if (a[0].length === 0) p_fail("I can't pop from an empty list."); return a[0].pop(); }
    case "pick": { const xs = p_want_list(a[0], name); if (xs.length === 0) p_fail("I can't pick from an empty list."); return xs[Number(p_rand(0n, BigInt(xs.length - 1)))]; }
    case "shuffle": { const xs = p_want_list(a[0], name).slice(); for (let i = xs.length - 1; i >= 1; i--) { const j = Number(p_rand(0n, BigInt(i))); const t = xs[i]; xs[i] = xs[j]; xs[j] = t; } return xs; }
    case "sum": { let t = 0n; for (const x of p_want_list(a[0], name)) { if (!p_isnum(x)) p_fail("'sum' needs a list of numbers, but it has " + p_desc(x) + " in it."); t = p_add(t, x); } return t; }
    case "type_of": return p_type(a[0]);
    case "potato": return p_varieties[Number(p_rand(0n, BigInt(p_varieties.length - 1)))];
    case "potato_fact": return p_facts[Number(p_rand(0n, BigInt(p_facts.length - 1)))];
    case "spud": return "🥔";
  }
  p_fail("There is no function called '" + name + "'.");
}
function p_main(main) {
  try { main(); }
  catch (e) {
    let msg, hint;
    if (e instanceof PotatoProblem) { msg = e.message; hint = e.hint; }
    else if (e instanceof RangeError && /call stack/i.test(e.message)) { msg = "The program went too many calls deep and ran out of room."; hint = "A function that calls itself needs an 'if' that makes it stop."; }
    else throw e;
    p_fs.writeSync(2, "🥔 Potato problem on line " + p_line + " (while running)\n   " + msg + "\n" + (hint ? "   = hint: " + hint + "\n" : ""));
    process.exit(1);
  }
}
// ---- end of the PotatoLang runtime ----
