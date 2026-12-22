"""Filename globbing."""
import fnmatch
import os


def glob(pathname, *, root_dir=None, dir_fd=None, recursive=False, include_hidden=False):
    return list(iglob(pathname, root_dir=root_dir, recursive=recursive, include_hidden=include_hidden))


def iglob(pathname, *, root_dir=None, dir_fd=None, recursive=False, include_hidden=False):
    pathname = os.fspath(pathname)
    root = '' if root_dir is None else os.fspath(root_dir)
    it = _iglob(pathname, root, recursive, False, include_hidden)
    if not pathname or recursive and pathname[:2] == '**':
        it = (name for i, name in enumerate(it) if i or name)
    return it


def has_magic(s):
    return '*' in s or '?' in s or '[' in s


def escape(pathname):
    pathname = os.fspath(pathname)
    return ''.join(['[' + c + ']' if c in '*?[' else c for c in pathname])


def _hidden(name):
    return name[0] == '.'


def _join(dirname, basename):
    if not dirname or not basename:
        return dirname or basename
    return os.path.join(dirname, basename)


def _iglob(pathname, root, recursive, dironly, include_hidden):
    dirname, basename = os.path.split(pathname)
    if not has_magic(pathname):
        if basename:
            if os.path.exists(_join(root, pathname)):
                yield pathname
        elif os.path.isdir(_join(root, dirname)):
            yield pathname
        return
    if not dirname:
        if recursive and basename == '**':
            yield from _glob_tree(root, basename, dironly, include_hidden)
        else:
            yield from _glob_names(root, basename, dironly, include_hidden)
        return
    if dirname != pathname and has_magic(dirname):
        dirs = _iglob(dirname, root, recursive, True, include_hidden)
    else:
        dirs = [dirname]
    if not has_magic(basename):
        inside = _glob_literal
    elif recursive and basename == '**':
        inside = _glob_tree
    else:
        inside = _glob_names
    for folder in dirs:
        for name in inside(_join(root, folder), basename, dironly, include_hidden):
            yield os.path.join(folder, name)


def _listdir(dirname, dironly):
    path = dirname or '.'
    if not os.path.isdir(path):
        return []
    try:
        names = os.listdir(path)
    except OSError:
        return []
    if dironly:
        names = [n for n in names if os.path.isdir(_join(dirname, n))]
    return names


def _glob_names(dirname, pattern, dironly, include_hidden):
    names = _listdir(dirname, dironly)
    if not (include_hidden or _hidden(pattern)):
        names = [n for n in names if not _hidden(n)]
    return fnmatch.filter(names, pattern)


def _glob_literal(dirname, basename, dironly, include_hidden):
    if basename:
        if os.path.exists(_join(dirname, basename)):
            return [basename]
    elif os.path.isdir(dirname):
        return [basename]
    return []


def _glob_tree(dirname, pattern, dironly, include_hidden):
    if not dirname or os.path.isdir(dirname):
        yield ''
    yield from _walk(dirname, dironly, include_hidden)


def _walk(dirname, dironly, include_hidden):
    for name in _listdir(dirname, dironly):
        if include_hidden or not _hidden(name):
            yield name
            path = _join(dirname, name) if dirname else name
            for below in _walk(path, dironly, include_hidden):
                yield _join(name, below)
