"""Yukon scalar semantics, computed by CPython (oracle for tests/numerics.rs).

Reads one case per line on stdin: `OP A [B]`, where ints are decimal and floats are the
decimal u64 of their IEEE bits, prefixed by `i` or `f` (e.g. `add i5 i-3`, `pow f4607182418800017408 f0`).
Writes one result per line: `i <int>`, `f <u64 bits>`, `b 0|1`, or `e <code>`; and for float
results also the Python repr (`f <bits> <repr>`).

Yukon rules on top of Python (DESIGN-YUKON section 2.4):
- int results must fit in i64, else R202 (no big ints);
- a float result that is NaN, or infinite while all operands are finite, is R202;
- ZeroDivisionError is R201; OverflowError and ValueError are R202; a complex result is R202;
- `int ** negative int` is R206 in the int-typed IR op (Python would give a float).
"""

import math
import struct
import sys

I64_MIN, I64_MAX = -(2**63), 2**63 - 1


def f_of(bits):
    return struct.unpack("<d", struct.pack("<Q", bits))[0]


def bits_of(x):
    return struct.unpack("<Q", struct.pack("<d", x))[0]


class Fault(Exception):
    def __init__(self, code):
        self.code = code


def chk_int(r):
    if not (I64_MIN <= r <= I64_MAX):
        raise Fault("R202")
    return r


def chk_float(r, *ops):
    if isinstance(r, complex):
        raise Fault("R202")
    if math.isnan(r) or (math.isinf(r) and all(math.isfinite(o) for o in ops)):
        raise Fault("R202")
    return r


def ieee_floor(x):
    if x == 0 or math.isinf(x):
        return x
    r = float(math.floor(x))
    return r


def ieee_ceil(x):
    if x == 0 or math.isinf(x):
        return x
    r = float(math.ceil(x))
    if r == 0 and x < 0:
        return -0.0
    return r


def ev(op, a, b):
    if op == "add": return chk_int(a + b) if isinstance(a, int) else chk_float(a + b, a, b)
    if op == "sub": return chk_int(a - b) if isinstance(a, int) else chk_float(a - b, a, b)
    if op == "mul": return chk_int(a * b) if isinstance(a, int) else chk_float(a * b, a, b)
    if op == "div": return chk_float(a / b, float(a), float(b))
    if op == "floordiv": return chk_int(a // b) if isinstance(a, int) else chk_float(a // b, a, b)
    if op == "mod": return chk_int(a % b) if isinstance(a, int) else chk_float(a % b, a, b)
    if op == "pow":
        if isinstance(a, int):
            if b < 0:
                if a == 0:
                    raise Fault("R201")
                raise Fault("R206")
            if abs(a) >= 2 and b >= 64:
                raise Fault("R202")
            return chk_int(a ** b)
        return chk_float(a ** b, a, b)
    if op == "atan2": return chk_float(math.atan2(a, b), a, b)
    if op == "hypot": return chk_float(math.hypot(a, b), a, b)
    if op == "min": return min(a, b)
    if op == "max": return max(a, b)
    if op == "and": return a & b
    if op == "or": return a | b
    if op == "xor": return a ^ b
    if op == "shl":
        if b > 200 and a != 0:
            raise Fault("R202")
        return chk_int(a << b)
    if op == "shr":
        return a >> min(b, 200) if b >= 0 else a >> b
    if op == "eq": return a == b
    if op == "ne": return a != b
    if op == "lt": return a < b
    if op == "le": return a <= b
    if op == "gt": return a > b
    if op == "ge": return a >= b
    if op == "neg": return chk_int(-a) if isinstance(a, int) else -a
    if op == "abs": return chk_int(abs(a)) if isinstance(a, int) else abs(a)
    if op == "bitnot": return ~a
    if op == "tofloat": return float(a)
    if op == "toint": return chk_int(int(a))
    if op == "round": return chk_int(round(a))
    if op == "floor": return ieee_floor(a)
    if op == "ceil": return ieee_ceil(a)
    f1 = {"sqrt": math.sqrt, "sin": math.sin, "cos": math.cos, "tan": math.tan, "exp": math.exp,
          "ln": math.log, "log2": math.log2, "log10": math.log10}
    if op in f1:
        try:
            return chk_float(f1[op](a), a)
        except ValueError:
            raise Fault("R202")
    raise SystemExit(f"unknown op {op}")


def arg(s):
    if s[0] == "i":
        return int(s[1:])
    return f_of(int(s[1:]))


def main():
    out = []
    for line in sys.stdin:
        parts = line.split()
        if not parts:
            continue
        op = parts[0]
        a = arg(parts[1])
        b = arg(parts[2]) if len(parts) > 2 else None
        try:
            r = ev(op, a, b)
        except Fault as e:
            out.append(f"e {e.code}")
            continue
        except ZeroDivisionError:
            out.append("e R201")
            continue
        except (OverflowError, ValueError):
            out.append("e R202")
            continue
        if isinstance(r, bool):
            out.append(f"b {int(r)}")
        elif isinstance(r, int):
            out.append(f"i {r}")
        else:
            if isinstance(r, complex) or math.isnan(r):
                out.append("e R202")
            else:
                out.append(f"f {bits_of(r)} {r!r}")
    sys.stdout.write("\n".join(out) + "\n")


main()
