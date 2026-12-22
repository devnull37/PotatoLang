"""Path arithmetic (POSIX rules)."""
import os as _os


def _text(path):
    return _os._path(path)


def join(a, *p):
    path = _text(a)
    for b in p:
        b = _text(b)
        if b.startswith('/') or not path:
            path = b
        elif path.endswith('/'):
            path += b
        else:
            path += '/' + b
    return path


def split(p):
    p = _text(p)
    i = p.rfind('/') + 1
    head, tail = p[:i], p[i:]
    if head and head != '/' * len(head):
        head = head.rstrip('/')
    return head, tail


def basename(p):
    p = _text(p)
    return p[p.rfind('/') + 1:]


def dirname(p):
    return split(p)[0]


def splitext(p):
    p = _text(p)
    slash = p.rfind('/')
    dot = p.rfind('.')
    if dot > slash:
        i = slash + 1
        while i < dot:
            if p[i] != '.':
                return p[:dot], p[dot:]
            i += 1
    return p, ''


def splitdrive(p):
    return '', _text(p)


def isabs(s):
    return _text(s).startswith('/')


def normpath(path):
    path = _text(path)
    if not path:
        return '.'
    slashes = 1 if path.startswith('/') else 0
    if slashes and path.startswith('//') and not path.startswith('///'):
        slashes = 2
    parts = []
    for part in path.split('/'):
        if not part or part == '.':
            continue
        if part != '..' or (not slashes and not parts) or (parts and parts[-1] == '..'):
            parts.append(part)
        elif parts:
            parts.pop()
    return '/' * slashes + '/'.join(parts) or '.'


def abspath(path):
    path = _text(path)
    if not path.startswith('/'):
        path = join(_os.getcwd(), path)
    return normpath(path)


def realpath(path, *, strict=False):
    return abspath(path)


def relpath(path, start='.'):
    if not path:
        raise ValueError('no path specified')
    a = [x for x in abspath(start).split('/') if x]
    b = [x for x in abspath(path).split('/') if x]
    i = 0
    while i < min(len(a), len(b)) and a[i] == b[i]:
        i += 1
    rel = ['..'] * (len(a) - i) + b[i:]
    return '/'.join(rel) if rel else '.'


def commonprefix(m):
    if not m:
        return ''
    a, b = min(m), max(m)
    for i, c in enumerate(a):
        if c != b[i]:
            return a[:i]
    return a


def commonpath(paths):
    paths = [_text(p) for p in paths]
    if not paths:
        raise ValueError('commonpath() arg is an empty sequence')
    if len({p.startswith('/') for p in paths}) != 1:
        raise ValueError("Can't mix absolute and relative paths")
    parts = [[c for c in p.split('/') if c and c != '.'] for p in paths]
    return ('/' if paths[0].startswith('/') else '') + '/'.join(commonprefix(parts))


def exists(path):
    file, folder, _ = _os._stat('os.path.exists', path)
    return file or folder


lexists = exists


def isfile(path):
    return _os._stat('os.path.isfile', path)[0]


def isdir(path):
    return _os._stat('os.path.isdir', path)[1]


def islink(path):
    return False


def getsize(path):
    file, folder, size = _os._stat('os.path.getsize', path)
    if not file and not folder:
        raise FileNotFoundError(2, 'No such file or directory', _text(path))
    return size


def getmtime(path):
    getsize(path)
    return 0.0


getctime = getatime = getmtime


def samefile(a, b):
    return abspath(a) == abspath(b)


def samestat(s1, s2):
    return s1.st_ino == s2.st_ino and s1.st_dev == s2.st_dev


def sameopenfile(a, b):
    return a == b


def normcase(path):
    return _text(path)


def splitroot(p):
    p = _text(p)
    if not p.startswith('/'):
        return '', '', p
    if p.startswith('//') and not p.startswith('///'):
        return '', p[:2], p[2:]
    return '', '/', p[1:]


def ismount(path):
    return abspath(path) == '/'


def isjunction(path):
    _text(path)
    return False


defpath, devnull, extsep, altsep = '/bin:/usr/bin', '/dev/null', '.', None
supports_unicode_filenames = False


def expanduser(path):
    return _text(path)


def expandvars(path):
    path = _text(path)
    if '$' not in path:
        return path
    import re
    return re.sub(r'\$(\w+|\{[^}]*\})', lambda m: _os.environ.get(m.group(1).strip('{}'), m.group(0)), path)
