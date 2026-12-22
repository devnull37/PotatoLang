"""numpy.testing: the assertions programs use to check themselves."""
import numpy as np


def _fail(header, err_msg, x, y):
    note = f"\n{err_msg}" if err_msg else ""
    raise AssertionError(f"\n{header}{note}\n ACTUAL: {x!r}\n DESIRED: {y!r}")


def assert_equal(actual, desired, err_msg="", verbose=True, strict=False):
    if isinstance(desired, dict):
        assert_equal(sorted(actual), sorted(desired), err_msg)
        for k in desired:
            assert_equal(actual[k], desired[k], err_msg)
    elif isinstance(desired, (list, tuple)):
        assert_equal(len(actual), len(desired), err_msg)
        for a, b in zip(actual, desired):
            assert_equal(a, b, err_msg)
    elif isinstance(actual, np.ndarray) or isinstance(desired, np.ndarray):
        assert_array_equal(actual, desired, err_msg)
    elif not (actual == desired or (actual != actual and desired != desired)):
        _fail("Items are not equal:", err_msg, actual, desired)


def assert_array_equal(actual, desired, err_msg="", verbose=True, strict=False):
    a, b = np.asarray(actual), np.asarray(desired)
    if strict and (a.shape != b.shape or a.dtype != b.dtype):
        _fail("Arrays are not equal", err_msg, a, b)
    try:
        a, b = np.broadcast_arrays(a, b)
    except ValueError:
        _fail("Arrays are not equal", err_msg, a, b)
    same = a == b
    if a.dtype.kind in "fc" and b.dtype.kind in "fc":
        same = same | (np.isnan(a) & np.isnan(b))
    if not np.all(same):
        _fail("Arrays are not equal", err_msg, np.asarray(actual), np.asarray(desired))


def assert_allclose(actual, desired, rtol=1e-07, atol=0, equal_nan=True, err_msg="", verbose=True, strict=False):
    a, b = np.asarray(actual), np.asarray(desired)
    ok = np.isclose(a, b, rtol=rtol, atol=atol, equal_nan=equal_nan)
    if not np.all(ok):
        _fail(f"Not equal to tolerance rtol={rtol:g}, atol={atol:g}", err_msg, a, b)


def assert_array_almost_equal(actual, desired, decimal=6, err_msg="", verbose=True):
    a, b = np.asarray(actual), np.asarray(desired)
    a, b = np.broadcast_arrays(a, b)
    ok = (np.abs(a - b) < 1.5 * 10.0 ** (-decimal)) | (a == b) | (np.isnan(a) & np.isnan(b))
    if not np.all(ok):
        _fail(f"Arrays are not almost equal to {decimal} decimals", err_msg, a, b)


def assert_almost_equal(actual, desired, decimal=7, err_msg="", verbose=True):
    if np.ndim(actual) or np.ndim(desired):
        assert_array_almost_equal(actual, desired, decimal, err_msg)
    elif not (abs(desired - actual) < 1.5 * 10.0 ** (-decimal) or actual == desired or (actual != actual and desired != desired)):
        _fail(f"Arrays are not almost equal to {decimal} decimals", err_msg, actual, desired)


def assert_raises(exception, func=None, *args, **kwargs):
    if func is not None:
        try:
            func(*args, **kwargs)
        except exception:
            return None
        raise AssertionError(f"{exception.__name__} not raised")

    class _Context:
        def __enter__(self):
            return self

        def __exit__(self, kind, value, tb):
            if kind is None:
                raise AssertionError(f"{exception.__name__} not raised")
            return issubclass(kind, exception)

    return _Context()


def assert_(condition, msg=""):
    if not condition:
        raise AssertionError(msg)
