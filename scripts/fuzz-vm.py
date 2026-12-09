#!/usr/bin/env python3
"""fuzz-vm: differential fuzzing of the bytecode VM against the tree walker.

It borrows the program generator of fuzz-asm.py (--focus mixed, text, lists, control, numbers,
errors; migrated to 2.0 syntax), and has its own for the VM's machinery (--focus vm: globals
changed by calls in the middle of an expression, names made in only some branches, text grown in
place, list aliasing, nested loops with break/continue). Each program runs twice:

    potato run prog.ptl --seed 42 --no-sleep --no-color --tier vm
    potato run prog.ptl --seed 42 --no-sleep --no-color --tier interp

Both generators emit legacy syntax, so migrate each program to Yukon before checking it.
The legacy --tree flag selects the 1.x parser and is not the Yukon reference tier.

Both runs must agree byte for byte: stdout, stderr (the whole rendered error: message, hint,
line, column, caret) and the exit code. Programs the tree walker can't finish in time, or that
crash it (a list that contains itself overflows its stack), are skipped.

Usage:
    scripts/fuzz-vm.py --count 2000 [--seed 1] [--focus all|mixed|text|...] [--jobs 4] [--out dir]

POTATO_BIN=/path/to/potato picks another binary (default: potato_lang/target/release/potato).
Differences are written to --out (default /tmp/fuzz-vm) as prog-N.ptl plus a .txt report.
"""

import argparse
import concurrent.futures as cf
import importlib.util
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("fuzz_asm", os.path.join(HERE, "fuzz-asm.py"))
fa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fa)

POTATO = os.environ.get("POTATO_BIN", fa.POTATO)
FOCI = ["mixed", "text", "lists", "control", "numbers", "errors", "vm"]


# ---------------------------------------------------------------------------------------------
# --focus vm: programs aimed at the VM's own machinery (legacy syntax, migrated below)
# ---------------------------------------------------------------------------------------------

import random


class VmGen:
    """Small programs that stress what the VM does differently from the tree walker: globals
    living in registers (and changed by calls in the middle of an expression), definedness
    checks for names made in only some branches, text grown in place, list aliasing, register
    reuse in nested expressions, loops with break/continue, deep calls and the call limit."""

    def __init__(self, r):
        self.r = r
        self.globals = ["g", "h", "s", "xs"]
        self.funcs = []
        # How often an expression is wrong on purpose (a missing name, a wrong type): most
        # programs should run to their end, some should stop with an error somewhere.
        self.err = r.choice([0.0, 0.0, 0.003, 0.01, 0.03])

    def num(self, depth, local_names):
        """A number expression (sometimes not: about one in twenty is a wrong type or name)."""
        r = self.r
        nums = ["g", "h"] + [n for n in local_names if n.startswith(("a", "i", "w", "v"))]
        c = r.random()
        if c < self.err:
            return r.choice(["maybe", "later", "nope", '"t"', "nothing", "xs"])
        if depth > 2 or c < 0.45:
            if r.random() < 0.55:
                return r.choice(nums)
            return r.choice(["0", "1", "2", "3", "-1", "7", "10", "100", "2.5", "0.5", "len(xs)", "len(s)", "xs[0]", "xs[-1]", "random(1, 3)", "9223372036854775807"])
        if c < 0.55 and self.funcs:
            f, n = r.choice(self.funcs)
            return "%s(%s)" % (f, ", ".join(self.num(depth + 1, local_names) for _ in range(n)))
        if c < 0.6:
            return "-%s" % self.num(depth + 1, local_names)
        op = r.choice(["+", "-", "*", "+", "-", "*", "/", "%", "^"])
        b = self.num(depth + 1, local_names)
        if op in "/%^" and r.random() < 0.8:
            b = r.choice(["2", "3", "7"])
        return "(%s %s %s)" % (self.num(depth + 1, local_names), op, b)

    def cond(self, depth, local_names):
        r = self.r
        c = r.random()
        if c < self.err:
            return r.choice(["g", "s", "maybe"])
        if c < 0.7 or depth > 1:
            return "%s %s %s" % (self.num(depth + 1, local_names), r.choice(["==", "!=", "<", ">", "<=", ">="]), self.num(depth + 1, local_names))
        if c < 0.8:
            return "%s in xs" % self.num(depth + 1, local_names)
        if c < 0.9:
            return "%s %s %s" % (self.cond(depth + 1, local_names), r.choice(["and", "or"]), self.cond(depth + 1, local_names))
        return "not %s" % self.cond(depth + 1, local_names)

    def any(self, depth, local_names):
        r = self.r
        c = r.random()
        if c < 0.55:
            return self.num(depth, local_names)
        if c < 0.7:
            return r.choice(["s", '"a"', '"spud"', "text(g)", '"{g}-{h}"', "s + text(h)", "upper(s)"])
        if c < 0.8:
            return r.choice(["xs", "[g, h]", "copy(xs)", "[]", "[s, [g]]", "range(0, 3)"])
        if c < 0.9:
            return self.cond(depth, local_names)
        return r.choice(["nothing", "true", "pop(xs)"])

    def expr(self, depth, local_names):
        return self.any(depth, local_names)

    def stmt(self, ind, local_names, in_fn, depth, out, in_loop):
        r = self.r
        p = "    " * ind
        c = r.random()
        targets = ["g", "h", "s", "xs"] + [n for n in local_names if not n.startswith("i")]
        if c < 0.18:
            out.append(p + "say %s" % ", ".join(self.any(0, local_names) for _ in range(r.randint(1, 3))))
        elif c < 0.3:
            t = r.choice(targets)
            if t in ("s", "xs"):
                out.append(p + "%s += %s" % (t, self.any(0, local_names)))
            else:
                out.append(p + "%s %s %s" % (t, r.choice(["=", "+=", "+=", "-=", "*="]), self.num(0, local_names)))
        elif c < 0.36:
            out.append(p + "xs[%s] = %s" % (r.choice(["0", "-1", "g % 3", "f0()" if any(f == "f0" and n == 0 for f, n in self.funcs) else "1"]), self.num(1, local_names)))
        elif c < 0.42:
            out.append(p + "s += %s" % r.choice([self.num(1, local_names), '"x"', "s", "text(g)"]))
        elif c < 0.47:
            out.append(p + "%s" % r.choice(["xs += %s" % self.num(1, local_names), "if len(xs) > 12\n%s    xs = [g, h]\n%send" % (p, p)]))
        elif c < 0.52 and depth < 3:
            name = r.choice(["maybe", "later"]) if not in_fn else "v%d" % r.randint(0, 2)
            out.append(p + "if %s" % self.cond(1, local_names))
            out.append(p + "    var %s = %s" % (name, self.num(1, local_names)))
            out.append(p + "end")
        elif c < 0.62 and depth < 3:
            out.append(p + "if %s" % self.cond(0, local_names))
            self.block(ind + 1, local_names, in_fn, depth + 1, out, in_loop)
            if r.random() < 0.5:
                out.append(p + "elif %s" % self.cond(0, local_names))
                self.block(ind + 1, local_names, in_fn, depth + 1, out, in_loop)
            if r.random() < 0.5:
                out.append(p + "else")
                self.block(ind + 1, local_names, in_fn, depth + 1, out, in_loop)
            out.append(p + "end")
        elif c < 0.7 and depth < 3:
            v = "i%d" % depth
            out.append(p + "for %s in %s..%s" % (v, r.choice(["0", "-2", "g", "1"]), r.choice(["3", "5", "h", "len(xs)"])))
            self.block(ind + 1, local_names + [v], in_fn, depth + 1, out, True)
            out.append(p + "end")
        elif c < 0.75 and depth < 3:
            v = "i%d" % depth
            out.append(p + "for %s in %s" % (v, r.choice(["xs", "s", "copy(xs)", "range(0, 4)", "[g, h]", "g"])))
            self.block(ind + 1, local_names + [v], in_fn, depth + 1, out, True)
            out.append(p + "end")
        elif c < 0.8 and depth < 3:
            v = "w%d" % depth
            out.append(p + "var %s = 0" % v)
            out.append(p + "while %s < %d and %s" % (v, r.randint(1, 4), self.cond(1, local_names)))
            out.append(p + "    %s += 1" % v)
            self.block(ind + 1, local_names + [v], in_fn, depth + 1, out, True)
            out.append(p + "end")
        elif c < 0.83 and depth < 3:
            out.append(p + "repeat %s" % r.choice(["2", "0", "g", "-1"]))
            self.block(ind + 1, local_names, in_fn, depth + 1, out, True)
            out.append(p + "end")
        elif c < 0.87 and in_loop:
            out.append(p + "if %s" % self.cond(1, local_names))
            out.append(p + "    %s" % r.choice(["break", "continue"]))
            out.append(p + "end")
        elif c < 0.9 and in_fn:
            out.append(p + "ret %s" % self.num(0, local_names))
        elif c < 0.93 and self.funcs:
            f, n = r.choice(self.funcs)
            out.append(p + "%s(%s)" % (f, ", ".join(self.num(1, local_names) for _ in range(n))))
        elif c < 0.95:
            out.append(p + "if len(xs) > 0\n%s    remove(xs, %s)\n%send" % (p, r.choice(["xs[0]", "xs[-1]", self.num(1, local_names)]), p))
        elif c < 0.97:
            out.append(p + "assert %s" % self.cond(1, local_names))
        else:
            out.append(p + "say %s" % r.choice(["maybe", "later", "g + h", "s", "xs"]))

    def block(self, ind, local_names, in_fn, depth, out, in_loop):
        for _ in range(self.r.randint(1, 3)):
            self.stmt(ind, local_names, in_fn, depth, out, in_loop)

    def program(self):
        r = self.r
        out = ["var g = %d" % r.randint(-3, 9), "var h = %d" % r.randint(0, 5), 'var s = "%s"' % r.choice(["", "ab", "spud"]), "var xs = [1, 2, 3]"]
        nf = r.randint(0, 3)
        names = ["f%d" % i for i in range(nf)]
        arities = [r.randint(0, 2) for _ in range(nf)]
        all_funcs = list(zip(names, arities))
        for idx, (name, n) in enumerate(all_funcs):
            # A function only calls the ones before it (and itself, behind a guard), so most
            # programs end; the guard can still be beaten, which tests the call limit.
            self.funcs = all_funcs[:idx]
            params = ["a%d" % k for k in range(n)]
            out.append("fn %s(%s)" % (name, ", ".join(params)))
            if r.random() < 0.3:
                out.append("    if g > 50 or h > 50")
                out.append("        ret %s(%s)" % (name, ", ".join(["1"] * n)))
                out.append("    end")
            self.block(1, params, True, 1, out, False)
            if r.random() < 0.7:
                out.append("    ret %s" % self.num(0, params))
            out.append("end")
        self.funcs = all_funcs
        for _ in range(r.randint(3, 9)):
            self.stmt(0, [], False, 0, out, False)
        if r.random() < 0.3:
            out.append("var later = 1")
        out.append("say g, h, s, xs")
        return "\n".join(out) + "\n"


def run(cmd, stdin, timeout):
    env = dict(os.environ, NO_COLOR="1")
    try:
        p = subprocess.run(cmd, input=stdin, capture_output=True, env=env, timeout=timeout)
        return p.returncode, p.stdout, p.stderr
    except subprocess.TimeoutExpired:
        return None, b"", b"TIMEOUT"


def one(job):
    seed, i, focus, work, timeout = job
    os.makedirs(work, exist_ok=True)
    ptl = os.path.join(work, "prog-%d.ptl" % i)
    if focus == "vm":
        text, stdin = VmGen(random.Random("fuzz-vm:%d:%d" % (seed, i))).program(), ""
        with open(ptl, "w") as f:
            f.write(text)
    else:
        tree, stdin = fa.generate(seed, i, 0, focus)
        text = fa.render_program(tree)
        with open(ptl, "w") as f:
            f.write(text)
    rc, _, _ = run([POTATO, "migrate", ptl, "-o", ptl], b"", 30)
    if rc != 0:
        os.remove(ptl)
        return ("skip", i, focus, "migrate failed")
    rc, _, _ = run([POTATO, "check", ptl], b"", 30)
    if rc != 0:
        os.remove(ptl)
        return ("skip", i, focus, "does not parse")
    stdin_b = stdin.encode("utf-8", "surrogateescape")
    base = [POTATO, "run", ptl, "--seed", "42", "--no-sleep", "--no-color"]
    t = run(base + ["--tier", "interp"], stdin_b, timeout)
    if t[0] is None or t[0] < 0 or b"panicked at" in t[2]:
        os.remove(ptl)
        return ("skip", i, focus, "tree walker timed out or crashed")
    v = run(base + ["--tier", "vm"], stdin_b, timeout)
    if v == t:
        os.remove(ptl)
        return ("same", i, focus, "")
    report = ptl[:-4] + ".txt"
    with open(report, "w") as f:
        f.write("focus %s\n--- tree exit %s\n%s\n%s\n--- vm exit %s\n%s\n%s\n" % (
            focus, t[0], t[1].decode("utf-8", "replace"), t[2].decode("utf-8", "replace"),
            v[0], v[1].decode("utf-8", "replace"), v[2].decode("utf-8", "replace")))
    with open(ptl[:-4] + ".in", "wb") as f:
        f.write(stdin_b)
    return ("DIFF", i, focus, report)


def main():
    ap = argparse.ArgumentParser(description="Differential fuzzing: the bytecode VM against the tree walker.")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--count", type=int, default=500)
    ap.add_argument("--focus", default="all", choices=["all"] + FOCI)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--timeout", type=int, default=30)
    ap.add_argument("--out", default="/tmp/fuzz-vm")
    args = ap.parse_args()
    if not os.path.exists(POTATO):
        sys.exit("build the release binary first: cargo build --release")
    jobs = []
    for i in range(args.count):
        focus = FOCI[i % len(FOCI)] if args.focus == "all" else args.focus
        jobs.append((args.seed, i, focus, args.out, args.timeout))
    counts = {"same": 0, "skip": 0, "DIFF": 0}
    with cf.ProcessPoolExecutor(max_workers=args.jobs) as ex:
        for kind, i, focus, detail in ex.map(one, jobs, chunksize=4):
            counts[kind] += 1
            if kind == "DIFF":
                print("DIFF #%d (%s): %s" % (i, focus, detail), flush=True)
    print("fuzz-vm: %d programs: %d same, %d differ, %d skipped" % (args.count, counts["same"], counts["DIFF"], counts["skip"]))
    sys.exit(1 if counts["DIFF"] else 0)


if __name__ == "__main__":
    main()
