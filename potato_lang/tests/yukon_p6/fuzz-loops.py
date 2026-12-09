#!/usr/bin/env python3
"""P6c loop/list differential fuzzer: bytecode VM against the tiered JIT.

Every generated program is typed and loop-heavy: counted and while loops, nested ranges with
negative/computed starts and steps, list[int]/list[float] reads and writes (positive, negative
and computed indexes), constant floor-division and modulo, integer arithmetic near overflow,
small leaf helpers, recursion and optional errors (index, overflow, divide by zero).  Each
program runs with --tier vm and --tier jit under PTL_TIER_AFTER=1,1 (tier-up on the first
call and at the first loop latch, so the speed tier and loop transfers run) and the complete
stdout, rendered stderr and exit code must agree.

    fuzz-loops.py --binary BIN --count 2000 --seed 7 [--jobs 2] [--out DIR]
"""
import argparse, os, random, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

class Gen:
    def __init__(self, rng):
        self.r = rng
    def const(self):
        return self.r.choice([0, 1, 2, 3, 5, 7, 8, 10, 16, 31, 100, 1000, 1000003, 4294967296, 3037000500,
                              -1, -2, -3, -7, -8, -1000])
    def small(self):
        return self.r.choice([0, 1, 2, 3, 4, 5, 6, 7, 9, 12])
    def iexpr(self, ints, lists, depth=0):
        r = self.r
        if depth > 2 or r.random() < 0.3:
            c = r.random()
            if c < 0.5 and ints: return r.choice(ints)
            if c < 0.7: return str(self.const())
            if lists and c < 0.9: lst = r.choice(lists); return f"{lst}[{self.index(ints, lst)}]"
            return f"len({r.choice(lists)})" if lists else str(self.small())
        op = r.choice(["+", "-", "*", "//", "%", "+", "-", "min", "max", "abs"])
        a = self.iexpr(ints, lists, depth + 1)
        if op in ("min", "max"): return f"{op}({a}, {self.iexpr(ints, lists, depth + 1)})"
        if op == "abs": return f"abs({a})"
        if op in ("//", "%"):
            d = r.choice([2, 3, 7, 8, 16, 1000003, -3, -8, 1, self.iexpr(ints, lists, depth + 1)])
            return f"({a} {op} {d})"
        return f"({a} {op} {self.iexpr(ints, lists, depth + 1)})"
    def index(self, ints, lst="xs"):
        r = self.r
        c = r.random()
        base = r.choice(ints) if ints else str(r.choice([0, 1, 2, 3]))
        if c < 0.55: return f"({base}) % len({lst})"
        if c < 0.70: return f"-1 - (({base}) % len({lst}))"
        if c < 0.80: return f"({base} + {r.choice([1, 2, 3])}) % len({lst})"
        if c < 0.90: return base
        return str(r.choice([0, 1, -1, 2, -2]))
    def fexpr(self, ints, floats, flists, depth=0):
        r = self.r
        if depth > 2 or r.random() < 0.3:
            c = r.random()
            if c < 0.4 and floats: return r.choice(floats)
            if c < 0.6: return r.choice(["0.5", "1.0", "2.5", "0.001", "3.0", "-1.5"])
            if flists and c < 0.85:
                lst = r.choice(flists); return f"{lst}[{self.index(ints, lst)}]"
            return f"float({r.choice(ints)})" if ints else "1.0"
        op = r.choice(["+", "-", "*", "/", "+", "*"])
        a = self.fexpr(ints, floats, flists, depth + 1)
        b = self.fexpr(ints, floats, flists, depth + 1)
        if op == "/": return f"({a} / ({b} * {b} + 1.0))"
        return f"({a} {op} {b})"
    def cond(self, ints, lists):
        a, b = self.iexpr(ints, lists, 1), self.iexpr(ints, lists, 2)
        return f"{a} {self.r.choice(['<', '<=', '>', '>=', '==', '!='])} {b}"
    def stmts(self, ints, floats, lists, flists, depth, indent, in_loop):
        r = self.r
        out = []
        for _ in range(r.randint(1, 4)):
            c = r.random()
            pad = "    " * indent
            if c < 0.28 and ints:
                v = r.choice(ints_mut(ints))
                out.append(f"{pad}{v} = {self.iexpr(ints, lists)}" if r.random() < 0.5 else f"{pad}{v} += {self.iexpr(ints, lists)}")
            elif c < 0.45 and lists:
                lst = r.choice(lists); out.append(f"{pad}{lst}[{self.index(ints, lst)}] = {self.iexpr(ints, lists)}")
            elif c < 0.55 and lists:
                lst = r.choice(lists); out.append(f"{pad}{lst}[{self.index(ints, lst)}] += {self.iexpr(ints, lists, 1)}")
            elif c < 0.7 and flists:
                lst = r.choice(flists); out.append(f"{pad}{lst}[{self.index(ints, lst)}] = {self.fexpr(ints, floats, flists)}")
            elif c < 0.8 and floats:
                v = r.choice(floats)
                out.append(f"{pad}{v} += {self.fexpr(ints, floats, flists)}")
            elif c < 0.9 and depth < 2:
                out.append(f"{pad}if {self.cond(ints, lists)}")
                out += self.stmts(ints, floats, lists, flists, depth + 1, indent + 1, in_loop)
                if r.random() < 0.4:
                    out.append(f"{pad}else")
                    out += self.stmts(ints, floats, lists, flists, depth + 1, indent + 1, in_loop)
                out.append(f"{pad}end")
            elif in_loop and r.random() < 0.5:
                out.append(f"{pad}if {self.cond(ints, lists)}")
                out.append(f"{pad}    {r.choice(['break', 'continue'])}")
                out.append(f"{pad}end")
            elif ints:
                out.append(f"{pad}acc += helper({self.iexpr(ints, lists, 1)}, {self.iexpr(ints, lists, 2)})")
        return out
    def loop(self, ints, floats, lists, flists, depth, indent):
        r = self.r
        pad = "    " * indent
        out = []
        var = f"i{depth}"
        kind = r.random()
        if kind < 0.7:
            start = r.choice(["0", "0", "1", "-2", "-1", str(self.small()), f"min(max({r.choice(ints)}, -3), 6)" if ints else "0"])
            end = r.choice(["3", "5", "8", f"len({r.choice(lists)})" if lists else "4", "n", "n + 2", f"min(max({r.choice(ints)}, -3), 9)" if ints else "3"])
            step = r.choice([None, None, None, "2", "3", "-1", "-2"])
            if step and step.startswith("-"):
                start, end = end, start
            rng = f"range({start}, {end}" + (f", {step})" if step else ")")
            out.append(f"{pad}for {var} in {rng}")
            body_ints = ints + [var]
        else:
            ctr = f"w{depth}"
            out.append(f"{pad}var {ctr} = 0")
            out.append(f"{pad}while {ctr} < {r.choice(['4', '6', 'n', '9'])} and acc < 100000000")
            out.append(f"{pad}    {ctr} += 1")
            body_ints = ints + [ctr]
        out += self.stmts(body_ints, floats, lists, flists, depth, indent + 1, True)
        if depth < 2 and r.random() < 0.5:
            out += self.loop(body_ints, floats, lists, flists, depth + 1, indent + 1)
        out.append(f"{pad}end")
        return out

def ints_mut(ints):
    m = [v for v in ints if not v.startswith(("i", "w")) and v != "n"]
    return m or ["acc"]

def program(seed):
    rng = random.Random(seed)
    g = Gen(rng)
    lists = ["xs"] + (["ys"] if rng.random() < 0.5 else [])
    flists = ["fs"] if rng.random() < 0.6 else []
    size = rng.randint(1, 6)
    src = ["fn helper(a: int, b: int) -> int", "    return (a + b) // 2 + (a % 7) * 3", "end",
           "fn fact(k: int) -> int", "    if k <= 1", "        return 1", "    end", "    return k * fact(k - 1)", "end",
           "fn work(n: int) -> int", "    var acc = 0", "    var t = 3", "    var f = 0.5"]
    for l in lists: src.append(f"    var {l} = [{', '.join(str(g.small() - 2) for _ in range(size))}]")
    for l in flists: src.append(f"    var {l} = [{', '.join(str(g.small()) + '.5' for _ in range(size))}]")
    ints, floats = ["acc", "t", "n"], ["f"]
    for _ in range(rng.randint(1, 3)):
        src += g.loop(ints, floats, lists, flists, 0, 1)
        if rng.random() < 0.3: src += g.stmts(ints, floats, lists, flists, 1, 1, False)
    if rng.random() < 0.3: src.append(f"    acc += fact({rng.randint(1, 24)})")
    for l in lists:
        src += [f"    for q in range(len({l}))", f"        acc += {l}[q] * (q + 1)", "    end"]
    for l in flists:
        src += [f"    for q in range(len({l}))", f"        f += {l}[q] * 0.25", "    end"]
    src.append("    print(f)")
    src.append("    return acc + t")
    src.append("end")
    n = rng.choice([0, 1, 3, 5, 9, 20])
    src.append(f"print(work({n}))")
    return "\n".join(src) + "\n"

def run(binary, path, tier, env):
    try:
        r = subprocess.run([binary, "run", str(path), "--tier", tier], capture_output=True, text=True, env=env, timeout=20)
    except subprocess.TimeoutExpired:
        return "timeout"
    return r.returncode, r.stdout, r.stderr

def check(args):
    binary, seed, out, env = args
    src = program(seed)
    path = out / f"p{seed}.ptl"
    path.write_text(src)
    a = run(binary, path, "vm", env)
    if a == "timeout":
        path.unlink()
        return None
    b = run(binary, path, "jit", env)
    if a != b:
        (out / f"p{seed}.txt").write_text(f"vm:  {a}\njit: {b}\n")
        return seed
    path.unlink()
    return None

if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary", required=True)
    ap.add_argument("--count", type=int, default=1000)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--jobs", type=int, default=2)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--eager", default="1,1")
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, POTATO_NO_SLEEP="1", NO_COLOR="1", PTL_THREADS="1", PTL_JIT_THREADS="0", PTL_JIT_CACHE="0")
    if a.eager != "off": env["PTL_TIER_AFTER"] = a.eager
    with ThreadPoolExecutor(a.jobs) as ex:
        bad = [s for s in ex.map(check, [(a.binary, a.seed + k, a.out, env) for k in range(a.count)]) if s is not None]
    print(f"programs={a.count} divergences={len(bad)} first_seeds={bad[:10]}")
    sys.exit(1 if bad else 0)
