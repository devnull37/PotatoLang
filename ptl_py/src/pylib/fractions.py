"""Exact rational numbers."""
import math
import numbers
import operator
import re

_P = 2**61 - 1

_DIGITS = r"\d+(?:_\d+)*"
_LITERAL = (r"\s*([-+]?)(?=\d|\.\d)((?:" + _DIGITS + r")?)(?:\s*/\s*(" + _DIGITS + r")|(?:\.((?:" + _DIGITS
            + r")?))?(?:[eE]([-+]?" + _DIGITS + r"))?)\s*")
_GENERAL_SPEC = r"(?:([\s\S])?([<>=^]))?([-+ ]?)(#?)(0|[1-9][0-9]*)?([,_]?)"
_FLOAT_SPEC = (r"(?:([\s\S])?([<>=^]))?([-+ ]?)(z?)(#?)(0(?=[0-9]))?(0|[1-9][0-9]*)?([,_]?)"
               r"(?:\.(0|[1-9][0-9]*))?([eEfFgG%])")


def _round_div(n, d):
    q, r = divmod(n, d)
    if 2 * r > d or (2 * r == d and q % 2):
        q += 1
    return q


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
    text = sign + body
    if len(text) >= width:
        return text
    if align == "<":
        return text.ljust(width, fill)
    if align == "^":
        return text.center(width, fill) if (width - len(text)) % 2 == 0 else (
            fill * ((width - len(text)) // 2) + text + fill * ((width - len(text) + 1) // 2))
    if align == "=":
        return sign + body.rjust(width - len(sign), fill)
    return text.rjust(width, fill)


def _make(cls, n, d):
    self = object.__new__(cls)
    self._n = n
    self._d = d
    return self


def _reduced(n, d):
    g = math.gcd(n, d)
    if d < 0:
        g = -g
    return _make(Fraction, n // g, d // g)


def _add(na, da, nb, db):
    return _reduced(na * db + nb * da, da * db)


def _sub(na, da, nb, db):
    return _reduced(na * db - nb * da, da * db)


def _mul(na, da, nb, db):
    return _reduced(na * nb, da * db)


def _div(na, da, nb, db):
    if nb == 0:
        raise ZeroDivisionError("Fraction(%s, 0)" % db)
    return _reduced(na * db, da * nb)


def _floordiv(na, da, nb, db):
    return (na * db) // (da * nb)


def _mod(na, da, nb, db):
    return _reduced((na * db) % (nb * da), da * db)


def _divmod(na, da, nb, db):
    q, r = divmod(na * db, da * nb)
    return q, _reduced(r, da * db)


def _operators(exact, inexact, takes_complex=True):
    def forward(a, b):
        if isinstance(b, Fraction):
            return exact(a._n, a._d, b._n, b._d)
        if isinstance(b, int):
            return exact(a._n, a._d, int(b), 1)
        if isinstance(b, float):
            return inexact(float(a), b)
        if type(b) is complex and takes_complex:
            return inexact(complex(a), b)
        return NotImplemented

    def reverse(b, a):
        if isinstance(a, Fraction):
            return exact(a._n, a._d, b._n, b._d)
        if isinstance(a, int):
            return exact(int(a), 1, b._n, b._d)
        if isinstance(a, float):
            return inexact(a, float(b))
        if type(a) is complex and takes_complex:
            return inexact(a, complex(b))
        return NotImplemented

    return forward, reverse


def _comparison(op):
    def method(self, other):
        if isinstance(other, Fraction):
            return op(self._n * other._d, self._d * other._n)
        if isinstance(other, int):
            return op(self._n, self._d * other)
        if isinstance(other, float):
            if other != other or other in (float("inf"), float("-inf")):
                return op(0.0, other)
            n, d = other.as_integer_ratio()
            return op(self._n * d, self._d * n)
        return NotImplemented

    return method


class Fraction:
    def __new__(cls, numerator=0, denominator=None):
        if denominator is None:
            if isinstance(numerator, int):
                return _make(cls, int(numerator), 1)
            if isinstance(numerator, Fraction):
                return _make(cls, numerator._n, numerator._d)
            if isinstance(numerator, str):
                m = re.fullmatch(_LITERAL, numerator)
                if m is None:
                    raise ValueError("Invalid literal for Fraction: %r" % numerator)
                sign, num, denom, decimal, exp = m.groups()
                n = int(num or "0")
                d = 1
                if denom:
                    d = int(denom)
                else:
                    if decimal:
                        decimal = decimal.replace("_", "")
                        d = 10 ** len(decimal)
                        n = n * d + int(decimal)
                    if exp:
                        exp = int(exp)
                        if exp >= 0:
                            n *= 10 ** exp
                        else:
                            d *= 10 ** -exp
                if sign == "-":
                    n = -n
            elif hasattr(numerator, "as_integer_ratio"):
                n, d = numerator.as_integer_ratio()
                return _make(cls, n, d)
            else:
                raise TypeError("argument should be a string or a Rational instance")
        elif isinstance(numerator, (int, Fraction)) and isinstance(denominator, (int, Fraction)):
            n = numerator.numerator * denominator.denominator
            d = denominator.numerator * numerator.denominator
        else:
            raise TypeError("both arguments should be Rational instances")
        if d == 0:
            raise ZeroDivisionError("Fraction(%s, 0)" % n)
        g = math.gcd(n, d)
        if d < 0:
            g = -g
        return _make(cls, n // g, d // g)

    numerator = property(lambda self: self._n)
    denominator = property(lambda self: self._d)
    real = property(lambda self: +self)
    imag = property(lambda self: 0)

    def conjugate(self):
        return +self

    @classmethod
    def from_float(cls, f):
        if isinstance(f, int):
            return cls(f)
        if not isinstance(f, float):
            raise TypeError(f"{cls.__name__}.from_float() only takes floats, not {f!r} ({type(f).__name__})")
        return cls._from_ratio(*f.as_integer_ratio())

    @classmethod
    def from_decimal(cls, dec):
        if isinstance(dec, int):
            return cls(dec)
        if isinstance(dec, float) or not hasattr(dec, "as_tuple"):
            raise TypeError(
                f"{cls.__name__}.from_decimal() only takes Decimals, not {dec!r} ({type(dec).__name__})")
        return cls._from_ratio(*dec.as_integer_ratio())

    @classmethod
    def _from_ratio(cls, n, d):
        return _make(cls, n, d)

    def as_integer_ratio(self):
        return self._n, self._d

    def is_integer(self):
        return self._d == 1

    def limit_denominator(self, max_denominator=1000000):
        if max_denominator < 1:
            raise ValueError("max_denominator should be at least 1")
        if self._d <= max_denominator:
            return Fraction(self)
        p0, q0, p1, q1 = 0, 1, 1, 0
        n, d = self._n, self._d
        while True:
            a = n // d
            q2 = q0 + a * q1
            if q2 > max_denominator:
                break
            p0, q0, p1, q1 = p1, q1, p0 + a * p1, q2
            n, d = d, n - a * d
        k = (max_denominator - q0) // q1
        if 2 * d * (q0 + k * q1) <= self._d:
            return _make(Fraction, p1, q1)
        return _make(Fraction, p0 + k * p1, q0 + k * q1)

    __add__, __radd__ = _operators(_add, operator.add)
    __sub__, __rsub__ = _operators(_sub, operator.sub)
    __mul__, __rmul__ = _operators(_mul, operator.mul)
    __truediv__, __rtruediv__ = _operators(_div, operator.truediv)
    __floordiv__, __rfloordiv__ = _operators(_floordiv, operator.floordiv, False)
    __mod__, __rmod__ = _operators(_mod, operator.mod, False)
    __divmod__, __rdivmod__ = _operators(_divmod, divmod, False)

    def __pow__(self, other):
        if isinstance(other, (int, Fraction)):
            if other.denominator != 1:
                return float(self) ** float(other)
            power = other.numerator
            n, d = self._n, self._d
            if power >= 0:
                return _make(Fraction, n ** power, d ** power)
            if n == 0:
                raise ZeroDivisionError("Fraction(%s, 0)" % d ** -power)
            if n < 0:
                n, d = -n, -d
            return _make(Fraction, d ** -power, n ** -power)
        if isinstance(other, float) or type(other) is complex:
            return float(self) ** other
        return NotImplemented

    def __rpow__(self, other):
        if self._d == 1 and self._n >= 0:
            return other ** self._n
        if isinstance(other, (int, Fraction)):
            return Fraction(other) ** self
        if self._d == 1:
            return other ** self._n
        return other ** float(self)

    def __eq__(self, other):
        if isinstance(other, int):
            return self._d == 1 and self._n == other
        if isinstance(other, Fraction):
            return self._n == other._n and self._d == other._d
        if type(other) is complex and other.imag == 0:
            other = other.real
        if isinstance(other, float):
            if other != other or other in (float("inf"), float("-inf")):
                return False
            return (self._n, self._d) == other.as_integer_ratio()
        if type(other) is complex:
            return False
        return NotImplemented

    __lt__ = _comparison(operator.lt)
    __le__ = _comparison(operator.le)
    __gt__ = _comparison(operator.gt)
    __ge__ = _comparison(operator.ge)

    def __hash__(self):
        n, d = self._n, self._d
        if d == 1:
            return hash(n)
        if abs(n).bit_length() - d.bit_length() < 1000:
            f = n / d
            if f.as_integer_ratio() == (n, d):
                return hash(f)
        if d % _P:
            h = abs(n) % _P * pow(d, _P - 2, _P) % _P
        else:
            h = 314159
        if n < 0:
            h = -h
        return -2 if h == -1 else h

    def __bool__(self):
        return self._n != 0

    def __neg__(self):
        return _make(Fraction, -self._n, self._d)

    def __pos__(self):
        return _make(Fraction, self._n, self._d)

    def __abs__(self):
        return _make(Fraction, abs(self._n), self._d)

    def __int__(self):
        return self._n // self._d if self._n >= 0 else -(-self._n // self._d)

    __trunc__ = __int__

    def __float__(self):
        return self._n / self._d

    def __complex__(self):
        return complex(self._n / self._d)

    def __floor__(self):
        return self._n // self._d

    def __ceil__(self):
        return -(-self._n // self._d)

    def __round__(self, ndigits=None):
        if ndigits is None:
            return _round_div(self._n, self._d)
        shift = 10 ** abs(ndigits)
        if ndigits > 0:
            return _reduced(_round_div(self._n * shift, self._d), shift)
        return _make(Fraction, _round_div(self._n, self._d * shift) * shift, 1)

    def __str__(self):
        return str(self._n) if self._d == 1 else f"{self._n}/{self._d}"

    def __repr__(self):
        return f"{type(self).__name__}({self._n}, {self._d})"

    def __reduce__(self):
        return type(self), (self._n, self._d)

    def __format__(self, spec):
        m = re.fullmatch(_GENERAL_SPEC, spec)
        if m:
            fill, align, sign, alt, width, sep = m.groups()
            sign = "-" if self._n < 0 else ("" if sign == "-" else sign)
            body = _group(str(abs(self._n)), sep)
            if self._d > 1 or alt:
                body += "/" + _group(str(self._d), sep)
            return _pad(sign, body, fill or " ", align or ">", int(width or "0"))
        m = re.fullmatch(_FLOAT_SPEC, spec)
        if m is None or (m.group(2) and m.group(6)):
            raise ValueError(f"Invalid format specifier {spec!r} for object of type {type(self).__name__!r}")
        fill, align, sign, no_neg_zero, alt, zero, width, sep, precision, kind = m.groups()
        precision = 6 if precision is None else int(precision)
        width = int(width or "0")
        n, d = abs(self._n), self._d
        lower = kind.lower()
        exponent = None
        if lower in "f%":
            q = _round_div(n * 10 ** (precision + (2 if kind == "%" else 0)), d)
            digits = str(q).rjust(precision + 1, "0")
            point = len(digits) - precision
        else:
            if lower == "g":
                precision = max(precision, 1)
            figures = precision + 1 if lower == "e" else precision
            e = 0
            q = 0
            if n:
                e = len(str(n)) - len(str(d))
                if (n < d * 10 ** e) if e >= 0 else (n * 10 ** -e < d):
                    e -= 1
                shift = figures - 1 - e
                q = _round_div(n * 10 ** shift, d) if shift >= 0 else _round_div(n, d * 10 ** -shift)
                if q == 10 ** figures:
                    q //= 10
                    e += 1
            digits = str(q).rjust(figures, "0")
            if lower == "g" and -4 <= e < figures:
                digits = "0" * max(0, -e) + digits
                point = 1 + max(0, e)
            else:
                point = 1
                exponent = e
        whole, rest = digits[:point], digits[point:]
        if lower == "g" and not alt:
            rest = rest.rstrip("0")
        tail = "." + rest if rest or alt else ""
        if exponent is not None:
            tail += ("E" if kind in "EG" else "e") + "%+03d" % exponent
        if kind == "%":
            tail += "%"
        negative = self._n < 0 and not (no_neg_zero and q == 0)
        sign = "-" if negative else ("" if sign == "-" else sign)
        if zero and not align:
            body = _group(whole, sep, width - len(sign) - len(tail)) + tail
        else:
            if zero:
                fill = fill or "0"
            body = _group(whole, sep) + tail
        return _pad(sign, body, fill or " ", align or ">", width)

numbers.Rational.register(Fraction)
