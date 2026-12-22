"""The rest of `copy`."""


class Error(Exception):
    pass


error = Error


def replace(obj, /, **changes):
    func = getattr(obj.__class__, '__replace__', None)
    if func is None:
        raise TypeError(f'replace() does not support {obj.__class__.__name__} objects')
    return func(obj, **changes)


def _by_state(x, memo):
    """Copy an object whose class says how: `__reduce__`, `__getstate__` or `__setstate__`.
    `memo` is None for a shallow copy."""
    import copy
    cls = type(x)
    if any('__reduce_ex__' in c.__dict__ for c in cls.__mro__ if c is not object):
        rv = x.__reduce_ex__(4)
    elif any('__reduce__' in c.__dict__ for c in cls.__mro__ if c is not object and c.__module__ != 'builtins'):
        rv = x.__reduce__()
    else:
        rv = None
    items = pairs = None
    if rv is None:
        y = cls.__new__(cls)
        if memo is not None:
            memo[id(x)] = y
        state = x.__getstate__()
    else:
        if isinstance(rv, str):
            return x
        func, args = rv[0], rv[1]
        state, items, pairs = (tuple(rv[2:]) + (None, None, None))[:3]
        if memo is not None:
            args = [copy.deepcopy(a, memo) for a in args]
        y = func(*args)
        if memo is not None:
            memo[id(x)] = y
    if items is not None:
        for item in items:
            y.append(item if memo is None else copy.deepcopy(item, memo))
    if pairs is not None:
        for key, value in pairs:
            if memo is not None:
                key, value = copy.deepcopy(key, memo), copy.deepcopy(value, memo)
            y[key] = value
    if state is None:
        return y
    if memo is not None:
        state = copy.deepcopy(state, memo)
    if hasattr(y, '__setstate__'):
        y.__setstate__(state)
        return y
    slots = None
    if isinstance(state, tuple) and len(state) == 2:
        state, slots = state
    if state:
        y.__dict__.update(state)
    if slots:
        for key, value in slots.items():
            setattr(y, key, value)
    return y
