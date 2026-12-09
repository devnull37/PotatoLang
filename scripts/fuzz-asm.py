#!/usr/bin/env python3
"""fuzz-asm: differential fuzzing of the x86-64 baker against the interpreter.

It generates small, deterministic, always-terminating PotatoLang programs, runs each one with
the interpreter (`potato run --seed 42 --no-sleep`) and as a native program (`potato bake --to
asm`, `as`, `ld -z noseparate-code --gc-sections -s -e _start`, run with POTATO_SEED=42 and
POTATO_NO_SLEEP=1), and compares stdout, the exit code, and the error message + hint.

Focus: arithmetic and comparisons on mixed ints and floats with edge values (0, -0.0, 1, -1,
the i64 limits, 0.1, 1e15, 2^53, tiny and huge floats), integer overflow, / and % with their
signs and by-zero errors, ^ with integer exponents, and the printing of all of it. Some
programs also use text, lists, functions, loops, input, and exit codes.

Round 2 adds --focus text: text-heavy programs. Interpolation, + and * on text (negative, zero
and huge counts), indexing with negative and wrong-type positions, every text built-in with
unicode characters (case mapping with final sigma, White_Space, 4-byte characters, NUL, CR, invalid
UTF-8 on stdin) and with wrong-type arguments, for-each over text, text in functions, and text
compound assignment. --gc-stress F runs a fraction F of the native programs with
POTATO_GC_STRESS=1..3, so the collector runs often while the text built-ins are in use.

Round 3 adds --focus lists: nested lists (up to three levels, texts inside them), list equality
(deep, 2 == 2.0, is, in), add, remove, index set and compound assignment on items (also two levels
down, with the index drawn from random() so that the double evaluation shows), every list built-in
(range with the gap edges, sort with long tie-heavy lists for the merge sort and stability, reverse,
copy, shuffle, pick, pop, slice, sum, min, max, index_of, contains, join, mash, text), for each and
count over lists, and aliasing (two names for one list, lists passed to functions that change them).
Deep chains (a list inside a list, 4,000 or 250,000 levels) are compared with ==; the 250,000 ones are
never printed, and the collector is not stressed on them (a stressed collector re-marks the whole chain
at every collection). Programs that the interpreter cannot finish in 30 seconds are reported as SLOW.
A list that ends up containing itself (aliasing can build one) makes the interpreter overflow its
stack; such a run is reported as KILLED and is not compared.

Round 4 adds --focus control: control flow. count with steps (down, past the i64 edges, by
computed steps and by 0), repeat (with a count made from a number), while with a counter (the
counter goes up first in the body, so stop and skip are safe; a second part of the condition
fails only on a later pass), for each over lists, ranges, texts (the list may change inside the
loop), stop, skip and their other spellings, if / otherwise if chains with up to four branches
whose later conditions may fail, functions (linear recursion up to and past the 3000-call limit,
give back from inside a loop, locals that hide a global, a local or global read before its new
var, globals changed from a function). Errors on purpose (a condition that is not a truth, a name
that does not exist yet, a for each over a number) appear in this focus only, at a rate chosen
per program, so most programs run to their end. Round 4 also compares the line of each runtime
error (the "line N" in the header), for every focus.

Round 5 adds --focus numbers: number parsing and conversion. number(), int(), float() and text() of
number-like texts (signs, points, exponents, leading zeros, Unicode white space and junk, the i64 and
float limits, texts of 800 and more digits, and the exact midpoints between two doubles, with the
ties and the digits past the 800-digit cut), round, floor, ceil, abs and sqrt on edge values, and the
input statements (in con x int / float / number / str, ask ... as number / int / float / text) over
stdin lines that are junk (not numbers, invalid UTF-8, carriage returns, Unicode spaces). The generator
knows which texts parse (py_parse, a copy of parse_number), keeps arithmetic away from the limits
(every number carries a bound), and gives the error paths a per-program rate (nerr).

Round 6 adds --focus errors: the runtime error paths. Each program prints a few safe values, then
hits one runtime error at a site chosen from E_STMT_SITES or E_COND_SITES, inside one of the contexts
of E_STMT_CTX or E_COND_CTX (top level, a function, a count, a while that fails on its second pass,
an if, an otherwise if, a for each, a repeat, nested loops, 5000 lines of output first). About one
program in twelve runs to its end with no error. The sites cover the runtime errors of interp.rs
(every oops() and the statement errors): arithmetic and comparisons with the wrong types, the i64
and float limits, indexing (empty lists, positions out of range, text that cannot change), add,
subtract, remove, compound assignment, every built-in with a value it cannot take (the alias names
too), count, repeat, for each, exit and sleep with the wrong type, input at the end of stdin, with
a bad line (also a very long one) and from a prompt, values read from stdin used as operands,
undefined names and near misses (the "Did you mean" hints), locals read before their new var, the
3000-call limit, exit and errors inside functions called from conditions and expressions, and the
texts in messages (cut at 29, 30 and 31 characters, very long texts, and repeat limits in bytes).
Round 6 also adds the sleep statement to the renderer.

Every mismatch is MINIMIZED: statements are deleted or flattened, and expressions are replaced
by an operand or a simpler literal, for as long as the same kind of mismatch remains. The
minimal program is printed and saved as min_<i>.ptl.

Usage:
  python3 scripts/fuzz-asm.py --seed S --count N --out DIR [options]

Options:
  --jobs J       programs run at once (default 6, at most 6)
  --rt DIR       read the rt_*.s runtime from DIR (default potato_lang/src/backends/asm).
                 The files are copied into a scratch snapshot at start, so one run sees one
                 consistent runtime even if the files change while it runs.
  --budget B     at most B re-runs per mismatch while minimizing (default 250)
  --no-minimize  do not minimize (print the mismatching programs only)
  --show         print every generated program before it runs
  --keep         keep the scratch directories under DIR/work
  --focus F      mixed (default; the round-1 generator, same programs for the same seed),
                 text (round 2: text-heavy programs), lists (round 3: nested lists and aliasing),
                 control (round 4: loops, stop and skip, functions, locals, error lines),
                 numbers (round 5: number parsing, conversion and input) or errors (round 6: the
                 runtime error messages, hints and lines, in every context)
  --gc-stress F  fraction of programs whose native run uses POTATO_GC_STRESS=1, 2 or 3

Files written under DIR: prog_<i>.ptl (+ prog_<i>.in when the program reads input), and
min_<i>.ptl (+ .in) for each mismatch. The same seed and count give the same programs.
Exit status: 0 when every program agrees, 1 when there is a mismatch, 2 on usage errors.
"""

import argparse
import concurrent.futures as cf
import math
import os
import random
import re
import shutil
import struct
import subprocess
import sys
from decimal import Decimal, localcontext

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.join(os.path.dirname(HERE), "potato_lang")
RT_DEFAULT = os.path.join(CRATE, "src", "backends", "asm")
POTATO = os.path.join(CRATE, "target", "release", "potato")
PARTS = ["rt_core.s", "rt_gc.s", "rt_float.s", "rt_ops.s", "rt_text.s", "rt_list.s", "rt_misc.s"]
I64_MIN = -(2**63)
I64_MAX = 2**63 - 1

# ---------------------------------------------------------------------------------------------
# Edge values
# ---------------------------------------------------------------------------------------------

INT_POOL = [
    0, 1, -1, 2, -2, 3, -3, 4, 5, 7, -7, 9, 10, -10, 12, 16, 60, 63, 64, 100, -100, 127, 128,
    255, 256, 1000, 1024, 65535, 65536, 99999, 2**31 - 1, 2**31, -(2**31), -(2**31) - 1,
    2**32 - 1, 2**32, 2**32 + 1, 2**53 - 1, 2**53, 2**53 + 1, -(2**53) - 1, 10**15, 10**15 + 1,
    10**16, 10**16 + 1, 2**62, -(2**62), I64_MAX, -I64_MAX, 3037000499, 3037000500,
    2**62 - 1, 1234567890123, 999999999999999999,
]
INT_SMALL = [v for v in INT_POOL if abs(v) <= 2**53]
FLOAT_POOL = [
    0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 0.1, 0.2, 0.3, 1.5, 2.5, -2.5, 3.5, -3.7, 0.25, 1 / 3,
    2 / 3, 1e-4, 1e-5, 1.5e-7, 9.999999999999999e-5, 1e-300, 1e-320, 5e-324,
    2.2250738585072014e-308, 1e15, 1e16, 9.999999999999998e15, 2.0**53, 2.0**53 + 2,
    4503599627370497.0, 4503599627370495.5, 0.49999999999999994, 1e21, 1e22, 1e100,
    1.7976931348623157e308, 1e308, 9.2233720368547758e18, 2.0**63, -(2.0**63), 123456.789,
    1.1, 2.675, 4.35, 100.0, 6.02214076e23, 0.30000000000000004, 1.0000000000000002,
    0.9999999999999999, -0.5e-6, 1234567890.125,
]
POW_EXPS = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 13, 16, 31, 32, 33, 62, 63, 64, 65, 100, 255, 256, 1000,
    2**32 - 1, 2**32, 2**32 + 1, 2**40, 2**62, -1, -2, -3, -4, -5, -10, -63, -64, -1000,
    -(2**40), I64_MAX, I64_MIN,
]
TEXT_POOL = ["", "a", "spud", "Hi", "x y", "12", " 42 ", "-0.0", "1e5", "7.5", "é", "🥔", "ß", "Ab Z"]
NUMTEXT_POOL = [
    "42", "-0", "+5", " 7 ", "1e5", "2.5", "-0.0", "9223372036854775808", "abc", "1_000",
    ".5", "5.", "  -3.25 ", "inf", "-9223372036854775808", "0.1", "1e400", "", "2.5e-7",
]
INPUT_POOL = {
    "int": ["42", "-0", "+5", " 7 ", "9223372036854775807", "-9223372036854775808", "9223372036854775808",
            "1.5", "1e3", "", "abc", "0x1F", "\t9\t", "-17"],
    "float": ["2.5", "-0.0", "-0", "1e3", "1.5e-7", "  3.25  ", ".5", "5.", "9223372036854775808",
              "1e400", "nan", "inf", "+7", "1_000", "2.5.1", "0.1", "-9.5e3"],
    "text": ["hello", "", "  spaced out  ", "12", "-0.0"],
    "number": ["hello", "12", "-0.0", "3.5", "", "1e3", "x9", "-4"],
}


def rnd_utext(r, longer=False):
    """A tricky text from UNI_TEXTS, or a random run of UNI_CHARS. Longer ones pass 30
    characters, so that describe() has to cut them in error messages."""
    if not longer and r.random() < 0.4:
        return r.choice(UNI_TEXTS)
    n = r.randint(28, 40) if longer else r.randint(1, 7)
    return "".join(r.choice(UNI_CHARS) for _ in range(n))


def bits_float(r):
    while True:
        f = struct.unpack("<d", struct.pack("<Q", r.getrandbits(64)))[0]
        if math.isfinite(f):
            return f


def rnd_float(r):
    k = r.random()
    if k < 0.45:
        return float(f"{r.randint(1, 99999)}e{r.randint(-25, 25)}")
    if k < 0.8:
        return r.uniform(-1, 1) * 10 ** r.randint(-6, 20)
    return bits_float(r)


def rnd_int(r, safe=False):
    k = r.random()
    if k < 0.45:
        n = r.choice(INT_POOL)
    elif k < 0.7:
        n = r.randint(-20, 20)
    else:
        n = r.randint(I64_MIN + 1, I64_MAX)
    if safe and abs(n) > 2**53:
        n = r.choice(INT_SMALL)
    return n


# ---------------------------------------------------------------------------------------------
# The program model: N nodes with a kind and named fields. Bodies and argument lists are Python
# lists of N; the program itself is an N of kind "program" with a "body" list.
# ---------------------------------------------------------------------------------------------

EXPR_KINDS = {"int", "float", "text", "bool", "nothing", "var", "neg", "not", "bin", "call", "list", "interp", "index"}


class N:
    def __init__(self, k, **f):
        self.k = k
        self.f = f

    def clone(self):
        def cp(v):
            if isinstance(v, N):
                return v.clone()
            if isinstance(v, list):
                return [cp(x) for x in v]
            return v

        return N(self.k, **{key: cp(val) for key, val in self.f.items()})


def walk(node, path=()):
    """Yield (path, child) for every N below node. A path is a tuple of (field, index) steps."""
    for key, val in node.f.items():
        if isinstance(val, N):
            p = path + ((key, None),)
            yield p, val
            yield from walk(val, p)
        elif isinstance(val, list):
            for idx, x in enumerate(val):
                if isinstance(x, N):
                    p = path + ((key, idx),)
                    yield p, x
                    yield from walk(x, p)


def text_lit(s):
    out = []
    for ch in s:
        out.append({"\\": "\\\\", '"': '\\"', "{": "{{", "}": "}}", "\n": "\\n", "\t": "\\t",
                    "\r": "\\r", "\0": "\\0"}.get(ch, ch))
    return '"' + "".join(out) + '"'


def float_lit(f):
    # Exact positional digits of the shortest repr: the lexer has no exponent form.
    s = format(Decimal(repr(f)), "f")
    if "." not in s:
        s += ".0"
    return "(" + s + ")" if s.startswith("-") else s


def render_expr(e):
    k = e.k
    if k == "int":
        n = e.f["n"]
        return "(%d)" % n if n < 0 else str(n)
    if k == "float":
        return float_lit(e.f["f"])
    if k == "text":
        return text_lit(e.f["s"])
    if k == "bool":
        return "true" if e.f["b"] else "false"
    if k == "nothing":
        return "nothing"
    if k == "var":
        return e.f["name"]
    if k == "neg":
        return "(-%s)" % render_expr(e.f["a"])
    if k == "not":
        return "(not %s)" % render_expr(e.f["a"])
    if k == "bin":
        op = e.f["op"]
        if op == "==" and e.f.get("kw") == "is":
            word = " is "
        else:
            word = {"in": " in ", "notin": " not in ", "and": " and ", "or": " or "}.get(op, " %s " % op)
        return "(%s%s%s)" % (render_expr(e.f["a"]), word, render_expr(e.f["b"]))
    if k == "call":
        return "%s(%s)" % (e.f["name"], ", ".join(render_expr(a) for a in e.f["args"]))
    if k == "list":
        return "[" + ", ".join(render_expr(a) for a in e.f["items"]) + "]"
    if k == "index":
        # Indexing works on any primary expression; parentheses keep every base safe.
        return "(%s)[%s]" % (render_expr(e.f["a"]), render_expr(e.f["idx"]))
    if k == "interp":
        out = []
        for part in e.f["parts"]:
            if isinstance(part, str):
                out.append(text_lit(part)[1:-1])
            else:
                # Code inside { } may hold quoted text written with \" (the lexer unescapes it).
                out.append("{" + render_expr(part).replace('"', '\\"') + "}")
        return '"' + "".join(out) + '"'
    raise ValueError("unknown expression kind " + k)


def target_str(f):
    """The place a statement writes to: a name, then one [index] for each entry of f["idxs"]
    (round 3: lists two levels down). Statements without "idxs" write the name alone."""
    s = f["name"]
    for ix in f.get("idxs") or []:
        s += "[%s]" % render_expr(ix)
    return s


STYLE_HEAD = {"say": "say", "print": "print", "print_t": "print to terminal", "yell": "yell",
              "whisper": "whisper", "write": "write"}


def render_body(body, ind, out):
    for s in body:
        render_stmt(s, ind, out)


def render_stmt(s, ind, out):
    pad = "    " * ind
    k = s.k
    f = s.f
    if k == "say":
        out.append(pad + STYLE_HEAD[f["style"]] + " " + ", ".join(render_expr(a) for a in f["args"]))
    elif k == "new":
        out.append("%snew var %s = %s" % (pad, f["name"], render_expr(f["e"])))
    elif k == "set":
        if f.get("form") == "=":
            out.append("%s%s = %s" % (pad, target_str(f), render_expr(f["e"])))
        else:
            out.append("%sset %s to %s" % (pad, target_str(f), render_expr(f["e"])))
    elif k == "compound":
        out.append("%s%s %s %s" % (pad, target_str(f), f["op"], render_expr(f["e"])))
    elif k == "add":
        out.append("%sadd %s to %s" % (pad, render_expr(f["e"]), target_str(f)))
    elif k == "subtract":
        out.append("%ssubtract %s from %s" % (pad, render_expr(f["e"]), target_str(f)))
    elif k == "remove":
        out.append("%sremove %s from %s" % (pad, render_expr(f["e"]), target_str(f)))
    elif k == "setidx":
        out.append("%s%s[%s] = %s" % (pad, f["name"], render_expr(f["idx"]), render_expr(f["e"])))
    elif k == "if":
        for j, br in enumerate(f["branches"]):
            head = "if" if j == 0 else "otherwise if"
            out.append("%s%s %s" % (pad, head, render_expr(br.f["cond"])))
            render_body(br.f["body"], ind + 1, out)
        if f["else_body"] is not None:
            out.append(pad + "otherwise")
            render_body(f["else_body"], ind + 1, out)
        out.append(pad + "end")
    elif k == "foreach":
        out.append("%sfor each %s in %s" % (pad, f["var"], render_expr(f["e"])))
        render_body(f["body"], ind + 1, out)
        out.append(pad + "end")
    elif k == "count":
        head = "%scount %s from %s to %s" % (pad, f["var"], render_expr(f["a"]), render_expr(f["b"]))
        if f["step"] is not None:
            head += " by " + render_expr(f["step"])
        out.append(head)
        render_body(f["body"], ind + 1, out)
        out.append(pad + "end")
    elif k == "repeat":
        out.append("%srepeat %s times" % (pad, render_expr(f["e"])))
        render_body(f["body"], ind + 1, out)
        out.append(pad + "end")
    elif k == "while":
        out.append("%swhile %s" % (pad, render_expr(f["cond"])))
        render_body(f["body"], ind + 1, out)
        out.append(pad + "end")
    elif k == "func":
        head = "%sfunc %s" % (pad, f["name"])
        if f["params"]:
            head += " " + ", ".join(f["params"])
        out.append(head)
        render_body(f["body"], ind + 1, out)
        out.append(pad + "end")
    elif k == "return":
        out.append(pad + "give back " + (render_expr(f["e"]) if f["e"] is not None else "nothing"))
    elif k == "callstmt":
        line = pad + "call " + f["name"]
        if f["args"]:
            line += " with " + ", ".join(render_expr(a) for a in f["args"])
        out.append(line)
    elif k == "exit":
        out.append(pad + "exit" + ("" if f["e"] is None else " " + render_expr(f["e"])))
    elif k == "jump":
        out.append(pad + f["word"])
    elif k == "loop":
        out.append(pad + ("loop do" if f.get("legacy") else "loop forever"))
        render_body(f["body"], ind + 1, out)
        out.append(pad + "end")
    elif k == "input" and "form" in f:
        # round 5: `in con x <word>` or `ask <prompt> into x as <word>`
        if f["form"] == "ask":
            head = "ask %s into %s" % (render_expr(f["prompt"]), f["var"])
            if f["word"]:
                head += " as " + f["word"]
        else:
            head = "in con " + f["var"] + (" " + f["word"] if f["word"] else "")
        out.append(pad + head)
    elif k == "input":
        if f["kind"] in ("int", "float"):
            out.append("%sin con %s %s" % (pad, f["var"], f["kind"]))
        elif f["kind"] == "text":
            out.append("%sin con %s str" % (pad, f["var"]))
        else:
            out.append('%sask "Number? " into %s as number' % (pad, f["var"]))
    elif k == "sleep":
        # round 6: sleep <amount> [unit]
        out.append(pad + "sleep " + render_expr(f["e"]) + ("" if not f.get("unit") else " " + f["unit"]))
    elif k == "misc":
        out.append(pad + f["text"])
    else:
        raise ValueError("unknown statement kind " + k)


def render_program(root):
    out = []
    render_body(root.f["body"], 0, out)
    return "\n".join(out) + "\n"


# ---------------------------------------------------------------------------------------------
# The generator
# ---------------------------------------------------------------------------------------------

PROFILES = {
    # calm: moderate values and few errors, so most statements run
    # edge: the edge-value pools, with a few errors
    # wild: everything, including random bit patterns and many errors
    "calm": {"err": 0.0, "zero_div": 0.01, "pow_small": True, "gated": False},
    "edge": {"err": 0.01, "zero_div": 0.06, "pow_small": False, "gated": True},
    "wild": {"err": 0.04, "zero_div": 0.14, "pow_small": False, "gated": True},
}
CALM_FLOATS = [0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 0.1, 0.2, 0.3, 1.5, 2.5, -2.5, 3.5, -3.7, 0.25, 1 / 3, 2 / 3, 1e-4, 1e-5, 1.5e-7, 1e15, 9.999999999999998e15, 0.30000000000000004, 1.1, 2.675, 100.0, 1234567890.125]
CALM_INTS = [0, 1, -1, 2, -2, 3, -3, 5, 7, -7, 10, 12, 100, -100, 255, 256, 1000, -1000, 65536, 2**31 - 1, 2**31, -(2**31), 2**32, 10**6]
CALM_BASES = [0, 1, -1, 2, -2, 3, -3, 10, 7, -7, 0.5, 1.5, -2.5, 0.1, 1.1, 4]
CALM_POW_EXPS = [0, 1, 2, 3, 4, 5, 6, -1, -2, -3]
CALM_INPUT = {
    "int": ["42", "-0", "+5", " 7 ", "-17", "1000"],
    "float": ["2.5", "-0.0", "1e3", "1.5e-7", "  3.25  ", ".5", "5.", "-9.5e3", "0.1"],
    "text": ["hello", "spud", "  spaced out  ", "12"],
    "number": ["12", "-0.0", "3.5", "1e3", "-4"],
}
CALM_TEXT_NUMS = ["42", "-0", "+5", " 7 ", "1e5", "2.5", "-0.0", "  -3.25 ", "0.1", "2.5e-7", ".5", "5."]

# ---------------------------------------------------------------------------------------------
# Round 2, focus "text". REAL characters only: a backslash-u inside a PotatoLang string is two
# characters, not an escape. The lexer's escapes are \n \t \r \0 \" \\ \{ \} and \'.
# ---------------------------------------------------------------------------------------------

UNI_CHARS = [
    "a", "Z", "q", " ", "é", "ß", "İ", "ı", "Σ", "σ", "ς", "Α", "Β", "🥔", "日", "本", "́",
    "̈", "­", "'", "’", ".", "!", "?", "¿", "¡", "—", "-", "_", " ", "　",
    " ", "​", "\u0085", "\u001c", "᠎", "﻿", "\u0000", "\r", "\n", "\t", "ǅ",
    "ǆ", "ﬃ", "ΐ", "ᾳ", "ǰ", "𐐨", "𐐀", "ſ", "K", "Ω", "ϴ", " ", "ẞ", "ΐ", "İ",
    "ς", "{", "}", '"', "\\", "0", "9", "+", "-",
]
UNI_TEXTS = [
    "", "é", "ß", "İ", "ΟΔΟΣ", "ΑΣ Β", "ΑΣ.", "Σ", "ΑΣΣ", "🥔", "日本語", "é", " x　",
    "ǅ", "ŉ", "ﬃ", "ΐ", "ᾳ", "a\u0085b", "​", "  \u0000 ", "x\r\ny", "ﬁ x", "K", "1e5", " 42 ",
    "-0.0", "9999999999999999999", "2.5e-7", "ΑΣ'", "Σ­", "ΣΑ", "é🥔ß", "{x}", "a.b,c", "...",
]
TEXT_COUNTS = [-2, -1, 0, 1, 2, 3, 4, 7, 40, 2**31, 2**62, I64_MAX]
TEXT_INTS = [-6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 40, -(2**31), 2**31, 2**62,
             -(2**62), I64_MAX, I64_MIN + 1]
SEPS = ["", " ", ",", "é", "ΑΣ", "🥔", "\u0000", " ", "ß", "ab", "\n", "--", "\u0085", "ǅ"]
TEXT_NUMS_UNI = ["５", " 7　", "٣", "1_0", "1e", "e5", "+-1", "--1", "0x1F", "1,5", "١",
                 "\u0085 2 \u0085", "​1", "1​", "1.5.2", "1e+5", "1E-5", ".", "+.5", "-5.",
                 "9223372036854775807", "-9223372036854775808", "9223372036854775808", "1e308", "1e309",
                 "NaN", "inf", "infinity", "\u0000 3", " 4\r"]
# stdin lines for "in con x str". "caf\udce9" is not valid UTF-8 (a lone 0xE9 byte).
INPUT_TEXT_UNI = ["ΑΣ Β", "  ß  ", "é🥔", " tab ", "a\u0000b", "caf\udce9", "x\r", "",
                  "日本語 テキスト", "ΟΔΟΣ", "ΑΣ́", "\u0085q\u0085", "a\rb"]

# ---------------------------------------------------------------------------------------------
# Round 3, focus "lists". Small, readable values, so that the printed structure is easy to check.
# Sorted lists get numbers within +-2^53 only (divergence 2), except the one list that sum() reads.
# TIE_NUMS holds equal numbers of two kinds (2 and 2.0): a stable sort keeps them in order, and
# they print differently, so the order shows.
# ---------------------------------------------------------------------------------------------

LIST_SMALL = [0, 1, -1, 2, -2, 3, 4, 5, 7, 10, -10, 42, 100, -7, 255, -3, 9]
LIST_BIG = [2**31, -(2**31), 2**53 - 1, -(2**53 - 1), 2**53, 2**53 + 1, 2**62, -(2**62), I64_MAX, -I64_MAX, 10**15]
LIST_FLOATS = [0.0, -0.0, 1.0, 2.0, -1.0, 0.5, -2.5, 1.5, 3.0, 0.1, 1e-5, 1e15, 1e16, 2.0**53, 1e100,
               123.456, 0.30000000000000004, 1.0000000000000002, 5e-324, 1e21]
TIE_NUMS = [0, 0.0, -0.0, 1, 1.0, 2, 2.0, -1, -1.0, 2.5, 10, 10.0, 3, 3.0, 1000000000000000, 1e15]
LIST_TEXTS = ["", "a", "B", "b", "spud", "Spud", "ß", "é", "🥔", "ǅ", "x y", "1", "2", "10", "true", "[1]",
              '"q"', "a\nb", "{x}", "ΑΣ", "Σ", "I", "i", "İ", " lead", "trail "]
LIST_SPLIT_TEXTS = ["a b  c", "x,y,,z", "", "ΑΣ Β", "🥔 spud", "one", "  padded  ", "1 2 3"]

# Every text built-in: name -> (argument kinds, the optional last argument or None, the kind of
# value it gives back). Kinds: text, sep (text usually), list, seq (text or list), int, any.
TEXT_CALLS = {
    "length": (["seq"], None, "num"), "len": (["seq"], None, "num"),
    "upper": (["text"], None, "text"), "lower": (["text"], None, "text"),
    "trim": (["text"], None, "text"), "peel": (["text"], None, "text"),
    "split": (["text"], "sep", "list"), "join": (["list"], "sep", "text"), "mash": (["list"], None, "text"),
    "contains": (["seq", "any"], None, "bool"), "replace": (["text", "text", "text"], None, "text"),
    "starts_with": (["text", "text"], None, "bool"), "ends_with": (["text", "text"], None, "bool"),
    "chars": (["text"], None, "list"), "chips": (["text"], None, "list"),
    "index_of": (["seq", "any"], None, "num"), "slice": (["seq", "int"], "int", "seq"),
    "reverse": (["seq"], None, "seq"), "text": (["any"], None, "text"),
}


# ---------------------------------------------------------------------------------------------
# Round 5, focus "numbers": number parsing and conversion (number, int, float, text, round,
# floor, ceil, abs, sqrt) and the input statements (ask ... as number, in con ... int / float /
# number / str). py_parse is parse_number from interp.rs, written in Python: the generator uses
# it to pick texts that parse (so that most programs run to their end) and texts that do not
# (the error paths). Every numeric expression comes with an upper bound on its size, so that the
# arithmetic stays far from the i64 and float limits, unless this program's error rate (nerr)
# lets a failure in on purpose.
# ---------------------------------------------------------------------------------------------

SAFE_BOUND = 2 ** 62  # an int result below this bound cannot overflow
NUM_WHITE = (set(range(0x09, 0x0E)) | {0x20, 0x85, 0xA0, 0x1680} | set(range(0x2000, 0x200B))
             | {0x2028, 0x2029, 0x202F, 0x205F, 0x3000})  # Rust's char::is_whitespace
NUM_INT_RE = re.compile(r"[+-]?[0-9]+")
NUM_FLT_RE = re.compile(r"[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?")


def py_trim(s):
    """str::trim: White_Space at both ends."""
    i, j = 0, len(s)
    while i < j and ord(s[i]) in NUM_WHITE:
        i += 1
    while j > i and ord(s[j - 1]) in NUM_WHITE:
        j -= 1
    return s[i:j]


def py_i64(s):
    """The whole number of a trimmed text made of digits with one sign, when it fits an i64
    (the rule of `in con x int`, and the int branch of parse_number), else None."""
    t = py_trim(s)
    if NUM_INT_RE.fullmatch(t):
        n = int(t)
        if I64_MIN <= n <= I64_MAX:
            return n
    return None


def py_parse(s):
    """parse_number (interp.rs) in Python: ('int', n), ('float', f), or None (not a number)."""
    t = py_trim(s)
    if NUM_INT_RE.fullmatch(t):
        n = py_i64(t)
        return None if n is None else ("int", n)
    if NUM_FLT_RE.fullmatch(t):
        f = float(t)
        if math.isfinite(f):
            return ("float", f)
    return None


def py_int_text(s):
    """int(text): the whole number, or None (parse_number, then the cut toward zero, which must fit)."""
    p = py_parse(s)
    if p is None:
        return None
    n = p[1] if p[0] == "int" else math.trunc(p[1])
    return n if I64_MIN <= n <= I64_MAX else None


def py_bound(s):
    """An upper bound on the size of the number a text gives (inf when it gives none)."""
    p = py_parse(s)
    return float("inf") if p is None else float(abs(p[1]))


def bound_mul(a, b):
    return 0.0 if a == 0 or b == 0 else a * b


def dyadic_text(n, j):
    """The exact decimal text of n / 2**j (n odd, j >= 1)."""
    digits = str(n * 5 ** j).rjust(j + 1, "0")
    return digits[:-j] + "." + digits[-j:]


def halfway_text(r):
    """The exact decimal midpoint between a double and the next one (a tie: the even double wins),
    or a text just above or just below that midpoint. Long texts now and then, so that the cut
    at 800 significant digits (and its sticky digit) is on the path."""
    if r.random() < 0.1:
        m, q = r.randint(1, (1 << 52) - 1), -1074  # subnormal
    else:
        e = r.randint(1, 0x7FD)  # a normal number whose next double is finite
        m, q = r.getrandbits(52) | (1 << 52), e - 1075
    n = 2 * m + 1  # the midpoint is n * 2^(q-1)
    mid = str(n << (q - 1)) if q - 1 >= 0 else dyadic_text(n, 1 - q)
    k = r.random()
    if k < 0.4:
        return mid
    if k < 0.75:
        pad = "0" * r.choice([0, 1, 5, 40, 800])
        return mid + ("" if "." in mid else ".") + pad + "1"
    frac = len(mid.split(".")[1]) if "." in mid else 0
    with localcontext() as ctx:
        ctx.prec = 3000
        return format(Decimal(mid) - Decimal(1).scaleb(-(frac + 1)), "f")


def rnd_numtext(r):
    """A text that may be a number: digits with a point and an exponent, signs, white space,
    leading zeros, and junk in random places. The caller keeps the kind of text it wants."""

    def digits(n):
        return "".join(r.choice("0123456789") for _ in range(n))

    k = r.random()
    if k < 0.2:  # next to the i64 limits
        base = r.choice([I64_MAX, -I64_MAX - 1, 10**18, 3037000499, 2**53, 2**63 - 1024])
        s = str(base + r.randint(-3, 3))
        if r.random() < 0.3:
            s = s.replace("-", "-" + "0" * r.randint(1, 3), 1) if s.startswith("-") else "0" * r.randint(1, 3) + s
    elif k < 0.6:
        s = digits(r.choice([1, 2, 3, 4, 6, 9, 15, 16, 17, 18, 19, 20, 21, 25, 30, 40]))
        if r.random() < 0.6:
            s = s[:r.randint(0, len(s))] + "." + digits(r.choice([0, 1, 2, 5, 15, 16, 17, 20, 35]))
        if r.random() < 0.5:
            s += r.choice(["e", "E"]) + r.choice(["", "+", "-"]) + str(
                r.choice([0, 1, 2, 4, 5, 10, 15, 16, 17, 20, 100, 300, 307, 308, 309, 310, 323, 324, 325, 330, 400, 999, 99999]))
    else:  # a float's shortest text, in a random shape
        f = bits_float(r)
        s = r.choice([repr(f), format(Decimal(repr(f)), "f"), "%.17e" % f, "%.3g" % f])
    if r.random() < 0.15:
        s = r.choice(["", "+", "-"]) + s
    if r.random() < 0.15:
        s += r.choice(["", "e", "e+", "e-", ".", "_", "x", " ", " ", "　", "​", "²"])
    if r.random() < 0.15:
        s = r.choice(["", " ", "\t", " ", " ", "\u0085", "​"]) + s + r.choice(["", " ", "　"])
    if r.random() < 0.1:
        i = r.randint(0, len(s))
        s = s[:i] + r.choice(["_", ",", "é", "٣", "５", "᠎", "\u001c", " ", "﻿",
                               "½", "d", "f", "i", "n", "+", "-", ".", "e", "E", "\u0000", "­"]) + s[i:]
    return s


def float_text(r):
    """A double written the way a program would write it, now and then."""
    f = bits_float(r)
    if r.random() < 0.5:
        return repr(f)
    return format(Decimal(repr(f)), "f")


NUM_FLOAT_SMALL = [0.0, -0.0, 0.5, -0.5, 1.5, 2.5, -2.5, 3.5, -3.7, 0.1, 0.2, 0.3, 1 / 3, -2 / 3, 0.25,
                   1e-4, 1e-5, 1.5e-7, 9.999999999999999e-5, 1e-300, 5e-324, 2.2250738585072014e-308,
                   123.456, 100.0, 1000.0, 0.49999999999999994, -0.49999999999999994, 2.675,
                   0.30000000000000004, 1.0000000000000002, 0.9999999999999999, 4.35, 1.1]
NUM_INT_EDGE = [0, 1, -1, 2, -2, 3, 5, 7, 10, -10, 255, 256, 999, 1000, 65536, 2**31 - 1, 2**31,
                -(2**31), 2**32, 2**53 - 1, 2**53, 2**53 + 1, -(2**53) - 1, 2**62, -(2**62), I64_MAX,
                -I64_MAX, 3037000499, 3037000500, 10**15, 10**16, 10**18, 123456789012345678]
# Values next to the halves (round), the integers (floor, ceil, int) and the i64 limit.
NUM_EDGE_FLOATS = [0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 3.5, -3.5, 0.49999999999999994, -0.49999999999999994,
                   0.5000000000000001, -0.5000000000000001, 1.4999999999999998, 2.4999999999999996,
                   4503599627370495.5, -4503599627370495.5, 4503599627370496.0, -4503599627370496.0,
                   4503599627370497.0, 2.0 ** 53, -(2.0 ** 53), 9007199254740991.0, 0.9999999999999999,
                   -0.9999999999999999, 2.9999999999999996, -2.9999999999999996, 0.0, -0.0, 1e-300, -1e-300,
                   9.223372036854774e18, -9.223372036854775e18, 1e15 + 0.5, 1e16, 9.999999999999998e15,
                   123456.5, -123456.5]
NUM_GOOD_CAND = [
    " 42 ", "-0", "+5", "2.5", "-0.0", "1e3", "1E-3", ".5", "5.", "  -3.25 ", "0.1", "2.5e-7",
    "  8 　", "\t9\n", "007", "-000", "1.", "+.5", "-.5e1", "0e0", "1e+2", "1.5E+2", "100",
    "9223372036854775807", "-9223372036854775808", "9223372036854775807.0", "-9.2233720368547758e18",
    "1e18", "1.7976931348623157e308", "4.9e-324", "2.2250738585072011e-308",
    "0.000000000000000000000000000000001", "123456789.125", "1e-400", "-1e-400", "0e99999999999999",
    "1e0000000000000000000000000005", "  +12.5e+1  ", "9007199254740993", "9007199254740993.0",
    "0.30000000000000004", "1 ", "  9", "\u0085 2 \u0085", "  4", " 1",
    "　-7　", "-0.0e-0", "1" + "0" * 40, "0." + "0" * 30 + "1", "3" * 25, "2." + "7" * 30,
    "1.7976931348623158e308", "2.4703282292062327e-324", "2.4703282292062328e-324", "-2.5e-324",
]
NUM_BAD_CAND = [
    "abc", "", " ", "1_000", "0x1F", "1,5", "1 2", "1.2.3", "e5", "1e", "1e+", "1e-", ".", "+", "-",
    "+-1", "--1", "NaN", "inf", "-inf", "infinity", "1e400", "-1e400", "9223372036854775808",
    "-9223372036854775809", "18446744073709551616", "١٢", "５", "1\u00002", "​5",
    "﻿5", "\u001c5", "᠎5", "5​", "½", "1d5", "12abc", "1e5.5", "1e5e5", "+.", "-.",
    "0x", "1\n2", "1ee5", "+ 5", "- 5", "５.５", "1 000", "\u0000", "é", "1e+-5",
    "--", "5-", "5+", "9223372036854775808.5", "1e-1000000000000000000000",
]
NUM_GOOD = [s for s in NUM_GOOD_CAND if py_parse(s) is not None]
NUM_BAD = [s for s in NUM_BAD_CAND if py_parse(s) is None]
NUM_GOOD_INT = [s for s in NUM_GOOD if py_int_text(s) is not None]
NUM_BAD_INT = [s for s in NUM_GOOD + NUM_BAD if py_int_text(s) is None]
SMALL_INT_TEXTS = ["3", " 4 ", "5.9", "-2.5", "2e0", "6", "0", "1.0", "+3", "-1", "2.99", "4e0"]
# Stdin lines for the input statements: the ones `in con x int` (digits only), `in con x float` and
# `ask ... as number` (parse_number) take, and the junk they refuse (or, for ask, ask again over).
IN_INT_LINES = ["42", " 7 ", "-17", "+5", "\t9\t", "9223372036854775807", "-9223372036854775808", "0",
                "-0", "007", "7\r", " 12 ", "1000", "1.5", "1e3", "abc", "", "9223372036854775808", "+",
                "-", "0x1F", "1_0", "١", "5 5", "  ", "​5", "2.0"]
IN_INT_GOOD = [s for s in IN_INT_LINES if py_i64(s) is not None]
IN_INT_BAD = [s for s in IN_INT_LINES if py_i64(s) is None]
IN_FLT_LINES = ["2.5", "-0.0", "-0", "1e3", "1.5e-7", "  3.25  ", ".5", "5.", "9223372036854775808",
                "1e400", "nan", "inf", "+7", "1_000", "2.5.1", "0.1", "-9.5e3", "abc", "", "--1",
                "​2", "x", "  7\r", "9223372036854775807", "　-4　", "1e-400"]
IN_FLT_GOOD = [s for s in IN_FLT_LINES if py_parse(s) is not None]
IN_FLT_BAD = [s for s in IN_FLT_LINES if py_parse(s) is None]
IN_NUM_JUNK = [s for s in ["hello", "", "x9", "1e400", "1_0", "  ", "nan", "--3", "​5", "1,5", "abc",
                           "inf", "+", "."] if py_parse(s) is None]
IN_TEXT_OK = ["hello", "", "  spaced out  ", "12", "-0.0", "ΑΣ Β", "é\U0001F954",
              "a\u0000b", "x\r", "日本語 テキスト", "\u0085q\u0085",
              " nbsp ", "1e5", "9" * 40]
IN_TEXT_BAD = ["caf\udce9"]  # a lone byte 0xE9: not UTF-8, so the line counts as no line at all


# ---------------------------------------------------------------------------------------------
# Round 6: the error focus. Pools of values that make the runtime errors happen (or not).
# ---------------------------------------------------------------------------------------------

E_INTS = [0, 1, -1, 2, -2, 3, 7, -7, 10, 42, 255, -256, 100, 2**31 - 1, -(2**31), 2**53 + 1,
          10**15, 10**18, 123456789012345678, -999999999999]
E_BIG_POS = [I64_MAX, 2**62, 10**9, 2**32, 3037000500]
E_FLOATS = [0.5, -2.5, 0.1, 1.0, -0.0, 2.5, 1e15, 1e16, 1.5e-7, 1e-5, 123456789.125,
            0.30000000000000004, -1e-300, 1e300, -1e300, 9.5, 100.0, -3.0, 1.0000000000000002,
            5e-324, 2.2250738585072014e-308, 0.0001, 9.999999999999999e-05, 1.7976931348623157e308,
            -1.7976931348623157e308]
E_FRAC = [0.5, -0.5, 1.5, -2.5, 0.1, 0.25, -0.25, 2.5, 1 / 3]
E_TEXTS = ["", "a", "spud", "Hi there", "é", "🥔", "ß", 'x "quoted" y', "line1\nline2", "tab\there",
           "back\\slash", "ΑΣ Β", "a{b}c", "\u0085 nel", "\r cr", "héllo wörld, longer than thirty", "12", " 42 "]
E_LONG = ["x" * 31, "é" * 40, "🥔" * 35, "line one\nline two that goes past thirty characters",
          "ΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣΑΣ", 'quote " inside a text that is quite long indeed']
E_VERY_LONG = ["Q" * 3000 + " the end", "é" * 2000 + "!", "🥔" * 1500]
# The error messages show the first 30 characters of a text: the cut at 29, 30 and 31 characters.
E_EXACT = ["x" * 29, "x" * 30, "x" * 31, "é" * 30, "🥔" * 30, "ab" * 15 + "é", "é" * 29 + "🥔🥔"]
E_UNPARSE = ["abc", "1.2.3", "", "1e", "x y", "  ", "12a", "--5", "nan", "1_000", "0x1F", "inf", "\t"]
E_PARSE = ["42", " 7 ", "2.5", "-0.0", "1e3", "+5", ".5"]
E_PROMPTS = ["n? ", "How many? ", "Go: ", "", "x? ", "Type a number: "]
E_JUNK = ["hello", "x9", "--3", "1,5", "", "  ", "1e400", "nan", "abc"]
E_BAD_INT_LINES = ["abc", "1.5", "", "9223372036854775808", "0x1F", "  x  ", "1e3", "-", "7" * 2500 + "x"]
E_BAD_FLOAT_LINES = ["abc", "1,5", "--2", "", "nan", "1_0"]
E_NAMES = {"n0": "int", "t0": "text", "L0": "list", "z0": "nothing", "b0": "bool", "f0": "float", "NL0": "list"}
E_UNDEF = ["n1", "L1", "t1", "f1", "b1", "z1", "nowhere", "zz_top"]

# (name, argument kinds) for built-ins called with a value they cannot take. The alias names
# (len, length, mash, join, chips, chars, round, floor, ceil) are in the messages too.
E_BAD_CALLS = [
    ("len", ["notlistext"]), ("length", ["notlistext"]), ("reverse", ["notlistext"]),
    ("index_of", ["notlistext", "any"]), ("index_of", ["text", "nottext"]),
    ("upper", ["nottext"]), ("lower", ["nottext"]), ("trim", ["nottext"]), ("peel", ["nottext"]),
    ("chars", ["nottext"]), ("chips", ["nottext"]), ("split", ["nottext"]), ("split", ["text", "nottext"]),
    ("mash", ["notlist"]), ("join", ["notlist"]), ("join", ["list", "nottext"]),
    ("replace", ["nottext", "text", "text"]), ("replace", ["text", "nottext", "text"]),
    ("replace", ["text", "text", "nottext"]), ("starts_with", ["nottext", "text"]),
    ("ends_with", ["text", "nottext"]), ("contains", ["num", "num"]), ("contains", ["bool", "text"]),
    ("contains", ["text", "num"]), ("contains", ["nothing", "list"]),
    ("slice", ["any", "notint"]), ("slice", ["notlistext", "#1"]), ("slice", ["list", "#1", "notint"]),
    ("slice", ["text", "#1", "notint"]),
    ("number", ["notnumtext"]), ("number", ["list"]), ("int", ["notnumtext"]), ("int", ["hugefloat"]),
    ("int", ["list"]), ("float", ["notnumtext"]), ("float", ["nothing"]),
    ("round", ["notnum"]), ("floor", ["notnum"]), ("ceil", ["notnum"]), ("round", ["hugefloat"]),
    ("abs", ["notnum"]), ("abs", ["bigmin"]), ("sqrt", ["notnum"]), ("sqrt", ["negnum"]),
    ("min", ["list0"]), ("max", ["list0"]), ("min", ["num", "text"]), ("max", ["text", "num"]),
    ("min", ["num", "float", "bool"]), ("max", ["mixed"]), ("min", ["mixed"]),
    ("random", ["num"]), ("random", ["frac", "#3"]), ("random", ["#3", "text"]),
    ("random", ["bigmax", "bigmin"]), ("random", ["#5", "#1"]), ("random", ["#-1", "#-2"]),
    ("range", ["frac", "#3"]), ("range", ["text", "#3"]), ("range", ["bigmin_plus", "bigmax"]),
    ("range", ["#0", "#10000001"]), ("range", ["#-10000001", "#0"]),
    ("sort", ["notlist"]), ("sort", ["mixed"]), ("sort", ["nlist"]),
    ("pop", ["notlist"]), ("pop", ["list0"]), ("pick", ["notlist"]), ("pick", ["list0"]),
    ("shuffle", ["notlist"]), ("sum", ["notlist"]), ("sum", ["mixed"]), ("sum", ["overflow_list"]),
]
E_STMT_SITES = [
    (5, "x_add"), (4, "x_sub_text"), (4, "x_sub"), (4, "x_mul_text"), (3, "x_mul"), (3, "x_div0"),
    (3, "x_div"), (2, "x_mod0"), (2, "x_mod"), (3, "x_pow_nan"), (3, "x_pow_big"), (2, "x_pow"),
    (3, "x_neg"), (2, "x_neg_min"), (4, "x_overflow"), (4, "x_cmp"), (3, "x_in"), (3, "x_index_empty"),
    (5, "x_index_oob"), (3, "x_index_pos"), (3, "x_index_cont"), (3, "x_setidx_text"),
    (3, "x_setidx_cont"), (3, "x_setidx_oob"), (2, "x_setidx_pos"), (3, "x_add_stmt"),
    (3, "x_sub_stmt"), (3, "x_remove_cont"), (3, "x_remove_missing"), (4, "x_compound"),
    (4, "x_undef_read"), (2, "x_undef_set"), (2, "x_undef_compound"), (9, "x_builtin"),
    (3, "x_count"), (3, "x_repeat"), (3, "x_foreach"), (3, "x_exit"), (3, "x_sleep"),
    (3, "x_input_eof"), (3, "x_input_int"), (2, "x_input_float"), (3, "x_ask_retry"),
    (3, "x_if_truth"), (2, "x_not"), (2, "x_andor"), (3, "x_say_multi"), (2, "x_interp"),
    (2, "x_depth"), (3, "x_call_then_err"), (3, "x_nested_set"), (2, "x_exit_fn"), (2, "x_give_back_err"),
    (3, "x_input_operand"), (2, "x_order_two"), (2, "x_order_target"),
]
E_COND_SITES = [(4, "c_truth"), (2, "c_not"), (2, "c_cmp"), (2, "c_index"), (2, "c_andor"), (3, "c_userfn"),
                (2, "c_fn_err"), (2, "c_call_then_err"), (2, "c_exit_fn")]
E_STMT_CTX = [(14, "top"), (12, "func"), (9, "count"), (8, "while"), (7, "if"), (5, "ifelse"),
              (6, "elif"), (8, "foreach"), (6, "repeat"), (4, "nested"), (3, "bigout")]
E_COND_CTX = [(4, "ifc"), (3, "elifc"), (3, "whilec")]


class Gen:
    def __init__(self, r, focus="mixed"):
        self.r = r
        self.budget = r.randint(8, 26) if focus == "lists" else r.randint(5, 25)
        self.serial = 0
        self.funcs = []  # (name, arity, template)
        self.scope = {}  # visible variable -> 'num' | 'text' | 'bool' | 'list' | 'counter' | 'any'
        self.input_lines = []
        self.uses_input = False
        self.text_focus = focus == "text"
        self.list_focus = focus == "lists"
        self.control_focus = focus == "control"
        if self.control_focus:
            self.budget = r.randint(10, 30)
        # List focus: most lists are used the way they should be; a program's error rate (the
        # chance of a wrong type or a bad position) is 0 for many programs, so that they run on.
        self.lerr = r.choice([0.0, 0.0, 0.0, 0.02, 0.05, 0.1]) if self.list_focus else 0.0
        # Text focus favours calm values: most text programs should run to their end.
        weights = [75, 20, 5] if self.text_focus else [50, 35, 15]
        if self.list_focus:
            weights = [80, 15, 5]
        if self.control_focus:
            weights = [70, 25, 5]
        self.profile = r.choices(["calm", "edge", "wild"], weights=weights)[0]
        self.p = PROFILES[self.profile]
        # Text focus: how often a built-in gets a wrong-type argument. Chosen per program, so
        # that some programs run to the end and others stop early with an error.
        self.bad_rate = r.choice([0.0, 0.0, 0.02, 0.05, 0.12]) if self.text_focus else 0.2
        # Round 4, control focus: the error rate of conditions, loop headers and calls, and the
        # loop nesting (stop and skip are only made inside a loop, and never in the top level).
        self.cerr = r.choice([0.0, 0.0, 0.0, 0.02, 0.05]) if self.control_focus else 0.0
        self.loop_depth = 0
        self.in_func = False
        # Round 5, focus numbers: the error rate of this program (see n_risky), and its budget.
        self.number_focus = focus == "numbers"
        self.nerr = r.choice([0.0, 0.0, 0.0, 0.01, 0.03]) if self.number_focus else 0.0
        if self.number_focus:
            self.budget = r.randint(10, 24)
        # Round 6, focus errors: the programs that hit one runtime error (see e_program).
        self.error_focus = focus == "errors"
        self.e_defs = []

    # --- expressions -------------------------------------------------------------------------

    def num_vars(self):
        return [n for n, t in self.scope.items() if t == "num"]

    def num_leaf(self, safe=False):
        """A numeric leaf. safe=True: literals only, ints within +-2^53 (for sorted lists)."""
        r = self.r
        k = r.random()
        if not safe and self.num_vars() and k < 0.14:
            return N("var", name=r.choice(self.num_vars()))
        if not safe and self.p["err"] and r.random() < self.p["err"]:
            # Wrong types on purpose: the error messages describe these values.
            j = r.random()
            if j < 0.4:
                return N("text", s=r.choice(TEXT_POOL))
            if j < 0.7:
                return N("bool", b=r.random() < 0.5)
            if j < 0.85:
                return N("nothing")
            return N("list", items=[N("int", n=r.choice(INT_SMALL))])
        if self.profile == "calm":
            if k < 0.45:
                return N("int", n=r.choice(CALM_INTS) if r.random() < 0.6 else r.randint(-50, 50))
            if k < 0.80:
                return N("float", f=r.choice(CALM_FLOATS))
            return N("int", n=r.randint(-20, 20))
        if k < 0.45:
            return N("int", n=rnd_int(r, safe))
        if k < 0.70:
            return N("float", f=r.choice(FLOAT_POOL))
        if k < 0.80:
            return N("float", f=rnd_float(r))
        if not safe and k < 0.84 and self.p["gated"]:
            # The i64 minimum has no literal of its own: (-9223372036854775807) - 1
            return N("bin", op="-", a=N("int", n=-I64_MAX), b=N("int", n=1))
        return N("int", n=r.randint(-20, 20))

    def divisor(self, d, safe):
        r = self.r
        k = r.random()
        if k < self.p["zero_div"]:
            return N("int", n=0)
        if self.profile != "calm" and k < self.p["zero_div"] + 0.05:
            return N("float", f=-0.0)
        if k < 0.6:
            return N("int", n=r.choice([1, -1, 2, -2, 3, -3, 7, 10, -7, 255, -256]))
        if k < 0.7:
            return N("float", f=r.choice([0.5, -0.5, 0.1, 1.0, -1.0, 2.5, 1e15] + ([1e-300] if self.profile != "calm" else [])))
        return self.num(d, safe)

    def base(self, d, safe):
        r = self.r
        k = r.random()
        if self.p["pow_small"]:
            if k < 0.6:
                return N("int", n=r.choice(CALM_BASES[:10]))
            return N("float", f=r.choice(CALM_BASES))
        if k < 0.5:
            pool = [0, 1, -1, 2, -2, 3, -3, 10, 7, -7, 1000, 2**32, -(2**32), I64_MAX, I64_MIN + 1]
            return N("int", n=r.choice(INT_SMALL if safe else pool))
        if k < 0.75:
            return N("float", f=r.choice(FLOAT_POOL))
        return self.num(d, safe)

    def exponent(self):
        r = self.r
        if self.p["pow_small"]:
            return N("int", n=r.choice(CALM_POW_EXPS))
        k = r.random()
        if k < 0.6:
            return N("int", n=r.choice(POW_EXPS))
        if k < 0.85:
            return N("int", n=r.randint(-12, 12))
        if k < 0.95:
            return N("float", f=float(r.randint(-3, 3)))  # integral float exponents only
        return N("float", f=-0.0)

    def num(self, d, safe=False):
        r = self.r
        if d <= 0 or r.random() < 0.3:
            return self.num_leaf(safe)
        if self.text_focus and not safe and r.random() < 0.15:
            return self.t_num(d)
        if self.control_focus and not safe and self.funcs and r.random() < 0.12:
            return self.c_call_expr(d)
        k = r.random()
        if k < 0.26:
            return N("bin", op=r.choice(["+", "-", "*"]), a=self.num(d - 1, safe), b=self.num(d - 1, safe))
        if k < 0.38:
            return N("bin", op=r.choice(["/", "%"]), a=self.num(d - 1, safe), b=self.divisor(d - 1, safe))
        if k < 0.50:
            return N("bin", op="^", a=self.base(d - 1, safe), b=self.exponent())
        if k < 0.53:
            return N("neg", a=self.num(d - 1, safe))
        if k < 0.66:
            name = r.choice(["abs", "sqrt", "round", "floor", "ceil", "int", "float"])
            arg = self.num(d - 1, safe)
            if name == "sqrt" and self.profile == "calm":
                arg = N("call", name="abs", args=[arg])  # no negative roots in calm programs
            return N("call", name=name, args=[arg])
        if k < 0.72:
            return N("call", name=r.choice(["min", "max"]), args=[self.num(d - 1, safe), self.num(d - 1, safe)])
        if k < 0.75 and not safe:
            return N("call", name="sum", args=[self.listexpr(d - 1, True)])
        pool = self.funcs
        if self.list_focus and not self.l_err():
            pool = [f for f in self.funcs if f[2] != "lfun"]
        if k < 0.78 and pool:
            name, arity, tmpl = r.choice(pool)
            if tmpl == "arith":
                args = [self.num(d - 1, safe) for _ in range(arity)]
            elif tmpl in ("lfun", "walk"):
                args = [self.l_list(max(d - 1, 0))]
            else:
                args = [N("int", n=r.randint(-2, 25))]
            return N("call", name=name, args=args)
        if k < 0.82:
            pool = CALM_TEXT_NUMS if self.profile == "calm" else NUMTEXT_POOL
            return N("call", name=r.choice(["number", "int", "float"]), args=[N("text", s=r.choice(pool))])
        if k < 0.85 and not safe:
            return N("call", name="length", args=[self.listexpr(d - 1, False)])
        if k < 0.88 and not safe:
            lo = rnd_int(r, False) if self.profile != "calm" else r.randint(-100, 100)
            hi = lo + r.choice([0, 1, 5, 2**40, I64_MAX])
            if hi > I64_MAX:
                hi = lo
            if r.random() < 0.1:
                return N("call", name="random", args=[])
            return N("call", name="random", args=[N("int", n=lo), N("int", n=hi)])
        return N("bin", op=r.choice(["+", "-", "*", "/", "%"]), a=self.num_leaf(safe), b=self.num_leaf(safe))

    def text(self, d):
        if self.text_focus:
            return self.t_text(d)
        r = self.r
        k = r.random()
        if k < 0.3:
            return N("text", s=r.choice(TEXT_POOL))
        if k < 0.55:
            parts = []
            if r.random() < 0.6:
                parts.append(r.choice(["x = ", "[", "v:", "{{", "\t"]))
            parts.append(self.num(max(d - 1, 0)))
            if r.random() < 0.5:
                parts.append(r.choice([" end", "]", "}}", "!"]))
            if r.random() < 0.2:
                parts.append(N("text", s=r.choice(TEXT_POOL)))
            return N("interp", parts=parts)
        if k < 0.7:
            if r.random() < 0.5:
                return N("bin", op="+", a=N("text", s=r.choice(TEXT_POOL)), b=self.num(max(d - 1, 0)))
            return N("bin", op="+", a=self.num(max(d - 1, 0)), b=N("text", s=r.choice(TEXT_POOL)))
        if k < 0.78:
            return N("call", name="text", args=[self.num(max(d - 1, 0))])
        if k < 0.84:
            return N("call", name="join", args=[self.listexpr(max(d - 1, 0), False)])
        if k < 0.9:
            return N("call", name=r.choice(["upper", "lower"]), args=[N("text", s=r.choice(TEXT_POOL))])
        lo = 0 if self.profile == "calm" else -1
        return N("bin", op="*", a=N("text", s=r.choice(TEXT_POOL)), b=N("int", n=r.randint(lo, 4)))

    def listexpr(self, d, safe):
        """A list. safe=True: literal items only, so that sorting never mixes big ints with floats."""
        r = self.r
        if self.list_focus:
            return self.l_numlist(d) if safe else self.l_list(d)
        if self.text_focus and not safe and r.random() < 0.3:
            return self.t_list(d)
        k = r.random()
        if k < 0.45:
            n = r.randint(0, 5)
            if safe:
                items = [self.num_leaf(True) for _ in range(n)]
            else:
                items = [self.num(max(d - 1, 0), False) for _ in range(n)]
            return N("list", items=items)
        if k < 0.6:
            return N("call", name="range", args=[N("int", n=r.randint(-3, 3)), N("int", n=r.randint(-3, 6))])
        if k < 0.7:
            return N("call", name="sort", args=[self.listexpr(max(d - 1, 0), True)])
        if k < 0.8:
            return N("call", name="reverse", args=[self.listexpr(max(d - 1, 0), safe)])
        if k < 0.9 or safe:
            return N("call", name="copy", args=[self.listexpr(max(d - 1, 0), safe)])
        return N("call", name="chips", args=[N("text", s=r.choice(TEXT_POOL))])

    def boolean(self, d):
        r = self.r
        if self.text_focus and r.random() < 0.3:
            return self.t_bool(d)
        if self.list_focus and r.random() < 0.3:
            return self.l_bool(d)
        k = r.random()
        if d <= 0 or k < 0.5:
            op = r.choice(["==", "!=", "<", ">", "<=", ">=", "==", "<", ">"])
            node = N("bin", op=op, a=self.num(max(d - 1, 0)), b=self.num(max(d - 1, 0)))
            if op == "==" and r.random() < 0.2:
                node.f["kw"] = "is"
            return node
        if k < 0.58:
            return N("bin", op=r.choice(["==", "<", ">=", "!="]), a=self.text(max(d - 1, 0)), b=self.text(max(d - 1, 0)))
        if k < 0.66:
            return N("bin", op=r.choice(["in", "notin"]), a=self.num(max(d - 1, 0)), b=self.listexpr(max(d - 1, 0), False))
        if k < 0.74:
            return N("bin", op=r.choice(["and", "or"]), a=self.boolean(d - 1), b=self.boolean(d - 1))
        if k < 0.80:
            return N("not", a=self.boolean(d - 1))
        if k < 0.9:
            return N("bool", b=r.random() < 0.5)
        return N("bin", op="==", a=self.num_leaf(), b=self.num_leaf())

    def typed_value(self, d):
        r = self.r
        if self.text_focus:
            return self.text_typed_value(d)
        if self.list_focus:
            return self.list_typed_value(d)
        k = r.random()
        if k < 0.62:
            return "num", self.num(d)
        if k < 0.76:
            return "text", self.text(d)
        if k < 0.84:
            return "bool", self.boolean(d)
        if k < 0.92:
            return "list", self.listexpr(d, False)
        if self.p["gated"] and r.random() < 0.3:
            return "num", N("nothing")
        return "num", self.num(d)

    # --- statements --------------------------------------------------------------------------

    # --- round 3: the list focus -------------------------------------------------------------
    # Most list operations are chosen to work: positions inside the list, lists that are not
    # empty, numbers where numbers are wanted. Each program has an error rate (self.lerr); when
    # l_err() says yes, a wrong type or a bad position goes in, so the error messages get tested.

    def l_err(self):
        return self.r.random() < self.lerr

    def any_vars(self):
        return [n for n, t in self.scope.items() if t == "any"]

    def tie_num(self):
        v = self.r.choice(TIE_NUMS)
        return N("int", n=v) if isinstance(v, int) else N("float", f=v)

    def l_scalar(self, safe=False):
        """One item: a number, a text, a truth or nothing. safe: ints within +-2^53 only."""
        r = self.r
        k = r.random()
        if k < 0.42:
            big = not safe and r.random() < 0.15
            return N("int", n=r.choice(LIST_BIG if big else LIST_SMALL))
        if k < 0.60:
            return N("float", f=r.choice(LIST_FLOATS))
        if k < 0.82:
            return N("text", s=rnd_utext(r) if r.random() < 0.2 else r.choice(LIST_TEXTS))
        if k < 0.92:
            return N("bool", b=r.random() < 0.5)
        return N("nothing")

    def l_item(self, d):
        if d > 0 and self.r.random() < 0.3:
            return self.l_literal(d - 1)
        return self.l_scalar()

    def l_literal(self, d, least=0):
        """A list written out: up to eight items (at least `least`), some of them lists again."""
        n = max(self.r.choice([0, 0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 8]), least)
        return N("list", items=[self.l_item(d) for _ in range(n)])

    def l_pos(self, name=None):
        """A position in a list: mostly inside it (small, or the last item when the list's name
        is given). With l_err: past the end, the int edges, or the wrong type."""
        r = self.r
        if self.l_err():
            k = r.random()
            if k < 0.45:
                return N("int", n=r.choice(TEXT_INTS))
            if k < 0.75:
                return N("int", n=r.randint(-9, 12))
            if k < 0.9:
                return N("float", f=r.choice([0.0, 1.0, -0.5]))
            return N("text", s=r.choice(LIST_TEXTS))
        k = r.random()
        if name is not None and k < 0.25:
            last = N("call", name="length", args=[N("var", name=name)])
            return N("bin", op="-", a=last, b=N("int", n=1))
        if k < 0.7:
            return N("int", n=r.choice([0, 0, -1]))
        return N("int", n=r.randint(1, 2))

    def l_slice_bound(self):
        r = self.r
        if self.l_err() and r.random() < 0.5:
            return N("int", n=r.choice(TEXT_INTS))
        return N("int", n=r.randint(-6, 8))

    def l_range(self):
        """range(a, b): small, descending now and then. With l_err: the gap edges (past ten
        million is an error; a gap up to ten million would make a 160 MB list, so it is shrunk)."""
        r = self.r
        if self.l_err() and r.random() < 0.5:
            a, b = r.choice(TEXT_INTS), r.choice(TEXT_INTS)
            if 200 < abs(a - b) <= 10_000_000:
                b = a + r.choice([3, 9]) if a < I64_MAX - 20 else a - 9
            return N("call", name="range", args=[N("int", n=a), N("int", n=b)])
        lo = r.randint(-4, 4)
        return N("call", name="range", args=[N("int", n=lo), N("int", n=lo + r.randint(-6, 14))])

    def l_numlist(self, d):
        """A list of numbers only (for sum): tie-heavy literals, ranges, and copies of them."""
        r = self.r
        k = r.random()
        if d > 0 and k < 0.2:
            return N("call", name=r.choice(["reverse", "copy", "shuffle"]), args=[self.l_numlist(d - 1)])
        if d > 0 and k < 0.3:
            return N("call", name="slice", args=[self.l_numlist(d - 1), N("int", n=r.randint(-4, 4))])
        if k < 0.5:
            return N("list", items=[self.tie_num() for _ in range(r.randint(0, 9))])
        if k < 0.7:
            return self.l_range()
        if self.l_err() and r.random() < 0.5:
            # two big ints: their sum is past the i64 range (an error)
            return N("list", items=[N("int", n=r.choice(LIST_BIG)), N("int", n=r.choice(LIST_BIG))])
        return N("list", items=[self.tie_num() for _ in range(r.randint(1, 5))])

    def l_sortable(self, d):
        """A list for sort(): numbers only, or texts only, so that the order is consistent. Long
        lists (21 to 45 items) go through the merge sort, and the tie-heavy ones test stability.
        With l_err: a mix, which is an error."""
        r = self.r
        k = r.random()
        if k < 0.22:
            return N("list", items=[self.tie_num() for _ in range(r.randint(21, 45))])
        if k < 0.42:
            return N("list", items=[self.tie_num() for _ in range(r.randint(2, 9))])
        if k < 0.55:
            return N("list", items=[N("text", s=r.choice(LIST_TEXTS)) for _ in range(r.randint(0, 24))])
        if k < 0.66:
            lo = r.randint(-5, 5)
            return N("call", name="range", args=[N("int", n=lo), N("int", n=lo + r.choice([-30, -21, -4, 0, 4, 20, 24]))])
        if k < 0.72 and d > 0:
            return N("call", name=r.choice(["reverse", "copy", "shuffle"]), args=[self.l_sortable(d - 1)])
        if k < 0.78 and d > 0:
            return N("call", name="slice", args=[self.l_sortable(d - 1), N("int", n=r.randint(-4, 4))])
        if k < 0.84 and d > 0:
            return N("bin", op="+", a=self.l_sortable(d - 1), b=self.l_sortable(d - 1))
        if self.l_err():
            return N("list", items=[self.l_scalar(True) for _ in range(r.randint(1, 4))])
        return N("list", items=[self.tie_num() for _ in range(r.randint(0, 9))])

    def l_list(self, d):
        """A list-valued expression: a literal, a list variable (an alias, not a copy), a list
        built-in, a function that gives back its list argument, or an item that is a list."""
        r = self.r
        names = self.list_vars()
        if d <= 0:
            if names and r.random() < 0.6:
                return N("var", name=r.choice(names))
            return self.l_literal(0, 1)
        k = r.random()
        if k < 0.22 and names:
            return N("var", name=r.choice(names))
        if k < 0.42:
            return self.l_literal(d, 1)
        if k < 0.47:
            return self.l_range()
        if k < 0.53:
            return N("call", name="sort", args=[self.l_sortable(d - 1)])
        if k < 0.59:
            return N("call", name="reverse", args=[self.l_list(d - 1)])
        if k < 0.64:
            return N("call", name="copy", args=[self.l_list(d - 1)])
        if k < 0.69:
            return N("call", name="shuffle", args=[self.l_list(d - 1)])
        if k < 0.76:
            args = [self.l_list(d - 1), self.l_slice_bound()]
            if r.random() < 0.6:
                args.append(self.l_slice_bound())
            return N("call", name="slice", args=args)
        if k < 0.80:
            return N("bin", op="+", a=self.l_list(d - 1), b=self.l_list(d - 1))
        if k < 0.84:
            text = N("text", s=r.choice(LIST_SPLIT_TEXTS))
            if r.random() < 0.5:
                return N("call", name="split", args=[text, N("text", s=r.choice(SEPS))])
            return N("call", name=r.choice(["chars", "chips", "split"]), args=[text])
        lf = [f for f in self.funcs if f[2] == "lfun"]
        if k < 0.89 and lf:
            name, _, _ = r.choice(lf)
            return N("call", name=name, args=[self.l_list(d - 1)])
        if k < 0.94:
            # a list of lists, then one of its items (a list, or not)
            outer = N("list", items=[self.l_literal(d - 1, 1) for _ in range(r.randint(1, 3))])
            return N("index", a=outer, idx=N("int", n=r.randint(-len(outer.f["items"]), len(outer.f["items"]) - 1)))
        if k < 0.97 or not self.l_err():
            return N("index", a=self.l_list(d - 1), idx=self.l_pos())
        # the wrong type: copy() gives a non-list back unchanged, the others are errors
        return N("call", name=r.choice(["copy", "reverse", "sort"]), args=[self.l_scalar()])

    def l_any(self, d):
        """Any value: a scalar, a number, a list, a text, a truth, or a variable that holds any value."""
        r = self.r
        if d <= 0:
            return self.l_scalar()
        anyv = self.any_vars()
        k = r.random()
        if anyv and k < 0.15:
            return N("var", name=r.choice(anyv))
        if k < 0.45:
            return self.l_scalar()
        if k < 0.55:
            return self.num(d - 1)
        if k < 0.6:
            # min or max: a list of numbers (ties on purpose) or of texts, or two values
            name = r.choice(["min", "max"])
            if r.random() < 0.5:
                if r.random() < 0.7:
                    items = [self.tie_num() for _ in range(r.randint(1, 6))]
                else:
                    items = [N("text", s=r.choice(LIST_TEXTS)) for _ in range(r.randint(1, 5))]
                return N("call", name=name, args=[N("list", items=items)])
            if r.random() < 0.5:
                return N("call", name=name, args=[self.tie_num(), self.tie_num()])
            return N("call", name=name, args=[self.l_scalar(), self.l_scalar()])
        if k < 0.65:
            # pick from a list that is never empty
            return N("call", name="pick", args=[self.l_literal(d - 1, 1)])
        if k < 0.8:
            return self.l_list(d)
        if k < 0.9:
            return self.text(d - 1)
        return self.l_bool(d - 1)

    def l_bool(self, d):
        """Truths about lists: deep equality (2 == 2.0), membership, contains, is, and < (an error)."""
        r = self.r
        d1 = max(d - 1, 0)
        k = r.random()
        if k < 0.3:
            op = r.choice(["==", "!=", "==", "!=", "is"])
            node = N("bin", op="==" if op == "is" else op, a=self.l_list(d1), b=self.l_list(d1))
            if op == "is":
                node.f["kw"] = "is"
            return node
        if k < 0.5:
            return N("bin", op=r.choice(["in", "notin"]), a=self.l_any(d1), b=self.l_list(d1))
        if k < 0.6:
            return N("bin", op=r.choice(["==", "!="]), a=self.l_list(d1), b=self.l_any(d1))
        if k < 0.68:
            if self.l_err():
                return N("bin", op=r.choice(["<", ">=", ">"]), a=self.l_list(d1), b=self.l_list(d1))
            return N("bin", op=r.choice(["==", "!="]), a=self.l_list(d1), b=self.l_list(d1))
        if k < 0.78 and self.l_err():
            return N("not", a=self.l_list(d1))
        if k < 0.8:
            idx = N("call", name="index_of", args=[self.l_list(d1), self.l_any(d1)])
            return N("bin", op="==", a=idx, b=N("int", n=r.choice([-1, 0, 1, 2])))
        return N("call", name="contains", args=[self.l_list(d1), self.l_any(d1)])

    def l_text(self, d):
        """Text made from lists: join, mash, text(), interpolation, and + with a list."""
        r = self.r
        d1 = max(d - 1, 0)
        k = r.random()
        if k < 0.2:
            args = [self.l_list(d1)]
            if r.random() < 0.5:
                args.append(N("text", s=r.choice(SEPS)))
            return N("call", name="join", args=args)
        if k < 0.3:
            return N("call", name="mash", args=[self.l_list(d1)])
        if k < 0.45:
            return N("call", name="text", args=[self.l_any(d1)])
        if k < 0.7:
            parts = [r.choice(["L: ", "[", "{{", "\t", "x"]), self.l_any(d1)]
            if r.random() < 0.5:
                parts.append(r.choice(["]", " end", "}}"]))
            return N("interp", parts=parts)
        if k < 0.85:
            return N("bin", op="+", a=N("text", s=r.choice(TEXT_POOL)), b=self.l_list(d1))
        return self.text(d)

    def list_typed_value(self, d):
        r = self.r
        k = r.random()
        if k < 0.42:
            return "list", self.l_list(d)
        if k < 0.56:
            return "num", self.num(d)
        if k < 0.7:
            return "text", self.l_text(d)
        if k < 0.82:
            return "bool", self.l_bool(d)
        if k < 0.92:
            return "any", self.l_any(d)
        return "num", N("nothing")

    def l_target(self, any_ok=False):
        """(name, index path) of a list place: a list variable, or (rarely) an item of it. any_ok:
        a loop variable or a popped value may be the place too (for add and remove only)."""
        r = self.r
        names = self.list_vars()
        if any_ok and self.any_vars() and r.random() < 0.3:
            names = self.any_vars()
        if not names:
            return None
        name = r.choice(names)
        if r.random() < 0.88:
            return name, []
        return name, [self.l_pos(name)] + ([self.l_pos()] if r.random() < 0.3 else [])

    def l_place(self, name, idxs):
        """The place name[i][j] read as an expression."""
        e = N("var", name=name)
        for ix in idxs:
            e = N("index", a=e, idx=ix.clone())
        return e

    def list_opts(self):
        return [
            (14, self.s_say), (5, self.s_l_new), (5, self.s_set), (9, self.s_l_add),
            (4, self.s_l_remove), (5, self.s_l_setpath), (4, self.s_l_compound), (2, self.s_l_pop),
            (4, self.s_l_foreach), (3, self.s_l_count), (2, self.s_while), (4, self.s_if),
            (3, self.s_l_call), (2, self.s_count), (2, self.s_repeat), (1, self.s_input), (1, self.s_misc),
            (2, self.s_addsub), (2, self.s_compound), (1, self.s_new),
            (2, self.s_l_grow), (1, self.s_l_deep), (2, self.s_l_while),
        ]

    def s_l_new(self, depth):
        r = self.r
        k = r.random()
        if k < 0.6:
            name, t, e = "L%d" % r.randrange(4), "list", self.l_list(3)
        elif k < 0.8:
            name, t, e = "n%d" % r.randrange(3), "num", self.num(2)
        else:
            name, t, e = "t%d" % r.randrange(2), "text", self.l_text(2)
        self.scope[name] = t
        return [N("new", name=name, e=e)]

    def s_l_add(self, depth):
        r = self.r
        tgt = self.l_target(any_ok=True)
        if tgt is None:
            return self.s_l_new(depth)
        name, idxs = tgt
        k = r.random()
        if k < 0.5:
            e = self.l_scalar()
        elif k < 0.7:
            e = self.num(2)
        elif k < 0.85:
            e = self.l_literal(2)
        else:
            e = self.l_list(2)  # another list, not a copy: it lives on inside this one
        return [N("add", e=e, name=name, idxs=idxs)]

    def s_l_remove(self, depth):
        r = self.r
        tgt = self.l_target(any_ok=True)
        if tgt is None:
            return self.s_l_new(depth)
        name, idxs = tgt
        if not self.l_err():
            # A value that is in the list: it goes in first, then the first equal item goes out.
            e = self.l_scalar() if r.random() < 0.6 else self.l_literal(1, 1)
            return [N("add", e=e, name=name, idxs=[ix.clone() for ix in idxs]),
                    N("remove", e=e.clone(), name=name, idxs=[ix.clone() for ix in idxs])]
        e = self.l_scalar() if r.random() < 0.7 else self.num(1)
        return [N("remove", e=e, name=name, idxs=idxs)]

    def s_l_setpath(self, depth):
        r = self.r
        tgt = self.l_target()
        if tgt is None:
            return self.s_l_new(depth)
        name, idxs = tgt
        out = []
        if not idxs and not self.l_err():
            out.append(N("add", e=self.l_scalar(), name=name, idxs=[]))  # so the list is not empty
        path = idxs + [self.l_pos(None if idxs else name)]
        k = r.random()
        if k < 0.6:
            e = self.l_scalar()
        elif k < 0.8:
            e = self.l_literal(2)
        else:
            e = self.num(2)
        form = "=" if r.random() < 0.5 else "to"
        return out + [N("set", name=name, idxs=path, e=e, form=form)]

    def s_l_compound(self, depth):
        r = self.r
        tgt = self.l_target()
        if tgt is None:
            return self.s_compound(depth)
        name, idxs = tgt
        out = []
        if not idxs and not self.l_err():
            out.append(N("add", e=self.l_scalar(), name=name, idxs=[]))  # so the list is not empty
        if r.random() < 0.2:
            # Drawn twice: the target is read, then written, and each time its index is evaluated.
            pos = N("call", name="random", args=[N("int", n=0), N("int", n=3 if self.l_err() else 1)])
        else:
            pos = self.l_pos(None if idxs else name)
        op = r.choice(["+=", "+=", "-=", "*=", "/="])
        if op == "+=" and r.random() < 0.5:
            e = self.l_scalar()  # a text joins, a list gets the item pushed, a number adds
        elif op == "/=":
            e = self.divisor(2, False)
        else:
            e = self.num(2)
        return out + [N("compound", name=name, idxs=idxs + [pos], op=op, e=e)]

    def s_l_pop(self, depth):
        r = self.r
        tgt = self.l_target()
        if tgt is None:
            return self.s_l_new(depth)
        name, idxs = tgt
        out = []
        if not self.l_err():
            # A value goes in first, so that the pop has an item to take.
            out.append(N("add", e=self.l_scalar(), name=name, idxs=[ix.clone() for ix in idxs]))
        call = N("call", name="pop", args=[self.l_place(name, idxs)])
        if r.random() < 0.5:
            out.append(N("say", style="say", args=[call]))
        else:
            vn = "p%d" % self.serial
            self.serial += 1
            self.scope[vn] = "any"
            out.append(N("new", name=vn, e=call))
        return out

    def s_l_foreach(self, depth):
        """for each over a list (or a list made on the spot). The body may change the list: the
        loop still walks the items it started with."""
        r = self.r
        names = self.list_vars()
        src = N("var", name=r.choice(names)) if names and r.random() < 0.6 else self.l_list(2)
        name = "c%d" % self.serial
        self.serial += 1
        self.scope[name] = "any"
        body = self.block(depth + 1)
        self.scope.pop(name, None)
        return [N("foreach", var=name, e=src, body=body)]

    def s_l_count(self, depth):
        """count i from 0 to (length - 1): say each item (the top is read once, before the loop)."""
        r = self.r
        names = self.list_vars()
        if not names:
            return self.s_count(depth)
        name = r.choice(names)
        var = "i%d" % self.serial
        self.serial += 1
        self.scope[var] = "num"
        top = N("bin", op="-", a=N("call", name="length", args=[N("var", name=name)]), b=N("int", n=1))
        body = [N("say", style="say", args=[N("index", a=N("var", name=name), idx=N("var", name=var))])]
        if r.random() < 0.4:
            body.extend(self.block(depth + 1))
        self.scope.pop(var, None)
        return [N("count", var=var, a=N("int", n=0), b=top, step=None, body=body)]

    def s_l_while(self, depth):
        """while length(L) < k: add (the list grows each pass), or while length(L) > 0: pop(L)."""
        r = self.r
        names = self.list_vars()
        if not names or depth > 0:
            return self.s_l_new(depth)
        name = r.choice(names)
        place = N("var", name=name)
        if r.random() < 0.5:
            cond = N("bin", op="<", a=N("call", name="length", args=[place]), b=N("int", n=r.randint(1, 6)))
            body = [N("add", e=self.l_scalar(True), name=name, idxs=[])]
        else:
            cond = N("bin", op=">", a=N("call", name="length", args=[place]), b=N("int", n=0))
            body = [N("say", style="say", args=[N("call", name="pop", args=[N("var", name=name)])])]
        return [N("while", cond=cond, body=body)]

    def s_l_grow(self, depth):
        """A loop that adds thousands of items: the list is reallocated and collected on the way."""
        r = self.r
        names = self.list_vars()
        if not names or depth > 0:
            return self.s_l_new(depth)
        name = r.choice(names)
        var = "i%d" % self.serial
        self.serial += 1
        self.scope[var] = "num"
        item = N("var", name=var) if r.random() < 0.5 else self.l_scalar(True)
        self.scope.pop(var, None)
        n = r.choice([50, 300, 1200, 3000])
        return [N("count", var=var, a=N("int", n=1), b=N("int", n=n), step=None,
                  body=[N("add", e=item, name=name, idxs=[])])]

    def s_l_deep(self, depth):
        """A list nested many levels deep (each one holds the one before), then printed, or
        compared with an equal chain built the same way."""
        r = self.r
        if depth > 0:
            return self.s_l_new(depth)
        # Very deep chains (250,000 levels) are only compared: the interpreter prints a deep list
        # in quadratic time, but it compares one in linear time, and so does the baker.
        k = r.choice([50, 400, 1500, 4000, 250000])

        def chain(nm):
            vr = "i%d" % self.serial
            self.serial += 1
            return [N("new", name=nm, e=N("nothing")),
                    N("count", var=vr, a=N("int", n=1), b=N("int", n=k), step=None,
                      body=[N("set", name=nm, idxs=[], e=N("list", items=[N("var", name=nm)]), form="to")])]

        name = "D%d" % self.serial
        self.serial += 1
        out = chain(name)
        self.scope[name] = "any"
        if r.random() < 0.5 and k <= 4000:
            out.append(N("say", style="say", args=[N("var", name=name)]))
        else:
            other = "E%d" % self.serial
            self.serial += 1
            out += chain(other)
            self.scope[other] = "any"
            out.append(N("say", style="say", args=[N("bin", op="==", a=N("var", name=name), b=N("var", name=other))]))
        return out

    def s_l_call(self, depth):
        """A call to a function that adds to its list argument: the caller's list changes too."""
        r = self.r
        lf = [f for f in self.funcs if f[2] == "lfun"]
        if not lf:
            return self.s_say(depth)
        name, _, _ = r.choice(lf)
        names = self.list_vars()
        arg = N("var", name=r.choice(names)) if names and r.random() < 0.7 else self.l_list(2)
        return [N("callstmt", name=name, args=[arg])]

    # --- round 4: the control focus ----------------------------------------------------------
    # Control flow. Loops: count with steps (down, and the i64 edges), repeat (a count made
    # from a number), while with a counter (the counter goes up in the first statement of the
    # body, so skip and stop are safe; the condition has a second part that is read only on some
    # passes, and that is an error on a later pass when the error rate says so), for each over
    # lists and text (the list may change inside the loop). stop and skip, if / otherwise if
    # chains whose later conditions can fail, functions (linear recursion up to the depth
    # limit, give back from inside a loop, locals that hide a global, a local read before its
    # new var), and the line numbers of all of it. Every loop is bounded, and a recursive
    # function calls itself once, outside every loop, so that a run cannot take forever.

    def c_err(self):
        return self.r.random() < self.cerr

    def c_bad(self):
        """A value that is not a truth: a condition with it is an error."""
        r = self.r
        k = r.random()
        if k < 0.4:
            return N("text", s=r.choice(["yes", "no", "1", ""]))
        if k < 0.8:
            return N("int", n=r.choice([0, 1, -3, 2]))
        return N("nothing")

    def c_scalar(self):
        r = self.r
        k = r.random()
        if k < 0.5:
            return N("int", n=r.randint(-5, 9))
        if k < 0.8:
            return N("text", s=r.choice(["a", "b", "spud", "", "x y"]))
        return N("bool", b=r.random() < 0.5)

    def c_not_whole(self):
        """A value that is not a whole number: a count, repeat or exit with it is an error."""
        r = self.r
        k = r.random()
        if k < 0.3:
            return N("text", s=r.choice(["yes", "7", ""]))
        if k < 0.5:
            return N("bool", b=r.random() < 0.5)
        if k < 0.7:
            return N("nothing")
        return N("float", f=r.choice([2.5, -0.5, 1.0]))

    def loop_block(self, depth):
        """The body of a loop: stop and skip may be made in it."""
        self.loop_depth += 1
        try:
            return self.block(depth)
        finally:
            self.loop_depth -= 1

    def in_function(self, params, make):
        """Run make() with the scope of a function body: the params, and two of the globals that
        the top level makes first (n0 and t0). The list L0 stays out of it: a recursive function
        that walked and changed a list would double the list at every call level."""
        saved = (self.scope, self.in_func, self.loop_depth)
        self.scope = {p: "num" for p in params}
        self.scope.update({"n0": "num", "t0": "text"})
        self.in_func = True
        self.loop_depth = 0
        try:
            return make()
        finally:
            self.scope, self.in_func, self.loop_depth = saved

    def s_c_jump(self, depth):
        """stop / skip (or their other spellings), usually inside an if. Only inside a loop."""
        r = self.r
        if self.loop_depth <= 0:
            return self.s_say(depth)
        # quit_loop is a plain break only inside an if: at the head of a "loop do" body it closes
        # the block (the v0.2 rule), so it is not used there.
        if r.random() < 0.7:
            node = N("jump", word=r.choice(["stop", "skip", "break", "continue", "quit_loop"]))
            return [N("if", branches=[N("branch", cond=self.boolean(1), body=[node])], else_body=None)]
        return [N("jump", word=r.choice(["stop", "skip", "break", "continue"]))]

    def s_c_return(self, depth):
        """give back: inside a function only (a number, a text, or nothing)."""
        r = self.r
        if not self.in_func:
            return self.s_say(depth)
        k = r.random()
        if k < 0.1:
            return [N("return", e=None)]
        if k < 0.2:
            return [N("return", e=N("text", s=r.choice(TEXT_POOL)))]
        return [N("return", e=self.num(2))]

    def s_c_if(self, depth):
        """if, otherwise if (up to four branches) and otherwise. With the error rate, a later
        condition is not a truth, and the error is on that branch's own line."""
        r = self.r
        branches = []
        for _ in range(r.choice([1, 1, 2, 2, 3, 4])):
            cond = self.c_bad() if self.c_err() and r.random() < 0.5 else self.boolean(2)
            branches.append(N("branch", cond=cond, body=self.block(depth + 1)))
        else_body = self.block(depth + 1) if r.random() < 0.4 else None
        return [N("if", branches=branches, else_body=else_body)]

    def s_c_while(self, depth):
        """while with a counter. The counter goes up in the first statement of the body. Often
        the condition has a second part, read only on some passes; with the error rate it is a
        value that is not a truth, so the error comes on a later pass."""
        r = self.r
        w = "w%d" % self.serial
        self.serial += 1
        k = r.randint(1, 4)
        cond = N("bin", op="<", a=N("var", name=w), b=N("int", n=k))
        if r.random() < 0.4:
            j = r.randint(0, k)
            late = self.c_bad() if self.c_err() else N("bin", op="!=", a=N("var", name=w), b=N("int", n=j))
            early = N("bin", op="<", a=N("var", name=w), b=N("int", n=j))
            cond = N("bin", op="and", a=cond, b=N("bin", op="or", a=early, b=late))
        self.scope[w] = "counter"
        body = [N("set", name=w, e=N("bin", op="+", a=N("var", name=w), b=N("int", n=1)), form="to")]
        body += self.loop_block(depth + 1)
        self.scope.pop(w, None)
        return [N("new", name=w, e=N("int", n=0)), N("while", cond=cond, body=body)]

    def s_c_repeat(self, depth):
        """repeat a count, or a count made from a number (its remainder on 4: -3 to 3)."""
        r = self.r
        globs = [f for f in self.funcs if f[2] == "glob"]
        if globs and r.random() < 0.1 and not self.c_err():
            name, _, _ = r.choice(globs)
            # the count is read once, before the body changes n0 (kept small: a remainder on 3)
            times = N("bin", op="%", a=N("call", name=name, args=[N("int", n=r.randint(0, 3))]), b=N("int", n=3))
        elif self.c_err() and r.random() < 0.4:
            times = self.c_not_whole()
        elif r.random() < 0.3:
            times = N("bin", op="%", a=self.num(1), b=N("int", n=4))
        else:
            times = N("int", n=r.choice([0, 1, 2, 3, 4, -1, -5]))
        return [N("repeat", e=times, body=self.loop_block(depth + 1))]

    def s_c_count(self, depth):
        """count, now and then with a from, to or by that is not a whole number (an error, with
        the error rate). The from is checked before the to, so both can be bad. Also now and then
        the bounds call a function that changes the global n0: the header is read in order, and
        the bounds are kept small (a remainder on 4) so that the loop ends."""
        r = self.r
        globs = [f for f in self.funcs if f[2] == "glob"]
        if globs and r.random() < 0.15 and not self.c_err():
            var = "i%d" % self.serial
            self.serial += 1
            name, _, _ = r.choice(globs)
            frm = N("bin", op="%", a=N("call", name=name, args=[N("int", n=r.randint(0, 3))]), b=N("int", n=4))
            to = N("bin", op="%", a=N("var", name="n0"), b=N("int", n=4))
            step = N("bin", op="%", a=N("call", name=name, args=[N("int", n=r.randint(0, 3))]), b=N("int", n=3))
            self.scope[var] = "num"
            body = self.loop_block(depth + 1)
            self.scope.pop(var, None)
            return [N("count", var=var, a=frm, b=to, step=step if r.random() < 0.6 else None, body=body)]
        if not (self.c_err() and r.random() < 0.4):
            return self.s_count(depth)
        var = "i%d" % self.serial
        self.serial += 1
        k = r.random()
        frm = self.c_not_whole() if k < 0.4 else N("int", n=r.randint(-2, 3))
        to = self.c_not_whole() if 0.4 <= k < 0.7 else N("int", n=r.randint(-2, 3))
        step = self.c_not_whole() if k >= 0.7 else None
        self.scope[var] = "num"
        body = self.loop_block(depth + 1)
        self.scope.pop(var, None)
        return [N("count", var=var, a=frm, b=to, step=step, body=body)]

    def s_c_foreach(self, depth):
        """for each over a list variable, a range, a text variable, a text, or a list made on
        the spot. With a list variable, the body may add to that list (the loop walks the items
        it started with)."""
        r = self.r
        name = "c%d" % self.serial
        self.serial += 1
        lists = self.list_vars()
        texts = self.text_vars()
        k = r.random()
        mutate = None
        if lists and k < 0.4:
            mutate = r.choice(lists)
            src = N("var", name=mutate)
        elif texts and k < 0.55:
            src = N("var", name=r.choice(texts))
        elif k < 0.7:
            lo = r.randint(-3, 3)
            src = N("call", name="range", args=[N("int", n=lo), N("int", n=lo + r.randint(-4, 6))])
        elif k < 0.8:
            src = N("text", s=r.choice(TEXT_POOL))
        elif k < 0.9 or not self.c_err():
            src = N("list", items=[self.c_scalar() for _ in range(r.randint(0, 4))])
        else:
            src = self.c_not_whole()  # an error: for each needs a list or text
        self.scope[name] = "any"
        body = self.loop_block(depth + 1)
        if mutate is not None and r.random() < 0.5:
            body.append(N("add", e=self.c_scalar(), name=mutate, idxs=[]))
        self.scope.pop(name, None)
        return [N("foreach", var=name, e=src, body=body)]

    def s_c_loop(self, depth):
        """loop forever (or loop do), left with stop once a counter is past its limit. The counter
        goes up first in the body, so skip is safe."""
        r = self.r
        w = "w%d" % self.serial
        self.serial += 1
        k = r.randint(0, 4)
        self.scope[w] = "counter"
        body = [N("set", name=w, e=N("bin", op="+", a=N("var", name=w), b=N("int", n=1)), form="to"),
                N("if", branches=[N("branch", cond=N("bin", op=">", a=N("var", name=w), b=N("int", n=k)),
                                    body=[N("jump", word="stop")])], else_body=None)]
        body += self.loop_block(depth + 1)
        self.scope.pop(w, None)
        return [N("new", name=w, e=N("int", n=0)),
                N("loop", body=body, legacy=r.random() < 0.3)]

    def s_c_exit(self, depth):
        """exit inside a loop or a function (the program stops there, with its code)."""
        r = self.r
        if self.loop_depth <= 0 and not self.in_func:
            return self.s_say(depth)
        code = r.choice([None, N("int", n=0), N("int", n=3), N("int", n=-1), N("int", n=256), N("int", n=7)])
        if self.c_err() and r.random() < 0.3:
            code = self.c_not_whole()
        return [N("exit", e=code)]

    def s_c_after(self, depth):
        """A loop, then a read of its counter: the counter stays defined after the loop, but
        not when the loop never ran (then the read is an error)."""
        r = self.r
        var = "a%d" % self.serial
        self.serial += 1
        lo = r.randint(-2, 3)
        hi = lo + r.randint(-3, 3)
        self.scope[var] = "num"
        body = self.loop_block(depth + 1)
        self.scope.pop(var, None)
        loop = N("count", var=var, a=N("int", n=lo), b=N("int", n=hi), step=None, body=body)
        return [loop, N("say", style="say", args=[N("var", name=var)])]

    def s_c_forward(self, depth):
        """Inside a loop: a name is read (now and then) before the new var that makes it, later in
        the same body. On the first pass that read is an error; on later passes the variable
        still holds the value of the last pass (locals and globals both keep it)."""
        r = self.r
        if self.loop_depth <= 0:
            return self.s_say(depth)
        name = "v%d" % self.serial
        self.serial += 1
        read = N("if", branches=[N("branch", cond=self.boolean(1),
                                   body=[N("say", style="say", args=[N("var", name=name)])])], else_body=None)
        return [read, N("new", name=name, e=self.num(1))]

    def s_c_undef(self, depth):
        """With the error rate only: a name that does not exist yet, read or changed."""
        if not self.c_err():
            return self.s_say(depth)
        name = "u%d" % self.serial
        self.serial += 1
        if self.r.random() < 0.5:
            return [N("say", style="say", args=[N("var", name=name)])]
        return [N("set", name=name, e=N("int", n=1), form="to")]

    def c_call_expr(self, d):
        """A call to a function of this program, inside an expression (control focus)."""
        r = self.r
        name, arity, tmpl = r.choice(self.funcs)
        if tmpl == "arith":
            args = [self.num(max(d - 1, 0)) for _ in range(arity)]
        elif tmpl == "rec":
            k = r.random()
            if k < 0.08:
                args = [N("int", n=r.choice([2999, 3000, 3001, I64_MAX]))]  # the depth limit
            elif k < 0.12:
                args = [self.num(1)]
            else:
                args = [N("int", n=r.randint(-2, 12))]
        elif tmpl == "fact":
            args = [N("int", n=r.randint(-2, 22))]  # past 20 the product is too big
        elif tmpl == "acc":
            args = [N("int", n=r.randint(0, 30))]
        else:
            args = [N("int", n=r.randint(-2, 12))]
        return N("call", name=name, args=args)

    def c_rec(self, name):
        """A function that calls itself once (outside every loop), down to n = 0. Its own
        statements (made by block) cannot call a recursive function, so the cost stays linear."""
        r = self.r
        base = r.choice([0, 1, -1, 2])

        def make():
            saved_funcs = self.funcs
            self.funcs = [f for f in saved_funcs if f[2] != "rec"]
            try:
                pre = self.block(1) if r.random() < 0.6 else []
            finally:
                self.funcs = saved_funcs
            body = [N("if", branches=[N("branch", cond=N("bin", op="<=", a=N("var", name="n"), b=N("int", n=0)),
                                       body=[N("return", e=N("int", n=base))])], else_body=None)]
            body += pre
            body.append(N("new", name="rv", e=N("call", name=name, args=[N("bin", op="-", a=N("var", name="n"), b=N("int", n=1))])))
            body.append(N("return", e=N("bin", op="+", a=N("var", name="rv"), b=N("var", name="n"))))
            return body

        body = self.in_function(["n"], make)
        self.funcs.append((name, 1, "rec"))
        return N("func", name=name, params=["n"], body=body)

    def c_loopret(self, name):
        """A function with a count loop: give back from inside the loop, or after it."""
        r = self.r
        j = "j%d" % self.serial
        self.serial += 1

        def make():
            a = r.randint(-2, 3)
            st = r.choice([None, None, 1, 2, 3, -1, -2])
            if st is None:
                b = a + r.choice([-4, -2, 0, 1, 3, 5])
                step = None
            else:
                n_it = r.randint(0, 5)
                b = a + st * (n_it - 1) if n_it > 0 else a - st
                step = N("int", n=st)
            # now and then the counter is named like the global n0: it hides the global in here
            cname = "n0" if r.random() < 0.2 else j
            self.scope[cname] = "num"
            loop_body = self.loop_block(1)
            self.scope.pop(cname, None)
            return [N("count", var=cname, a=N("int", n=a), b=N("int", n=b), step=step, body=loop_body),
                    N("return", e=self.num(2))]

        body = self.in_function(["n"], make)
        self.funcs.append((name, 1, "loopret"))
        return N("func", name=name, params=["n"], body=body)

    def c_glob(self, name):
        """Reads and changes the globals, or hides one with a local of the same name. With the
        error rate, the hidden name is read before its new var (an error)."""
        r = self.r

        def make():
            k = r.random()
            if k < 0.4:
                body = [N("new", name="n0", e=N("bin", op="+", a=N("var", name="n"), b=N("int", n=1))),
                        N("say", style="say", args=[N("var", name="n0")])]
                if self.c_err():
                    body.insert(0, N("say", style="say", args=[N("var", name="n0")]))
            elif k < 0.8:
                body = [N("say", style="say", args=[N("var", name="n0")]),
                        N("set", name="n0", e=N("bin", op="+", a=N("var", name="n0"), b=N("var", name="n")), form="to")]
            else:
                body = [N("set", name="t0", e=N("bin", op="+", a=N("var", name="t0"), b=N("text", s="!")), form="to"),
                        N("say", style="say", args=[N("var", name="t0")])]
            body.append(N("return", e=N("bin", op="+", a=N("var", name="n"), b=N("var", name="n0"))))
            return body

        body = self.in_function(["n"], make)
        self.funcs.append((name, 1, "glob"))
        return N("func", name=name, params=["n"], body=body)

    def c_rec_elif(self, name):
        """Like c_rec, but the one recursive call is in an otherwise if condition, so the line
        of the call (and of any error in it) is not the line of the "if"."""
        r = self.r
        base = r.choice([0, 1, -1, 2])

        def make():
            body = [N("if", branches=[
                N("branch", cond=N("bin", op="<=", a=N("var", name="n"), b=N("int", n=0)),
                  body=[N("return", e=N("int", n=base))]),
                N("branch", cond=N("bin", op="<", a=N("bin", op="+", a=N("call", name=name, args=[
                    N("bin", op="-", a=N("var", name="n"), b=N("int", n=1))]), b=N("int", n=1)), b=N("int", n=-5)),
                  body=[N("return", e=N("int", n=5))]),
            ], else_body=[N("return", e=N("bin", op="+", a=N("var", name="n"), b=N("int", n=base)))])]
            if self.c_err():
                body[0].f["branches"][1].f["cond"] = self.c_bad()
            return body

        body = self.in_function(["n"], make)
        self.funcs.append((name, 1, "rec"))
        return N("func", name=name, params=["n"], body=body)

    def make_cfunc(self, k):
        r = self.r
        name = "f%d" % k
        tmpl = r.choice(["rec", "rec", "rec_elif", "loopret", "glob", "arith", "fact", "acc"])
        if tmpl == "rec":
            return self.c_rec(name)
        if tmpl == "rec_elif":
            return self.c_rec_elif(name)
        if tmpl == "loopret":
            return self.c_loopret(name)
        if tmpl == "glob":
            return self.c_glob(name)
        return self.make_func_tmpl(k, tmpl)

    def control_opts(self):
        return [
            (10, self.s_say), (5, self.s_new), (5, self.s_set), (3, self.s_compound), (3, self.s_addsub),
            (3, self.s_listop), (7, self.s_c_if), (6, self.s_c_count), (5, self.s_c_repeat), (5, self.s_c_while),
            (5, self.s_c_foreach), (6, self.s_c_jump), (3, self.s_c_return), (2, self.s_c_undef),
            (2, self.s_input), (1, self.s_misc), (1, self.s_c_exit), (1, self.s_c_after), (3, self.s_c_loop), (2, self.s_c_forward),
        ]

    # --- round 2: the text focus -------------------------------------------------------------

    def text_vars(self):
        return [n for n, t in self.scope.items() if t == "text"]

    def list_vars(self):
        return [n for n, t in self.scope.items() if t == "list"]

    def tlit(self):
        return N("text", s=rnd_utext(self.r, self.r.random() < 0.12))

    def wrong_value(self):
        """A value of the WRONG type for a text built-in: a number, a truth, nothing or a list."""
        r = self.r
        k = r.random()
        if k < 0.3:
            return N("int", n=r.choice(INT_SMALL))
        if k < 0.4:
            return N("float", f=r.choice(FLOAT_POOL))
        if k < 0.52:
            return N("bool", b=r.random() < 0.5)
        if k < 0.62:
            return N("nothing")
        if k < 0.75:  # a long text: the error message shows only its first 30 characters
            return N("text", s=rnd_utext(r, True))
        return N("list", items=[N("text", s=rnd_utext(r)) for _ in range(r.randint(0, 2))])

    def any_value(self, d):
        """Any value at all: text, a number, a truth, a list or nothing."""
        r = self.r
        k = r.random()
        if k < 0.45:
            return self.t_text(d)
        if k < 0.7:
            return self.num(max(d, 0))
        if k < 0.8:
            return N("bool", b=r.random() < 0.5)
        if k < 0.92:
            return self.t_list(max(d - 1, 0))
        return N("nothing")

    def targ(self, kind, d):
        """One argument of a text built-in: usually the right type, sometimes the wrong one."""
        r = self.r
        bad = r.random() < self.bad_rate
        if kind == "text":
            return self.wrong_value() if bad else self.t_text(d)
        if kind == "sep":
            if bad:
                return self.wrong_value()
            return N("text", s=r.choice(SEPS)) if r.random() < 0.5 else self.t_text(d)
        if kind == "list":
            return self.wrong_value() if bad else self.t_list(d)
        if kind == "seq":
            if bad:
                return self.wrong_value()
            return self.t_text(d) if r.random() < 0.6 else self.t_list(d)
        if kind == "int":
            if bad:
                return N("text", s=rnd_utext(r, r.random() < 0.5)) if r.random() < 0.5 else self.wrong_value()
            return N("int", n=r.choice(TEXT_INTS)) if r.random() < 0.3 else N("int", n=r.randint(-5, 5))
        return self.t_text(d) if r.random() < 0.5 else self.any_value(d)

    def t_call(self, d, want=None):
        """A call to a text built-in. want: 'text', 'num', 'bool' or 'list' (None: any kind)."""
        r = self.r
        names = sorted(n for n, (_, _, res) in TEXT_CALLS.items()
                       if want is None or res == want or (want == "text" and res == "seq"))
        name = r.choice(names)
        kinds, extra, _ = TEXT_CALLS[name]
        d1 = max(d - 1, 0)
        args = [self.targ(k, d1) for k in kinds]
        if extra is not None and r.random() < 0.6:
            args.append(self.targ(extra, d1))
        return N("call", name=name, args=args)

    def t_index(self, d):
        """A position for x[...]: small, the int edges, or a wrong type."""
        r = self.r
        k = r.random()
        if k < 0.75:
            return N("int", n=r.randint(-2, 2))
        if k < 0.87:
            return N("int", n=r.choice(TEXT_INTS))
        if r.random() < 0.7:
            return self.wrong_value()
        return N("text", s=rnd_utext(r))

    def t_text(self, d):
        """A text-valued expression: literals, interpolation, + and *, built-ins, indexing."""
        r = self.r
        tv = self.text_vars()
        k = r.random()
        if d <= 0 or k < 0.15:
            if tv and r.random() < 0.4:
                return N("var", name=r.choice(tv))
            return self.tlit()
        if k < 0.25:  # interpolation: text and values side by side
            parts = []
            if r.random() < 0.6:
                parts.append(r.choice(["é", "ΑΣ ", "[", "{{", "\t", "🥔 ", "x = ", "}}"]))
            for _ in range(r.randint(1, 3)):
                parts.append(self.any_value(d - 1))
                if r.random() < 0.4:
                    parts.append(rnd_utext(r))
            return N("interp", parts=parts)
        if k < 0.35:  # + : text with any value, on either side
            a, b = self.t_text(d - 1), self.any_value(d - 1)
            return N("bin", op="+", a=a, b=b) if r.random() < 0.5 else N("bin", op="+", a=b, b=a)
        if k < 0.43:  # * : text repeated (negative, zero and huge counts too, now and then)
            j = r.random()
            if j < 0.1:
                cnt = N("int", n=r.choice([40, 2**31, 2**62, I64_MAX]))  # past the 100 MB limit
            elif j < 0.15:
                cnt = N("int", n=r.choice([-1, -(2**62)]))  # a negative count is an error
            else:
                cnt = N("int", n=r.choice([0, 1, 1, 2, 2, 3, 4, 5, 7]))
            if r.random() < 0.15:
                return N("bin", op="*", a=cnt, b=self.t_text(d - 1))
            return N("bin", op="*", a=self.t_text(d - 1), b=cnt)
        if k < 0.6:
            return self.t_call(d, "text")
        if k < 0.66:  # a function from this program that gives back text
            tf = [f for f in self.funcs if f[2] == "tfun"]
            if tf:
                name, _, _ = r.choice(tf)
                arg = self.t_text(d - 1) if r.random() < 0.8 else self.any_value(d - 1)
                return N("call", name=name, args=[arg])
            return self.t_call(d, "text")
        if k < 0.78:  # one character, from either end (negative positions too)
            base = self.t_text(d - 1) if r.random() < 0.8 else self.t_list(d - 1)
            if r.random() < 0.3:  # counted from the end: length(base) - j, usually in range
                from_end = N("bin", op="-", a=N("call", name="length", args=[base.clone()]), b=N("int", n=r.randint(1, 2)))
                return N("index", a=base, idx=from_end)
            return N("index", a=base, idx=self.t_index(d - 1))
        if k < 0.80:  # min and max compare texts by their characters' code points
            name = r.choice(["min", "max"])
            if r.random() < 0.3:
                return N("call", name=name, args=[self.t_list(d - 1)])
            return N("call", name=name, args=[self.t_text(d - 1), self.t_text(d - 1)])
        if k < 0.84 and tv:
            return N("var", name=r.choice(tv))
        if k < 0.88 and self.list_vars():
            return N("call", name=r.choice(["pick", "copy"]) if r.random() < 0.5 else "pick",
                     args=[N("var", name=r.choice(self.list_vars()))])
        return self.t_call(d, "text")

    def t_bool(self, d):
        """A truth-valued expression about text: comparisons, in, and the predicates."""
        r = self.r
        k = r.random()
        if k < 0.45:
            op = r.choice(["==", "!=", "<", ">", "<=", ">=", "==", "!=", "<", ">"])
            a = self.t_text(d - 1) if r.random() < 0.8 else self.any_value(d - 1)
            b = self.t_text(d - 1) if r.random() < 0.8 else self.any_value(d - 1)
            node = N("bin", op=op, a=a, b=b)
            if op == "==" and r.random() < 0.2:
                node.f["kw"] = "is"
            return node
        if k < 0.7:
            needle = self.t_text(d - 1) if r.random() < 0.75 else self.any_value(d - 1)
            hay = self.t_text(d - 1) if r.random() < 0.6 else self.t_list(d - 1)
            return N("bin", op=r.choice(["in", "notin"]), a=needle, b=hay)
        return self.t_call(d, "bool")

    def t_num(self, d):
        """A number made from text: length, index_of, number(), int(), float()."""
        r = self.r
        k = r.random()
        if k < 0.5:
            return self.t_call(d, "num")
        if k < 0.85:
            if r.random() < 0.5:
                pool = TEXT_NUMS_UNI
            else:
                pool = CALM_TEXT_NUMS if self.profile == "calm" else NUMTEXT_POOL
            arg = N("text", s=r.choice(pool)) if r.random() < 0.75 else self.t_text(d - 1)
            return N("call", name=r.choice(["number", "int", "float"]), args=[arg])
        return N("bin", op=r.choice(["+", "*"]), a=N("call", name="length", args=[self.t_text(d - 1)]),
                 b=N("int", n=r.randint(-3, 3)))

    def t_list(self, d):
        """A list about text: split, chars, a list of texts, or a reversed copy."""
        r = self.r
        if d <= 0:
            return N("list", items=[N("text", s=rnd_utext(r)) for _ in range(r.randint(0, 2))])
        k = r.random()
        if k < 0.35:
            args = [self.t_text(d - 1)]
            if r.random() < 0.6:
                args.append(self.targ("sep", d - 1))
            return N("call", name="split", args=args)
        if k < 0.55:
            return N("call", name=r.choice(["chars", "chips"]), args=[self.t_text(d - 1)])
        if k < 0.75:
            items = [self.t_text(d - 1) if r.random() < 0.8 else self.any_value(d - 1) for _ in range(r.randint(0, 3))]
            return N("list", items=items)
        if k < 0.80:
            return N("call", name=r.choice(["reverse", "copy"]), args=[self.t_list(d - 1)])
        if k < 0.9:
            return N("call", name="sort", args=[self.t_list(d - 1)])
        return self.listexpr(d - 1, False)

    def text_typed_value(self, d):
        """typed_value for the text focus: text most of the time, then numbers, truths, lists."""
        r = self.r
        k = r.random()
        if k < 0.5:
            return "text", self.t_text(d)
        if k < 0.7:
            return "num", self.num(d)
        if k < 0.8:
            return "bool", self.boolean(d)
        if k < 0.92:
            return "list", self.listexpr(d, False)
        return "num", N("nothing")

    def s_text_new(self, depth):
        name = "s%d" % self.r.randrange(6)
        e = self.t_text(3)  # before the name exists: a program must not read a new variable in its own start
        self.scope[name] = "text"
        return [N("new", name=name, e=e)]

    def value_without(self, name, make):
        """Build a value that does not read variable 'name' (so that it cannot double itself)."""
        saved = self.scope
        self.scope = {k: v for k, v in saved.items() if k != name}
        try:
            return make()
        finally:
            self.scope = saved

    def s_text_set(self, depth):
        name = self.pick_var(("text",))
        if name is None:
            return self.s_text_new(depth)
        e = self.value_without(name, lambda: self.t_text(3) if self.r.random() < 0.85 else self.any_value(2))
        return [N("set", name=name, e=e, form=self.r.choice(["to", "="]))]

    def s_text_add(self, depth):
        name = self.pick_var(("text",))
        if name is None:
            return self.s_text_new(depth)
        e = self.value_without(name, lambda: self.any_value(2) if self.r.random() < 0.4 else self.t_text(2))
        return [N("add", e=e, name=name)]

    def s_text_compound(self, depth):
        name = self.pick_var(("text",))
        if name is None:
            return self.s_text_new(depth)
        if self.r.random() < 0.4:
            count = self.r.choice([0, 1, 2, 3, 4, 5, 7]) if self.r.random() < 0.9 else self.r.choice(TEXT_COUNTS)
            return [N("compound", name=name, op="*=", e=N("int", n=count))]
        e = self.value_without(name, lambda: self.any_value(2))
        return [N("compound", name=name, op="+=", e=e)]

    def s_text_foreach(self, depth):
        name = "c%d" % self.serial
        self.serial += 1
        src = N("text", s=rnd_utext(self.r)) if self.r.random() < 0.7 else self.t_list(2)
        self.scope[name] = "text"
        body = self.block(depth + 1)
        self.scope.pop(name, None)
        return [N("foreach", var=name, e=src, body=body)]

    def s_text_loop(self, depth):
        """count i from 0 to (length of the text) - 1, saying each character."""
        name = self.pick_var(("text",))
        if name is None:
            return self.s_text_new(depth)
        var = "i%d" % self.serial
        self.serial += 1
        body = [N("say", style=self.r.choice(["say", "print", "write"]),
                  args=[N("index", a=N("var", name=name), idx=N("var", name=var))])]
        top = N("bin", op="-", a=N("call", name="length", args=[N("var", name=name)]), b=N("int", n=1))
        return [N("count", var=var, a=N("int", n=0), b=top, step=None, body=body)]

    def s_text_setidx(self, depth):
        # Mostly lists (x[i] = v works); text can't be changed one letter at a time (an error).
        name = self.pick_var(("list",)) if self.r.random() < 0.8 else self.pick_var(("text",))
        if name is None:
            return self.s_text_set(depth)
        e = self.any_value(2) if self.r.random() < 0.3 else self.t_text(2)
        return [N("setidx", name=name, idx=self.t_index(1), e=e)]

    def s_list_add_text(self, depth):
        name = self.pick_var(("list",))
        if name is None:
            return self.s_text_new(depth)
        e = self.t_text(2) if self.r.random() < 0.8 else self.any_value(2)
        return [N("add", e=e, name=name)]

    def s_text_remove(self, depth):
        name = self.pick_var(("text", "list"))
        if name is None:
            return self.s_text_new(depth)
        e = self.t_text(2) if self.r.random() < 0.6 else self.num_leaf()
        return [N("remove", e=e, name=name)]

    def text_opts(self):
        return [
            (22, self.s_say), (12, self.s_text_new), (8, self.s_text_set), (6, self.s_text_add),
            (4, self.s_text_compound), (4, self.s_text_foreach), (3, self.s_text_loop),
            (2, self.s_text_setidx), (1, self.s_text_remove), (2, self.s_list_add_text), (5, self.s_if), (4, self.s_count),
            (2, self.s_input), (3, self.s_listop), (3, self.s_set), (2, self.s_new), (1, self.s_misc),
            (2, self.s_while), (1, self.s_repeat),
        ]

    def block(self, depth):
        saved = dict(self.scope)
        out = []
        for _ in range(self.r.randint(1, 3)):
            out.extend(self.stmt(depth))
            if self.budget <= 0:
                break
        if not out:
            out = [N("say", style="say", args=[self.num(1)])]
        self.scope = saved
        return out

    def stmt(self, depth):
        self.budget -= 1
        r = self.r
        if self.number_focus:
            opts = self.number_opts(depth)
        elif self.control_focus:
            opts = self.control_opts()
        else:
            opts = self.text_opts() if self.text_focus else self.list_opts() if self.list_focus else [
                (30, self.s_say), (14, self.s_new), (10, self.s_set), (5, self.s_compound), (5, self.s_addsub),
                (4, self.s_listop), (7, self.s_if), (7, self.s_count), (3, self.s_repeat), (3, self.s_while),
                (2, self.s_input), (1, self.s_misc),
            ]
        if self.funcs:
            opts.append((2, self.s_callstmt))
        if depth >= (4 if self.control_focus else 2):
            nested = (self.s_if, self.s_count, self.s_repeat, self.s_while, self.s_text_foreach,
                      self.s_l_foreach, self.s_l_count)
            if self.control_focus:
                nested = (self.s_c_if, self.s_c_count, self.s_c_repeat, self.s_c_while, self.s_c_foreach, self.s_c_loop)
            opts = [(w, f) for (w, f) in opts if f not in nested]
        if len(self.input_lines) > 3:
            opts = [(w, f) for (w, f) in opts if f != self.s_input]
        total = sum(w for w, _ in opts)
        x = r.uniform(0, total)
        for w, fn in opts:
            x -= w
            if x <= 0:
                return fn(depth)
        return opts[-1][1](depth)

    def s_say(self, depth):
        r = self.r
        style = r.choice(["say"] * 70 + ["yell"] * 6 + ["whisper"] * 6 + ["write"] * 6 + ["print"] * 8 + ["print_t"] * 2)
        n = r.choice([1] * 60 + [2] * 25 + [3] * 15)
        args = [self.typed_value(2)[1] for _ in range(n)]
        return [N("say", style=style, args=args)]

    def s_new(self, depth):
        name = "v%d" % self.r.randrange(8)
        t, e = self.typed_value(3)
        self.scope[name] = t
        return [N("new", name=name, e=e)]

    def pick_var(self, kinds):
        names = [n for n, t in self.scope.items() if t in kinds]
        return self.r.choice(names) if names else None

    def s_set(self, depth):
        name = self.pick_var(("num", "text", "bool", "list"))
        if name is None:
            return self.s_new(depth)
        t = self.scope[name]
        make = {"num": lambda: self.num(3), "text": lambda: self.text(2),
                "bool": lambda: self.boolean(2), "list": lambda: self.listexpr(2, False)}[t]
        return [N("set", name=name, e=make(), form=self.r.choice(["to", "="]))]

    def s_compound(self, depth):
        name = self.pick_var(("num",))
        if name is None:
            return self.s_new(depth)
        op = self.r.choice(["+=", "+=", "-=", "*=", "/="])
        e = self.divisor(2, False) if op == "/=" else self.num(3)
        return [N("compound", name=name, op=op, e=e)]

    def s_addsub(self, depth):
        r = self.r
        if r.random() < 0.5:
            name = self.pick_var(("num", "list", "text"))
            if name is None:
                return self.s_new(depth)
            return [N("add", e=self.num(2 if self.scope[name] == "list" else 3), name=name)]
        name = self.pick_var(("num",))
        if name is None:
            return self.s_new(depth)
        return [N("subtract", e=self.num(3), name=name)]

    def s_listop(self, depth):
        r = self.r
        name = self.pick_var(("list",))
        if name is None:
            return self.s_new(depth)
        j = r.random()
        if self.p["gated"] and j < 0.4:
            return [N("remove", e=self.num_leaf(True), name=name)]
        if self.p["gated"] and j < 0.8:
            return [N("setidx", name=name, idx=N("int", n=r.randint(-3, 3)), e=self.num(2))]
        return [N("say", style="say", args=[N("bin", op="+", a=N("text", s="item: "), b=N("call", name="join", args=[N("var", name=name)]))])]

    def s_if(self, depth):
        r = self.r
        branches = []
        for _ in range(r.choice([1, 1, 2])):
            cond = self.boolean(2)
            branches.append(N("branch", cond=cond, body=self.block(depth + 1)))
        else_body = self.block(depth + 1) if r.random() < 0.4 else None
        return [N("if", branches=branches, else_body=else_body)]

    def s_count(self, depth):
        r = self.r
        var = "i%d" % self.serial
        self.serial += 1
        step_node = None
        if r.random() < 0.05:
            # Counting up past the top of the i64 range: the loop stops at the overflow.
            a = I64_MAX - r.randint(0, 9)
            b = I64_MAX
            step_node = N("int", n=r.choice([1, 3, 2**40]))
        else:
            n = r.randint(0, 4)
            a = r.randint(-3, 5)
            step = None if r.random() < 0.45 else r.choice([1, 2, 3, -1, -2, 5, -7, 2**62, -(2**62), 2**40, 10**18])
            if step is None:
                n = max(n, 1)
                if r.random() < 0.3:
                    b = a - (n - 1)  # counts down by 1
                else:
                    b = a + (n - 1)  # counts up by 1
            else:
                b = a + step * (n - 1) if n >= 1 else a - step
                step_node = N("int", n=step)
                if not (I64_MIN <= b <= I64_MAX):
                    b = a
            if self.p["gated"] and r.random() < 0.03:
                step_node = N("int", n=0)  # counting by 0 is an error
        a_node = N("float", f=2.5) if self.p["gated"] and r.random() < 0.03 else N("int", n=a)
        b_node = N("int", n=b)
        self.scope[var] = "num"
        body = self.loop_block(depth + 1)
        self.scope.pop(var, None)
        return [N("count", var=var, a=a_node, b=b_node, step=step_node, body=body)]

    def s_repeat(self, depth):
        r = self.r
        times = N("float", f=2.5) if self.p["gated"] and r.random() < 0.04 else N("int", n=r.choice([0, 1, 2, 3, 4, -1, -5]))
        return [N("repeat", e=times, body=self.block(depth + 1))]

    def s_while(self, depth):
        r = self.r
        counter = "w%d" % self.serial
        self.serial += 1
        self.scope[counter] = "counter"
        body = self.block(depth + 1)
        body.append(N("set", name=counter, e=N("bin", op="+", a=N("var", name=counter), b=N("int", n=1)), form="to"))
        cond = N("bin", op="<", a=N("var", name=counter), b=N("int", n=r.randint(0, 4)))
        self.scope.pop(counter, None)
        return [N("new", name=counter, e=N("int", n=0)), N("while", cond=cond, body=body)]

    def s_input(self, depth):
        r = self.r
        kind = r.choice(["int", "float", "text", "number"])
        var = "x%d" % self.serial
        self.serial += 1
        self.uses_input = True
        if self.text_focus or not self.p["gated"] or r.random() < 0.85:
            if self.text_focus and kind == "text":
                self.input_lines.append(r.choice(INPUT_TEXT_UNI))
            else:
                self.input_lines.append(r.choice(INPUT_POOL[kind]) if self.p["gated"] else r.choice(CALM_INPUT[kind]))
        self.scope[var] = "text" if kind == "text" else "num"
        return [N("input", kind=kind, var=var)]

    def s_callstmt(self, depth):
        name, arity, tmpl = self.r.choice(self.funcs)
        if tmpl == "arith":
            args = [self.num(2) for _ in range(arity)]
        elif tmpl in ("lfun", "walk"):
            args = [self.l_list(2)]
        else:
            args = [N("int", n=self.r.randint(-2, 12))]
        return [N("callstmt", name=name, args=args)]

    def s_misc(self, depth):
        return [N("misc", text=self.r.choice(["draw potato", "clear screen", "sleep 0"]))]

    def make_func(self, k):
        r = self.r
        if self.number_focus:
            return self.n_make_func(k)
        if self.control_focus:
            return self.make_cfunc(k)
        if self.text_focus:
            tmpl = r.choice(["tfun", "tfun", "arith", "fact", "acc"])
        elif self.list_focus:
            tmpl = r.choice(["arith", "lfun", "lfun", "fact", "acc", "walk"])
        else:
            tmpl = r.choice(["arith", "arith", "fact", "acc"])
        return self.make_func_tmpl(k, tmpl)

    def make_func_tmpl(self, k, tmpl):
        r = self.r
        name = "f%d" % k
        if tmpl == "walk":
            # Counts the items of a nested list, going into the lists inside it (type_of tells).
            body = [
                N("new", name="acc", e=N("int", n=0)),
                N("foreach", var="x", e=N("var", name="a"), body=[
                    N("if", branches=[N("branch", cond=N("bin", op="==", a=N("call", name="type_of", args=[N("var", name="x")]),
                                                         b=N("text", s="list")),
                                        body=[N("add", e=N("call", name=name, args=[N("var", name="x")]), name="acc")])],
                       else_body=[N("add", e=N("int", n=1), name="acc")]),
                ]),
                N("return", e=N("var", name="acc")),
            ]
            self.funcs.append((name, 1, "walk"))
            return N("func", name=name, params=["a"], body=body)
        if tmpl == "lfun":
            # Adds one item to the list it is given (the caller's list changes too), then gives
            # the very same list back: an alias, not a copy.
            body = [N("add", e=self.l_scalar(), name="a"), N("return", e=N("var", name="a"))]
            self.funcs.append((name, 1, "lfun"))
            return N("func", name=name, params=["a"], body=body)
        if tmpl == "tfun":
            # A function of one text that gives back text (built from the text generators).
            saved = self.scope
            self.scope = {"a": "text"}
            body = [N("return", e=self.t_text(2))]
            self.scope = saved
            self.funcs.append((name, 1, "tfun"))
            return N("func", name=name, params=["a"], body=body)
        if tmpl == "arith":
            params = ["a"] if r.random() < 0.4 else ["a", "b"]
            saved = self.scope
            self.scope = {p: "num" for p in params}
            body = [N("return", e=self.num(2))]
            self.scope = saved
            self.funcs.append((name, len(params), "arith"))
            return N("func", name=name, params=params, body=body)
        if tmpl == "fact":
            stop = N("if", branches=[N("branch", cond=N("bin", op="<=", a=N("var", name="n"), b=N("int", n=0)),
                                       body=[N("return", e=N("int", n=1))])], else_body=None)
            rec = N("return", e=N("bin", op="*", a=N("var", name="n"),
                                  b=N("call", name=name, args=[N("bin", op="-", a=N("var", name="n"), b=N("int", n=1))])))
            self.funcs.append((name, 1, "fact"))
            return N("func", name=name, params=["n"], body=[stop, rec])
        saved = self.scope
        self.scope = {"n": "num", "j": "num"}
        term = self.num(1)
        self.scope = saved
        body = [
            N("new", name="acc", e=N("int", n=0)),
            N("count", var="j", a=N("int", n=1), b=N("var", name="n"), step=None,
              body=[N("add", e=N("bin", op="*", a=N("var", name="j"), b=term), name="acc")]),
            N("return", e=N("var", name="acc")),
        ]
        self.funcs.append((name, 1, "acc"))
        return N("func", name=name, params=["n"], body=body)

    # --- round 5: the numbers focus ----------------------------------------------------------
    # Every numeric expression is a pair (node, bound): the bound is an upper bound on |value|
    # (inf when unknown). An operation that could overflow or fail is made only when its bound is
    # safe, or when this program's error rate (nerr) allows the failure on purpose.

    def n_risky(self):
        """True when a failure is allowed here (this program's error rate)."""
        return self.r.random() < self.nerr

    def n_text(self, kind):
        """A text for number(), int() or float() (kind 'number', 'int' or 'float'): one that gives a
        number of that kind, or (with the error rate) one that does not. -> (node, bound)."""
        r = self.r
        if self.n_risky() and r.random() < 0.6:
            return N("text", s=r.choice(NUM_BAD_INT if kind == "int" else NUM_BAD)), float("inf")
        k = r.random()
        s = None
        if k < 0.12:
            s = halfway_text(r)
        elif k < 0.22:
            s = float_text(r)
        elif k < 0.45:
            s = rnd_numtext(r)
        if s is not None and (py_int_text(s) is not None if kind == "int" else py_parse(s) is not None):
            return N("text", s=s), py_bound(s)
        s = r.choice(NUM_GOOD_INT if kind == "int" else NUM_GOOD)
        return N("text", s=s), py_bound(s)

    def n_divisor(self, slash):
        """A divisor: (node, size). Never zero, except on purpose. For /, at least one half."""
        r = self.r
        if self.n_risky() and r.random() < 0.3:
            return N("int", n=0), 0.0
        if slash:
            v = r.choice([1, -1, 2, -2, 3, 7, -10, 255, 1000, 0.5, -0.5, 1.5, 2.5, 1e15, -3.0])
        else:
            v = r.choice([1, -1, 2, -2, 3, 7, -10, 255, -256, 0.5, -0.1, 0.1, 1e-5, 1e15, 2.5, -7.25])
        node = N("float", f=float(v)) if isinstance(v, float) else N("int", n=v)
        return node, abs(float(v))

    def n_leaf(self):
        """A number with no operator: a number variable, a text read as a number, or a literal."""
        r = self.r
        names = [(n, t[1]) for n, t in self.scope.items() if t[0] == "num"]
        k = r.random()
        if names and k < 0.14:
            name, bound = r.choice(names)
            return N("var", name=name), bound
        if k < 0.27:
            kind = r.choice(["number", "int", "float"])
            t, b = self.n_text(kind)
            return N("call", name=kind, args=[t]), b
        if k < 0.6:
            v = r.randint(-1000, 1000) if r.random() < 0.6 else r.choice(NUM_INT_EDGE)
            return N("int", n=v), float(abs(v))
        if r.random() < 0.45:
            v = r.choice(NUM_FLOAT_SMALL)
        elif r.random() < 0.6:
            v = r.choice(FLOAT_POOL)
        else:
            v = rnd_float(r)
        return N("float", f=v), float(abs(v))

    def n_edge(self, d):
        """The argument of a rounding or a conversion: half the time a value next to a half, an
        integer or the i64 limit (NUM_EDGE_FLOATS), otherwise any number expression."""
        if self.r.random() < 0.5:
            v = self.r.choice(NUM_EDGE_FLOATS)
            return N("float", f=v), float(abs(v))
        return self.n_num(d)

    def n_num(self, d):
        """A number expression: (node, bound). Rounding and arithmetic are only made when the bound
        is safe, unless this program's error rate lets a failure in."""
        r = self.r
        if d <= 0 or r.random() < 0.25:
            return self.n_leaf()
        k = r.random()
        if k < 0.12:  # number(), int() or float() of a text
            kind = r.choice(["number", "int", "float"])
            t, b = self.n_text(kind)
            return N("call", name=kind, args=[t]), b
        if k < 0.20:  # float, number or int of a number
            x, b = self.n_edge(d - 1)
            name = r.choice(["float", "number", "int"])
            if name == "int" and b >= SAFE_BOUND and not self.n_risky():
                name = "float"
            return N("call", name=name, args=[x]), b
        if k < 0.30:  # round, floor, ceil (round: halves go away from zero)
            x, b = self.n_edge(d - 1)
            if b >= SAFE_BOUND and not self.n_risky():
                return x, b
            return N("call", name=r.choice(["round", "floor", "ceil"]), args=[x]), b + 1
        if k < 0.36:  # abs (the smallest int has no partner)
            x, b = self.n_edge(d - 1)
            if b >= SAFE_BOUND and not self.n_risky():
                return x, b
            return N("call", name="abs", args=[x]), b
        if k < 0.42:  # sqrt: of the absolute value, so that it has an answer
            x, b = self.n_num(d - 1)
            if self.n_risky():
                return N("call", name="sqrt", args=[x]), float("inf")
            if b >= SAFE_BOUND:
                return self.n_leaf()
            return N("call", name="sqrt", args=[N("call", name="abs", args=[x])]), math.sqrt(b)
        if k < 0.56:  # + - *
            a, ba = self.n_num(d - 1)
            c, bc = self.n_num(d - 1)
            op = r.choice(["+", "-", "*"])
            bound = bound_mul(ba, bc) if op == "*" else ba + bc
            if bound >= SAFE_BOUND and not self.n_risky():
                return self.n_leaf()
            return N("bin", op=op, a=a, b=c), bound
        if k < 0.64:  # / (the size of the answer is at most the size of the dividend, here) or %
            a, ba = self.n_num(d - 1)
            slash = r.random() < 0.5
            dv, bv = self.n_divisor(slash)
            if slash:
                return N("bin", op="/", a=a, b=dv), (ba / bv if bv else float("inf"))
            return N("bin", op="%", a=a, b=dv), bv
        if k < 0.70:  # min or max
            a, ba = self.n_num(d - 1)
            c, bc = self.n_num(d - 1)
            return N("call", name=r.choice(["min", "max"]), args=[a, c]), max(ba, bc)
        if k < 0.78:  # a function of this program (see n_make_func)
            fns = [f for f in self.funcs if f[2].startswith("nconv:") or f[2] == "nround"]
            if fns:
                name, _, tmpl = r.choice(fns)
                if tmpl == "nround":
                    x, b = self.n_num(d - 1)
                    if b < SAFE_BOUND or self.n_risky():
                        return N("call", name=name, args=[x]), b + 1
                    return self.n_leaf()
                t, b = self.n_text(tmpl[len("nconv:"):])
                return N("call", name=name, args=[t]), b
        if k < 0.82 and self.n_risky():  # a failure on purpose: the wrong type, or too big
            if r.random() < 0.5:
                bad = r.choice([N("text", s=r.choice(["abc", "", "1e400", "7 x"])),
                                N("bool", b=r.random() < 0.5), N("nothing"), N("list", items=[N("int", n=1)])])
                name = r.choice(["round", "abs", "sqrt", "int", "float", "number", "floor"])
                return N("call", name=name, args=[bad]), float("inf")
            x, _ = self.n_num(d - 1)
            return N("call", name="int", args=[N("bin", op="*", a=x, b=N("float", f=1e300))]), float("inf")
        return self.n_leaf()

    def n_textlit(self):
        r = self.r
        k = r.random()
        if k < 0.35:
            return r.choice(TEXT_POOL)
        if k < 0.7:
            return rnd_utext(r)
        return r.choice(NUM_GOOD + NUM_BAD)

    def n_text_expr(self, d):
        """A text: a literal, an interpolation of numbers, text() of a number, or + with a number."""
        r = self.r
        k = r.random()
        if d <= 0 or k < 0.3:
            return N("text", s=self.n_textlit())
        if k < 0.6:
            parts = [r.choice(["v = ", "[", "{{", "\t", "\u00e9 ", "x", "", "\u0391\u03a3 "])]
            for _ in range(r.randint(1, 3)):
                parts.append(self.n_num(d - 1)[0])
                if r.random() < 0.5:
                    parts.append(r.choice([" end", "]", "}}", "!", "\u0391\u03a3", ""]))
            return N("interp", parts=parts)
        if k < 0.75:
            return N("call", name="text", args=[self.n_num(d - 1)[0]])
        if k < 0.87:
            return N("bin", op="+", a=N("text", s=self.n_textlit()), b=self.n_num(d - 1)[0])
        return N("bin", op="+", a=self.n_num(d - 1)[0], b=N("text", s=self.n_textlit()))

    def n_bool(self, d):
        """A truth about numbers: a comparison (int and float compare as doubles), or membership."""
        r = self.r
        a = self.n_num(d)[0]
        if r.random() < 0.15:
            items = [self.n_num(0)[0] for _ in range(r.randint(0, 4))]
            return N("bin", op=r.choice(["in", "notin"]), a=a, b=N("list", items=items))
        b = self.n_num(d)[0]
        op = r.choice(["==", "!=", "<", ">", "<=", ">=", "==", "!=", "<", ">"])
        node = N("bin", op=op, a=a, b=b)
        if op == "==" and r.random() < 0.2:
            node.f["kw"] = "is"
        return node

    def n_any(self, d):
        """Anything to show: a number (most often), a text, or a truth."""
        r = self.r
        k = r.random()
        if k < 0.6:
            return self.n_num(d)[0]
        if k < 0.85:
            return self.n_text_expr(d)
        return self.n_bool(d)

    def n_make_func(self, k):
        """A function of one argument: a conversion of a text (nconv), or a rounding of a number
        (nround). Their calls take the bounds of their arguments into account."""
        r = self.r
        name = "f%d" % k
        if r.random() < 0.6:
            kind = r.choice(["number", "int", "float"])
            self.funcs.append((name, 1, "nconv:" + kind))
            return N("func", name=name, params=["a"], body=[N("return", e=N("call", name=kind, args=[N("var", name="a")]))])
        self.funcs.append((name, 1, "nround"))
        fn = r.choice(["round", "floor", "ceil", "abs"])
        return N("func", name=name, params=["a"], body=[N("return", e=N("call", name=fn, args=[N("var", name="a")]))])

    def n_block(self, depth):
        saved = dict(self.scope)
        out = []
        for _ in range(self.r.randint(1, 2)):
            out.extend(self.stmt(depth))
            if self.budget <= 0:
                break
        if not out:
            out = [N("say", style="say", args=[self.n_num(1)[0]])]
        self.scope = saved
        return out

    def number_opts(self, depth):
        opts = [(16, self.s_n_say), (7, self.s_n_new), (3, self.s_n_set), (5, self.s_n_input),
                (4, self.s_n_if), (2, self.s_n_count), (1, self.s_n_exit)]
        if depth >= 2:
            opts = [(w, f) for (w, f) in opts if f not in (self.s_n_if, self.s_n_count)]
        return opts

    def s_n_say(self, depth):
        r = self.r
        style = r.choice(["say"] * 60 + ["yell"] * 8 + ["whisper"] * 8 + ["write"] * 8 + ["print"] * 10 + ["print_t"] * 2)
        n = r.choice([1] * 50 + [2] * 30 + [3] * 20)
        return [N("say", style=style, args=[self.n_any(2) for _ in range(n)])]

    def s_n_new(self, depth):
        r = self.r
        name = "q%d" % self.serial  # a new name every time: no variable is ever redefined
        self.serial += 1
        if r.random() < 0.8:
            e, b = self.n_num(3)
            self.scope[name] = ("num", b)
        else:
            e = self.n_text_expr(2)
            self.scope[name] = ("text", None)
        return [N("new", name=name, e=e)]

    def s_n_set(self, depth):
        """Gives a number variable a value that is no bigger than its declared bound."""
        names = [(n, t[1]) for n, t in self.scope.items() if t[0] == "num"]
        if not names:
            return self.s_n_new(depth)
        name, bound = self.r.choice(names)
        e, b = self.n_num(2)
        if b > bound:
            e = N("var", name=name)
        return [N("set", name=name, e=e, form=self.r.choice(["to", "="]))]

    def s_n_input(self, depth):
        """in con x int / float / number / str, or ask "..." into x (as number, as int, ...). Off
        the top level (where a loop or a branch may skip or repeat it) only when the program may
        fail on purpose."""
        r = self.r
        risky = self.n_risky()
        if (depth > 0 and not risky) or len(self.input_lines) > 8:
            return self.s_n_say(depth)
        name = "x%d" % self.serial
        self.serial += 1
        prompt = None
        if r.random() < 0.6:
            form = "con"
            word = r.choice(["", "str", "text", "int", "int", "float", "float", "number", "number"])
            kind = {"": "text", "str": "text", "text": "text", "int": "int", "float": "float", "number": "number"}[word]
        else:
            form = "ask"
            if r.random() < 0.3:
                prompt = self.n_any(1)  # the prompt is worked out once: a number, a list, a truth...
                while prompt.k == "text" and not prompt.f["s"]:
                    prompt = self.n_any(1)
            else:
                prompt = N("text", s=r.choice(["Number? ", "How many? ", "Type it: ", "Go: ", "x? "]))
            word = r.choice(["", "number", "number", "int", "float", "text", "str"])
            kind = {"": "text", "number": "number", "int": "number", "float": "number", "text": "text", "str": "text"}[word]
        bad = risky and r.random() < 0.5
        if kind == "int":
            lines = [r.choice(IN_INT_BAD if bad else IN_INT_GOOD)]
        elif kind == "float":
            lines = [r.choice(IN_FLT_BAD if bad else IN_FLT_GOOD)]
        elif kind == "number":
            junk = [] if risky else [r.choice(IN_NUM_JUNK) for _ in range(r.choice([0, 0, 1, 2]))]
            lines = junk + [r.choice(IN_FLT_BAD if bad else IN_FLT_GOOD)]
        else:
            lines = [r.choice(IN_TEXT_BAD if bad else IN_TEXT_OK)]
        self.input_lines.extend(lines)
        self.uses_input = True
        if kind == "text":
            self.scope[name] = ("text", None)
        else:
            if kind == "int":
                v = py_i64(lines[-1])
            else:
                p = py_parse(lines[-1])
                v = None if p is None else p[1]
            self.scope[name] = ("num", float("inf") if v is None else float(abs(v)))
        return [N("input", kind=kind, var=name, prompt=prompt, form=form, word=word)]

    def s_n_if(self, depth):
        r = self.r
        branches = [N("branch", cond=self.n_bool(2), body=self.n_block(depth + 1))
                    for _ in range(r.choice([1, 1, 2, 3]))]
        else_body = self.n_block(depth + 1) if r.random() < 0.4 else None
        return [N("if", branches=branches, else_body=else_body)]

    def s_n_exit(self, depth):
        """exit with a code read from text: the program stops here (only on the top level)."""
        if depth > 0:
            return self.s_n_say(depth)
        return [N("exit", e=N("call", name="int", args=[N("text", s=self.r.choice(NUM_GOOD_INT))]))]

    def s_n_count(self, depth):
        r = self.r
        var = "i%d" % self.serial
        self.serial += 1
        a = N("int", n=r.randint(-2, 3))
        if r.random() < 0.5:
            b = N("int", n=r.randint(-2, 6))
        else:
            b = N("call", name="int", args=[N("text", s=r.choice(SMALL_INT_TEXTS))])
        self.scope[var] = ("num", 10.0)
        body = self.n_block(depth + 1)
        self.scope.pop(var, None)
        return [N("count", var=var, a=a, b=b, step=None, body=body)]

    def program(self):
        if self.error_focus:
            return self.e_program()
        r = self.r
        nf = r.choice([1, 2, 2, 3, 3, 4]) if self.control_focus else r.choice([0, 0, 1, 1, 2, 3])
        fdefs = [self.make_func(k) for k in range(nf)]
        top = []
        if self.control_focus:
            # The globals that the functions read: a number, a text and a list, made first.
            top.append(N("new", name="n0", e=N("int", n=r.randint(-3, 9))))
            top.append(N("new", name="t0", e=N("text", s=r.choice(TEXT_POOL))))
            top.append(N("new", name="L0", e=N("list", items=[N("int", n=v) for v in r.sample([1, 2, 3, 5, 8], 3)])))
            self.scope.update({"n0": "num", "t0": "text", "L0": "list"})
        if self.list_focus:
            # Two lists (nested, texts inside), a number and a text first, so that the rest has values.
            for k in range(2):
                top.append(N("new", name="L%d" % k, e=self.l_literal(3, 2)))
                self.scope["L%d" % k] = "list"
            top.append(N("new", name="n0", e=N("int", n=r.randint(-3, 9))))
            self.scope["n0"] = "num"
            top.append(N("new", name="t0", e=N("text", s=r.choice(LIST_TEXTS))))
            self.scope["t0"] = "text"
            if r.random() < 0.12:
                # a deep chain early on, so that an error later does not hide it
                top.extend(self.s_l_deep(0))
        if self.text_focus:
            # Three texts first, so that the rest of the program has text to work on.
            for k in range(3):
                top.append(N("new", name="s%d" % k, e=self.tlit()))
                self.scope["s%d" % k] = "text"
        while self.budget > 0 and len(top) < (60 if self.control_focus else 30):
            top.extend(self.stmt(0))
        if r.random() < 0.08:
            exits = [None, N("int", n=3), N("int", n=-1), N("int", n=256)]
            if self.list_focus:
                names = self.list_vars()
                if names:
                    exits.append(N("call", name="length", args=[N("var", name=r.choice(names))]))
            if self.p["gated"]:
                exits.append(N("float", f=2.5))
            top.append(N("exit", e=r.choice(exits)))
        if fdefs and r.random() < 0.2:
            return N("program", body=top + fdefs)  # definitions after their first use
        return N("program", body=fdefs + top)

    def stdin_text(self):
        if not self.uses_input:
            return ""
        return "".join(line + "\n" for line in self.input_lines)

    # --- round 6: the error focus -------------------------------------------------------------
    # A program prints a few safe values, then (most of the time) hits ONE runtime error at a
    # site from E_STMT_SITES or E_COND_SITES, inside one of the contexts from E_STMT_CTX or
    # E_COND_CTX. Everything before the error runs, so the stdout before it is compared too.

    def e_pick(self, table):
        return self.r.choices([name for _, name in table], weights=[w for w, _ in table])[0]

    def e_say(self, *args):
        style = self.r.choice(["say"] * 8 + ["yell", "whisper", "write", "print"])
        return N("say", style=style, args=list(args))

    def e_guard(self, cond, body):
        return N("if", branches=[N("branch", cond=cond, body=body)], else_body=None)

    def e_val(self, kind):
        """A node of the kind asked for. The 'not' kinds are chosen so that the operation fails."""
        r = self.r
        if kind.startswith("#"):
            return N("int", n=int(kind[1:]))
        if kind == "int":
            return N("int", n=r.choice(E_INTS))
        if kind == "smallint":
            return N("int", n=r.randint(-5, 10))
        if kind == "negint":
            return N("int", n=r.choice([-1, -2, -3, -7, -100]))
        if kind == "big":
            k = r.random()
            if k < 0.35:
                return N("int", n=I64_MAX)
            if k < 0.6:
                return self.e_bigmin()
            if k < 0.8:
                return N("int", n=r.choice(E_BIG_POS))
            return N("int", n=-r.choice(E_BIG_POS))
        if kind == "bigmin":
            return self.e_bigmin()
        if kind == "bigmax":
            return N("int", n=I64_MAX)
        if kind == "bigmin_plus":
            return N("int", n=-I64_MAX)
        if kind == "hugefloat":
            return N("float", f=1e300)
        if kind == "overflow_list":
            return N("list", items=[N("int", n=I64_MAX), N("int", n=1)])
        if kind == "float":
            return N("float", f=r.choice(E_FLOATS))
        if kind == "frac":
            return N("float", f=r.choice(E_FRAC))
        if kind == "negnum":
            return r.choice([N("int", n=-5), N("float", f=-2.5), N("float", f=-0.5), N("int", n=-(2**40))])
        if kind == "zero":
            return r.choice([N("int", n=0), N("float", f=0.0), N("float", f=-0.0)])
        if kind == "num":
            k = r.random()
            if k < 0.5:
                return self.e_val("int")
            if k < 0.9:
                return self.e_val("float")
            return self.e_val("big")
        if kind == "text":
            k = r.random()
            if k < 0.6:
                return N("text", s=r.choice(E_TEXTS))
            if k < 0.85:
                return N("text", s=r.choice(E_EXACT))
            return self.e_val("longtext")
        if kind == "longtext":
            return N("text", s=r.choice(E_VERY_LONG if r.random() < 0.1 else E_LONG))
        if kind == "unparse":
            return N("text", s=r.choice(E_UNPARSE))
        if kind == "bool":
            return N("bool", b=r.random() < 0.5)
        if kind == "nothing":
            return N("nothing")
        if kind == "list0":
            return N("list", items=[])
        if kind == "list":
            return N("list", items=[self.e_val(r.choice(["smallint", "text", "float", "bool", "nothing"]))
                                    for _ in range(r.randint(1, 3))])
        if kind == "nlist":
            return N("list", items=[N("list", items=[self.e_val("smallint")]), self.e_val("smallint")])
        if kind == "mixed":
            return N("list", items=[N("int", n=1), N("text", s="a")])
        if kind == "global":
            return N("var", name=r.choice(sorted(E_NAMES)))
        if kind == "any":
            return self.e_val(r.choice(["num", "text", "bool", "nothing", "list", "global"]))
        # The 'not' kinds: values that make the operation fail.
        if kind == "notnum":
            return self.e_val(r.choice(["text", "bool", "nothing", "list0", "list", "unparse"]))
        if kind == "notnumtext":
            return self.e_val(r.choice(["unparse", "bool", "nothing", "list0"]))
        if kind == "nottext":
            return self.e_val(r.choice(["num", "bool", "nothing", "list0", "list"]))
        if kind == "notnumnottext":
            return self.e_val(r.choice(["bool", "nothing", "list0", "list"]))
        if kind == "notlist":
            return self.e_val(r.choice(["num", "text", "bool", "nothing"]))
        if kind == "notlistext":
            return self.e_val(r.choice(["num", "bool", "nothing"]))
        if kind == "notint":
            return self.e_val(r.choice(["float", "frac", "text", "bool", "nothing", "list0", "list"]))
        if kind == "nottruth":
            return self.e_val(r.choice(["num", "text", "nothing", "list0", "list"]))
        if kind == "iter":
            return self.e_val(r.choice(["num", "bool", "nothing"]))
        raise ValueError("unknown value kind " + kind)

    def e_bigmin(self):
        """The i64 minimum: it has no literal of its own."""
        return N("bin", op="-", a=N("int", n=-I64_MAX), b=N("int", n=1))

    def e_prefix(self):
        """The globals that every program has, and a few safe prints."""
        r = self.r
        top = [N("new", name="n0", e=N("int", n=r.randint(-3, 9))),
               N("new", name="t0", e=N("text", s=r.choice(E_TEXTS))),
               N("new", name="L0", e=N("list", items=[N("int", n=1), N("int", n=2), N("int", n=3)])),
               N("new", name="z0", e=N("nothing")),
               N("new", name="b0", e=N("bool", b=r.random() < 0.5)),
               N("new", name="f0", e=N("float", f=r.choice(E_FLOATS))),
               N("new", name="NL0", e=N("list", items=[N("list", items=[N("int", n=1), N("int", n=2)]),
                                                        N("list", items=[N("int", n=3)])]))]
        for _ in range(r.randint(1, 3)):
            top.append(self.e_safe_say())
        return top

    def e_safe_say(self):
        r = self.r
        k = r.random()
        if k < 0.45:
            args = [N("var", name=r.choice(sorted(E_NAMES)))]
        elif k < 0.6:
            args = [N("bin", op="+", a=N("var", name="n0"), b=N("int", n=1))]
        elif k < 0.7:
            args = [N("call", name="len", args=[N("var", name="L0")])]
        elif k < 0.8:
            args = [N("interp", parts=["v=", N("var", name="t0")])]
        else:
            args = [self.e_val(r.choice(["text", "float", "list", "bool", "nothing", "smallint"]))]
        return self.e_say(*args)

    # --- statement sites: each returns a list of statements; the last one fails ---------------

    def x_add(self):
        a, b = self.r.choice([("nothing", "num"), ("num", "nothing"), ("bool", "num"), ("num", "bool"),
                              ("list", "num"), ("num", "list"), ("bool", "nothing"), ("list", "bool"),
                              ("nothing", "nothing"), ("bool", "bool")])
        return [self.e_say(N("bin", op="+", a=self.e_val(a), b=self.e_val(b)))]

    def x_sub_text(self):
        return [self.e_say(N("bin", op="-", a=self.e_val("text"), b=self.e_val("any")))]

    def x_sub(self):
        a, b = self.r.choice([("num", "text"), ("num", "bool"), ("num", "nothing"), ("num", "list"),
                              ("bool", "num"), ("nothing", "num"), ("list", "num"), ("nothing", "text")])
        return [self.e_say(N("bin", op="-", a=self.e_val(a), b=self.e_val(b)))]

    def x_mul_text(self):
        r = self.r
        t = N("text", s=r.choice(["ab", "spud", "é🥔"]))
        k = r.random()
        if k < 0.4:
            return [self.e_say(N("bin", op="*", a=t, b=N("int", n=-r.choice([1, 2, 7]))))]
        if k < 0.6:
            return [self.e_say(N("bin", op="*", a=N("int", n=-3), b=t))]
        if k < 0.8:
            return [self.e_say(N("bin", op="*", a=t, b=N("int", n=r.choice(E_BIG_POS))))]
        return [self.e_say(N("bin", op="*", a=N("int", n=r.choice(E_BIG_POS)), b=t))]

    def x_mul(self):
        a, b = self.r.choice([("list", "num"), ("bool", "num"), ("text", "float"), ("text", "text"),
                              ("nothing", "int"), ("num", "list"), ("text", "nothing")])
        return [self.e_say(N("bin", op="*", a=self.e_val(a), b=self.e_val(b)))]

    def x_div0(self):
        return [self.e_say(N("bin", op="/", a=self.e_val("num"), b=self.e_val("zero")))]

    def x_div(self):
        a, b = self.r.choice([("text", "num"), ("num", "text"), ("list", "num"), ("bool", "bool"), ("num", "nothing")])
        return [self.e_say(N("bin", op="/", a=self.e_val(a), b=self.e_val(b)))]

    def x_mod0(self):
        return [self.e_say(N("bin", op="%", a=self.e_val("num"), b=self.e_val("zero")))]

    def x_mod(self):
        a, b = self.r.choice([("text", "num"), ("num", "text"), ("list", "list"), ("nothing", "num")])
        return [self.e_say(N("bin", op="%", a=self.e_val(a), b=self.e_val(b)))]

    def x_pow_nan(self):
        base = self.r.choice([N("float", f=-8.0), N("int", n=-8), N("float", f=-2.5)])
        return [self.e_say(N("bin", op="^", a=base, b=self.e_val("frac")))]

    def x_pow_big(self):
        base, exp = self.r.choice([(N("float", f=10.0), N("float", f=400.0)), (N("int", n=2), N("int", n=4294967296)),
                                   (N("int", n=2), N("int", n=64)), (N("int", n=0), N("int", n=-1)),
                                   (N("float", f=-0.0), N("float", f=-1.0)), (N("float", f=1e200), N("float", f=2.0)),
                                   (N("int", n=-2), N("int", n=4294967297)), (N("int", n=3), N("int", n=100))])
        return [self.e_say(N("bin", op="^", a=base, b=exp))]

    def x_pow(self):
        a, b = self.r.choice([("text", "num"), ("num", "text"), ("bool", "num"), ("list", "num")])
        return [self.e_say(N("bin", op="^", a=self.e_val(a), b=self.e_val(b)))]

    def x_neg(self):
        return [self.e_say(N("neg", a=self.e_val(self.r.choice(["text", "bool", "nothing", "list"]))))]

    def x_neg_min(self):
        return [self.e_say(N("neg", a=self.e_bigmin()))]

    def x_overflow(self):
        op, a, b = self.r.choice([
            ("+", N("int", n=I64_MAX), N("int", n=1)), ("-", self.e_bigmin(), N("int", n=1)),
            ("*", N("int", n=I64_MAX), N("int", n=2)), ("*", N("int", n=3037000500), N("int", n=3037000500)),
            ("/", self.e_bigmin(), N("int", n=-1)), ("+", N("float", f=1e308), N("float", f=1e308)),
            ("*", N("float", f=1e300), N("float", f=1e300)), ("-", N("float", f=-1e308), N("float", f=1e308)),
            ("%", self.e_bigmin(), N("int", n=-1))])
        return [self.e_say(N("bin", op=op, a=a, b=b))]

    def x_cmp(self):
        op = self.r.choice(["<", ">", "<=", ">="])
        a, b = self.r.choice([("text", "num"), ("num", "text"), ("list", "list"), ("bool", "num"),
                              ("nothing", "nothing"), ("nothing", "num"), ("list", "num"), ("text", "bool")])
        return [self.e_say(N("bin", op=op, a=self.e_val(a), b=self.e_val(b)))]

    def x_in(self):
        op = self.r.choice(["in", "notin"])
        a, b = self.r.choice([("num", "num"), ("num", "text"), ("text", "num"), ("list", "num"),
                              ("bool", "bool"), ("nothing", "text"), ("num", "nothing")])
        return [self.e_say(N("bin", op=op, a=self.e_val(a), b=self.e_val(b)))]

    def x_index_empty(self):
        k = self.r.choice([0, -1, 5])
        return [self.e_say(N("index", a=N("list", items=[]), idx=N("int", n=k)))]

    def x_index_oob(self):
        r = self.r
        k = r.random()
        if k < 0.4:
            base = N("var", name="L0")
            n = 3
        elif k < 0.7:
            n = r.randint(1, 3)
            base = N("list", items=[N("int", n=i) for i in range(n)])
        else:
            text = r.choice(["é🥔", "abc", "x", "ΑΣ"])
            base = N("text", s=text)
            n = len(text)
        pos = r.choice([n, n + 3, -(n + 1), -(n + 7), -I64_MAX - 1, 9223372036854775807])
        if pos == -I64_MAX - 1:
            pos_node = self.e_bigmin()
        else:
            pos_node = N("int", n=pos)
        return [self.e_say(N("index", a=base, idx=pos_node))]

    def x_index_pos(self):
        base = self.r.choice([N("var", name="L0"), N("text", s="abc"), N("list", items=[N("int", n=1)])])
        return [self.e_say(N("index", a=base, idx=self.e_val("notint")))]

    def x_index_cont(self):
        return [self.e_say(N("index", a=self.e_val("notlistext"), idx=N("int", n=0)))]

    def x_setidx_text(self):
        return [N("setidx", name="t0", idx=self.e_val("smallint"), e=N("text", s="x"))]

    def x_setidx_cont(self):
        return [N("setidx", name=self.r.choice(["n0", "b0", "z0", "f0"]), idx=self.e_val("smallint"),
                  e=N("int", n=1))]

    def x_setidx_oob(self):
        pos = self.r.choice([N("int", n=3), N("int", n=10), N("int", n=-4), self.e_bigmin()])
        return [N("setidx", name="L0", idx=pos, e=N("int", n=1))]

    def x_setidx_pos(self):
        return [N("setidx", name="L0", idx=self.e_val("notint"), e=N("int", n=1))]

    def x_add_stmt(self):
        name, kind = self.r.choice([("b0", "nottext"), ("z0", "nottext"), ("n0", "notnumnottext")])
        return [N("add", e=self.e_val(kind), name=name, idxs=[])]

    def x_sub_stmt(self):
        name = self.r.choice(["t0", "n0", "z0", "b0", "L0"])
        kind = "notnum" if name == "n0" else "any"
        return [N("subtract", e=self.e_val(kind), name=name, idxs=[])]

    def x_remove_cont(self):
        return [N("remove", e=self.e_val("any"), name=self.r.choice(["n0", "t0", "b0", "z0", "f0"]), idxs=[])]

    def x_remove_missing(self):
        value = self.r.choice([N("int", n=99), N("text", s="zz"), N("list", items=[N("int", n=9)]),
                               N("nothing"), N("bool", b=True), N("float", f=2.5)])
        return [N("remove", e=value, name="L0", idxs=[])]

    def x_compound(self):
        name, op, kind = self.r.choice([("b0", "+=", "num"), ("n0", "-=", "unparse"), ("t0", "-=", "num"),
                                        ("n0", "*=", "list"), ("n0", "/=", "zero"), ("L0", "*=", "num"),
                                        ("z0", "+=", "num")])
        return [N("compound", name=name, idxs=[], op=op, e=self.e_val(kind))]

    def x_undef_read(self):
        return [self.e_say(N("var", name=self.r.choice(E_UNDEF)))]

    def x_undef_set(self):
        return [N("set", name=self.r.choice(E_UNDEF), idxs=[], e=N("int", n=1), form="to")]

    def x_undef_compound(self):
        return [N("compound", name=self.r.choice(E_UNDEF), idxs=[], op="+=", e=N("int", n=1))]

    def x_builtin(self):
        name, kinds = self.r.choice(E_BAD_CALLS)
        args = [self.e_val(k) for k in kinds]
        if self.r.random() < 0.3:
            return [N("new", name="r_out", e=N("call", name=name, args=args))]
        return [self.e_say(N("call", name=name, args=args))]

    def x_count(self):
        r = self.r
        which = r.choice(["from", "to", "step", "zero", "zero", "float0"])
        a, b, step = N("int", n=1), N("int", n=3), None
        if which == "from":
            a = self.e_val("notint")
        elif which == "to":
            b = self.e_val("notint")
        elif which == "step":
            step = self.e_val("notint")
        elif which == "zero":
            step = N("int", n=0)
        else:
            step = N("float", f=0.0)
        return [N("count", var="cnt_a", a=a, b=b, step=step, body=[self.e_say(N("var", name="cnt_a"))])]

    def x_repeat(self):
        return [N("repeat", e=self.e_val("notint"), body=[self.e_say(N("text", s="r"))])]

    def x_foreach(self):
        return [N("foreach", var="item_x", e=self.e_val("iter"), body=[self.e_say(N("var", name="item_x"))])]

    def x_exit(self):
        # `exit (-1)` parses as a call to a function called exit, so no value starts with a bracket.
        k = self.r.choice(["float", "text", "bool", "nothing", "list0", "list"])
        return [N("exit", e=N("float", f=2.5) if k == "float" else self.e_val(k))]

    def x_sleep(self):
        return [N("sleep", e=self.e_val("notnum"), unit=self.r.choice(["seconds", "", "ms", "minutes"]))]

    def x_input_eof(self):
        return [N("input", kind=self.r.choice(["int", "float", "text", "number"]), var="x_in")]

    def x_input_int(self):
        self.input_lines.append(self.r.choice(E_BAD_INT_LINES))
        self.uses_input = True
        return [N("input", kind="int", var="x_in")]

    def x_input_float(self):
        self.input_lines.append(self.r.choice(E_BAD_FLOAT_LINES))
        self.uses_input = True
        return [N("input", kind="float", var="x_in")]

    def x_ask_retry(self):
        r = self.r
        if r.random() < 0.25:  # the prompt itself fails: nothing is printed, no line is read
            self.input_lines.append(r.choice(E_JUNK))
            self.uses_input = True
            return [N("input", kind="number", var="x_in", form="ask",
                      prompt=N("bin", op="+", a=N("nothing"), b=N("int", n=1)), word="number")]
        for _ in range(r.randint(1, 3)):
            self.input_lines.append(r.choice(E_JUNK))
        self.uses_input = True
        return [N("input", kind="number", var="x_in", form="ask",
                  prompt=N("text", s=r.choice(E_PROMPTS)), word="number")]

    def x_give_back_err(self):
        """A function gives back a failing value: the error is on the give back line, inside it."""
        name = "gb%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0"],
                             body=[self.e_say(N("text", s="giving")),
                                   N("return", e=N("bin", op="-", a=self.e_val("text"), b=self.e_val("any")))]))
        return [self.e_say(N("call", name=name, args=[N("int", n=1)]))]

    def x_if_truth(self):
        return [N("if", branches=[N("branch", cond=self.e_val("nottruth"),
                                    body=[self.e_say(N("text", s="yes"))])], else_body=None)]

    def x_not(self):
        return [self.e_say(N("not", a=self.e_val("nottruth")))]

    def x_andor(self):
        r = self.r
        op = r.choice(["and", "or"])
        k = r.random()
        if k < 0.3:
            a = self.e_val("nottruth")
        else:
            a = N("bool", b=(op == "and"))  # 'and' goes on, 'or' goes on: the second side runs
        return [self.e_say(N("bin", op=op, a=a, b=self.e_val("nottruth")))]

    def x_say_multi(self):
        return [self.e_say(N("int", n=1), N("text", s="two"), N("bin", op="+", a=N("nothing"), b=N("int", n=1)))]

    def x_interp(self):
        return [self.e_say(N("interp", parts=["val: ", N("bin", op="-", a=self.e_val("text"),
                                                         b=self.e_val("num"))]))]

    # --- condition sites: each returns an expression that fails when it is used as a condition

    def c_truth(self):
        return self.e_val("nottruth")

    def c_not(self):
        return N("not", a=self.e_val("nottruth"))

    def c_cmp(self):
        return N("bin", op="<", a=self.e_val("text"), b=self.e_val("num"))

    def c_index(self):
        return N("index", a=N("list", items=[]), idx=N("int", n=0))

    def c_andor(self):
        return N("bin", op="and", a=N("bool", b=True), b=self.e_val("nottruth"))

    def c_userfn(self):
        """A user function that gives back a number: the caller's condition is not a truth."""
        name = "gc%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0"], body=[N("return", e=self.e_val("smallint"))]))
        return N("call", name=name, args=[self.e_val("smallint")])

    def x_depth(self):
        """A function that calls itself without an 'if': 3000 calls deep, then the error."""
        name = "gd%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0"],
                             body=[N("return", e=N("call", name=name,
                                                   args=[N("bin", op="+", a=N("var", name="p0"), b=N("int", n=1))]))]))
        return [self.e_say(N("call", name=name, args=[N("int", n=0)]))]

    def x_exit_fn(self):
        """exit inside a function that a statement calls: the program ends with that code."""
        name = "gx%d" % self.serial
        self.serial += 1
        code = self.r.choice([N("int", n=3), N("int", n=256), N("int", n=4294967297), N("var", name="n0"),
                              N("int", n=2147483648)])
        self.e_defs.append(N("func", name=name, params=["p0"], body=[self.e_say(N("text", s="bye")), N("exit", e=code)]))
        return [self.e_say(N("text", s="before"), N("call", name=name, args=[N("int", n=1)]))]

    def c_exit_fn(self):
        """exit inside a function that a condition calls."""
        name = "gy%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0"],
                             body=[self.e_say(N("text", s="bye cond")), N("exit", e=N("var", name="n0"))]))
        return N("call", name=name, args=[N("int", n=1)])

    def x_input_operand(self):
        """A value read from stdin is the operand of the failing operation (its text or number
        goes into the message)."""
        r = self.r
        kind = r.choice(["str", "int", "float"])
        if kind == "str":
            self.input_lines.append(r.choice(IN_TEXT_OK))
            err = N("bin", op="-", a=N("var", name="v_in"), b=N("int", n=1))
        elif kind == "int":
            self.input_lines.append(r.choice(IN_INT_GOOD))
            if r.random() < 0.5:
                err = N("bin", op="+", a=N("var", name="v_in"), b=N("int", n=1))  # overflow at the edges
            else:
                err = N("bin", op="-", a=N("var", name="v_in"), b=N("text", s="x"))
        else:
            self.input_lines.append(r.choice(IN_FLT_GOOD))
            err = N("bin", op="-", a=N("var", name="v_in"), b=N("text", s="x"))
        self.uses_input = True
        return [N("input", kind=("text" if kind == "str" else kind), var="v_in"), self.e_say(err)]

    def x_order_two(self):
        """Two failing operands in one statement: the first one in evaluation order is the error."""
        r = self.r
        first = N("bin", op="+", a=N("nothing"), b=N("int", n=1))
        second = N("bin", op="-", a=self.e_val("bool"), b=self.e_val("smallint"))
        k = r.random()
        if k < 0.3:
            return [self.e_say(first, second)]
        if k < 0.6:
            return [self.e_say(N("bin", op="*", a=first, b=second))]
        if k < 0.8:
            return [self.e_say(N("list", items=[second, first]))]
        name = "go%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0", "p1"], body=[N("return", e=N("var", name="p0"))]))
        return [self.e_say(N("call", name=name, args=[first, second]))]

    def x_order_target(self):
        """A compound assignment to a name that does not exist: the target fails before the value
        (which prints) is worked out."""
        name = "gs%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0"], body=[self.e_say(N("text", s="side effect"))]))
        return [N("compound", name=self.r.choice(E_UNDEF), idxs=[], op="+=",
                  e=N("call", name=name, args=[N("int", n=1)]))]

    def x_call_then_err(self):
        """A call prints first; the error is in the same statement, after the call."""
        name = "gq%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0"],
                             body=[self.e_say(N("text", s="inside")), N("return", e=N("var", name="p0"))]))
        bad = N("bin", op="+", a=N("nothing"), b=N("int", n=1))
        return [self.e_say(N("call", name=name, args=[N("int", n=1)]), bad)]

    def x_nested_set(self):
        """A set through two levels of [ ]: the first level is a number, or the second is out of range."""
        r = self.r
        if r.random() < 0.5:
            return [N("set", name="L0", idxs=[N("int", n=0), self.e_val("smallint")], e=N("int", n=7), form="to")]
        k = r.choice([1, 2, -3, 5])
        return [N("set", name="NL0", idxs=[N("int", n=1), N("int", n=k)], e=N("int", n=7), form="to")]

    def c_fn_err(self):
        """A condition that calls a function whose body fails."""
        name = "gf%d" % self.serial
        self.serial += 1
        body = [self.e_say(N("text", s="in cond fn"))] + getattr(self, self.e_pick(E_STMT_SITES))()
        self.e_defs.append(N("func", name=name, params=["p0"], body=body + [N("return", e=N("bool", b=True))]))
        return N("call", name=name, args=[N("int", n=1)])

    def c_call_then_err(self):
        """A call prints, returns true, and the condition goes on to a failing operand."""
        name = "gk%d" % self.serial
        self.serial += 1
        self.e_defs.append(N("func", name=name, params=["p0"],
                             body=[self.e_say(N("text", s="cond fn")), N("return", e=N("bool", b=True))]))
        return N("bin", op="and", a=N("call", name=name, args=[N("int", n=1)]), b=self.e_val("nottruth"))

    # --- contexts ------------------------------------------------------------------------------

    def e_stmt_wrap(self, ctx, body):
        r = self.r
        if ctx == "top":
            return body
        if ctx == "func":
            fbody = body
            if r.random() < 0.25:  # a local read before its `new var` ran
                fbody = [self.e_say(N("var", name="loc1")), N("new", name="loc1", e=N("int", n=5))]
            name = "g%d" % self.serial
            self.serial += 1
            self.e_defs.append(N("func", name=name, params=["p0"], body=fbody))
            call = N("call", name=name, args=[self.e_val(r.choice(["smallint", "text", "nothing"]))])
            return [self.e_say(N("text", s="in f"), call)]
        if ctx == "count":
            return [N("count", var="loop_i", a=N("int", n=1), b=N("int", n=2), step=None,
                      body=[self.e_say(N("var", name="loop_i")),
                            self.e_guard(N("bin", op=">", a=N("var", name="loop_i"), b=N("int", n=1)), body)])]
        if ctx == "while":
            w = N("var", name="w_k")
            return [N("new", name="w_k", e=N("int", n=0)),
                    N("while", cond=N("bin", op="<", a=w, b=N("int", n=3)),
                      body=[N("set", name="w_k", idxs=[], e=N("bin", op="+", a=N("var", name="w_k"),
                                                             b=N("int", n=1)), form="to"),
                            self.e_guard(N("bin", op=">", a=N("var", name="w_k"), b=N("int", n=1)), body)])]
        if ctx == "if":
            return [N("if", branches=[N("branch", cond=N("bool", b=True), body=body)], else_body=None)]
        if ctx == "ifelse":
            return [N("if", branches=[N("branch", cond=N("bool", b=False), body=[self.e_say(N("text", s="no"))])],
                    else_body=body)]
        if ctx == "elif":
            return [N("if", branches=[N("branch", cond=N("bool", b=False), body=[self.e_say(N("text", s="no"))]),
                                      N("branch", cond=N("bool", b=True), body=body)], else_body=None)]
        if ctx == "foreach":
            return [N("foreach", var="item_x", e=N("list", items=[N("int", n=1), N("int", n=2)]),
                      body=[self.e_say(N("var", name="item_x")),
                            self.e_guard(N("bin", op=">", a=N("var", name="item_x"), b=N("int", n=1)), body)])]
        if ctx == "repeat":
            return [N("repeat", e=N("int", n=2), body=body)]
        if ctx == "nested":  # two loops; the error only on the last pass of the inner one
            inner = N("count", var="loop_j", a=N("int", n=1), b=N("int", n=2), step=None,
                      body=[self.e_say(N("var", name="loop_j")),
                            self.e_guard(N("bin", op="and",
                                           a=N("bin", op=">", a=N("var", name="loop_i"), b=N("int", n=1)),
                                           b=N("bin", op=">", a=N("var", name="loop_j"), b=N("int", n=1))), body)])
            return [N("count", var="loop_i", a=N("int", n=1), b=N("int", n=2), step=None, body=[inner])]
        if ctx == "bigout":  # 5000 lines of output, then the error
            return [N("count", var="loop_i", a=N("int", n=1), b=N("int", n=5000), step=None,
                      body=[self.e_say(N("var", name="loop_i")),
                            self.e_guard(N("bin", op="==", a=N("var", name="loop_i"), b=N("int", n=5000)), body)])]
        raise ValueError(ctx)

    def e_cond_wrap(self, ctx, cond):
        w = N("var", name="w_k")
        if ctx == "ifc":
            return [N("if", branches=[N("branch", cond=cond, body=[self.e_say(N("text", s="yes"))])], else_body=None)]
        if ctx == "elifc":
            return [N("if", branches=[N("branch", cond=N("bool", b=False), body=[self.e_say(N("text", s="no"))]),
                                      N("branch", cond=cond, body=[self.e_say(N("text", s="yes"))])], else_body=None)]
        if ctx == "whilec":
            # Pass 1 takes the `or` short cut; pass 2 has to evaluate the condition, so the error
            # is found on the second pass and must name the while line.
            c = N("bin", op="and", a=N("bin", op="<", a=w, b=N("int", n=2)),
                  b=N("bin", op="or", a=N("bin", op="<", a=N("var", name="w_k"), b=N("int", n=1)), b=cond))
            return [N("new", name="w_k", e=N("int", n=0)),
                    N("while", cond=c, body=[N("set", name="w_k", idxs=[], e=N("bin", op="+", a=N("var", name="w_k"),
                                                                              b=N("int", n=1)), form="to")])]
        raise ValueError(ctx)

    def e_program(self):
        r = self.r
        self.e_defs = []
        pre = self.e_prefix()
        mid = []
        roll = r.random()
        if roll < 0.08:
            pass  # control program: nothing fails
        elif roll < 0.4:
            cond = getattr(self, self.e_pick(E_COND_SITES))()
            mid = self.e_cond_wrap(self.e_pick(E_COND_CTX), cond)
        else:
            body = getattr(self, self.e_pick(E_STMT_SITES))()
            mid = self.e_stmt_wrap(self.e_pick(E_STMT_CTX), body)
        suffix = [self.e_safe_say() for _ in range(r.choice([0, 1, 1, 2]))]
        if r.random() < 0.12:
            suffix.append(N("exit", e=r.choice([None, N("int", n=3), N("int", n=256), N("int", n=2147483648),
                                                N("int", n=4294967297), N("int", n=0), N("var", name="n0")])))
        return N("program", body=self.e_defs + pre + mid + suffix)


def generate(seed, index, attempt, focus="mixed"):
    """(program tree, stdin text) for one attempt at one index. Deterministic."""
    g = Gen(random.Random("fuzz-asm:%d:%d:%d" % (seed, index, attempt)), focus)
    prog = g.program()
    return prog, g.stdin_text()


# ---------------------------------------------------------------------------------------------
# Running the two backends
# ---------------------------------------------------------------------------------------------

def run(cmd, stdin=b"", env=None, timeout=30):
    e = dict(os.environ)
    e.update(env or {})
    try:
        p = subprocess.run(cmd, input=stdin, capture_output=True, env=e, timeout=timeout)
        # surrogateescape keeps every byte: invalid UTF-8 output must differ, not look like U+FFFD.
        return p.returncode, p.stdout.decode("utf-8", "surrogateescape"), p.stderr.decode("utf-8", "surrogateescape")
    except subprocess.TimeoutExpired:
        return None, "", "TIMEOUT"


def interp_msg(stderr):
    """(message, hint) from the interpreter's rendered error (NO_COLOR). A message can span
    several lines (a text value may hold a newline), so every line up to the hint is kept."""
    lines = stderr.split("\n")
    for idx, l in enumerate(lines):
        m = re.match(r"^\s*\|\s(?:\s*\^+\s)(.*)$", l)  # a caret line: the span has a length
        if m:
            msg_lines = [m.group(1)]
            rest = lines[idx + 1:]
            break
        # No span (a zero-width error): the message follows a bar, "   | text", after the excerpt.
        m = re.match(r"^\s*\|\s(\S.*)$", l)
        if m and not re.match(r"^\s*\d+\s*\|", l) and idx > 0 and "(while running)" not in l:
            msg_lines = [m.group(1)]
            rest = lines[idx + 1:]
            break
    else:
        return None, None
    hint = None
    for l in rest:
        if l.lstrip().startswith("= hint: "):
            hint = l.lstrip()[len("= hint: "):]
            break
        msg_lines.append(l)
    msg = "\n".join(msg_lines)
    if msg.endswith("\n"):
        msg = msg[:-1]  # the newline that ends the last line of stderr
    return msg, hint


def asm_msg(stderr):
    """(message, hint) from a baked program's stderr, read the same way as interp_msg."""
    lines = stderr.split("\n")
    for idx, l in enumerate(lines):
        if "(while running)" in l:
            rest = lines[idx + 1:]
            break
    else:
        return None, None
    msg_lines, hint = [], None
    for l in rest:
        if l.startswith("   = hint: "):
            hint = l[len("   = hint: "):]
            break
        msg_lines.append(l)
    if msg_lines and msg_lines[0].startswith("   "):
        msg_lines[0] = msg_lines[0][3:]
    msg = "\n".join(msg_lines)
    if msg.endswith("\n"):
        msg = msg[:-1]
    return msg, hint


def err_line(stderr):
    """The line number in the header of a runtime error: "Potato problem in f.ptl, line N" (the
    interpreter) or "Potato problem on line N" (a baked program). None when there is no header.
    Round 4: the line is compared too (it is part of the output, and loop conditions and
    otherwise-if branches have lines of their own)."""
    m = re.search(r"Potato problem (?:in [^\n]*?, line|on line) (\d+)", stderr)
    return int(m.group(1)) if m else None


def edit_distance(a, b):
    """Levenshtein distance, as error.rs computes it for the suggestions."""
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def same_message(i_msg, a_msg):
    """(message, hint) pairs from the two backends agree. Two accepted differences, both about
    "There is no variable called 'x'." hints:
    (a) the known divergence 3: for a variable that is only defined LATER in the program, the
        baker suggests it ("Did you mean 'y'?") while the interpreter has not seen it yet and
        says "Make it first with: new var ...".
    (b) two suggestions at the same edit distance: the interpreter gathers the candidates from a
        HashMap, so its tie-break changes from run to run (reported in issues_remaining). Both
        suggestions must be at the same distance from the missing name."""
    (im, ih), (am, ah) = i_msg, a_msg
    if im != am:
        return False
    if ih == ah:
        return True
    if (ih or "").startswith("Make it first") and (ah or "").startswith("Did you mean"):
        return True
    m = re.match(r"^There is no variable called '(.*)'\.$", im or "")
    si = re.match(r"^Did you mean '(.*)'\?$", ih or "")
    sa = re.match(r"^Did you mean '(.*)'\?$", ah or "")
    if m and si and sa:
        missing = m.group(1).lower()
        return edit_distance(missing, si.group(1).lower()) == edit_distance(missing, sa.group(1).lower())
    return False


def to_2_0(ptl):
    """The generator writes PotatoLang 1.0 syntax: rewrite the file in place in 2.0 syntax."""
    rc, _, _ = run([POTATO, "migrate", ptl, "-o", ptl], timeout=30)
    return rc == 0


def parses(ptl):
    if not to_2_0(ptl):
        return False
    rc, _, _ = run([POTATO, "check", ptl], timeout=30)
    return rc == 0


def check(text, stdin, work, rt_dir, env_extra=None):
    """Run one program both ways. 'kind' is '' when they agree, else what differs.
    env_extra: more environment for the native run only (round 2: POTATO_GC_STRESS)."""
    os.makedirs(work, exist_ok=True)
    ptl = os.path.join(work, "prog.ptl")
    with open(ptl, "w") as f:
        f.write(text)
    to_2_0(ptl)
    stdin_b = stdin.encode("utf-8", "surrogateescape")
    ic, i_out, i_err = run([POTATO, "run", ptl, "--seed", "42", "--no-sleep", "--no-color"], stdin_b, {"NO_COLOR": "1"})
    if ic is None:
        return {"kind": "INTERP_TIMEOUT", "detail": "the interpreter did not finish"}
    if "panicked at" in i_err:
        return {"kind": "INTERP_PANIC", "detail": i_err.strip()[-600:]}
    if ic < 0:
        # Killed by a signal with no message: the out-of-memory killer (accepted divergence 4).
        return {"kind": "INTERP_KILLED", "detail": "killed by signal %d" % -ic}
    s_path = os.path.join(work, "prog.s")
    o_path = os.path.join(work, "prog.o")
    b_path = os.path.join(work, "prog.bin")
    bc, _, be = run([POTATO, "bake", ptl, "--to", "asm", "-o", s_path], env={"POTATO_ASM_RUNTIME_DIR": rt_dir}, timeout=120)
    if bc != 0:
        return {"kind": "BAKEFAIL", "detail": be.strip()[-600:]}
    ac, _, ae = run(["as", s_path, "-o", o_path], timeout=120)
    if ac != 0:
        return {"kind": "ASMFAIL", "detail": "\n".join(ae.splitlines()[:12])}
    lc, _, le = run(["ld", "-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start", o_path, "-o", b_path], timeout=120)
    if lc != 0:
        return {"kind": "LINKFAIL", "detail": le.strip()[-600:]}
    native_env = {"POTATO_SEED": "42", "POTATO_NO_SLEEP": "1"}
    native_env.update(env_extra or {})
    rc, a_out, a_err = run([b_path], stdin_b, native_env)
    if rc is None:
        return {"kind": "TIMEOUT", "detail": "the native program did not finish"}
    if rc < 0:
        return {"kind": "CRASH", "detail": "killed by signal %d\n%s" % (-rc, a_err.strip()[-300:])}
    if "can't cook" in a_err:
        return {"kind": "STUB", "detail": a_err.strip()[:300]}
    kinds = []
    if a_out != i_out:
        kinds.append("STDOUT")
    if rc != ic:
        kinds.append("EXIT")
    im = ih = am = ah = None
    il = al = None
    if ic == 1 and rc == 1:
        im, ih = interp_msg(i_err)
        am, ah = asm_msg(a_err)
        if not same_message((im, ih), (am, ah)):
            kinds.append("MSG")
        il, al = err_line(i_err), err_line(a_err)
        if il != al:
            kinds.append("LINE")
    return {
        "kind": "+".join(kinds),
        "i_out": i_out, "a_out": a_out, "i_code": ic, "a_code": rc,
        "i_msg": (im, ih), "a_msg": (am, ah), "a_err": a_err.strip()[:600],
        "i_line": il, "a_line": al,
    }


def describe(res):
    if res.get("kind", "").startswith(("INTERP", "BAKEFAIL", "ASMFAIL", "LINKFAIL", "CRASH", "TIMEOUT", "STUB")):
        return "  detail: " + str(res.get("detail", "")).replace("\n", "\n          ")
    lines = ["  interp: exit %s, stdout %r" % (res.get("i_code"), res.get("i_out", "")[-300:]),
             "  asm:    exit %s, stdout %r" % (res.get("a_code"), res.get("a_out", "")[-300:])]
    if "MSG" in res.get("kind", ""):
        lines.append("  interp message: %r / hint %r" % res["i_msg"])
        lines.append("  asm message:    %r / hint %r" % res["a_msg"])
    if "LINE" in res.get("kind", ""):
        lines.append("  interp error on line %s, asm error on line %s" % (res.get("i_line"), res.get("a_line")))
    return "\n".join(lines)


# ---------------------------------------------------------------------------------------------
# Minimizing: edits on the tree, most effective first
# ---------------------------------------------------------------------------------------------

def get_slot(root, path):
    """(container node, field, index) for the last step of path."""
    node = root
    for key, idx in path[:-1]:
        node = node.f[key] if idx is None else node.f[key][idx]
    key, idx = path[-1]
    return node, key, idx


def candidates(root):
    """Yield (label, edit) pairs. An edit is applied to a clone of the tree by apply_edit."""
    nodes = list(walk(root))
    # 1. delete a statement, an argument, an item, or a branch
    for path, node in nodes:
        key, idx = path[-1]
        if idx is None:
            continue
        container, _, _ = get_slot(root, path)
        if key in ("body", "branches") and len(container.f[key]) <= 1:
            continue
        yield ("delete", path), ("delete", path)
    # 2. replace a block statement by the statements of one of its bodies
    for path, node in nodes:
        key, idx = path[-1]
        if idx is None or node.k not in ("if", "count", "repeat", "while", "foreach", "loop"):
            continue
        if node.k == "if":
            bodies = [b.f["body"] for b in node.f["branches"]]
            if node.f["else_body"] is not None:
                bodies.append(node.f["else_body"])
        else:
            bodies = [node.f["body"]]
        for bi in range(len(bodies)):
            yield ("flatten", path, bi), ("flatten", path, bi)
    # 3. replace an expression by one of its operands
    for path, node in nodes:
        if node.k not in EXPR_KINDS:
            continue
        for key, val in node.f.items():
            kids = [val] if isinstance(val, N) else [x for x in val if isinstance(x, N)] if isinstance(val, list) else []
            for kid in kids:
                if kid.k in EXPR_KINDS:
                    yield ("operand", path, kid.k), ("replace", path, kid)
    # 4. simpler literals
    for path, node in nodes:
        if node.k == "int":
            for v in (0, 1, -1):
                if v != node.f["n"]:
                    yield ("literal", path, v), ("replace", path, N("int", n=v))
        elif node.k == "float":
            for v in (0.0, 1.0):
                if (v, math.copysign(1, v)) != (node.f["f"], math.copysign(1, node.f["f"])):
                    yield ("literal", path, v), ("replace", path, N("float", f=v))
        elif node.k == "text" and node.f["s"] != "":
            yield ("literal", path, ""), ("replace", path, N("text", s=""))


def apply_edit(root, edit, tree_for_flatten):
    r = root.clone()
    op = edit[0]
    if op == "delete":
        parent, key, idx = get_slot(r, edit[1])
        del parent.f[key][idx]
    elif op == "flatten":
        path, bi = edit[1], edit[2]
        block = get_slot_node(tree_for_flatten, path)
        if block.k == "if":
            bodies = [b.f["body"] for b in block.f["branches"]]
            if block.f["else_body"] is not None:
                bodies.append(block.f["else_body"])
        else:
            bodies = [block.f["body"]]
        parent, key, idx = get_slot(r, path)
        parent.f[key][idx:idx + 1] = [x.clone() for x in bodies[bi]]
    elif op == "replace":
        parent, key, idx = get_slot(r, edit[1])
        new = edit[2].clone()
        if idx is None:
            parent.f[key] = new
        else:
            parent.f[key][idx] = new
    else:
        raise ValueError(op)
    return r


def get_slot_node(root, path):
    node = root
    for key, idx in path:
        node = node.f[key] if idx is None else node.f[key][idx]
    return node


def minimize(tree, stdin, kind, work, rt_dir, budget, log, env=None):
    """Smallest tree (by text) whose run still shows a mismatch of the same kind."""
    cache = {}
    checks = [0]

    def still_bad(text):
        if text in cache:
            return cache[text] == kind
        if checks[0] >= budget:
            return False
        checks[0] += 1
        res = check(text, stdin, work, rt_dir, env)
        cache[text] = res["kind"]
        return res["kind"] == kind

    best = tree
    best_text = render_program(best)
    improved = True
    while improved and checks[0] < budget:
        improved = False
        for label, edit in list(candidates(best)):
            if checks[0] >= budget:
                break
            # Flatten edits name a block by its path in the current best tree.
            tree2 = apply_edit(best, edit, best)
            text = render_program(tree2)
            if (len(text), text) >= (len(best_text), best_text):
                continue  # only strictly smaller programs, so the loop ends
            if still_bad(text):
                best, best_text = tree2, text
                log("    kept: %s" % (label[0],))
                improved = True
                break
    return best, best_text


# ---------------------------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------------------------

def snapshot_runtime(rt_dir, dest):
    shutil.rmtree(dest, ignore_errors=True)
    os.makedirs(dest)
    for part in PARTS:
        src = os.path.join(rt_dir, part)
        if not os.path.exists(src):
            sys.exit("fuzz-asm: missing runtime file %s" % src)
        shutil.copyfile(src, os.path.join(dest, part))


def gc_for(args, i):
    """POTATO_GC_STRESS for the native run of program i (0 = no stress). Deterministic."""
    if args.gc_stress <= 0:
        return 0
    r = random.Random("fuzz-asm-gc:%d:%d" % (args.seed, i))
    return r.choice([1, 2, 3]) if r.random() < args.gc_stress else 0


def process(i, args, snap, out):
    """Generate program i (retrying until it parses), then run it both ways."""
    work = os.path.join(out, "work", str(i))
    os.makedirs(work, exist_ok=True)
    tree = stdin = text = None
    for attempt in range(12):
        tree, stdin = generate(args.seed, i, attempt, args.focus)
        text = render_program(tree)
        with open(os.path.join(work, "parse.ptl"), "w") as f:
            f.write(text)
        if parses(os.path.join(work, "parse.ptl")):
            break
    else:
        shutil.rmtree(work, ignore_errors=True)
        return {"i": i, "status": "discarded"}
    base = os.path.join(out, "prog_%d" % i)
    with open(base + ".ptl", "w") as f:
        f.write(text)
    if stdin:
        with open(base + ".in", "wb") as f:
            f.write(stdin.encode("utf-8", "surrogateescape"))
    gc = gc_for(args, i)
    if args.focus == "lists" and "to 250000" in text:
        gc = 0  # a live chain of 250,000 levels: the collector under stress would take hours
    env = {"POTATO_GC_STRESS": str(gc)} if gc else {}
    res = check(text, stdin, work, snap, env)
    if not args.keep:
        shutil.rmtree(work, ignore_errors=True)
    kind = res["kind"]
    status = "ok" if kind == "" else ("panic" if kind == "INTERP_PANIC" else "killed" if kind == "INTERP_KILLED"
                                      else "slow" if kind == "INTERP_TIMEOUT" else "mismatch")
    return {"i": i, "status": status, "kind": kind, "res": res, "tree": tree, "text": text,
            "stdin": stdin or "", "env": env, "gc": gc}


def main():
    ap = argparse.ArgumentParser(description="Differential fuzzing: the x86-64 baker against the interpreter.")
    ap.add_argument("--seed", type=int, required=True)
    ap.add_argument("--count", type=int, required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--rt", default=RT_DEFAULT)
    ap.add_argument("--budget", type=int, default=250)
    ap.add_argument("--no-minimize", action="store_true")
    ap.add_argument("--show", action="store_true")
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--focus", choices=["mixed", "text", "lists", "control", "numbers", "errors"], default="mixed")
    ap.add_argument("--gc-stress", type=float, default=0.0)
    args = ap.parse_args()
    if not os.path.exists(POTATO):
        print("build potato first: cd potato_lang && cargo build --release", file=sys.stderr)
        return 2
    for tool in ("as", "ld"):
        if shutil.which(tool) is None:
            print("fuzz-asm needs '%s' (binutils)" % tool, file=sys.stderr)
            return 2
    jobs = max(1, min(6, args.jobs))
    out = os.path.abspath(args.out)
    os.makedirs(out, exist_ok=True)
    snap = os.path.join(out, "runtime")
    snapshot_runtime(os.path.abspath(args.rt), snap)

    results = []
    with cf.ThreadPoolExecutor(max_workers=jobs) as ex:
        futs = [ex.submit(process, i, args, snap, out) for i in range(args.count)]
        for fut in cf.as_completed(futs):
            results.append(fut.result())
    results.sort(key=lambda r: r["i"])

    counts = {"ok": 0, "mismatch": 0, "panic": 0, "discarded": 0, "killed": 0, "slow": 0}
    exits = {"0": 0, "1": 0, "other": 0}
    for r in results:
        counts[r["status"]] += 1
        if "res" in r and "i_code" in r["res"]:
            code = r["res"]["i_code"]
            exits[str(code) if code in (0, 1) else "other"] += 1
        if args.show and "text" in r:
            print("---- prog_%d.ptl ----" % r["i"])
            print(r["text"], end="")
        if r["status"] == "killed":
            print("KILLED prog_%d.ptl: the interpreter was killed (memory limit, divergence 4)" % r["i"])
        if r["status"] == "slow":
            print("SLOW prog_%d.ptl: the interpreter did not finish in time (not compared)" % r["i"])
        if r["status"] in ("mismatch", "panic"):
            gc_note = " (POTATO_GC_STRESS=%d)" % r["gc"] if r.get("gc") else ""
            print("%s prog_%d.ptl [%s]%s" % ("MISMATCH" if r["status"] == "mismatch" else "PANIC", r["i"], r["kind"], gc_note))
            print(describe(r["res"]))

    distinct = set()
    for r in results:
        if r["status"] not in ("mismatch", "panic"):
            continue
        if args.no_minimize:
            print("---- prog_%d.ptl (not minimized) ----" % r["i"])
            print(r["text"], end="")
            continue
        print("minimizing prog_%d.ptl [%s] ..." % (r["i"], r["kind"]))
        work = os.path.join(out, "work", "min_%d" % r["i"])
        best, best_text = minimize(r["tree"], r["stdin"], r["kind"], work, snap, args.budget, lambda s: None, r["env"])
        shutil.rmtree(work, ignore_errors=True)
        base = os.path.join(out, "min_%d" % r["i"])
        with open(base + ".ptl", "w") as f:
            f.write(best_text)
        if r["stdin"]:
            with open(base + ".in", "wb") as f:
                f.write(r["stdin"].encode("utf-8", "surrogateescape"))
        if (r["kind"], best_text) in distinct:
            continue
        distinct.add((r["kind"], best_text))
        final = check(best_text, r["stdin"], os.path.join(out, "work", "final_%d" % r["i"]), snap, r["env"])
        shutil.rmtree(os.path.join(out, "work", "final_%d" % r["i"]), ignore_errors=True)
        print("=== MINIMAL %s (from prog_%d, %d lines) ===" % (r["kind"], r["i"], best_text.count("\n")))
        print(best_text, end="")
        if r["stdin"]:
            print("--- stdin: %r" % r["stdin"])
        print(describe(final))
        print()

    print("summary: seed=%d count=%d ok=%d mismatch=%d (distinct minimal=%d) panic=%d discarded=%d"
          % (args.seed, args.count, counts["ok"], counts["mismatch"], len(distinct), counts["panic"], counts["discarded"]))
    print("exit codes of the interpreter runs: 0=%d 1 (runtime error or exit 1)=%d other=%d"
          % (exits["0"], exits["1"], exits["other"]))
    if not args.keep:
        shutil.rmtree(os.path.join(out, "work"), ignore_errors=True)
        shutil.rmtree(snap, ignore_errors=True)
    return 1 if counts["mismatch"] or counts["panic"] else 0


if __name__ == "__main__":
    sys.exit(main())
