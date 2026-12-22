"""Index-trick objects, window functions and other small numpy helpers."""
import _np
import numpy as np
from collections import namedtuple
from math import frexp as _frexp


def _span(s, as_float=False):
    start, step = s.start, s.step
    if start is None:
        start = 0
    if step is None:
        step = 1
    if isinstance(step, complex):
        return np.linspace(start, s.stop, int(abs(step)))
    return np.arange(start, s.stop, step, float if as_float else None)


class _Grid:
    def __init__(self, sparse):
        self.sparse = sparse

    def __getitem__(self, key):
        if isinstance(key, slice):
            return _span(key)
        floating = any(isinstance(v, (float, complex)) for s in key for v in (s.start, s.stop, s.step))
        axes = [_span(s, floating) for s in key]
        shapes = [a.size for a in axes]
        out = []
        for i, a in enumerate(axes):
            shape = [1] * len(axes)
            shape[i] = a.size
            a = a.reshape(shape)
            out.append(a if self.sparse else np.broadcast_to(a, shapes).copy())
        return tuple(out) if self.sparse else np.stack(out)


class _Joiner:
    def __init__(self, columns):
        self.columns = columns

    def __getitem__(self, key):
        parts = key if isinstance(key, tuple) else (key,)
        out = []
        for p in parts:
            a = _span(p) if isinstance(p, slice) else np.asarray(p)
            if self.columns:
                a = a.reshape(-1, 1) if a.ndim < 2 else a
            elif a.ndim == 0:
                a = a.reshape(1)
            out.append(a)
        return np.concatenate(out, axis=-1 if self.columns else 0)


class _Index:
    def __init__(self, tupled):
        self.tupled = tupled

    def __getitem__(self, key):
        return (key,) if self.tupled and not isinstance(key, tuple) else key


mgrid, ogrid = _Grid(False), _Grid(True)
r_, c_ = _Joiner(False), _Joiner(True)
s_, index_exp = _Index(False), _Index(True)


def diagflat(v, k=0):
    return np.diag(np.asarray(v).ravel(), k)


def geomspace(start, stop, num=50, endpoint=True, dtype=None, axis=0):
    start, stop = np.asarray(start), np.asarray(stop)
    if np.any(start == 0) or np.any(stop == 0):
        raise ValueError("Geometric sequence cannot include zero")
    sign = np.sign(start)
    a, b = start / sign, stop / sign
    out = np.logspace(np.log10(a * 1.0), np.log10(b * 1.0), num, endpoint=endpoint, axis=0)
    if num > 0:
        out[0] = a
        if num > 1 and endpoint:
            out[-1] = b
    out = out * sign
    if axis != 0:
        out = np.moveaxis(out, 0, axis)
    return out if dtype is None else out.astype(dtype)


def _window(M, f):
    if M < 1:
        return np.array([], float)
    if M == 1:
        return np.ones(1, float)
    return f(np.arange(1 - M, M, 2), M - 1)


def hanning(M):
    return _window(M, lambda n, d: 0.5 + 0.5 * np.cos(np.pi * n / d))


def hamming(M):
    return _window(M, lambda n, d: 0.54 + 0.46 * np.cos(np.pi * n / d))


def blackman(M):
    return _window(M, lambda n, d: 0.42 + 0.5 * np.cos(np.pi * n / d) + 0.08 * np.cos(2.0 * np.pi * n / d))


def bartlett(M):
    return _window(M, lambda n, d: np.where(n <= 0, 1 + n / d, 1 - n / d))


UniqueAllResult = namedtuple("UniqueAllResult", "values indices inverse_indices counts")
UniqueCountsResult = namedtuple("UniqueCountsResult", "values counts")
UniqueInverseResult = namedtuple("UniqueInverseResult", "values inverse_indices")


def unique_all(x):
    values, index, inverse, counts = np.unique(x, return_index=True, return_inverse=True, return_counts=True)
    return UniqueAllResult(values, index, inverse, counts)


def unique_counts(x):
    return UniqueCountsResult(*np.unique(x, return_counts=True))


def unique_inverse(x):
    return UniqueInverseResult(*np.unique(x, return_inverse=True))


def unique_values(x):
    return np.unique(x)


def unstack(x, axis=0):
    x = np.asarray(x)
    if x.ndim == 0:
        raise ValueError("Input array must be at least 1-d.")
    return tuple(np.moveaxis(x, axis, 0))


def block(arrays):
    def depth(x):
        return 1 + max([depth(y) for y in x], default=0) if isinstance(x, list) else 0

    def leaves(x):
        return [z for y in x for z in leaves(y)] if isinstance(x, list) else [x]

    levels = depth(arrays)
    ndim = max([np.asarray(z).ndim for z in leaves(arrays)] + [levels])

    def build(x, level):
        if not isinstance(x, list):
            a = np.asarray(x)
            return a.reshape((1,) * (ndim - a.ndim) + a.shape)
        return np.concatenate([build(y, level + 1) for y in x], axis=level - levels)

    return build(arrays, 0)


def sort_complex(a):
    return np.sort(np.asarray(a), kind="stable").astype(complex)


def binary_repr(num, width=None):
    num = int(num)
    if num >= 0:
        return bin(num)[2:].zfill(width or 0)
    if width is None:
        return "-" + bin(-num)[2:]
    return bin((1 << width) + num)[2:].zfill(width)


def base_repr(number, base=2, padding=0):
    digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    if base > len(digits):
        raise ValueError("Bases greater than 36 not handled in base_repr.")
    if base < 2:
        raise ValueError("Bases less than 2 not handled in base_repr.")
    num, out = abs(int(number)), []
    while num:
        num, d = divmod(num, base)
        out.append(digits[d])
    out.extend("0" * padding)
    return ("-" if number < 0 else "") + "".join(reversed(out or "0"))


def geterr():
    return {"divide": "warn", "over": "warn", "under": "ignore", "invalid": "warn"}


def array_equiv(a1, a2):
    a1, a2 = np.asarray(a1), np.asarray(a2)
    try:
        return bool(np.all(a1 == a2))
    except ValueError:
        return False


def astype(x, dtype, copy=True):
    return x.astype(dtype)


def may_share_memory(a, b, max_work=None):
    return _np.may_share_memory(a, b)


def setflags(a, write=None, align=None, uic=None):
    if write is not None:
        _np.set_lock(a, not write)


def asarray_chkfinite(a, dtype=None, order=None):
    a = np.asarray(a, dtype)
    if a.dtype.kind in "fc" and not np.all(np.isfinite(a)):
        raise ValueError("array must not contain infs or NaNs")
    return a


def bitwise_count(x):
    a = np.asarray(x)
    if a.dtype.kind not in "iub":
        raise TypeError("ufunc 'bitwise_count' not supported for the input types, and the inputs could not be safely coerced to any supported types according to the casting rule ''safe''")
    out = np.array([bin(abs(v)).count("1") for v in a.ravel().tolist()], np.uint8).reshape(a.shape)
    return out[()] if a.ndim == 0 else out


def modf(x):
    a = np.asarray(x, float)
    whole = np.trunc(a)
    frac = np.where(np.isinf(a), np.copysign(0.0, a), a - whole)
    frac = np.copysign(frac, a)
    if a.ndim == 0:
        return frac[()], whole[()]
    return frac, whole


def frexp(x):
    a = np.asarray(x, float)
    pairs = [_frexp(v) for v in a.ravel().tolist()]
    m = np.array([p[0] for p in pairs], float).reshape(a.shape)
    e = np.array([p[1] for p in pairs], np.int32).reshape(a.shape)
    if a.ndim == 0:
        return m[()], e[()]
    return m, e


def ldexp(x, i):
    return np.asarray(x) * np.power(2.0, i)


def sliding_window_view(x, window_shape, axis=None):
    x = np.asarray(x)
    shape = (window_shape,) if isinstance(window_shape, (int, np.integer)) else tuple(window_shape)
    if axis is None:
        axes = tuple(range(x.ndim))
        if len(shape) != len(axes):
            raise ValueError(f"Since axis is `None`, must provide window_shape for all dimensions of `x`; got {len(shape)} window_shape elements and `x.ndim` is {x.ndim}.")
    else:
        axes = (axis,) if isinstance(axis, (int, np.integer)) else tuple(axis)
        axes = tuple(a % x.ndim for a in axes)
    lead = list(x.shape)
    for size, ax in zip(shape, axes):
        if size < 0:
            raise ValueError("`window_shape` cannot contain negative values")
        if lead[ax] < size:
            raise ValueError("window shape cannot be larger than input array shape")
        lead[ax] -= size - 1
    offsets = np.indices(tuple(lead) + shape)
    index = [offsets[d] for d in range(x.ndim)]
    for k, ax in enumerate(axes):
        index[ax] = index[ax] + offsets[x.ndim + k]
    return x[tuple(index)]


class _StrideTricks:
    sliding_window_view = staticmethod(sliding_window_view)


class lib:
    stride_tricks = _StrideTricks


class flagsobj:
    def __init__(self, a):
        self.a = a

    def _all(self):
        a = self.a
        c = f = True
        want = a.itemsize
        for d, s in zip(reversed(a.shape), reversed(a.strides)):
            if d != 1 and s != want:
                c = False
            want *= d
        want = a.itemsize
        for d, s in zip(a.shape, a.strides):
            if d != 1 and s != want:
                f = False
            want *= d
        empty = a.size == 0
        return {"C_CONTIGUOUS": c or empty, "F_CONTIGUOUS": f or empty, "OWNDATA": a.base is None, "WRITEABLE": a._lock == 0, "ALIGNED": True, "WRITEBACKIFCOPY": False}

    def __getitem__(self, key):
        return self._all()[key]

    def __setitem__(self, key, value):
        if key not in ("WRITEABLE", "W"):
            raise KeyError("Unknown flag")
        _np.set_lock(self.a, not value)

    def __setattr__(self, name, value):
        if name == "writeable":
            _np.set_lock(self.a, not value)
        elif name == "a":
            object.__setattr__(self, name, value)
        else:
            raise AttributeError(f"attribute '{name}' of 'numpy._core.multiarray.flagsobj' objects is not writable")

    def __getattr__(self, name):
        table = self._all()
        key = {"c_contiguous": "C_CONTIGUOUS", "contiguous": "C_CONTIGUOUS", "f_contiguous": "F_CONTIGUOUS", "owndata": "OWNDATA", "writeable": "WRITEABLE", "aligned": "ALIGNED"}.get(name)
        if key is None:
            raise AttributeError(f"'flagsobj' object has no attribute '{name}'")
        return table[key]

    def __repr__(self):
        return "".join(f"  {k} : {v}\n" for k, v in self._all().items())
