"""NumPy: arrays live in the native module _np; rarer functions load on first use."""
import _np

_min, _max, _sum, _abs, _any, _all, _round = min, max, sum, abs, any, all, round
__version__ = "2.5.0"
pi = 3.141592653589793
e = 2.718281828459045
euler_gamma = 0.5772156649015329
inf = float("inf")
nan = float("nan")
newaxis = None
little_endian = True
_printoptions = [8, False, 1000, 3, 75, None, "-", "maxprec"]


from _numpy_types import (AxisError, LinAlgError, _UFuncNoLoopError, _UFuncOutputCastingError, generic, number, integer, signedinteger, unsignedinteger, inexact, floating, complexfloating, character, bool_, int8, int16, int32, int64, uint8, uint16, uint32, uint64, float32, float64, complex128, str_, object_, _sct)

byte, short, intc, int_, long, longlong, intp = int8, int16, int32, int64, int64, int64, int64
ubyte, ushort, uintc, uint, ulong, ulonglong, uintp = uint8, uint16, uint32, uint64, uint64, uint64, uint64
single, double, longdouble, half, float16, cdouble, complex64 = float32, float64, float64, float32, float32, complex128, complex128
ndarray = type(_np.zeros(0))
dtype = type(_np.dtype("float64"))


class ufunc:
    def __init__(self, name, nin, identity=None):
        self.__name__ = name
        self.nin = nin
        self.nout = 1
        self.identity = identity

    def __repr__(self):
        return f"<ufunc '{self.__name__}'>"

    def __call__(self, *args, out=None, where=True, dtype=None, casting=None):
        if len(args) != self.nin:
            if len(args) == self.nin + 1 and out is None:
                args, out = args[:-1], args[-1]
            else:
                raise TypeError(f"{self.__name__}() takes from {self.nin} to {self.nin + 1} positional arguments but {len(args)} were given")
        return _np.ufunc(self.__name__, args, out, where, dtype)

    def reduce(self, a, axis=0, dtype=None, out=None, keepdims=False, initial=None, where=True):
        from _numpy_extra import ufunc_reduce
        return ufunc_reduce(self, a, axis, dtype, out, keepdims, initial, where)

    def accumulate(self, a, axis=0, dtype=None, out=None):
        from _numpy_extra import ufunc_accumulate
        return ufunc_accumulate(self, a, axis, dtype, out)

    def outer(self, a, b, **kwargs):
        a = _np.asarray(a)
        b = _np.asarray(b)
        return self(a.reshape(a.shape + (1,) * b.ndim), b, **kwargs)

    def at(self, a, indices, values=None):
        from _numpy_extra import ufunc_at
        ufunc_at(self, a, indices, values)


def divmod(x1, x2):
    return floor_divide(x1, x2), remainder(x1, x2)


def _ufuncs(names, nin=2, identity=None):
    return [ufunc(n, nin, identity) for n in names.split()]


add, hypot, gcd, bitwise_or, bitwise_xor = _ufuncs("add hypot gcd bitwise_or bitwise_xor", identity=0)
multiply, logical_and, bitwise_and = ufunc("multiply", 2, 1), ufunc("logical_and", 2, True), ufunc("bitwise_and", 2, -1)
logical_or, logical_xor = _ufuncs("logical_or logical_xor", identity=False)
subtract, divide, floor_divide, remainder, fmod, power, float_power = _ufuncs("subtract divide floor_divide remainder fmod power float_power")
maximum, minimum, fmax, fmin, arctan2, copysign, logaddexp, logaddexp2 = _ufuncs("maximum minimum fmax fmin arctan2 copysign logaddexp logaddexp2")
nextafter, heaviside, lcm, left_shift, right_shift = _ufuncs("nextafter heaviside lcm left_shift right_shift")
equal, not_equal, less, less_equal, greater, greater_equal = _ufuncs("equal not_equal less less_equal greater greater_equal")
negative, positive, absolute, fabs, sign, exp, exp2, expm1, log, log2, log10, log1p = _ufuncs("negative positive absolute fabs sign exp exp2 expm1 log log2 log10 log1p", 1)
sqrt, cbrt, square, reciprocal, sin, cos, tan, arcsin, arccos, arctan = _ufuncs("sqrt cbrt square reciprocal sin cos tan arcsin arccos arctan", 1)
sinh, cosh, tanh, arcsinh, arccosh, arctanh, floor, ceil, trunc, rint = _ufuncs("sinh cosh tanh arcsinh arccosh arctanh floor ceil trunc rint", 1)
isnan, isinf, isfinite, isposinf, isneginf, signbit, logical_not, invert = _ufuncs("isnan isinf isfinite isposinf isneginf signbit logical_not invert", 1)
conjugate, degrees, radians, spacing = _ufuncs("conjugate degrees radians spacing", 1)
true_divide, mod, pow, atan2, asin, acos, atan, asinh, acosh, atanh = divide, remainder, power, arctan2, arcsin, arccos, arctan, arcsinh, arccosh, arctanh
bitwise_not, bitwise_invert, conj, rad2deg, deg2rad, bitwise_left_shift, bitwise_right_shift = invert, invert, conjugate, degrees, radians, left_shift, right_shift


def real(a):
    return _np.asarray(a).real if not isinstance(a, generic) else _np.ufunc("real", (a,), None, None, None)


def imag(a):
    return _np.asarray(a).imag if not isinstance(a, generic) else _np.ufunc("imag", (a,), None, None, None)


array, asarray, zeros, ones, empty, full, arange, eye = _np.array, _np.asarray, _np.zeros, _np.ones, _np.empty, _np.full, _np.arange, _np.eye
frombuffer = _np.frombuffer
reshape, ravel, transpose, concatenate, where, swapaxes, moveaxis, squeeze = _np.reshape, _np.ravel, _np.transpose, _np.concatenate, _np.where, _np.swapaxes, _np.moveaxis, _np.squeeze
expand_dims, broadcast_to, repeat, tile, roll, flip, diagonal, diag, tril, triu = _np.expand_dims, _np.broadcast_to, _np.repeat, _np.tile, _np.roll, _np.flip, _np.diagonal, _np.diag, _np.tril, _np.triu
nonzero, count_nonzero, mean, var, std, argmin, argmax, ptp, median = _np.nonzero, _np.count_nonzero, _np.mean, _np.var, _np.std, _np.argmin, _np.argmax, _np.ptp, _np.median
prod, cumsum, cumprod, sort, argsort, searchsorted, bincount, copy = _np.prod, _np.cumsum, _np.cumprod, _np.sort, _np.argsort, _np.searchsorted, _np.bincount, _np.copy
matmul, dot, shares_memory, can_cast, promote_types = _np.matmul, _np.dot, _np.shares_memory, _np.can_cast, _np.promote_types
cumulative_sum, cumulative_prod, concat, permute_dims, matrix_transpose = cumsum, cumprod, concatenate, transpose, lambda x: _np.asarray(x).mT


def asanyarray(a, dtype=None):
    return _np.asarray(a, dtype)


def ascontiguousarray(a, dtype=None):
    return _np.array(a, dtype, ndmin=1)


def _like(a, dtype, shape):
    a = _np.asarray(a)
    return (a.shape if shape is None else shape), (a.dtype if dtype is None else dtype)


def zeros_like(a, dtype=None, order="K", subok=True, shape=None):
    return _np.zeros(*_like(a, dtype, shape))


def ones_like(a, dtype=None, order="K", subok=True, shape=None):
    return _np.ones(*_like(a, dtype, shape))


def empty_like(a, dtype=None, order="K", subok=True, shape=None):
    return _np.empty(*_like(a, dtype, shape))


def full_like(a, fill_value, dtype=None, order="K", subok=True, shape=None):
    shape, dtype = _like(a, dtype, shape)
    return _np.full(shape, fill_value, dtype)


def identity(n, dtype=None):
    return _np.eye(n, dtype=dtype if dtype is not None else float64)


def linspace(start, stop, num=50, endpoint=True, retstep=False, dtype=None, axis=0):
    num = num.__index__()
    if num < 0:
        raise ValueError(f"Number of samples, {num}, must be non-negative.")
    div = num - 1 if endpoint else num
    a = _np.asarray(start) * 1.0
    b = _np.asarray(stop) * 1.0
    delta = b - a
    y = _np.arange(0, num).reshape((num,) + (1,) * delta.ndim) * 1.0
    if div > 0:
        step = delta / div
        if _np.any(step == 0):
            y = y / div * delta
        else:
            y = y * step
    else:
        step = nan
        y = y * delta
    y = y + a
    if endpoint and num > 1:
        y[-1] = b
    if axis != 0:
        y = _np.moveaxis(y, 0, axis)
    if dtype is not None:
        if issubdtype(dtype, integer):
            y = floor(y)
        y = y.astype(dtype)
    return (y, step) if retstep else y


def logspace(start, stop, num=50, endpoint=True, base=10.0, dtype=None, axis=0):
    y = power(base, linspace(start, stop, num=num, endpoint=endpoint, axis=axis))
    return y if dtype is None else y.astype(dtype)


def meshgrid(*xi, copy=True, sparse=False, indexing="xy"):
    if indexing not in ("xy", "ij"):
        raise ValueError("Valid values for `indexing` are 'xy' and 'ij'.")
    n = len(xi)
    xs = [_np.asarray(x).ravel() for x in xi]
    shapes = [(1,) * i + (-1,) + (1,) * (n - i - 1) for i in range(n)]
    sizes = [x.size for x in xs]
    if indexing == "xy" and n > 1:
        shapes[0] = (1, -1) + (1,) * (n - 2)
        shapes[1] = (-1, 1) + (1,) * (n - 2)
        sizes[0], sizes[1] = sizes[1], sizes[0]
    out = [x.reshape(s) for x, s in zip(xs, shapes)]
    if not sparse:
        out = [_np.broadcast_to(x, tuple(sizes)) for x in out]
    return tuple(x.copy() for x in out) if copy else tuple(out)


def atleast_1d(*arys):
    out = [a.reshape(1) if a.ndim == 0 else a for a in map(_np.asarray, arys)]
    return out[0] if len(out) == 1 else tuple(out)


def atleast_2d(*arys):
    out = [a.reshape(1, 1) if a.ndim == 0 else a.reshape(1, a.shape[0]) if a.ndim == 1 else a for a in map(_np.asarray, arys)]
    return out[0] if len(out) == 1 else tuple(out)


def stack(arrays, axis=0, out=None, dtype=None):
    arrays = [_np.asarray(a) for a in arrays]
    if not arrays:
        raise ValueError("need at least one array to stack")
    if _any(a.shape != arrays[0].shape for a in arrays):
        raise ValueError("all input arrays must have the same shape")
    return _np.concatenate([_np.expand_dims(a, axis) for a in arrays], axis, out, dtype)


def vstack(tup, dtype=None):
    return _np.concatenate([atleast_2d(a) for a in tup], 0, dtype=dtype)


row_stack = vstack


def hstack(tup, dtype=None):
    arrs = [atleast_1d(a) for a in tup]
    return _np.concatenate(arrs, 0 if arrs and arrs[0].ndim == 1 else 1, dtype=dtype)


def column_stack(tup):
    arrs = [_np.asarray(a) for a in tup]
    return _np.concatenate([a.reshape(a.size, 1) if a.ndim < 2 else a for a in arrs], 1)


def sum(a, axis=None, dtype=None, out=None, keepdims=False, initial=None, where=True):
    return _np.sum(a, axis, dtype, out, keepdims, initial, where)


def max(a, axis=None, out=None, keepdims=False, initial=None, where=True):
    return _np.max(a, axis, out, keepdims, initial, where)


def min(a, axis=None, out=None, keepdims=False, initial=None, where=True):
    return _np.min(a, axis, out, keepdims, initial, where)


amax, amin = max, min


def any(a, axis=None, out=None, keepdims=False, where=True):
    return _np.any(a, axis, out, keepdims, where)


def all(a, axis=None, out=None, keepdims=False, where=True):
    return _np.all(a, axis, out, keepdims, where)


def round(a, decimals=0, out=None):
    return _np.round(a, decimals, out)


around = round
abs = absolute


def clip(a, a_min=None, a_max=None, out=None, min=None, max=None):
    lo = a_min if min is None else min
    hi = a_max if max is None else max
    r = _np.asarray(a)
    if lo is None and hi is None:
        r = r.copy()
    if lo is not None:
        r = maximum(r, lo)
    if hi is not None:
        r = minimum(r, hi)
    if out is None:
        return r
    _np.assign(out, r)
    return out


def unique(ar, return_index=False, return_inverse=False, return_counts=False, axis=None, **kwargs):
    ar = _np.asarray(ar)
    if axis is not None:
        from _numpy_extra import unique_rows
        return unique_rows(ar, return_index, return_inverse, return_counts, axis)
    values, index, inverse, counts = _np.unique_raw(ar)
    out = [values]
    if return_index:
        out.append(index)
    if return_inverse:
        out.append(inverse)
    if return_counts:
        out.append(counts)
    return out[0] if len(out) == 1 else tuple(out)


def outer(a, b, out=None):
    r = multiply(_np.asarray(a).ravel()[:, None], _np.asarray(b).ravel()[None, :])
    if out is None:
        return r
    _np.assign(out, r)
    return out


def array_equal(a1, a2, equal_nan=False):
    try:
        a, b = _np.asarray(a1), _np.asarray(a2)
    except ValueError:
        return False
    if a.shape != b.shape:
        return False
    same = a == b
    if equal_nan:
        same = same | (isnan(a) & isnan(b))
    return bool(same.all())


def isclose(a, b, rtol=1e-05, atol=1e-08, equal_nan=False):
    x, y = _np.asarray(a), _np.asarray(b)
    if y.dtype.kind in "iub":
        y = y.astype(float)
    result = less_equal(absolute(x - y), atol + rtol * absolute(y)) & isfinite(y) | (x == y)
    if equal_nan:
        result = result | isnan(x) & isnan(y)
    return result


def allclose(a, b, rtol=1e-05, atol=1e-08, equal_nan=False):
    return bool(_np.all(isclose(a, b, rtol, atol, equal_nan)))


def shape(a):
    return _np.asarray(a).shape


def ndim(a):
    return _np.asarray(a).ndim


def size(a, axis=None):
    a = _np.asarray(a)
    return a.size if axis is None else a.shape[axis]


def isscalar(element):
    return isinstance(element, (generic, int, float, complex, str, bytes, bool))


def issubdtype(arg1, arg2):
    def kind(t):
        if isinstance(t, type) and issubclass(t, generic):
            return t
        if t is float:
            return float64
        if t is int:
            return int64
        if t is complex:
            return complex128
        return _np.dtype(t).type

    return issubclass(kind(arg1), kind(arg2))


False_, True_ = bool_(False), bool_(True)


_LAZY = {
    "_numpy_char": "char strings",
    "_numpy_state": "set_printoptions get_printoptions errstate seterr exceptions",
    "_numpy_extra": "ufunc_reduce ufunc_accumulate ufunc_at _reduce_where unique_rows array_split split hsplit vsplit dsplit atleast_3d dstack broadcast_shapes broadcast_arrays result_type indices fromfunction fromiter ix_ argwhere flatnonzero trim_zeros append delete insert",
    "_numpy_index": "unravel_index ravel_multi_index take put take_along_axis put_along_axis compress extract place putmask copyto choose select piecewise fill_diagonal diag_indices diag_indices_from tri tril_indices triu_indices tril_indices_from triu_indices_from",
    "_numpy_func": "rot90 fliplr flipud rollaxis vander apply_along_axis apply_over_axes vectorize frompyfunc iinfo finfo isin in1d intersect1d union1d setdiff1d setxor1d lexsort _mpartition partition argpartition _mresize resize",
    "_numpy_misc": "_specials view pad array2string array_repr array_str format_float_positional iscomplex isreal iscomplexobj isrealobj iterable nan_to_num fix angle real_if_close sinc nditer ndenumerate ndindex",
    "_numpy_stats": "printoptions average percentile quantile nansum nanprod nancumsum nancumprod nanmean nanvar nanstd nanmin nanmax nanargmin nanargmax nanmedian nanpercentile nanquantile diff ediff1d gradient",
    "_numpy_signal": "interp convolve correlate cov corrcoef histogram_bin_edges histogram histogram2d digitize trapezoid trapz unwrap",
    "_numpy_poly": "polyval polyfit roots poly poly1d polyder polyint polyadd polymul polysub",
    "_numpy_grid": "mgrid ogrid r_ c_ s_ index_exp diagflat geomspace hanning hamming blackman bartlett unique_all unique_counts unique_inverse unique_values unstack block sort_complex binary_repr base_repr geterr array_equiv astype may_share_memory setflags asarray_chkfinite bitwise_count modf frexp ldexp lib flagsobj",
    "_numpy_tensor": "vdot vecdot inner cross trace tensordot kron einsum einsum_path matvec vecmat",
    "_numpy_io": "save load savez savez_compressed savetxt loadtxt genfromtxt",
}


def __getattr__(name):
    if name == "linalg":
        import numpy.linalg
    elif name == "random":
        import numpy.random
    elif name == "fft":
        import numpy.fft
    elif name == "testing":
        import numpy.testing
    elif name == "bool":
        return bool_
    else:
        for module, names in _LAZY.items():
            if name in names.split():
                value = getattr(__import__(module), name)
                globals()[name] = value
                return value
        raise AttributeError(f"module 'numpy' has no attribute '{name}'")
    return globals()[name]

