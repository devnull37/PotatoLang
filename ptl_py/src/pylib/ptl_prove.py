"""Proofs for `ptl_verify`: run a property once for each way through its code, with unknown whole
numbers in place of the inputs, and show that no input can take a way that fails.

The numbers are polynomials over unknowns. A comparison asks a solver for whole numbers which of its
two answers are possible; the run takes one, and a later run takes the other. When every way is
done and none fails, the property holds for every input. What the code does with a number that has
no exact rule here (text of a number, floats, bits) ends the proof with a reason, never with a yes."""
import ast
import sys
import types
from math import gcd

from ptl_reach import _MARKS, Reach, imported, names


class NotProved(BaseException):
    """The proof stops; the text says why."""


class _Stop(BaseException):
    """This way through the code ends here and is good."""


class _GiveUp(Exception):
    """The solver used its steps."""


PATHS = 400             # ways through the code
DECISIONS = 400         # comparisons on one way
STEPS = 60_000          # work of the solver for one property
LENGTHS = 5             # the longest list
LONG = 100_000          # a loop with asserts can need so many passes with a usual number


# ---- linear conditions over whole numbers: the Omega test.
# A condition is (coefficients by unknown, constant), and means `sum >= 0` or `sum == 0`.

def _tight(coefs, const):
    """Divide `sum >= 0` by the common divisor; the constant rounds down."""
    g = 0
    for c in coefs.values():
        g = gcd(g, c)
        if g == 1:
            return coefs, const
    if g > 1:
        return {v: c // g for v, c in coefs.items()}, const // g
    return coefs, const


def _put(coefs, const, x, by, plus):
    """Replace the unknown `x` with `by + plus`."""
    a = coefs.get(x)
    if a is None:
        return coefs, const
    out = dict(coefs)
    del out[x]
    for v, c in by.items():
        total = out.get(v, 0) + a * c
        if total:
            out[v] = total
        else:
            out.pop(v, None)
    return out, const + a * plus


def _value(coefs, const, model):
    for v, c in coefs.items():
        const += c * model.get(v, 0)
    return const


class _Solver:
    def __init__(self, steps):
        self.steps = steps
        self.names = 0

    def spend(self, n):
        self.steps -= n
        if self.steps < 0:
            raise _GiveUp

    def solve(self, equal, least):
        """Whole numbers that make every sum in `equal` 0 and every sum in `least` 0 or more, or None."""
        equal, puts = list(equal), []
        while True:
            while equal:
                coefs, const = equal.pop()
                self.spend(1 + len(least))
                g = 0
                for c in coefs.values():
                    g = gcd(g, c)
                if g == 0:
                    if const:
                        return None
                    continue
                if const % g:
                    return None
                if g > 1:
                    coefs, const = {v: c // g for v, c in coefs.items()}, const // g
                x = min(coefs, key=lambda v: abs(coefs[v]))
                a = coefs[x]
                if a in (1, -1):
                    by, plus = {v: -a * c for v, c in coefs.items() if v != x}, -a * const
                else:           # as in the algorithm of Euclid: the other coefficients become smaller
                    self.names += 1
                    new = (-self.names,)
                    by, plus = {v: -(c // a) for v, c in coefs.items() if v != x and c // a}, -(const // a)
                    by[new] = 1
                    equal.append(_put(coefs, const, x, by, plus))
                puts.append((x, by, plus))
                equal = [_put(c, k, x, by, plus) for c, k in equal[:-1]] + (
                    [equal[-1]] if a not in (1, -1) else [_put(*equal[-1], x, by, plus)]) if equal else []
                least = [_put(c, k, x, by, plus) for c, k in least]
            # one condition for each direction: the tightest
            best = {}
            for coefs, const in least:
                if not coefs:
                    if const < 0:
                        return None
                    continue
                coefs, const = _tight(coefs, const)
                key = tuple(sorted(coefs.items()))
                known = best.get(key)
                if known is None or const < known[1]:
                    best[key] = coefs, const
            self.spend(len(best) + 1)
            for key, (coefs, const) in best.items():
                other = best.get(tuple([(v, -c) for v, c in key]))
                if other is not None:
                    if const + other[1] < 0:
                        return None
                    if const + other[1] == 0:
                        equal.append((coefs, const))
                        break
            least = list(best.values())
            if not equal:
                break
        model = self.bounds(least)
        if model is not None:
            for x, by, plus in reversed(puts):
                model[x] = _value(by, plus, model)
        return model

    def bounds(self, least):
        """Fourier-Motzkin elimination of one unknown, exact for whole numbers."""
        if not least:
            return {}
        sides = {}
        for at, (coefs, _) in enumerate(least):
            for v, c in coefs.items():
                sides.setdefault(v, ([], []))[c < 0].append(at)
        best = None
        for v, (low, high) in sides.items():
            if not low or not high:
                best = (-1, v)
                break
            exact = all([least[at][0][v] == 1 for at in low]) or all([least[at][0][v] == -1 for at in high])
            cost = len(low) * len(high) - len(low) - len(high) + (0 if exact else 1000)
            if best is None or cost < best[0]:
                best = (cost, v)
        cost, x = best
        low, high = sides[x]
        mine = set(low + high)
        rest = [one for at, one in enumerate(least) if at not in mine]
        low, high = [least[at] for at in low], [least[at] for at in high]
        self.spend(1 + len(low) * len(high))
        if not low or not high:
            return self.place(self.solve([], rest), x, low, high)
        dark, real, exact = list(rest), list(rest), True
        for lc, lk in low:
            a = lc[x]
            for hc, hk in high:
                b = -hc[x]
                out = {}
                for v, c in lc.items():
                    if v != x:
                        out[v] = b * c
                for v, c in hc.items():
                    if v != x:
                        total = out.get(v, 0) + a * c
                        if total:
                            out[v] = total
                        else:
                            out.pop(v, None)
                const = b * lk + a * hk
                real.append((out, const))
                gap = (a - 1) * (b - 1)
                dark.append((out, const - gap))
                exact = exact and gap == 0
        found = self.solve([], dark)
        if found is not None:
            return self.place(found, x, low, high)
        if exact or self.solve([], real) is None:
            return None
        # between the two: `x` is close to one of its lower ends
        most = max([-c[x] for c, _ in high])
        for lc, lk in low:
            a = lc[x]
            for i in range((most * a - most - a) // most + 1):
                found = self.solve([(lc, lk - i)], least)
                if found is not None:
                    return found
        return None

    def place(self, model, x, low, high):
        """Add a value for `x` between its ends, close to 0."""
        if model is None:
            return None
        ends = [-(_value({v: c for v, c in coefs.items() if v != x}, const, model) // coefs[x]) for coefs, const in low]
        tops = [_value({v: c for v, c in coefs.items() if v != x}, const, model) // -coefs[x] for coefs, const in high]
        value = 0
        if tops:
            value = min(value, min(tops))
        if ends:
            value = max(value, max(ends))
        model[x] = value
        return model


# ---- conditions with products: `poly` is {product: coefficient}, a product a sorted tuple of
# unknowns, () the constant

def _add(p, q, times=1):
    out = dict(p)
    for m, c in q.items():
        total = out.get(m, 0) + times * c
        if total:
            out[m] = total
        else:
            out.pop(m, None)
    return out


def _mul(p, q):
    out = {}
    for m, c in p.items():
        for n, d in q.items():
            key = tuple(sorted(m + n)) if m and n else m or n
            total = out.get(key, 0) + c * d
            if total:
                out[key] = total
            else:
                out.pop(key, None)
    return out


def _eval(p, model):
    total = 0
    for m, c in p.items():
        for v in m:
            c *= model.get(v, 0)
        total += c
    return total


def _true(kind, value):
    return value >= 0 if kind == '>' else value == 0 if kind == '=' else value != 0


def _not(kind, p):
    if kind == '>':                         # not p >= 0: -p - 1 >= 0
        return '>', _add({(): -1}, p, -1)
    return ('!' if kind == '=' else '='), p


def _replace(p, v, by):
    """`p` with the polynomial `by` in place of the unknown `v`."""
    if not any([v in m for m in p]):
        return p
    out = {}
    for m, c in p.items():
        part = {(): c}
        rest = tuple([x for x in m if x != v])
        for _ in range(len(m) - len(rest)):
            part = _mul(part, by)
        out = _add(out, _mul(part, {rest: 1}))
    return out


def _possible(conditions, solver):
    """('no', None), ('yes', values that make all conditions true) or ('maybe', values that can be wrong)."""
    first, puts = list(conditions), []
    try:
        while True:                         # equal unknowns become one, also inside products
            flat = {}
            for kind, p in conditions:
                if kind == '>':
                    k = p.get((), 0)
                    key = tuple(sorted([(m, c) for m, c in p.items() if m]))
                    flat[key] = min(k, flat.get(key, k))
            equal = [p for kind, p in conditions if kind == '=']
            for key, k in flat.items():
                other = flat.get(tuple([(m, -c) for m, c in key]))
                if other is not None and other + k == 0:
                    equal.append({**dict(key), (): k})
            inside = {v for _, p in conditions for m in p if len(m) > 1 for v in m}
            found = None
            for p in equal:
                g = gcd(*[c for m, c in p.items() if m])
                if g > 1:
                    if p.get((), 0) % g:
                        return 'no', None
                    p = {m: c // g for m, c in p.items()}
                for m, c in p.items():
                    if len(m) == 1 and c in (1, -1) and m[0] in inside and not any([m[0] in n for n in p if n != m]):
                        found = m[0], {n: -c * d for n, d in p.items() if n != m}
                        break
                if found:
                    break
            if not found:
                break
            solver.spend(len(conditions))
            puts.append(found)
            conditions = [(kind, _replace(p, *found)) for kind, p in conditions]
        equal, least, other = [], [], []
        for kind, p in conditions:
            coefs = {m: c for m, c in p.items() if m}
            (equal if kind == '=' else least if kind == '>' else other).append((coefs, p.get((), 0)))
        least += _facts(conditions, solver)
        model = _linear(equal, least, other, solver)
    except _GiveUp:
        return 'maybe', None
    if model is None:
        return 'no', None
    values = {m[0]: x for m, x in model.items() if len(m) == 1}
    for v, by in reversed(puts):
        values[v] = _eval(by, values)
    good = all([_true(kind, _eval(p, values)) for kind, p in first])
    return ('yes' if good else 'maybe'), values


def _linear(equal, least, other, solver):
    model = solver.solve(equal, least)
    if model is None:
        return None
    for at, (coefs, const) in enumerate(other):
        if _value(coefs, const, model) == 0:        # `!=`: less or more
            rest = other[:at] + other[at + 1:]
            up = _linear(equal, least + [(coefs, const - 1)], rest, solver)
            if up is not None:
                return up
            return _linear(equal, least + [({v: -c for v, c in coefs.items()}, -const - 1)], rest, solver)
    return model


def _facts(conditions, solver):
    """What is always true for the products in the conditions, as linear conditions."""
    products = list(dict.fromkeys([m for _, p in conditions for m in p if len(m) > 1]))    # always in this order
    if not products:
        return []
    low, high = {}, {}
    for kind, p in conditions:
        ms = [m for m in p if m]
        if kind != '!' and len(ms) == 1 and len(ms[0]) == 1:
            v, c, k = ms[0][0], p[ms[0]], p.get((), 0)
            if kind == '=' and k % c:
                continue
            if c > 0 or kind == '=':
                low[v] = max(low.get(v, -(k // c)), -(k // c))
            if c < 0 or kind == '=':
                high[v] = min(high.get(v, k // -c), k // -c)
    out = []

    def fact(p):
        out.append(({m: c for m, c in p.items() if m}, p.get((), 0)))
    for m in products:
        solver.spend(4)
        if all([m.count(v) % 2 == 0 for v in m]):
            fact({m: 1})
        if len(m) != 2:
            continue
        x, y = m
        if x == y:
            fact({m: 1, (x,): 1})
            fact({m: 1, (x,): -1})
        for a, b in [(x, y)] if x == y else [(x, y), (y, x)]:
            ends = [(side[v], sign) if v in side else None for v in (a, b) for side, sign in ((low, 1), (high, -1))]
            for p in ends[:2]:
                for q in ends[2:]:
                    if p and q:             # (a - low) * (b - low) >= 0, and so on
                        s = p[1] * q[1]
                        fact(_add(_mul({(a,): 1, (): -p[0]}, {(b,): s, (): -s * q[0]}), {}))
    return out


# ---- one way through the code

_now = None


class _Way:
    def __init__(self, prefix, solver, length):
        self.prefix, self.solver, self.length = prefix, solver, length
        self.taken = []             # [kind, poly, answer, values for the other answer, chosen number]
        self.conditions = []
        self.model = {}             # numbers that agree with all conditions, or None
        self.count = 0              # unknowns
        self.parts = {}             # quotients that exist already
        self.text = False           # the text of an unknown number was made
        self.cuts = []              # the lengths at which a list ended because of `length`
        self.patched = False        # the code gave a module another value for a name
        self.weak = False           # a loop started from any state
        self.failed = None          # a NotProved that the code can have caught

    def stop(self, why):
        self.failed = self.failed or why
        raise NotProved(why)

    def unknown(self, low=None, high=None):
        self.count += 1
        v = self.count
        if low is not None:
            self.conditions.append(('>', {(v,): 1, (): -low} if low else {(v,): 1}))
        if high is not None:
            self.conditions.append(('>', {(v,): -1, (): high} if high else {(v,): -1}))
        if self.model is not None:
            self.model[v] = max(low or 0, 0) if low is not None and low > 0 else min(high, 0) if high is not None else 0
        return v

    def know(self, kind, p):
        self.conditions.append((kind, p))
        if self.model is not None and not _true(kind, _eval(p, self.model)):
            self.model = None

    def decide(self, kind, p, pick=None):
        if () in p and len(p) == 1 or not p:
            return _true(kind, p.get((), 0))
        if self.failed:
            raise NotProved(self.failed)
        at = len(self.taken)
        if at < len(self.prefix):
            old = self.prefix[at]
            if old[0] != kind or old[1] != p:
                self.stop('the code does not do the same each time')
            self.taken.append(old)
            self.conditions.append((kind, p) if old[2] else _not(kind, p))
            self.model = dict(old[5]) if at == len(self.prefix) - 1 and old[5] is not None else None
            return old[2]
        if at >= DECISIONS:
            self.stop('too many steps on one way through the code')
        sides = []
        for side in (kind, p), _not(kind, p):
            if self.model is not None and _true(side[0], _eval(side[1], self.model)):
                sides.append(('yes', dict(self.model)))
            else:
                sides.append(_possible(self.conditions + [side], self.solver))
        if sides[0][0] == sides[1][0] == 'no':
            raise _Stop
        answer = sides[0][0] != 'no'
        other = sides[1] if answer else ('no', None)
        self.taken.append([kind, p, answer, None if other[0] == 'no' else other, pick, None])
        self.conditions.append((kind, p) if answer else _not(kind, p))
        mine = sides[0] if answer else sides[1]
        self.model = mine[1] if mine[0] == 'yes' else None
        return answer

    def number(self, p):
        """A usual number for `p`: a way for each value that it can have."""
        while True:
            at = len(self.taken)
            if at < len(self.prefix):
                value = self.prefix[at][4]
            else:
                if self.model is None:
                    answer, model = _possible(self.conditions, self.solver)
                    if answer == 'no':
                        raise _Stop
                    self.model = model if answer == 'yes' else None
                    value = _eval(p, model or {})
                else:
                    value = _eval(p, self.model)
            if self.decide('=', _add(p, {(): -value}), value):
                return value

    def divide(self, p, q):
        """The quotient of two polynomials, rounded down."""
        if len(q) == 1 and () in q:
            k = q[()]
            if all([c % k == 0 for m, c in p.items() if m]):
                out = {m: c // k for m, c in p.items() if m}
                return _add(out, {(): p.get((), 0) // k})
            hard = sorted({v for m, c in p.items() if len(m) > 1 and c % k for v in m})
            if hard and 0 < k <= 16:            # a product: one way for each rest of its unknowns
                for v in hard:
                    part = self.divide({(v,): 1}, q)
                    rest = self.number(_add({(v,): 1}, part, -k))
                    p = _replace(p, v, _add({m: k * c for m, c in part.items()}, {(): rest} if rest else {}))
                return self.divide(p, q)
        key = tuple(sorted(p.items())), tuple(sorted(q.items()))
        if key in self.parts:
            return self.parts[key]
        positive = self.decide('>', _add(q, {(): -1}))
        model = self.model
        v = self.unknown()
        rest = _add(p, _mul(q, {(v,): 1}), -1)          # p - q * v, from 0 to q - 1
        if model is not None:
            model[v] = _eval(p, model) // _eval(q, model)
            self.model = model
        sign = 1 if positive else -1
        self.know('>', {m: sign * c for m, c in rest.items()})
        self.know('>', _add(_add({m: sign * c for m, c in q.items()}, {(): -1}), rest, -sign))
        self.parts[key] = {(v,): 1}
        return self.parts[key]


# ---- an unknown whole number, for the code under test

def _make(p):
    if not p:
        return 0
    if len(p) == 1 and () in p:
        return p[()]
    return _Int(p)


def _poly(x, names=()):
    """`names`: the methods that Python calls first when `x` is of a subclass of int that has them."""
    kind = type(x)
    if kind is _Int:
        return x._ptl_p
    if kind is int or kind is bool:
        return {(): int(x)} if x else {}
    if isinstance(x, int):              # an IntEnum, or an own class
        for base in kind.__mro__:
            if base is int:
                break
            for name in names:
                if name in vars(base):
                    _now.stop('`%s` has its own `%s`' % (kind.__name__, name))
        value = int.__index__(x)
        return {(): value} if value else {}
    return None


def _no(what):
    def method(self, *args, **kwargs):
        _now.stop(what)
    return method


def _compare(kind, swap, plus, *names):
    """`self - other` (or the opposite) and `plus` against 0."""
    def method(self, other):
        p, q = self._ptl_p, _poly(other, names)
        if q is None:
            if type(other) is float:
                if other != other:
                    return kind == '!'
                if other in (float('inf'), float('-inf')):
                    return kind == '!' or (kind == '>' and (other < 0) != swap)
                top, bottom = other.as_integer_ratio()
                p, q = {m: c * bottom for m, c in p.items()}, {(): top} if top else {}
            elif hasattr(other, '__float__') or hasattr(other, '__complex__'):
                _now.stop('it compares a number with %s' % type(other).__name__)
            else:
                return NotImplemented
        out = _add(q, p, -1) if swap else _add(p, q, -1)
        return _now.decide(kind, _add(out, {(): plus}) if plus else out)
    return method


def _math(work, name, back=False):
    names = '__%s__' % name, '__r%s__' % name

    def method(self, other):
        q = _poly(other, names)
        if q is None:
            if type(other) in (float, complex):
                _now.stop('it computes with a float')
            return NotImplemented
        return work(q, self._ptl_p) if back else work(self._ptl_p, q)
    return method


def _floor(p, q):
    if _now.decide('=', q):
        raise ZeroDivisionError('integer division or modulo by zero')
    return _make(_now.divide(p, q))


def _rest(p, q):
    if _now.decide('=', q):
        raise ZeroDivisionError('integer modulo by zero')
    return _make(_add(p, _mul(q, _now.divide(p, q)), -1))


def _known(q, what):
    if q and (len(q) > 1 or () not in q):
        return _now.number(q)
    return q.get((), 0)


def _power(p, q):
    n = _known(q, 'a power')
    if n < 0:
        _now.stop('it computes with a float')
    if n > 12:
        _now.stop('a power is large')
    out = {(): 1}
    for _ in range(n):
        out = _mul(out, p)
    return _make(out)


def _left(p, q):
    n = _known(q, 'a shift')
    if n < 0:
        raise ValueError('negative shift count')
    return _make(_mul(p, {(): 1 << n}))


def _right(p, q):
    n = _known(q, 'a shift')
    if n < 0:
        raise ValueError('negative shift count')
    return _make(_now.divide(p, {(): 1 << n}))


def _bits(p, q):
    if () in p and len(p) == 1 or not p:
        p, q = q, p
    if not q:
        return 0
    if len(q) == 1 and () in q and q[()] > 0 and q[()] & (q[()] + 1) == 0:
        k = q[()] + 1                       # `& 1`, `& 0xff`: the rest of a division
        return _make(_add(p, _mul({(): k}, _now.divide(p, {(): k})), -1))
    _now.stop('it computes with the bits of a number')


class _Int:
    __slots__ = ('_ptl_p',)
    __class__ = property(lambda self: int)

    def __init__(self, p):
        self._ptl_p = p

    __eq__, __ne__ = _compare('=', False, 0, '__eq__'), _compare('!', False, 0, '__ne__', '__eq__')
    __ge__, __gt__ = _compare('>', False, 0, '__le__'), _compare('>', False, -1, '__lt__')
    __le__, __lt__ = _compare('>', True, 0, '__ge__'), _compare('>', True, -1, '__gt__')

    def __bool__(self):
        return _now.decide('!', self._ptl_p)

    def __hash__(self):
        return hash(_now.number(self._ptl_p))

    def __index__(self):
        return _now.number(self._ptl_p)

    __int__ = __index__

    def _text(self, *args):
        _now.text = True
        return '(a number)'

    __str__ = __repr__ = __format__ = _text
    __add__ = __radd__ = _math(lambda p, q: _make(_add(p, q)), 'add')
    __sub__ = _math(lambda p, q: _make(_add(p, q, -1)), 'sub')
    __rsub__ = _math(lambda p, q: _make(_add(p, q, -1)), 'sub', True)
    __mul__ = __rmul__ = _math(lambda p, q: _make(_mul(p, q)), 'mul')
    __floordiv__, __rfloordiv__ = _math(_floor, 'floordiv'), _math(_floor, 'floordiv', True)
    __mod__, __rmod__ = _math(_rest, 'mod'), _math(_rest, 'mod', True)
    __lshift__, __rlshift__ = _math(_left, 'lshift'), _math(_left, 'lshift', True)
    __rshift__, __rrshift__ = _math(_right, 'rshift'), _math(_right, 'rshift', True)
    __and__ = __rand__ = _math(_bits, 'and')
    __or__ = __ror__ = __xor__ = __rxor__ = _no('it computes with the bits of a number')
    __truediv__ = __rtruediv__ = __float__ = _no('it computes with a float')
    __rpow__ = _math(_power, 'pow', True)

    def __pow__(self, other, mod=None):
        q = _poly(other, ('__pow__', '__rpow__'))
        if q is None:
            _now.stop('it computes with a float')
        if mod is None:
            return _power(self._ptl_p, q)
        m = _poly(mod, ('__pow__', '__rpow__', '__mod__', '__rmod__'))
        if m is None:
            _now.stop('it uses `pow` with something else than whole numbers')
        out = _poly(_power(self._ptl_p, q))
        if _now.decide('=', m):
            raise ValueError('pow() 3rd argument cannot be 0')
        return _rest(out, m)

    def __divmod__(self, other):
        q = _poly(other, ('__divmod__', '__rdivmod__'))
        return NotImplemented if q is None else (_floor(self._ptl_p, q), _rest(self._ptl_p, q))

    def __rdivmod__(self, other):
        q = _poly(other, ('__divmod__', '__rdivmod__'))
        return NotImplemented if q is None else (_floor(q, self._ptl_p), _rest(q, self._ptl_p))

    def __neg__(self):
        return _make({m: -c for m, c in self._ptl_p.items()})

    def __pos__(self):
        return self

    def __invert__(self):
        return -self - 1

    def __abs__(self):
        return self if self >= 0 else -self

    def __round__(self, digits=None):
        if digits is not None and (type(digits) not in (int, bool) or digits < 0):
            _now.stop('it rounds a number')
        return self

    __trunc__ = __floor__ = __ceil__ = __pos__

    def __copy__(self):
        return self

    def __deepcopy__(self, memo):
        return self

    def __reduce_ex__(self, version):
        _now.stop('it saves a number')

    def __getattr__(self, name):
        if name in ('real', 'numerator'):
            return self
        if name == 'imag':
            return 0
        if name == 'denominator':
            return 1
        if name == 'is_integer' or name == 'conjugate':
            return lambda: True if name == 'is_integer' else self
        if hasattr(int, name) or name.startswith('_ptl_'):
            _now.stop('it uses int.%s' % name)
        raise AttributeError("'int' object has no attribute %r" % name)


class _Gone:
    """The value of a name that a loop with conditions does not tell."""
    __slots__ = ('name',)

    def __init__(self, name):
        self.name = name

    def _use(self, *args, **kwargs):
        _now.stop('the asserts at the start of a loop do not tell `%s`' % object.__getattribute__(self, 'name'))

    __class__ = property(_use)
    __getattribute__ = _use


for _name in ('eq ne lt le gt ge hash bool index int float str repr format len iter next contains getitem setitem call add radd '
              'sub rsub mul rmul truediv rtruediv floordiv rfloordiv mod rmod pow rpow lshift rlshift rshift rrshift and rand '
              'or ror xor rxor neg pos invert abs round divmod rdivmod enter exit await').split():
    setattr(_Gone, '__%s__' % _name, _Gone._use)


# ---- the tape of `ptl_verify`, with unknown numbers

class _Tape:
    """The generators of `ptl_verify` draw from this; the notes give a usual tape for a failure."""
    proof = True
    rng, given, size, consts, open = None, (), 0, {}, False
    length = property(lambda self: self.way.length)

    def __init__(self, way):
        self.way = way
        self.made, self.ints, self.easier, self.bounds = [], [], [], []
        self.depth = 0

    def draw(self, bound, pick, easier=None):
        if bound is None:
            self.way.stop('an input is not made of whole numbers')
        return self.below(bound)

    def below(self, n):
        if n <= 1:
            return 0
        v = self.way.unknown(0, n - 1)
        self.made.append(({(v,): 1}, None))
        return self.way.number({(v,): 1})

    def whole(self, low, high, encode):
        v = self.way.unknown(low, high)
        self.made.append(({(v,): 1}, encode))
        return _make({(v,): 1} if low is None or low != high else {(): low} if low else {})

    def cut(self, count=None):
        """A list ends here only because the proof looks at short lists; None: values inside values."""
        self.way.cuts.append(count)

    def forget(self, at):
        del self.made[at:]

    def usual(self, model):
        out = []
        for p, encode in self.made:
            value = _eval(p, model)
            out.append(value if encode is None else encode(value))
        return out


# ---- the code: a fresh copy for each way, so that nothing stays from the way before

_ALLOWED = frozenset(('ptl_verify typing dataclasses functools operator itertools collections collections.abc enum math '
                      'heapq bisect copy abc __future__').split())
_STARS = frozenset('ptl_verify typing dataclasses collections collections.abc enum'.split())
_REFUSED = {name: 'it uses `%s`' % name for name in
            'exec eval open input globals vars locals id compile breakpoint __import__ memoryview __file__ __builtins__ runtime_checkable is_ is_not dir'.split()}
_HIDDEN = frozenset(('__subclasses__ __globals__ __code__ __dict__ __closure__ gi_frame f_locals is_ is_not __doc__ __module__ __slots__ '
                     '__all__ __copy__ __deepcopy__ __getnewargs__ __reduce__ __reduce_ex__ __dir__ __mro__ __traceback__ tb_lineno').split())
# `(3).__eq__(n)`: the method of a usual number does not know an unknown one.
_OPERATORS = frozenset(['__%s%s__' % (side, name) for side in ('', 'r', 'i') for name in 'add sub mul truediv floordiv mod divmod pow lshift rshift and or xor'.split()]
                       + '__eq__ __ne__ __lt__ __le__ __gt__ __ge__'.split())
_PURE = frozenset('abs min max divmod len int bool sum pow round'.split())


def _whole_type(x):
    if type(x) is _Gone:
        x == 0                          # stops
    return type(x) if type(x) is not _Int else int


def _whole_int(x=0):
    if type(x) is _Int:
        return x
    return int(x)


_PLAIN = (int, bool, str, float, bytes, type(None))


def _quiet(*args, sep=None, end=None, file=None, **more):
    if file is not None or more or type(sep) not in (str, type(None)) or type(end) not in (str, type(None)):
        print(*args, sep=sep, end=end, file=file, **more)
        return
    for x in args:
        if type(x) is not _Int and type(x) not in _PLAIN:
            str(x)                      # this can fail, or run code


def _drop(x, how=-1):
    if type(x) is not _Int and type(x) not in _PLAIN:
        format(x, '') if how == -1 else str(x) if how == 115 else repr(x)
    return ''


def _find(x, name, *other):
    """`getattr` and `hasattr`."""
    if type(x) is _Int and type(name) is str and name.startswith('_'):
        _now.stop('it reads `%s` of a number' % name)
    if type(name) is str and (name in _HIDDEN or name in _OPERATORS):
        _now.stop('it uses `%s`' % name)
    if name == 'register':
        _own(x)
    return getattr(x, name, *other)


def _has(x, name):
    try:
        _find(x, name)
    except AttributeError:
        return False
    return True


def _import(name, *names):
    """A file of the project runs when an import first needs it, as in Python."""
    if name not in _files:
        module = _files[name] = sys.modules[name] = types.ModuleType(name)
        module.__dict__.update(_HELP)
        try:
            exec(_codes[name], module.__dict__)
        except BaseException:
            del _files[name]
            raise
    module = _files[name]
    if not names:
        return module
    out = []
    for one in names:
        try:
            out.append(getattr(module, one))
        except AttributeError:
            raise ImportError('cannot import name %r from %r' % (one, name), name=name) from None
    return out[0] if len(out) == 1 else out


def _pick(func):
    """What a call of a built-in function does with unknown numbers; `func` itself when the name has another meaning here."""
    for known, model in _MODELS:
        if func is known:
            return model
    return func


def _as_value(func):
    """`type` and others that are not called at once: nobody knows what they get later."""
    if _pick(func) is not func:
        _now.stop('it uses `%s` as a value' % func.__name__)
    return func


def _here(x):
    """A name that a loop with asserts can leave without a value that the asserts tell."""
    if type(x) is _Gone:
        x == 0                          # stops
    return x


def _own(x):
    """An object that the code changes: all ways share the classes and modules of the library."""
    if type(x).__module__ in _files:
        return x
    if isinstance(x, types.ModuleType):
        good = any([x is module for module in _files.values()])
        _now.patched = True             # a function that a loop with asserts calls can be another one now
    elif isinstance(x, (type, types.FunctionType)):
        good = getattr(x, '__module__', None) in _files
    else:
        good = not any([x is y for name in _ALLOWED if name in sys.modules for y in vars(sys.modules[name]).values() if type(y) is type(x)])
    if not good:
        _now.stop('it changes `%s`' % getattr(x, '__name__', type(x).__name__))
    return x


def _put_in(x, name, value):
    setattr(_own(x), name, value)


def _take_out(x, name):
    delattr(_own(x), name)


_MODELS = [(type, _whole_type), (int, _whole_int), (print, _quiet), (getattr, _find), (hasattr, _has), (setattr, _put_in), (delattr, _take_out)]
_MODELED = frozenset([known.__name__ for known, _ in _MODELS])


def _is(a, b):
    if type(a) is _Gone or type(b) is _Gone:
        a == b                          # stops
    if a is b and type(a) is not _Int:
        return True
    if a is None or b is None or a is ... or b is ...:
        return False
    if isinstance(a, int) and isinstance(b, int) and type(a) is not bool and type(b) is not bool:
        _now.stop('it compares numbers with `is`')
    if type(a) is type(b) and type(a) in (str, float, bytes, tuple, frozenset):
        _now.stop('it compares values with `is`')
    return False


def _in(a, b):
    if type(a) is _Int:
        if type(b) is range:
            if b.step < 0:
                b = b[::-1]
            return len(b) > 0 and a >= b[0] and a <= b[-1] and (a - b[0]) % b.step == 0
        if type(b) in (set, frozenset, dict) and len(b) <= 16 and all([type(x) in _PLAIN or type(x) is tuple for x in b]):
            return any([a == x for x in b])
    return a in b


def _caught(error):
    """An unknown number can cause these errors where a usual number does not."""
    if isinstance(error, (TypeError, AttributeError, RecursionError, MemoryError)):
        _now.stop('it catches %s' % type(error).__name__)


def _test(test):
    try:
        return bool(test())
    except Exception as error:
        _now.stop('the condition of a loop gives %s' % type(error).__name__)


def _must(test, line, end=False):
    if not _test(test):
        _now.stop('the assert in line %d does not hold %s the loop' % (line, 'after one pass of' if end else 'before'))


def _assume(test):
    if not _test(test):
        raise _Stop


def _add_to(x):
    """`x += y` in a loop with asserts: `x` must be a value that `+=` does not change in place."""
    if _now.weak and type(x) is not _Int and type(x) not in _PLAIN and type(x) is not tuple:
        _now.stop('a loop with asserts changes an object')
    return x


def _harmless(x, deep=0):
    if type(x) is _Int or type(x) in _PLAIN or type(x) is range:
        return True
    if type(x) in (list, tuple, set, frozenset) and deep < 4:
        return all([_harmless(y, deep + 1) for y in x])
    return type(x) is dict and deep < 4 and all([_harmless(y, deep + 1) for y in x.values()])


def _loop(space, wide, names):
    """A loop with asserts begins: it must not see an object that can change when it is read."""
    _now.weak = True
    if _now.patched:
        _now.stop('it changes a module and has a loop with asserts')
    for name in names:
        found = space.get(name, wide.get(name)) if name in space or name in wide else None
        if type(found) is not _Gone and not _harmless(found):
            _now.stop('a loop with asserts uses `%s`, an object that can change' % name)


def _range(*ends):
    for x in ends:
        if type(x) not in (_Int, int, bool):
            _now.stop('a loop has a range that is not of whole numbers')


def _end():
    raise _Stop


def _any_state(space, name):
    """A number that a loop can have in `name` at the start of a pass: any number."""
    if name not in space:
        return _Gone(name)
    value = space[name]
    if type(value) is bool:
        return _now.number({(_now.unknown(0, 1),): 1}) == 1
    if type(value) is _Int or type(value) is int:
        return _make({(_now.unknown(),): 1})
    if type(value) is _Gone:
        return value
    _now.stop('a loop with asserts changes `%s`, which is not a whole number' % name)


def _kinds(space, names):
    return {name: type(space[name]) is bool for name in names if name in space and type(space[name]) in (bool, int, _Int)}


def _same_kinds(space, kinds):
    for name, truth in kinds.items():
        if name not in space or (type(space[name]) is bool) != truth or type(space[name]) not in (bool, int, _Int):
            _now.stop('a loop with asserts gives `%s` a value of another type' % name)


def _counter(start, stop, step):
    """The counter of `for x in range(start, stop, step)` at the start of any pass, or at the end."""
    passes = _make({(_now.unknown(0),): 1})
    at = start + step * passes
    if passes > 0 and not (at - step < stop if step > 0 else at - step > stop):
        raise _Stop
    return at


def _smaller(before, after=None):
    if before is None or not _test(lambda: before >= 0 and after() < before):
        _now.ends = False


class _Loops(ast.NodeTransformer):
    """Loops that start with `assert` become one pass from any state in which these hold: they
    must hold before the loop and again after the pass."""

    def __init__(self, pure, needs, bound):
        self.pure, self.needs, self.bound, self.count = pure, needs, bound, 0
        self.gone = set()               # names of the function that can be a `_Gone`
        self.shared = set()             # names of the function that others see too

    def visit_FunctionDef(self, node):
        self.gone = set()
        self.shared = {name for x in ast.walk(node) if isinstance(x, (ast.Global, ast.Nonlocal)) for name in x.names}
        node.body = self.block(node.body)
        if self.gone:
            node.body = [_Here(self.gone).visit(x) for x in node.body]
        return node

    def block(self, body):
        out = []
        for item in body:
            for field in ('body', 'orelse', 'finalbody'):
                inner = getattr(item, field, None)
                if isinstance(inner, list) and not isinstance(item, ast.ClassDef):
                    setattr(item, field, self.block(inner))
            for handler in getattr(item, 'handlers', ()):
                handler.body = self.block(handler.body)
            for case in getattr(item, 'cases', ()):
                case.body = self.block(case.body)
            made = self.loop(item) if isinstance(item, (ast.While, ast.For)) else None
            out += [item] if made is None else made
        return out

    def loop(self, node):
        rules = []
        for item in node.body:
            if not isinstance(item, ast.Assert):
                break
            rules.append(item)
        if not rules or node.orelse or not self.plain(node):
            return None
        rest = node.body[len(rules):] or [ast.Pass()]
        inside = []
        _stores(node, inside)
        if self.shared.intersection(inside):
            return None
        self.count += 1
        n = self.count
        text = ast.unparse
        names = []
        for part in rest:
            _stores(part, names)
        self.gone.update(names, [node.target.id] if isinstance(node, ast.For) else [])
        reads = {x.id for x in ast.walk(node) if isinstance(x, ast.Name)}
        for name in list(reads & self.pure):
            reads |= self.needs.get(name, set())
        lines = ['_ptl_loop(locals(), globals(), %r)' % (tuple(sorted(reads - self.pure)),)]
        counter = None
        if isinstance(node, ast.For):
            args = [text(a) for a in node.iter.args]
            counter = node.target.id
            names = [name for name in names if name != counter]
            first, last, step = ('0', args[0], '1') if len(args) == 1 else args if len(args) == 3 else (*args, '1')
            lines += ['_ptl_a%d, _ptl_z%d = %s, %s' % (n, n, first, last), '_ptl_range(_ptl_a%d, _ptl_z%d)' % (n, n),
                      '%s = _ptl_a%d' % (counter, n)]
            sure = '%s %s _ptl_z%d' % (counter, '<' if int(step) > 0 else '>', n)
        else:
            sure = text(node.test)
        lines += ['_ptl_must(lambda: %s, %d)' % (text(rule.test), rule.lineno) for rule in rules]
        lines.append('_ptl_k%d = _ptl_kinds(locals(), %r)' % (n, tuple(names)))
        for name in names:
            lines.append('%s = _ptl_any(locals(), %r)' % (name, name))
        if counter:
            lines.append('%s = _ptl_i%d = _ptl_counter(_ptl_a%d, _ptl_z%d, %s)' % (counter, n, n, n, step))
        lines += ['_ptl_assume(lambda: %s)' % text(rule.test) for rule in rules]
        size = None if counter else self.size(node.test)
        lines += ['_ptl_b%d = False' % n, 'if %s:' % sure, '    _ptl_m%d = %s' % (n, size or 0),
                  '    for _ptl_o%d in (0,):' % n, '        pass', '    if not _ptl_b%d:' % n]
        if counter:
            lines.append('        %s = _ptl_i%d + %s' % (counter, n, step))
        lines.append('        _ptl_same(locals(), _ptl_k%d)' % n)
        lines += ['        _ptl_must(lambda: %s, %d, True)' % (text(rule.test), rule.lineno) for rule in rules]
        if not counter:
            lines.append('        _ptl_smaller(_ptl_m%d, lambda: %s)' % (n, size) if size else '        _ptl_smaller(None)')
        lines += ['        _ptl_end()']
        if counter:
            lines += ['if not _ptl_b%d:' % n, '    %s = _ptl_gone(%r)' % (counter, counter)]
        made = ast.parse('\n'.join(lines)).body
        inside = [x for x in made if isinstance(x, ast.If)][0]
        inside.body[1].body = self.breaks(rest, n)
        return made

    def size(self, test):
        """A number that must become smaller with each pass, so that the loop ends."""
        while isinstance(test, ast.BoolOp) and isinstance(test.op, ast.And):
            test = test.values[0]
        if isinstance(test, ast.Compare) and len(test.ops) == 1:
            a, b = ast.unparse(test.left), ast.unparse(test.comparators[0])
            if isinstance(test.ops[0], (ast.Lt, ast.LtE)):
                return '(%s) - (%s)' % (b, a)
            if isinstance(test.ops[0], (ast.Gt, ast.GtE)):
                return '(%s) - (%s)' % (a, b)
            if isinstance(test.ops[0], ast.NotEq):
                return 'abs((%s) - (%s))' % (a, b)
        return 'abs(%s)' % ast.unparse(test) if isinstance(test, ast.Name) else None

    def breaks(self, body, n):
        out = []
        for item in body:
            if isinstance(item, ast.Break):
                out += ast.parse('_ptl_b%d = True' % n).body
            for field in ('orelse',) if isinstance(item, (ast.For, ast.While)) else ('body', 'orelse'):
                inner = getattr(item, field, None)
                if isinstance(inner, list):
                    setattr(item, field, self.breaks(inner, n))
            out.append(item)
        return out

    def plain(self, node):
        """Whether the loop changes only names that hold numbers."""
        if isinstance(node, ast.For):
            call = node.iter
            if not (isinstance(node.target, ast.Name) and isinstance(call, ast.Call) and isinstance(call.func, ast.Name)
                    and call.func.id == 'range' and 'range' not in self.bound and 1 <= len(call.args) <= 3 and not call.keywords):
                return False
            if len(call.args) == 3:
                step = ast.unparse(call.args[2])
                if step.lstrip('-').isdigit() is False or int(step) == 0:
                    return False
            return all([_simple(part, self.pure) for part in [*call.args, *node.body]])
        return _simple(node, self.pure)


def _simple(node, pure):
    for x in ast.walk(node):
        if isinstance(x, (ast.Yield, ast.YieldFrom, ast.Await, ast.Try, ast.With, ast.Delete, ast.Global, ast.Nonlocal,
                          ast.Import, ast.ImportFrom, ast.Lambda, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef, ast.AsyncFor,
                          ast.AsyncWith, ast.NamedExpr, ast.Match, ast.Attribute)) or type(x).__name__ == 'TryStar':
            return False
        if isinstance(x, ast.Subscript) and not isinstance(x.ctx, ast.Load):
            return False
        if isinstance(x, ast.Call) and not (isinstance(x.func, ast.Name) and x.func.id in pure):
            return False
        if isinstance(x, ast.keyword) and x.arg not in ('default', 'start') and not (isinstance(x.value, ast.Name) and x.value.id in pure) and (
                x.arg is None or x.arg == 'key'):
            return False
    return True


def _stores(node, names):
    """The names that a statement binds in its function: not those of a comprehension."""
    if isinstance(node, ast.comprehension):
        _stores(node.iter, names)
        return
    if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Store) and node.id not in names:
        names.append(node.id)
    for x in ast.iter_child_nodes(node):
        _stores(x, names)


class _Here(ast.NodeTransformer):
    def __init__(self, gone):
        self.gone = gone

    def visit_Name(self, node):
        if node.id in self.gone and isinstance(node.ctx, ast.Load):
            return ast.Call(ast.Name('_ptl_here', ast.Load()), [node], [])
        return node


class _Calls(ast.NodeTransformer):
    """`type(x)`, `int(x)`, `is` and `in` know the unknown numbers; `print` does nothing; files of the
    project come from `_ptl_import`."""

    def __init__(self, bound, silent, cut, files):
        self.silent, self.cut, self.bound, self.files = silent, cut, bound, files
        self.errors = frozenset([name for name in _ERRORS if name not in bound])

    def visit_Name(self, node):
        if node.id in _MODELED and node.id not in ('int', 'print') and isinstance(node.ctx, ast.Load):
            if node.id == 'type' and node.id not in self.bound:
                raise NotProved('it uses `type` as a value')
            return ast.Call(ast.Name('_ptl_value', ast.Load()), [node], [])
        return node

    def visit_Attribute(self, node):
        self.generic_visit(node)
        if not isinstance(node.ctx, ast.Load) or node.attr == 'register':
            node.value = ast.Call(ast.Name('_ptl_own', ast.Load()), [node.value], [])
        return node

    def visit_keyword(self, node):
        if node.arg == 'typed':
            raise NotProved('it uses a cache with `typed`')
        return self.generic_visit(node)

    def note(self, node):
        """An annotation: only the functions inside it get unknown numbers."""
        if node is None:
            return None
        for x in ast.walk(node):
            if isinstance(x, ast.Constant) and isinstance(x.value, str) and 'lambda' in x.value:
                raise NotProved('an annotation is a text with a `lambda`')
            for field, value in ast.iter_fields(x):
                if isinstance(value, ast.Lambda):
                    setattr(x, field, self.visit(value))
                elif isinstance(value, list):
                    value[:] = [self.visit(y) if isinstance(y, ast.Lambda) else y for y in value]
        return node

    def visit_arg(self, node):
        node.annotation = self.note(node.annotation)
        return node

    def visit_FunctionDef(self, node):
        node.returns, returns = None, self.note(node.returns)
        self.generic_visit(node)
        node.returns = returns
        return node

    def visit_AnnAssign(self, node):
        node.annotation, node.target = self.note(node.annotation), self.visit(node.target)
        if node.value is not None:
            node.value = self.visit(node.value)
        return node

    def visit_Call(self, node):
        name = node.func.id if isinstance(node.func, ast.Name) else ''
        if name in _MODELED and (name == 'print' or not node.keywords and not any([isinstance(x, ast.Starred) for x in node.args])
                                 and (len(node.args) == 1 if name in ('type', 'int') else len(node.args) > 1)):
            node.args, node.keywords = [self.visit(x) for x in node.args], [self.visit(x) for x in node.keywords]
            node.func = ast.Call(ast.Name('_ptl_pick', ast.Load()), [node.func], [])
            return node
        if name in ('isinstance', 'issubclass') and len(node.args) == 2 and isinstance(node.args[1], ast.Name) and node.args[1].id == 'type':
            node.args[0] = self.visit(node.args[0])
            return node
        return self.generic_visit(node)

    def visit_Compare(self, node):
        self.generic_visit(node)
        if len(node.ops) == 1:
            op, other = node.ops[0], node.comparators[0]
            single = [x for x in (node.left, other) if isinstance(x, ast.Constant) and (x.value is None or x.value is ...)] and not self.cut
            name = '_ptl_in' if isinstance(op, (ast.In, ast.NotIn)) else '_ptl_is' if isinstance(op, (ast.Is, ast.IsNot)) and not single else ''
            if name:
                call = ast.Call(ast.Name(name, ast.Load()), [node.left, other], [])
                return ast.UnaryOp(ast.Not(), call) if isinstance(op, (ast.NotIn, ast.IsNot)) else call
        return node

    def visit_ExceptHandler(self, node):
        self.generic_visit(node)
        node.body = ast.parse('_ptl_caught(_ptl_error())').body + node.body
        return node

    def visit_With(self, node):
        self.generic_visit(node)            # the end of a `with` can stop an error too
        made = ast.parse('try:\n    pass\nexcept BaseException:\n    _ptl_caught(_ptl_error())\n    raise').body[0]
        made.body = node.body
        node.body = [made]
        return node

    def visit_Import(self, node):
        out = []
        for a in node.names:
            if a.name in self.files:
                out += ast.parse('%s = _ptl_import(%r)' % (a.asname or a.name, a.name)).body
            else:
                out.append(ast.Import([a]))
        return out

    def visit_ImportFrom(self, node):
        if node.level or node.module not in self.files:
            return node
        return ast.parse('%s = _ptl_import(%r, %s)' % (', '.join([a.asname or a.name for a in node.names]), node.module,
                                                       ', '.join([repr(a.name) for a in node.names]))).body

    def visit_Raise(self, node):
        call = node.exc
        if self.silent and isinstance(call, ast.Call) and isinstance(call.func, ast.Name) and call.func.id in self.errors:
            for arg in call.args:           # nobody reads this text
                for part in arg.values if isinstance(arg, ast.JoinedStr) else ():
                    if isinstance(part, ast.FormattedValue) and part.format_spec is None:
                        part.value = ast.Call(ast.Name('_ptl_drop', ast.Load()), [part.value, ast.Constant(part.conversion)], [])
                        part.conversion = -1
        self.generic_visit(node)
        return node

    def visit_AugAssign(self, node):
        self.generic_visit(node)
        if self.cut and isinstance(node.target, ast.Name):
            old = ast.Call(ast.Name('_ptl_add', ast.Load()), [ast.Name(node.target.id, ast.Load())], [])
            return [ast.Expr(old), node]
        return node


_ERRORS = ('Exception ValueError TypeError KeyError IndexError LookupError RuntimeError ArithmeticError ZeroDivisionError '
           'OverflowError AssertionError NotImplementedError AttributeError').split()


def _inner_names(file):
    """The names that a function or a class of the file binds."""
    inner = set()
    for node in file.body:
        deep = isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
        for x in ast.walk(node):
            if isinstance(x, ast.arg):
                inner.add(x.arg)
            elif x is not node and isinstance(x, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                inner.add(x.name)
            elif isinstance(x, ast.Name) and isinstance(x.ctx, ast.Store) and deep:
                inner.add(x.id)
            elif isinstance(x, (ast.MatchAs, ast.MatchStar, ast.ExceptHandler)) and x.name:
                inner.add(x.name)
            elif isinstance(x, ast.MatchMapping) and x.rest:
                inner.add(x.rest)
            elif x is not node and isinstance(x, (ast.Import, ast.ImportFrom)):
                inner.update([(a.asname or a.name).split('.')[0] for a in x.names])
    return inner


class _Program(Reach):
    """The part of the project that one test uses, made ready for unknown numbers."""

    def __init__(self, module, name, read):
        super().__init__(read)
        self.module, self.name = module, name
        self.silent = True              # no code reads the text of an error
        file = self.file(module)
        if file is None:
            self.missing(module)
        if name not in file.binds:
            raise NotProved('it is not a function at the top of its file')
        self.reach([(module, name)])
        for name in self.inner_files():        # an error in them does not have to end the program
            for at, node in enumerate(self.files[name].body):
                for module, _, _ in imported(node) if isinstance(node, (ast.Import, ast.ImportFrom)) else ():
                    if module not in _ALLOWED and self.files.get(module) is None:
                        raise NotProved('it uses the module `%s`' % module)
        self.loops = self.rules = False
        self.codes = {}
        for cut in (False, True):
            self.codes[cut] = self.build(cut)

    def file(self, name):
        return None if name in _ALLOWED else super().file(name)

    def inner_files(self):
        """The files that an import inside a function or a `try` starts, with what they start."""
        found = [module for file in self.files.values() if file is not None for at in file.keep if not isinstance(file.body[at], (ast.Import, ast.ImportFrom))
                 for module, _, _ in imported(file.body[at]) if self.files.get(module) is not None]
        for name in found:
            found += [m for m in self.files[name].loads if self.files.get(m) is not None and m not in found]
        return found

    def missing(self, module):
        raise NotProved('the source of `%s` is not here' % module)

    def uses(self, module, name, todo):
        if module.startswith('.'):
            raise NotProved('it uses an import with a dot')
        if name == '*' and module not in _STARS:
            raise NotProved('it uses `from %s import *`' % module)
        if module in _ALLOWED:
            if name in ('is_', 'is_not', 'runtime_checkable'):
                raise NotProved('it uses `%s.%s`' % (module, name))
            return
        if name is None and '.' in module:
            raise NotProved('it uses the package `%s`' % module)
        if self.file(module) is None:
            raise NotProved('it uses the module `%s`' % module)
        todo.append((module, '*' if name is None else name))

    def look(self, file, node):
        lost = [used for used in names(node) if used in _REFUSED and used not in file.binds]
        if lost:
            raise NotProved(_REFUSED[lost[0]])
        for x in ast.walk(node):
            if isinstance(x, (ast.AsyncFunctionDef, ast.Await)):
                raise NotProved('it is async')
            if isinstance(x, ast.Try) and _jumps(x.finalbody):
                raise NotProved('it leaves a `finally` with `return`, `break` or `continue`')
            if isinstance(x, ast.Compare) and len(x.ops) > 1 and any([isinstance(op, (ast.Is, ast.IsNot)) for op in x.ops]):
                raise NotProved('it uses `is` in a chain')
            word = x.attr if isinstance(x, ast.Attribute) else x.value if isinstance(x, ast.Constant) and isinstance(x.value, str) else ''
            if word in _HIDDEN or word in _OPERATORS or word == 'runtime_checkable':
                raise NotProved('it uses `%s`' % word)
            if isinstance(x, ast.Call) and x.args:
                word = x.func.attr if isinstance(x.func, ast.Attribute) else x.func.id if isinstance(x.func, ast.Name) else ''
                if word in _MARKS or word == 'update_wrapper':
                    raise NotProved('it calls `%s`, which changes what it gets' % word)
                if word == 'lru_cache' and len(x.args) > 1:
                    raise NotProved('it uses a cache with `typed`')
            if type(x).__name__ == 'TryStar':
                raise NotProved('it uses `except*`')
            if isinstance(x, ast.ExceptHandler) and x.name:
                self.silent = False
            if isinstance(x, (ast.With, ast.AsyncWith)):
                self.silent = False

    def build(self, cut):
        out = {}
        files = {name for name, file in self.files.items() if file is not None}
        for file in self.files.values():
            if file is None:
                continue
            tree = ast.parse(self.read(file.name))
            body = []
            for at, node in enumerate(tree.body):
                if at in file.keep:
                    body.append(node)
                elif isinstance(node, (ast.Import, ast.ImportFrom)):        # nobody needs its names, but the file runs
                    body += [ast.parse('_ptl_import(%r)' % module).body[0] for module in dict.fromkeys([m for m, _, _ in imported(node)]) if module in files]
            # the text can be only what the test needs: then an import can have names that are not there
            lines = [node for node in body if not isinstance(node, (ast.Import, ast.ImportFrom))]
            used = {x.id for node in lines for x in ast.walk(node) if isinstance(x, ast.Name)}
            for at, node in enumerate(body):
                home = self.files.get(node.module) if isinstance(node, ast.ImportFrom) and not node.level else None
                if home is not None:
                    some = [a for a in node.names if a.name in home.binds or a.name == '*' or (a.asname or a.name) in used]
                    body[at] = ast.ImportFrom(node.module, some, 0) if some else ast.parse('_ptl_import(%r)' % node.module).body[0]
            tree.body = body
            inner = _inner_names(file)
            bound = set(file.binds) | inner
            if bound & {'locals', 'globals'} or any([name.startswith('_ptl_') for name in bound]):
                raise NotProved('it uses a name that the proof needs')
            simple = {node.name: node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name not in inner
                      and len(file.binds[node.name]) == 1 and not node.decorator_list
                      and all([isinstance(x, (ast.Constant, type(None))) for x in node.args.defaults + node.args.kw_defaults])}
            pure, needs = set(_PURE - bound), {}
            while True:                     # functions that only compute
                more = [name for name, node in simple.items() if name not in pure and _simple(ast.Module(node.body, []), pure)]
                if not more:
                    break
                for name in more:
                    needs[name] = {x.id for x in ast.walk(simple[name]) if isinstance(x, ast.Name) and isinstance(x.ctx, ast.Load)}
                    needs[name] -= {x.arg for x in ast.walk(simple[name]) if isinstance(x, ast.arg)}
                    for other in needs[name] & needs.keys() - {name}:
                        needs[name] |= needs[other]
                    pure.add(name)
            for x in ast.walk(tree):
                if isinstance(x, (ast.While, ast.For, ast.comprehension)):
                    self.loops = True
            if cut:
                loops = _Loops(pure, needs, bound)
                tree = loops.visit(tree)
                self.rules = self.rules or loops.count > 0
            tree = _Calls(bound, self.silent, cut, files).visit(tree)
            text = ast.unparse(tree)
            out[file.name] = compile(text, file.name + '.py', 'exec')
        return out

    def compare(self):
        """Whether the running program still has what its text says."""
        self.fresh(False)
        for name, module in _files.items():
            live = sys.modules.get(name)
            if live is None or live is module:
                live = self.live.get(name)
            if live is None:
                continue                # the program did not import it yet
            file, space, now = self.files[name], vars(module), vars(live)
            _lines[name] = _places(file.body)
            used = {x for at in file.keep for x in names(file.body[at])}
            for one in used | space.keys():
                if one.startswith('_ptl_') or one[:2] == '__' == one[-2:] or one not in space and one not in now:
                    continue
                if one not in space or one not in now or not _alike(space[one], now[one], set()):
                    raise NotProved('the program changed `%s` after its definition, or nobody can tell' % one)

    def fresh(self, cut):
        """The function that the test names, in new modules."""
        global _codes
        _codes = self.codes[cut]
        _files.clear()
        try:
            module = _import(self.module)
        except Exception as error:
            raise NotProved('the file does not run on its own: %s' % type(error).__name__)
        return module.__dict__[self.name]


_codes, _files = {}, {}         # of the program, and the modules of one way


_lines = {}                     # of a file: where each function is defined, by its full name


def _places(body, prefix='', out=None):
    out = {} if out is None else out
    todo = list(body)
    while todo:
        x = todo.pop()
        name = prefix + getattr(x, 'name', '<lambda>') if isinstance(x, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Lambda)) else None
        if name is None:
            todo += ast.iter_child_nodes(x)
            continue
        if isinstance(x, ast.ClassDef):
            _places(x.body, name + '.', out)
            todo += [*x.decorator_list, *x.bases]
            continue
        first = [d.lineno for d in getattr(x, 'decorator_list', ())]
        out.setdefault(name, []).append((min([x.lineno, *first]), x.lineno))
        _places(x.body if isinstance(x.body, list) else [x.body], name + '.<locals>.', out)
        todo += [*getattr(x, 'decorator_list', ()), x.args]
    return out


def _alike(a, b, seen):
    """Whether two objects, one of the running program and one of a new copy, are the same for the code. False: perhaps not."""
    if a is b or (id(a), id(b)) in seen:
        return True
    seen.add((id(a), id(b)))
    kind, other = type(a), type(b)
    if kind in _PLAIN:
        return kind is other and (a == b or a != a and b != b)
    if (kind.__module__, kind.__qualname__) != (other.__module__, other.__qualname__):
        return False
    if isinstance(a, types.ModuleType):
        return a.__name__ == b.__name__
    if isinstance(a, types.FunctionType):
        if (a.__module__, a.__qualname__) != (b.__module__, b.__qualname__):
            return False
        if a.__module__ in _files:      # the same place in the text is the same code; no place: `dataclass` made it from the fields
            places = _lines.get(a.__module__, {}).get(a.__qualname__, ())
            if places and (len(places) != 1 or not places[0][0] <= b.__code__.co_firstlineno <= places[0][1]):
                return False
        cells = [[c.cell_contents for c in f.__closure__ or ()] for f in (a, b)]
        return all([_alike(x, y, seen) for x, y in ((a.__defaults__, b.__defaults__), (a.__kwdefaults__, b.__kwdefaults__), cells, (vars(a), vars(b)))])
    if isinstance(a, types.MethodType):
        return _alike(a.__func__, b.__func__, seen) and _alike(a.__self__, b.__self__, seen)
    if isinstance(a, type):
        if a.__module__ not in _files or (a.__module__, a.__qualname__) != (b.__module__, b.__qualname__):
            return False
        mine, its = [{k: v for k, v in vars(x).items() if k not in ('__dict__', '__weakref__', '__doc__', '__firstlineno__', '__static_attributes__')} for x in (a, b)]
        return _alike(list(a.__bases__), list(b.__bases__), seen) and _alike(mine, its, seen)
    from enum import Enum
    if isinstance(a, Enum):
        return a.name == b.name and _alike(a.value, b.value, seen)
    if isinstance(a, (complex, bytes, BaseException)):
        return False
    for base, plain in (int, int.__index__), (str, str.__str__), (float, float.hex):
        if isinstance(a, base) and (kind.__module__ not in _files or plain(a) != plain(b)):
            return False
    parts = [(vars(a), vars(b))] if hasattr(a, '__dict__') else []
    if isinstance(a, (list, tuple, dict)):
        if len(a) != len(b):
            return False
        parts += [(x, y) for x, y in (zip([*a.keys(), *a.values()], [*b.keys(), *b.values()]) if isinstance(a, dict) else zip(a, b))]
        parts += [(getattr(a, name, None), getattr(b, name, None)) for name in ('default_factory', 'maxlen')]
    elif isinstance(a, (set, frozenset)):
        if not (len(a) == len(b) and all([type(x) in _PLAIN for x in a]) and a == b):
            return False
    elif kind.__name__ == 'partial':
        parts += [(a.func, b.func), (a.args, b.args), (a.keywords, b.keywords)]
    elif kind.__name__ == '_lru_cache_wrapper':
        parts += [(getattr(a, '__wrapped__', a), getattr(b, '__wrapped__', b)), (a.cache_parameters(), b.cache_parameters()), (tuple(a.cache_info()), tuple(b.cache_info()))]
    elif kind.__name__ == 'deque':
        parts += [(list(a), list(b)), (a.maxlen, b.maxlen)]
    elif kind.__module__ in _files or kind.__module__ in ('ptl_verify', 'typing', 'dataclasses', 'functools') and parts:
        slots = [name for k in kind.__mro__ for names in [k.__dict__.get('__slots__', ())] for name in ([names] if isinstance(names, str) else names)]
        parts += [(getattr(a, name, None), getattr(b, name, None)) for name in slots if name not in ('__dict__', '__weakref__')]
    else:
        return kind.__module__ == 'typing' and a == b or isinstance(a, (range, staticmethod, classmethod, property)) and _alike(
            *[[x.start, x.stop, x.step] if isinstance(x, range) else [x.fget, x.fset, x.fdel] if isinstance(x, property) else x.__func__ for x in (a, b)], seen)
    return all([_alike(x, y, seen) for x, y in parts])


def _jumps(body, loop=False):
    """Whether `return`, or a `break` or `continue` of a loop outside, is in some statements."""
    for x in body:
        if isinstance(x, ast.Return) or isinstance(x, (ast.Break, ast.Continue)) and not loop:
            return True
        if isinstance(x, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            continue
        inner = loop or isinstance(x, (ast.For, ast.While))
        for part in ('body', 'orelse', 'finalbody'):
            if _jumps(getattr(x, part, None) or (), inner if part == 'body' else loop):
                return True
        for part in [*getattr(x, 'handlers', ()), *getattr(x, 'cases', ())]:
            if _jumps(part.body, loop):
                return True
    return False


_HELP = {'_ptl_pick': _pick, '_ptl_value': _as_value, '_ptl_here': _here, '_ptl_own': _own, '_ptl_drop': _drop, '_ptl_is': _is, '_ptl_in': _in,
         '_ptl_caught': _caught, '_ptl_error': sys.exception, '_ptl_must': _must, '_ptl_assume': _assume, '_ptl_add': _add_to,
         '_ptl_loop': _loop, '_ptl_range': _range, '_ptl_end': _end, '_ptl_any': _any_state, '_ptl_counter': _counter,
         '_ptl_smaller': _smaller, '_ptl_gone': _Gone, '_ptl_kinds': _kinds, '_ptl_same': _same_kinds, '_ptl_import': _import}


# ---- all ways

class Result:
    """`proved`: no input fails. `length`: only for lists up to this length; `deep`: only for small values
    inside values. `ends`: the loops end. `tape`: an input that can fail. `why`: what stopped the proof."""

    def __init__(self, proved=False, why=None, length=None, deep=False, ends=True, tape=None, ways=0):
        self.proved, self.why, self.length, self.deep, self.ends, self.tape, self.ways = proved, why, length, deep, ends, tape, ways

    def __repr__(self):
        return 'Result(%s)' % ', '.join(['%s=%r' % item for item in vars(self).items()])


def _all_ways(program, case, cut, length, solver, most, real):
    global _now
    prefix, ways, cuts, ends = [], 0, [], True
    while True:
        ways += 1
        if ways > most:
            raise NotProved('there are more than %d ways through the code' % most)
        way = _now = _Way(prefix, solver, length)
        way.ends = True
        tape = _Tape(way)
        error = None
        try:
            error = case(program.fresh(cut)).run(tape)
        except _Stop:
            pass
        except NotProved:
            raise
        except BaseException as stop:
            if type(stop) is not _Discard:
                raise NotProved('it raises %s' % type(stop).__name__)
        if way.failed:
            raise NotProved(way.failed)
        if solver.steps < 0:
            raise NotProved('it needs too much work')
        if error is not None:
            answer, model = _possible(way.conditions, solver)
            if answer != 'no':
                return Result(why='it uses the text of a number' if way.text else 'the asserts at the start of a loop tell too little' if way.weak else
                              'it depends on a product that is too hard' if answer == 'maybe' else None,
                              tape=None if model is None else tape.usual(model), ways=ways)
        elif way.text:
            raise NotProved('it uses the text of a number')
        else:                           # the real code does the same with one input of this way
            answer, model = ('yes', way.model) if way.model is not None else _possible(way.conditions, solver)
            if model is not None:
                given = tape.usual(model)
                if (not way.weak or all([-LONG < n < LONG for n in given])) and real(given):
                    return Result(tape=given, ways=ways)
        cuts, ends = cuts + way.cuts, ends and way.ends
        taken = way.taken
        while taken and taken[-1][3] is None:
            taken.pop()
        if not taken:
            lengths = [n for n in cuts if n is not None]
            return Result(True, length=min(lengths) if lengths else None, deep=None in cuts, ends=ends, ways=ways)
        kind, p, answer, other, pick, _ = taken.pop()
        prefix = taken + [[kind, p, not answer, None, pick, other[1] if other[0] == 'yes' else None]]


def prove(module, name, case, read, effort=1.0, real=lambda tape: False, live=False):
    """Try to prove the test `name` of `module`. `case(func)` gives what `ptl_verify` runs, and
    `read(module)` the source of a file of the project, or None. A small `effort` gives up earlier.
    `real(tape)` tells whether the real code fails with a tape: each way tries one, so that an error in this
    file or in its idea of Python does not stay hidden. `live`: a running program asks, which can have changed its
    names since they were made."""
    global _now, _Discard
    from ptl_verify import _Discard
    known = dict(sys.modules)
    try:
        program = _Program(module, name, read)
        if live:
            program.live = known
            _now = _Way([], _Solver(STEPS), 1)
            program.compare()
        best = kept = None
        for cut in (True, False) if program.rules else (False,):
            for length in range(1, LENGTHS + 1):
                try:
                    result = _all_ways(program, case, cut, length, _Solver(int(STEPS * effort)), int(PATHS * effort), real)
                    if result.tape is None and result.why is None and not result.proved:
                        result.why = 'it needs too much work'
                except NotProved as stop:
                    result = Result(why=str(stop))
                if result.tape is not None and result.why is None:
                    return result           # an input that fails
                if kept is not None and not (result.proved and result.length is None and not result.deep):
                    break                   # better: "proved, if the loops end"
                if not result.proved:
                    # for a loop with asserts, the reason about its asserts helps most
                    if best is None or (not best.proved and result.tape is not None and not result.why):
                        best = result
                    break
                best = result
                if result.length is None and not result.deep:
                    if result.ends:
                        return result
                    break
            if best.proved:
                if best.ends:
                    break
                kept = best
        if program.loops and not program.rules and best.why and ('more than' in best.why or 'too m' in best.why):
            best.why += '; a loop can start with an `assert` that always holds there'
        return best
    except NotProved as stop:
        return Result(why=str(stop))
    except RecursionError:
        return Result(why='the code is too deep')
    finally:
        _now = None
        for name in list(sys.modules):
            if name not in known:
                del sys.modules[name]
        sys.modules.update(known)
