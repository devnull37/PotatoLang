"""numpy print options and floating-point error settings."""
import _np
import numpy as np


def set_printoptions(precision=None, threshold=None, edgeitems=None, linewidth=None, suppress=None, nanstr=None, infstr=None, formatter=None, sign=None, floatmode=None, legacy=None):
    for i, v in ((0, precision), (1, suppress), (2, threshold), (3, edgeitems), (4, linewidth), (6, sign), (7, floatmode)):
        if v is not None:
            np._printoptions[i] = v
    np._printoptions[5] = formatter


def get_printoptions():
    return dict(zip(("precision", "suppress", "threshold", "edgeitems", "linewidth", "formatter", "sign", "floatmode"), np._printoptions))


class _State:
    """Floating-point error settings: nothing here warns, so they are accepted and ignored."""

    def __init__(self, **kwargs):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False

    def __call__(self, f):
        return f


errstate = _State


def seterr(**kwargs):
    return {"divide": "warn", "over": "warn", "under": "ignore", "invalid": "warn"}


class exceptions:
    AxisError = np.AxisError
    ComplexWarning = RuntimeWarning
    VisibleDeprecationWarning = DeprecationWarning
