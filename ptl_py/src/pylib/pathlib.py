"""Object-oriented filesystem paths."""
import os
import re


class UnsupportedOperation(NotImplementedError):
    pass


def _posix_split(p):
    if p[:1] != '/':
        return '', '', p
    if p[1:2] != '/' or p[2:3] == '/':
        return '', '/', p[1:]
    return '', p[:2], p[2:]


def _win_split(p):
    norm = p.replace('/', '\\')
    if norm[:1] == '\\':
        if norm[1:2] != '\\':
            return '', p[:1], p[1:]
        start = 8 if norm[:8].upper() == '\\\\?\\UNC\\' else 2
        index = norm.find('\\', start)
        if index == -1:
            return p, '', ''
        index2 = norm.find('\\', index + 1)
        if index2 == -1:
            return p, '', ''
        return p[:index2], p[index2], p[index2 + 1:]
    if norm[1:2] == ':':
        if norm[2:3] == '\\':
            return p[:2], p[2], p[3:]
        return p[:2], '', p[2:]
    return '', '', p


def _posix_join(paths):
    path = paths[0]
    for b in paths[1:]:
        if b.startswith('/'):
            path = b
        elif not path or path.endswith('/'):
            path += b
        else:
            path += '/' + b
    return path


def _win_join(paths):
    drive, root, path = _win_split(paths[0])
    for p in paths[1:]:
        p_drive, p_root, p_path = _win_split(p)
        if p_root:
            if p_drive or not drive:
                drive = p_drive
            root, path = p_root, p_path
            continue
        if p_drive and p_drive != drive:
            if p_drive.lower() != drive.lower():
                drive, root, path = p_drive, p_root, p_path
                continue
            drive = p_drive
        if path and path[-1] not in '\\/':
            path += '\\'
        path += p_path
    if path and not root and drive and drive[-1] != ':':
        root = '\\'
    return drive + root + path


def _translate(part, star, one):
    """Regex for one glob pattern segment."""
    out = []
    i, n = 0, len(part)
    while i < n:
        c = part[i]
        i += 1
        if c == '*':
            if not out or out[-1] != star:
                out.append(star)
        elif c == '?':
            out.append(one)
        elif c == '[':
            j = i
            if j < n and part[j] == '!':
                j += 1
            if j < n and part[j] == ']':
                j += 1
            while j < n and part[j] != ']':
                j += 1
            if j >= n:
                out.append('\\[')
                continue
            body = part[i:j].replace('\\', '\\\\')
            i = j + 1
            if body[0] == '!':
                body = '^' + body[1:]
            elif body[0] in '^[':
                body = '\\' + body
            out.append('[' + body + ']')
        else:
            out.append(re.escape(c))
    return ''.join(out)


def _matcher(part, case_sensitive, sep='/'):
    not_sep = '[^\\\\]' if sep == '\\' else '[^/]'
    flags = 0 if case_sensitive else re.IGNORECASE
    return re.compile('(?s:' + _translate(part, not_sep + '*', not_sep) + ')\\Z', flags).match


def _full_regex(pat, sep, case_sensitive):
    esc = re.escape(sep)
    not_sep = '[^' + esc + ']'
    parts = pat.split(sep)
    last = len(parts) - 1
    out = []
    for i, part in enumerate(parts):
        if part == '*':
            out.append(not_sep + '+' + (esc if i < last else ''))
        elif part == '**':
            if i < last:
                if parts[i + 1] != '**':
                    out.append('(?:.+' + esc + ')?')
            else:
                out.append('.*')
        else:
            if part:
                out.append(_translate(part, not_sep + '*', not_sep))
            if i < last:
                out.append(esc)
    return re.compile('(?s:' + ''.join(out) + ')\\Z', 0 if case_sensitive else re.IGNORECASE)


def _child_name(base, name):
    if base == '' or base == '.':
        return name
    if base.endswith('/'):
        return base + name
    return base + '/' + name


class _Parents:
    def __init__(self, path):
        self._path = path
        self._n = len(path._tail)

    def __len__(self):
        return self._n

    def __getitem__(self, idx):
        if isinstance(idx, slice):
            return tuple(self[i] for i in range(*idx.indices(self._n)))
        if idx >= self._n or idx < -self._n:
            raise IndexError(idx)
        if idx < 0:
            idx += self._n
        p = self._path
        return p._make(p._drv, p._root, p._tail[:-idx - 1])

    def __iter__(self):
        for i in range(self._n):
            yield self[i]

    def __repr__(self):
        return f'<{type(self._path).__name__}.parents>'


class PurePath:
    _win = False
    parser = os.path

    def __new__(cls, *args, **kwargs):
        if cls is PurePath:
            cls = PurePosixPath
        return object.__new__(cls)

    def __init__(self, *args):
        raw = []
        for a in args:
            if isinstance(a, str):
                raw.append(a)
            elif isinstance(a, PurePath):
                if a._win and not self._win:
                    raw.extend(s.replace('\\', '/') for s in a._raw)
                else:
                    raw.extend(a._raw)
            else:
                f = getattr(type(a), '__fspath__', None)
                x = f(a) if f is not None else a
                if not isinstance(x, str):
                    raise TypeError('argument should be a str or an os.PathLike object where __fspath__ returns a str, '
                                    f'not {type(x).__name__!r}')
                raw.append(x)
        self._raw = raw
        self._parse()

    def _parse(self):
        raw = self._raw
        sep = '\\' if self._win else '/'
        if not raw:
            path = ''
        elif len(raw) == 1:
            path = raw[0]
        else:
            path = _win_join(raw) if self._win else _posix_join(raw)
        if self._win:
            path = path.replace('/', '\\')
            drv, root, rel = _win_split(path)
            if not root and drv.startswith(sep) and not drv.endswith(sep):
                bits = drv.split(sep)
                if (len(bits) == 4 and bits[2] not in '?.') or len(bits) == 6:
                    root = sep
        else:
            drv, root, rel = _posix_split(path)
        tail = [x for x in rel.split(sep) if x and x != '.']
        self._set(drv, root, tail)

    def _set(self, drv, root, tail):
        self._drv = drv
        self._root = root
        self._tail = tail
        sep = '\\' if self._win else '/'
        if drv or root:
            self._s = drv + root + sep.join(tail)
        elif self._win and tail and _win_split(tail[0])[0]:
            self._s = '.\\' + sep.join(tail)
        else:
            self._s = sep.join(tail) or '.'

    def _make(self, drv, root, tail):
        sep = '\\' if self._win else '/'
        p = self.with_segments(drv + root + sep.join(tail))
        p._set(drv, root, list(tail))
        return p

    def with_segments(self, *pathsegments):
        return type(self)(*pathsegments)

    def __str__(self):
        return self._s

    def __fspath__(self):
        return self._s

    def __bytes__(self):
        return self._s.encode()

    def __repr__(self):
        return f'{type(self).__name__}({self.as_posix()!r})'

    def as_posix(self):
        return self._s.replace('\\', '/') if self._win else self._s

    def __reduce__(self):
        return (type(self), tuple(self._raw))

    def _key(self):
        return self._s.lower() if self._win else self._s

    def __eq__(self, other):
        if not isinstance(other, PurePath) or other._win != self._win:
            return NotImplemented
        return self._key() == other._key()

    def __hash__(self):
        return hash(self._key())

    def _parts_key(self, other):
        if not isinstance(other, PurePath) or other._win != self._win:
            return None
        sep = '\\' if self._win else '/'
        return self._key().split(sep), other._key().split(sep)

    def __lt__(self, other):
        k = self._parts_key(other)
        return NotImplemented if k is None else k[0] < k[1]

    def __le__(self, other):
        k = self._parts_key(other)
        return NotImplemented if k is None else k[0] <= k[1]

    def __gt__(self, other):
        k = self._parts_key(other)
        return NotImplemented if k is None else k[0] > k[1]

    def __ge__(self, other):
        k = self._parts_key(other)
        return NotImplemented if k is None else k[0] >= k[1]

    def __truediv__(self, key):
        try:
            return self.with_segments(self, key)
        except TypeError:
            return NotImplemented

    def __rtruediv__(self, key):
        try:
            return self.with_segments(key, self)
        except TypeError:
            return NotImplemented

    def joinpath(self, *pathsegments):
        return self.with_segments(self, *pathsegments)

    @property
    def drive(self):
        return self._drv

    @property
    def root(self):
        return self._root

    @property
    def anchor(self):
        return self._drv + self._root

    @property
    def parts(self):
        if self._drv or self._root:
            return (self._drv + self._root,) + tuple(self._tail)
        return tuple(self._tail)

    @property
    def parent(self):
        if not self._tail:
            return self
        return self._make(self._drv, self._root, self._tail[:-1])

    @property
    def parents(self):
        return _Parents(self)

    @property
    def name(self):
        return self._tail[-1] if self._tail else ''

    @property
    def suffix(self):
        name = self.name
        i = name.rfind('.')
        if 0 < i < len(name) - 1:
            return name[i:]
        return ''

    @property
    def suffixes(self):
        name = self.name
        if name.endswith('.'):
            return []
        return ['.' + s for s in name.lstrip('.').split('.')[1:]]

    @property
    def stem(self):
        name = self.name
        i = name.rfind('.')
        if 0 < i < len(name) - 1:
            return name[:i]
        return name

    def with_name(self, name):
        if not name or '/' in name or (self._win and '\\' in name) or name == '.':
            raise ValueError(f'Invalid name {name!r}')
        if not self._tail:
            raise ValueError(f'{self!r} has an empty name')
        return self._make(self._drv, self._root, self._tail[:-1] + [name])

    def with_stem(self, stem):
        suffix = self.suffix
        if not suffix:
            return self.with_name(stem)
        if not stem:
            raise ValueError(f'{self!r} has a non-empty suffix')
        return self.with_name(stem + suffix)

    def with_suffix(self, suffix):
        stem = self.stem
        if not stem:
            raise ValueError(f'{self!r} has an empty name')
        if suffix and not (suffix.startswith('.') and len(suffix) > 1):
            raise ValueError(f'Invalid suffix {suffix!r}')
        return self.with_name(stem + suffix)

    def relative_to(self, other, *more, walk_up=False):
        if more or not isinstance(other, PurePath):
            other = self.with_segments(other, *more)
        anchor_paths = [other] + list(other.parents)
        for step, path in enumerate(anchor_paths):
            if path == self or path in list(self.parents):
                break
            if not walk_up:
                raise ValueError(f'{str(self)!r} is not in the subpath of {str(other)!r}')
            if path.name == '..':
                raise ValueError(f"'..' segment in {str(other)!r} cannot be walked")
        else:
            raise ValueError(f'{str(self)!r} and {str(other)!r} have different anchors')
        return self._make('', '', ['..'] * step + self._tail[len(path._tail):])

    def is_relative_to(self, other, *more):
        if more or not isinstance(other, PurePath):
            other = self.with_segments(other, *more)
        return other == self or other in list(self.parents)

    def is_absolute(self):
        if self._win:
            return bool(self._drv and self._root)
        return bool(self._root)

    def is_reserved(self):
        return False

    def match(self, path_pattern, *, case_sensitive=None):
        if not isinstance(path_pattern, PurePath):
            path_pattern = self.with_segments(path_pattern)
        if case_sensitive is None:
            case_sensitive = not self._win
        path_parts = self.parts[::-1]
        pattern_parts = path_pattern.parts[::-1]
        if not pattern_parts:
            raise ValueError('empty pattern')
        if len(path_parts) < len(pattern_parts):
            return False
        if len(path_parts) > len(pattern_parts) and path_pattern.anchor:
            return False
        sep = '\\' if self._win else '/'
        for path_part, pattern_part in zip(path_parts, pattern_parts):
            if _matcher(pattern_part, case_sensitive, sep)(path_part) is None:
                return False
        return True

    def full_match(self, pattern, *, case_sensitive=None):
        if not isinstance(pattern, PurePath):
            pattern = self.with_segments(pattern)
        if case_sensitive is None:
            case_sensitive = not self._win
        sep = '\\' if self._win else '/'
        pat = pattern._s if pattern.parts else ''
        path = self._s if self.parts else ''
        return _full_regex(pat, sep, case_sensitive).match(path) is not None

    def as_uri(self):
        if not self.is_absolute():
            raise ValueError("relative path can't be expressed as a file URI")
        from urllib.parse import quote
        path = self.as_posix()
        if self._win:
            if len(self._drv) == 2 and self._drv[1] == ':':
                return 'file:///' + path[:2] + quote(path[2:])
            return 'file:' + quote(path)
        return 'file://' + quote(path)


class PurePosixPath(PurePath):
    pass


class PureWindowsPath(PurePath):
    _win = True


def _fail(cls, code, text, path, *rest):
    raise cls(code, text, path, *rest)


class Path(PurePath):
    def __new__(cls, *args, **kwargs):
        if cls is Path:
            cls = PosixPath
        if cls._win:
            raise UnsupportedOperation(f'cannot instantiate {cls.__name__!r} on your system')
        return object.__new__(cls)

    @classmethod
    def cwd(cls):
        return cls(os.getcwd())

    @classmethod
    def home(cls):
        return cls(_home())

    @classmethod
    def from_uri(cls, uri):
        if not uri.startswith('file:'):
            raise ValueError(f"URI does not start with 'file:': {uri!r}")
        path = uri[5:]
        if path[:3] == '///':
            path = path[2:]
        elif path[:12] == '//localhost/':
            path = path[11:]
        from urllib.parse import unquote
        p = cls(unquote(path))
        if not p.is_absolute():
            raise ValueError(f'URI is not absolute: {uri!r}')
        return p

    def stat(self, *, follow_symlinks=True):
        return os.stat(self._s)

    def lstat(self):
        return os.stat(self._s)

    def exists(self, *, follow_symlinks=True):
        return os.path.exists(self._s)

    def is_file(self, *, follow_symlinks=True):
        return os.path.isfile(self._s)

    def is_dir(self, *, follow_symlinks=True):
        return os.path.isdir(self._s)

    def is_symlink(self):
        return False

    def is_junction(self):
        return False

    def is_mount(self):
        return self._s == '/'

    def is_socket(self):
        return False

    def is_fifo(self):
        return False

    def is_block_device(self):
        return False

    def is_char_device(self):
        return False

    def samefile(self, other_path):
        other = os.fspath(other_path)
        for p in (self._s, other):
            if not os.path.exists(p):
                _fail(FileNotFoundError, 2, 'No such file or directory', p)
        return os.path.abspath(self._s) == os.path.abspath(other)

    def chmod(self, mode, *, follow_symlinks=True):
        os.stat(self._s)

    lchmod = chmod

    def _need_parent(self, path):
        parent = os.path.dirname(path)
        if parent and not os.path.isdir(parent):
            while parent:
                if os.path.isfile(parent):
                    _fail(NotADirectoryError, 20, 'Not a directory', path)
                if os.path.isdir(parent):
                    break
                parent = os.path.dirname(parent) if parent != '/' else ''
            _fail(FileNotFoundError, 2, 'No such file or directory', path)

    def open(self, mode='r', buffering=-1, encoding=None, errors=None, newline=None):
        s = self._s
        if os.path.isdir(s):
            _fail(IsADirectoryError, 21, 'Is a directory', s)
        if 'w' in mode or 'a' in mode or 'x' in mode:
            self._need_parent(s)
        return open(s, mode, buffering, encoding, errors, newline)

    def read_bytes(self):
        with self.open('rb') as f:
            return f.read()

    def read_text(self, encoding=None, errors=None, newline=None):
        if _other_codec(encoding):
            text = self.read_bytes().decode(encoding, errors or 'strict')
            if newline is None:
                text = text.replace('\r\n', '\n').replace('\r', '\n')
            return text
        with self.open('r', -1, encoding, errors, newline) as f:
            return f.read()

    def write_bytes(self, data):
        view = bytes(memoryview(data))
        with self.open('wb') as f:
            return f.write(view)

    def write_text(self, data, encoding=None, errors=None, newline=None):
        if not isinstance(data, str):
            raise TypeError(f'data must be str, not {type(data).__name__}')
        if newline is not None and newline not in ('', '\n'):
            text = data.replace('\n', newline)
        else:
            text = data
        if _other_codec(encoding):
            self.write_bytes(text.encode(encoding, errors or 'strict'))
        else:
            with self.open('w', -1, encoding, errors) as f:
                f.write(text)
        return len(data)

    def iterdir(self):
        s = self._s
        if os.path.isfile(s):
            _fail(NotADirectoryError, 20, 'Not a directory', s)
        return iter([self.with_segments(self, name) for name in os.listdir(s)])

    def glob(self, pattern, *, case_sensitive=None, recurse_symlinks=False):
        if not isinstance(pattern, PurePath):
            pattern = self.with_segments(pattern)
        if pattern.anchor:
            raise NotImplementedError('Non-relative patterns are unsupported')
        parts = list(pattern._tail)
        if not parts:
            raise ValueError(f'Unacceptable pattern: {pattern!r}')
        if pattern._raw[-1].endswith('/'):
            parts.append('')
        return self._glob(parts, case_sensitive is not False)

    def _glob(self, parts, case_sensitive):
        root = self._s
        if root == '.':
            root = ''
        for s in _select(root, parts, 0, case_sensitive):
            yield self.with_segments(s or '.')

    def rglob(self, pattern, *, case_sensitive=None, recurse_symlinks=False):
        if not isinstance(pattern, PurePath):
            pattern = self.with_segments(pattern)
        if pattern.anchor:
            raise NotImplementedError('Non-relative patterns are unsupported')
        parts = ['**'] + pattern._tail
        if pattern._raw and pattern._raw[-1].endswith('/'):
            parts.append('')
        return self._glob(parts, case_sensitive is not False)

    def walk(self, top_down=True, on_error=None, follow_symlinks=False):
        s = self._s
        try:
            if os.path.isfile(s):
                _fail(NotADirectoryError, 20, 'Not a directory', s)
            names = os.listdir(s)
        except OSError as e:
            if on_error is not None:
                on_error(e)
            return
        dirs, files = [], []
        for name in names:
            (dirs if os.path.isdir(_child_name(s, name)) else files).append(name)
        if top_down:
            yield self, dirs, files
        for name in dirs:
            yield from self.with_segments(self, name).walk(top_down, on_error, follow_symlinks)
        if not top_down:
            yield self, dirs, files

    def absolute(self):
        if self.is_absolute():
            return self
        return self.with_segments(os.getcwd(), *self._tail)

    def resolve(self, strict=False):
        s = self._s
        if not s.startswith('/'):
            s = os.path.join(os.getcwd(), s)
        if strict and not os.path.exists(self._s):
            _fail(FileNotFoundError, 2, 'No such file or directory', os.path.normpath(s))
        return self.with_segments(os.path.normpath(s))

    def expanduser(self):
        if not self._drv and not self._root and self._tail and self._tail[0][:1] == '~':
            if self._tail[0] != '~':
                raise RuntimeError('Could not determine home directory.')
            return self.with_segments(_home(), *self._tail[1:])
        return self

    def mkdir(self, mode=0o777, parents=False, exist_ok=False):
        s = self._s
        if os.path.exists(s):
            if exist_ok and os.path.isdir(s):
                return
            _fail(FileExistsError, 17, 'File exists', s)
        parent = self.parent
        ps = parent._s
        if ps != '.' and ps != s and not os.path.isdir(ps):
            p = parent
            while not p.exists() and p.parent != p:
                p = p.parent
            if p.is_file():
                _fail(NotADirectoryError, 20, 'Not a directory', s)
            if not parents:
                _fail(FileNotFoundError, 2, 'No such file or directory', s)
            parent.mkdir(parents=True, exist_ok=True)
        os.mkdir(s)

    def touch(self, mode=0o666, exist_ok=True):
        s = self._s
        if os.path.exists(s):
            if not exist_ok:
                _fail(FileExistsError, 17, 'File exists', s)
            return
        self.open('x').close()

    def unlink(self, missing_ok=False):
        s = self._s
        if os.path.isdir(s):
            _fail(IsADirectoryError, 21, 'Is a directory', s)
        try:
            os.remove(s)
        except FileNotFoundError:
            if not missing_ok:
                raise

    def rmdir(self):
        s = self._s
        if os.path.isfile(s):
            _fail(NotADirectoryError, 20, 'Not a directory', s)
        if os.path.isdir(s) and os.listdir(s):
            _fail(OSError, 39, 'Directory not empty', s)
        os.rmdir(s)

    def rename(self, target):
        _move(self._s, os.fspath(target))
        return self.with_segments(target)

    replace = rename

    def readlink(self):
        os.stat(self._s)
        _fail(OSError, 22, 'Invalid argument', self._s)

    def symlink_to(self, target, target_is_directory=False):
        raise PermissionError('symbolic links are not available in the sandbox')

    def hardlink_to(self, target):
        raise PermissionError('hard links are not available in the sandbox')

    def owner(self, *, follow_symlinks=True):
        os.stat(self._s)
        return 'user'

    def group(self, *, follow_symlinks=True):
        os.stat(self._s)
        return 'user'


def _other_codec(encoding):
    return encoding is not None and encoding.lower().replace('_', '-') not in ('utf-8', 'utf8', 'locale')


def _home():
    return os._env('HOME') or '/home/user'


def _move(src, dst):
    if not os.path.exists(src):
        raise FileNotFoundError(f"[Errno 2] No such file or directory: {src!r} -> {dst!r}")
    if os.path.abspath(src) == os.path.abspath(dst):
        return
    parent = os.path.dirname(dst)
    if parent and not os.path.isdir(parent):
        raise FileNotFoundError(f"[Errno 2] No such file or directory: {src!r} -> {dst!r}")
    if os.path.isdir(src):
        if os.path.isfile(dst):
            raise NotADirectoryError(f"[Errno 20] Not a directory: {src!r} -> {dst!r}")
        if os.path.isdir(dst) and os.listdir(dst):
            raise OSError(f"[Errno 39] Directory not empty: {src!r} -> {dst!r}")
        try:
            os.rename(src, dst)
        except FileNotFoundError:
            if not os.path.isdir(dst):
                os.mkdir(dst)
            for name in os.listdir(src):
                _move(os.path.join(src, name), os.path.join(dst, name))
            if os.path.isdir(src):
                os.rmdir(src)
    else:
        if os.path.isdir(dst):
            raise IsADirectoryError(f"[Errno 21] Is a directory: {src!r} -> {dst!r}")
        os.rename(src, dst)


def _descend(base):
    """All entries below `base`: (path, is_dir) in listing order, parents first."""
    stack = [base]
    while stack:
        top = stack.pop()
        try:
            names = os.listdir(top or '.')
        except OSError:
            continue
        sub = []
        for name in names:
            path = _child_name(top, name)
            d = os.path.isdir(path)
            yield path, d
            if d:
                sub.append(path)
        stack.extend(reversed(sub))


def _select(base, parts, i, case_sensitive):
    if i == len(parts):
        yield base
        return
    part = parts[i]
    last = i == len(parts) - 1
    if part == '**':
        while i + 1 < len(parts) and parts[i + 1] == '**':
            i += 1
        if base and not os.path.isdir(base):
            return
        if i == len(parts) - 1:
            yield base
            for path, d in _descend(base):
                yield path
            return
        yield from _select(base, parts, i + 1, case_sensitive)
        for path, d in _descend(base):
            if d:
                yield from _select(path, parts, i + 1, case_sensitive)
    elif part == '':
        if not base or os.path.isdir(base):
            yield base
    elif part == '..' or not ('*' in part or '?' in part or '[' in part):
        path = _child_name(base, part)
        if last:
            if os.path.exists(path):
                yield path
        elif os.path.isdir(path):
            yield from _select(path, parts, i + 1, case_sensitive)
    else:
        try:
            if base and os.path.isfile(base):
                return
            names = os.listdir(base or '.')
        except OSError:
            return
        match = _matcher(part, case_sensitive)
        for name in names:
            if match(name) is None:
                continue
            path = _child_name(base, name)
            if last:
                yield path
            elif os.path.isdir(path):
                yield from _select(path, parts, i + 1, case_sensitive)


class PosixPath(Path, PurePosixPath):
    pass


class WindowsPath(Path, PureWindowsPath):
    pass
