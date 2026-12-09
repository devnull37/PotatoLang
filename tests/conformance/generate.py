#!/usr/bin/env python3
"""Deterministic, bounded, well-formed Yukon programs; no oracle from an engine."""
from dataclasses import dataclass
import argparse
import json
import random


FAMILIES = (
    "integer", "float", "string", "list_cow", "nested_cow", "dict_cow",
    "set_cow", "record", "closure", "recursion", "for_control", "while_control",
    "early_return", "numeric_guard", "tensor", "coercion",
)


@dataclass(frozen=True)
class Case:
    index: int
    family: str
    typed: bool
    declarations: str
    function: str
    call: str
    expected_code: str | None = None
    expected_exit: int | None = None
    arguments: tuple[str, ...] | None = None
    entry: str | None = None

    @property
    def source(self):
        return self.declarations + self.function + self.call


def indent(s):
    return "\n".join("    " + line if line else "" for line in s.splitlines()) + "\n"


def int_expression(r, depth=3):
    # Bounded leaves and divisors keep success cases away from accidental faults.
    if depth == 0 or r.random() < 0.3:
        return r.choice(["token", str(r.randint(-1000, 1000))])
    left = int_expression(r, depth - 1)
    op = r.choice(["+", "-", "^", "&", "|", "//", "%", "*"])
    right = str(r.choice([-17, -3, 2, 9])) if op in ("//", "%", "*") else int_expression(r, depth - 1)
    return f"({left} {op} ({right}))"


def program(seed, index, family=None):
    # Each index has its own RNG: batch size, worker count and resume do not alter source.
    r = random.Random((seed << 64) ^ index)
    family = family or FAMILIES[index % len(FAMILIES)]
    typed = bool((index // len(FAMILIES)) % 2)
    n = r.randint(-100000, 100000)
    k = r.randint(1, 37)
    f = f"conf_{index}"
    decl = ""
    if family == "integer":
        edge = r.choice([9223372036854775807, -9223372036854775808, 0, 1, -1, 2**53, -(2**53)])
        toward = -k if edge >= 0 else k
        op = r.choice(["//", "%", "^", "&", "|"])
        body = f"let x = {edge}\nprint(x + ({toward}), x {op} ({r.choice([-17, -3, 2, 9])}))\nprint(token // ({k}), token % (-{k}), {int_expression(r)})\nprint(x == float(x), x < float(x), x > float(x))"
    elif family == "float":
        x = r.choice(["-0.0", "0.0", "1e-05", "1e+20", "2.5", "-1.5", "5e-324", "1.7976931348623157e308"])
        body = f"let x = {x}\nprint(x, x * 0.5, -x, inf, -inf)\nprint(float(token) / {k}.0, round(2.5), round(-3.5))"
    elif family == "string":
        text = r.choice(["spud🥔soil", "aé中z", "abcde", "\\\"\\\\\\n", ""])
        quoted = json.dumps(text, ensure_ascii=False)
        lo, hi, step = r.randint(-8, 8), r.randint(-8, 8), r.choice([-3, -1, 1, 2])
        body = f"let s = {quoted}\nprint(s[{lo}:{hi}:{step}], s[::-1], s[:{k}], len(s))\nprint(s.upper(), s.replace(\"a\", \"xy\"), str(token) + s)"
    elif family == "list_cow":
        annotation = ": list[int]" if typed else ""
        returns = " -> list[int]" if typed else ""
        decl = f"fn mutate_{index}(var xs{annotation}){returns}\n    xs[0] += {k}\n    xs.append({k})\n    return xs\nend\n"
        body = f"var a = [token, {k}, {-k}]\nvar b = a\nb[-1] += {k}\nb.append(token)\nb.reverse()\nlet changed = mutate_{index}(a)\nprint(a, b, changed, a[::-1])"
    elif family == "nested_cow":
        body = f"var a = [[token, {k}], [{-k}, 2]]\nvar b = a\nb[0][1] += {k}\nvar c = b[1]\nc.append(token)\nprint(a, b, c)"
    elif family == "dict_cow":
        body = f"var a = {{\"x\": token, \"y\": {k}}}\nvar b = a\nb[\"x\"] += {k}\nb[\"z\"] = {-k}\nprint(a, b, b.get(\"missing\", token))"
    elif family == "set_cow":
        body = f"var a = {{token, {k}, {-k}}}\nvar b = a\nb.add({k + 40})\nb.discard({-k})\nprint(sorted(list(a)), sorted(list(b)), sorted(list(a | b)))"
    elif family == "record":
        decl = f"type Point_{index}(x: int, ys: list[int])\n"
        body = f"var a = Point_{index}(token, [{k}, {-k}])\nvar b = a\nb.x += {k}\nb.ys[0] = token\nprint(a, b, a == b)"
    elif family == "closure":
        body = f"var a = [token, {k}]\nlet saved = lambda x: a[0] + x\na[0] += {k}\nprint(saved({k}), a, sorted([3, 1, 2], key=lambda x: -x))"
    elif family == "recursion":
        annotation = ": int" if typed else ""
        returns = " -> int" if typed else ""
        decl = f"fn rec_{index}(n{annotation}){returns}\n    if n <= 0\n        return {k}\n    end\n    return rec_{index}(n - 1) + 1\nend\n"
        body = f"print(rec_{index}({r.randint(0, 12)}), token)"
    elif family in ("for_control", "while_control"):
        limit = r.choice([0, 1, 4, 17, 10020]) if index % 4096 < 32 else r.randint(0, 24)
        body = "var total = token\n"
        if family == "for_control":
            body += f"for i in range({limit})\n"
        else:
            body += f"var i = -1\nwhile i < {limit - 1}\n    i += 1\n"
        stop = limit * limit if limit > 10000 else r.randint(2, 90)
        body += "    if i % 3 == 0\n        continue\n    end\n"
        if r.random() < 0.5:
            body += f"    for j in range({k % 4})\n        if j == 2\n            continue\n        end\n        total += j\n    end\n"
        body += f"    total += i\n    if total > token + {stop}\n        break\n    end\nend\nprint(total)"
    elif family == "early_return":
        body = f"for i in range({r.randint(0, 12)})\n    if i == {r.randint(0, 8)}\n        print(token, i)\n        return token + i\n    end\nend\nprint(token)"
    elif family == "numeric_guard":
        # fails() is test-body-only; uncaught faults are exercised separately below.
        text = r.choice(["nan", "NaN", "1e999", "potato", "42", "-0.0"])
        body = f'print(token, parse_int("{text}"), parse_float("{text}"))\nprint(9223372036854775807 - {k}, -9223372036854775808 + {k})'
    elif family == "tensor":
        body = f"let x = tensor([[{k}.0, 2.0], [3.0, 4.0]], dtype=f64)\nlet y = x + tensor([1.0, 2.0], dtype=f64)\nprint(y.tolist(), y.sum(), (x @ y).tolist(), token)"
    elif family == "coercion":
        decl = f"fn coerce_{index}(x: float) -> list[float]\n    return [x, {k}]\nend\n"
        body = f"print(coerce_{index}(token), coerce_{index}(9223372036854775807))"
    else:
        raise ValueError(family)
    sig = "token: int) -> int" if typed else "token)"
    fn = f"fn {f}({sig}\n" + indent(body + "\nreturn token") + "end\n"
    return Case(index, family, typed, decl, fn, f"print({f}({n}))\n")


ERROR_EXPRESSIONS = (
    ("9223372036854775807 + 1", "R202"),
    ("-(-9223372036854775808)", "R202"),
    ("abs(-9223372036854775808)", "R202"),
    ("(-9223372036854775808) // (-1)", "R202"),
    ("3037000500 * 3037000500", "R202"),
    ("1e308 * 1e308", "R202"),
    ("inf - inf", "R202"),
    ("float(\"nan\")", "R202"),
    ("float(\"inf\")", None),  # An explicitly requested inf is permitted.
    ("1 // 0", "R201"), ("1.0 / (-0.0)", "R201"),
    ("[1, 2][9]", "R205"), ("\"🥔\"[-2]", "R205"),
    ("{\"a\": 1}[\"z\"]", "R214"),
    ("int(\"potato\")", "R217"), ("math.sqrt(-1.0)", "R213"),
)

EXTRA_FAULTS = (
    ('assert False, "expected"\n', "R209"),
    ('print(input())\n', "R210"),
    ('var a = [1]\na.remove(2)\n', "R211"),
    ('var a: list[int] = []\nprint(a.pop())\n', "R212"),
    ('print(json.loads("{"))\n', "R219"),
    ('fn dynamic(x)\n    return x + 1\nend\nprint(dynamic(None))\n', "R215"),
    ('fn dynamic(x)\n    return x - 1\nend\nprint(dynamic("s"))\n', "R206"),
    ('fn dynamic(x)\n    if x\n        return 1\n    end\n    return 0\nend\nprint(dynamic(2))\n', "R207"),
    ('exit(7)\n', None),
)


def fault_program(seed, index):
    r = random.Random(seed ^ index)
    pos = index % (len(ERROR_EXPRESSIONS) + 7 + len(EXTRA_FAULTS))
    expected_exit = None
    if pos < len(ERROR_EXPRESSIONS):
        expr, code = ERROR_EXPRESSIONS[pos]
        source = f"print(\"before\", {r.randint(-100000, 100000)})\nprint({expr})\n"
    elif pos < len(ERROR_EXPRESSIONS) + 3:
        depth = [997, 999, 1001][pos - len(ERROR_EXPRESSIONS)]
        source = "fn recurse(n: int) -> int\n    if n == 0\n        return 0\n    end\n    return recurse(n - 1)\nend\n" + f"print(recurse({depth}))\n"
        code = "R208" if depth == 1001 else None
    elif pos < len(ERROR_EXPRESSIONS) + 7:
        expr, code = [
            ('fail("expected")', "R216"),
            ('zeros(3).reshape(2, 2)', "X408"),
            ('tensor([1e308], dtype=f64) * 1e308', "X406"),
            ('zeros(2, dtype=f32) + zeros(2, dtype=f64)', "X403"),
        ][pos - len(ERROR_EXPRESSIONS) - 3]
        source = f"print(\"before\", {r.randint(-100000, 100000)})\nprint({expr})\n"
    else:
        source, code = EXTRA_FAULTS[pos - len(ERROR_EXPRESSIONS) - 7]
        if source == 'exit(7)\n':
            expected_exit = 7
        source = f'print("before", {r.randint(-100000, 100000)})\n' + source
    return Case(index, "uncaught_error", "fn dynamic" not in source, "", "", source, code, expected_exit)


def sweep_program(seed, index):
    """Independent literal inputs, with functions shared only in batched execution."""
    r = random.Random((seed << 64) ^ index)
    family = FAMILIES[index % len(FAMILIES)]
    typed = bool((index // len(FAMILIES)) % 2)
    entry = f"sweep_{family}_{'typed' if typed else 'dynamic'}"
    k = 1 + (index << 16) + r.randrange(65536)
    token = r.randint(-1000000, 1000000)
    args = [str(token), str(k)]
    token_type, k_type = "int", "int"
    decl = ""
    if family == "integer":
        token = r.choice([r.randint(-(2**63), 2**63 - 1), 2**63 - 1, -(2**63),
                          2**53 + 1, -(2**53 + 1), 0, 1, -1])
        args = [str(token), str(-k if token >= 0 else k)]
        body = "print(token + k, token // k, token % k)\nprint(token == float(token), token < float(token), token > float(token))"
    elif family == "float":
        args = [r.choice(["-0.0", "0.0", "5e-324", "1.7976931348623157e308",
                          "-1.7976931348623157e308", "1e-05", str(token) + ".125"]), str(k) + ".0"]
        token_type = k_type = "float"
        body = "print(token, token * 0.5, -token, inf, -inf, token / k)"
    elif family == "string":
        args[0] = json.dumps(f"{token}🥔é中soil", ensure_ascii=False)
        token_type = "str"
        body = 'print(token[k % 9 - 4:k % 11:-1 if k % 2 == 0 else 2], token[::-1], len(token))\nprint(token.upper(), token.replace("i", "xy"), "n=" + k)'
    elif family == "list_cow":
        helper = f"mutate_{entry}"
        sig = "var xs: list[int], k: int) -> list[int]" if typed else "var xs, k)"
        decl = f"fn {helper}({sig}\n    xs[0] += k\n    xs.append(k)\n    return xs\nend\n"
        body = f"var a = [token, k, -k]\nvar b = a\nb[-1] += k\nb.append(token)\nb.reverse()\nlet changed = {helper}(a, k)\nprint(a, b, changed, a[::-1])"
    elif family == "nested_cow":
        body = "var a = [[token, k], [-k, 2]]\nvar b = a\nb[0][1] += k\nvar c = b[1]\nc.append(token)\nprint(a, b, c)"
    elif family == "dict_cow":
        body = 'var a = {"x": token, "y": k}\nvar b = a\nb["x"] += k\nb["z"] = -k\nprint(a, b, b.get("missing", token))'
    elif family == "set_cow":
        body = "var a = {token, k, -k}\nvar b = a\nb.add(k + 40)\nb.discard(-k)\nprint(sorted(list(a)), sorted(list(b)), sorted(list(a | b)))"
    elif family == "record":
        decl = "type SweepPoint(x: int, ys: list[int])\n"
        body = "var a = SweepPoint(token, [k, -k])\nvar b = a\nb.x += k\nb.ys[0] = token\nprint(a, b, a == b)"
    elif family == "closure":
        body = "var a = [token, k]\nlet saved = lambda x: a[0] + x\na[0] += k\nprint(saved(k), a, sorted([3, 1, 2], key=lambda x: -x))"
    elif family == "recursion":
        helper = f"recurse_{entry}"
        sig = "n: int, k: int) -> int" if typed else "n, k)"
        decl = f"fn {helper}({sig}\n    if n <= 0\n        return k\n    end\n    return {helper}(n - 1, k) + 1\nend\n"
        body = f"print({helper}(k % 13, token))"
    elif family in ("for_control", "while_control"):
        body = "var total = token\n"
        body += "for i in range(k % 23)\n" if family == "for_control" else "var i = -1\nwhile i < k % 23 - 1\n    i += 1\n"
        body += "    if (i + token % 5) % 3 == 0\n        continue\n    end\n    for j in range(k % 4)\n        if j == 2\n            continue\n        end\n        total += j\n    end\n    total += i\n    if total > token + k % 50\n        break\n    end\nend\nprint(total)"
    elif family == "early_return":
        body = "for i in range(k % 13)\n    if i == token % 7\n        print(token, i)\n        return token + i\n    end\nend\nprint(token)"
    elif family == "numeric_guard":
        args[0] = json.dumps(r.choice(["nan", "NaN", "1e999", "potato", "42", "-0.0", "inf"]))
        token_type = "str"
        body = "print(k, parse_int(token), parse_float(token))\nprint(9223372036854775807 - k, -9223372036854775808 + k)"
    elif family == "tensor":
        args[0] = str(r.randint(1, 37)) + ".0"
        token_type = "float"
        body = "let x = tensor([[token, 2.0], [3.0, 4.0]], dtype=f64)\nlet y = x + tensor([1.0, 2.0], dtype=f64)\nprint(y.tolist(), y.sum(), (x @ y).tolist(), k)"
    elif family == "coercion":
        helper = f"coerce_{entry}"
        decl = f"fn {helper}(x: float, k: int) -> list[float]\n    return [x, k]\nend\n"
        body = f"print({helper}(token, k), {helper}(9223372036854775807, k))"
    else:
        raise ValueError(family)
    sig = f"token: {token_type}, k: {k_type}) -> {token_type}" if typed else "token, k)"
    fn = f"fn {entry}({sig}\n" + indent(body + "\nreturn token") + "end\n"
    return Case(index, family, typed, decl, fn, f"print({entry}({', '.join(args)}))\n",
                arguments=tuple(args), entry=entry)


def batch_source(cases):
    # Fresh local state on each call; shared definitions amortize C/JIT compilation.
    out = list(dict.fromkeys(c.declarations for c in cases))
    out += list(dict.fromkeys(c.function for c in cases))
    if len(cases) > 1 and all(c.arguments is not None for c in cases):
        entries = {c.typed: c.entry for c in cases}
        rows = [f"({c.index}, {c.typed}, {', '.join(c.arguments)})" for c in cases]
        out += ["for sample in [\n", ",\n".join("    " + row for row in rows), "\n]\n",
                '    print("@CONF_BEGIN:" + str(sample[0]))\n']
        if len(entries) == 2:
            out += ["    if sample[1]\n", f"        print({entries[True]}(sample[2], sample[3]))\n",
                    "    else\n", f"        print({entries[False]}(sample[2], sample[3]))\n", "    end\n"]
        else:
            out.append(f"    print({next(iter(entries.values()))}(sample[2], sample[3]))\n")
        out += ['    print("@CONF_END:" + str(sample[0]))\n', "end\n"]
        return "".join(out)
    for c in cases:
        out += [f'print("@CONF_BEGIN:{c.index}")\n', c.call,
                f'print("@CONF_END:{c.index}")\n']
    return "".join(out)


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--seed", type=int, default=20261013)
    ap.add_argument("--index", type=int, default=0)
    ap.add_argument("--family", choices=FAMILIES)
    ap.add_argument("--fault", action="store_true")
    a = ap.parse_args()
    print((fault_program(a.seed, a.index) if a.fault else
           program(a.seed, a.index, a.family)).source, end="")
