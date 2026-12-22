"""Deterministic profiler of the program's own functions; times come from the engine's step count."""
import sys

__all__ = ['run', 'runctx', 'Profile']


class Profile:
    def __init__(self, timer=None, timeunit=0.0, subcalls=True, builtins=True):
        self._rows = {}
        self._on = False

    def enable(self, subcalls=True, builtins=True):
        sys._profile(True)
        self._on = True

    def disable(self):
        if not self._on:
            return
        self._on = False
        for file, line, name, primitive, calls, own, total in sys._profile(False):
            row = self._rows.setdefault((file, line, name), [0, 0, 0.0, 0.0])
            row[0] += primitive
            row[1] += calls
            row[2] += own
            row[3] += total

    def create_stats(self):
        self.disable()
        self.snapshot_stats()

    def snapshot_stats(self):
        self.stats = {key: (row[0], row[1], row[2], row[3], {}) for key, row in self._rows.items()}

    def print_stats(self, sort=-1):
        import pstats
        pstats.Stats(self).strip_dirs().sort_stats(sort).print_stats()

    def dump_stats(self, file):
        raise NotImplementedError('profile files are not supported in the sandbox')

    def run(self, cmd):
        import __main__
        return self.runctx(cmd, __main__.__dict__, __main__.__dict__)

    def runctx(self, cmd, globals, locals):
        code = compile(cmd, '<string>', 'exec')
        self.enable()
        try:
            exec(code, globals, locals)
        finally:
            self.disable()
        return self

    def runcall(self, func, /, *args, **kw):
        self.enable()
        try:
            return func(*args, **kw)
        finally:
            self.disable()

    def __enter__(self):
        self.enable()
        return self

    def __exit__(self, *exc_info):
        self.disable()


def _finish(profile, filename, sort):
    if filename is not None:
        profile.dump_stats(filename)
    else:
        profile.print_stats(sort)


def run(statement, filename=None, sort=-1):
    profile = Profile()
    try:
        profile.run(statement)
    except SystemExit:
        pass
    finally:
        _finish(profile, filename, sort)


def runctx(statement, globals, locals, filename=None, sort=-1):
    profile = Profile()
    try:
        profile.runctx(statement, globals, locals)
    except SystemExit:
        pass
    finally:
        _finish(profile, filename, sort)
