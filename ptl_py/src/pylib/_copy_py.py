"""The rest of `copy`."""


class Error(Exception):
    pass


error = Error


def replace(obj, /, **changes):
    func = getattr(obj.__class__, '__replace__', None)
    if func is None:
        raise TypeError(f'replace() does not support {obj.__class__.__name__} objects')
    return func(obj, **changes)
