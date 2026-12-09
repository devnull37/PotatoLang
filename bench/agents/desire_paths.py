#!/usr/bin/env python3
"""Phase A desire-path analysis (DESIGN-YUKON E4, LN §6.1).

Reads runner JSONL files of the A0 arm (first drafts written from the 5-line description),
finds every foreign or non-canonical form in each draft, and ranks them into the
desire-path table: form, drafts (count), share of drafts, occurrences, origin, models,
and the rule-1 decision (LN §4: accept when one meaning and >= 3% of drafts, else error
with a fix).

The current `potato` binary still has the phase-1 grammar and stops at the first error, so
the forms are found by a lexical scanner here, not by the compiler. Each draft is also
turned into a "Python shadow" (accepted forms rewritten, `end` removed, `let`/`var`
dropped, Yukon extras defined) and run on the task tests with CPython. That estimates
whether the draft's logic is right once the F-stack accepts the forms.

usage:
  python3 bench/agents/desire_paths.py results/phaseA/A0_*.jsonl \
      [--json results/phaseA/desire_paths.json] [--md results/phaseA/desire_paths.md] [--no-shadow]
"""
from __future__ import annotations

import argparse
import collections
import json
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from harness import load_tasks, run_tests  # noqa: E402

THRESHOLD = 0.03   # LN §6.7 / DESIGN 7.2: accept a lenient form only if >= 3% of Phase A drafts

# --------------------------------------------------------------------------- Yukon names (DESIGN §2.5, 2.6, 2.11, 2.12, 5)

BUILTINS = set("""print input len range enumerate zip sorted reversed sum min max abs round divmod pow int
float str bool list dict set tuple repr ord chr any all map filter isinstance exit read_all read_lines
read_file write_file parse_int parse_float fail clear assert_close fails potato potato_fact spud
tensor zeros ones full arange linspace randn rand randint eye exp log sqrt tanh sigmoid relu gelu
maximum minimum where clip mean argmax argmin prod std var reshape transpose concatenate stack squeeze
expand_dims rearrange softmax log_softmax logsumexp cross_entropy mse one_hot grad value_and_grad sgd
adam adam_state clip_grad_norm batches load_npy save_npy load_csv load_json linear layer_norm dropout
embedding attention conv2d max_pool2d assert_grad_close""".split())
METHODS = set("""upper lower strip lstrip rstrip split splitlines join replace startswith endswith find
rfind index count isdigit isalpha isalnum isspace isupper islower title capitalize zfill center ljust
rjust partition append extend insert pop remove sort reverse clear copy get keys values items
setdefault update add discard union intersection difference sum mean max min argmax argmin reshape
astype transpose std var prod""".split())
MODULES = {
    "math": set("sqrt exp log log2 log10 sin cos tan atan2 floor ceil gcd isclose hypot pi inf".split()),
    "random": set("seed random randint uniform gauss choice shuffle sample".split()),
    "json": {"loads", "dumps"},
    "time": {"time", "perf_counter", "sleep"},
}
KEYWORDS = set("""fn let var if elif else for in while break continue return end test assert type and or
not is lambda None True False del import pass""".split())

# --------------------------------------------------------------------------- forms
# rule1: "one" = exactly one meaning in Yukon and it is what the writer meant (accept candidate);
#        "differs" = meaning differs, is ambiguous, or the feature does not exist (error + fix).
# design: the row of DESIGN-YUKON §2.14 (or other section) that already covers it, if any.


@dataclass
class Form:
    id: str
    label: str
    origin: str
    rule1: str
    design: str
    note: str
    hits: dict = field(default_factory=dict)   # draft key -> list of (line, snippet)


FORMS: dict[str, Form] = {}


def form(id, label, origin, rule1, design, note=""):
    FORMS[id] = Form(id, label, origin, rule1, design, note)


form("colon", "trailing `:` on block header", "Python", "one", "W510 accept", "strip")
form("def", "`def f(x)` for `fn f(x)`", "Python", "one", "W511 accept", "fn")
form("squote", "`'text'` single-quoted string", "Python", "one", "W512 accept", "same value in Python")
form("lowerlit", "`true/false/none/null/nil` lowercase literals", "JS/Rust/Lua/ptl-1", "one", "W513 accept")
form("modprefix", "`np.`/`numpy.`/`torch.`/`F.` prefix", "Python ML", "one", "W514 accept")
form("sys_exit", "`sys.exit(n)`", "Python", "one", "W514 accept", "exit(n)")
form("sys_stdin", "`sys.stdin` (read/readline/readlines/iterate)", "Python", "one", "new (W514 row)",
     "read_all()/read_lines()/input(); readline keeps the newline")
form("sys_other", "other `sys.` names (`sys.stderr`, `sys.setrecursionlimit`, `sys.maxsize`)", "Python",
     "differs", "new", "no sys module in Yukon")
form("import_builtin", "`import math/random/json/time/sys` (builtin module)", "Python", "one", "W515 accept",
     "deleted; `sys` only if sys.* aliases are accepted")
form("import_other", "`import`/`from` of a non-Yukon module (collections, re, heapq, ...)", "Python",
     "differs", "E130", "module does not exist; see API table")
form("typing", "`typing` spellings (`Optional[T]`, `List[int]`, `Dict`, `Tuple`, `Callable`)", "Python",
     "one", "W516 accept (Optional/Callable); List/Dict/Tuple new")
form("eqnone", "`x == None` / `x != None`", "Python", "one", "W517 accept")
form("global", "`global x`", "Python", "one", "W518 accept")
form("pass", "`pass`", "Python", "one", "W518 accept")
form("strformat", "`\"{}\".format(...)`", "Python", "one", "W519 accept")
form("raise", "`raise E(\"m\")`", "Python", "one", "W520 accept", "fail(m)")
form("elseif", "`else if` / `elseif` / `elsif`", "C/JS / Lua / Ruby", "one", "W521 accept")
form("cops", "`&&`, `||`, `!x`", "C/JS/Rust", "one", "W522 accept")
form("braces", "`{`/`}` blocks or `;` line ends", "C/JS/Rust", "differs", "E112 reject")
form("plusplus", "`++` / `--` / `===`", "C/JS", "differs", "E112 reject")
form("class", "`class` / `@dataclass`", "Python", "differs", "E126 reject")
form("try", "`try`/`except`/`finally`", "Python", "differs", "E126 reject")
form("with", "`with` block", "Python", "differs", "E126 reject")
form("yield", "`yield` / generators / `async`", "Python", "differs", "E126 reject")
form("mainguard", "`if __name__ == \"__main__\"`", "Python", "differs", "E126 reject")
form("loopelse", "`for/while ... else`", "Python", "differs", "E126 reject")
form("match", "`match`/`case`", "Python 3.10", "differs", "new (E126)")
form("walrus", "walrus `:=`", "Python 3.8", "differs", "new (E126)")
form("nonlocal", "`nonlocal x`", "Python", "differs", "new (E126)")
form("decorator", "other decorators (`@lru_cache`, `@cache`, ...)", "Python", "differs", "new (E126)")
form("nestedfn", "nested named `fn`/`def` inside a function", "Python", "differs", "§2.8 reject",
     "closures capture values; symbol edits need top-level names")
form("missing_end", "block without `end` (Python indentation only)", "Python", "differs", "E122 reject (machine fix)")
form("no_end", "draft with no `end` at all", "Python", "differs", "E122 reject (machine fix)")
form("extra_end", "more `end`s than blocks (e.g. `end` before `else`)", "Lua/Ruby", "differs", "E104/E122")
form("end_else", "`end` directly before `elif`/`else`", "Lua/Ruby", "differs", "new (E122/E104)",
     "closes the if; the else then has no if")
form("then_do", "`then` / `do` after a header", "Lua/Ruby", "one", "new", "accept like W510")
form("function_kw", "`function`/`func`/`fun`/`def ... end` keyword", "JS/Lua/Go/Kotlin", "one", "new")
form("rust_let", "`let mut`, `const`, `::`, `println!`", "Rust/JS", "differs", "new")
form("js_api", "`.length`, `.push(`, `console.log`, `.toUpperCase()`", "JS", "differs", "new (E105 did-you-mean)")
form("for_let", "`for let x in ...` / `for var x in ...`", "JS/Swift", "one", "new", "drop the keyword")
form("ptl1", "phase-1 ptl (`say`, `ret`, `..` ranges, `repeat`, `ask(`, `text(`)", "ptl 1.x", "differs",
     "removed (migrate)")
form("no_decl", "assignment to a never-declared name (no `let`/`var`)", "Python", "differs",
     "E109 reject (machine fix)")
form("let_mut", "`let` name later changed (reassign, `+=`, `xs.append`, `xs[i] =`)", "JS `const` / phase-1 ptl",
     "one (conflict)", "E107 reject (fix: var)",
     "one meaning under value semantics (the value is not shared), but §2.2 makes it E107: design call")
form("param_mut", "parameter changed inside its function", "Python", "differs", "E107 reject",
     "value semantics: caller does not see it")
form("redecl", "same name declared twice in one function (`let x` ... `let x`)", "Python", "differs",
     "E108 (depends on block scope)")
form("truthy", "truthiness: `if xs`, `if not s`, `while queue` on non-bool", "Python", "differs",
     "T308 reject (fix: len(xs) > 0)", "heuristic: name assigned a non-bool value")
form("is_value", "`is`/`is not` with a value other than None", "Python", "differs", "§2.3 reject")
form("bare_pure", "bare call whose result is lost (`sorted(xs)`, `s.strip()`)", "Python", "differs", "E124")
form("percent_fmt", "`\"%d\" % x` printf formatting", "Python 2/C", "differs", "new", "not in Yukon; fix to f-string")
form("print_stmt", "`print x` without parentheses", "Python 2", "differs", "new")
form("print_file", "`print(..., file=...)`", "Python", "differs", "new", "needs sys.stderr")
form("float_inf", "`float('inf')`", "Python", "one", "§2.4 accepted", "canonical")
form("unknown_builtin", "call of a builtin Yukon does not have (`next`, `iter`, `hex`, `Counter`, ...)",
     "Python", "differs", "E105 / R2 gap", "see API table")
form("unknown_method", "method Yukon does not list (`.isnumeric()`, `.rsplit()`, ...)", "Python", "differs",
     "T303 / R2 gap", "see API table")
form("unknown_modfn", "`math.`/`random.`/`json.`/`time.` name Yukon does not list", "Python", "differs",
     "E105 / R2 gap", "see API table")

# --------------------------------------------------------------------------- lexer

TOKEN_RE = re.compile(r"""
 (?P<str>(?i:[rbuf]{0,2})(?:'''[\s\S]*?'''|\"\"\"[\s\S]*?\"\"\"|'(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*"))
|(?P<comment>\#[^\n]*)
|(?P<nl>\n)
|(?P<ws>[ \t\r\f]+)
|(?P<num>\d[\d_]*(?:\.\d*)?(?:[eE][+-]?\d+)?|\.\d+(?:[eE][+-]?\d+)?)
|(?P<name>[A-Za-z_][A-Za-z0-9_]*)
|(?P<op>\*\*=|//=|>>=|<<=|===|!==|\.\.\.|->|:=|==|!=|<=|>=|&&|\|\||\+\+|--|\+=|-=|\*=|/=|%=|&=|\|=|\^=|\*\*|//|<<|>>|::|\.\.|[-+*/%@&|^~<>()\[\]{}:;,.=!?$`\\])
|(?P<other>.)
""", re.X)


@dataclass
class Tok:
    kind: str
    text: str
    line: int


@dataclass
class LLine:
    """A logical line: physical lines joined while brackets are open (Python's implicit joining)."""
    line: int
    indent: int
    toks: list
    text: str

    def first(self, n=0):
        return self.toks[n].text if len(self.toks) > n else ""


def lex(src: str) -> list[Tok]:
    toks, line = [], 1
    for m in TOKEN_RE.finditer(src):
        k, t = m.lastgroup, m.group()
        if k not in ("ws",):
            toks.append(Tok(k, t, line))
        line += t.count("\n")
    return toks


def logical_lines(src: str) -> list[LLine]:
    raw = src.splitlines()
    out, cur, depth = [], [], 0
    for t in lex(src):
        if t.kind == "comment":
            continue
        if t.kind == "nl":
            if depth == 0 and cur:
                ln = cur[0].line
                text = raw[ln - 1] if ln - 1 < len(raw) else ""
                ind = len(text) - len(text.lstrip(" \t"))
                out.append(LLine(ln, ind, cur, "\n".join(raw[ln - 1:cur[-1].line]).strip()))
                cur = []
            continue
        if t.kind == "op" and t.text in "([{":
            depth += 1
        elif t.kind == "op" and t.text in ")]}":
            depth = max(0, depth - 1)
        cur.append(t)
    if cur:
        ln = cur[0].line
        text = raw[ln - 1] if ln - 1 < len(raw) else ""
        out.append(LLine(ln, len(text) - len(text.lstrip(" \t")), cur, text.strip()))
    return out


OPENERS = {"if", "for", "while", "fn", "def", "test", "class", "try", "with", "match", "function", "func"}
CONTINUERS = {"elif", "else", "except", "finally", "case", "elseif", "elsif"}
HEADERS = OPENERS | CONTINUERS
MUTATORS = {"append", "extend", "insert", "pop", "remove", "sort", "reverse", "clear", "update", "add",
            "discard", "setdefault", "popitem"}
PURE_STMT_FUNCS = {"sorted", "reversed", "len", "abs", "min", "max", "sum", "str", "int", "float", "list"}
PURE_STMT_METHODS = {"upper", "lower", "strip", "lstrip", "rstrip", "replace", "split", "title", "capitalize",
                     "zfill", "join", "copy"}

# --------------------------------------------------------------------------- scanner


def body_range(lines: list[LLine], i: int) -> range:
    """Indices of the logical lines inside the block opened at lines[i] (by indentation)."""
    ind = lines[i].indent
    j = i + 1
    while j < len(lines) and (lines[j].indent > ind):
        j += 1
    return range(i + 1, j)


def target_names(toks: list[Tok]) -> list[str]:
    """Names on the left of a top-level `=` (simple or tuple targets)."""
    names = []
    for t in toks:
        if t.kind == "op" and t.text in ("=", ":"):
            break
        if t.kind == "name" and t.text not in ("let", "var", "mut"):
            names.append(t.text)
        elif t.kind == "op" and t.text not in (",", "(", ")"):
            return []
    return names


def scan(src: str) -> dict[str, list[tuple[int, str]]]:
    hits: dict[str, list] = collections.defaultdict(list)
    lines = logical_lines(src)
    toks_all = [t for t in lex(src) if t.kind not in ("comment", "nl")]

    def hit(fid, ll_or_line, snippet=None):
        if isinstance(ll_or_line, LLine):
            hits[fid].append((ll_or_line.line, (snippet or ll_or_line.text)[:80]))
        else:
            hits[fid].append((ll_or_line, (snippet or "")[:80]))

    # ---- token-level forms
    for i, t in enumerate(toks_all):
        nxt = toks_all[i + 1].text if i + 1 < len(toks_all) else ""
        prv = toks_all[i - 1].text if i > 0 else ""
        nxt2 = toks_all[i + 2].text if i + 2 < len(toks_all) else ""
        if t.kind == "str":
            body = re.sub(r"^(?i:[rbuf]{0,2})", "", t.text)
            if body.startswith("'"):
                hit("squote", t.line, t.text)
            if prv == "%" or nxt == "%":
                if re.search(r"%[-+ 0#]*\d*(?:\.\d+)?[sdifgexr]", body) and nxt == "%":
                    hit("percent_fmt", t.line, t.text)
            if nxt == "." and nxt2 == "format":
                hit("strformat", t.line, t.text)
        if t.kind != "name" and t.kind != "op":
            continue
        x = t.text
        if t.kind == "name" and prv != ".":
            if x in ("true", "false", "none", "null", "nil", "nothing", "undefined") and nxt != "=":
                hit("lowerlit", t.line, x)
            if x in ("np", "numpy", "torch", "F") and nxt == ".":
                hit("modprefix", t.line, x)
            if x == "sys" and nxt == ".":
                if nxt2 == "exit":
                    hit("sys_exit", t.line, "sys.exit")
                elif nxt2 == "stdin":
                    hit("sys_stdin", t.line, "sys.stdin." + (toks_all[i + 4].text if i + 4 < len(toks_all) and toks_all[i + 3].text == "." else ""))
                else:
                    hit("sys_other", t.line, "sys." + nxt2)
            if x in ("Optional", "List", "Dict", "Tuple", "Set", "Callable", "Union") and nxt == "[":
                hit("typing", t.line, x + "[")
            if x == "float" and nxt == "(" and i + 2 < len(toks_all) and toks_all[i + 2].kind == "str" \
                    and "inf" in toks_all[i + 2].text:
                hit("float_inf", t.line, "float(" + toks_all[i + 2].text + ")")
            if x == "console" and nxt == ".":
                hit("js_api", t.line, "console.")
            if x in ("say", "ret") and i + 1 < len(toks_all) and toks_all[i + 1].kind in ("name", "str", "num"):
                hit("ptl1", t.line, x)
            if x in ("ask", "text", "number") and nxt == "(":
                hit("ptl1", t.line, x + "(")
            if x == "repeat" and i + 1 < len(toks_all) and toks_all[i + 1].kind in ("num", "name") and prv in ("", "\n"):
                hit("ptl1", t.line, "repeat")
        if t.kind == "name" and prv == "." and x in ("length",):
            hit("js_api", t.line, "." + x)
        if t.kind == "name" and prv == "." and nxt == "(" and x in ("push", "toUpperCase", "toLowerCase", "charAt",
                                                                        "substring", "indexOf", "to_string", "unwrap",
                                                                        "len", "trim"):
            hit("js_api", t.line, "." + x + "(")
        if t.kind == "op":
            if x in ("&&", "||"):
                hit("cops", t.line, x)
            elif x == "!" and nxt != "=" and prv not in (")",) and toks_all[i - 1].kind != "name":
                hit("cops", t.line, "!")
            elif x == "!" and toks_all[i - 1].kind == "name" and nxt == "(":
                hit("rust_let", t.line, toks_all[i - 1].text + "!")
            elif x in ("===", "!==", "++"):
                hit("plusplus", t.line, x)
            elif x == "--" and nxt in (")", ";", "") :
                hit("plusplus", t.line, x)
            elif x == ":=":
                hit("walrus", t.line, x)
            elif x == "::" and toks_all[i - 1].kind == "name" and i + 1 < len(toks_all) \
                    and toks_all[i + 1].kind == "name" and toks_all[i - 1].text[:1].isupper():
                hit("rust_let", t.line, "::")
            elif x == ".." and prv not in (".",):
                hit("ptl1", t.line, "..")

    # ---- line-level forms
    declared: dict[str, list[tuple[int, str]]] = collections.defaultdict(list)  # name -> [(line, kind)]
    params: set[str] = set()
    loopvars: set[str] = set()
    for ll in lines:
        f0 = ll.first()
        if f0 in ("let", "var"):
            names = target_names(ll.toks[1:])
            for n in names:
                declared[n].append((ll.line, f0))
        if f0 in ("for",):
            for t in ll.toks[1:]:
                if t.text == "in":
                    break
                if t.kind == "name":
                    loopvars.add(t.text)
        if f0 in ("fn", "def", "function", "func"):
            depth = 0
            for t in ll.toks[2:]:
                if t.text == "(":
                    depth += 1
                elif t.text == ")":
                    depth -= 1
                    if depth == 0:
                        break
                elif depth == 1 and t.kind == "name":
                    params.add(t.text)
        if f0 == "global":
            for t in ll.toks[1:]:
                if t.kind == "name":
                    declared[t.text].append((ll.line, "global"))
    # comprehension/lambda variables are bound locally: never count them as undeclared
    for t_i, t in enumerate(toks_all):
        if t.text == "for" and t_i > 0:
            pass

    n_open = n_end = 0
    fn_stack_ind = []
    for idx, ll in enumerate(lines):
        f0, f1 = ll.first(), ll.first(1)
        last = ll.toks[-1].text if ll.toks else ""
        is_header = f0 in HEADERS or (f0 == "async" and f1 in ("def", "for", "with"))
        if f0 == "end" and len(ll.toks) == 1:
            n_end += 1
            # end directly before elif/else at the same indent
            if idx + 1 < len(lines) and lines[idx + 1].first() in ("elif", "else", "elseif") \
                    and lines[idx + 1].indent == ll.indent:
                hit("end_else", lines[idx + 1])
        if f0 in OPENERS or (f0 == "async"):
            n_open += 1
        if is_header and last == ":":
            hit("colon", ll, ll.text.split("\n")[0])
        if is_header and last == "{":
            hit("braces", ll)
        if last == ";" or (any(t.text == ";" for t in ll.toks) and f0 not in ("for",)):
            hit("braces", ll, ";")
        if f0 == "}":
            hit("braces", ll)
        if is_header and last in ("then", "do"):
            hit("then_do", ll)
        if f0 == "while" and last == "do":
            hit("then_do", ll)
        if f0 == "def":
            hit("def", ll)
        if f0 == "for" and f1 in ("let", "var", "const"):
            hit("for_let", ll)
        if f0 in ("function", "func", "fun") and f1 and ll.toks[1].kind == "name":
            hit("function_kw", ll)
        if f0 == "else" and f1 == "if":
            hit("elseif", ll)
        if f0 in ("elseif", "elsif"):
            hit("elseif", ll)
        if f0 == "global":
            hit("global", ll)
        if f0 == "nonlocal":
            hit("nonlocal", ll)
        if f0 == "pass":
            hit("pass", ll)
        if f0 == "raise":
            hit("raise", ll)
        if f0 == "class" or (f0 == "@" and f1 == "dataclass"):
            hit("class", ll)
        elif f0 == "@":
            hit("decorator", ll)
        if f0 in ("try", "except", "finally") and (f0 != "try" or last in (":", "try")):
            if f0 == "try":
                hit("try", ll)
        if f0 == "with":
            hit("with", ll)
        if f0 in ("yield", "async", "await") or any(t.text == "yield" for t in ll.toks):
            hit("yield", ll)
        if f0 == "match" and last == ":":
            hit("match", ll)
        if f0 == "if" and "__name__" in ll.text:
            hit("mainguard", ll)
        if f0 == "print" and f1 and f1 != "(":
            hit("print_stmt", ll)
        if f0 == "print" and any(t.text == "file" for t in ll.toks) and "file=" in ll.text.replace(" ", ""):
            hit("print_file", ll)
        if f0 == "let" and f1 == "mut" or f0 == "const":
            hit("rust_let", ll)
        if f0 == "import" or (f0 == "from" and any(t.text == "import" for t in ll.toks)):
            mods = [t.text for t in ll.toks[1:] if t.kind == "name" and t.text not in ("import", "as")]
            base = mods[0] if mods else ""
            if base in ("math", "random", "json", "time", "sys", "numpy", "torch"):
                hit("import_builtin", ll)
            else:
                hit("import_other", ll, ll.text)
        # loop else: an else at the indent of a for/while header
        if f0 == "else":
            for back in range(idx - 1, -1, -1):
                b = lines[back]
                if b.indent < ll.indent:
                    break
                if b.indent == ll.indent and b.first() in ("for", "while", "if", "elif", "try", "except"):
                    if b.first() in ("for", "while"):
                        hit("loopelse", ll)
                    break
        # nested fn
        if f0 in ("fn", "def") and ll.indent > 0:
            hit("nestedfn", ll)
        # == None
        for j, t in enumerate(ll.toks[:-1]):
            if t.text in ("==", "!=") and ll.toks[j + 1].text in ("None", "none", "null", "nil"):
                hit("eqnone", ll, t.text + " None")
            if t.text == "is":
                k = j + 1
                if k < len(ll.toks) and ll.toks[k].text == "not":
                    k += 1
                if k < len(ll.toks) and ll.toks[k].text not in ("None",):
                    hit("is_value", ll)
        # bare pure call
        if len(ll.toks) >= 3 and ll.toks[-1].text == ")":
            if f0 in PURE_STMT_FUNCS and f1 == "(":
                hit("bare_pure", ll)
            elif ll.toks[0].kind == "name" and f1 == "." and len(ll.toks) > 3 and ll.toks[2].text in PURE_STMT_METHODS \
                    and ll.toks[3].text == "(" and _closes_at_end(ll.toks, 3):
                hit("bare_pure", ll)
        # undeclared assignment / let mutation
        tg = _assign_targets(ll)
        if tg:
            kind, names = tg
            for n in names:
                decl_kinds = {k for (_, k) in declared.get(n, [])}
                if kind == "bind" and f0 not in ("let", "var"):
                    if not decl_kinds and n not in params and n not in loopvars and n != "_":
                        hit("no_decl", ll, n)
                if f0 not in ("let", "var") and "let" in decl_kinds and "var" not in decl_kinds \
                        and "global" not in decl_kinds:
                    hit("let_mut", ll, n)
        for j, t in enumerate(ll.toks[:-3]):
            if t.kind == "name" and ll.toks[j + 1].text == "." and ll.toks[j + 2].text in MUTATORS \
                    and ll.toks[j + 3].text == "(" and (j == 0 or ll.toks[j - 1].text != "."):
                dk = {k for (_, k) in declared.get(t.text, [])}
                if "let" in dk and "var" not in dk:
                    hit("let_mut", ll, f"{t.text}.{ll.toks[j + 2].text}(")
        # truthiness
        if f0 in ("if", "elif", "while", "assert"):
            cond = [t for t in ll.toks[1:]]
            if cond and cond[-1].text in (":", "then", "do"):
                cond = cond[:-1]
            if _truthy(cond, lines, declared):
                hit("truthy", ll)

    if n_open and n_end == 0:
        hit("no_end", 1, f"{n_open} blocks, 0 end")
    if n_end < n_open:
        hit("missing_end", 1, f"{n_open} blocks, {n_end} end")
    elif n_end > n_open:
        hit("extra_end", 1, f"{n_open} blocks, {n_end} end")

    # function-scoped checks: parameter mutation, redeclaration
    for idx, ll in enumerate(lines):
        if ll.first() not in ("fn", "def"):
            continue
        ps = []
        depth = 0
        for t in ll.toks[2:]:
            if t.text == "(":
                depth += 1
            elif t.text == ")":
                depth -= 1
                if depth == 0:
                    break
            elif depth == 1 and t.kind == "name":
                if ps and ps[-1] == "__colon__":
                    ps.pop()
                    continue
                ps.append(t.text)
            elif depth == 1 and t.text == ":":
                ps.append("__colon__")
        ps = [p for p in ps if p not in ("__colon__", "var", "let") and p not in BUILTINS | {"int", "float", "str"}]
        seen = collections.Counter()
        body = [lines[k] for k in body_range(lines, idx)]
        var_redecl = {n for b in body if b.first() == "var" for n in target_names(b.toks[1:])}
        for b in body:
            if b.first() in ("let", "var") and b.indent == body[0].indent if body else False:
                for n in target_names(b.toks[1:]):
                    seen[n] += 1
            tg = _assign_targets(b)
            muts = set()
            if tg:
                muts |= set(tg[1]) if b.first() not in ("let", "var") else set()
            for j, t in enumerate(b.toks[:-3]):
                if t.kind == "name" and b.toks[j + 1].text == "." and b.toks[j + 2].text in MUTATORS \
                        and b.toks[j + 3].text == "(" and (j == 0 or b.toks[j - 1].text != "."):
                    muts.add(t.text)
            for p in ps:
                if p in muts and p not in var_redecl:
                    hit("param_mut", b, p)
        for n, c in seen.items():
            if c > 1:
                hit("redecl", ll, n)
    return dict(hits)


def _closes_at_end(toks, open_idx) -> bool:
    depth = 0
    for k in range(open_idx, len(toks)):
        if toks[k].text in "([{":
            depth += 1
        elif toks[k].text in ")]}":
            depth -= 1
            if depth == 0:
                return k == len(toks) - 1
    return False


AUG = {"+=", "-=", "*=", "/=", "//=", "%=", "**=", "&=", "|=", "^=", "<<=", ">>="}


def _assign_targets(ll: LLine):
    """('bind', names) for `a = ...` / `a, b = ...` / `let a = ...`; ('mut', [name]) for `a += 1`,
    `a[i] = ...`, `a.f = ...`."""
    toks = ll.toks
    start = 1 if ll.first() in ("let", "var") else 0
    if ll.first() in ("let",) and ll.first(1) == "mut":
        start = 2
    if ll.first() in HEADERS or ll.first() in ("return", "print", "assert", "import", "from"):
        return None
    depth = 0
    for j in range(start, len(toks)):
        t = toks[j]
        if t.text in "([{":
            depth += 1
        elif t.text in ")]}":
            depth -= 1
        elif depth == 0 and t.text == "=":
            lhs = toks[start:j]
            if not lhs:
                return None
            if all(x.kind == "name" or x.text in (",", "(", ")") for x in lhs):
                return ("bind", [x.text for x in lhs if x.kind == "name"])
            if lhs[0].kind == "name" and lhs[1].text in ("[", "."):
                return ("mut", [lhs[0].text])
            if lhs[0].kind == "name" and lhs[1].text == ":":   # annotated binding
                return ("bind", [lhs[0].text])
            return None
        elif depth == 0 and t.text in AUG:
            if toks[start].kind == "name":
                return ("mut", [toks[start].text])
            return None
    return None


NONBOOL_START = re.compile(r"""^(\[|\{|"|'|f"|f'|\d|input\(|int\(|len\(|str\(|list\(|dict\(|set\(|\w+\.(split|strip|get|pop|lower|upper|replace|rstrip|lstrip|keys|values|items)\(|read_all\(|read_lines\(|sorted\(|range\()""")


BOOLISH = re.compile(r"\b(True|False|true|false|not|and|or|in|is|bool)\b|==|!=|<|>|\.(startswith|endswith|is\w+)\(|\b(any|all|isinstance)\(")


def _truthy(cond: list[Tok], lines: list[LLine], declared) -> bool:
    toks = list(cond)
    if toks and toks[0].text == "not":
        toks = toks[1:]
    if not toks:
        return False
    if any(t.text in ("==", "!=", "<", ">", "<=", ">=", "in", "is", "and", "or", "not", "if", "else", "lambda")
           for t in toks):
        return False
    first = toks[0]
    if first.kind != "name" or first.text in ("True", "False", "None", "isinstance", "any", "all", "callable"):
        return False
    # direct non-bool calls: len(x), s.strip(), xs.get(k)
    text = "".join(t.text if t.kind != "name" else " " + t.text for t in toks).strip().replace(" ", "")
    if re.match(r"^(len|input|str|list|int|read_all)\(", text) or re.match(r"^\w+\.(strip|split|get|pop|lower|keys)\(", text):
        return True
    if len(toks) == 1 or (len(toks) >= 2 and toks[1].text == "["):
        name = first.text
        # value assigned to this name anywhere: non-bool literal / call
        for ll in lines:
            tg = _assign_targets(ll)
            if tg and tg[0] == "bind" and tg[1] == [name]:
                rhs = ll.text.split("=", 1)[1].strip() if "=" in ll.text else ""
                if NONBOOL_START.match(rhs) or (not BOOLISH.search(rhs) and not re.fullmatch(r"\w+", rhs)):
                    return True
    return False


IDIOMS = {
    "stdin: input()": r"\binput\(",
    "stdin: read_all()": r"\bread_all\(",
    "stdin: read_lines()": r"\bread_lines\(",
    "stdin: sys.stdin": r"\bsys\.stdin\b",
    "stdin: open(0)": r"\bopen\(\s*0",
    "canonical: fn": r"(?m)^\s*fn\s+\w+\s*\(",
    "canonical: end": r"(?m)^\s*end\s*$",
    "canonical: let": r"(?m)^\s*let\s",
    "canonical: var": r"(?m)^\s*var\s",
    "canonical: type record": r"(?m)^\s*type\s+\w+\s*\(",
    "canonical: f-string": r"\bf[\"']",
    "canonical: test block": r"(?m)^\s*test\s+[\"']",
    "canonical: fail()": r"\bfail\(",
    "canonical: lambda": r"\blambda\b",
    "canonical: comprehension": r"\[[^\]\n]*\bfor\b[^\]\n]*\bin\b",
    "style: top-level fn main() called": r"(?ms)^\s*fn\s+main\s*\(.*^main\(\)",
}


def idioms(src: str) -> list[str]:
    return [k for k, rx in IDIOMS.items() if re.search(rx, src)]


def api_gaps(src: str) -> dict[str, list[str]]:
    """Unknown builtins, methods, module functions, given Yukon's lists. Excludes names the draft defines."""
    toks = [t for t in lex(src) if t.kind not in ("comment", "nl")]
    defined = set()
    for i, t in enumerate(toks):
        if t.text in ("fn", "def", "type", "let", "var", "class", "for", "lambda", "global") and i + 1 < len(toks):
            for u in toks[i + 1:i + 8]:
                if u.kind == "name":
                    defined.add(u.text)
                if u.text in ("=", "(", ":", "in"):
                    break
        if t.text == "import":
            for u in toks[i + 1:i + 8]:
                if u.kind == "name":
                    defined.add(u.text)
    # params
    for ll in logical_lines(src):
        if ll.first() in ("fn", "def"):
            for u in ll.toks:
                if u.kind == "name":
                    defined.add(u.text)
    out = {"unknown_builtin": [], "unknown_method": [], "unknown_modfn": []}
    for i, t in enumerate(toks):
        if t.kind != "name":
            continue
        prv = toks[i - 1].text if i else ""
        nxt = toks[i + 1].text if i + 1 < len(toks) else ""
        if prv == "." and i >= 2 and toks[i - 2].text in MODULES and (i < 3 or toks[i - 3].text != "."):
            if t.text not in MODULES[toks[i - 2].text]:
                out["unknown_modfn"].append(f"{toks[i - 2].text}.{t.text}")
            continue
        if prv == "." and nxt == "(":
            base = toks[i - 2].text if i >= 2 else ""
            root = i - 2
            while root >= 2 and toks[root - 1].text == "." and toks[root - 2].kind == "name":
                root -= 2
            if root >= 0 and toks[root].text in ("sys", "np", "numpy", "torch", "F", "console"):
                continue
            if base in ("sys", "np", "numpy", "torch", "F", "console") or base in defined and base[:1].isupper():
                continue
            if t.text not in METHODS and t.text not in ("format",):
                out["unknown_method"].append("." + t.text)
            continue
        if prv == "raise" or re.fullmatch(r"[A-Z]\w*(Error|Exception)", t.text):
            continue
        if nxt == "(" and prv not in (".", "fn", "def", "type", "class") and t.text not in BUILTINS \
                and t.text not in KEYWORDS and t.text not in defined and t.text not in MODULES \
                and t.text not in ("say", "ask", "text", "number", "print", "function", "func", "elif", "if",
                                   "while", "for", "return", "assert", "in", "not", "and", "or", "sys"):
            out["unknown_builtin"].append(t.text)
    return out


# --------------------------------------------------------------------------- Python shadow

SHADOW_PRELUDE = '''import sys, math, random, json, time
from dataclasses import dataclass as __dc
random.seed(0)
def read_all(): return sys.stdin.read()
def read_lines(): return sys.stdin.read().splitlines()
def fail(msg="failed"):
    print(msg, file=sys.stderr); sys.exit(1)
def parse_int(s):
    try: return int(s)
    except Exception: return None
def parse_float(s):
    try: return float(s)
    except Exception: return None
true, false, none, nothing = True, False, None, None
'''


def shadow(src: str) -> str:
    """Rewrite a Yukon-ish draft into Python: accepted forms normalized, rejected ones left alone."""
    out = []
    raw = src.splitlines()
    lls = logical_lines(src)
    starts = {ll.line: ll for ll in lls}
    i = 0
    test_n = 0
    skip_until_indent = None
    while i < len(raw):
        line = raw[i]
        ll = starts.get(i + 1)
        if ll is None:
            out.append(line)
            i += 1
            continue
        nphys = ll.toks[-1].line - ll.line + 1
        block = raw[i:i + nphys]
        ind = " " * ll.indent
        f0 = ll.first()
        if skip_until_indent is not None:
            if ll.indent > skip_until_indent or (f0 == "end" and ll.indent == skip_until_indent):
                i += nphys
                continue
            skip_until_indent = None
        if f0 == "end" and len(ll.toks) == 1:
            i += nphys
            continue
        text = "\n".join(block)
        stripped = text.strip()
        if f0 in ("let", "var"):
            stripped = re.sub(r"^(let|var)\s+(mut\s+)?", "", stripped)
        if f0 == "for":
            stripped = re.sub(r"^for\s+(let|var|const)\s+", "for ", stripped)
        if f0 == "fn":
            stripped = "def" + stripped[2:]
        if f0 == "test":
            test_n += 1
            stripped = f"def __test_{test_n}():"
        if f0 == "type" and ll.first(2) == "(":
            m = re.match(r"type\s+(\w+)\s*\((.*)\)\s*:?\s*$", stripped, re.S)
            if m:
                out.append(f"{ind}@__dc")
                out.append(f"{ind}class {m.group(1)}:")
                fields = _split_top(m.group(2))
                for fld in fields or ["pass"]:
                    fld = fld.strip()
                    if fld and ":" not in fld.split("=")[0] and fld != "pass":
                        fld = fld.split("=")[0].strip() + ": object" + ("=" + fld.split("=", 1)[1] if "=" in fld else "")
                    out.append(f"{ind}    {fld}")
                i += nphys
                continue
        stripped = re.sub(r"^else\s+if\b", "elif", stripped)
        stripped = re.sub(r"^(elseif|elsif)\b", "elif", stripped)
        stripped = stripped.replace("&&", " and ").replace("||", " or ")
        stripped = re.sub(r"\braise\s+\w+\((.*)\)\s*$", r"fail(\1)", stripped)
        head = stripped.split()[0] if stripped.split() else ""
        is_header = head.rstrip(":") in ("if", "elif", "else", "for", "while", "def", "class", "try", "except",
                                         "finally", "with") or stripped.startswith("def __test_")
        if is_header:
            stripped = re.sub(r"\s+(then|do)\s*$", "", stripped)
            if not stripped.rstrip().endswith(":"):
                stripped = stripped.rstrip() + ":"
        lines_out = stripped.split("\n")
        out.append(ind + lines_out[0])
        out.extend(lines_out[1:])
        i += nphys
    body = "\n".join(out) + "\n"
    # empty blocks after removing `end` (e.g. `else` + `end` only): add pass
    fixed = []
    bl = body.split("\n")
    for k, ln in enumerate(bl):
        fixed.append(ln)
        if ln.rstrip().endswith(":") and not ln.lstrip().startswith("#"):
            ind = len(ln) - len(ln.lstrip())
            nxt = next((x for x in bl[k + 1:] if x.strip() and not x.strip().startswith("#")), "")
            if (len(nxt) - len(nxt.lstrip())) <= ind:
                fixed.append(" " * (ind + 4) + "pass")
    return SHADOW_PRELUDE + "\n".join(fixed)


def _split_top(s: str) -> list[str]:
    parts, depth, cur = [], 0, ""
    for ch in s:
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        if ch == "," and depth == 0:
            parts.append(cur)
            cur = ""
        else:
            cur += ch
    if cur.strip():
        parts.append(cur)
    return parts


def run_shadow(code: str, task, tmp: Path) -> dict:
    py = shadow(code)
    src = tmp / "shadow.py"
    src.write_text(py, encoding="utf-8")
    p = subprocess.run([sys.executable, "-I", "-m", "py_compile", str(src)], capture_output=True)
    if p.returncode != 0:
        err = p.stderr.decode("utf-8", "replace").strip().splitlines()
        return {"parse": False, "pass": False, "tests_passed": 0, "tests_total": len(task.tests),
                "error": err[-1][:200] if err else "?"}
    res = run_tests("python", py, task, tmp / "run")
    ok = sum(r.ok for r in res)
    first_err = next((r.stderr.strip().splitlines()[-1][:200] for r in res if not r.ok and r.stderr.strip()), None)
    return {"parse": True, "pass": ok == len(res), "tests_passed": ok, "tests_total": len(res), "error": first_err}


# --------------------------------------------------------------------------- tool-use detection

def used_tools(row: dict) -> int | None:
    wd = row.get("workdir")
    if not wd:
        return None
    f = Path(wd) / "model_r0" / "stdout_r0.txt"
    if not f.exists():
        return None
    s = f.read_text(encoding="utf-8", errors="replace")
    n = 0
    for line in s.splitlines():
        if not line.startswith("{"):
            continue
        try:
            o = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(o.get("tool_calls"), int):
            n += o["tool_calls"]
        item = o.get("item") if isinstance(o.get("item"), dict) else None
        if o.get("type") == "item.completed" and item and item.get("type") not in ("agent_message", "reasoning"):
            n += 1
    return n


# --------------------------------------------------------------------------- main

def decision(f: Form, share: float) -> str:
    accepted_by_design = "accept" in f.design
    if share >= THRESHOLD:
        if f.rule1 == "one (conflict)":
            return "CONFLICT: rule 1 says accept, §2.2 says E107"
        if f.rule1 == "one":
            return "ACCEPT (W + machine fix)"
        return "REJECT (error + fix)"
    if accepted_by_design:
        return "keep accepted (design) / rare"
    return "rare: error + fix"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("files", nargs="+")
    ap.add_argument("--json", default=None)
    ap.add_argument("--md", default=None)
    ap.add_argument("--no-shadow", action="store_true")
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--export", default=None, metavar="DIR",
                    help="write every non-empty draft as DIR/<model>/<task>_s<n>.ptl plus DIR/index.jsonl "
                         "(corpus for F5/A1/A3 acceptance tests)")
    args = ap.parse_args()

    rows = []
    for fn in args.files:
        for line in open(fn, encoding="utf-8"):
            r = json.loads(line)
            if r.get("attempt") == 1 and r.get("arm") == "A0":
                rows.append(r)
    rows.sort(key=lambda r: (r["model"], r["task"], r["sample"]))
    tasks = {t.id: t for t in load_tasks("all")}
    models = sorted({r["model"] for r in rows})
    drafts = []
    for r in rows:
        key = f"{r['model']}|{r['task']}|{r['sample']}"
        code = r.get("code") or ""
        empty = not code.strip() or bool(r.get("model_error"))
        d = {"key": key, "model": r["model"], "task": r["task"], "sample": r["sample"], "empty": empty,
             "tokens_in": r.get("tokens_in"), "tokens_out": r.get("tokens_out"), "lines": len(code.splitlines()),
             "codes_phase1": r.get("codes", []), "phase1_pass": r.get("pass"), "tools": used_tools(r),
             "code_hash": r.get("code_hash")}
        if not empty:
            hits = scan(code)
            gaps = api_gaps(code)
            for k, v in gaps.items():
                if v:
                    hits[k] = [(0, x) for x in v]
            d["forms"] = {k: len(v) for k, v in hits.items()}
            d["hits"] = {k: v[:5] for k, v in hits.items()}
            d["api"] = gaps
            d["idioms"] = idioms(code)
        drafts.append(d)
    valid = [d for d in drafts if not d["empty"]]
    N = len(valid)

    # shadow runs
    if not args.no_shadow:
        from concurrent.futures import ThreadPoolExecutor
        code_by_key = {f"{r['model']}|{r['task']}|{r['sample']}": r.get("code") or "" for r in rows}

        def job(d):
            with tempfile.TemporaryDirectory(prefix="shadow_") as td:
                return d["key"], run_shadow(code_by_key[d["key"]], tasks[d["task"]], Path(td))
        with ThreadPoolExecutor(max_workers=args.jobs) as pool:
            for key, res in pool.map(job, valid):
                next(d for d in valid if d["key"] == key)["shadow"] = res

    # table
    table = []
    for fid, f in FORMS.items():
        per_model = collections.Counter()
        occ = 0
        examples = []
        for d in valid:
            c = d["forms"].get(fid, 0)
            if c:
                per_model[d["model"]] += 1
                occ += c
                if len(examples) < 3:
                    examples.extend(s for _, s in d["hits"][fid][:1])
        cnt = sum(per_model.values())
        share = cnt / N if N else 0.0
        table.append({"form": fid, "label": f.label, "drafts": cnt, "share": round(share, 4), "occurrences": occ,
                      "models": len(per_model), "per_model": dict(per_model), "origin": f.origin,
                      "rule1": f.rule1, "design": f.design, "note": f.note,
                      "decision": decision(f, share) if cnt else "not seen", "examples": examples})
    table.sort(key=lambda x: (-x["drafts"], -x["occurrences"], x["form"]))

    api = collections.defaultdict(collections.Counter)
    for d in valid:
        for k, v in d.get("api", {}).items():
            for name in set(v):
                api[k][name] += 1

    idiom_counts = {k: collections.Counter(d["model"] for d in valid if k in d.get("idioms", [])) for k in IDIOMS}

    per_model = {}
    for m in models:
        ds = [d for d in drafts if d["model"] == m]
        vs = [d for d in ds if not d["empty"]]
        sh = [d.get("shadow") for d in vs if d.get("shadow")]
        blocking = {"missing_end", "no_decl", "let_mut", "param_mut", "class", "try", "with", "yield",
                    "mainguard", "loopelse", "match", "walrus", "nonlocal", "decorator", "nestedfn", "braces",
                    "plusplus", "import_other", "unknown_builtin", "unknown_method", "unknown_modfn", "truthy",
                    "sys_other", "percent_fmt", "print_stmt", "print_file", "end_else", "extra_end", "rust_let",
                    "js_api", "ptl1", "is_value", "bare_pure"}
        strict = [d for d in vs if d.get("shadow", {}).get("pass") and not (set(d["forms"]) & blocking)]
        per_model[m] = {
            "drafts": len(ds), "empty": len(ds) - len(vs),
            "phase1_check_ok": sum(1 for d in vs if not d["codes_phase1"] or d["phase1_pass"]),
            "phase1_pass": sum(1 for d in vs if d["phase1_pass"]),
            "used_tools": sum(1 for d in vs if d["tools"]),
            "mean_lines": round(sum(d["lines"] for d in vs) / len(vs), 1) if vs else 0,
            "tokens_out_mean": round(sum(d["tokens_out"] or 0 for d in vs) / len(vs)) if vs else 0,
            "shadow_parse": sum(1 for s in sh if s["parse"]),
            "shadow_pass": sum(1 for s in sh if s["pass"]),
            "strict_pass_est": len(strict),
            "clean_drafts": sum(1 for d in vs if not (set(d["forms"]) - {"float_inf"})),
            "phase1_codes": dict(collections.Counter(c for d in vs for c in d["codes_phase1"])),
        }

    result = {"schema": "ptl.desire-paths/1", "drafts": len(drafts), "valid_drafts": N, "models": models,
              "threshold": THRESHOLD, "table": table,
              "api": {k: v.most_common() for k, v in api.items()}, "per_model": per_model,
              "idioms": {k: dict(v) for k, v in idiom_counts.items()},
              "drafts_detail": [{k: v for k, v in d.items() if k != "hits"} for d in drafts]}
    if args.json:
        Path(args.json).write_text(json.dumps(result, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    if args.export:
        ex = Path(args.export)
        ex.mkdir(parents=True, exist_ok=True)
        code_by_key = {f"{r['model']}|{r['task']}|{r['sample']}": r.get("code") or "" for r in rows}
        accepted = {f.id for f in FORMS.values() if "accept" in f.design or
                    any(t["form"] == f.id and t["decision"].startswith("ACCEPT") for t in table)}
        with open(ex / "index.jsonl", "w", encoding="utf-8") as fh:
            for d in valid:
                rel = Path(re.sub(r"[^A-Za-z0-9_.-]+", "-", d["model"])) / f"{d['task']}_s{d['sample']}.ptl"
                (ex / rel).parent.mkdir(parents=True, exist_ok=True)
                (ex / rel).write_text(code_by_key[d["key"]], encoding="utf-8")
                forms = d["forms"]
                fh.write(json.dumps({
                    "file": str(rel), "model": d["model"], "task": d["task"], "sample": d["sample"],
                    "code_hash": d["code_hash"], "forms": forms,
                    "only_accepted_forms": bool(forms) and set(forms) <= accepted,
                    "shadow_pass": d.get("shadow", {}).get("pass")}, ensure_ascii=False) + "\n")
    md = render_md(result)
    if args.md:
        Path(args.md).write_text(md, encoding="utf-8")
    else:
        print(md)
    return 0


def render_md(res: dict) -> str:
    N = res["valid_drafts"]
    models = res["models"]
    short = {m: m.split("-")[0] for m in models}
    out = [f"Drafts: {res['drafts']} ({N} non-empty) from {len(models)} models. Threshold: "
           f"{res['threshold']:.0%} of drafts = {res['threshold'] * N:.1f} drafts.", ""]
    out.append("| # | Form | Drafts | Share | Occ. | Models | " + " | ".join(short[m] for m in models)
               + " | Origin | Rule 1 | Design today | Decision |")
    out.append("|---|---|---|---|---|---|" + "---|" * len(models) + "---|---|---|---|")
    k = 0
    for row in res["table"]:
        if not row["drafts"]:
            continue
        k += 1
        out.append(f"| {k} | {row['label']} | {row['drafts']} | {row['share']:.1%} | {row['occurrences']} | "
                   f"{row['models']} | " + " | ".join(str(row["per_model"].get(m, 0)) for m in models) +
                   f" | {row['origin']} | {row['rule1']} | {row['design']} | {row['decision']} |")
    unseen = [r["label"] for r in res["table"] if not r["drafts"]]
    if unseen:
        out += ["", "Not seen in any draft: " + "; ".join(unseen) + "."]
    out += ["", "### API names Yukon does not have (drafts using each)", ""]
    for kind, items in res["api"].items():
        if items:
            out.append(f"- **{kind}**: " + ", ".join(f"`{n}` {c}" for n, c in items[:30]))
    out += ["", "### Idioms (drafts using each)", "",
            "| Idiom | All | " + " | ".join(short[m] for m in models) + " |",
            "|---|---|" + "---|" * len(models)]
    for k, per in res["idioms"].items():
        out.append(f"| {k} | {sum(per.values())} | " + " | ".join(str(per.get(m, 0)) for m in models) + " |")
    out += ["", "### Per model", "",
            "| Model | Drafts | Empty | Used tools | Mean lines | Mean out tok | Phase-1 check pass | "
            "Shadow parses | Shadow passes tests | Strict est. pass | Drafts with no foreign form |",
            "|---|---|---|---|---|---|---|---|---|---|---|"]
    for m in models:
        p = res["per_model"][m]
        v = p["drafts"] - p["empty"]
        out.append(f"| {m} | {p['drafts']} | {p['empty']} | {p['used_tools']} | {p['mean_lines']} | "
                   f"{p['tokens_out_mean']} | {p['phase1_pass']}/{v} | {p['shadow_parse']}/{v} | "
                   f"{p['shadow_pass']}/{v} | {p['strict_pass_est']}/{v} | {p['clean_drafts']}/{v} |")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    sys.exit(main())
