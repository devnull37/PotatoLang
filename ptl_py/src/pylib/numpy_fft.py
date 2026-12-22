"""numpy.fft."""
import _np
import numpy as np


def _prepare(a, n, axis):
    a = np.asarray(a)
    if n is None:
        n = a.shape[axis]
    if n < 1:
        raise ValueError(f"Invalid number of FFT data points ({n}) specified.")
    a = np.moveaxis(a, axis, -1)
    have = a.shape[-1]
    if have > n:
        a = a[..., :n]
    elif have < n:
        out = np.zeros(a.shape[:-1] + (n,), a.dtype)
        out[..., :have] = a
        a = out
    return a, n


def _scale(r, n, norm, inverse):
    if norm is None or norm == "backward":
        return r
    if norm == "ortho":
        return r * np.sqrt(n) if inverse else r / np.sqrt(n)
    if norm == "forward":
        return r * n if inverse else r / n
    raise ValueError(f'Invalid norm value {norm}; should be "backward","ortho" or "forward".')


def fft(a, n=None, axis=-1, norm=None):
    a, n = _prepare(a, n, axis)
    return np.moveaxis(_scale(_np.fft(a, False), n, norm, False), -1, axis)


def ifft(a, n=None, axis=-1, norm=None):
    a, n = _prepare(a, n, axis)
    return np.moveaxis(_scale(_np.fft(a, True), n, norm, True), -1, axis)


def rfft(a, n=None, axis=-1, norm=None):
    a = np.asarray(a)
    if a.dtype.kind == "c":
        raise TypeError("rfft requires real input")
    a, n = _prepare(a, n, axis)
    r = _scale(_np.fft(a.astype(float), False)[..., :n // 2 + 1], n, norm, False)
    return np.moveaxis(r, -1, axis)


def irfft(a, n=None, axis=-1, norm=None):
    a = np.asarray(a)
    if n is None:
        n = 2 * (a.shape[axis] - 1)
    if n < 1:
        raise ValueError(f"Invalid number of FFT data points ({n}) specified.")
    half = n // 2 + 1
    a, _ = _prepare(a, half, axis)
    full = np.zeros(a.shape[:-1] + (n,), np.complex128)
    full[..., :half] = a
    full[..., 0] = full[..., 0].real
    if n % 2 == 0:
        full[..., n // 2] = full[..., n // 2].real
    mirror = n - half
    if mirror:
        full[..., half:] = np.conjugate(full[..., 1:mirror + 1])[..., ::-1]
    r = _scale(_np.fft(full, True).real, n, norm, True)
    return np.moveaxis(r, -1, axis)


def _over(f, a, s, axes, norm):
    a = np.asarray(a)
    if axes is None:
        axes = tuple(range(a.ndim)) if s is None else tuple(range(-len(s), 0))
    for i in range(len(axes) - 1, -1, -1):
        a = f(a, None if s is None else s[i], axes[i], norm)
    return a


def fftn(a, s=None, axes=None, norm=None):
    return _over(fft, a, s, axes, norm)


def ifftn(a, s=None, axes=None, norm=None):
    return _over(ifft, a, s, axes, norm)


def fft2(a, s=None, axes=(-2, -1), norm=None):
    return _over(fft, a, s, axes, norm)


def ifft2(a, s=None, axes=(-2, -1), norm=None):
    return _over(ifft, a, s, axes, norm)


def fftfreq(n, d=1.0):
    n = n.__index__()
    val = 1.0 / (n * d)
    out = np.empty(n, int)
    k = (n - 1) // 2 + 1
    out[:k] = np.arange(0, k)
    out[k:] = np.arange(-(n // 2), 0)
    return out * val


def rfftfreq(n, d=1.0):
    n = n.__index__()
    return np.arange(0, n // 2 + 1) * (1.0 / (n * d))


def fftshift(x, axes=None):
    x = np.asarray(x)
    if axes is None:
        axes = tuple(range(x.ndim))
    elif isinstance(axes, int):
        axes = (axes,)
    return np.roll(x, tuple(x.shape[a] // 2 for a in axes), axes)


def ifftshift(x, axes=None):
    x = np.asarray(x)
    if axes is None:
        axes = tuple(range(x.ndim))
    elif isinstance(axes, int):
        axes = (axes,)
    return np.roll(x, tuple(-(x.shape[a] // 2) for a in axes), axes)
