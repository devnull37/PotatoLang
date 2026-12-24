"""Context variables: ContextVar, Token, Context, copy_context."""
from collections.abc import Mapping


class _Missing:
    def __repr__(self):
        return '<Token.MISSING>'


class Token:
    __class_getitem__ = classmethod(type(list[int]))
    MISSING = _Missing()

    def __init__(self, var, ctx, old):
        self._var, self._ctx, self._old, self._used = var, ctx, old, False

    var = property(lambda self: self._var)
    old_value = property(lambda self: self._old)

    def __repr__(self):
        used = ' used' if self._used else ''
        return f'<Token{used} var={self._var!r} at {id(self):#014x}>'


class ContextVar:
    def __init__(self, name, *, default=Token.MISSING):
        if not isinstance(name, str):
            raise TypeError('context variable name must be a str')
        self._name, self._default = name, default

    name = property(lambda self: self._name)

    def __class_getitem__(cls, item):
        from types import GenericAlias
        return GenericAlias(cls, item)

    def get(self, default=Token.MISSING):
        data = _current[0]._data
        if self in data:
            return data[self]
        for value in (default, self._default):
            if value is not Token.MISSING:
                return value
        raise LookupError(self)

    def set(self, value):
        ctx = _current[0]
        token = Token(self, ctx, ctx._data.get(self, Token.MISSING))
        ctx._data[self] = value
        return token

    def reset(self, token):
        if not isinstance(token, Token):
            raise TypeError(f'expected an instance of Token, got {token!r}')
        if token._used:
            raise RuntimeError(f'{token!r} has already been used once')
        if token._var is not self:
            raise ValueError(f'{token!r} was created by a different ContextVar')
        if token._ctx is not _current[0]:
            raise ValueError(f'{token!r} was created in a different Context')
        token._used = True
        if token._old is Token.MISSING:
            token._ctx._data.pop(self, None)
        else:
            token._ctx._data[self] = token._old

    def __repr__(self):
        default = '' if self._default is Token.MISSING else f' default={self._default!r}'
        return f'<ContextVar name={self._name!r}{default} at {id(self):#014x}>'


class Context(Mapping):
    def __init__(self):
        self._data = {}
        self._entered = False

    def run(self, callable, /, *args, **kwargs):
        if self._entered:
            raise RuntimeError(f'cannot enter context: {self!r} is already entered')
        previous = _current[0]
        self._entered = True
        _current[0] = self
        try:
            return callable(*args, **kwargs)
        finally:
            _current[0] = previous
            self._entered = False

    def copy(self):
        ctx = Context()
        ctx._data = self._data.copy()
        return ctx

    def __getitem__(self, var):
        if not isinstance(var, ContextVar):
            raise TypeError(f'a ContextVar key was expected, got {var!r}')
        return self._data[var]

    def __iter__(self):
        return iter(self._data)

    def __len__(self):
        return len(self._data)

    def __repr__(self):
        return f'<_contextvars.Context object at {id(self):#014x}>'


_current = [Context()]


def copy_context():
    return _current[0].copy()
