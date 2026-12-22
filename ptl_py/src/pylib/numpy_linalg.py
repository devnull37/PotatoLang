"""numpy.linalg."""
import _np
import numpy as np
from numpy import LinAlgError
from collections import namedtuple

EigResult = namedtuple("EigResult", ["eigenvalues", "eigenvectors"])
EighResult = namedtuple("EighResult", ["eigenvalues", "eigenvectors"])
QRResult = namedtuple("QRResult", ["Q", "R"])
SVDResult = namedtuple("SVDResult", ["U", "S", "Vh"])
SlogdetResult = namedtuple("SlogdetResult", ["sign", "logabsdet"])

solve, inv, det, cholesky, matmul, dot = _np.solve, _np.inv, _np.det, _np.cholesky, _np.matmul, _np.dot


def qr(a, mode="reduced"):
    r = _np.qr(a, mode)
    return r if mode == "r" else QRResult(*r)


def eig(a):
    return EigResult(*_np.eig(a))


def eigh(a, UPLO="L"):
    return EighResult(*_np.eigh(a, UPLO))


def eigvals(a):
    return _np.eig(a)[0]


def eigvalsh(a, UPLO="L"):
    return _np.eigh(a, UPLO)[0]


def svd(a, full_matrices=True, compute_uv=True, hermitian=False):
    r = _np.svd(a, full_matrices, compute_uv)
    return SVDResult(*r) if compute_uv else r


def svdvals(x):
    return _np.svd(x, False, False)


def slogdet(a):
    return SlogdetResult(*_np.slogdet(a))


def norm(x, ord=None, axis=None, keepdims=False):
    x = np.asarray(x)
    if x.dtype.kind not in "fc":
        x = x.astype(float)
    nd = x.ndim
    if axis is None:
        if ord is None or (ord in ("f", "fro") and nd == 2) or (ord == 2 and nd == 1):
            v = x.ravel()
            if v.dtype.kind == "c":
                re, im = v.real, v.imag
                sq = re.dot(re) + im.dot(im)
            else:
                sq = v.dot(v)
            r = np.sqrt(sq)
            return np.reshape(r, (1,) * nd) if keepdims else r
        axis = tuple(range(nd))
    elif not isinstance(axis, tuple):
        axis = (int(axis),)
    if len(axis) == 1:
        ax = axis[0]
        if ord == np.inf:
            return np.abs(x).max(axis=ax, keepdims=keepdims)
        if ord == -np.inf:
            return np.abs(x).min(axis=ax, keepdims=keepdims)
        if ord == 0:
            return (x != 0).astype(float).sum(axis=ax, keepdims=keepdims)
        if ord == 1:
            return np.abs(x).sum(axis=ax, keepdims=keepdims)
        if ord is None or ord == 2:
            s = (x.conj() * x).real if x.dtype.kind == "c" else x * x
            return np.sqrt(s.sum(axis=ax, keepdims=keepdims))
        if isinstance(ord, str):
            raise ValueError(f"Invalid norm order '{ord}' for vectors")
        absx = np.abs(x)
        absx = absx ** ord
        r = absx.sum(axis=ax, keepdims=keepdims)
        return r ** np.reciprocal(float(ord))
    if len(axis) != 2:
        raise ValueError("Improper number of dimensions to norm.")
    row, col = axis[0] % nd, axis[1] % nd
    if row == col:
        raise ValueError("Duplicate axes given.")
    if ord in (2, -2, "nuc"):
        m = np.moveaxis(x, (row, col), (-2, -1))
        s = _np.svd(m, False, False)
        r = s.max(axis=-1) if ord == 2 else s.min(axis=-1) if ord == -2 else s.sum(axis=-1)
    elif ord in (1, -1):
        c = col - 1 if col > row else col
        r = np.abs(x).sum(axis=row)
        r = r.max(axis=c) if ord == 1 else r.min(axis=c)
    elif ord in (np.inf, -np.inf):
        rr = row - 1 if row > col else row
        r = np.abs(x).sum(axis=col)
        r = r.max(axis=rr) if ord == np.inf else r.min(axis=rr)
    elif ord in (None, "fro", "f"):
        s = (x.conj() * x).real if x.dtype.kind == "c" else x * x
        r = np.sqrt(s.sum(axis=(row, col)))
    else:
        raise ValueError("Invalid norm order for matrices.")
    if keepdims:
        shape = list(x.shape)
        shape[row] = shape[col] = 1
        r = np.reshape(r, shape)
    return r


def vector_norm(x, axis=None, keepdims=False, ord=2):
    x = np.asarray(x)
    if axis is None:
        x = x.ravel()
        axis = 0
    return norm(x, ord, axis, keepdims)


def matrix_norm(x, keepdims=False, ord="fro"):
    return norm(x, ord, (-2, -1), keepdims)


def _square(a):
    if a.ndim < 2:
        raise LinAlgError(f"{a.ndim}-dimensional array given. Array must be at least two-dimensional")
    if a.shape[-1] != a.shape[-2]:
        raise LinAlgError("Last 2 dimensions of the array must be square")


def matrix_power(a, n):
    a = np.asarray(a)
    _square(a)
    try:
        n = n.__index__()
    except AttributeError:
        raise TypeError("exponent must be an integer") from None
    if n == 0:
        out = np.empty_like(a)
        out[...] = np.eye(a.shape[-2], dtype=a.dtype)
        return out
    if n < 0:
        a = inv(a)
        n = -n
    if n == 1:
        return a
    if n == 2:
        return matmul(a, a)
    if n == 3:
        return matmul(matmul(a, a), a)
    z = result = None
    while n > 0:
        z = a if z is None else matmul(z, z)
        n, bit = divmod(n, 2)
        if bit:
            result = z if result is None else matmul(result, z)
    return result


def matrix_rank(A, tol=None, hermitian=False, rtol=None):
    A = np.asarray(A)
    if A.ndim < 2:
        return int(not np.all(A == 0))
    S = _np.svd(A, False, False)
    if tol is None:
        if rtol is None:
            rtol = max(A.shape[-2:]) * np.finfo(S.dtype).eps
        tol = S.max(axis=-1, keepdims=True) * rtol
    return np.count_nonzero(S > tol, axis=-1)


def pinv(a, rcond=None, hermitian=False, rtol=None):
    a = np.asarray(a)
    if rcond is None:
        rcond = 1e-15 if rtol is None else rtol
    u, s, vt = _np.svd(a, False, True)
    cutoff = rcond * s.max(axis=-1, keepdims=True)
    large = s > cutoff
    s = np.where(large, 1 / np.where(large, s, 1), 0)
    return matmul(np.swapaxes(vt, -1, -2), s[..., None] * np.swapaxes(u, -1, -2))


def cond(x, p=None):
    x = np.asarray(x)
    if x.size == 0:
        raise LinAlgError("cond is not defined on empty arrays")
    if p is None or p == 2 or p == -2:
        s = _np.svd(x, False, False)
        return s[..., 0] / s[..., -1] if p != -2 else s[..., -1] / s[..., 0]
    _square(x)
    try:
        other = inv(x)
    except LinAlgError:
        return np.float64(np.inf)
    return norm(x, p, (-2, -1)) * norm(other, p, (-2, -1))


def lstsq(a, b, rcond=None):
    a = np.asarray(a)
    b = np.asarray(b)
    if a.ndim != 2:
        raise LinAlgError(f"{a.ndim}-dimensional array given. Array must be two-dimensional")
    vector = b.ndim == 1
    if vector:
        b = b.reshape(b.size, 1)
    m, n = a.shape
    if b.shape[0] != m:
        raise LinAlgError("Incompatible dimensions")
    a = a.astype(float)
    b = b.astype(float)
    u, s, vt = _np.svd(a, False, True)
    if rcond is None:
        rcond = np.finfo(float).eps * max(m, n)
    elif rcond < 0:
        rcond = np.finfo(float).eps
    mask = s > (rcond * s.max() if s.size else 0)
    rank = int(np.count_nonzero(mask))
    inverse = np.where(mask, 1 / np.where(mask, s, 1), 0)
    x = matmul(vt.T, inverse[:, None] * matmul(u.T, b))
    if rank == n and m > n:
        resid = ((b - matmul(a, x)) ** 2).sum(axis=0)
    else:
        resid = np.array([], float)
    if vector:
        x = x[:, 0]
    return x, resid, rank, s


def multi_dot(arrays):
    arrays = [np.asarray(a) for a in arrays]
    if len(arrays) < 2:
        raise ValueError("Expecting at least two arrays.")
    r = arrays[0]
    for a in arrays[1:]:
        r = dot(r, a)
    return r


def tensorsolve(a, b, axes=None):
    raise NotImplementedError("tensorsolve is not supported")




def outer(x1, x2):
    return np.outer(x1, x2)


def cross(x1, x2, axis=-1):
    return np.cross(x1, x2, axis=axis)


def trace(x, offset=0, dtype=None):
    return np.diagonal(np.asarray(x), offset, -2, -1).sum(-1, dtype=dtype)


def diagonal(x, offset=0):
    return np.diagonal(np.asarray(x), offset, -2, -1)


def tensordot(x1, x2, axes=2):
    return np.tensordot(x1, x2, axes)


def vecdot(x1, x2, axis=-1):
    return np.vecdot(x1, x2, axis)


def matrix_transpose(x):
    return np.asarray(x).mT
