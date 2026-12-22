"""High level file operations (on the files the sandbox allows)."""
import fnmatch
import os
import sys
from collections import namedtuple


class Error(OSError):
    pass


class SameFileError(Error):
    pass


class SpecialFileError(OSError):
    pass


class ExecError(OSError):
    pass


class ReadError(OSError):
    pass


class RegistryError(Exception):
    pass


class terminal_size(namedtuple('terminal_size', 'columns lines')):
    def __repr__(self):
        return f'os.terminal_size(columns={self.columns}, lines={self.lines})'


def _same(a, b):
    return os.path.abspath(a) == os.path.abspath(b)


def _need_parent(path):
    parent = os.path.dirname(path)
    if parent and not os.path.isdir(parent):
        raise FileNotFoundError(2, 'No such file or directory', path)


def copyfileobj(fsrc, fdst, length=0):
    read, write = fsrc.read, fdst.write
    while True:
        buf = read(length if length > 0 else 1 << 16)
        if not buf:
            break
        write(buf)


def copyfile(src, dst, *, follow_symlinks=True):
    source, target = os.fspath(src), os.fspath(dst)
    if os.path.exists(target) and os.path.exists(source) and _same(source, target):
        raise SameFileError(f'{src!r} and {dst!r} are the same file')
    if os.path.isdir(source):
        raise IsADirectoryError(21, 'Is a directory', source)
    with open(source, 'rb') as f:
        data = f.read()
    if os.path.isdir(target):
        raise IsADirectoryError(21, 'Is a directory', target)
    _need_parent(target)
    with open(target, 'wb') as f:
        f.write(data)
    return dst


def copymode(src, dst, *, follow_symlinks=True):
    os.stat(src)
    os.stat(dst)


copystat = copymode


def copy(src, dst, *, follow_symlinks=True):
    if os.path.isdir(dst):
        dst = os.path.join(dst, os.path.basename(src))
    copyfile(src, dst)
    return dst


def copy2(src, dst, *, follow_symlinks=True):
    return copy(src, dst)


def ignore_patterns(*patterns):
    def _ignore_patterns(path, names):
        ignored = []
        for pattern in patterns:
            ignored.extend(fnmatch.filter(names, pattern))
        return set(ignored)
    return _ignore_patterns


def copytree(src, dst, symlinks=False, ignore=None, copy_function=copy2, ignore_dangling_symlinks=False,
             dirs_exist_ok=False):
    if os.path.isfile(src):
        raise NotADirectoryError(20, 'Not a directory', os.fspath(src))
    names = os.listdir(src)
    ignored = ignore(os.fspath(src), names) if ignore is not None else ()
    os.makedirs(dst, exist_ok=dirs_exist_ok)
    errors = []
    for name in names:
        if name in ignored:
            continue
        source, target = os.path.join(src, name), os.path.join(dst, name)
        try:
            if os.path.isdir(source):
                copytree(source, target, symlinks, ignore, copy_function, ignore_dangling_symlinks, dirs_exist_ok)
            else:
                copy_function(source, target)
        except Error as e:
            errors.extend(e.args[0])
        except OSError as e:
            errors.append((source, target, str(e)))
    if errors:
        raise Error(errors)
    return dst


def rmtree(path, ignore_errors=False, onerror=None, *, onexc=None, dir_fd=None):
    def failed(function, name, error):
        if ignore_errors:
            return
        if onexc is not None:
            onexc(function, name, error)
        elif onerror is not None:
            onerror(function, name, (type(error), error, error.__traceback__))
        else:
            raise error

    def remove(top):
        for name in os.listdir(top):
            full = os.path.join(top, name)
            if os.path.isdir(full):
                remove(full)
            else:
                try:
                    os.remove(full)
                except OSError as e:
                    failed(os.unlink, full, e)
        try:
            if os.path.isdir(top):
                os.rmdir(top)
        except OSError as e:
            failed(os.rmdir, top, e)

    top = os.fspath(path)
    if not os.path.isdir(top):
        if os.path.exists(top):
            failed(os.listdir, top, NotADirectoryError(20, 'Not a directory', top))
        else:
            failed(os.lstat if hasattr(os, 'lstat') else os.stat, top,
                   FileNotFoundError(2, 'No such file or directory', top))
        return
    remove(top)


def move(src, dst, copy_function=copy2):
    source = os.fspath(src)
    real_dst = dst
    if os.path.isdir(dst):
        if _same(source, dst):
            return real_dst
        real_dst = os.path.join(dst, os.path.basename(source.rstrip('/')))
        if os.path.exists(real_dst):
            raise Error(f"Destination path '{real_dst}' already exists")
    if not os.path.exists(source):
        raise FileNotFoundError(2, 'No such file or directory', source)
    target = os.fspath(real_dst)
    if _same(source, target):
        return real_dst
    if os.path.isdir(source):
        if os.path.abspath(target).startswith(os.path.abspath(source) + '/'):
            raise Error(f"Cannot move a directory '{src}' into itself '{dst}'.")
        try:
            os.rename(source, target)
        except OSError:
            copytree(source, target, copy_function=copy_function)
            rmtree(source)
        return real_dst
    _need_parent(target)
    os.rename(source, target)
    return real_dst


def which(cmd, mode=1, path=None):
    return None


def get_terminal_size(fallback=(80, 24)):
    columns, lines = 0, 0
    try:
        columns = int(os._env('COLUMNS') or 0)
        lines = int(os._env('LINES') or 0)
    except ValueError:
        pass
    return terminal_size(columns or fallback[0], lines or fallback[1])


def disk_usage(path):
    raise PermissionError('disk_usage is not available in the sandbox')


def chown(path, user=None, group=None, *, dir_fd=None, follow_symlinks=True):
    raise PermissionError('chown is not available in the sandbox')


def make_archive(base_name, format, root_dir=None, base_dir=None, verbose=0, dry_run=0, owner=None, group=None,
                 logger=None):
    if format != 'zip':
        raise ValueError(f"unknown archive format '{format}'")
    import zipfile
    name = os.fspath(base_name) + '.zip'
    root = os.curdir if root_dir is None else os.fspath(root_dir)
    base = os.curdir if base_dir is None else os.fspath(base_dir)
    with zipfile.ZipFile(name, 'w', zipfile.ZIP_DEFLATED) as z:
        def add(relative):
            full = os.path.normpath(os.path.join(root, relative))
            if relative != os.curdir:
                z.write(full, relative)
            if os.path.isdir(full):
                for child in os.listdir(full):
                    path = os.path.normpath(os.path.join(relative, child))
                    if os.path.abspath(os.path.join(root, path)) != os.path.abspath(name):
                        add(path)
        add(os.path.normpath(base))
    return name


def unpack_archive(filename, extract_dir=None, format=None, *, filter=None):
    name = os.fspath(filename)
    if format not in (None, 'zip') or (format is None and not name.endswith('.zip')):
        raise ReadError(f"Unknown archive format '{name}'")
    import zipfile
    with zipfile.ZipFile(name) as z:
        z.extractall(os.getcwd() if extract_dir is None else extract_dir)
