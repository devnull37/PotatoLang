"""numpy interpolation, convolution, histograms."""
import _np
import numpy as np


def interp(x, xp, fp, left=None, right=None, period=None):
    x = np.asarray(x, np.float64)
    xp = np.asarray(xp, np.float64)
    fp = np.asarray(fp)
    fp = fp.astype(np.complex128 if fp.dtype.kind == "c" else np.float64)
    if xp.ndim != 1 or fp.ndim != 1:
        raise ValueError("object too deep for desired array")
    if xp.size != fp.size:
        raise ValueError("fp and xp are not of the same length.")
    if xp.size == 0:
        raise ValueError("array of sample points is empty")
    if period is not None:
        period = _abs(period)
        x = x % period
        xp = xp % period
        order = np.argsort(xp)
        xp, fp = xp[order], fp[order]
        xp = np.concatenate((xp[-1:] - period, xp, xp[0:1] + period))
        fp = np.concatenate((fp[-1:], fp, fp[0:1]))
    n = xp.size
    low = fp[0] if left is None or period is not None else left
    high = fp[-1] if right is None or period is not None else right
    if n == 1:
        r = np.where(x < xp[0], low, np.where(x > xp[0], high, fp[0]))
    else:
        j = np.clip(np.searchsorted(xp, x, side="right") - 1, 0, n - 2)
        slope = (fp[j + 1] - fp[j]) / (xp[j + 1] - xp[j])
        r = slope * (x - xp[j]) + fp[j]
        r = np.where(x == xp[j], fp[j], r)
        r = np.where(x == xp[-1], fp[-1], r)
        r = np.where(x < xp[0], low, r)
        r = np.where(x > xp[-1], high, r)
        r = np.where(np.isnan(x), x, r)
    return r[()]


_abs = abs


def _slide(a, v, lo, hi):
    n, m = a.size, v.size
    rv = v[::-1]
    out = []
    for k in range(lo, hi):
        s = max(0, k - m + 1)
        t = min(n, k + 1)
        out.append(np.dot(a[s:t], rv[m - 1 - k + s:m - 1 - k + t]))
    return np.array(out, _result_dtype(a, v))


def _result_dtype(a, v):
    return np.promote_types(a.dtype, v.dtype)


def _bounds(n, m, mode):
    if mode in ("full", 2):
        return 0, n + m - 1
    if mode in ("same", 1):
        start = (_min(n, m) - 1) // 2
        return start, start + _max(n, m)
    if mode in ("valid", 0):
        return _min(n, m) - 1, _max(n, m)
    raise ValueError(f"mode must be one of 'valid', 'same', or 'full' (got '{mode}')")


_min, _max = min, max


def convolve(a, v, mode="full"):
    a, v = np.atleast_1d(a), np.atleast_1d(v)
    if a.size == 0:
        raise ValueError("a cannot be empty")
    if v.size == 0:
        raise ValueError("v cannot be empty")
    if a.ndim > 1 or v.ndim > 1:
        raise ValueError("object too deep for desired array")
    if v.size > a.size:
        a, v = v, a
    t = _result_dtype(a, v)
    a, v = a.astype(t), v.astype(t)
    return _slide(a, v, *_bounds(a.size, v.size, mode))


def correlate(a, v, mode="valid"):
    a, v = np.atleast_1d(a), np.atleast_1d(v)
    if a.size == 0 or v.size == 0:
        raise ValueError("array of sample points is empty")
    t = _result_dtype(a, v)
    a, v = a.astype(t), v.astype(t)
    if v.dtype.kind == "c":
        v = v.conj()
    swapped = v.size > a.size
    if swapped:
        a, v = v, a
    r = _slide(a, v[::-1], *_bounds(a.size, v.size, mode))
    return r[::-1] if swapped else r


def cov(m, y=None, rowvar=True, bias=False, ddof=None, fweights=None, aweights=None, dtype=None):
    if ddof is not None and ddof != int(ddof):
        raise ValueError("ddof must be integer")
    m = np.asarray(m)
    if m.ndim > 2:
        raise ValueError("m has more than 2 dimensions")
    if dtype is None:
        dtype = np.promote_types(m.dtype, np.float64)
    X = np.array(m, ndmin=2, dtype=dtype)
    if not rowvar and m.ndim != 1:
        X = X.T
    if X.shape[0] == 0:
        return np.array([]).reshape(0, 0)
    if y is not None:
        y = np.array(y, ndmin=2, dtype=dtype)
        if y.ndim > 2:
            raise ValueError("y has more than 2 dimensions")
        if not rowvar and y.shape[0] != 1:
            y = y.T
        X = np.concatenate((X, y), axis=0)
    if ddof is None:
        ddof = 1 if not bias else 0
    w = None
    if fweights is not None:
        w = np.asarray(fweights, float)
    if aweights is not None:
        aw = np.asarray(aweights, float)
        w = aw if w is None else w * aw
    avg, w_sum = np.average(X, axis=1, weights=w, returned=True)
    w_sum = w_sum.ravel()[0] if isinstance(w_sum, np.ndarray) else w_sum
    if w is None:
        fact = X.shape[1] - ddof
    elif ddof == 0:
        fact = w_sum
    elif aweights is None:
        fact = w_sum - ddof
    else:
        fact = w_sum - ddof * np.sum(w * np.asarray(aweights, float)) / w_sum
    if fact <= 0:
        fact = 0.0
    X = X - avg[:, None]
    X_T = X.T if w is None else (X * w).T
    c = np.dot(X, X_T.conj())
    c = c * np.true_divide(1, fact)
    return c.squeeze()[()]


def corrcoef(x, y=None, rowvar=True, dtype=None):
    c = np.asarray(cov(x, y, rowvar, dtype=dtype))
    if c.ndim != 2:
        return (c / c)[()]
    d = np.diag(c)
    stddev = np.sqrt(d.real)
    c = c / stddev[:, None]
    c = c / stddev[None, :]
    if c.dtype.kind == "c":
        return c
    return np.clip(c, -1, 1)


def histogram_bin_edges(a, bins=10, range=None, weights=None):
    return histogram(a, bins, range, weights=weights)[1]


def _edges(a, bins, rng):
    if rng is not None:
        lo, hi = rng
        if lo > hi:
            raise ValueError("max must be larger than min in range parameter.")
        if not (np.isfinite(lo) and np.isfinite(hi)):
            raise ValueError(f"supplied range of [{lo}, {hi}] is not finite")
    elif a.size == 0:
        lo, hi = 0, 1
    else:
        lo, hi = a.min(), a.max()
        if not (np.isfinite(lo) and np.isfinite(hi)):
            raise ValueError(f"autodetected range of [{lo}, {hi}] is not finite")
    if lo == hi:
        lo, hi = lo - 0.5, hi + 0.5
    return lo, hi


def histogram(a, bins=10, range=None, density=None, weights=None):
    a = np.asarray(a)
    if a.dtype.kind == "b":
        a = a.astype(np.uint8)
    if weights is not None:
        weights = np.asarray(weights)
        if weights.shape != a.shape:
            raise ValueError("weights should have the same shape as a.")
        weights = weights.ravel()
    a = a.ravel()
    if isinstance(bins, str):
        if bins not in ("auto", "sturges", "sqrt", "rice", "scott", "fd"):
            raise ValueError(f"{bins!r} is not a valid estimator for `bins`")
        lo, hi = _edges(a, 10, range)
        v = a if range is None else a[(a >= lo) & (a <= hi)]
        n = v.size
        width = 0
        if n:
            span = float(v.max()) - float(v.min())
            sturges = span / (np.log2(n) + 1.0)
            if bins == "sturges":
                width = sturges
            elif bins == "sqrt":
                width = span / np.sqrt(n)
            elif bins == "rice":
                width = span / (2.0 * n ** (1.0 / 3))
            elif bins == "scott":
                width = (24.0 * np.pi ** 0.5 / n) ** (1.0 / 3.0) * np.std(v)
            else:
                iqr = np.subtract(*np.percentile(v, [75, 25]))
                width = 2.0 * iqr * n ** (-1.0 / 3.0)
                if bins == "auto":
                    width = _min(width, sturges) if width else sturges
        bins = int(np.ceil((hi - lo) / width)) if width else 1
    if np.ndim(bins) == 0:
        count = bins.__index__()
        if count < 1:
            raise ValueError("`bins` must be positive, when an integer")
        first, last = _edges(a, count, range)
        t = np.result_type(first, last, a)
        if t.kind in "iu":
            t = np.float64
        edges = np.linspace(first, last, count + 1, dtype=t)
        keep = (a >= first) & (a <= last)
        v = a[keep].astype(edges.dtype)
        idx = ((v - first) / (last - first) * count).astype(np.int64)
        idx[idx == count] -= 1
        idx[v < edges[idx]] -= 1
        idx[(v >= edges[idx + 1]) & (idx != count - 1)] += 1
        if weights is None:
            n = np.bincount(idx, minlength=count)
        else:
            n = np.bincount(idx, weights[keep], count).astype(weights.dtype)
    else:
        edges = np.asarray(bins)
        if edges.ndim != 1:
            raise ValueError("`bins` must be 1d, when an array")
        if np.any(edges[:-1] > edges[1:]):
            raise ValueError("`bins` must increase monotonically, when an array")
        order = np.argsort(a, kind="stable")
        sa = a[order]
        cum = np.concatenate((np.searchsorted(sa, edges[:-1], "left"), np.searchsorted(sa, edges[-1:], "right")))
        if weights is None:
            n = np.diff(cum)
        else:
            total = np.concatenate((np.zeros(1, weights.dtype), np.cumsum(weights[order])))
            n = np.diff(total[cum])
    if density:
        db = np.diff(edges).astype(float)
        return n / db / n.sum(), edges
    return n, edges


def histogram2d(x, y, bins=10, range=None, density=None, weights=None):
    x, y = np.asarray(x).ravel(), np.asarray(y).ravel()
    if x.size != y.size:
        raise ValueError("x and y must have the same size.")
    if isinstance(bins, (int, np.integer)):
        bins = [bins, bins]
    elif len(bins) != 2:
        bins = [bins, bins]
    edges, idx = [], []
    for d, (v, b) in enumerate(((x, bins[0]), (y, bins[1]))):
        e = histogram(v, b, None if range is None else range[d])[1].astype(float)
        i = np.searchsorted(e, v, "right")
        i = i - (v == e[-1])
        edges.append(e)
        idx.append(i)
    nx, ny = edges[0].size - 1, edges[1].size - 1
    keep = (idx[0] >= 1) & (idx[0] <= nx) & (idx[1] >= 1) & (idx[1] <= ny)
    flat = (idx[0][keep] - 1) * ny + idx[1][keep] - 1
    w = None if weights is None else np.asarray(weights).ravel()[keep]
    h = np.bincount(flat, w, nx * ny).astype(float).reshape(nx, ny)
    if density:
        h = h / np.diff(edges[0])[:, None] / np.diff(edges[1])[None, :] / h.sum()
    return h, edges[0], edges[1]


def digitize(x, bins, right=False):
    x, bins = np.asarray(x), np.asarray(bins)
    if x.dtype.kind == "c":
        raise TypeError("x may not be complex")
    step = np.diff(bins)
    if np.all(step >= 0):
        mono = 1
    elif np.all(step <= 0):
        mono = -1
    else:
        raise ValueError("bins must be monotonically increasing or decreasing")
    side = "left" if right else "right"
    if mono == -1:
        return len(bins) - np.searchsorted(bins[::-1], x, side=side)
    return np.searchsorted(bins, x, side=side)


def trapezoid(y, x=None, dx=1.0, axis=-1):
    y = np.asarray(y)
    nd = y.ndim
    ax = axis % nd
    if x is None:
        d = dx
    else:
        x = np.asarray(x)
        if x.ndim == 1:
            d = np.diff(x).reshape(tuple(-1 if i == ax else 1 for i in range(nd)))
        else:
            d = np.diff(x, axis=axis)
    hi = (slice(None),) * ax + (slice(1, None),)
    lo = (slice(None),) * ax + (slice(None, -1),)
    return (d * (y[hi] + y[lo]) / 2.0).sum(axis)


trapz = trapezoid


def unwrap(p, discont=None, axis=-1, *, period=6.283185307179586):
    p = np.asarray(p, float)
    if discont is None:
        discont = period / 2
    ax = axis % p.ndim
    dd = np.diff(p, axis=ax)
    low, high = -period / 2, period / 2
    ddmod = np.mod(dd - low, period) + low
    ddmod = np.where((ddmod == low) & (dd > 0), high, ddmod)
    correct = np.where(np.abs(dd) < discont, 0, ddmod - dd)
    out = p.copy()
    hi = (slice(None),) * ax + (slice(1, None),)
    out[hi] = p[hi] + correct.cumsum(ax)
    return out
