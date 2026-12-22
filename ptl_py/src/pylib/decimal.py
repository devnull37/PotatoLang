"""Decimal floating point arithmetic (General Decimal Arithmetic)."""
import collections
import math
import numbers
import re

ROUND_CEILING = "ROUND_CEILING"
ROUND_FLOOR = "ROUND_FLOOR"
ROUND_UP = "ROUND_UP"
ROUND_DOWN = "ROUND_DOWN"
ROUND_HALF_UP = "ROUND_HALF_UP"
ROUND_HALF_DOWN = "ROUND_HALF_DOWN"
ROUND_HALF_EVEN = "ROUND_HALF_EVEN"
ROUND_05UP = "ROUND_05UP"
_ROUNDINGS = (ROUND_CEILING, ROUND_FLOOR, ROUND_UP, ROUND_DOWN, ROUND_HALF_UP, ROUND_HALF_DOWN,
              ROUND_HALF_EVEN, ROUND_05UP)
_ROUNDING_ERROR = ("valid values for rounding are:\n  [ROUND_CEILING, ROUND_FLOOR, ROUND_UP, ROUND_DOWN,\n"
                   "   ROUND_HALF_UP, ROUND_HALF_DOWN, ROUND_HALF_EVEN,\n   ROUND_05UP]")

MAX_PREC = MAX_EMAX = 999999999999999999
MIN_EMIN = -999999999999999999
MIN_ETINY = MIN_EMIN - MAX_PREC + 1
HAVE_CONTEXTVAR = True
HAVE_THREADS = True

DecimalTuple = collections.namedtuple("DecimalTuple", "sign digits exponent")


class DecimalException(ArithmeticError):
    pass


class Clamped(DecimalException):
    pass


class InvalidOperation(DecimalException):
    pass


class ConversionSyntax(InvalidOperation):
    pass


class DivisionByZero(DecimalException, ZeroDivisionError):
    pass


class DivisionImpossible(InvalidOperation):
    pass


class DivisionUndefined(InvalidOperation, ZeroDivisionError):
    pass


class InvalidContext(InvalidOperation):
    pass


class Inexact(DecimalException):
    pass


class Rounded(DecimalException):
    pass


class Subnormal(DecimalException):
    pass


class Overflow(Inexact, Rounded):
    pass


class Underflow(Inexact, Rounded, Subnormal):
    pass


class FloatOperation(DecimalException, TypeError):
    pass


_SIGNALS = (InvalidOperation, FloatOperation, DivisionByZero, Overflow, Underflow, Subnormal, Inexact,
            Rounded, Clamped)
_REPR_ORDER = (Clamped, InvalidOperation, DivisionByZero, Inexact, FloatOperation, Overflow, Rounded,
               Subnormal, Underflow)
_CONDITIONS = (ConversionSyntax, DivisionImpossible, DivisionUndefined, InvalidContext)


_SIGNAL_ERROR = """valid values for signals are:
  [InvalidOperation, FloatOperation, DivisionByZero,
   Overflow, Underflow, Subnormal, Inexact, Rounded,
   Clamped]"""


class _SignalDict(dict):
    def __setitem__(self, key, value):
        if key not in _SIGNALS:
            raise KeyError(_SIGNAL_ERROR)
        dict.__setitem__(self, key, bool(value))

    def __delitem__(self, key):
        raise ValueError("signal keys cannot be deleted")

    def __repr__(self):
        return "{" + ", ".join(f"{k!r}:{v}" for k, v in self.items()) + "}"

    def copy(self):
        new = _SignalDict()
        new.update(self)
        return new


def _signal_dict(enabled):
    new = _SignalDict()
    for signal in _SIGNALS:
        dict.__setitem__(new, signal, False)
    if isinstance(enabled, dict):
        if len(enabled) != len(_SIGNALS):
            raise KeyError("invalid signal dict")
        for key, value in enabled.items():
            new[key] = value
    elif isinstance(enabled, (list, tuple)):
        for key in enabled:
            new[key] = True
    else:
        raise TypeError("argument must be a signal dict")
    return new


class Context:
    def __init__(self, prec=None, rounding=None, Emin=None, Emax=None, capitals=None, clamp=None,
                 flags=None, traps=None):
        base = DefaultContext
        self.prec = base.prec if prec is None else prec
        self.rounding = base.rounding if rounding is None else rounding
        self.Emin = base.Emin if Emin is None else Emin
        self.Emax = base.Emax if Emax is None else Emax
        self.capitals = base.capitals if capitals is None else capitals
        self.clamp = base.clamp if clamp is None else clamp
        self.flags = _signal_dict([] if flags is None else flags)
        self.traps = base.traps.copy() if traps is None else _signal_dict(traps)

    def __setattr__(self, name, value):
        if name in ("prec", "Emin", "Emax", "capitals", "clamp") and not isinstance(value, int):
            raise TypeError("an integer is required")
        if name == "prec":
            if not 1 <= value <= MAX_PREC:
                raise ValueError("valid range for prec is [1, MAX_PREC]")
            object.__setattr__(self, "_limit", 10 ** min(value, 100000))
        elif name == "rounding":
            if value not in _ROUNDINGS:
                raise TypeError(_ROUNDING_ERROR)
        elif name == "Emin":
            if not MIN_EMIN <= value <= 0:
                raise ValueError("valid range for Emin is [MIN_EMIN, 0]")
        elif name == "Emax":
            if not 0 <= value <= MAX_EMAX:
                raise ValueError("valid range for Emax is [0, MAX_EMAX]")
        elif name in ("capitals", "clamp"):
            if value not in (0, 1):
                raise ValueError(f"valid values for {name} are 0 or 1")
        elif name in ("flags", "traps"):
            if not isinstance(value, _SignalDict):
                if not isinstance(value, dict):
                    raise TypeError("argument must be a signal dict")
                value = _signal_dict(value)
        elif name != "_limit":
            raise AttributeError(f"'decimal.Context' object has no attribute '{name}'")
        object.__setattr__(self, name, value)

    def __delattr__(self, name):
        raise AttributeError("context attributes cannot be deleted")

    def copy(self):
        return Context(self.prec, self.rounding, self.Emin, self.Emax, self.capitals, self.clamp,
                       self.flags.copy(), self.traps.copy())

    __copy__ = copy

    def clear_flags(self):
        for signal in _SIGNALS:
            self.flags[signal] = False

    def clear_traps(self):
        for signal in _SIGNALS:
            self.traps[signal] = False

    def Etiny(self):
        return self.Emin - self.prec + 1

    def Etop(self):
        return self.Emax - self.prec + 1

    def __repr__(self):
        flags = ", ".join(s.__name__ for s in _REPR_ORDER if self.flags[s])
        traps = ", ".join(s.__name__ for s in _REPR_ORDER if self.traps[s])
        return (f"Context(prec={self.prec}, rounding={self.rounding}, Emin={self.Emin}, Emax={self.Emax}, "
                f"capitals={self.capitals}, clamp={self.clamp}, flags=[{flags}], traps=[{traps}])")

    def create_decimal(self, num="0"):
        if isinstance(num, str) and (num != num.strip() or "_" in num):
            return _signal(self, ConversionSyntax) or _nan()
        d = Decimal(num, self)
        if d._e in ("n", "N") and len(str(d._c or "")) > self.prec - self.clamp:
            return _signal(self, ConversionSyntax) or _nan()
        return d._fix(self)

    def create_decimal_from_float(self, f):
        return Decimal.from_float(f)._fix(self)

    def add(self, a, b):
        return _add(_exact(a), _exact(b), self)

    def subtract(self, a, b):
        return _subtract(_exact(a), _exact(b), self)

    def multiply(self, a, b):
        return _multiply(_exact(a), _exact(b), self)

    def divide(self, a, b):
        return _divide(_exact(a), _exact(b), self)

    def divide_int(self, a, b):
        return _floordiv(_exact(a), _exact(b), self)

    def remainder(self, a, b):
        return _modulo(_exact(a), _exact(b), self)

    def divmod(self, a, b):
        return _divmod(_exact(a), _exact(b), self)

    def power(self, a, b, modulo=None):
        return _exact(a).__pow__(_exact(b), modulo, self)

    def plus(self, a):
        return _exact(a).__pos__(self)

    def minus(self, a):
        return _exact(a).__neg__(self)

    def abs(self, a):
        return _exact(a).__abs__(self)

    def to_sci_string(self, a):
        return _exact(a)._string(False, self)

    def to_eng_string(self, a):
        return _exact(a)._string(True, self)


def _delegate(name):
    def method(self, a, *args):
        return getattr(_exact(a), name)(*args, context=self)

    method.__name__ = name
    return method


for _name in ("quantize", "sqrt", "exp", "ln", "log10", "logb", "normalize", "compare", "max", "min", "max_mag",
              "min_mag", "fma", "next_plus", "next_minus", "next_toward", "remainder_near", "scaleb",
              "to_integral_value", "to_integral_exact", "number_class", "is_normal", "is_subnormal",
              "compare_total", "compare_total_mag", "compare_signal", "same_quantum", "copy_sign"):
    setattr(Context, _name, _delegate(_name))
Context.to_integral = Context.to_integral_value


def _plain(name):
    def method(self, a):
        return getattr(_exact(a), name)()

    method.__name__ = name
    return method


for _name in ("is_nan", "is_qnan", "is_snan", "is_infinite", "is_finite", "is_zero", "is_signed", "is_canonical",
              "copy_abs", "copy_negate", "canonical"):
    setattr(Context, _name, _plain(_name))
Context.copy_decimal = lambda self, a: _exact(a)
Context.radix = lambda self: Decimal(10)


DefaultContext = None
_bootstrap = object.__new__(Context)
for _name, _value in (("prec", 28), ("rounding", ROUND_HALF_EVEN), ("Emin", -999999), ("Emax", 999999),
                      ("capitals", 1), ("clamp", 0), ("flags", _signal_dict([])),
                      ("traps", _signal_dict([InvalidOperation, DivisionByZero, Overflow]))):
    setattr(_bootstrap, _name, _value)
DefaultContext = _bootstrap
BasicContext = Context(prec=9, rounding=ROUND_HALF_UP,
                       traps=[Clamped, InvalidOperation, DivisionByZero, Overflow, Underflow])
ExtendedContext = Context(prec=9, rounding=ROUND_HALF_EVEN, traps=[])
_context = Context()


def getcontext():
    return _context


def setcontext(context):
    global _context
    if context is DefaultContext or context is BasicContext or context is ExtendedContext:
        context = context.copy()
        context.clear_flags()
    _context = context


class _ContextManager:
    def __init__(self, context):
        self.context = context

    def __enter__(self):
        self.saved = getcontext()
        setcontext(self.context)
        return self.context

    def __exit__(self, t, v, tb):
        setcontext(self.saved)


def localcontext(ctx=None, **kwargs):
    new = (getcontext() if ctx is None else ctx).copy()
    for name, value in kwargs.items():
        if name not in ("prec", "rounding", "Emin", "Emax", "capitals", "clamp", "flags", "traps"):
            raise TypeError(f"'{name}' is an invalid keyword argument for this function")
        if value is not None:
            setattr(new, name, value)
    return _ContextManager(new)


def _signal(context, *conditions):
    trapped = []
    for condition in conditions:
        signal = InvalidOperation if condition in _CONDITIONS else condition
        context.flags[signal] = True
        if context.traps[signal]:
            trapped.append((_SIGNALS.index(signal), condition))
    if trapped:
        trapped.sort(key=lambda item: item[0])
        raise _SIGNALS[trapped[0][0]]([condition for _, condition in trapped])


def _len(n):
    return len(str(n))


def _make(sign, coeff, exp):
    d = object.__new__(Decimal)
    d._s = sign
    d._c = coeff
    d._e = exp
    return d


def _nan():
    return _make(0, 0, "n")


def _inf(sign):
    return _make(sign, 0, "F")


def _invalid(context, condition=InvalidOperation):
    _signal(context, condition)
    return _nan()


def _round_up(q, r, unit, sign, rounding):
    """Whether to add one to quotient q when remainder r (0 < r < unit) is dropped."""
    if rounding == ROUND_HALF_EVEN:
        return 2 * r > unit or (2 * r == unit and q % 2 == 1)
    if rounding == ROUND_HALF_UP:
        return 2 * r >= unit
    if rounding == ROUND_DOWN:
        return False
    if rounding == ROUND_HALF_DOWN:
        return 2 * r > unit
    if rounding == ROUND_UP:
        return True
    if rounding == ROUND_CEILING:
        return not sign
    if rounding == ROUND_FLOOR:
        return bool(sign)
    return q % 10 in (0, 5)


def _drop(sign, coeff, count, rounding):
    """Remove `count` low digits; returns (quotient, inexact)."""
    count = min(count, _len(coeff) + 1)
    unit = 10 ** count
    q, r = divmod(coeff, unit)
    if not r:
        return q, False
    return q + _round_up(q, r, unit, sign, rounding), True


def _nans(context, a, b=None, c=None):
    """The result of an operation with a NaN operand, else None."""
    operands = [x for x in (a, b, c) if x is not None]
    for x in operands:
        if x._e == "N":
            _signal(context, InvalidOperation)
            return _make(x._s, x._c, "n")._fix(context)
    for x in operands:
        if x._e == "n":
            return x._fix(context)
    return None


def _convert(value):
    if isinstance(value, Decimal):
        return value
    if isinstance(value, int):
        return _make(1 if value < 0 else 0, abs(int(value)), 0)
    return NotImplemented


def _exact(value):
    result = _convert(value)
    if result is NotImplemented:
        raise TypeError(f"conversion from {type(value).__name__} to Decimal is not supported")
    return result


def _add(a, b, context):
    ae, be = a._e, b._e
    if type(ae) is not int or type(be) is not int:
        nan = _nans(context, a, b)
        if nan is not None:
            return nan
        if ae == "F":
            if be == "F" and a._s != b._s:
                return _invalid(context)
            return _inf(a._s)
        return _inf(b._s)
    ca, cb = a._c, b._c
    exp = min(ae, be)
    negative_zero = 1 if context.rounding == ROUND_FLOOR else 0
    if not ca or not cb:
        if not ca and not cb:
            sign = a._s & b._s
            if a._s != b._s:
                sign = negative_zero
            return _make(sign, 0, exp)._fix(context)
        other = b if not ca else a
        exp = max(exp, other._e - context.prec - 1)
        return other._rescale(exp, context.rounding)._fix(context)
    if ae != be:
        (hi, he, hs), (lo, le, ls) = ((ca, ae, a._s), (cb, be, b._s)) if ae > be else ((cb, be, b._s), (ca, ae, a._s))
        if he - le > context.prec:
            limit = he + min(-1, _len(hi) - context.prec - 2)
            if _len(lo) + le - 1 < limit:
                lo, le = 1, limit
        total = (-hi if hs else hi) * 10 ** (he - le) + (-lo if ls else lo)
        exp = le
    else:
        total = (-ca if a._s else ca) + (-cb if b._s else cb)
    if total > 0:
        return _make(0, total, exp)._fix(context)
    if total < 0:
        return _make(1, -total, exp)._fix(context)
    return _make(negative_zero, 0, exp)._fix(context)


def _subtract(a, b, context):
    if b._e != "n" and b._e != "N" and a._e != "n" and a._e != "N":
        b = _make(1 - b._s, b._c, b._e)
    return _add(a, b, context)


def _multiply(a, b, context):
    sign = a._s ^ b._s
    if type(a._e) is not int or type(b._e) is not int:
        nan = _nans(context, a, b)
        if nan is not None:
            return nan
        if not a or not b:
            return _invalid(context)
        return _inf(sign)
    return _make(sign, a._c * b._c, a._e + b._e)._fix(context)


def _divide(a, b, context):
    sign = a._s ^ b._s
    if type(a._e) is not int or type(b._e) is not int:
        nan = _nans(context, a, b)
        if nan is not None:
            return nan
        if a._e == "F":
            return _invalid(context) if b._e == "F" else _inf(sign)
        _signal(context, Clamped)
        return _make(sign, 0, context.Etiny())
    if not b._c:
        if not a._c:
            return _invalid(context, DivisionUndefined)
        _signal(context, DivisionByZero)
        return _inf(sign)
    exp = a._e - b._e
    if not a._c:
        return _make(sign, 0, exp)._fix(context)
    shift = _len(b._c) - _len(a._c) + context.prec + 1
    exp -= shift
    if shift >= 0:
        q, r = divmod(a._c * 10 ** shift, b._c)
    else:
        q, r = divmod(a._c, b._c * 10 ** -shift)
    if r:
        if q % 5 == 0:
            q += 1
    else:
        ideal = a._e - b._e
        while exp < ideal and q % 10 == 0:
            q //= 10
            exp += 1
    return _make(sign, q, exp)._fix(context)


def _int_divide(a, b, context):
    """Truncated quotient and remainder of finite a and nonzero b, or None if the quotient is too long."""
    sign = a._s ^ b._s
    ideal = a._e if b._e == "F" else min(a._e, b._e)
    diff = -2 if b._e == "F" else a.adjusted() - b.adjusted()
    if not a._c or diff <= -2:
        return _make(sign, 0, 0), a._rescale(ideal, context.rounding)
    if diff <= context.prec:
        q, r = divmod(a._c * 10 ** (a._e - ideal), b._c * 10 ** (b._e - ideal))
        if q < context._limit:
            return _make(sign, q, 0), _make(a._s, r, ideal)
    return None


def _floordiv(a, b, context):
    sign = a._s ^ b._s
    nan = _nans(context, a, b)
    if nan is not None:
        return nan
    if a._e == "F":
        return _invalid(context) if b._e == "F" else _inf(sign)
    if not b:
        if not a:
            return _invalid(context, DivisionUndefined)
        _signal(context, DivisionByZero)
        return _inf(sign)
    if b._e == "F":
        return _make(sign, 0, 0)
    result = _int_divide(a, b, context)
    if result is None:
        return _invalid(context, DivisionImpossible)
    return result[0]._fix(context)


def _modulo(a, b, context):
    nan = _nans(context, a, b)
    if nan is not None:
        return nan
    if a._e == "F":
        return _invalid(context)
    if not b:
        return _invalid(context, InvalidOperation if a else DivisionUndefined)
    result = _int_divide(a, b, context)
    if result is None:
        return _invalid(context, DivisionImpossible)
    return result[1]._fix(context)


def _divmod(a, b, context):
    sign = a._s ^ b._s
    nan = _nans(context, a, b)
    if nan is not None:
        return nan, nan
    if a._e == "F":
        if b._e == "F":
            _signal(context, InvalidOperation)
            return _nan(), _nan()
        return _inf(sign), _invalid(context)
    if not b:
        if not a:
            _signal(context, DivisionUndefined)
            return _nan(), _nan()
        _signal(context, InvalidOperation, DivisionByZero)
        return _inf(sign), _nan()
    result = _int_divide(a, b, context)
    if result is None:
        _signal(context, DivisionImpossible)
        return _nan(), _nan()
    quotient = result[0] if b._e == "F" else result[0]._fix(context)
    return quotient, result[1]._fix(context)


_log_cache = [0, 0, 0]


def _atanh(num, den, one):
    """atanh(num / den) scaled by `one`."""
    z = abs(num) * one // den
    z2 = z * z // one
    term = total = z
    k = 3
    while term:
        term = term * z2 // one
        total += term // k
        k += 2
    return -total if num < 0 else total


def _logs(p):
    """ln 2 and ln 10 scaled by 10**p."""
    if p > _log_cache[0]:
        q = p + 20
        one = 10 ** q
        ln2 = 2 * _atanh(1, 3, one)
        _log_cache[0] = q
        _log_cache[1] = ln2
        _log_cache[2] = 3 * ln2 + 2 * _atanh(1, 9, one)
    scale = 10 ** (_log_cache[0] - p)
    return _log_cache[1] // scale, _log_cache[2] // scale


def _trim(y, digits, exp):
    """Cut a signed scaled integer down to about `digits` digits."""
    extra = _len(abs(y)) - digits
    if extra > 0:
        y = y // 10 ** extra if y >= 0 else -(-y // 10 ** extra)
        exp += extra
    return y, exp


def _ln(c, e, p):
    """ln(c * 10**e) != 0 as (y, exp): y has about p+2 digits and is off by at most 2."""
    length = _len(c)
    k = length - 1 + e
    d = 10 ** (length - 1)
    if k == -1 and c >= 9 * d:
        k, d = 0, d * 10
    j = 0
    while 5 * c > 7 * d:
        d *= 2
        j += 1
    q = p + 12 + _len(abs(k))
    if not k and not j:
        q += max(0, _len(d) - _len(abs(c - d)))
    one = 10 ** q
    ln2, ln10 = _logs(q)
    y = 2 * _atanh(c - d, c + d, one) + j * ln2 + k * ln10
    return _trim(y, p + 2, -q)


def _exp(c, e, p):
    """exp(c * 10**e) as (y, exp): y has about p+2 digits and is off by at most 2."""
    q = p + 12
    wide = q + max(0, _len(abs(c)) + e) + 5
    shift = e + wide
    x = c * 10 ** shift if shift >= 0 else c // 10 ** -shift
    ln10 = _logs(wide)[1]
    n = x // ln10
    r = (x - n * ln10) // 10 ** (wide - q)
    halvings = 2 * math.isqrt(q) + 2
    one = 10 ** q << halvings
    term = total = one
    k = 1
    while term:
        term = term * r // one // k
        total += term
        k += 1
    for _ in range(halvings):
        total = total * total // one
    return _trim(total >> halvings, p + 2, n - q)


def _to_digits(sign, c, e, prec, rounding):
    """Round a coefficient to exactly `prec` digits."""
    extra = _len(c) - prec
    if extra > 0:
        c = _drop(sign, c, extra, rounding)[0]
        e += extra
        if _len(c) > prec:
            c //= 10
            e += 1
    elif extra < 0:
        c *= 10 ** -extra
        e += extra
    return c, e


def _fix_with(value, context, rounding):
    saved = context.rounding
    context.rounding = rounding
    try:
        return value._fix(context)
    finally:
        context.rounding = saved


def _round_at(sign, y, e, prec, rounding, etiny):
    """Round y * 10**e to `prec` digits, or fewer if the exponent would fall below etiny."""
    exp = max(e + _len(y) - prec, etiny)
    if exp <= e:
        return y * 10 ** (e - exp), exp
    q = _drop(sign, y, exp - e, rounding)[0]
    if _len(q) > prec:
        q //= 10
        exp += 1
    return q, exp


def _correctly_rounded(approximate, context, rounding):
    """Round an irrational value: raise the working precision until its error bound cannot matter."""
    prec, etiny = context.prec, context.Etiny()
    guard = 12
    while True:
        y, e = approximate(prec + guard)
        sign = 1 if y < 0 else 0
        y = abs(y)
        result = _round_at(sign, y - 10, e, prec, rounding, etiny)
        if result == _round_at(sign, y + 10, e, prec, rounding, etiny):
            break
        if guard >= 90:
            near, exp = _round_at(sign, y, e, prec + 60, ROUND_HALF_EVEN, etiny)
            result = _round_at(sign, near, exp, prec, rounding, etiny)
            break
        guard *= 2
    value = _make(sign, result[0], result[1])
    if e + _len(y) - 1 < context.Emin:
        signals = [Subnormal, Underflow, Inexact, Rounded]
        if not value._c:
            signals.append(Clamped)
        _signal(context, *signals)
        return value
    if value.adjusted() > context.Emax:
        return _fix_with(value, context, rounding)
    _signal(context, Inexact, Rounded)
    return value._fix(context)


def _integral(d):
    """The int value of an integral finite Decimal, else None."""
    if d._e >= 0:
        value = d._c * 10 ** d._e
    else:
        if -d._e >= _len(d._c) and d._c:
            return None
        value, rest = divmod(d._c, 10 ** -d._e)
        if rest:
            return None
    return -value if d._s else value


def _integer_power(a, b, sign, context):
    """a ** b for integral b: repeated squaring with a few guard digits (matches libmpdec's last digit)."""
    n = b._c * 10 ** b._e if b._e >= 0 else b._c // 10 ** -b._e
    work = context.copy()
    work.clear_traps()
    work.clear_flags()
    work.clamp = 0
    work.prec = context.prec + _len(n) + 2 + b._s
    work.rounding = ROUND_HALF_EVEN
    base = _divide(_make(0, 1, 0), a, work) if b._s else a
    result = base
    for bit in bin(n)[3:]:
        result = _multiply(result, result, work)
        if bit == "1":
            result = _multiply(result, base, work)
    work.prec = context.prec
    work.rounding = context.rounding
    one = a._e <= 0 and _len(a._c) == 1 - a._e and a._c == 10 ** -a._e
    work.clamp = 0 if one else context.clamp  # libmpdec does not clamp powers of +-1
    if result._e == "F" or work.flags[Overflow]:
        result = _make(sign, 1, context.Emax + 1)
    result = _make(sign, result._c, result._e)._fix(work)
    _signal(context, *[s for s in _SIGNALS if work.flags[s]])
    return result


def _bound_power(a, b, context):
    """1 or -1 if a ** b is certainly too large or too small for the context (0 < a != 1), else 0."""
    size = a.adjusted()
    above = size >= 0
    if size >= 1:
        low = _len(size) - 1
    elif size <= -2:
        low = _len(-size - 1) - 1
    elif above:
        low = _make(0, a._c - 10 ** -a._e, a._e).adjusted() - 2
    else:
        low = _make(0, 10 ** -a._e - a._c, a._e).adjusted() - 1
    grows = above != bool(b._s)
    limit = context.Emax if grows else context.Etiny()
    if low + b.adjusted() >= _len(abs(limit)) + 1:
        return 1 if grows else -1
    return 0


def _power(a, b, context):
    nan = _nans(context, a, b)
    if nan is not None:
        return nan
    if not b:
        if not a:
            return _invalid(context)
        return _make(0, 1, 0)
    integral = b._e != "F" and (b._e >= 0 or (-b._e < _len(b._c) and b._c % 10 ** -b._e == 0))
    odd = integral and b._e <= 0 and (b._c // 10 ** -b._e) % 2 == 1
    sign = 0
    if a._s:
        if integral:
            sign = 1 if odd else 0
        elif a:
            return _invalid(context)
        a = _make(0, a._c, a._e)
    if not a:
        return _inf(sign) if b._s else _make(sign, 0, 0)
    if a._e == "F":
        return _make(sign, 0, 0) if b._s else _inf(sign)
    one = a.adjusted() == 0 and _compare(a, _make(0, 1, 0)) == 0
    if b._e == "F":
        if one:
            _signal(context, Inexact, Rounded)
            return _make(sign, 10 ** (context.prec - 1), 1 - context.prec)
        if (_compare(a, _make(0, 1, 0)) > 0) != bool(b._s):
            return _inf(sign)
        return _make(sign, 0, 0)
    if integral and a._c == 1 and a._e == 0:
        return _make(sign, 1, 0)
    bound = 0 if one else _bound_power(a, b, context)
    if bound:
        return _make(sign, 1, context.Emax + 1 if bound > 0 else context.Etiny() - 2)._fix(context)
    if integral and b.adjusted() <= 1000:
        return _integer_power(a, b, sign, context)
    if one:
        _signal(context, Inexact, Rounded)
        return _make(sign, 10 ** (context.prec - 1), 1 - context.prec)
    # as libmpdec: exp(y * ln x) with 23 spare digits, every step correctly rounded, so ties round alike
    work = context.copy()
    work.clear_traps()
    work.clear_flags()
    work.prec = max(_len(a._c), context.prec) + 23
    work.Emax, work.Emin, work.clamp = MAX_EMAX, MIN_EMIN, 0
    work.rounding = ROUND_HALF_EVEN
    value = _multiply(a.ln(work), b, work).exp(work)
    work.prec, work.Emax, work.Emin = context.prec, context.Emax, context.Emin
    work.rounding, work.clamp = context.rounding, context.clamp
    work.clear_flags()
    result = _make(sign, value._c, value._e)._fix(work)
    work.flags[Inexact] = work.flags[Rounded] = True
    _signal(context, *[s for s in _SIGNALS if work.flags[s]])
    return result


def _power_modulo(a, b, m, context):
    nan = _nans(context, a, b, m)
    if nan is not None:
        return nan
    if "F" in (a._e, b._e, m._e):
        return _invalid(context)
    base, exponent, modulus = _integral(a), _integral(b), _integral(m)
    if base is None or exponent is None or modulus is None:
        return _invalid(context)
    if exponent < 0 or not modulus or (not exponent and not base) or _len(abs(modulus)) > context.prec:
        return _invalid(context)
    sign = a._s if exponent % 2 else 0
    return _make(sign, pow(abs(base), exponent, abs(modulus)), 0)


def _compare(a, b):
    """-1, 0 or 1 for operands that are not NaNs."""
    if a._e == "F" or b._e == "F":
        x = (-1 if a._s else 1) if a._e == "F" else 0
        y = (-1 if b._s else 1) if b._e == "F" else 0
        return (x > y) - (x < y)
    if not a._c:
        if not b._c:
            return 0
        return 1 if b._s else -1
    if not b._c or a._s != b._s:
        return -1 if a._s else 1
    diff = a.adjusted() - b.adjusted()
    if diff:
        result = 1 if diff > 0 else -1
    else:
        low = min(a._e, b._e)
        x, y = a._c * 10 ** (a._e - low), b._c * 10 ** (b._e - low)
        result = (x > y) - (x < y)
    return -result if a._s else result


_LITERAL = r"([+-])?(?:(?=\.?\d)(\d*)(?:\.(\d*))?(?:e([+-]?\d+))?|(inf(?:inity)?)|(s)?nan(\d*))"


def _operator(function, reverse=False):
    def method(self, other, context=None):
        if not isinstance(other, Decimal):
            other = _convert(other)
            if other is NotImplemented:
                return other
        if reverse:
            return function(other, self, context or _context)
        return function(self, other, context or _context)

    return method


def _comparison(accept):
    def method(self, other, context=None):
        pair = self._comparand(other, False, context or _context)
        if pair is NotImplemented:
            return pair
        a, b = pair
        if type(a._e) is str and a._e != "F" or type(b._e) is str and b._e != "F":
            _signal(context or _context, InvalidOperation)
            return False
        return accept(_compare(a, b))

    return method


class Decimal:
    def __new__(cls, value="0", context=None):
        self = object.__new__(cls)
        if isinstance(value, str):
            m = re.fullmatch(_LITERAL, value.strip().replace("_", ""), re.IGNORECASE)
            self._s, self._c, self._e = 0, 0, "n"
            if m is None:
                _signal(context or _context, ConversionSyntax)
                return self
            sign, whole, frac, exp, inf, signaling, payload = m.groups()
            self._s = 1 if sign == "-" else 0
            if whole is not None:
                frac = frac or ""
                self._c = int((whole + frac) or "0")
                self._e = int(exp or "0") - len(frac)
                if not -2 * MAX_EMAX <= self._e <= MAX_EMAX:
                    self._s, self._c, self._e = 0, 0, "n"
                    _signal(context or _context, InvalidOperation)
            elif inf:
                self._e = "F"
            else:
                self._c = int(payload or "0")
                self._e = "N" if signaling else "n"
        elif isinstance(value, int):
            self._s, self._c, self._e = (1 if value < 0 else 0), abs(int(value)), 0
        elif isinstance(value, Decimal):
            self._s, self._c, self._e = value._s, value._c, value._e
        elif isinstance(value, float):
            _signal(context or _context, FloatOperation)
            other = Decimal.from_float(value)
            self._s, self._c, self._e = other._s, other._c, other._e
        elif isinstance(value, (tuple, list)):
            self._from_tuple(value)
        else:
            raise TypeError(f"conversion from {type(value).__name__} to Decimal is not supported")
        return self

    def _from_tuple(self, value):
        if len(value) != 3:
            raise ValueError("argument must be a sequence of length 3")
        sign, digits, exp = value
        if not isinstance(sign, int) or sign not in (0, 1):
            raise ValueError("sign must be an integer with the value 0 or 1")
        if not isinstance(digits, (tuple, list)):
            raise ValueError("coefficient must be a tuple of digits")
        coeff = 0
        for digit in digits:
            if not isinstance(digit, int) or not 0 <= digit <= 9:
                raise ValueError("coefficient must be a tuple of digits")
            coeff = coeff * 10 + digit
        if isinstance(exp, str):
            if exp not in ("F", "n", "N"):
                raise ValueError("string argument in the third position must be 'F', 'n' or 'N'")
            if exp == "F":
                coeff = 0
        elif not isinstance(exp, int):
            raise ValueError("exponent must be an integer")
        self._s, self._c, self._e = sign, coeff, exp

    @classmethod
    def from_float(cls, f):
        if isinstance(f, int):
            return cls(f)
        if not isinstance(f, float):
            raise TypeError("argument must be int or float")
        sign = 1 if math.copysign(1.0, f) < 0 else 0
        if f != f:
            result = _make(sign, 0, "n")
        elif f in (float("inf"), float("-inf")):
            result = _inf(sign)
        else:
            n, d = abs(f).as_integer_ratio()
            k = d.bit_length() - 1
            result = _make(sign, n * 5 ** k, -k)
        return result if cls is Decimal else cls(result)

    def _fix(self, context):
        """Round to the context precision and apply its exponent limits."""
        exp = self._e
        if type(exp) is int:
            if context.Emin <= exp <= context.Emax - context.prec + 1 and self._c < context._limit:
                return self
        else:
            limit = context.prec - context.clamp
            if exp != "F" and self._c and _len(self._c) > limit:
                return _make(self._s, self._c % 10 ** limit, exp)
            return self
        sign, coeff, prec = self._s, self._c, context.prec
        etiny = context.Emin - prec + 1
        etop = context.Emax - prec + 1
        if not coeff:
            new = min(max(exp, etiny), etop if context.clamp else context.Emax)
            if new == exp:
                return self
            _signal(context, Clamped)
            return _make(sign, 0, new)
        length = _len(coeff)
        low = exp + length - prec
        if low > etop:
            return self._overflow(context)
        subnormal = low < etiny
        if subnormal:
            low = etiny
        if exp < low:
            coeff, inexact = _drop(sign, coeff, low - exp, context.rounding)
            if _len(coeff) > prec:
                coeff //= 10
                low += 1
                if low > etop:
                    return self._overflow(context)
            signals = [Rounded]
            if inexact:
                signals.append(Inexact)
            if subnormal:
                signals.append(Subnormal)
                if inexact:
                    signals.append(Underflow)
                if not coeff:
                    signals.append(Clamped)
            _signal(context, *signals)
            return _make(sign, coeff, low)
        if subnormal:
            _signal(context, Subnormal)
        if context.clamp and exp > etop:
            _signal(context, Clamped)
            return _make(sign, coeff * 10 ** (exp - etop), etop)
        return self

    def _overflow(self, context):
        _signal(context, Overflow, Inexact, Rounded)
        rounding = context.rounding
        if rounding in (ROUND_HALF_UP, ROUND_HALF_EVEN, ROUND_HALF_DOWN, ROUND_UP) or rounding == (
                ROUND_FLOOR if self._s else ROUND_CEILING):
            return _inf(self._s)
        return _make(self._s, context._limit - 1, context.Emax - context.prec + 1)

    def _rescale(self, exp, rounding):
        """Same value with exponent `exp`, rounding if digits are lost."""
        if type(self._e) is not int:
            return self
        if not self._c:
            return _make(self._s, 0, exp)
        if self._e >= exp:
            return _make(self._s, self._c * 10 ** (self._e - exp), exp)
        return _make(self._s, _drop(self._s, self._c, exp - self._e, rounding)[0], exp)

    __add__ = _operator(_add)
    __radd__ = _operator(_add, True)
    __sub__ = _operator(_subtract)
    __rsub__ = _operator(_subtract, True)
    __mul__ = _operator(_multiply)
    __rmul__ = _operator(_multiply, True)
    __truediv__ = _operator(_divide)
    __rtruediv__ = _operator(_divide, True)
    __floordiv__ = _operator(_floordiv)
    __rfloordiv__ = _operator(_floordiv, True)
    __mod__ = _operator(_modulo)
    __rmod__ = _operator(_modulo, True)
    __divmod__ = _operator(_divmod)
    __rdivmod__ = _operator(_divmod, True)

    def __pow__(self, other, modulo=None, context=None):
        other = _convert(other)
        if other is NotImplemented:
            return other
        if modulo is None:
            return _power(self, other, context or _context)
        modulo = _convert(modulo)
        if modulo is NotImplemented:
            return modulo
        return _power_modulo(self, other, modulo, context or _context)

    def __rpow__(self, other, modulo=None, context=None):
        other = _convert(other)
        if other is NotImplemented:
            return other
        return other.__pow__(self, modulo, context)

    def __neg__(self, context=None):
        context = context or _context
        if self._e == "n" or self._e == "N":
            return _nans(context, self)
        if not self._c and self._e != "F" and context.rounding != ROUND_FLOOR:
            return _make(0, 0, self._e)._fix(context)
        return _make(1 - self._s, self._c, self._e)._fix(context)

    def __pos__(self, context=None):
        context = context or _context
        if self._e == "n" or self._e == "N":
            return _nans(context, self)
        if not self._c and self._e != "F" and context.rounding != ROUND_FLOOR:
            return _make(0, 0, self._e)._fix(context)
        return self._fix(context)

    def __abs__(self, context=None):
        context = context or _context
        if self._e == "n" or self._e == "N":
            return _nans(context, self)
        return _make(0, self._c, self._e)._fix(context)

    def _comparand(self, other, equality, context):
        if isinstance(other, Decimal):
            return self, other
        if isinstance(other, int):
            return self, _convert(other)
        if type(other) is complex:  # not isinstance: the sandbox has no complex type
            if not equality or other.imag:
                return NotImplemented
            other = other.real
        if isinstance(other, float):
            if equality:
                context.flags[FloatOperation] = True
            else:
                _signal(context, FloatOperation)
            return self, Decimal.from_float(other)
        if hasattr(other, "numerator") and hasattr(other, "denominator"):
            left = self if type(self._e) is str else _make(self._s, self._c * other.denominator, self._e)
            return left, _convert(other.numerator)
        return NotImplemented

    def __eq__(self, other, context=None):
        pair = self._comparand(other, True, context or _context)
        if pair is NotImplemented:
            return pair
        a, b = pair
        if a._e in ("n", "N") or b._e in ("n", "N"):
            if a._e == "N" or b._e == "N":
                _signal(context or _context, InvalidOperation)
            return False
        return _compare(a, b) == 0

    __lt__ = _comparison(lambda c: c < 0)
    __le__ = _comparison(lambda c: c <= 0)
    __gt__ = _comparison(lambda c: c > 0)
    __ge__ = _comparison(lambda c: c >= 0)

    def __hash__(self):
        exp = self._e
        if exp == "F":
            return hash(float("-inf" if self._s else "inf"))
        if exp == "n":
            return object.__hash__(self)
        if exp == "N":
            raise TypeError("Cannot hash a signaling NaN value")
        modulus = 2 ** 61 - 1
        if -400 < exp < 400:
            n, d = self.as_integer_ratio()
            if d == 1:
                return hash(n)
            if _len(self._c) <= 40:
                f = float(self)
                if f.as_integer_ratio() == (n, d):
                    return hash(f)
        ten = 10 if exp >= 0 else pow(10, modulus - 2, modulus)
        result = self._c % modulus * pow(ten, abs(exp), modulus) % modulus
        if self._s:
            result = -result
        return -2 if result == -1 else result

    def __bool__(self):
        return self._c != 0 or type(self._e) is str

    def __int__(self):
        if self._e == "F":
            raise OverflowError("cannot convert Infinity to integer")
        if type(self._e) is str:
            raise ValueError("cannot convert NaN to integer")
        value = self._c * 10 ** self._e if self._e >= 0 else self._c // 10 ** -self._e
        return -value if self._s else value

    __trunc__ = __int__

    def __float__(self):
        if self._e == "N":
            raise ValueError("cannot convert signaling NaN to float")
        if self._e == "n":
            return float("-nan" if self._s else "nan")
        return float(str(self))

    def __complex__(self):
        return complex(float(self))

    def __floor__(self):
        return self._to_int(ROUND_FLOOR)

    def __ceil__(self):
        return self._to_int(ROUND_CEILING)

    def _to_int(self, rounding):
        if type(self._e) is str:
            return int(self)
        return int(self._rescale(0, rounding) if self._e < 0 else self)

    def __round__(self, ndigits=None):
        if ndigits is None:
            return self._to_int(ROUND_HALF_EVEN)
        if not isinstance(ndigits, int):
            raise TypeError("optional arg must be an integer")
        return self.quantize(_make(0, 1, -ndigits))

    def as_integer_ratio(self):
        if self._e == "F":
            raise OverflowError("cannot convert Infinity to integer ratio")
        if type(self._e) is str:
            raise ValueError("cannot convert NaN to integer ratio")
        n = -self._c if self._s else self._c
        if self._e >= 0:
            return n * 10 ** self._e, 1
        d = 10 ** -self._e
        g = math.gcd(n, d)
        return n // g, d // g

    def as_tuple(self):
        if self._e == "F":
            digits = (0,)
        elif not self._c and type(self._e) is str:
            digits = ()
        else:
            digits = tuple(map(int, str(self._c)))
        return DecimalTuple(self._s, digits, self._e)

    def adjusted(self):
        if type(self._e) is str:
            return 0
        return self._e + _len(self._c) - 1

    def _string(self, engineering, context):
        sign = "-" if self._s else ""
        if type(self._e) is str:
            if self._e == "F":
                return sign + "Infinity"
            return sign + ("sNaN" if self._e == "N" else "NaN") + (str(self._c) if self._c else "")
        digits = str(self._c)
        left = self._e + len(digits)
        if self._e <= 0 and left > -6:
            point = left
        elif not engineering:
            point = 1
        elif not self._c:
            point = (left + 1) % 3 - 1
        else:
            point = (left - 1) % 3 + 1
        if point <= 0:
            text = "0." + "0" * -point + digits
        elif point >= len(digits):
            text = digits + "0" * (point - len(digits))
        else:
            text = digits[:point] + "." + digits[point:]
        if left != point:
            text += ("E" if context.capitals else "e") + "%+d" % (left - point)
        return sign + text

    def __str__(self):
        return self._string(False, _context)

    def __repr__(self):
        return f"Decimal('{self._string(False, DefaultContext)}')"

    def to_eng_string(self, context=None):
        return self._string(True, context or _context)

    def __reduce__(self):
        return type(self), (str(self),)

    def __copy__(self):
        return self

    def __deepcopy__(self, memo):
        return self

    def __format__(self, spec, context=None):
        context = context or _context
        m = re.fullmatch(r"(?:([\s\S])?([<>=^]))?([-+ ]?)(z?)(#?)(0?)([0-9]*)(,?)(?:\.([0-9]+))?([eEfFgGn%]?)", spec)
        if m is None or (m.group(6) and m.group(2)) or (m.group(8) and m.group(10) == "n"):
            raise ValueError("invalid format string")
        fill, align, sign, no_neg_zero, alt, zero, width, sep, precision, kind = m.groups()
        width = int(width or "0")
        fill = fill or " "
        align = align or ">"
        precision = None if precision is None else int(precision)
        if type(self._e) is str:
            body = self.copy_abs()._string(False, context)
            if kind == "%":
                body += "%"
            return _pad("-" if self._s else ("" if sign == "-" else sign), body, fill, align, width)
        value = self
        if kind == "%":
            value = _make(value._s, value._c, value._e + 2)
        if precision is not None:
            if kind in ("e", "E"):
                if _len(value._c) > precision + 1:
                    value = value._round_digits(precision + 1, context.rounding)
                elif value._c:
                    pad = precision + 1 - _len(value._c)
                    value = _make(value._s, value._c * 10 ** pad, value._e - pad)
            elif kind in ("f", "F", "%"):
                value = value._rescale(-precision, context.rounding)
            elif _len(value._c) > max(precision, 1):
                value = value._round_digits(max(precision, 1), context.rounding)
        if kind in ("f", "F", "%") and not value._c and value._e > 0:
            value = _make(value._s, 0, 0)
        digits = str(value._c)
        left = value._e + len(digits)
        if kind in ("e", "E"):
            point = 1
            if not value._c and precision is not None:
                point = 1 - precision
        elif kind in ("f", "F", "%") or (value._e <= 0 and left > -6):
            point = left
        else:
            point = 1
        if point <= 0:
            whole, frac = "0", "0" * -point + digits
        else:
            whole = (digits + "0" * (point - len(digits)))[:point]
            frac = digits[point:]
        tail = "." + frac if frac or alt else ""
        if kind in ("e", "E") or (kind not in ("f", "F", "%") and left != point):
            letter = kind if kind in ("e", "E") else (
                "e" if kind in ("g", "n") else "E" if kind == "G" or context.capitals else "e")
            tail += letter + "%+d" % (left - point)
        if kind == "%":
            tail += "%"
        negative = value._s and not (no_neg_zero and not value._c)
        sign = "-" if negative else ("" if sign == "-" else sign)
        if zero:
            body = _group(whole, sep, width - len(sign) - len(tail)) + tail
        else:
            body = _group(whole, sep) + tail
        return _pad(sign, body, fill, align, width)

    def _round_digits(self, places, rounding):
        value = self._rescale(self.adjusted() + 1 - places, rounding)
        if _len(value._c) > places:
            value = value._rescale(value.adjusted() + 1 - places, rounding)
        return value

    def quantize(self, exp, rounding=None, context=None):
        context = context or _context
        if rounding is None:
            rounding = context.rounding
        elif rounding not in _ROUNDINGS:
            raise TypeError(_ROUNDING_ERROR)
        exp = _exact(exp)
        if type(self._e) is str or type(exp._e) is str:
            nan = _nans(context, self, exp)
            if nan is not None:
                return nan
            if self._e == exp._e:
                return self
            return _invalid(context)
        target = exp._e
        if not context.Etiny() <= target <= context.Emax:
            return _invalid(context)
        if self._c and (self.adjusted() > context.Emax or self.adjusted() - target + 1 > context.prec):
            return _invalid(context)
        result = self._rescale(target, rounding)
        if result._c >= context._limit or (result._c and result.adjusted() > context.Emax):
            return _invalid(context)
        signals = []
        if result._c and result.adjusted() < context.Emin:
            signals.append(Subnormal)
        if result._e > self._e and self._c:
            signals.append(Rounded)
            if _compare(self, result):
                signals.append(Inexact)
        if signals:
            _signal(context, *signals)
        return result._fix(context)

    def same_quantum(self, other, context=None):
        other = _exact(other)
        if type(self._e) is str or type(other._e) is str:
            both_nan = self._e in ("n", "N") and other._e in ("n", "N")
            return both_nan or (self._e == "F" and other._e == "F")
        return self._e == other._e

    def to_integral_value(self, rounding=None, context=None):
        context = context or _context
        if rounding is None:
            rounding = context.rounding
        elif rounding not in _ROUNDINGS:
            raise TypeError(_ROUNDING_ERROR)
        if type(self._e) is str:
            return self if self._e == "F" else _nans(context, self)
        if self._e >= 0:
            return self
        return self._rescale(0, rounding)

    to_integral = to_integral_value

    def to_integral_exact(self, rounding=None, context=None):
        context = context or _context
        result = self.to_integral_value(rounding, context)
        if type(self._e) is int and self._e < 0 and self._c:
            if _compare(self, result):
                _signal(context, Inexact, Rounded)
            else:
                _signal(context, Rounded)
        return result

    def normalize(self, context=None):
        context = context or _context
        if type(self._e) is str:
            nan = _nans(context, self)
            return self if nan is None else nan
        value = self._fix(context)
        if value._e == "F":
            return value
        if not value._c:
            return _make(value._s, 0, 0)
        coeff, exp = value._c, value._e
        top = context.Emax - context.prec + 1 if context.clamp else context.Emax
        while coeff % 10 == 0 and exp < top:
            coeff //= 10
            exp += 1
        return _make(value._s, coeff, exp)

    def sqrt(self, context=None):
        context = context or _context
        if type(self._e) is str:
            nan = _nans(context, self)
            if nan is not None:
                return nan
            return _invalid(context) if self._s else self
        if not self._c:
            return _make(self._s, 0, self._e // 2)._fix(context)
        if self._s:
            return _invalid(context)
        coeff, exp = self._c, self._e
        if exp % 2:
            coeff *= 10
            exp -= 1
        ideal = exp // 2
        shift = context.prec + 1 - (_len(coeff) + 1) // 2
        rest = 0
        if shift >= 0:
            coeff *= 100 ** shift
        else:
            coeff, rest = divmod(coeff, 100 ** -shift)
        root = math.isqrt(coeff)
        exp = ideal - shift
        if not rest and root * root == coeff:
            while exp < ideal and root % 10 == 0:
                root //= 10
                exp += 1
        elif root % 5 == 0:
            root += 1
        saved = context.rounding
        context.rounding = ROUND_HALF_EVEN
        try:
            return _make(0, root, exp)._fix(context)
        finally:
            context.rounding = saved

    def exp(self, context=None):
        context = context or _context
        nan = _nans(context, self)
        if nan is not None:
            return nan
        if self._e == "F":
            return _make(0, 0, 0) if self._s else self
        if not self._c:
            return _make(0, 1, 0)
        adjusted = self.adjusted()
        if adjusted > _len(max(context.Emax, -context.Emin) + context.prec):
            edge = context.Etiny() - 2 if self._s else context.Emax + 1
            return _fix_with(_make(0, 1, edge), context, ROUND_HALF_EVEN)
        if adjusted < -context.prec - 3:
            _signal(context, Inexact, Rounded)
            return _make(0, 10 ** (context.prec - 1), 1 - context.prec)
        coeff = -self._c if self._s else self._c
        return _correctly_rounded(lambda p: _exp(coeff, self._e, p), context, ROUND_HALF_EVEN)

    def ln(self, context=None):
        return self._log(context or _context, False)

    def log10(self, context=None):
        return self._log(context or _context, True)

    def _log(self, context, common):
        nan = _nans(context, self)
        if nan is not None:
            return nan
        if not self:
            return _inf(1)
        if self._s:
            return _invalid(context)
        if self._e == "F":
            return self
        coeff, exp = self._c, self._e
        if common:
            if coeff == 10 ** (_len(coeff) - 1):
                power = exp + _len(coeff) - 1
                saved = context.rounding
                context.rounding = ROUND_HALF_EVEN
                try:
                    return _convert(power)._fix(context)
                finally:
                    context.rounding = saved
        elif self.adjusted() == 0 and _compare(self, _make(0, 1, 0)) == 0:
            return _make(0, 0, 0)

        def approximate(p):
            y, e = _ln(coeff, exp, p + 3)
            if common:
                q = p + 8
                y = abs(y) * 10 ** q // _logs(q)[1] * (1 if y > 0 else -1)
                y, e = _trim(y, p + 2, e)
            return y, e

        return _correctly_rounded(approximate, context, ROUND_HALF_EVEN)

    def logb(self, context=None):
        context = context or _context
        nan = _nans(context, self)
        if nan is not None:
            return nan
        if self._e == "F":
            return _inf(0)
        if not self._c:
            _signal(context, DivisionByZero)
            return _inf(1)
        return _convert(self.adjusted())._fix(context)

    def scaleb(self, other, context=None):
        context = context or _context
        other = _exact(other)
        nan = _nans(context, self, other)
        if nan is not None:
            return nan
        limit = 2 * (context.Emax + context.prec)
        if other._e != 0 or other._c > limit:
            return _invalid(context)
        if self._e == "F":
            return self
        return _make(self._s, self._c, self._e + int(other))._fix(context)

    def fma(self, other, third, context=None):
        context = context or _context
        other, third = _exact(other), _exact(third)
        sign = self._s ^ other._s
        if type(self._e) is str or type(other._e) is str:
            for x in (self, other, third):
                if x._e == "N":
                    return _nans(context, x)
            for x in (self, other):
                if x._e == "n":
                    return x._fix(context)
            if not self or not other:
                return _invalid(context)
            product = _inf(sign)
        else:
            product = _make(sign, self._c * other._c, self._e + other._e)
        return _add(product, third, context)

    def compare(self, other, context=None):
        context = context or _context
        other = _exact(other)
        nan = _nans(context, self, other)
        if nan is not None:
            return nan
        return _convert(_compare(self, other))

    def compare_signal(self, other, context=None):
        context = context or _context
        other = _exact(other)
        if self._e in ("n", "N") or other._e in ("n", "N"):
            _signal(context, InvalidOperation)
        return self.compare(other, context)

    def compare_total(self, other, context=None):
        other = _exact(other)
        if self._s != other._s:
            return _convert(-1 if self._s else 1)
        ranks = {"F": 1, "N": 2, "n": 3}
        x, y = ranks.get(self._e, 0), ranks.get(other._e, 0)
        if x != y:
            result = -1 if x < y else 1
        elif x > 1:
            result = (self._c > other._c) - (self._c < other._c)
        elif x == 1:
            result = 0
        else:
            result = _compare(self.copy_abs(), other.copy_abs())
            if not result:
                result = (self._e > other._e) - (self._e < other._e)
        return _convert(-result if self._s else result)

    def compare_total_mag(self, other, context=None):
        return self.copy_abs().compare_total(_exact(other).copy_abs())

    def _extreme(self, other, context, want, magnitude):
        context = context or _context
        other = _exact(other)
        if self._e in ("n", "N") or other._e in ("n", "N"):
            if self._e == "n" and other._e not in ("n", "N"):
                return other._fix(context)
            if other._e == "n" and self._e not in ("n", "N"):
                return self._fix(context)
            return _nans(context, self, other)
        a = self.copy_abs() if magnitude else self
        b = other.copy_abs() if magnitude else other
        order = _compare(a, b) or int(self.compare_total(other))
        if order:
            return (self if order == want else other)._fix(context)
        return self._fix(context)

    def max(self, other, context=None):
        return self._extreme(other, context, 1, False)

    def min(self, other, context=None):
        return self._extreme(other, context, -1, False)

    def max_mag(self, other, context=None):
        return self._extreme(other, context, 1, True)

    def min_mag(self, other, context=None):
        return self._extreme(other, context, -1, True)

    def remainder_near(self, other, context=None):
        context = context or _context
        other = _exact(other)
        nan = _nans(context, self, other)
        if nan is not None:
            return nan
        if self._e == "F":
            return _invalid(context)
        if not other:
            return _invalid(context, InvalidOperation if self else DivisionUndefined)
        if other._e == "F":
            return self._fix(context)
        ideal = min(self._e, other._e)
        if not self._c:
            return _make(self._s, 0, ideal)._fix(context)
        diff = self.adjusted() - other.adjusted()
        if diff >= context.prec + 1:
            return _invalid(context, DivisionImpossible)
        if diff <= -2:
            return self._rescale(ideal, context.rounding)._fix(context)
        unit = other._c * 10 ** (other._e - ideal)
        q, r = divmod(self._c * 10 ** (self._e - ideal), unit)
        if 2 * r > unit or (2 * r == unit and q % 2):
            r -= unit
            q += 1
        if q >= context._limit:
            return _invalid(context, DivisionImpossible)
        sign = 1 - self._s if r < 0 else self._s
        return _make(sign, abs(r), ideal)._fix(context)

    def _next(self, context, rounding):
        context = context or _context
        nan = _nans(context, self)
        if nan is not None:
            return nan
        down = rounding == ROUND_FLOOR
        if self._e == "F":
            if bool(self._s) == down:
                return self
            return _make(self._s, context._limit - 1, context.Etop())
        quiet = context.copy()
        quiet.rounding = rounding
        quiet.clear_traps()
        result = self._fix(quiet)
        if result._e != "F" and _compare(result, self) == 0:
            result = _add(self, _make(1 if down else 0, 1, quiet.Etiny() - 1), quiet)
        return result

    def next_minus(self, context=None):
        return self._next(context, ROUND_FLOOR)

    def next_plus(self, context=None):
        return self._next(context, ROUND_CEILING)

    def next_toward(self, other, context=None):
        context = context or _context
        other = _exact(other)
        nan = _nans(context, self, other)
        if nan is not None:
            return nan
        order = _compare(self, other)
        if not order:
            return self.copy_sign(other)
        result = self.next_plus(context) if order < 0 else self.next_minus(context)
        if result._e == "F":
            _signal(context, Overflow, Inexact, Rounded)
        elif result.adjusted() < context.Emin:
            signals = [Underflow, Subnormal, Inexact, Rounded]
            if not result:
                signals.append(Clamped)
            _signal(context, *signals)
        return result

    def number_class(self, context=None):
        if self._e == "n":
            return "NaN"
        if self._e == "N":
            return "sNaN"
        sign = "-" if self._s else "+"
        if self._e == "F":
            return sign + "Infinity"
        if not self._c:
            return sign + "Zero"
        return sign + ("Subnormal" if self.is_subnormal(context) else "Normal")

    def is_nan(self):
        return self._e == "n" or self._e == "N"

    def is_qnan(self):
        return self._e == "n"

    def is_snan(self):
        return self._e == "N"

    def is_infinite(self):
        return self._e == "F"

    def is_finite(self):
        return type(self._e) is int

    def is_zero(self):
        return type(self._e) is int and not self._c

    def is_signed(self):
        return self._s == 1

    def is_canonical(self):
        return True

    def is_normal(self, context=None):
        if type(self._e) is str or not self._c:
            return False
        return self.adjusted() >= (context or _context).Emin

    def is_subnormal(self, context=None):
        if type(self._e) is str or not self._c:
            return False
        return self.adjusted() < (context or _context).Emin

    def copy_abs(self):
        return _make(0, self._c, self._e)

    def copy_negate(self):
        return _make(1 - self._s, self._c, self._e)

    def copy_sign(self, other, context=None):
        return _make(_exact(other)._s, self._c, self._e)

    def canonical(self):
        return self

    def conjugate(self):
        return self

    def radix(self):
        return Decimal(10)

    @property
    def real(self):
        return self

    @property
    def imag(self):
        return Decimal(0)


def _group(digits, sep, width=0):
    if not sep:
        return digits.rjust(width, "0")

    def joined(text):
        head = len(text) % 3 or 3
        return sep.join([text[:head]] + [text[i:i + 3] for i in range(head, len(text), 3)])

    if width > len(digits):
        digits = digits.rjust(width * 3 // 4, "0")
        while len(joined(digits)) < width:
            digits = "0" + digits
    return joined(digits)


def _pad(sign, body, fill, align, width):
    missing = width - len(sign) - len(body)
    if missing <= 0:
        return sign + body
    if align == "<":
        return sign + body + fill * missing
    if align == "^":
        return fill * (missing // 2) + sign + body + fill * (missing - missing // 2)
    if align == "=":
        return sign + fill * missing + body
    return fill * missing + sign + body

numbers.Number.register(Decimal)
