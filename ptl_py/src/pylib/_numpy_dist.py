"""numpy.random distributions built on the primitive draws."""
import _np
import numpy as np
from math import log, log1p, exp, expm1, sqrt, ceil


def _check(value, bad, message):
    if np.any(bad(np.asarray(value))):
        raise ValueError(message)


class _Dist:
    def _uniform(self):
        return _np.draw(self._state, "double", 1, None, None).item()

    def _gauss(self):
        return _np.draw(self._state, "gauss", 1, None, None).item()

    def _expo(self):
        return _np.draw(self._state, "exp", 1, None, None).item()

    def _sample(self, size, params, one, dtype=np.float64):
        """Call `one(*params)` for each element of the broadcast shape."""
        arrays = [np.asarray(p) for p in params]
        shape = np.broadcast_shapes(*[a.shape for a in arrays])
        if size is None and shape == ():
            return one(*[a.item() for a in arrays])
        if size is not None:
            out = (int(size),) if isinstance(size, (int, np.integer)) else tuple(int(d) for d in size)
            shape = out
        n = 1
        for d in shape:
            n *= d
        result = np.empty(n, dtype)
        columns = [np.broadcast_to(a, shape).ravel().tolist() for a in arrays]
        for i in range(n):
            result[i] = one(*[c[i] for c in columns])
        return result.reshape(shape)

    def _gamma(self, shape):
        if shape == 1.0:
            return self._expo()
        if shape == 0.0:
            return 0.0
        if shape < 1.0:
            while True:
                u = self._uniform()
                v = self._expo()
                if u <= 1.0 - shape:
                    x = u ** (1.0 / shape)
                    if x <= v:
                        return x
                else:
                    y = -log((1 - u) / shape)
                    x = (1.0 - shape + shape * y) ** (1.0 / shape)
                    if x <= v + y:
                        return x
        b = shape - 1.0 / 3.0
        c = 1.0 / sqrt(9 * b)
        while True:
            x = self._gauss()
            v = 1.0 + c * x
            if v <= 0.0:
                continue
            v = v * v * v
            u = self._uniform()
            if u < 1.0 - 0.0331 * (x * x) * (x * x):
                return b * v
            if u == 0.0 or log(u) < 0.5 * x * x + b * (1.0 - v + log(v)):
                return b * v

    def _beta(self, a, b):
        if a <= 1.0 and b <= 1.0:
            while True:
                u = self._uniform()
                v = self._uniform()
                x = u ** (1.0 / a)
                y = v ** (1.0 / b)
                total = x + y
                if total <= 1.0 and u + v > 0.0:
                    if x > 0 and y > 0:
                        return x / total
                    lx = log(u) / a
                    ly = log(v) / b
                    top = max(lx, ly)
                    lx -= top
                    ly -= top
                    return exp(lx - log(exp(lx) + exp(ly)))
        x = self._gamma(a)
        y = self._gamma(b)
        return x / (x + y)

    def standard_gamma(self, shape, size=None):
        _check(shape, lambda a: a < 0, "shape < 0")
        return self._sample(size, [shape], lambda k: self._gamma(float(k)))

    def gamma(self, shape, scale=1.0, size=None):
        _check(shape, lambda a: a < 0, "shape < 0")
        _check(scale, lambda a: a < 0, "scale < 0")
        return self._sample(size, [shape, scale], lambda k, s: s * self._gamma(float(k)))

    def beta(self, a, b, size=None):
        _check(a, lambda x: x <= 0, "a <= 0")
        _check(b, lambda x: x <= 0, "b <= 0")
        return self._sample(size, [a, b], lambda x, y: self._beta(float(x), float(y)))

    def chisquare(self, df, size=None):
        _check(df, lambda a: a <= 0, "df <= 0")
        return self._sample(size, [df], lambda k: 2.0 * self._gamma(k / 2.0))

    def f(self, dfnum, dfden, size=None):
        _check(dfnum, lambda a: a <= 0, "dfnum <= 0")
        _check(dfden, lambda a: a <= 0, "dfden <= 0")

        def one(n, d):
            top = 2.0 * self._gamma(n / 2.0) * d
            return top / (2.0 * self._gamma(d / 2.0) * n)

        return self._sample(size, [dfnum, dfden], one)

    def standard_cauchy(self, size=None):
        def one():
            x = self._gauss()
            return x / self._gauss()

        return self._sample(size, [], one)

    def standard_t(self, df, size=None):
        _check(df, lambda a: a <= 0, "df <= 0")

        def one(k):
            x = self._gauss()
            return sqrt(k / 2) * x / sqrt(self._gamma(k / 2))

        return self._sample(size, [df], one)

    def pareto(self, a, size=None):
        _check(a, lambda x: x <= 0, "a <= 0")
        return self._sample(size, [a], lambda k: expm1(self._expo() / k))

    def weibull(self, a, size=None):
        _check(a, lambda x: x < 0, "a < 0")
        return self._sample(size, [a], lambda k: 0.0 if k == 0 else self._expo() ** (1.0 / k))

    def power(self, a, size=None):
        _check(a, lambda x: x <= 0, "a <= 0")
        return self._sample(size, [a], lambda k: (-expm1(-self._expo())) ** (1.0 / k))

    def rayleigh(self, scale=1.0, size=None):
        _check(scale, lambda x: x < 0, "scale < 0")
        return self._sample(size, [scale], lambda s: s * sqrt(2.0 * self._expo()))

    def laplace(self, loc=0.0, scale=1.0, size=None):
        _check(scale, lambda x: x < 0, "scale < 0")

        def one(m, s):
            while True:
                u = self._uniform()
                if u >= 0.5:
                    return m - s * log(2.0 - u - u)
                if u > 0.0:
                    return m + s * log(u + u)

        return self._sample(size, [loc, scale], one)

    def logistic(self, loc=0.0, scale=1.0, size=None):
        _check(scale, lambda x: x < 0, "scale < 0")

        def one(m, s):
            while True:
                u = self._uniform()
                if u > 0.0:
                    return m + s * log(u / (1.0 - u))

        return self._sample(size, [loc, scale], one)

    def gumbel(self, loc=0.0, scale=1.0, size=None):
        _check(scale, lambda x: x < 0, "scale < 0")

        def one(m, s):
            while True:
                u = 1.0 - self._uniform()
                if u < 1.0:
                    return m - s * log(-log(u))

        return self._sample(size, [loc, scale], one)

    def triangular(self, left, mode, right, size=None):
        if np.any(np.asarray(left) > np.asarray(mode)):
            raise ValueError("left > mode")
        if np.any(np.asarray(mode) > np.asarray(right)):
            raise ValueError("mode > right")
        if np.any(np.asarray(left) == np.asarray(right)):
            raise ValueError("left == right")

        def one(lo, m, hi):
            base = hi - lo
            u = self._uniform()
            if u <= (m - lo) / base:
                return lo + sqrt(u * ((m - lo) * base))
            return hi - sqrt((1.0 - u) * ((hi - m) * base))

        return self._sample(size, [left, mode, right], one)

    def geometric(self, p, size=None):
        _check(p, lambda x: ~((x > 0) & (x <= 1)), "p <= 0, p > 1 or p contains NaNs")

        def one(q):
            if q >= 0.333333333333333333333333:
                k = 1
                total = prod = q
                u = self._uniform()
                while u > total:
                    prod *= 1.0 - q
                    total += prod
                    k += 1
                return k
            return int(ceil(-self._expo() / log1p(-q)))

        return self._sample(size, [p], one, np.int64)

    def negative_binomial(self, n, p, size=None):
        _check(n, lambda x: x <= 0, "n <= 0")
        _check(p, lambda x: ~((x > 0) & (x <= 1)), "p < 0, p > 1 or p is NaN")

        def one(k, q):
            lam = self._gamma(float(k)) * ((1 - q) / q)
            return _np.draw(self._state, "poisson", 1, lam, None).item()

        return self._sample(size, [n, p], one, np.int64)

    def multinomial(self, n, pvals, size=None):
        p = np.asarray(pvals, float)
        _check(p, lambda x: ~((x >= 0) & (x <= 1)), "pvals < 0, pvals > 1 or pvals contains NaNs")
        if p[:-1].sum() > 1.0 + 1e-12:
            raise ValueError("sum(pvals[:-1]) > 1.0")
        probs = p.tolist()
        d = len(probs)

        def one():
            counts = [0] * d
            left = int(n)
            rest = 1.0
            for j in range(d - 1):
                counts[j] = _np.draw(self._state, "binomial", 1, left, min(max(probs[j] / rest, 0.0), 1.0)).item()
                left -= counts[j]
                if left <= 0:
                    break
                rest -= probs[j]
            if left > 0:
                counts[d - 1] = left
            return counts

        if size is None:
            return np.array(one(), np.int64)
        shape = (int(size),) if isinstance(size, (int, np.integer)) else tuple(int(x) for x in size)
        total = 1
        for x in shape:
            total *= x
        return np.array([one() for _ in range(total)], np.int64).reshape(shape + (d,))

    def dirichlet(self, alpha, size=None):
        a = np.asarray(alpha, float)
        _check(a, lambda x: x <= 0, "alpha <= 0")
        ks = a.tolist()

        def one():
            row = [self._gamma(k) for k in ks]
            total = 0.0
            for x in row:
                total += x
            inv = 1 / total
            return [x * inv for x in row]

        if size is None:
            return np.array(one())
        shape = (int(size),) if isinstance(size, (int, np.integer)) else tuple(int(x) for x in size)
        total = 1
        for x in shape:
            total *= x
        return np.array([one() for _ in range(total)]).reshape(shape + (len(ks),))

    def multivariate_normal(self, mean, cov, size=None, check_valid="warn", tol=1e-8, **kwargs):
        mean = np.asarray(mean, float)
        cov = np.asarray(cov, float)
        if mean.ndim != 1:
            raise ValueError("mean must be 1 dimensional")
        if cov.ndim != 2 or cov.shape[0] != cov.shape[1]:
            raise ValueError("cov must be 2 dimensional and square")
        if mean.shape[0] != cov.shape[0]:
            raise ValueError("mean and cov must have same length")
        if size is None:
            shape = ()
        elif isinstance(size, (int, np.integer)):
            shape = (int(size),)
        else:
            shape = tuple(int(x) for x in size)
        u, s, vh = np.linalg.svd(cov)
        x = self.standard_normal(shape + (mean.shape[0],))
        x = x.reshape(-1, mean.shape[0])
        x = x @ self._factor(u, s, vh) + mean
        return x.reshape(shape + (mean.shape[0],))
