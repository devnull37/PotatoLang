"""Basic statistics: exact sums for means and variances, as in CPython."""
from collections import Counter, namedtuple
from itertools import count, groupby
from math import erf, exp, fabs, fsum, gcd, hypot, inf, isfinite, isinf, isnan, isqrt, log, nan, sqrt, sumprod, tau

__all__ = ["NormalDist", "StatisticsError", "correlation", "covariance", "fmean", "geometric_mean",
           "harmonic_mean", "linear_regression", "mean", "median", "median_grouped", "median_high",
           "median_low", "mode", "multimode", "pstdev", "pvariance", "quantiles", "stdev", "variance"]

_SQRT2 = sqrt(2.0)

LinearRegression = namedtuple("LinearRegression", ["slope", "intercept"])


class StatisticsError(ValueError):
    pass


# ---- exact arithmetic: a sum is kept as integer numerators per denominator

def _exact_ratio(x):
    try:
        return x.as_integer_ratio()
    except AttributeError:
        pass
    except (OverflowError, ValueError):
        return x, None  # infinity or NaN
    try:
        return x.numerator, x.denominator
    except AttributeError:
        raise TypeError(f"can't convert type '{type(x).__name__}' to numerator/denominator") from None


def _coerce(t, s):
    """The result type for a mix of data types t and s."""
    if t is s or s is int or s is bool:
        return t
    if t is int or issubclass(s, t):
        return s
    if issubclass(t, s):
        return t
    if issubclass(t, int):
        return s
    if issubclass(s, int):
        return t
    if t.__name__ == "Fraction" and issubclass(s, float):
        return s
    if issubclass(t, float) and s.__name__ == "Fraction":
        return t
    raise TypeError("don't know how to coerce %s and %s" % (t.__name__, s.__name__))


def _result_type(types):
    result = int
    for t in sorted(types, key=lambda t: t is not float):
        result = _coerce(result, t)
    return result


def _add_up(partials):
    num, den = 0, 1
    for d, n in partials.items():
        g = gcd(den, d)
        num = num * (d // g) + n * (den // g)
        den = den // g * d
    return num, den


def _scan(data):
    """(types, count, sums of x by denominator, sums of x*x by denominator, sum of non-finite values)."""
    types = {}
    sums, squares = {}, {}
    special = None
    size = 0
    for x in data:
        types[type(x)] = None
        n, d = _exact_ratio(x)
        size += 1
        if d is None:
            special = (0 if special is None else special) + n
        else:
            sums[d] = sums.get(d, 0) + n
            squares[d] = squares.get(d, 0) + n * n
    return types, size, sums, squares, special


class _Ratio:
    def __init__(self, num, den):
        g = gcd(num, den)
        self.numerator, self.denominator = num // g, den // g

    def __truediv__(self, n):
        return _Ratio(self.numerator, self.denominator * n)


def _convert(value, T):
    if type(value) is not _Ratio:
        return value if type(value) is T else T(value)
    num, den = value.numerator, value.denominator
    if issubclass(T, int):
        if den == 1:
            return T(num)
        T = float
    if issubclass(T, float):
        return T(num / den)
    if hasattr(T, "as_tuple"):  # Decimal
        return T(num) / T(den)
    return T(num, den)


def _sum(data):
    types, size, sums, _, special = _scan(data)
    total = _Ratio(*_add_up(sums)) if special is None else special
    return _result_type(types), total, size


def _ss(data, c=None):
    """(type, sum of squared deviations from c or from the mean, that centre, count)."""
    if c is not None:
        T, total, size = _sum(y * y for y in (x - c for x in data))
        return T, total, c, size
    types, size, sums, squares, special = _scan(data)
    if not size:
        ssd = centre = _Ratio(0, 1)
    elif special is not None:
        ssd = centre = special
    else:
        a, b = _add_up(sums)
        p, q = _add_up({d * d: n for d, n in squares.items()})
        ssd = _Ratio(size * p * b * b - a * a * q, q * b * b * size)
        centre = _Ratio(a, b * size)
    return _result_type(types), ssd, centre, size


# ---- correctly rounded square roots of fractions

def _float_sqrt_of_frac(n, m):
    q = (n.bit_length() - m.bit_length() - 109) // 2
    if q >= 0:
        top, bottom, scale = n, m << 2 * q, 1
    else:
        top, bottom, scale = n << -2 * q, m, 1 << -q
    root = isqrt(top // bottom)
    root |= root * root * bottom != top  # round to odd
    return (root << q) / 1 if q >= 0 else root / scale


def _decimal_sqrt_of_frac(n, m):
    from decimal import Decimal
    if n <= 0:
        if not n:
            return Decimal("0.0")
        n, m = -n, -m
    root = (Decimal(n) / Decimal(m)).sqrt()
    a, b = root.as_integer_ratio()
    for other, above in ((root.next_plus(), True), (root.next_minus(), False)):
        c, d = other.as_integer_ratio()
        left, right = 4 * n * (b * d) ** 2, m * (b * c + d * a) ** 2
        if (left > right) if above else (left < right):
            return other
    return root


# ---- means

def mean(data):
    T, total, n = _sum(data)
    if n < 1:
        raise StatisticsError("mean requires at least one data point")
    return _convert(total / n, T)


def fmean(data, weights=None):
    if weights is None:
        try:
            n = len(data)
        except TypeError:
            data = list(data)
            n = len(data)
        total = fsum(data)
        if not n:
            raise StatisticsError("fmean requires at least one data point")
        return total / n
    if not isinstance(weights, (list, tuple)):
        weights = list(weights)
    try:
        num = sumprod(data, weights)
    except ValueError:
        raise StatisticsError("data and weights must be the same length")
    den = fsum(weights)
    if not den:
        raise StatisticsError("sum of weights must be non-zero")
    return num / den


def geometric_mean(data):
    positive = []
    n = 0
    found_zero = False
    for x in data:
        n += 1
        if x > 0.0 or isnan(x):
            positive.append(log(x))
        elif x == 0.0:
            found_zero = True
        else:
            raise StatisticsError("No negative inputs allowed", x)
    total = fsum(positive)
    if not n:
        raise StatisticsError("Must have a non-empty dataset")
    if isnan(total):
        return nan
    if found_zero:
        return nan if total == inf else 0.0
    return exp(total / n)


def _non_negative(values):
    for x in values:
        if x < 0:
            raise StatisticsError("harmonic mean does not support negative values")
        yield x


def harmonic_mean(data, weights=None):
    if iter(data) is data:
        data = list(data)
    n = len(data)
    if n < 1:
        raise StatisticsError("harmonic_mean requires at least one data point")
    if n == 1 and weights is None:
        x = data[0]
        if not hasattr(x, "as_integer_ratio"):
            raise TypeError("unsupported type")
        if x < 0:
            raise StatisticsError("harmonic mean does not support negative values")
        return x
    if weights is None:
        weights = [1] * n
        sum_weights = _Ratio(n, 1)
    else:
        if iter(weights) is weights:
            weights = list(weights)
        if len(weights) != n:
            raise StatisticsError("Number of weights does not match data size")
        sum_weights = _sum(_non_negative(weights))[1]
    try:
        T, total, _ = _sum(w / x if w else 0 for w, x in zip(weights, _non_negative(data)))
    except ZeroDivisionError:
        return 0
    exact = type(total) is _Ratio
    if (total.numerator <= 0) if exact else (total <= 0):
        raise StatisticsError("Weighted sum must be positive")
    if exact and type(sum_weights) is _Ratio:
        value = _Ratio(sum_weights.numerator * total.denominator, sum_weights.denominator * total.numerator)
    else:
        a = sum_weights.numerator / sum_weights.denominator if type(sum_weights) is _Ratio else sum_weights
        value = a / (total.numerator / total.denominator if exact else total)
    return _convert(value, T)


# ---- order statistics

def median(data):
    data = sorted(data)
    n = len(data)
    if n == 0:
        raise StatisticsError("no median for empty data")
    i = n // 2
    if n % 2 == 1:
        return data[i]
    return (data[i - 1] + data[i]) / 2


def median_low(data):
    data = sorted(data)
    n = len(data)
    if n == 0:
        raise StatisticsError("no median for empty data")
    return data[(n - 1) // 2]


def median_high(data):
    data = sorted(data)
    if not data:
        raise StatisticsError("no median for empty data")
    return data[len(data) // 2]


def _bisect(data, x, lo, right):
    hi = len(data)
    while lo < hi:
        mid = (lo + hi) // 2
        if (not x < data[mid]) if right else data[mid] < x:
            lo = mid + 1
        else:
            hi = mid
    return lo


def median_grouped(data, interval=1.0):
    data = sorted(data)
    n = len(data)
    if not n:
        raise StatisticsError("no median for empty data")
    x = data[n // 2]
    below = _bisect(data, x, 0, False)
    inside = _bisect(data, x, below, True) - below
    try:
        interval = float(interval)
        x = float(x)
    except ValueError:
        raise TypeError("Value cannot be converted to a float")
    return x - interval / 2.0 + interval * (n / 2 - below) / inside


def mode(data):
    pairs = Counter(iter(data)).most_common(1)
    try:
        return pairs[0][0]
    except IndexError:
        raise StatisticsError("no mode for empty data") from None


def multimode(data):
    counts = Counter(iter(data))
    if not counts:
        return []
    top = max(counts.values())
    return [value for value, times in counts.items() if times == top]


def quantiles(data, *, n=4, method="exclusive"):
    if n < 1:
        raise StatisticsError("n must be at least 1")
    data = sorted(data)
    size = len(data)
    if size < 2:
        if size == 1:
            return data * (n - 1)
        raise StatisticsError("must have at least one data point")
    result = []
    if method == "inclusive":
        m = size - 1
        for i in range(1, n):
            j, delta = divmod(i * m, n)
            result.append((data[j] * (n - delta) + data[j + 1] * delta) / n)
        return result
    if method == "exclusive":
        m = size + 1
        for i in range(1, n):
            j = i * m // n
            j = 1 if j < 1 else size - 1 if j > size - 1 else j
            delta = i * m - j * n
            result.append((data[j - 1] * (n - delta) + data[j] * delta) / n)
        return result
    raise ValueError(f"Unknown method: {method!r}")


# ---- spread

def variance(data, xbar=None):
    T, ss, _, n = _ss(data, xbar)
    if n < 2:
        raise StatisticsError("variance requires at least two data points")
    return _convert(ss / (n - 1), T)


def pvariance(data, mu=None):
    T, ss, _, n = _ss(data, mu)
    if n < 1:
        raise StatisticsError("pvariance requires at least one data point")
    return _convert(ss / n, T)


def _root(T, value):
    n, m = value.numerator, value.denominator
    if hasattr(T, "as_tuple"):
        return _decimal_sqrt_of_frac(n, m)
    return _float_sqrt_of_frac(n, m)


def stdev(data, xbar=None):
    T, ss, _, n = _ss(data, xbar)
    if n < 2:
        raise StatisticsError("stdev requires at least two data points")
    return _root(T, ss / (n - 1))


def pstdev(data, mu=None):
    T, ss, _, n = _ss(data, mu)
    if n < 1:
        raise StatisticsError("pstdev requires at least one data point")
    return _root(T, ss / n)


def _mean_stdev(data):
    T, ss, centre, n = _ss(data)
    if n < 2:
        raise StatisticsError("stdev requires at least two data points")
    mss = ss / (n - 1)
    if type(centre) is not _Ratio:
        return float(centre), float(centre) / float(ss)
    return centre.numerator / centre.denominator, _float_sqrt_of_frac(mss.numerator, mss.denominator)


# ---- relations between two variables

def _pairs(name, x, y):
    n = len(x)
    if len(y) != n:
        raise StatisticsError(f"{name} requires that both inputs have same number of data points")
    if n < 2:
        raise StatisticsError(f"{name} requires at least two data points")
    return n


def covariance(x, y, /):
    n = _pairs("covariance", x, y)
    xbar = fsum(x) / n
    ybar = fsum(y) / n
    return sumprod((xi - xbar for xi in x), (yi - ybar for yi in y)) / (n - 1)


def _sqrtprod(x, y):
    """sqrt(x * y) without overflow, underflow or a second rounding."""
    h = sqrt(x * y)
    if not isfinite(h):
        if isinf(h) and not isinf(x) and not isinf(y):
            scale = 2.0 ** -512
            return _sqrtprod(scale * x, scale * y) / scale
        return h
    if not h:
        if x and y:
            scale = 2.0 ** 537
            return _sqrtprod(scale * x, scale * y) / scale
        return h
    return h + sumprod((x, h), (y, -h)) / (2.0 * h)


def _rank(data, start):
    ordered = sorted(zip(data, count()))
    i = start - 1
    result = [None] * len(ordered)
    for _, group in groupby(ordered, key=lambda pair: pair[0]):
        group = list(group)
        size = len(group)
        rank = i + (size + 1) / 2
        for _, position in group:
            result[position] = rank
        i += size
    return result


def correlation(x, y, /, *, method="linear"):
    n = _pairs("correlation", x, y)
    if method not in {"linear", "ranked"}:
        raise ValueError(f"Unknown method: {method!r}")
    if method == "ranked":
        start = (n - 1) / -2
        x = _rank(x, start)
        y = _rank(y, start)
    else:
        xbar = fsum(x) / n
        ybar = fsum(y) / n
        x = [xi - xbar for xi in x]
        y = [yi - ybar for yi in y]
    sxy = sumprod(x, y)
    try:
        return sxy / _sqrtprod(sumprod(x, x), sumprod(y, y))
    except ZeroDivisionError:
        raise StatisticsError("at least one of the inputs is constant")


def linear_regression(x, y, /, *, proportional=False):
    n = _pairs("linear regression", x, y)
    if not proportional:
        xbar = fsum(x) / n
        ybar = fsum(y) / n
        x = [xi - xbar for xi in x]
        y = (yi - ybar for yi in y)
    sxy = sumprod(x, y) + 0.0
    sxx = sumprod(x, x)
    try:
        slope = sxy / sxx
    except ZeroDivisionError:
        raise StatisticsError("x is constant")
    intercept = 0.0 if proportional else ybar - slope * xbar
    return LinearRegression(slope=slope, intercept=intercept)


# ---- the normal distribution

def _poly(r, coefficients):
    total = 0.0
    for c in coefficients:
        total = total * r + c
    return total


def _inv_cdf(p, mu, sigma):
    """Wichura's algorithm AS 241 (PPND16)."""
    q = p - 0.5
    if fabs(q) <= 0.425:
        r = 0.180625 - q * q
        top = _poly(r, (2.50908092873012267e+3, 3.34305755835881281e+4, 6.72657709270087009e+4,
                        4.59219539315498715e+4, 1.37316937655094611e+4, 1.97159095030655144e+3,
                        1.33141667891784377e+2, 3.38713287279636661e+0)) * q
        bottom = _poly(r, (5.22649527885285456e+3, 2.87290857357219427e+4, 3.93078958000927106e+4,
                           2.12137943015865959e+4, 5.39419602142475111e+3, 6.87187007492057908e+2,
                           4.23133307016009113e+1, 1.0))
        return mu + top / bottom * sigma
    r = p if q <= 0.0 else 1.0 - p
    r = sqrt(-log(r))
    if r <= 5.0:
        r = r - 1.6
        top = _poly(r, (7.74545014278341408e-4, 2.27238449892691846e-2, 2.41780725177450612e-1,
                        1.27045825245236838e+0, 3.64784832476320461e+0, 5.76949722146069141e+0,
                        4.63033784615654530e+0, 1.42343711074968358e+0))
        bottom = _poly(r, (1.05075007164441684e-9, 5.47593808499534495e-4, 1.51986665636164572e-2,
                           1.48103976427480075e-1, 6.89767334985100005e-1, 1.67638483018380385e+0,
                           2.05319162663775882e+0, 1.0))
    else:
        r = r - 5.0
        top = _poly(r, (2.01033439929228813e-7, 2.71155556874348758e-5, 1.24266094738807844e-3,
                        2.65321895265761230e-2, 2.96560571828504891e-1, 1.78482653991729133e+0,
                        5.46378491116411437e+0, 6.65790464350110378e+0))
        bottom = _poly(r, (2.04426310338993979e-15, 1.42151175831644589e-7, 1.84631831751005468e-5,
                           7.86869131145613259e-4, 1.48753612908506149e-2, 1.36929880922735805e-1,
                           5.99832206555887938e-1, 1.0))
    z = top / bottom
    if q < 0.0:
        z = -z
    return mu + z * sigma


class NormalDist:
    def __init__(self, mu=0.0, sigma=1.0):
        if sigma < 0.0:
            raise StatisticsError("sigma must be non-negative")
        self._mu = float(mu)
        self._sigma = float(sigma)

    @classmethod
    def from_samples(cls, data):
        return cls(*_mean_stdev(data))

    def samples(self, n, *, seed=None):
        import random
        source = random.random if seed is None else random.Random(seed).random
        mu, sigma = self._mu, self._sigma
        return [_inv_cdf(source(), mu, sigma) for _ in range(n)]

    def pdf(self, x):
        variance = self._sigma * self._sigma
        if not variance:
            raise StatisticsError("pdf() not defined when sigma is zero")
        diff = x - self._mu
        return exp(diff * diff / (-2.0 * variance)) / sqrt(tau * variance)

    def cdf(self, x):
        if not self._sigma:
            raise StatisticsError("cdf() not defined when sigma is zero")
        return 0.5 * (1.0 + erf((x - self._mu) / (self._sigma * _SQRT2)))

    def inv_cdf(self, p):
        if p <= 0.0 or p >= 1.0:
            raise StatisticsError("p must be in the range 0.0 < p < 1.0")
        return _inv_cdf(p, self._mu, self._sigma)

    def quantiles(self, n=4):
        return [self.inv_cdf(i / n) for i in range(1, n)]

    def overlap(self, other):
        if not isinstance(other, NormalDist):
            raise TypeError("Expected another NormalDist instance")
        X, Y = self, other
        if (Y._sigma, Y._mu) < (X._sigma, X._mu):
            X, Y = Y, X
        xvar, yvar = X.variance, Y.variance
        if not xvar or not yvar:
            raise StatisticsError("overlap() not defined when sigma is zero")
        dv = yvar - xvar
        dm = fabs(Y._mu - X._mu)
        if not dv:
            return 1.0 - erf(dm / (2.0 * X._sigma * _SQRT2))
        a = X._mu * yvar - Y._mu * xvar
        b = X._sigma * Y._sigma * sqrt(dm * dm + dv * log(yvar / xvar))
        x1 = (a + b) / dv
        x2 = (a - b) / dv
        return 1.0 - (fabs(Y.cdf(x1) - X.cdf(x1)) + fabs(Y.cdf(x2) - X.cdf(x2)))

    def zscore(self, x):
        if not self._sigma:
            raise StatisticsError("zscore() not defined when sigma is zero")
        return (x - self._mu) / self._sigma

    mean = property(lambda self: self._mu)
    median = property(lambda self: self._mu)
    mode = property(lambda self: self._mu)
    stdev = property(lambda self: self._sigma)
    variance = property(lambda self: self._sigma * self._sigma)

    def __add__(self, other):
        if isinstance(other, NormalDist):
            return NormalDist(self._mu + other._mu, hypot(self._sigma, other._sigma))
        return NormalDist(self._mu + other, self._sigma)

    __radd__ = __add__

    def __sub__(self, other):
        if isinstance(other, NormalDist):
            return NormalDist(self._mu - other._mu, hypot(self._sigma, other._sigma))
        return NormalDist(self._mu - other, self._sigma)

    def __rsub__(self, other):
        return -(self - other)

    def __mul__(self, factor):
        return NormalDist(self._mu * factor, self._sigma * fabs(factor))

    __rmul__ = __mul__

    def __truediv__(self, divisor):
        return NormalDist(self._mu / divisor, self._sigma / fabs(divisor))

    def __pos__(self):
        return NormalDist(self._mu, self._sigma)

    def __neg__(self):
        return NormalDist(-self._mu, self._sigma)

    def __eq__(self, other):
        if not isinstance(other, NormalDist):
            return NotImplemented
        return self._mu == other._mu and self._sigma == other._sigma

    def __hash__(self):
        return hash((self._mu, self._sigma))

    def __repr__(self):
        return f"{type(self).__name__}(mu={self._mu!r}, sigma={self._sigma!r})"
