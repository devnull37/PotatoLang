"""Function tools written in Python."""
from collections import namedtuple

WRAPPER_ASSIGNMENTS = ('__module__', '__name__', '__qualname__', '__doc__', '__annotations__', '__type_params__')
WRAPPER_UPDATES = ('__dict__',)
_CacheInfo = namedtuple('CacheInfo', ['hits', 'misses', 'maxsize', 'currsize'])


def update_wrapper(wrapper, wrapped, assigned=WRAPPER_ASSIGNMENTS, updated=WRAPPER_UPDATES):
    for attr in assigned:
        try:
            value = getattr(wrapped, attr)
        except AttributeError:
            pass
        else:
            setattr(wrapper, attr, value)
    for attr in updated:
        getattr(wrapper, attr).update(getattr(wrapped, attr, {}))
    wrapper.__wrapped__ = wrapped
    return wrapper


def wraps(wrapped, assigned=WRAPPER_ASSIGNMENTS, updated=WRAPPER_UPDATES):
    def decorate(wrapper):
        return update_wrapper(wrapper, wrapped, assigned, updated)
    return decorate


def _from(name, other):
    def compare(self, value):
        result = getattr(type(self), name)(self, value)
        if result is NotImplemented:
            return result
        return other(self, value, result)
    return compare


_CONVERT = {
    '__lt__': [('__gt__', lambda s, o, r: not r and s != o), ('__le__', lambda s, o, r: r or s == o), ('__ge__', lambda s, o, r: not r)],
    '__le__': [('__ge__', lambda s, o, r: not r or s == o), ('__lt__', lambda s, o, r: r and s != o), ('__gt__', lambda s, o, r: not r)],
    '__gt__': [('__lt__', lambda s, o, r: not (r or s == o)), ('__ge__', lambda s, o, r: r or s == o), ('__le__', lambda s, o, r: not r)],
    '__ge__': [('__le__', lambda s, o, r: not r or s == o), ('__gt__', lambda s, o, r: r and s != o), ('__lt__', lambda s, o, r: not r)],
}


def total_ordering(cls):
    roots = {op for op in _CONVERT if getattr(cls, op, None) is not getattr(object, op, None)}
    if not roots:
        raise ValueError('must define at least one ordering operation: < > <= >=')
    root = max(roots)
    for name, other in _CONVERT[root]:
        if name not in roots:
            function = _from(root, other)
            function.__name__ = name
            setattr(cls, name, function)
    return cls


def cmp_to_key(mycmp):
    class K:
        __slots__ = ['obj']

        def __init__(self, obj):
            self.obj = obj

        def __lt__(self, other):
            return mycmp(self.obj, other.obj) < 0

        def __gt__(self, other):
            return mycmp(self.obj, other.obj) > 0

        def __eq__(self, other):
            return mycmp(self.obj, other.obj) == 0

        def __le__(self, other):
            return mycmp(self.obj, other.obj) <= 0

        def __ge__(self, other):
            return mycmp(self.obj, other.obj) >= 0

        __hash__ = None
    return K


class cached_property:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, func):
        self.func = func
        self.attrname = None
        self.__doc__ = func.__doc__

    def __set_name__(self, owner, name):
        if self.attrname is None:
            self.attrname = name
        elif name != self.attrname:
            raise TypeError('Cannot assign the same cached_property to two different names '
                            f'({self.attrname!r} and {name!r}).')

    def __get__(self, instance, owner=None):
        if instance is None:
            return self
        if self.attrname is None:
            raise TypeError('Cannot use cached_property instance without calling __set_name__ on it.')
        cache = instance.__dict__
        name = self.attrname
        if name in cache:
            return cache[name]
        value = self.func(instance)
        cache[name] = value
        return value


def _dispatch(cls, registry):
    if cls in registry:
        return registry[cls]
    for base in cls.__mro__:
        if base in registry and base is not object:
            return registry[base]
    best = None
    for kind in registry:
        if kind is not object and issubclass(cls, kind):
            if best is None or issubclass(kind, best):
                best = kind
    return registry[object if best is None else best]


def _is_union(cls):
    return type(cls).__name__ in ('UnionType', '_UnionAlias')


def _is_type(cls):
    return isinstance(cls, type) or (_is_union(cls) and all([isinstance(one, type) for one in cls.__args__]))


def singledispatch(func):
    registry = {}
    cache = {}

    def dispatch(cls):
        try:
            return cache[cls]
        except KeyError:
            found = cache[cls] = _dispatch(cls, registry)
            return found

    def register(cls, func=None):
        if _is_type(cls):
            if func is None:
                return lambda f: register(cls, f)
        else:
            if func is not None:
                raise TypeError(f"Invalid first argument to `register()`. {cls!r} is not a class or union type.")
            hints = getattr(cls, '__annotations__', {})
            if not hints:
                raise TypeError(f"Invalid first argument to `register()`: {cls!r}. "
                                "Use either `@register(some_class)` or plain `@register` on an annotated function.")
            func = cls
            cls = next(iter(hints.values()))
            if isinstance(cls, str):
                from typing import get_type_hints
                cls = next(iter(get_type_hints(func).values()))
            if not _is_type(cls):
                raise TypeError(f"Invalid annotation. {cls!r} " +
                                ('not all arguments are classes.' if _is_union(cls) else 'is not a class.'))
        for one in cls.__args__ if _is_union(cls) else (cls,):
            registry[one] = func
        cache.clear()
        return func

    def wrapper(*args, **kw):
        if not args:
            raise TypeError(f'{name} requires at least 1 positional argument')
        return dispatch(args[0].__class__)(*args, **kw)

    name = getattr(func, '__name__', 'singledispatch function')
    registry[object] = func
    wrapper.register = register
    wrapper.dispatch = dispatch
    wrapper.registry = registry
    wrapper._clear_cache = cache.clear
    update_wrapper(wrapper, func)
    return wrapper


class singledispatchmethod:
    def __init__(self, func):
        self.dispatcher = singledispatch(func)
        self.func = func

    def register(self, cls, method=None):
        return self.dispatcher.register(cls, func=method)

    def __get__(self, obj, cls=None):
        dispatch = self.dispatcher.dispatch

        def _method(*args, **kwargs):
            return dispatch(args[0].__class__).__get__(obj, cls)(*args, **kwargs)
        _method.register = self.register
        update_wrapper(_method, self.func)
        return _method


class partialmethod:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, func, /, *args, **keywords):
        self.func = func
        self.args = args
        self.keywords = keywords

    def __get__(self, obj, cls=None):
        func, first, given = self.func, self.args, self.keywords
        if hasattr(func, '__get__') and not callable(func):
            bound = func.__get__(obj, cls)
            return lambda *args, **kw: bound(*first, *args, **{**given, **kw})
        if obj is None:
            return lambda self, *args, **kw: func(self, *first, *args, **{**given, **kw})
        return lambda *args, **kw: func(obj, *first, *args, **{**given, **kw})
