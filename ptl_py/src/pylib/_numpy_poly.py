"""numpy polynomials."""
import _np
import numpy as np


def polyval(p, x):
    if isinstance(p, poly1d):
        p = p.coeffs
    p = np.asarray(p)
    if isinstance(x, poly1d):
        y = poly1d([0])
        for c in p:
            y = y * x + c
        return y
    x = np.asarray(x)
    y = np.zeros_like(x)
    for i in range(p.shape[0]):
        y = y * x + p[i]
    return y[()]


def polyfit(x, y, deg, rcond=None, full=False, w=None, cov=False):
    from numpy.linalg import lstsq, inv
    order = int(deg) + 1
    x = np.asarray(x) + 0.0
    y = np.asarray(y) + 0.0
    if deg < 0:
        raise ValueError("expected deg >= 0")
    if x.ndim != 1:
        raise TypeError("expected 1D vector for x")
    if x.size == 0:
        raise TypeError("expected non-empty vector for x")
    if y.ndim < 1 or y.ndim > 2:
        raise TypeError("expected 1D or 2D array for y")
    if x.shape[0] != y.shape[0]:
        raise TypeError("expected x and y to have same length")
    if rcond is None:
        rcond = len(x) * 2.220446049250313e-16
    lhs = np.vander(x, order)
    rhs = y
    if w is not None:
        w = np.asarray(w) + 0.0
        lhs = lhs * w[:, None]
        rhs = rhs * w if rhs.ndim == 1 else rhs * w[:, None]
    scale = np.sqrt((lhs * lhs).sum(axis=0))
    scale = np.where(scale == 0, 1.0, scale)
    lhs = lhs / scale
    c, resids, rank, s = lstsq(lhs, rhs, rcond)
    c = (c.T / scale).T
    if full:
        return c, resids, rank, s, rcond
    if not cov:
        return c
    base = inv(np.dot(lhs.T, lhs)) / np.outer(scale, scale)
    if cov == "unscaled":
        fac = 1
    else:
        if len(x) <= order:
            raise ValueError("the number of data points must exceed order to scale the covariance matrix")
        fac = resids / (len(x) - order)
    return c, base * fac


def roots(p):
    from numpy.linalg import eigvals
    p = np.atleast_1d(p)
    if p.ndim != 1:
        raise ValueError("Input must be a rank-1 array.")
    nz = np.nonzero(p)[0]
    if nz.size == 0:
        return np.array([])
    zeros = p.size - int(nz[-1]) - 1
    p = p[int(nz[0]):int(nz[-1]) + 1]
    if p.dtype.kind not in "fc":
        p = p.astype(float)
    n = p.size
    if n > 1:
        A = np.diag(np.ones((n - 2,), p.dtype), -1)
        A[0, :] = -p[1:] / p[0]
        r = eigvals(A)
        if p.dtype.kind != "c" and np.all(r.imag == 0):
            r = r.real
    else:
        r = np.array([])
    return np.concatenate((r, np.zeros(zeros, r.dtype)))


def poly(seq_of_zeros):
    z = np.asarray(seq_of_zeros)
    if z.ndim == 2 and z.shape[0] == z.shape[1] and z.shape[0]:
        from numpy.linalg import eigvals
        z = eigvals(z)
    a = np.ones((1,), z.dtype if z.dtype.kind in "fc" else float)
    for root in z:
        a = np.convolve(a, np.array([1, -root], a.dtype if not isinstance(root, complex) else complex))
    return a


class poly1d:
    def __init__(self, c_or_r, r=False, variable=None):
        if isinstance(c_or_r, poly1d):
            c_or_r = c_or_r.coeffs
        c = np.atleast_1d(c_or_r)
        if r:
            c = poly(c)
        if c.ndim > 1:
            raise ValueError("Polynomial must be 1d only.")
        c = np.trim_zeros(c, trim="f")
        self.coeffs = c if c.size else np.array([0], c.dtype)
        self.variable = variable or "x"

    coef = c = coefficients = property(lambda self: self.coeffs)
    o = order = property(lambda self: len(self.coeffs) - 1)
    r = roots = property(lambda self: roots(self.coeffs))

    def __call__(self, val):
        return polyval(self.coeffs, val)

    def __len__(self):
        return self.order

    def __getitem__(self, power):
        return self.coeffs[self.order - power] if 0 <= power <= self.order else self.coeffs.dtype.type(0)

    def __array__(self):
        return self.coeffs

    def __repr__(self):
        return "poly1d(" + repr(self.coeffs)[6:-1] + ")"

    def __neg__(self):
        return poly1d(-self.coeffs)

    def _other(self, other):
        return np.atleast_1d(other.coeffs if isinstance(other, poly1d) else other)

    def __mul__(self, other):
        if np.isscalar(other):
            return poly1d(self.coeffs * other)
        return poly1d(np.convolve(self.coeffs, self._other(other)))

    __rmul__ = __mul__

    def __add__(self, other):
        a, b = self.coeffs, self._other(other)
        n = max(a.size, b.size)
        a = np.concatenate((np.zeros(n - a.size, a.dtype), a))
        b = np.concatenate((np.zeros(n - b.size, b.dtype), b))
        return poly1d(a + b)

    __radd__ = __add__

    def __sub__(self, other):
        return self + -poly1d(self._other(other))

    def __rsub__(self, other):
        return -self + other

    def __pow__(self, n):
        out = poly1d([1])
        for _ in range(n):
            out = out * self
        return out

    def __eq__(self, other):
        return isinstance(other, poly1d) and self.coeffs.shape == other.coeffs.shape and bool((self.coeffs == other.coeffs).all())

    def deriv(self, m=1):
        c = self.coeffs
        for _ in range(m):
            c = c[:-1] * np.arange(c.size - 1, 0, -1)
        return poly1d(c)

    def integ(self, m=1, k=0):
        c = self.coeffs
        for _ in range(m):
            c = np.concatenate((c / np.arange(c.size, 0, -1), np.atleast_1d(k)))
        return poly1d(c)


def polyder(p, m=1):
    r = poly1d(p).deriv(m)
    return r if isinstance(p, poly1d) else r.coeffs


def polyint(p, m=1, k=None):
    r = poly1d(p).integ(m, 0 if k is None else k)
    return r if isinstance(p, poly1d) else r.coeffs


def polyadd(a, b):
    r = poly1d(a) + poly1d(b)
    return r if isinstance(a, poly1d) or isinstance(b, poly1d) else r.coeffs


def polymul(a, b):
    r = poly1d(a) * poly1d(b)
    return r if isinstance(a, poly1d) or isinstance(b, poly1d) else r.coeffs


def polysub(a, b):
    r = poly1d(a) - poly1d(b)
    return r if isinstance(a, poly1d) or isinstance(b, poly1d) else r.coeffs
