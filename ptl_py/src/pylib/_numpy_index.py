"""Less common numpy functions: indices, take and put."""
import _np
import numpy as np


def unravel_index(indices, shape, order="C"):
    shape = (shape,) if isinstance(shape, int) else tuple(shape)
    ind = np.asarray(indices)
    size = 1
    for d in shape:
        size *= d
    for i in ind.ravel().tolist():
        if i < 0 or i >= size:
            raise ValueError(f"index {i} is out of bounds for array with size {size}")
    out = []
    for d in (shape if order == "F" else shape[::-1]):
        out.append(ind % d if d else ind)
        ind = ind // d if d else ind
    if order != "F":
        out.reverse()
    return tuple(out)


def ravel_multi_index(multi_index, dims, mode="raise", order="C"):
    dims = (dims,) if isinstance(dims, int) else tuple(dims)
    parts = [np.asarray(m) for m in multi_index]
    out = 0
    seq = range(len(dims)) if order == "C" else range(len(dims) - 1, -1, -1)
    for i in seq:
        p = parts[i]
        if mode == "raise":
            if np.any((p < 0) | (p >= dims[i])):
                raise ValueError("invalid entry in coordinates array")
        elif mode == "wrap":
            p = p % dims[i]
        else:
            p = np.clip(p, 0, dims[i] - 1)
        out = out * dims[i] + p
    return out


def take(a, indices, axis=None, out=None, mode="raise"):
    a = np.asarray(a)
    if axis is None:
        a, axis = a.ravel(), 0
    ind = np.asarray(indices)
    if ind.size == 0:
        ind = ind.astype(np.int64)
    n = a.shape[axis]
    if mode == "wrap":
        ind = ind % n
    elif mode == "clip":
        ind = np.clip(ind, 0, n - 1)
    r = a[(slice(None),) * (axis % a.ndim) + (ind,)]
    if out is not None:
        _np.assign(out, r)
        return out
    return r


def put(a, ind, v, mode="raise"):
    ind = np.asarray(ind).ravel()
    if ind.size == 0:
        return
    flat = a.ravel()
    values = np.asarray(v).ravel()
    values = values[np.arange(ind.size) % values.size]
    flat[ind] = values
    if not _np.shares_memory(a, flat):
        a[...] = flat.reshape(a.shape)


def _along(a, indices, axis):
    n = a.ndim
    axis = axis % n
    grid = []
    for d in range(n):
        if d == axis:
            grid.append(indices)
        else:
            grid.append(np.arange(indices.shape[d]).reshape((1,) * d + (-1,) + (1,) * (n - d - 1)))
    return tuple(grid)


def take_along_axis(arr, indices, axis=-1):
    arr, indices = np.asarray(arr), np.asarray(indices)
    if axis is None:
        arr, axis = arr.ravel(), 0
    if indices.ndim != arr.ndim:
        raise ValueError("`indices` and `arr` must have the same number of dimensions")
    return arr[_along(arr, indices, axis)]


def put_along_axis(arr, indices, values, axis):
    indices = np.asarray(indices)
    if axis is None:
        flat = arr.ravel()
        flat[indices] = values
        return
    arr[_along(arr, indices, axis)] = values


def compress(condition, a, axis=None, out=None):
    idx = np.nonzero(np.asarray(condition))[0]
    return take(a, idx, axis, out)


def extract(condition, arr):
    return compress(np.asarray(condition).ravel(), np.asarray(arr).ravel())


def place(arr, mask, vals):
    idx = np.nonzero(np.asarray(mask).ravel())[0]
    if idx.size:
        put(arr, idx, vals)


def putmask(a, mask, values):
    mask = np.broadcast_to(np.asarray(mask, bool), a.shape)
    values = np.asarray(values).ravel()
    idx = np.nonzero(mask.ravel())[0]
    if idx.size:
        put(a, idx, values[idx % values.size])


def copyto(dst, src, casting="same_kind", where=True):
    src = np.asarray(src)
    if where is True:
        _np.assign(dst, src)
    else:
        mask = np.broadcast_to(np.asarray(where, bool), dst.shape)
        dst[mask] = np.broadcast_to(src, dst.shape)[mask]


def choose(a, choices, out=None, mode="raise"):
    a = np.asarray(a)
    arrays = np.broadcast_arrays(a, *choices)
    a, choices = arrays[0], arrays[1:]
    n = len(choices)
    if mode == "raise" and np.any((a < 0) | (a >= n)):
        raise ValueError("invalid entry in choice array")
    a = a % n if mode == "wrap" else np.clip(a, 0, n - 1)
    r = choices[0].copy()
    for i in range(1, n):
        r = np.where(a == i, choices[i], r)
    return r


def select(condlist, choicelist, default=0):
    if len(condlist) != len(choicelist):
        raise ValueError("list of cases must be same length as list of conditions")
    arrays = np.broadcast_arrays(*[np.asarray(c) for c in condlist], *[np.asarray(c) for c in choicelist])
    n = len(condlist)
    r = np.full(arrays[0].shape, default, np.result_type(*choicelist, default))
    for i in range(n - 1, -1, -1):
        if arrays[i].dtype.kind != "b":
            raise TypeError(f"invalid entry {i} in condlist: should be boolean ndarray")
        r = np.where(arrays[i], arrays[n + i], r)
    return r


def piecewise(x, condlist, funclist, *args, **kw):
    x = np.asarray(x)
    if isinstance(condlist, (np.ndarray, bool)) or (condlist and not isinstance(condlist[0], (list, np.ndarray))):
        condlist = [condlist]
    conds = [np.asarray(c, bool) for c in condlist]
    if len(funclist) == len(conds) + 1:
        other = ~conds[0]
        for c in conds[1:]:
            other = other & ~c
        conds.append(other)
    y = np.zeros(x.shape, x.dtype)
    for c, f in zip(conds, funclist):
        if callable(f):
            vals = x[c]
            if vals.size:
                y[c] = f(vals, *args, **kw)
        else:
            y[c] = f
    return y


def fill_diagonal(a, val, wrap=False):
    values = np.asarray(val).ravel()
    n = min(a.shape)
    if wrap and a.ndim == 2 and a.shape[0] > a.shape[1]:
        rows = [r for r in range(a.shape[0]) if r % (a.shape[1] + 1) < a.shape[1]]
        for k, r in enumerate(rows):
            a[r, r % (a.shape[1] + 1)] = values[k % values.size]
        return
    for i in range(n):
        a[(i,) * a.ndim] = values[i % values.size]


def diag_indices(n, ndim=2):
    idx = np.arange(n)
    return (idx,) * ndim


def diag_indices_from(arr):
    return diag_indices(arr.shape[0], arr.ndim)


def tri(N, M=None, k=0, dtype=float):
    M = N if M is None else M
    return (np.arange(M).reshape(1, M) <= np.arange(N).reshape(N, 1) + k).astype(dtype)


def tril_indices(n, k=0, m=None):
    return np.nonzero(tri(n, m, k, bool))


def triu_indices(n, k=0, m=None):
    return np.nonzero(~tri(n, m, k - 1, bool))


def tril_indices_from(arr, k=0):
    return tril_indices(arr.shape[-2], k, arr.shape[-1])


def triu_indices_from(arr, k=0):
    return triu_indices(arr.shape[-2], k, arr.shape[-1])
