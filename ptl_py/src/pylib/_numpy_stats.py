"""numpy statistics, nan functions and differences."""
import _np
import numpy as np
from math import isnan as _isnan


class printoptions:
    def __init__(self, *args, **kwargs):
        self.kwargs = dict(zip(("precision", "threshold", "edgeitems", "linewidth", "suppress"), args))
        self.kwargs.update(kwargs)

    def __enter__(self):
        self.saved = list(np._printoptions)
        keys = ("precision", "suppress", "threshold", "edgeitems", "linewidth", "formatter", "sign", "floatmode")
        for i, k in enumerate(keys):
            if self.kwargs.get(k) is not None:
                np._printoptions[i] = self.kwargs[k]
        return np.get_printoptions()

    def __exit__(self, *exc):
        np._printoptions[:] = self.saved
        return False


def average(a, axis=None, weights=None, returned=False, keepdims=False):
    a = np.asarray(a)
    if weights is None:
        avg = a.mean(axis, keepdims=keepdims)
        total = a.size if axis is None else a.shape[axis]
        scl = np.float64(total)
    else:
        w = np.asarray(weights)
        kind = np.float64 if a.dtype.kind in "iub" else np.promote_types(a.dtype, w.dtype)
        if a.shape != w.shape:
            if axis is None:
                raise TypeError("Axis must be specified when shapes of a and weights differ.")
            ax = axis % a.ndim
            if w.ndim != 1 or w.shape[0] != a.shape[ax]:
                raise ValueError("Shape of weights must be consistent with shape of a along specified axis.")
            w = w.reshape(tuple(-1 if i == ax else 1 for i in range(a.ndim)))
            w = np.broadcast_to(w, a.shape)
        scl = w.sum(axis=axis, dtype=kind, keepdims=keepdims)
        if np.any(scl == 0.0):
            raise ZeroDivisionError("Weights sum to zero, can't be normalized")
        avg = np.multiply(a, w, dtype=kind).sum(axis, keepdims=keepdims) / scl
    if returned:
        if np.shape(scl) != np.shape(avg):
            scl = np.broadcast_to(scl, np.shape(avg)).copy()
        return avg, scl
    return avg


def _quantiles(a, q, top, axis, out, method, keepdims):
    q = np.asarray(q, np.float64) if top == 1 else np.asarray(q, np.float64) / 100
    if np.any((q < 0) | (q > 1)) or np.any(np.isnan(q)):
        raise ValueError("Quantiles must be in the range [0, 1]" if top == 1 else "Percentiles must be in the range [0, 100]")
    r = _np.quantile(a, q, axis, method, keepdims)
    if out is not None:
        _np.assign(out, r)
        return out
    return r


def percentile(a, q, axis=None, out=None, overwrite_input=False, method="linear", keepdims=False, interpolation=None):
    return _quantiles(a, q, 100, axis, out, interpolation or method, keepdims)


def quantile(a, q, axis=None, out=None, overwrite_input=False, method="linear", keepdims=False, interpolation=None):
    return _quantiles(a, q, 1, axis, out, interpolation or method, keepdims)


def _nan_mask(a):
    a = np.asarray(a)
    if a.dtype == np.dtype(object):
        a = a.astype(float)
    return a, np.isnan(a) if a.dtype.kind in "fc" else np.zeros(a.shape, bool)


def nansum(a, axis=None, dtype=None, out=None, keepdims=False):
    a, m = _nan_mask(a)
    return np.sum(np.where(m, 0, a) if m.ndim else (0 if m else a), axis=axis, dtype=dtype, out=out, keepdims=keepdims)


def nanprod(a, axis=None, dtype=None, out=None, keepdims=False):
    a, m = _nan_mask(a)
    return np.prod(np.where(m, 1, a), axis=axis, dtype=dtype, out=out, keepdims=keepdims)


def nancumsum(a, axis=None, dtype=None, out=None):
    a, m = _nan_mask(a)
    return np.cumsum(np.where(m, 0, a), axis=axis, dtype=dtype, out=out)


def nancumprod(a, axis=None, dtype=None, out=None):
    a, m = _nan_mask(a)
    return np.cumprod(np.where(m, 1, a), axis=axis, dtype=dtype, out=out)


def nanmean(a, axis=None, dtype=None, out=None, keepdims=False):
    a, m = _nan_mask(a)
    if a.dtype.kind not in "fc":
        return np.mean(a, axis=axis, dtype=dtype, keepdims=keepdims)
    total = np.sum(np.where(m, 0, a), axis=axis, dtype=dtype, keepdims=keepdims)
    count = np.sum(~m, axis=axis, keepdims=keepdims)
    r = total / count
    if a.dtype.kind in "fc" and r.dtype != a.dtype and dtype is None:
        return r.astype(a.dtype)[()]
    return r


def nanvar(a, axis=None, dtype=None, out=None, ddof=0, keepdims=False):
    a, m = _nan_mask(a)
    if a.dtype.kind not in "fc":
        return np.var(a, axis=axis, dtype=dtype, ddof=ddof, keepdims=keepdims)
    arr = np.where(m, 0, a)
    count = np.sum(~m, axis=axis, keepdims=True)
    avg = np.sum(arr, axis=axis, keepdims=True) / count
    d = np.where(m, 0, arr - avg)
    total = np.sum(d * d if d.dtype.kind != "c" else (d * d.conj()).real, axis=axis, keepdims=keepdims)
    dof = count - ddof
    if not keepdims:
        dof = np.squeeze(dof, axis) if axis is not None else dof.reshape(())
    r = total / dof
    return r[()] if isinstance(r, np.ndarray) and r.ndim == 0 else r


def nanstd(a, axis=None, dtype=None, out=None, ddof=0, keepdims=False):
    return np.sqrt(nanvar(a, axis=axis, dtype=dtype, ddof=ddof, keepdims=keepdims))


def _nan_extreme(a, axis, keepdims, worst, pick):
    a, m = _nan_mask(a)
    try:
        if a.dtype.kind not in "fc":
            return pick(a, axis=axis, keepdims=keepdims)
        r = pick(np.where(m, worst, a), axis=axis, keepdims=keepdims)
    except ValueError as e:
        if "zero-size" not in str(e):
            raise
        raise ValueError(str(e).replace("maximum", "fmax").replace("minimum", "fmin")) from None
    empty = np.all(m, axis=axis, keepdims=keepdims)
    if np.any(empty):
        r = np.where(empty, np.nan, r)[()]
    return r


def nanmin(a, axis=None, out=None, keepdims=False):
    return _nan_extreme(a, axis, keepdims, np.inf, np.min)


def nanmax(a, axis=None, out=None, keepdims=False):
    return _nan_extreme(a, axis, keepdims, -np.inf, np.max)


def _nan_arg(a, axis, worst, pick, keepdims):
    a, m = _nan_mask(a)
    if np.any(np.all(m, axis=axis)):
        raise ValueError("All-NaN slice encountered")
    return pick(np.where(m, worst, a), axis=axis, keepdims=keepdims)


def nanargmin(a, axis=None, out=None, *, keepdims=False):
    return _nan_arg(a, axis, np.inf, np.argmin, keepdims)


def nanargmax(a, axis=None, out=None, *, keepdims=False):
    return _nan_arg(a, axis, -np.inf, np.argmax, keepdims)


def _nan_lanes(a, axis, keepdims, f):
    a = np.asarray(a, np.float64)
    if axis is None:
        v = a.ravel()
        r = f(v[~np.isnan(v)])
        return np.full((1,) * a.ndim, r)[()] if keepdims else r
    moved = np.moveaxis(a, axis, -1)
    lead = moved.shape[:-1]
    count = 1
    for d in lead:
        count *= d
    rows = moved.reshape(count, moved.shape[-1])
    res = []
    for i in range(count):
        v = rows[i]
        res.append(f(v[~np.isnan(v)]))
    res = np.asarray(res)
    res = res.reshape(res.shape[1:][::-1] + lead) if res.ndim == 1 else np.moveaxis(res, 0, -1).reshape(res.shape[1:] + lead)
    if keepdims:
        res = np.expand_dims(res, axis % a.ndim + res.ndim - len(lead))
    return res


def nanmedian(a, axis=None, out=None, overwrite_input=False, keepdims=False):
    return _nan_lanes(a, axis, keepdims, lambda v: np.median(v) if v.size else np.float64(np.nan))


def nanpercentile(a, q, axis=None, out=None, overwrite_input=False, method="linear", keepdims=False):
    shape = np.asarray(q).shape
    return _nan_lanes(a, axis, keepdims, lambda v: percentile(v, q, method=method) if v.size else np.full(shape, np.nan)[()])


def nanquantile(a, q, axis=None, out=None, overwrite_input=False, method="linear", keepdims=False):
    shape = np.asarray(q).shape
    return _nan_lanes(a, axis, keepdims, lambda v: quantile(v, q, method=method) if v.size else np.full(shape, np.nan)[()])


def diff(a, n=1, axis=-1, prepend=None, append=None):
    if n == 0:
        return a
    if n < 0:
        raise ValueError("order must be non-negative but got " + repr(n))
    a = np.asarray(a)
    if a.ndim == 0:
        raise ValueError("diff requires input that is at least one dimensional")
    ax = axis % a.ndim
    parts = []
    for extra in (prepend, a, append):
        if extra is None:
            continue
        x = np.asarray(extra)
        if x.ndim == 0:
            x = np.broadcast_to(x, a.shape[:ax] + (1,) + a.shape[ax + 1:])
        parts.append(x)
    if len(parts) > 1:
        a = np.concatenate(parts, ax)
    hi = (slice(None),) * ax + (slice(1, None),)
    lo = (slice(None),) * ax + (slice(None, -1),)
    for _ in range(n):
        a = a[hi] != a[lo] if a.dtype.kind == "b" else a[hi] - a[lo]
    return a


def ediff1d(ary, to_end=None, to_begin=None):
    r = diff(np.asarray(ary).ravel())
    parts = [x for x in (to_begin, r, to_end) if x is not None]
    return np.concatenate([np.asarray(p).ravel() for p in parts]) if len(parts) > 1 else r


def gradient(f, *varargs, axis=None, edge_order=1):
    f = np.asarray(f)
    n = f.ndim
    if axis is None:
        axes = tuple(range(n))
    else:
        axes = tuple(x % n for x in ((axis,) if isinstance(axis, int) else axis))
    if not varargs:
        spacing = [1.0] * len(axes)
    elif len(varargs) == 1 and np.ndim(varargs[0]) == 0:
        spacing = [varargs[0]] * len(axes)
    elif len(varargs) == len(axes):
        spacing = []
        for i, d in enumerate(varargs):
            d = np.asarray(d)
            if d.ndim:
                if d.ndim != 1 or d.size != f.shape[axes[i]]:
                    raise ValueError("when 1d, distances must match the length of the corresponding dimension")
                if d.dtype.kind in "iu":
                    d = d.astype(np.float64)
                steps = diff(d)
                spacing.append(steps[0] if np.all(steps == steps[0]) else steps)
            else:
                spacing.append(d[()])
    else:
        raise TypeError("invalid number of arguments")
    if edge_order > 2:
        raise ValueError("'edge_order' greater than 2 not supported")
    if f.dtype.kind in "iub":
        f = f.astype(np.float64)
    out = []
    for ax, h in zip(axes, spacing):
        if f.shape[ax] < edge_order + 1:
            raise ValueError("Shape of array too small to calculate a numerical gradient, at least (edge_order + 1) elements are required.")
        def at(*s):
            return (slice(None),) * ax + (slice(*s),)
        g = np.empty_like(f)
        uniform = np.ndim(h) == 0
        if uniform:
            g[at(1, -1)] = (f[at(2, None)] - f[at(None, -2)]) / (2.0 * h)
        else:
            shape = tuple(-1 if i == ax else 1 for i in range(n))
            d1, d2 = h[:-1].reshape(shape), h[1:].reshape(shape)
            a = -d2 / (d1 * (d1 + d2))
            b = (d2 - d1) / (d1 * d2)
            c = d1 / (d2 * (d1 + d2))
            g[at(1, -1)] = a * f[at(None, -2)] + b * f[at(1, -1)] + c * f[at(2, None)]
        first = (slice(None),) * ax
        if edge_order == 1:
            h0 = h if uniform else h[0]
            h1 = h if uniform else h[-1]
            g[first + (0,)] = (f[first + (1,)] - f[first + (0,)]) / h0
            g[first + (-1,)] = (f[first + (-1,)] - f[first + (-2,)]) / h1
        else:
            if uniform:
                a, b, c = -1.5 / h, 2.0 / h, -0.5 / h
            else:
                x1, x2 = h[0], h[1]
                a = -(2.0 * x1 + x2) / (x1 * (x1 + x2))
                b = (x1 + x2) / (x1 * x2)
                c = -x1 / (x2 * (x1 + x2))
            g[first + (0,)] = a * f[first + (0,)] + b * f[first + (1,)] + c * f[first + (2,)]
            if uniform:
                a, b, c = 0.5 / h, -2.0 / h, 1.5 / h
            else:
                x1, x2 = h[-2], h[-1]
                a = x2 / (x1 * (x1 + x2))
                b = -(x2 + x1) / (x1 * x2)
                c = (2.0 * x2 + x1) / (x2 * (x1 + x2))
            g[first + (-1,)] = a * f[first + (-3,)] + b * f[first + (-2,)] + c * f[first + (-1,)]
        out.append(g)
    return out[0] if len(axes) == 1 else tuple(out)
