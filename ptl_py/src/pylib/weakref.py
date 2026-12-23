"""Weak references with strong semantics: nothing is collected while the program runs."""
import atexit

_STRONG_ONLY = (int, str, float, bool, type(None), tuple, list, dict, bytes, complex, bytearray)


def _check(obj):
    if type(obj) in _STRONG_ONLY:
        raise TypeError(f"cannot create weak reference to '{type(obj).__name__}' object")


class ref:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, obj, callback=None):
        _check(obj)
        self._obj = obj
        self.__callback__ = callback

    def __call__(self):
        return self._obj

    def __eq__(self, other):
        if not isinstance(other, ref):
            return NotImplemented
        return self._obj == other._obj

    def __hash__(self):
        return hash(self._obj)

    def __repr__(self):
        return f'<weakref at {id(self):#x}; to {type(self._obj).__name__!r} at {id(self._obj):#x}>'


ReferenceType = ref


class WeakMethod(ref):
    def __init__(self, meth, callback=None):
        if not hasattr(meth, '__self__') or not hasattr(meth, '__func__'):
            raise TypeError(f'argument should be a bound method, not {type(meth)}')
        self._obj = meth
        self.__callback__ = callback


def proxy(obj, callback=None):
    _check(obj)
    return obj


def getweakrefcount(obj):
    return 0


def getweakrefs(obj):
    return []


class WeakValueDictionary(dict):
    def __init__(self, other=(), /, **kw):
        super().__init__()
        self.update(other, **kw)

    def __setitem__(self, key, value):
        _check(value)
        dict.__setitem__(self, key, value)

    def update(self, other=(), /, **kw):
        for key, value in dict(other, **kw).items():
            self[key] = value

    def setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return self[key]

    def copy(self):
        return type(self)(self)

    def valuerefs(self):
        return [ref(v) for v in self.values()]

    def itervaluerefs(self):
        return iter(self.valuerefs())

    def __repr__(self):
        return f'<{type(self).__name__} object at {id(self):#x}>'


class WeakKeyDictionary(dict):
    def __init__(self, dict=None):
        super().__init__()
        if dict is not None:
            self.update(dict)

    def __setitem__(self, key, value):
        _check(key)
        super().__setitem__(key, value)

    def update(self, other=(), /, **kw):
        items = other.items() if hasattr(other, 'items') else other
        for key, value in items:
            self[key] = value

    def setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return self[key]

    def copy(self):
        return type(self)(self)

    def keyrefs(self):
        return [ref(k) for k in self]

    def __repr__(self):
        return f'<{type(self).__name__} object at {id(self):#x}>'


class WeakSet(set):
    def __init__(self, data=None):
        super().__init__()
        if data is not None:
            self.update(data)

    def add(self, item):
        _check(item)
        super().add(item)

    def update(self, *others):
        for other in others:
            for item in other:
                self.add(item)

    def copy(self):
        return type(self)(self)

    def __repr__(self):
        return f'<_weakrefset.WeakSet object at {id(self):#x}>'


_finalizers = []
_hooked = []


def _exit():
    while _finalizers:
        f = _finalizers.pop()
        if f.atexit:
            f()


class finalize:
    """Runs when called, or at the end of the program."""

    def __init__(self, obj, func, /, *args, **kwargs):
        _check(obj)
        if not _hooked:
            atexit.register(_exit)
            _hooked.append(True)
        self._info = (obj, func, args, kwargs)
        self.atexit = True
        _finalizers.append(self)

    def detach(self):
        info, self._info = self._info, None
        if info is not None:
            if self in _finalizers:
                _finalizers.remove(self)
            return info

    def peek(self):
        return self._info

    def __call__(self, _=None):
        info = self.detach()
        if info is not None:
            return info[1](*info[2], **info[3])

    @property
    def alive(self):
        return self._info is not None

    def __repr__(self):
        if self._info is None:
            return f'<{type(self).__name__} object at {id(self):#x}; dead>'
        obj = self._info[0]
        return f'<{type(self).__name__} object at {id(self):#x}; for {type(obj).__name__!r} at {id(obj):#x}>'
