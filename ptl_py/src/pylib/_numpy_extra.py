"""Less common numpy functions: ufunc methods, splitting, building."""
import _np
import numpy as np


def ufunc_reduce(uf, a, axis, dtype, out, keepdims, initial, where):
    name = {"add": "sum", "multiply": "prod", "maximum": "max", "minimum": "min", "logical_and": "all", "logical_or": "any"}.get(uf.__name__)
    a = np.asarray(a)
    if name and where is True and initial is None and a.ndim:
        if name in ("all", "any"):
            return getattr(np, name)(a, axis=axis, out=out, keepdims=keepdims)
        if name in ("max", "min"):
            return getattr(np, name)(a, axis=axis, out=out, keepdims=keepdims)
        return getattr(np, name)(a, axis=axis, dtype=dtype, out=out, keepdims=keepdims)
    if axis is None:
        a, axes = a.ravel(), (0,)
    elif isinstance(axis, tuple):
        axes = tuple(x % a.ndim for x in axis)
    else:
        axes = (axis,)
    if a.ndim == 0:
        raise TypeError("cannot reduce on a scalar")
    shape = a.shape
    for ax in sorted((x % a.ndim for x in axes), reverse=True):
        b = np.moveaxis(a, ax, 0)
        n = b.shape[0]
        if n == 0:
            if initial is None and uf.identity is None:
                raise ValueError(f"zero-size array to reduction operation {uf.__name__} which has no identity")
            r = np.full(b.shape[1:], uf.identity if initial is None else initial, b.dtype)
        else:
            r = b[0] if initial is None else uf(initial, b[0])
            for i in range(1, n):
                r = uf(r, b[i])
        a = np.asarray(r)
    if keepdims:
        gone = [x % len(shape) for x in axes]
        a = a.reshape(tuple(1 if i in gone else n for i, n in enumerate(shape)))
    if out is not None:
        _np.assign(out, a)
        return out
    return a[()] if a.ndim == 0 else a


def ufunc_accumulate(uf, a, axis, dtype, out):
    a = np.asarray(a)
    if uf.__name__ in ("add", "multiply"):
        f = np.cumsum if uf.__name__ == "add" else np.cumprod
        return f(a, axis=axis, dtype=dtype, out=out)
    r = np.moveaxis(a, axis, 0).copy() if dtype is None else np.moveaxis(a, axis, 0).astype(dtype)
    for i in range(1, r.shape[0]):
        r[i] = uf(r[i - 1], r[i])
    r = np.moveaxis(r, 0, axis)
    if out is not None:
        _np.assign(out, r)
        return out
    return r


def ufunc_at(uf, a, indices, values):
    if uf.nin == 1:
        for i in np.asarray(indices).ravel().tolist():
            a[i] = uf(a[i])
        return
    if isinstance(indices, tuple):
        parts = np.broadcast_arrays(*[np.asarray(i) for i in indices])
        keys = list(zip(*[p.ravel().tolist() for p in parts]))
        shape = parts[0].shape
    else:
        ind = np.asarray(indices)
        if ind.dtype.kind == "b":
            ind = np.nonzero(ind)[0]
        keys = ind.ravel().tolist()
        shape = ind.shape
    rest = a.shape[len(indices) if isinstance(indices, tuple) else 1:]
    vals = np.broadcast_to(np.asarray(values), shape + rest).reshape((len(keys),) + rest)
    for i, k in enumerate(keys):
        a[k] = uf(a[k], vals[i])


def _reduce_where(name, a, axis, where, initial, keepdims):
    a = np.asarray(a)
    mask = np.broadcast_to(np.asarray(where, bool), a.shape)
    if name in ("sum", "prod"):
        base = 0 if name == "sum" else 1
        r = getattr(np, name)(np.where(mask, a, np.asarray(base, a.dtype)), axis=axis, keepdims=keepdims)
        if initial is None:
            return r
        return r + initial if name == "sum" else r * initial
    if name == "mean":
        return np.sum(np.where(mask, a, 0.0), axis=axis, keepdims=keepdims) / np.sum(mask, axis=axis, keepdims=keepdims)
    if name in ("var", "std"):
        n = np.sum(mask, axis=axis, keepdims=True)
        m = np.sum(np.where(mask, a, 0.0), axis=axis, keepdims=True) / n
        d = np.where(mask, a - m, 0.0)
        r = np.sum(d * d, axis=axis, keepdims=keepdims) / (n if keepdims else np.sum(mask, axis=axis))
        return np.sqrt(r) if name == "std" else r
    if name in ("any", "all"):
        return getattr(np, name)(np.where(mask, a, name == "all"), axis=axis, keepdims=keepdims)
    if initial is None:
        raise ValueError(f"reduction operation '{'maximum' if name == 'max' else 'minimum'}' does not have an identity, so to use a where mask one has to specify 'initial'")
    f = np.maximum if name == "max" else np.minimum
    r = getattr(np, name)(np.where(mask, a, np.asarray(initial, a.dtype)), axis=axis, keepdims=keepdims)
    return f(r, initial)


def unique_rows(ar, return_index, return_inverse, return_counts, axis):
    moved = np.moveaxis(ar, axis, 0)
    n = moved.shape[0]
    rows = [tuple(moved[i].ravel().tolist()) for i in range(n)]
    order = sorted(range(n), key=rows.__getitem__)
    first, inverse, counts = [], [0] * n, []
    for i in order:
        if not first or rows[first[-1]] != rows[i]:
            first.append(i)
            counts.append(0)
        counts[-1] += 1
        inverse[i] = len(first) - 1
    values = np.moveaxis(moved[np.array(first, dtype=np.int64)], 0, axis)
    out = [values]
    if return_index:
        out.append(np.array(first, dtype=np.int64))
    if return_inverse:
        out.append(np.array(inverse, dtype=np.int64))
    if return_counts:
        out.append(np.array(counts, dtype=np.int64))
    return out[0] if len(out) == 1 else tuple(out)


def array_split(ary, indices_or_sections, axis=0):
    ary = np.asarray(ary)
    total = ary.shape[axis]
    if isinstance(indices_or_sections, (int, np.integer)):
        n = int(indices_or_sections)
        if n <= 0:
            raise ValueError("number sections must be larger than 0.") from None
        each, extras = divmod(total, n)
        points = [0]
        for i in range(n):
            points.append(points[-1] + each + (1 if i < extras else 0))
    else:
        points = [0] + [int(i) for i in indices_or_sections] + [total]
    ax = axis % ary.ndim
    return [ary[(slice(None),) * ax + (slice(points[i], points[i + 1]),)] for i in range(len(points) - 1)]


def split(ary, indices_or_sections, axis=0):
    if isinstance(indices_or_sections, (int, np.integer)):
        if indices_or_sections <= 0:
            raise ValueError("number sections must be larger than 0.")
        if np.asarray(ary).shape[axis] % indices_or_sections:
            raise ValueError("array split does not result in an equal division")
    return array_split(ary, indices_or_sections, axis)


def hsplit(ary, indices_or_sections):
    ary = np.asarray(ary)
    if ary.ndim == 0:
        raise ValueError("hsplit only works on arrays of 1 or more dimensions")
    return split(ary, indices_or_sections, 1 if ary.ndim > 1 else 0)


def vsplit(ary, indices_or_sections):
    if np.asarray(ary).ndim < 2:
        raise ValueError("vsplit only works on arrays of 2 or more dimensions")
    return split(ary, indices_or_sections, 0)


def dsplit(ary, indices_or_sections):
    if np.asarray(ary).ndim < 3:
        raise ValueError("dsplit only works on arrays of 3 or more dimensions")
    return split(ary, indices_or_sections, 2)


def atleast_3d(*arys):
    out = []
    for a in arys:
        a = np.asarray(a)
        if a.ndim < 3:
            a = a.reshape({0: (1, 1, 1), 1: (1, a.size, 1), 2: a.shape + (1,)}[a.ndim])
        out.append(a)
    return out[0] if len(out) == 1 else out


def dstack(tup):
    return np.concatenate([atleast_3d(a) for a in tup], 2)


def broadcast_shapes(*shapes):
    shapes = [(s,) if isinstance(s, int) else tuple(s) for s in shapes]
    n = max([len(s) for s in shapes] or [0])
    out = [1] * n
    for i, s in enumerate(shapes):
        for j, d in enumerate(s):
            k = n - len(s) + j
            if d != 1:
                if out[k] not in (1, d):
                    raise ValueError(f"shape mismatch: objects cannot be broadcast to a single shape.  Mismatch is between arg 0 with shape {shapes[0]} and arg {i} with shape {s}.")
                out[k] = d
    return tuple(out)


def broadcast_arrays(*args):
    arrays = [np.asarray(a) for a in args]
    shape = broadcast_shapes(*[a.shape for a in arrays])
    return tuple(a if a.shape == shape else np.broadcast_to(a, shape) for a in arrays)


def result_type(*args):
    out = None
    arrays = [a for a in args if not isinstance(a, (int, float, complex)) or isinstance(a, np.generic)]
    for a in arrays:
        d = a.dtype if hasattr(a, "dtype") else np.dtype(a)
        out = d if out is None else np.promote_types(out, d)
    for a in args:
        if isinstance(a, (int, float, complex)) and not isinstance(a, np.generic):
            if out is None:
                out = np.dtype(type(a))
            elif isinstance(a, float) and out.kind in "biu":
                out = np.dtype(float)
            elif isinstance(a, complex) and out.kind != "c":
                out = np.dtype(complex)
            elif isinstance(a, int) and out.kind == "b":
                out = np.dtype(int)
    return out


def indices(dimensions, dtype=int, sparse=False):
    dimensions = tuple(dimensions)
    n = len(dimensions)
    parts = [np.arange(d, dtype=dtype).reshape((1,) * i + (d,) + (1,) * (n - i - 1)) for i, d in enumerate(dimensions)]
    if sparse:
        return tuple(parts)
    out = np.empty((n,) + dimensions, dtype)
    for i, p in enumerate(parts):
        out[i] = p
    return out


def fromfunction(function, shape, dtype=float, **kwargs):
    return function(*indices(shape, dtype=dtype), **kwargs)


def fromiter(iterable, dtype, count=-1):
    items = list(iterable)
    if count >= 0:
        if len(items) < count:
            raise ValueError("iterator too short")
        items = items[:count]
    return np.array(items, dtype)


def ix_(*args):
    n = len(args)
    out = []
    for i, a in enumerate(args):
        a = np.asarray(a)
        if a.ndim != 1:
            raise ValueError("Cross index must be 1 dimensional")
        if a.size == 0:
            a = a.astype(int)
        if a.dtype.kind == "b":
            a = np.nonzero(a)[0]
        out.append(a.reshape((1,) * i + (a.size,) + (1,) * (n - i - 1)))
    return tuple(out)


def argwhere(a):
    a = np.asarray(a)
    if a.ndim == 0:
        return np.empty((int(bool(a)), 0), np.int64)
    found = np.nonzero(a)
    return np.stack(found, axis=1)


def flatnonzero(a):
    return np.nonzero(np.asarray(a).ravel())[0]


def trim_zeros(filt, trim="fb"):
    a = np.asarray(filt)
    nz = np.nonzero(a)[0]
    lo = (nz[0] if nz.size else a.size) if "f" in trim.lower() else 0
    hi = (nz[-1] + 1 if nz.size else lo) if "b" in trim.lower() else a.size
    r = a[int(lo):int(hi)]
    return filt[int(lo):int(hi)] if isinstance(filt, (list, tuple)) else r


def append(arr, values, axis=None):
    arr = np.asarray(arr)
    if axis is None:
        return np.concatenate((arr.ravel(), np.asarray(values).ravel()), 0)
    return np.concatenate((arr, values), axis)


def delete(arr, obj, axis=None):
    arr = np.asarray(arr)
    if axis is None:
        arr, axis = arr.ravel(), 0
    n = arr.shape[axis]
    keep = np.ones(n, bool)
    if not isinstance(obj, slice):
        obj = np.asarray(obj)
        if obj.dtype.kind != "b":
            obj = obj.astype(np.int64)
            for i in obj.ravel().tolist():
                if i < -n or i >= n:
                    raise IndexError(f"index {i} is out of bounds for axis {axis} with size {n}")
    keep[obj] = False
    return arr[(slice(None),) * (axis % arr.ndim) + (keep,)]


def insert(arr, obj, values, axis=None):
    arr = np.asarray(arr)
    if axis is None:
        arr, axis = arr.ravel(), 0
    axis = axis % arr.ndim
    n = arr.shape[axis]
    base = np.moveaxis(arr, axis, 0)
    if isinstance(obj, slice):
        obj = list(range(n))[obj]
    single = np.asarray(obj).ndim == 0
    where = [int(obj)] if single else [int(i) for i in np.asarray(obj).tolist()]
    for i in where:
        if i < -n or i > n:
            raise IndexError(f"index {i} is out of bounds for axis {axis} with size {n}")
    where = [i + n if i < 0 else i for i in where]
    values = np.asarray(values).astype(arr.dtype)
    if single:
        if values.ndim < arr.ndim:
            count = 1 if values.ndim == 0 else values.shape[0] if arr.ndim == 1 else 1
        else:
            count = values.shape[axis]
            values = np.moveaxis(values, axis, 0)
        where = where * count
    values = np.broadcast_to(values, (len(where),) + base.shape[1:])
    order = sorted(range(len(where)), key=lambda k: (where[k], k))
    parts, last = [], 0
    for k in order:
        parts.append(base[last:where[k]])
        parts.append(values[k:k + 1])
        last = where[k]
    parts.append(base[last:])
    return np.moveaxis(np.concatenate(parts, 0), 0, axis)
