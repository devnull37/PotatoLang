"""Less common numpy functions: printing and element helpers."""
import _np
import operator
import numpy as np

# the special methods of an array that a program can ask for by name
_specials = {f"__{n}__": getattr(operator, n) for n in "add sub mul truediv floordiv mod pow matmul eq ne lt le gt ge neg pos abs invert lshift rshift iadd isub imul getitem setitem contains index".split()}
_specials |= {"__and__": operator.and_, "__or__": operator.or_, "__xor__": operator.xor, "__len__": len, "__iter__": iter, "__bool__": bool, "__int__": int, "__float__": float, "__complex__": complex, "__copy__": np.copy}
_specials |= {f"__r{n}__": lambda a, b, f=getattr(operator, n): f(b, a) for n in "add sub mul truediv floordiv mod pow matmul".split()}
_specials["__array__"] = lambda a, dtype=None, copy=None: a.copy() if copy and dtype is None else a if dtype is None else a.astype(dtype)


def view(a, dtype=None, type=None):
    if dtype is None or dtype is np.ndarray:
        return a[...]
    dtype = np.dtype(dtype)
    if dtype == a.dtype:
        return a[...]
    if a.dtype.kind in "OU" or dtype.kind in "OU":
        raise TypeError("Cannot change data-type for array of references.")
    old, new = a.itemsize, dtype.itemsize
    shape = a.shape
    if old != new:
        if not shape:
            raise ValueError("Changing the dtype of a 0d array is only supported if the itemsize is unchanged")
        if shape[-1] * old % new:
            raise ValueError("When changing to a larger dtype, its size must be a divisor of the total size in bytes of the last axis of the array.")
        shape = shape[:-1] + (shape[-1] * old // new,)
    return _np.lock(np.frombuffer(bytearray(a.tobytes()), dtype).reshape(shape))


def conj(x):
    return np.conjugate(x)


def pad(array, pad_width, mode="constant", **kwargs):
    a = np.asarray(array)
    nd = a.ndim
    w = np.asarray(pad_width)
    if w.dtype.kind not in "iu":
        raise TypeError("`pad_width` must be of integral type.")
    if np.any(w < 0):
        raise ValueError("index can't contain negative values")
    w = np.broadcast_to(w, (nd, 2)).tolist()
    if callable(mode):
        raise NotImplementedError("pad with a function mode is not supported")
    if mode in ("constant", "empty"):
        values = np.broadcast_to(np.asarray(kwargs.get("constant_values", 0)), (nd, 2))
        out = a
        for ax in range(nd):
            before, after = w[ax]
            shape = list(out.shape)
            shape[ax] = before
            head = np.full(tuple(shape), values[ax][0], a.dtype)
            shape[ax] = after
            tail = np.full(tuple(shape), values[ax][1], a.dtype)
            out = np.concatenate((head, out, tail), ax)
        return out
    out = a
    for ax in range(nd):
        before, after = w[ax]
        n = out.shape[ax]
        if not before and not after:
            continue
        if n == 0:
            raise ValueError(f"can't extend empty axis {ax} using modes other than 'constant' or 'empty'")
        idx = np.arange(-before, n + after)
        if mode == "edge":
            idx = np.clip(idx, 0, n - 1)
        elif mode == "wrap":
            idx = idx % n
        elif mode == "reflect":
            if n == 1:
                idx = idx * 0
            else:
                idx = idx % (2 * n - 2)
                idx = np.where(idx >= n, 2 * n - 2 - idx, idx)
        elif mode == "symmetric":
            idx = idx % (2 * n)
            idx = np.where(idx >= n, 2 * n - 1 - idx, idx)
        elif mode in ("linear_ramp", "maximum", "mean", "median", "minimum"):
            raise NotImplementedError(f"pad mode {mode!r} is not supported")
        else:
            raise ValueError(f"mode '{mode}' is not supported")
        out = np.take(out, idx, ax)
    return out


def array2string(a, max_line_width=None, precision=None, suppress_small=None, separator=" ", prefix="", *, formatter=None, threshold=None, edgeitems=None, sign=None, floatmode=None, suffix="", legacy=None):
    from _numpy_stats import printoptions
    with printoptions(precision=precision, suppress=suppress_small, linewidth=max_line_width, threshold=threshold, edgeitems=edgeitems, formatter=formatter, sign=sign, floatmode=floatmode):
        return _np.array_format(np.asarray(a), separator, len(prefix), len(suffix))


def array_repr(arr, max_line_width=None, precision=None, suppress_small=None):
    from _numpy_stats import printoptions
    with printoptions(precision=precision, suppress=suppress_small, linewidth=max_line_width):
        return repr(np.asarray(arr))


def array_str(a, max_line_width=None, precision=None, suppress_small=None):
    from _numpy_stats import printoptions
    with printoptions(precision=precision, suppress=suppress_small, linewidth=max_line_width):
        return str(np.asarray(a))


def format_float_positional(x, precision=None, unique=True, fractional=True, trim="k", sign=False, pad_left=None, pad_right=None, min_digits=None):
    s = format(float(x), f".{precision}f") if precision is not None else repr(float(x))
    if "." in s and trim in (".", "-", "k") and precision is not None:
        s = s.rstrip("0")
        if trim == "-":
            s = s.rstrip(".")
    return s


def iscomplex(x):
    a = np.asarray(x)
    return a.imag != 0 if a.dtype.kind == "c" else np.zeros(a.shape, bool)[()]


def isreal(x):
    a = np.asarray(x)
    return a.imag == 0 if a.dtype.kind == "c" else np.ones(a.shape, bool)[()]


def iscomplexobj(x):
    return np.asarray(x).dtype.kind == "c"


def isrealobj(x):
    return not iscomplexobj(x)


def iterable(y):
    try:
        iter(y)
    except TypeError:
        return False
    return True


def nan_to_num(x, copy=True, nan=0.0, posinf=None, neginf=None):
    a = np.asarray(x)
    if a.dtype.kind not in "fc":
        return a.copy()[()]
    big = np.finfo(a.dtype).max
    r = np.where(np.isnan(a), nan, a)
    r = np.where(np.isposinf(r), big if posinf is None else posinf, r)
    r = np.where(np.isneginf(r), -big if neginf is None else neginf, r)
    r = r.astype(a.dtype)
    if not copy and a is x:
        a[...] = r
        return a
    return r[()]


def fix(x, out=None):
    return np.trunc(x, out=out)


def angle(z, deg=False):
    a = np.asarray(z)
    r = np.arctan2(a.imag, a.real)
    return r * (180 / np.pi) if deg else r


def real_if_close(a, tol=100):
    a = np.asarray(a)
    if a.dtype.kind != "c":
        return a
    if tol > 1:
        tol = tol * 2.0 ** -52
    return a.real if np.all(np.abs(a.imag) < tol) else a


def sinc(x):
    x = np.asarray(x)
    y = np.pi * np.where(x == 0, 1.0e-20, x)
    return np.sin(y) / y


def nditer(a):
    return iter(np.asarray(a).ravel())


def ndenumerate(a):
    a = np.asarray(a)
    for idx in ndindex(a.shape):
        yield idx, a[idx]


def ndindex(*shape):
    if len(shape) == 1 and isinstance(shape[0], tuple):
        shape = shape[0]
    total = 1
    for d in shape:
        total *= d
    for k in range(total):
        idx = []
        for d in reversed(shape):
            k, r = divmod(k, d)
            idx.append(r)
        yield tuple(reversed(idx))
