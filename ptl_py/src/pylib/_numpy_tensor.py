"""inner, cross, tensordot, einsum and friends (loaded on first use)."""
import _np
import numpy as np


def vdot(a, b):
    a = np.asarray(a).ravel()
    b = np.asarray(b).ravel()
    if a.size != b.size:
        raise ValueError(f"shapes ({a.size},) and ({b.size},) not aligned: {a.size} (dim 0) != {b.size} (dim 0)")
    if a.dtype.kind == "c":
        a = a.conj()
    return np.dot(a, b)


def vecdot(x1, x2, axis=-1):
    x1, x2 = np.asarray(x1), np.asarray(x2)
    if x1.dtype.kind == "c":
        x1 = x1.conj()
    return np.sum(x1 * x2, axis=axis)


def inner(a, b):
    a, b = np.asarray(a), np.asarray(b)
    if a.ndim == 0 or b.ndim == 0:
        return np.multiply(a, b)
    if b.ndim > 1:
        b = np.swapaxes(b, -1, -2)
    return np.dot(a, b)


def cross(a, b, axisa=-1, axisb=-1, axisc=-1, axis=None):
    if axis is not None:
        axisa = axisb = axisc = axis
    a = np.moveaxis(np.asarray(a), axisa, -1)
    b = np.moveaxis(np.asarray(b), axisb, -1)
    na, nb = a.shape[-1], b.shape[-1]
    if na not in (2, 3) or nb not in (2, 3):
        raise ValueError("incompatible dimensions for cross product\n(dimension must be 2 or 3)")
    a0, a1 = a[..., 0], a[..., 1]
    b0, b1 = b[..., 0], b[..., 1]
    a2 = a[..., 2] if na == 3 else 0
    b2 = b[..., 2] if nb == 3 else 0
    z = np.asarray(a0 * b1 - a1 * b0)
    if na == 2 and nb == 2:
        return z[()]
    x = np.asarray(a1 * b2 - a2 * b1)
    y = np.asarray(a2 * b0 - a0 * b2)
    x, y, z = np.broadcast_arrays(x, y, z)
    t = np.promote_types(a.dtype, b.dtype)
    out = np.stack([x, y, z], -1).astype(t)
    return np.moveaxis(out, -1, axisc) if out.ndim > 1 else out


def trace(a, offset=0, axis1=0, axis2=1, dtype=None, out=None):
    return np.diagonal(np.asarray(a), offset, axis1, axis2).sum(-1, dtype=dtype, out=out)


def tensordot(a, b, axes=2):
    a, b = np.asarray(a), np.asarray(b)
    if isinstance(axes, int):
        ax_a = list(range(a.ndim - axes, a.ndim))
        ax_b = list(range(0, axes))
    else:
        ax_a, ax_b = axes
        ax_a = [ax_a] if isinstance(ax_a, int) else list(ax_a)
        ax_b = [ax_b] if isinstance(ax_b, int) else list(ax_b)
    ax_a = [x % a.ndim for x in ax_a] if a.ndim else []
    ax_b = [x % b.ndim for x in ax_b] if b.ndim else []
    if len(ax_a) != len(ax_b) or any(a.shape[i] != b.shape[j] for i, j in zip(ax_a, ax_b)):
        raise ValueError("shape-mismatch for sum")
    free_a = [i for i in range(a.ndim) if i not in ax_a]
    free_b = [i for i in range(b.ndim) if i not in ax_b]
    n = _product(a.shape[i] for i in ax_a)
    at = np.transpose(a, free_a + ax_a).reshape(_product(a.shape[i] for i in free_a), n)
    bt = np.transpose(b, ax_b + free_b).reshape(n, _product(b.shape[i] for i in free_b))
    return np.dot(at, bt).reshape(tuple(a.shape[i] for i in free_a) + tuple(b.shape[i] for i in free_b))


def _product(items):
    r = 1
    for x in items:
        r *= x
    return r


def kron(a, b):
    a, b = np.asarray(a), np.asarray(b)
    nd = max(a.ndim, b.ndim)
    if a.ndim == 0 or b.ndim == 0:
        return np.multiply(a, b)
    sa = (1,) * (nd - a.ndim) + a.shape
    sb = (1,) * (nd - b.ndim) + b.shape
    x = a.reshape(tuple(v for s in sa for v in (s, 1)))
    y = b.reshape(tuple(v for s in sb for v in (1, s)))
    return (x * y).reshape(tuple(p * q for p, q in zip(sa, sb)))


_LETTERS = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"


def _parse(args):
    if not args:
        raise ValueError("No input operands")
    if not isinstance(args[0], str):
        ops, subs, out = [], [], None
        args = list(args)
        while len(args) >= 2:
            ops.append(args.pop(0))
            subs.append("".join("..." if x is Ellipsis else _LETTERS[x] for x in args.pop(0)))
        if args:
            out = "".join("..." if x is Ellipsis else _LETTERS[x] for x in args[0])
    else:
        spec = args[0].replace(" ", "")
        ops = list(args[1:])
        if "->" in spec:
            left, out = spec.split("->", 1)
        else:
            left, out = spec, None
        subs = left.split(",")
    if len(subs) != len(ops):
        raise ValueError("more operands provided to einstein sum function than specified in the subscripts string" if len(ops) > len(subs) else "fewer operands provided to einstein sum function than specified in the subscripts string")
    ops = [np.asarray(o) for o in ops]
    used = set(c for s in subs for c in s if c.isalpha())
    spare = [c for c in _LETTERS if c not in used and c not in (out or "")]
    widest = 0
    for s, o in zip(subs, ops):
        if "..." in s:
            widest = max(widest, o.ndim - len(s.replace("...", "")))
        elif len(s) != o.ndim:
            raise ValueError("einstein sum subscripts string contains too many subscripts for operand" if len(s) > o.ndim else "operand has more dimensions than subscripts given in einstein sum, but no '...' ellipsis provided to broadcast the extra dimensions.")
    dots = "".join(spare[:widest])
    full = []
    for s, o in zip(subs, ops):
        if "..." in s:
            k = o.ndim - len(s.replace("...", ""))
            if k < 0:
                raise ValueError("einstein sum subscripts string contains too many subscripts for operand")
            s = s.replace("...", dots[widest - k:])
        for c in s:
            if not c.isalpha():
                raise ValueError(f"invalid subscript '{c}' in einstein sum subscripts string, subscripts must be letters")
        full.append(s)
    if out is None:
        counts = {}
        for s in subs:
            for c in s:
                if c.isalpha():
                    counts[c] = counts.get(c, 0) + 1
        out = dots + "".join(sorted(c for c in counts if counts[c] == 1))
    else:
        out = out.replace("...", dots)
        for c in out:
            if out.count(c) != 1:
                raise ValueError(f"einstein sum subscripts string includes output subscript '{c}' multiple times")
            if not any(c in s for s in full):
                raise ValueError(f"einstein sum subscripts string included output subscript '{c}' which never appeared in an input")
    sizes = {}
    for s, o in zip(full, ops):
        for c, d in zip(s, o.shape):
            if sizes.get(c, 1) != 1 and d not in (1, sizes[c]):
                raise ValueError(f"operands could not be broadcast together with remapped shapes [original->remapped]: size {d} is different from {sizes[c]} for label '{c}'")
            if sizes.get(c, 1) == 1:
                sizes[c] = d
    return full, out, ops, sizes


def _reduce(x, sub, keep, sizes):
    """Take diagonals of repeated labels and sum out those not in `keep`."""
    while len(set(sub)) < len(sub):
        for i, c in enumerate(sub):
            j = sub.find(c, i + 1)
            if j >= 0:
                x = np.diagonal(x, 0, i, j)
                sub = sub[:i] + sub[i + 1:j] + sub[j + 1:] + c
                break
    drop = tuple(i for i, c in enumerate(sub) if c not in keep)
    if drop:
        x = x.sum(axis=drop, dtype=x.dtype)
        x = np.asarray(x)
        sub = "".join(c for c in sub if c in keep)
    return x, sub


def einsum(*args, out=None, dtype=None, optimize=False, order="K", casting="safe"):
    subs, result, ops, sizes = _parse(args)
    t = ops[0].dtype
    for o in ops[1:]:
        t = np.promote_types(t, o.dtype)
    if dtype is not None:
        t = np.dtype(dtype)
    ops = [o.astype(t, copy=False) for o in ops]
    for i, (s, o) in enumerate(zip(subs, ops)):
        shape = tuple(sizes[c] for c in s)
        if o.shape != shape:
            ops[i] = np.broadcast_to(o, shape)
    x, xs = ops[0], subs[0]
    x, xs = _reduce(x, xs, set(result) | set("".join(subs[1:])), sizes)
    for k in range(1, len(ops)):
        later = set(result) | set("".join(subs[k + 1:]))
        y, ys = _reduce(ops[k], subs[k], later | set(xs), sizes)
        x, xs = _reduce(x, xs, later | set(ys), sizes)
        batch = [c for c in xs if c in ys and c in later]
        inner_ = [c for c in xs if c in ys and c not in later]
        left = [c for c in xs if c not in ys]
        right = [c for c in ys if c not in xs]
        nb = _product(sizes[c] for c in batch)
        nl = _product(sizes[c] for c in left)
        nr = _product(sizes[c] for c in right)
        ni = _product(sizes[c] for c in inner_)
        a = np.transpose(x, [xs.index(c) for c in batch + left + inner_]).reshape(nb, nl, ni)
        b = np.transpose(y, [ys.index(c) for c in batch + inner_ + right]).reshape(nb, ni, nr)
        if not inner_:
            r = a * b
        elif t.kind == "b":
            r = np.matmul(a, b)
        else:
            r = np.matmul(a, b)
        xs = "".join(batch + left + right)
        x = r.reshape(tuple(sizes[c] for c in xs))
    x, xs = _reduce(x, xs, set(result), sizes)
    x = np.transpose(x, [xs.index(c) for c in result]) if result else x
    if out is not None:
        _np.assign(out, x)
        return out
    if not result:
        return x[()]
    return x


def einsum_path(*args, **kwargs):
    raise NotImplementedError("einsum_path is not supported")


def matvec(x1, x2):
    return np.matmul(np.asarray(x1), np.asarray(x2)[..., None])[..., 0]


def vecmat(x1, x2):
    return np.matmul(np.asarray(x1).conj()[..., None, :], np.asarray(x2))[..., 0, :]
