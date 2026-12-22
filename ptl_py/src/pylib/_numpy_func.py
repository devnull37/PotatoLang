"""Less common numpy functions: rotation, apply, sets, sorting."""
import _np
import numpy as np


def rot90(m, k=1, axes=(0, 1)):
    m = np.asarray(m)
    if len(axes) != 2:
        raise ValueError("len(axes) must be 2.")
    a, b = axes[0] % m.ndim, axes[1] % m.ndim
    if a == b:
        raise ValueError("Axes must be different.")
    k %= 4
    if k == 0:
        return m[...]
    if k == 2:
        return np.flip(np.flip(m, a), b)
    order = list(range(m.ndim))
    order[a], order[b] = order[b], order[a]
    if k == 1:
        return np.transpose(np.flip(m, b), order)
    return np.flip(np.transpose(m, order), b)


def fliplr(m):
    m = np.asarray(m)
    if m.ndim < 2:
        raise ValueError("Input must be >= 2-d.")
    return np.flip(m, 1)


def flipud(m):
    m = np.asarray(m)
    if m.ndim < 1:
        raise ValueError("Input must be >= 1-d.")
    return np.flip(m, 0)


def rollaxis(a, axis, start=0):
    a = np.asarray(a)
    axis %= a.ndim
    if start < 0:
        start += a.ndim
    if axis < start:
        start -= 1
    return np.moveaxis(a, axis, start)


def vander(x, N=None, increasing=False):
    x = np.asarray(x)
    if x.ndim != 1:
        raise ValueError("x must be a one-dimensional array or sequence.")
    N = x.size if N is None else N
    powers = np.arange(N) if increasing else np.arange(N - 1, -1, -1)
    return (x.reshape(-1, 1) ** powers).astype(np.result_type(x.dtype, np.int64))


def _lanes(a, axis):
    moved = np.moveaxis(a, axis, -1)
    lead = moved.shape[:-1]
    count = 1
    for d in lead:
        count *= d
    return moved.reshape(count, moved.shape[-1]), lead


def apply_along_axis(func1d, axis, arr, *args, **kwargs):
    arr = np.asarray(arr)
    nd = arr.ndim
    axis = axis % nd
    rows, lead = _lanes(arr, axis)
    if rows.shape[0] == 0:
        raise ValueError("Cannot apply_along_axis when any iteration dimensions are 0")
    res = [np.asarray(func1d(rows[i], *args, **kwargs)) for i in range(rows.shape[0])]
    out = np.stack(res, 0)
    k = res[0].ndim
    out = out.reshape(lead + res[0].shape)
    m = len(lead)
    order = list(range(axis)) + list(range(m, m + k)) + list(range(axis, m))
    return np.transpose(out, order)


def apply_over_axes(func, a, axes):
    a = np.asarray(a)
    axes = (axes,) if isinstance(axes, int) else axes
    for ax in axes:
        r = func(a, ax)
        if r.ndim != a.ndim:
            r = np.expand_dims(r, ax)
        a = r
    return a


class vectorize:
    def __init__(self, pyfunc, otypes=None, doc=None, excluded=None, cache=False, signature=None):
        self.pyfunc = pyfunc
        self.otypes = otypes
        self.excluded = set(excluded or ())
        self.__doc__ = doc or getattr(pyfunc, "__doc__", None)
        if signature is not None:
            raise NotImplementedError("vectorize with a signature is not supported")

    def __call__(self, *args, **kwargs):
        fixed = {k: v for k, v in kwargs.items() if k in self.excluded}
        names = [k for k in kwargs if k not in self.excluded]
        held = {i: a for i, a in enumerate(args) if i in self.excluded}
        arrays = np.broadcast_arrays(*[np.asarray(a, object) for i, a in enumerate(args) if i not in held], *[np.asarray(kwargs[k], object) for k in names])
        shape = arrays[0].shape if arrays else ()
        flat = [a.ravel().tolist() for a in arrays]
        count = len(flat[0]) if flat else 1
        positional = len(args) - len(held)

        def call(j):
            it = iter([f[j] for f in flat[:positional]])
            full = [held[i] if i in held else next(it) for i in range(len(args))]
            extra = dict(fixed)
            for k, f in zip(names, flat[positional:]):
                extra[k] = f[j]
            return self.pyfunc(*full, **extra)

        if self.otypes is None:
            if count == 0:
                raise ValueError("cannot call `vectorize` on size 0 inputs unless `otypes` is set")
            first = call(0)
            types = [np.asarray(x).dtype for x in (first if isinstance(first, tuple) else (first,))]
            types = [str if t.kind == "U" else t for t in types]  # strings are not cut to the first width
        else:
            types = [np.dtype(t) for t in self.otypes]
        results = [call(j) for j in range(count)]
        if len(types) > 1:
            return tuple(np.array([r[i] for r in results], t).reshape(shape) for i, t in enumerate(types))
        out = np.array(results, types[0]).reshape(shape)
        return out


def frompyfunc(func, nin, nout):
    return vectorize(func, otypes=[object] * nout)


_RULE = "-" * 63


class iinfo:
    def __init__(self, int_type):
        d = int_type.dtype if isinstance(int_type, (np.generic, np.ndarray)) else np.dtype(int_type)
        if d.kind not in "iu":
            raise ValueError(f"Invalid integer data type {d.kind!r}.")
        bits = d.itemsize * 8
        self.dtype = d
        self.bits = bits
        self.kind = d.kind
        self.min = -(1 << bits - 1) if d.kind == "i" else 0
        self.max = (1 << bits - 1) - 1 if d.kind == "i" else (1 << bits) - 1

    def __repr__(self):
        return f"iinfo(min={self.min}, max={self.max}, dtype={self.dtype})"

    def __str__(self):
        return f"Machine parameters for {self.dtype}\n{_RULE}\nmin = {self.min}\nmax = {self.max}\n{_RULE}\n"


class finfo:
    def __init__(self, dtype):
        d = dtype.dtype if isinstance(dtype, (np.generic, np.ndarray)) else np.dtype(dtype)
        if d.kind not in "fc":
            raise ValueError(f"data type {d.type!r} not inexact")
        single = d.itemsize == 4
        t = np.float32 if single else np.float64
        self.dtype = np.dtype(t)
        self.bits = 32 if single else 64
        self.eps = t(2.0 ** (-23 if single else -52))
        self.epsneg = t(2.0 ** (-24 if single else -53))
        self.max = t(3.4028234663852886e38 if single else 1.7976931348623157e308)
        self.min = -self.max
        self.tiny = self.smallest_normal = t(2.0 ** (-126 if single else -1022))
        self.smallest_subnormal = t(2.0 ** (-149 if single else -1074))
        self.precision = 6 if single else 15
        self.resolution = t(1e-6 if single else 1e-15)

    def __repr__(self):
        return f"finfo(resolution={self.resolution}, min={self.min}, max={self.max}, dtype={self.dtype})"

    def __str__(self):
        low, high, digits = (-126, 128, 8) if self.bits == 32 else (-1022, 1024, 11)
        mant = -23 if self.bits == 32 else -52
        rows = [f"precision = {self.precision}   resolution = {self.resolution}", f"machep = {mant}   eps =        {self.eps}", f"negep =  {mant - 1}   epsneg =     {self.epsneg}",
                f"minexp = {low}   tiny =       {self.tiny}", f"maxexp = {high}   max =        {self.max}", f"nexp =   {digits}   min =        -max",
                f"smallest_normal = {self.tiny}   smallest_subnormal = {self.smallest_subnormal}"]
        return "\n".join([f"Machine parameters for {self.dtype}", _RULE, *rows, _RULE, ""])


def isin(element, test_elements, assume_unique=False, invert=False, kind=None):
    element = np.asarray(element)
    test = np.sort(np.asarray(test_elements).ravel())
    flat = element.ravel()
    if test.size == 0:
        mask = np.zeros(flat.shape, bool)
    else:
        idx = np.searchsorted(test, flat)
        mask = (idx < test.size) & (test[np.minimum(idx, test.size - 1)] == flat)
    if invert:
        mask = ~mask
    return mask.reshape(element.shape)


def in1d(ar1, ar2, assume_unique=False, invert=False):
    return isin(np.asarray(ar1).ravel(), ar2, invert=invert)


def intersect1d(ar1, ar2, assume_unique=False, return_indices=False):
    a, ia = np.unique(np.asarray(ar1).ravel(), return_index=True)
    b, ib = np.unique(np.asarray(ar2).ravel(), return_index=True)
    aux = np.concatenate((a, b))
    order = np.argsort(aux, kind="stable")
    aux = aux[order]
    mask = aux[1:] == aux[:-1]
    out = aux[:-1][mask]
    if return_indices:
        return out, ia[order[:-1][mask]], ib[order[1:][mask] - a.size]
    return out


def union1d(ar1, ar2):
    return np.unique(np.concatenate((ar1, ar2), None))


def setdiff1d(ar1, ar2, assume_unique=False):
    a = np.asarray(ar1).ravel() if assume_unique else np.unique(ar1)
    b = np.asarray(ar2).ravel()
    return a[isin(a, b, invert=True)]


def setxor1d(ar1, ar2, assume_unique=False):
    a, b = np.unique(ar1), np.unique(ar2)
    aux = np.sort(np.concatenate((a, b)))
    if aux.size == 0:
        return aux
    edge = np.ones(1, bool)
    flag = np.concatenate((edge, aux[1:] != aux[:-1], edge))
    return aux[flag[1:] & flag[:-1]]


def lexsort(keys, axis=-1):
    keys = [np.asarray(k) for k in keys]
    if not keys:
        raise TypeError("need sequence of keys with len > 0 in lexsort")
    order = np.arange(keys[0].size)
    for k in keys:
        if k.shape != keys[0].shape:
            raise ValueError("all keys need to be the same shape")
        order = order[np.argsort(k[order], kind="stable")]
    return order


def _mpartition(a, kth, axis=-1, kind="introselect", order=None):
    a.sort(axis=axis)


def partition(a, kth, axis=-1, kind="introselect", order=None):
    return np.sort(a, axis=axis)


def argpartition(a, kth, axis=-1, kind="introselect", order=None):
    return np.argsort(a, axis=axis)


def _mresize(a, *shape, **kwargs):
    raise ValueError("cannot resize an array in place here: use numpy.resize() to get a new array")


def resize(a, new_shape):
    a = np.asarray(a).ravel()
    new_shape = (new_shape,) if isinstance(new_shape, int) else tuple(new_shape)
    size = 1
    for d in new_shape:
        size *= d
    if a.size == 0 or size == 0:
        return np.zeros(new_shape, a.dtype)
    return a[np.arange(size) % a.size].reshape(new_shape)
