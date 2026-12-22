"""Temporary files under 'tmp' with deterministic names; anonymous ones stay in memory."""
import io
import os
import shutil

tempdir = None
template = 'tmp'
TMP_MAX = 10000

_count = [0]
_fds = {}
_LETTERS = 'abcdefghijklmnopqrstuvwxyz0123456789_'


def gettempdir():
    return tempdir if tempdir is not None else 'tmp'


def gettempdirb():
    return gettempdir().encode()


def gettempprefix():
    return template


def gettempprefixb():
    return template.encode()


def _random_name():
    _count[0] += 1
    n = _count[0] * 2654435761 % 37 ** 8
    out = []
    for _ in range(8):
        n, digit = divmod(n, 37)
        out.append(_LETTERS[digit])
    return ''.join(out)


def _candidate(suffix, prefix, dir):
    suffix = '' if suffix is None else suffix
    prefix = template if prefix is None else prefix
    if dir is None:
        dir = gettempdir()
        if not os.path.isdir(dir):
            os.makedirs(dir, exist_ok=True)
    else:
        dir = os.fspath(dir)
        if dir and not os.path.isdir(dir):
            raise FileNotFoundError(2, 'No such file or directory', os.path.join(dir, prefix + _random_name() + suffix))
    while True:
        path = os.path.join(dir, prefix + _random_name() + suffix)
        if not os.path.exists(path):
            return path


def mktemp(suffix='', prefix=template, dir=None):
    return _candidate(suffix, prefix, dir)


def mkdtemp(suffix=None, prefix=None, dir=None):
    path = _candidate(suffix, prefix, dir)
    os.mkdir(path)
    return path


def _path_of(fd):
    path = _fds.get(fd)
    if path is None:
        raise OSError(9, 'Bad file descriptor')
    return path


def _fdopen(fd, mode='r', buffering=-1, encoding=None, errors=None, newline=None, closefd=True):
    path = _path_of(fd)
    del _fds[fd]
    return open(path, mode, buffering, encoding, errors, newline)


def _close(fd):
    _path_of(fd)
    del _fds[fd]


def _write(fd, data):
    with open(_path_of(fd), 'ab') as f:
        f.write(data)
    return len(data)


def mkstemp(suffix=None, prefix=None, dir=None, text=False):
    path = _candidate(suffix, prefix, dir)
    open(path, 'xb').close()
    fd = 100 + _count[0]
    _fds[fd] = path
    # the engine has no file descriptors: os gets the calls that go with mkstemp
    for name, function in (('fdopen', _fdopen), ('close', _close), ('write', _write)):
        if not hasattr(os, name):
            setattr(os, name, function)
    return fd, path


class _TemporaryFileWrapper:
    def __init__(self, file, name, delete, delete_on_close):
        self.file = file
        self.name = name
        self.delete = delete
        self._delete_on_close = delete_on_close

    def __getattr__(self, name):
        return getattr(self.__dict__['file'], name)

    def _unlink(self):
        if self.delete and os.path.isfile(self.name):
            os.remove(self.name)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.file.close()
        self._unlink()

    def close(self):
        self.file.close()
        if self._delete_on_close:
            self._unlink()

    def write(self, data):
        return self.file.write(data)

    def read(self, *args):
        return self.file.read(*args)

    def __iter__(self):
        for line in self.file:
            yield line


def NamedTemporaryFile(mode='w+b', buffering=-1, encoding=None, newline=None, suffix=None, prefix=None, dir=None,
                       delete=True, *, errors=None, delete_on_close=True):
    path = _candidate(suffix, prefix, dir)
    file = open(path, mode, buffering, encoding, errors, newline)
    return _TemporaryFileWrapper(file, path, delete, delete_on_close)


def TemporaryFile(mode='w+b', buffering=-1, encoding=None, newline=None, suffix=None, prefix=None, dir=None, *,
                  errors=None):
    return io.BytesIO() if 'b' in mode else io.StringIO()


class SpooledTemporaryFile:
    def __init__(self, max_size=0, mode='w+b', buffering=-1, encoding=None, newline=None, suffix=None, prefix=None,
                 dir=None, *, errors=None):
        self._file = TemporaryFile(mode)
        self._max_size = max_size
        self._rolled = False
        self.mode = mode
        self.name = None

    def _check(self):
        if self._max_size and self._file.tell() > self._max_size:
            self._rolled = True

    def rollover(self):
        self._rolled = True

    def write(self, data):
        n = self._file.write(data)
        self._check()
        return n

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def __getattr__(self, name):
        return getattr(self.__dict__['_file'], name)

    def __enter__(self):
        if self._file.closed:
            raise ValueError('Cannot enter context with closed file')
        return self

    def __exit__(self, *exc):
        self._file.close()

    def __iter__(self):
        for line in self._file:
            yield line

    @property
    def closed(self):
        return self._file.closed

    def close(self):
        self._file.close()


class TemporaryDirectory:
    def __init__(self, suffix=None, prefix=None, dir=None, ignore_cleanup_errors=False, *, delete=True):
        self.name = mkdtemp(suffix, prefix, dir)
        self._ignore = ignore_cleanup_errors
        self._delete = delete

    def __repr__(self):
        return f'<{type(self).__name__} {self.name!r}>'

    def __enter__(self):
        return self.name

    def __exit__(self, *exc):
        if self._delete:
            self.cleanup()

    def cleanup(self):
        if os.path.isdir(self.name):
            shutil.rmtree(self.name, ignore_errors=self._ignore)
