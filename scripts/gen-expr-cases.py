#!/usr/bin/env python3
"""Generate the CPython cross-check for the Yukon expression parser (work package F3).

Writes potato_lang/tests/yukon_expr/cpython.txt: one case per line, `SOURCE<TAB>DUMP`, where
DUMP is CPython's own `ast` for SOURCE, printed in the S-expression form of
`potatolang::yukon::ast::Expr::dump`. The Rust test parses SOURCE and compares.

Expressions are random trees from the subset that Python and Yukon share, printed with random
(often missing) parentheses and spacing, so precedence and associativity decide the tree.
Strings that CPython rejects are dropped. Deterministic (fixed seed).

    python3 scripts/gen-expr-cases.py [--count 10000] [--seed 1] [--out PATH]
"""
import argparse
import ast
import os
import random
import sys
import warnings

NAMES = ["a", "b", "c", "x", "y", "xs", "d", "f", "g", "n"]
ATTRS = ["T", "x", "shape", "upper", "sum", "items", "var"]
FLOATS = ["0.5", "2.5", "10.0", "1e3", "3.25", ".5", "1e-3", "1_000.5"]
INTS = ["0", "1", "2", "7", "42", "1_000", "0xff", "0b101", "0o17"]
STRS = ['"s"', "'t'", '"a b"', '"x\\ny"', '""']
SPECS = ["", ":>8.2f", ":d", ":,", ":<10", ":^5", ":.3e", ":x", ":08.3f", ":+d", ":_", ":%"]
BINOPS = ["+", "-", "*", "/", "//", "%", "**", "@", "&", "|", "^", "<<", ">>"]
CMPOPS = ["==", "!=", "<", "<=", ">", ">=", "in", "not in", "is", "is not"]


class Gen:
    def __init__(self, rng):
        self.r = rng

    def maybe_paren(self, s, p):
        return f"({s})" if self.r.random() < p else s

    def sp(self):
        return " " if self.r.random() < 0.85 else ""

    def atom(self):
        k = self.r.random()
        if k < 0.45:
            return self.r.choice(NAMES)
        if k < 0.65:
            return self.r.choice(INTS)
        if k < 0.75:
            return self.r.choice(FLOATS)
        if k < 0.85:
            return self.r.choice(STRS)
        if k < 0.9:
            return self.r.choice(["True", "False", "None"])
        if k < 0.95:
            return f'f"v{{{self.r.choice(NAMES)}{self.r.choice(["", "!r"])}{self.r.choice(SPECS)}}}"'
        return '"a" "b"'

    def expr(self, depth):
        if depth <= 0:
            return self.atom()
        k = self.r.random()
        e = lambda: self.maybe_paren(self.expr(depth - 1), 0.25)
        s = self.sp()
        if k < 0.30:
            return f"{e()}{s}{self.r.choice(BINOPS)}{s}{e()}"
        if k < 0.38:
            return f"{self.r.choice(['-', '+', '~', 'not '])}{e()}"
        if k < 0.46:
            ops = self.r.randint(1, 3)
            out = e()
            for _ in range(ops):
                op = self.r.choice(CMPOPS)
                out += f" {op} {e()}"
            return out
        if k < 0.54:
            return f"{e()} {self.r.choice(['and', 'or'])} {e()}"
        if k < 0.58:
            return f"{e()} if {e()} else {e()}"
        if k < 0.66:
            args = [self.expr(depth - 1) for _ in range(self.r.randint(0, 3))]
            kws = [f"{self.r.choice(['k', 'axis', 'end', 'key'])}{self.r.randint(0, 9)}={self.expr(depth - 1)}" for _ in range(self.r.randint(0, 2))]
            if self.r.random() < 0.1:
                args.append("*" + self.r.choice(NAMES))
            if self.r.random() < 0.05:
                kws.append("**" + self.r.choice(NAMES))
            return f"{self.r.choice(NAMES)}({', '.join(args + kws)})"
        if k < 0.70:
            return f"{self.maybe_paren(self.expr(depth - 1), 0.8)}.{self.r.choice(ATTRS)}"
        if k < 0.76:
            parts = []
            for _ in range(self.r.randint(1, 2)):
                if self.r.random() < 0.5:
                    parts.append(self.expr(depth - 1))
                else:
                    lo = self.r.choice(["", self.expr(depth - 1)])
                    hi = self.r.choice(["", self.expr(depth - 1)])
                    st = self.r.choice(["", ":", ":" + self.expr(depth - 1)])
                    parts.append(f"{lo}:{hi}{st}")
            return f"{self.r.choice(NAMES)}[{', '.join(parts)}]"
        if k < 0.80:
            items = [self.expr(depth - 1) for _ in range(self.r.randint(0, 3))]
            if len(items) == 1 and self.r.random() < 0.5:
                return f"({items[0]},)"
            return f"[{', '.join(items)}]" if self.r.random() < 0.5 else f"({', '.join(items)})" if len(items) != 1 else f"[{items[0]}]"
        if k < 0.83:
            items = [f"{self.expr(depth - 1)}: {self.expr(depth - 1)}" for _ in range(self.r.randint(0, 2))]
            return "{" + ", ".join(items) + "}"
        if k < 0.85:
            items = [self.expr(depth - 1) for _ in range(self.r.randint(1, 3))]
            return "{" + ", ".join(items) + "}"
        if k < 0.92:
            tgt = self.r.choice(["v", "k, v", "(i, w)", "q"])
            it = self.maybe_paren(self.expr(depth - 1), 0.3)
            cond = f" if {self.expr(depth - 1)}" if self.r.random() < 0.4 else ""
            more = f" for z in {self.r.choice(NAMES)}" if self.r.random() < 0.2 else ""
            body = self.expr(depth - 1)
            kind = self.r.random()
            if kind < 0.4:
                return f"[{body} for {tgt} in {it}{cond}{more}]"
            if kind < 0.6:
                return f"{{{body} for {tgt} in {it}{cond}}}"
            if kind < 0.8:
                return f"{{{body}: {self.expr(depth - 1)} for {tgt} in {it}{cond}}}"
            return f"{self.r.choice(['sum', 'max', 'any'])}({body} for {tgt} in {it}{cond})"
        if k < 0.95:
            params = self.r.choice(["", "q", "q, w", "q, w=1"])
            return f"lambda {params}: {self.expr(depth - 1)}"
        return self.maybe_paren(self.expr(depth - 1), 0.9)


def q(s):
    out = ['"']
    for ch in s:
        if ch == '"':
            out.append('\\"')
        elif ch == "\\":
            out.append("\\\\")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\t":
            out.append("\\t")
        elif ch == "\r":
            out.append("\\r")
        elif ord(ch) < 0x20 or ord(ch) == 0x7F:
            out.append("\\x%02x" % ord(ch))
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


BIN = {ast.Add: "+", ast.Sub: "-", ast.Mult: "*", ast.Div: "/", ast.FloorDiv: "//", ast.Mod: "%", ast.Pow: "**",
       ast.MatMult: "@", ast.BitAnd: "&", ast.BitOr: "|", ast.BitXor: "^", ast.LShift: "<<", ast.RShift: ">>"}
UN = {ast.USub: "neg", ast.UAdd: "pos", ast.Invert: "~", ast.Not: "not"}
CMP = {ast.Eq: "==", ast.NotEq: "!=", ast.Lt: "<", ast.LtE: "<=", ast.Gt: ">", ast.GtE: ">=", ast.In: "in",
       ast.NotIn: "not in", ast.Is: "is", ast.IsNot: "is not"}


class Unsupported(Exception):
    pass


def dump(n):
    t = type(n)
    if t is ast.Constant:
        v = n.value
        if v is None or v is True or v is False:
            return repr(v)
        if v is Ellipsis:
            return "..."
        if isinstance(v, int):
            return str(v)
        if isinstance(v, float):
            return repr(v)
        if isinstance(v, str):
            return q(v)
        raise Unsupported(t)
    if t is ast.Name:
        return n.id
    if t is ast.BinOp:
        return f"({BIN[type(n.op)]} {dump(n.left)} {dump(n.right)})"
    if t is ast.UnaryOp:
        return f"({UN[type(n.op)]} {dump(n.operand)})"
    if t is ast.BoolOp:
        return "(" + ("and" if isinstance(n.op, ast.And) else "or") + "".join(" " + dump(v) for v in n.values) + ")"
    if t is ast.Compare:
        s = "(cmp " + dump(n.left)
        for op, r in zip(n.ops, n.comparators):
            s += f" {CMP[type(op)]} {dump(r)}"
        return s + ")"
    if t is ast.IfExp:
        return f"(if {dump(n.test)} {dump(n.body)} {dump(n.orelse)})"
    if t is ast.Lambda:
        a = n.args
        if a.vararg or a.kwarg or a.kwonlyargs or a.posonlyargs:
            raise Unsupported("lambda args")
        names = [p.arg for p in a.args]
        defaults = [None] * (len(names) - len(a.defaults)) + list(a.defaults)
        ps = [nm if d is None else f"(= {nm} {dump(d)})" for nm, d in zip(names, defaults)]
        return f"(lambda ({' '.join(ps)}) {dump(n.body)})"
    if t is ast.Call:
        s = "(call " + dump(n.func) + "".join(" " + dump(x) for x in n.args)
        for k in n.keywords:
            s += f" (kw {k.arg} {dump(k.value)})" if k.arg else f" (** {dump(k.value)})"
        return s + ")"
    if t is ast.Attribute:
        return f"(. {dump(n.value)} {n.attr})"
    if t is ast.Subscript:
        return f"(idx {dump(n.value)} {dump(n.slice)})"
    if t is ast.Slice:
        o = lambda x: "_" if x is None else dump(x)
        return f"(slice {o(n.lower)} {o(n.upper)} {o(n.step)})"
    if t is ast.Tuple:
        return "(tuple" + "".join(" " + dump(x) for x in n.elts) + ")"
    if t is ast.List:
        return "(list" + "".join(" " + dump(x) for x in n.elts) + ")"
    if t is ast.Set:
        return "(set" + "".join(" " + dump(x) for x in n.elts) + ")"
    if t is ast.Dict:
        s = "(dict"
        for k, v in zip(n.keys, n.values):
            s += f" (** {dump(v)})" if k is None else f" ({dump(k)} {dump(v)})"
        return s + ")"
    if t is ast.Starred:
        return f"(* {dump(n.value)})"
    if t in (ast.ListComp, ast.SetComp, ast.GeneratorExp):
        name = {ast.ListComp: "listcomp", ast.SetComp: "setcomp", ast.GeneratorExp: "genexp"}[t]
        return f"({name} {dump(n.elt)}{gens(n.generators)})"
    if t is ast.DictComp:
        return f"(dictcomp {dump(n.key)} {dump(n.value)}{gens(n.generators)})"
    if t is ast.JoinedStr:
        return "(fstr" + fparts(n.values) + ")"
    raise Unsupported(t)


def target(n):
    if isinstance(n, ast.Name):
        return n.id
    if isinstance(n, ast.Tuple):
        return "(tuple" + "".join(" " + target(x) for x in n.elts) + ")"
    raise Unsupported("target")


def gens(gs):
    s = ""
    for g in gs:
        if g.is_async:
            raise Unsupported("async")
        s += f" (for {target(g.target)} {dump(g.iter)}" + "".join(f" (if {dump(c)})" for c in g.ifs) + ")"
    return s


def fparts(values):
    s = ""
    for v in values:
        if isinstance(v, ast.Constant):
            s += " " + q(v.value)
        else:
            s += " (fmt " + dump(v.value)
            if v.conversion != -1:
                s += " !" + chr(v.conversion)
            if v.format_spec is not None:
                parts = v.format_spec.values
                if all(isinstance(p, ast.Constant) for p in parts):
                    s += " (spec " + q("".join(p.value for p in parts)) + ")"
                else:
                    s += " (spec" + fparts(parts) + ")"
            s += ")"
    return s


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--count", type=int, default=10000)
    ap.add_argument("--seed", type=int, default=1)
    here = os.path.dirname(os.path.abspath(__file__))
    ap.add_argument("--out", default=os.path.join(here, "..", "potato_lang", "tests", "yukon_expr", "cpython.txt"))
    args = ap.parse_args()
    warnings.simplefilter("ignore")
    g = Gen(random.Random(args.seed))
    seen = set()
    lines = []
    tries = 0
    while len(lines) < args.count and tries < args.count * 50:
        tries += 1
        src = g.expr(g.r.randint(1, 4))
        if src in seen or "\t" in src or "\n" in src:
            continue
        seen.add(src)
        try:
            tree = ast.parse(src, mode="eval").body
            compile(src, "<case>", "eval")  # also drop what CPython's compiler rejects (repeated keywords)
            d = dump(tree)
        except (SyntaxError, Unsupported, ValueError):
            continue
        lines.append(f"{src}\t{d}")
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w") as f:
        f.write(f"# Generated by scripts/gen-expr-cases.py --count {args.count} --seed {args.seed} with Python {sys.version.split()[0]}.\n")
        f.write("# SOURCE<TAB>CPython ast as Expr::dump. Do not edit by hand.\n")
        for l in lines:
            f.write(l + "\n")
    print(f"wrote {len(lines)} cases to {os.path.relpath(args.out)}")


if __name__ == "__main__":
    main()
