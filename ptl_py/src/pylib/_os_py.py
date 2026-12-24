"""Directory and environment helpers."""
import os
from collections import namedtuple
from abc import ABC, abstractmethod

error = OSError


class stat_result(namedtuple('stat_result', 'st_mode st_ino st_dev st_nlink st_uid st_gid st_size st_atime st_mtime st_ctime')):
    # as tuple items the times are ints, as attributes floats
    st_atime = property(lambda self: float(self[7]))
    st_mtime = property(lambda self: float(self[8]))
    st_ctime = property(lambda self: float(self[9]))

    def __repr__(self):
        return 'os.' + super().__repr__()


terminal_size = namedtuple('terminal_size', ['columns', 'lines'])


class PathLike(ABC):
    __class_getitem__ = classmethod(type(list[int]))

    @abstractmethod
    def __fspath__(self):
        raise NotImplementedError

    @classmethod
    def __subclasshook__(cls, subclass):
        if cls is PathLike:
            return hasattr(subclass, '__fspath__')
        return NotImplemented


def fspath(path):
    if isinstance(path, (str, bytes)):
        return path
    if hasattr(type(path), '__fspath__'):
        return type(path).__fspath__(path)
    raise TypeError(f'expected str, bytes or os.PathLike object, not {type(path).__name__}')


SEEK_SET, SEEK_CUR, SEEK_END = 0, 1, 2


def fsdecode(filename):
    path = fspath(filename)
    return path.decode('utf-8', 'surrogateescape') if isinstance(path, bytes) else path


def fsencode(filename):
    path = fspath(filename)
    return path.encode('utf-8', 'surrogateescape') if isinstance(path, str) else path


def getenv(key, default=None):
    return os.environ.get(key, default)


def putenv(key, value):
    os.environ[key] = value


def makedirs(name, mode=0o777, exist_ok=False):
    file, folder, _ = os._stat('os.path.exists', name)
    if file or folder:
        if exist_ok and folder:
            return
        raise FileExistsError(17, 'File exists', fspath(name))
    os._mkdir(name)


def removedirs(name):
    os.rmdir(name)


def stat(path, **kwargs):
    file, folder, size = os._stat('os.path.getsize', path)
    if not file and not folder:
        raise FileNotFoundError(2, 'No such file or directory', fspath(path))
    return stat_result(0o040755 if folder else 0o100644, hash(os.path.abspath(path)) & 0x7fffffff, 1, 1, 0, 0, size, 0, 0, 0)


def access(path, mode, **kwargs):
    file, folder, _ = os._stat('os.path.exists', path)
    return file or folder


def get_terminal_size(fallback=(80, 24)):
    return terminal_size(*fallback)


def uname():
    return namedtuple('uname_result', 'sysname nodename release version machine')('Linux', 'sandbox', '', '', 'x86_64')


class DirEntry:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, folder, name):
        self.name = name
        self.path = os.path.join(folder, name)

    def __repr__(self):
        return f'<DirEntry {self.name!r}>'

    def __fspath__(self):
        return self.path

    def is_file(self, **kwargs):
        return os.path.isfile(self.path)

    def is_dir(self, **kwargs):
        return os.path.isdir(self.path)

    def is_symlink(self):
        return False

    def stat(self, **kwargs):
        return stat(self.path)


class _Scan:
    def __init__(self, entries):
        self._it = iter(entries)

    def __iter__(self):
        return self

    def __next__(self):
        return next(self._it)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return None

    def close(self):
        pass


def scandir(path='.'):
    path = fspath(path)
    return _Scan([DirEntry(path, name) for name in os.listdir(path)])


def walk(top, topdown=True, onerror=None, followlinks=False):
    top = fspath(top)
    try:
        names = os.listdir(top)
    except OSError as e:
        if onerror is not None:
            onerror(e)
        return
    dirs = [n for n in names if os.path.isdir(os.path.join(top, n))]
    files = [n for n in names if n not in dirs]
    if topdown:
        yield top, dirs, files
    for name in dirs:
        yield from walk(os.path.join(top, name), topdown, onerror, followlinks)
    if not topdown:
        yield top, dirs, files


# the engine has no operating system descriptors: these stand for files of this program
_fds = {}
_next_fd = [100]


def _new_fd(path, mode='r+'):
    _next_fd[0] += 1
    _fds[_next_fd[0]] = path
    return _next_fd[0]


def _path_of(fd):
    path = _fds.get(fd)
    if path is None:
        raise OSError(9, 'Bad file descriptor')
    return path


def fdopen(fd, mode='r', buffering=-1, encoding=None, errors=None, newline=None, closefd=True, opener=None):
    if fd in (0, 1, 2):
        import sys
        stream = (sys.stdin, sys.stdout, sys.stderr)[fd]
        return stream.buffer if 'b' in mode else stream
    path = _path_of(fd)
    del _fds[fd]
    return open(path, mode, buffering, encoding, errors, newline)


def close(fd):
    if fd in (0, 1, 2):
        return
    _path_of(fd)
    del _fds[fd]


def write(fd, data):
    if fd in (1, 2):
        import sys
        return (sys.stdout, sys.stderr)[fd - 1].buffer.write(data)
    with open(_path_of(fd), 'ab') as f:
        return f.write(data)


_MESSAGES = {
    1: 'Operation not permitted', 2: 'No such file or directory', 3: 'No such process',
    4: 'Interrupted system call', 5: 'Input/output error', 9: 'Bad file descriptor',
    11: 'Resource temporarily unavailable', 12: 'Cannot allocate memory', 13: 'Permission denied',
    16: 'Device or resource busy', 17: 'File exists', 18: 'Invalid cross-device link', 19: 'No such device',
    20: 'Not a directory', 21: 'Is a directory', 22: 'Invalid argument', 24: 'Too many open files',
    28: 'No space left on device', 30: 'Read-only file system', 32: 'Broken pipe',
    36: 'File name too long', 38: 'Function not implemented', 39: 'Directory not empty',
    104: 'Connection reset by peer', 110: 'Connection timed out', 111: 'Connection refused',
}


def strerror(code, /):
    return _MESSAGES.get(code, f'Unknown error {code}')
