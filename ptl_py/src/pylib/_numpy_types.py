"""numpy's scalar types and exceptions."""
import _np

_round = round


class AxisError(ValueError, IndexError):
    __module__ = "numpy.exceptions"


class LinAlgError(ValueError):
    __module__ = "numpy.linalg"


class UFuncTypeError(TypeError):
    __module__ = "numpy._core._exceptions"


class _UFuncNoLoopError(UFuncTypeError):
    __module__ = "numpy._core._exceptions"


class _UFuncOutputCastingError(UFuncTypeError):
    __module__ = "numpy._core._exceptions"


_UFuncNoLoopError.__name__ = _UFuncOutputCastingError.__name__ = "UFuncTypeError"


def _unary(name):
    def method(self):
        return _np.ufunc(name, (self,), None, None, None)
    return method


class generic:
    __module__ = "numpy"
    def __new__(cls, x=0):
        return _np.convert(x, cls._np_code)

    def __repr__(self):
        return _np.scalar_repr(self)

    def __str__(self):
        return _np.scalar_str(self)

    def __format__(self, spec):
        return format(_np.item(self), spec) if spec else str(self)

    __neg__ = _unary("negative")
    __pos__ = _unary("positive")
    __abs__ = _unary("absolute")
    __invert__ = _unary("invert")

    def __getattr__(self, name):
        return getattr(_np.asarray(self), name)

    def item(self):
        return _np.item(self)


class number(generic):
    __module__ = "numpy"
    def __bool__(self):
        return bool(_np.item(self))

    def __getitem__(self, i):
        return _np.asarray(self)[i]

    def __round__(self, n=None):
        return _round(_np.item(self)) if n is None else _np.round(self, n)


class integer(number):
    __module__ = "numpy"
    _np_abstract = 4

    def __index__(self):
        return _np.item(self)

    def __int__(self):
        return _np.item(self)

    def __float__(self):
        return float(_np.item(self))


class signedinteger(integer):
    __module__ = "numpy"


class unsignedinteger(integer):
    __module__ = "numpy"
    _np_abstract = 8


class inexact(number):
    __module__ = "numpy"
    _np_abstract = 10


class floating(inexact):
    __module__ = "numpy"


class complexfloating(inexact):
    __module__ = "numpy"
    _np_abstract = 11


class character(generic):
    __module__ = "numpy"


class int8(signedinteger):
    __module__ = "numpy"
    _np_code = 1


class int16(signedinteger):
    __module__ = "numpy"
    _np_code = 2


class int32(signedinteger):
    __module__ = "numpy"
    _np_code = 3


class int64(signedinteger):
    __module__ = "numpy"
    _np_code = 4


class uint8(unsignedinteger):
    __module__ = "numpy"
    _np_code = 5


class uint16(unsignedinteger):
    __module__ = "numpy"
    _np_code = 6


class uint32(unsignedinteger):
    __module__ = "numpy"
    _np_code = 7


class uint64(unsignedinteger):
    __module__ = "numpy"
    _np_code = 8


class float32(floating):
    __module__ = "numpy"
    _np_code = 9

    def __int__(self):
        return int(_np.item(self))

    def __float__(self):
        return _np.item(self)


class float64(floating, float):
    __module__ = "numpy"
    _np_code = 10


class complex128(complexfloating, complex):
    __module__ = "numpy"
    _np_code = 11


class str_(str, character):
    __module__ = "numpy"
    _np_code = 12

    def __new__(cls, x=""):
        return _np.convert(x, 12)

    def __repr__(self):
        return _np.scalar_repr(self)

    def __str__(self):
        return _np.item(self)


class object_(generic):
    __module__ = "numpy"
    _np_code = 13

    def __new__(cls, x=None):
        return x


def _bool_int(self):
    return 1 if _np.item(self) else 0


bool_ = type("bool", (generic,), {
    "_np_code": 0, "__module__": "numpy",
    "__bool__": lambda self: _np.item(self),
    "__int__": _bool_int,
    "__float__": lambda self: float(_bool_int(self)),
    "__getitem__": lambda self, i: _np.asarray(self)[i],
})
_sct = (bool_, int8, int16, int32, int64, uint8, uint16, uint32, uint64, float32, float64, complex128, str_, object_)
