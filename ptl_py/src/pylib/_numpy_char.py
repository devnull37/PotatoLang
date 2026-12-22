"""numpy.char: string methods applied to every element."""
import numpy as np


def _each(method, dtype=str):
    def apply(a, *args):
        a = np.asarray(a)
        out = [getattr(str(x), method)(*args) for x in a.ravel().tolist()]
        return np.array(out, dtype=dtype).reshape(a.shape)

    apply.__name__ = method
    return apply


class char:
    pass


for _name in "upper lower capitalize title swapcase strip lstrip rstrip zfill center ljust rjust replace".split():
    setattr(char, _name, staticmethod(_each(_name)))
for _name in "count find rfind index".split():
    setattr(char, _name, staticmethod(_each(_name, np.int64)))
for _name in "startswith endswith isalpha isdigit isalnum isnumeric isspace islower isupper".split():
    setattr(char, _name, staticmethod(_each(_name, bool)))
setattr(char, "str_len", staticmethod(_each("__len__", np.int64)))


def _add(a, b):
    a, b = np.broadcast_arrays(np.asarray(a), np.asarray(b))
    out = [str(x) + str(y) for x, y in zip(a.ravel().tolist(), b.ravel().tolist())]
    return np.array(out, dtype=str).reshape(a.shape)


def _multiply(a, n):
    a = np.asarray(a)
    return np.array([str(x) * n for x in a.ravel().tolist()], dtype=str).reshape(a.shape)


def _split(a, sep=None, maxsplit=-1):
    a = np.asarray(a)
    out = np.empty(a.size, dtype=object)
    for i, x in enumerate(a.ravel().tolist()):
        out[i] = str(x).split(sep, maxsplit)
    return out.reshape(a.shape)


def _join(sep, a):
    a = np.asarray(a)
    return np.array([str(sep).join(str(x)) for x in a.ravel().tolist()], dtype=str).reshape(a.shape)


char.add, char.multiply, char.split, char.join = staticmethod(_add), staticmethod(_multiply), staticmethod(_split), staticmethod(_join)
strings = char
