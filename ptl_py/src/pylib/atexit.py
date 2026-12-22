"""Exit handlers. The engine calls _run_exitfuncs() after the program."""
import sys

# zero-argument callables in registration order: run them last to first
_handlers = []


class _Handler:
    def __init__(self, func, args, kwargs):
        self.func = func
        self.args = args
        self.kwargs = kwargs

    def __call__(self):
        return self.func(*self.args, **self.kwargs)


def register(func, *args, **kwargs):
    if not callable(func):
        raise TypeError('the first argument must be callable')
    _handlers.append(_Handler(func, args, kwargs))
    return func


def unregister(func):
    _handlers[:] = [h for h in _handlers if h.func != func]


def _run_exitfuncs():
    while _handlers:
        handler = _handlers.pop()
        try:
            handler()
        except BaseException as e:
            import traceback
            print(f'Exception ignored in atexit callback: {handler.func!r}', file=sys.stderr)
            traceback.print_exception(e, file=sys.stderr)


def _clear():
    _handlers.clear()


def _ncallbacks():
    return len(_handlers)
