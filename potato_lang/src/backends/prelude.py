# ---- PotatoLang runtime for Python 3. You can skip this part. ----
import math, os, re, sys, threading, time

try:
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
except Exception:
    pass

I64_MIN, I64_MAX = -(2 ** 63), 2 ** 63 - 1
p_line = [0]

def p_at(n):
    # A loop or `otherwise if` condition is checked: problems belong to its line.
    p_line[0] = n
    return True

def p_back(v, n):
    # Back from a user function: problems belong to the caller's line again.
    p_line[0] = n
    return v

class PotatoProblem(Exception):
    def __init__(self, msg, hint=None):
        super().__init__(msg)
        self.msg, self.hint = msg, hint

def p_fail(msg, hint=None):
    raise PotatoProblem(msg, hint)

def p_too_big():
    p_fail("That number got too big for a potato.", "Whole numbers can go up to 9223372036854775807. Use a float (like 1.0) for bigger, rougher numbers.")

def p_isint(v): return type(v) is int
def p_isnum(v): return type(v) is int or type(v) is float
def p_int(n):
    if n < I64_MIN or n > I64_MAX: p_too_big()
    return n
def p_flt(f):
    if math.isinf(f) or math.isnan(f): p_too_big()
    return f

def p_fmt_float(f):
    a = abs(f)
    if a >= 1e16 or (a < 1e-4 and a != 0):
        m, e = repr(f).split("e")
        if m.endswith(".0"): m = m[:-2]
        e = int(e)
        return m + "e" + ("+" if e >= 0 else "-") + str(abs(e))
    if f.is_integer(): return "%.1f" % f
    return repr(f)

def p_str(v):
    t = type(v)
    if t is bool: return "true" if v else "false"
    if t is int: return str(v)
    if t is float: return p_fmt_float(v)
    if t is str: return v
    if t is list: return "[" + ", ".join(p_repr(x) for x in v) + "]"
    return "nothing"

def p_repr(v): return '"' + v + '"' if type(v) is str else p_str(v)

def p_type(v):
    return {bool: "truth", int: "int", float: "float", str: "text", list: "list"}.get(type(v), "nothing")

def p_desc(v):
    if p_isnum(v): return "the number " + p_str(v)
    if type(v) is str: return 'the text "' + v[:30] + '"'
    if type(v) is bool: return p_str(v)
    if type(v) is list: return "a list of %d item%s" % (len(v), "" if len(v) == 1 else "s")
    return "nothing"

def p_cat(parts): return "".join(p_str(x) for x in parts)

def p_truth(v):
    if type(v) is bool: return v
    p_fail("This needs to be true or false, but it was " + p_desc(v) + ".", 'Compare it to something, like:  x > 0  or  name == "Spud"')

def p_add(a, b):
    if p_isint(a) and p_isint(b): return p_int(a + b)
    if type(a) is str or type(b) is str: return p_str(a) + p_str(b)
    if type(a) is list and type(b) is list: return a + b
    if p_isnum(a) and p_isnum(b): return p_flt(float(a) + float(b))
    p_fail("I can't add " + p_desc(a) + " and " + p_desc(b) + ".")

def p_sub(a, b):
    if p_isint(a) and p_isint(b): return p_int(a - b)
    if p_isnum(a) and p_isnum(b): return p_flt(float(a) - float(b))
    if type(a) is str: p_fail("I can't take " + p_desc(b) + " away from " + p_desc(a) + ".")
    p_fail("I can't subtract " + p_desc(b) + " from " + p_desc(a) + ".")

def p_mul(a, b):
    if p_isint(a) and p_isint(b): return p_int(a * b)
    if (type(a) is str and p_isint(b)) or (p_isint(a) and type(b) is str):
        s, n = (a, b) if type(a) is str else (b, a)
        if n < 0: p_fail("I can't repeat text a negative number of times.")
        if n * len(s.encode("utf-8")) > 100000000: p_fail("That much repeated text would fill the whole potato field.")
        return s * n
    if p_isnum(a) and p_isnum(b): return p_flt(float(a) * float(b))
    p_fail("I can't multiply " + p_desc(a) + " by " + p_desc(b) + ".")

def p_trunc_div(a, b):
    q = abs(a) // abs(b)
    return -q if (a < 0) != (b < 0) else q

def p_div(a, b):
    if p_isint(a) and p_isint(b):
        if b == 0: p_fail("You divided by zero.", "No potato can be split into zero pieces.")
        return p_int(p_trunc_div(a, b))
    if p_isnum(a) and p_isnum(b):
        if b == 0: p_fail("You divided by zero.", "No potato can be split into zero pieces.")
        return p_flt(float(a) / float(b))
    p_fail("I can't divide " + p_desc(a) + " by " + p_desc(b) + ".")

def p_mod(a, b):
    if p_isint(a) and p_isint(b):
        if b == 0: p_fail("You asked for the remainder after dividing by zero.")
        return a - b * p_trunc_div(a, b)
    if p_isnum(a) and p_isnum(b):
        if b == 0: p_fail("You asked for the remainder after dividing by zero.")
        return p_flt(math.fmod(float(a), float(b)))
    p_fail("I can't do " + p_desc(a) + " % " + p_desc(b) + ".")

def p_pow(a, b):
    if p_isint(a) and p_isint(b) and b >= 0:
        if a in (0, 1): return 1 if b == 0 else a
        if a == -1: return 1 if b % 2 == 0 else -1
        if b > 64: p_too_big()
        return p_int(a ** b)
    if p_isnum(a) and p_isnum(b):
        try:
            r = math.pow(float(a), float(b))
        except OverflowError:
            p_too_big()
        except ValueError:
            p_fail("That power doesn't have a real answer.")
        return p_flt(r)
    p_fail("I can't raise " + p_desc(a) + " to the power of " + p_desc(b) + ".")

def p_neg(a):
    if p_isint(a): return p_int(-a)
    if type(a) is float: return -a
    p_fail("I can't put a minus sign in front of " + p_desc(a) + ".")

def p_eq(a, b):
    if p_isnum(a) and p_isnum(b):
        if p_isint(a) and p_isint(b): return a == b
        return float(a) == float(b)
    if type(a) is list and type(b) is list:
        return a is b or (len(a) == len(b) and all(p_eq(x, y) for x, y in zip(a, b)))
    return type(a) is type(b) and a == b

def p_order(a, b, op):
    if p_isnum(a) and p_isnum(b):
        if not (p_isint(a) and p_isint(b)): a, b = float(a), float(b)
        return -1 if a < b else (1 if a > b else 0)
    if type(a) is str and type(b) is str:
        return -1 if a < b else (1 if a > b else 0)
    p_fail("I can't compare " + p_desc(a) + " with " + p_desc(b) + " using '" + op + "'.")

def p_cmp(op, a, b):
    o = p_order(a, b, op)
    return o < 0 if op == "<" else o > 0 if op == ">" else o <= 0 if op == "<=" else o >= 0

def p_in(a, b):
    if type(b) is list: return any(p_eq(x, a) for x in b)
    if type(b) is str:
        if type(a) is not str: p_fail("I can only look for text inside text, not " + p_desc(a) + ".")
        return a in b
    p_fail("I can't look inside " + p_desc(b) + ". 'in' works with lists and text.")

def p_pos(n, idx, what):
    if not p_isint(idx): p_fail("Positions have to be whole numbers, not " + p_desc(idx) + ".")
    i = idx + n if idx < 0 else idx
    if i < 0 or i >= n:
        if n == 0: p_fail("This %s is empty, so there is nothing at position %d." % (what, idx))
        p_fail("This %s only has %d item%s, so there is nothing at position %d." % (what, n, "" if n == 1 else "s", idx),
               "Positions start at 0, so the last one is %d. You can also use -1 for the last one." % (n - 1))
    return i

def p_index(x, i):
    if type(x) is list: return x[p_pos(len(x), i, "list")]
    if type(x) is str: return x[p_pos(len(x), i, "text")]
    p_fail("I can only use [ ] on lists and text, not on " + p_desc(x) + ".")

def p_set_index(x, i, v):
    if type(x) is list:
        x[p_pos(len(x), i, "list")] = v
        return
    if type(x) is str: p_fail("Text can't be changed one letter at a time.", "Build new text instead, for example with slice() and +.")
    p_fail("I can only use [ ] on lists, not on " + p_desc(x) + ".")

def p_add_to(cur, v):
    if type(cur) is list:
        cur.append(v)
        return cur
    return p_add(cur, v)

def p_remove_from(cur, v):
    if type(cur) is not list: p_fail("I can only remove things from lists, not from " + p_desc(cur) + ".")
    for i, x in enumerate(cur):
        if p_eq(x, v):
            del cur[i]
            return
    p_fail("I can't remove " + p_desc(v) + " because it isn't in the list.")

def p_print(args, style):
    t = " ".join(p_str(a) for a in args)
    if style == 1: t = t.upper()
    elif style == 2: t = t.lower()
    sys.stdout.write(t if style == 3 else t + "\n")
    if style == 3: sys.stdout.flush()

def p_write(s):
    sys.stdout.write(s)
    sys.stdout.flush()

_P_INT = re.compile(r"^[+-]?\d+$")
_P_FLOAT = re.compile(r"^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$")

def p_parse_number(s):
    t = s.strip()
    if _P_INT.match(t):
        n = int(t)
        return None if n < I64_MIN or n > I64_MAX else n
    if _P_FLOAT.match(t):
        f = float(t)
        return None if math.isinf(f) else f
    return None

def p_ask(number, prompt):
    text = p_str(prompt) if prompt is not P_NO_ARG else ""
    while True:
        p_write(text)
        raw = sys.stdin.readline()
        if raw == "": p_fail("The program asked for input, but there is no more.", "If you piped input in, add one more line. In the playground, use the input box.")
        t = raw.strip()
        if not number: return t
        n = p_parse_number(t)
        if n is not None: return n
        p_write("🥔 That's not a number. Try again!\n")

P_NO_ARG = object()

P_NO_SLEEP = os.environ.get("POTATO_NO_SLEEP") == "1"

def p_sleep(v):
    if not p_isnum(v): p_fail("'sleep' needs a number, not " + p_desc(v) + ".")
    ms = max(0, v)
    sys.stdout.flush()
    if not P_NO_SLEEP and ms > 0: time.sleep(int(ms) / 1000.0)

class PotatoExit(Exception):
    def __init__(self, code): self.code = code

def p_exit(code):
    if not p_isint(code): p_fail("'exit' wants a whole number, but got " + p_desc(code) + ".")
    raise PotatoExit(code)

p_depth = [0]

def p_enter(name):
    p_depth[0] += 1
    if p_depth[0] > 3000: p_fail("'" + name + "' went 3000 calls deep and I ran out of room.", "A function that calls itself needs an 'if' that makes it stop.")

def p_undef(name):
    p_fail("There is no variable called '" + name + "'.", "Make it first with:  var " + name + " = ...")

def _p_seed():
    env = os.environ.get("POTATO_SEED")
    s = int(env) if env is not None and env.isdigit() else (int(time.time() * 1000) ^ 0x5DEECE66D)
    s &= 0xFFFFFFFFFFFFFFFF
    x = (s & 0xFFFFFFFF) ^ (s >> 32)
    return x if x != 0 else 0x9E3779B9

p_rng = [_p_seed()]

def p_next():
    x = p_rng[0]
    x = (x ^ (x << 13)) & 0xFFFFFFFF
    x = (x ^ (x >> 17)) & 0xFFFFFFFF
    x = (x ^ (x << 5)) & 0xFFFFFFFF
    p_rng[0] = x
    return x

def p_rand(a, b): return a + p_next() % (b - a + 1)

def p_count(a, b):
    for v in (a, b):
        if not p_isint(v): p_fail("'for' wants a whole number, but got " + p_desc(v) + ".")
    return range(a, b)

def p_assert(ok, src):
    if not p_truth(ok): p_fail("This assert failed: " + src)

def p_repeat(n):
    if not p_isint(n): p_fail("'repeat' needs a whole number of times, not " + p_desc(n) + ".")
    return range(max(0, n))

def p_items(x):
    if type(x) is list: return list(x)
    if type(x) is str: return list(x)
    p_fail("'for' needs a list or text, not " + p_desc(x) + ".")

P_SPUD = __SPUD__
P_VARIETIES = __VARIETIES__
P_FACTS = __FACTS__

def p_want_text(v, f):
    if type(v) is not str: p_fail("'" + f + "' wants text, but got " + p_desc(v) + ".")
    return v

def p_want_list(v, f):
    if type(v) is not list: p_fail("'" + f + "' wants a list, but got " + p_desc(v) + ".")
    return v

def p_want_int(v, f):
    if not p_isint(v): p_fail("'" + f + "' wants a whole number, but got " + p_desc(v) + ".")
    return v

def p_to_int(f):
    if math.isinf(f) or math.isnan(f) or f < -9.223372036854776e18 or f >= 9.223372036854776e18: p_too_big()
    return int(f)

def p_slice_bounds(n, frm, to):
    def fix(i):
        r = i + n if i < 0 else i
        return min(max(r, 0), n)
    a, b = fix(frm), fix(to)
    return (a, a) if a > b else (a, b)

_P_PUNCT = set("!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~")

def p_minmax(args, want_max, f):
    items = (args[0] if type(args[0]) is list else [args[0]]) if len(args) == 1 else args
    if len(items) == 0: p_fail("'" + f + "' needs at least one value, but the list is empty.")
    best = items[0]
    for x in items[1:]:
        if p_cmp(">" if want_max else "<", x, best): best = x
    return best

def p_round_half_away(f):
    return -math.floor(-f + 0.5) if f < 0 else math.floor(f + 0.5)

def p_sort_key():
    import functools
    return functools.cmp_to_key(lambda x, y: p_order(x, y, "<"))

def p_builtin(name, a):
    x = a[0] if a else None
    if name == "len":
        if type(x) in (list, str): return len(x)
        p_fail("'" + name + "' works on lists and text, not " + p_desc(x) + ".")
    if name == "upper": return p_want_text(x, name).upper()
    if name == "lower": return p_want_text(x, name).lower()
    if name == "trim": return p_want_text(x, name).strip()
    if name == "peel":
        s = p_want_text(x, name)
        i, j = 0, len(s)
        while i < j and (s[i].isspace() or s[i] in _P_PUNCT): i += 1
        while j > i and (s[j - 1].isspace() or s[j - 1] in _P_PUNCT): j -= 1
        return s[i:j]
    if name == "split":
        t = p_want_text(x, name)
        if len(a) == 1: return t.split()
        sep = p_want_text(a[1], name)
        return list(t) if sep == "" else t.split(sep)
    if name in ("join", "mash"):
        xs = p_want_list(x, name)
        sep = p_want_text(a[1], name) if len(a) > 1 else ""
        return sep.join(p_str(v) for v in xs)
    if name == "contains": return p_in(a[1], x)
    if name == "replace":
        return p_want_text(x, name).replace(p_want_text(a[1], name), p_want_text(a[2], name))
    if name == "starts_with": return p_want_text(x, name).startswith(p_want_text(a[1], name))
    if name == "ends_with": return p_want_text(x, name).endswith(p_want_text(a[1], name))
    if name == "chars": return list(p_want_text(x, name))
    if name == "index_of":
        if type(x) is list:
            for i, v in enumerate(x):
                if p_eq(v, a[1]): return i
            return -1
        if type(x) is str: return x.find(p_want_text(a[1], name))
        p_fail("'index_of' works on lists and text, not " + p_desc(x) + ".")
    if name == "slice":
        frm = p_want_int(a[1], name)
        if type(x) in (list, str):
            to = p_want_int(a[2], name) if len(a) > 2 else len(x)
            s, e = p_slice_bounds(len(x), frm, to)
            return x[s:e]
        p_fail("'slice' works on lists and text, not " + p_desc(x) + ".")
    if name == "number":
        if p_isnum(x): return x
        if type(x) is str:
            n = p_parse_number(x)
            if n is None: p_fail('I can\'t turn "' + x + '" into a number.')
            return n
        p_fail("I can't turn " + p_desc(x) + " into a number.")
    if name == "int":
        if p_isint(x): return x
        if type(x) is float: return p_to_int(math.trunc(x) if not (math.isinf(x) or math.isnan(x)) else x)
        if type(x) is str:
            n = p_parse_number(x)
            if n is None: p_fail('I can\'t turn "' + x + '" into a whole number.')
            return n if p_isint(n) else p_to_int(math.trunc(n))
        p_fail("I can't turn " + p_desc(x) + " into a whole number.")
    if name == "float":
        if p_isnum(x): return float(x)
        if type(x) is str:
            n = p_parse_number(x)
            if n is None: p_fail('I can\'t turn "' + x + '" into a number.')
            return float(n)
        p_fail("I can't turn " + p_desc(x) + " into a number.")
    if name == "text": return p_str(x)
    if name in ("round", "floor", "ceil"):
        if p_isint(x): return x
        if type(x) is float:
            if math.isinf(x) or math.isnan(x): p_too_big()
            return p_to_int(p_round_half_away(x) if name == "round" else math.floor(x) if name == "floor" else math.ceil(x))
        p_fail("'" + name + "' wants a number, but got " + p_desc(x) + ".")
    if name == "abs":
        if p_isint(x): return p_int(abs(x))
        if type(x) is float: return abs(x)
        p_fail("'abs' wants a number, but got " + p_desc(x) + ".")
    if name == "sqrt":
        if not p_isnum(x): p_fail("'sqrt' wants a number, but got " + p_desc(x) + ".")
        if x < 0: p_fail("Negative numbers don't have a real square root.")
        return math.sqrt(x)
    if name == "min": return p_minmax(a, False, name)
    if name == "max": return p_minmax(a, True, name)
    if name == "random":
        if len(a) == 0: return p_next() / 4294967296.0
        if len(a) == 1: p_fail("'random' wants two numbers (a smallest and a biggest), or none at all.")
        lo, hi = p_want_int(a[0], name), p_want_int(a[1], name)
        if lo > hi: p_fail("random(%d, %d) is backwards: the first number has to be the smaller one." % (lo, hi))
        return p_rand(lo, hi)
    if name == "time": return int(time.time() * 1000)
    if name == "range":
        lo, hi = p_want_int(a[0], name), p_want_int(a[1], name)
        st = p_want_int(a[2], name) if len(a) > 2 else 1
        if st == 0: p_fail("range's step can't be 0.")
        n = max(0, (hi - lo + st - 1) // st if st > 0 else (lo - hi - st - 1) // (-st))
        if n > 10000000: p_fail("That range is too big. A potato sack only holds ten million things.")
        return list(range(lo, hi, st))
    if name == "ask": return p_ask(False, a[0] if a else P_NO_ARG)
    if name == "ask_num": return p_ask(True, a[0] if a else P_NO_ARG)
    if name == "sort":
        xs = p_want_list(x, name)
        if not (all(p_isnum(v) for v in xs) or all(type(v) is str for v in xs)): p_fail("'sort' needs a list of only numbers or only text.")
        return sorted(xs, key=p_sort_key())
    if name == "reverse":
        if type(x) in (list, str): return x[::-1]
        p_fail("'reverse' works on lists and text, not " + p_desc(x) + ".")
    if name == "copy": return list(x) if type(x) is list else x
    if name == "pop":
        if type(x) is not list: p_fail("'pop' wants a list, but got " + p_desc(x) + ".")
        if not x: p_fail("I can't pop from an empty list.")
        return x.pop()
    if name == "pick":
        xs = p_want_list(x, name)
        if not xs: p_fail("I can't pick from an empty list.")
        return xs[p_rand(0, len(xs) - 1)]
    if name == "shuffle":
        xs = list(p_want_list(x, name))
        for i in range(len(xs) - 1, 0, -1):
            j = p_rand(0, i)
            xs[i], xs[j] = xs[j], xs[i]
        return xs
    if name == "sum":
        t = 0
        for v in p_want_list(x, name):
            if not p_isnum(v): p_fail("'sum' needs a list of numbers, but it has " + p_desc(v) + " in it.")
            t = p_add(t, v)
        return t
    if name == "type_of": return p_type(x)
    if name == "potato": return P_VARIETIES[p_rand(0, len(P_VARIETIES) - 1)]
    if name == "potato_fact": return P_FACTS[p_rand(0, len(P_FACTS) - 1)]
    if name == "spud": return "🥔"
    p_fail("There is no function called '" + name + "'.")

def p_main(main):
    result = [0]
    def runner():
        try:
            main()
        except PotatoExit as e:
            result[0] = e.code
        except PotatoProblem as e:
            sys.stdout.flush()
            sys.stderr.write("🥔 Potato problem on line %d (while running)\n   %s\n" % (p_line[0], e.msg) + ("   = hint: %s\n" % e.hint if e.hint else ""))
            result[0] = 1
        except RecursionError:
            sys.stdout.flush()
            sys.stderr.write("🥔 Potato problem on line %d (while running)\n   The program went too many calls deep and ran out of room.\n" % p_line[0])
            result[0] = 1
    sys.setrecursionlimit(30000)
    threading.stack_size(512 * 1024 * 1024)
    t = threading.Thread(target=runner)
    t.start()
    t.join()
    sys.stdout.flush()
    sys.exit(result[0])
# ---- end of the PotatoLang runtime ----
