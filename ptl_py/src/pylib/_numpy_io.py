"""Save and load arrays: the .npy/.npz formats and text tables."""
import io
import os
import re
import warnings

import numpy as np

_MAGIC = b'\x93NUMPY'
_HEADER = re.compile(r"\{'descr': *'([^']*)', *'fortran_order': *(True|False), *'shape': *\(([^)]*)\),? *\} *\n?$")


def _path(file, suffix):
    path = os.fspath(file)
    return path if path.endswith(suffix) else path + suffix


def _npy(arr):
    if arr.dtype == object:
        raise ValueError('Object arrays cannot be saved in the sandbox')
    header = "{'descr': %r, 'fortran_order': False, 'shape': %r, }" % (arr.dtype.str, arr.shape)
    if arr.ndim:
        header += ' ' * (21 - len(repr(arr.shape[0])))
    header += ' ' * ((-(len(header) + 11)) % 64) + '\n'
    return _MAGIC + b'\x01\x00' + len(header).to_bytes(2, 'little') + header.encode('latin-1') + arr.tobytes()


def save(file, arr, allow_pickle=True, fix_imports=None):
    data = _npy(np.asanyarray(arr))
    if hasattr(file, 'write'):
        file.write(data)
    else:
        with open(_path(file, '.npy'), 'wb') as f:
            f.write(data)


def _read_npy(f, magic):
    if magic != _MAGIC:
        raise ValueError('the magic string is not correct; expected %r, got %r' % (_MAGIC, magic))
    major = f.read(2)[0]
    size = int.from_bytes(f.read(2 if major == 1 else 4), 'little')
    found = _HEADER.match(f.read(size).decode('utf-8' if major == 3 else 'latin-1'))
    if not found:
        raise ValueError('Cannot parse header: only plain dtypes are supported')
    descr, fortran = found.group(1), found.group(2) == 'True'
    shape = tuple(int(n) for n in found.group(3).split(',') if n.strip())
    if descr.endswith('O'):
        raise ValueError('Object arrays cannot be loaded when allow_pickle=False')
    dtype = np.dtype(descr)
    if descr[1] != 'U' and int(descr[2:] or 1) != dtype.itemsize:
        raise ValueError('unsupported dtype %r' % descr)
    count = 1
    for n in shape:
        count *= n
    need = count * dtype.itemsize
    data = f.read(need)
    if len(data) != need:
        raise ValueError('EOF: reading array data, expected %d bytes got %d' % (need, len(data)))
    if descr[0] == '>' and dtype.itemsize > 1:
        step = 4 if descr[1] == 'U' else dtype.itemsize
        data = b''.join([data[i:i + step][::-1] for i in range(0, need, step)])
    flat = np.frombuffer(data, dtype=dtype).copy() if need else np.zeros(count, dtype)
    return flat.reshape(shape[::-1]).T if fortran else flat.reshape(shape)


def load(file, mmap_mode=None, allow_pickle=False, fix_imports=True, encoding='ASCII', *, max_header_size=10000):
    own = not hasattr(file, 'read')
    f = open(os.fspath(file), 'rb') if own else file
    try:
        magic = f.read(6)
        if magic.startswith((b'PK\x03\x04', b'PK\x05\x06')):
            f.seek(-len(magic), 1)
            return NpzFile(io.BytesIO(f.read()))
        if not magic:
            raise EOFError('No data left in file')
        if magic != _MAGIC and not allow_pickle:
            raise ValueError('Cannot load file containing pickled data when allow_pickle=False')
        return _read_npy(f, magic)
    finally:
        if own:
            f.close()


class NpzFile:
    def __init__(self, source):
        import zipfile
        self.zip = zipfile.ZipFile(source)
        self._names = {(n[:-4] if n.endswith('.npy') else n): n for n in self.zip.namelist()}
        self.files = list(self._names)

    def __getitem__(self, key):
        if key not in self._names:
            raise KeyError(f'{key} is not a file in the archive')
        f = io.BytesIO(self.zip.read(self._names[key]))
        return _read_npy(f, f.read(6))

    def __contains__(self, key):
        return key in self._names

    def __iter__(self):
        return iter(self.files)

    def __len__(self):
        return len(self.files)

    def keys(self):
        return self.files

    def values(self):
        return [self[k] for k in self.files]

    def items(self):
        return [(k, self[k]) for k in self.files]

    def get(self, key, default=None):
        return self[key] if key in self else default

    def close(self):
        self.zip.close()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def _savez(file, args, kwds, compression):
    import zipfile
    arrays = dict(kwds)
    for i, value in enumerate(args):
        if f'arr_{i}' in arrays:
            raise ValueError('Cannot use un-named variables and keyword arr_%d' % i)
        arrays[f'arr_{i}'] = value
    target = file if hasattr(file, 'write') else _path(file, '.npz')
    with zipfile.ZipFile(target, 'w', compression) as z:
        for name, value in arrays.items():
            z.writestr(name + '.npy', _npy(np.asanyarray(value)))


def savez(file, *args, **kwds):
    import zipfile
    _savez(file, args, kwds, zipfile.ZIP_STORED)


def savez_compressed(file, *args, **kwds):
    import zipfile
    _savez(file, args, kwds, zipfile.ZIP_DEFLATED)


def savetxt(fname, X, fmt='%.18e', delimiter=' ', newline='\n', header='', footer='', comments='# ', encoding=None):
    X = np.asarray(X)
    if X.ndim == 0 or X.ndim > 2:
        raise ValueError(f'Expected 1D or 2D array, got {X.ndim}D array instead')
    if X.ndim == 1:
        X = X.reshape(-1, 1)
    columns = X.shape[1]
    complex_ = X.dtype.kind == 'c'
    if isinstance(fmt, (list, tuple)):
        if len(fmt) != columns:
            raise AttributeError(f'fmt has wrong shape.  {fmt}')
        line = delimiter.join(fmt)
    elif isinstance(fmt, str):
        count = fmt.count('%')
        wrong = ValueError(f'fmt has wrong number of % formats:  {fmt}')
        if count == 1:
            one = f' ({fmt}+{fmt}j)' if complex_ else fmt
            line = delimiter.join([one] * columns)
        elif complex_ and count != 2 * columns or not complex_ and count != columns:
            raise wrong
        else:
            line = fmt
    else:
        raise ValueError(f'invalid fmt: {fmt!r}')
    out = []
    if header:
        out.append(comments + header.replace('\n', '\n' + comments) + newline)
    for row in X.tolist():
        if complex_:
            row = [part for v in row for part in (v.real, v.imag)]
        try:
            text = line % tuple(row)
        except TypeError as e:
            raise TypeError(f"Mismatch between array dtype ('{X.dtype}') and format specifier ('{line}')") from e
        out.append((text.replace('+-', '-') if complex_ else text) + newline)
    if footer:
        out.append(comments + footer.replace('\n', '\n' + comments) + newline)
    text = ''.join(out)
    if hasattr(fname, 'write'):
        try:
            fname.write(text)
        except TypeError:
            fname.write(text.encode(encoding or 'latin-1'))
    else:
        path = os.fspath(fname)
        if path.endswith('.gz'):
            import gzip
            with gzip.open(path, 'wt', encoding=encoding or 'latin-1') as f:
                f.write(text)
        else:
            with open(path, 'w', encoding=encoding or 'latin-1') as f:
                f.write(text)


def _lines(source, encoding):
    """The text lines of a path, a file object or a list of strings."""
    if isinstance(source, (str, os.PathLike)):
        path = os.fspath(source)
        if path.endswith('.gz'):
            import gzip
            with gzip.open(path, 'rt', encoding=encoding) as f:
                return f.read().split('\n')
        with open(path, encoding=encoding or 'latin-1') as f:
            return f.read().split('\n')
    out = []
    for line in source:
        if isinstance(line, bytes):
            line = line.decode(encoding or 'latin-1')
        out.append(line)
    return out


def _fields(line, comments, delimiter):
    for mark in comments:
        i = line.find(mark)
        if i >= 0:
            line = line[:i]
    line = line.strip('\r\n')
    if not line.strip():
        return None
    return line.split() if delimiter is None else line.split(delimiter)


def _marks(comments):
    if comments is None:
        return []
    return [comments] if isinstance(comments, str) else list(comments)


def _columns(usecols, width):
    if usecols is None:
        return None
    usecols = [usecols] if isinstance(usecols, int) else list(usecols)
    for c in usecols:
        if not -width <= c < width:
            raise ValueError(f'invalid column index {c} at row 0 with {width} columns')
    return usecols


def _shape_result(table, ncols, ndmin, unpack):
    out = table
    if ndmin == 0:
        if out.ndim == 2 and (out.shape[0] == 1 or out.shape[1] == 1):
            out = out.reshape(-1)
        if out.size == 1:
            out = out.reshape(())
    elif ndmin == 1:
        if out.ndim == 2 and (out.shape[0] == 1 or out.shape[1] == 1):
            out = out.reshape(-1)
    return out.T if unpack else out


def loadtxt(fname, dtype=float, comments='#', delimiter=None, converters=None, skiprows=0, usecols=None, unpack=False, ndmin=0,
            encoding=None, max_rows=None, quotechar=None, like=None):
    if ndmin not in (0, 1, 2):
        raise ValueError(f'Illegal value of ndmin keyword: {ndmin}')
    dtype = np.dtype(dtype)
    kind = dtype.kind
    marks = _marks(comments)
    rows, chosen, width = [], None, None
    for number, line in enumerate(_lines(fname, encoding)[skiprows:], 1):
        if max_rows is not None and len(rows) >= max_rows:
            break
        fields = _fields(line, marks, delimiter)
        if fields is None:
            continue
        if quotechar:
            fields = [f.strip().strip(quotechar) for f in fields]
        if width is None:
            width = len(fields)
            chosen = _columns(usecols, width)
        elif chosen is None and len(fields) != width:
            raise ValueError(f'the number of columns changed from {width} to {len(fields)} at row {number}; '
                             'use `usecols` to select a subset and avoid this error')
        if chosen is not None:
            fields = [fields[c] for c in chosen]
        row = []
        for j, text in enumerate(fields):
            column = j if chosen is None else chosen[j]
            convert = converters.get(column) if isinstance(converters, dict) else converters
            try:
                if convert is not None:
                    value = convert(text)
                elif kind == 'f':
                    value = float(text)
                elif kind in 'iu':
                    value = int(text)
                elif kind == 'b':
                    value = bool(int(text))
                elif kind == 'c':
                    value = complex(text.strip())
                else:
                    value = text
            except (ValueError, OverflowError):
                raise ValueError(f'could not convert string {text!r} to {dtype} at row {len(rows)}, column {column + 1}.')
            row.append(value)
        rows.append(row)
    if not rows:
        warnings.warn(f'loadtxt: input contained no data: "{fname}"', UserWarning, stacklevel=2)
        empty = np.zeros((0,) if ndmin < 2 else (0, 1), dtype)
        return empty
    if kind == 'U' and dtype.itemsize == 0:
        dtype = str
    ncols = len(rows[0])
    return _shape_result(np.array(rows, dtype), ncols, ndmin, unpack)


def _infer(values):
    for convert in (int, float):
        try:
            return [convert(v) for v in values]
        except ValueError:
            pass
    return values


def genfromtxt(fname, dtype=float, comments='#', delimiter=None, skip_header=0, skip_footer=0, converters=None,
               missing_values=None, filling_values=None, usecols=None, names=None, unpack=None, usemask=False, loose=True,
               invalid_raise=True, max_rows=None, encoding=None, ndmin=0, **kwargs):
    if names:
        raise ValueError('genfromtxt: named columns (structured arrays) are not supported in the sandbox')
    lines = _lines(fname, encoding)[skip_header:]
    if lines and not lines[-1]:
        lines.pop()
    if skip_footer:
        lines = lines[:-skip_footer]
    marks = _marks(comments)
    if isinstance(delimiter, (int, list, tuple)):
        widths = delimiter
        delimiter = None

        def split(line):
            if isinstance(widths, int):
                return [line[i:i + widths] for i in range(0, len(line), widths)]
            out, at = [], 0
            for w in widths:
                out.append(line[at:at + w])
                at += w
            return out
    else:
        split = None
    rows, chosen, width, bad = [], None, None, []
    for number, line in enumerate(lines, skip_header + 1):
        if max_rows is not None and len(rows) >= max_rows:
            break
        fields = _fields(line, marks, delimiter)
        if fields is None:
            continue
        if split:
            fields = split(line)
        if width is None:
            width = len(fields)
            chosen = _columns(usecols, width)
        elif len(fields) != width:
            bad.append(f'    Line #{number} (got {len(fields)} columns instead of {len(chosen or range(width))})')
            continue
        if chosen is not None:
            fields = [fields[c] for c in chosen]
        rows.append([f.strip() for f in fields])
    if bad and invalid_raise:
        raise ValueError('Some errors were detected !\n' + '\n'.join(bad))
    if not rows:
        warnings.warn(f'genfromtxt: Empty input file: "{fname}"', UserWarning, stacklevel=2)
        return np.array([], dtype=float)
    missing = {''}
    if missing_values is not None:
        items = [missing_values] if isinstance(missing_values, str) else missing_values
        missing.update(str(m) for m in (items.values() if isinstance(items, dict) else items))
    ncols = len(rows[0])
    kind = None if dtype is None else np.dtype(dtype).kind
    default = {'f': float('nan'), 'i': -1, 'u': -1, 'b': False, 'c': complex(float('nan')), 'U': '???', None: float('nan')}
    columns = []
    for j in range(ncols):
        column = j if chosen is None else chosen[j]
        fill = filling_values.get(column) if isinstance(filling_values, dict) else filling_values
        if fill is None:
            fill = default.get(kind, float('nan'))
        convert = converters.get(column) if isinstance(converters, dict) else None
        out = []
        texts = [r[j] for r in rows]
        if kind is None and convert is None:
            present = _infer([t for t in texts if t not in missing])
            it = iter(present)
            out = [fill if t in missing else next(it) for t in texts]
        else:
            for text in texts:
                if convert is not None:
                    out.append(convert(text))
                elif text in missing:
                    out.append(fill)
                elif kind == 'U':
                    out.append(text)
                else:
                    try:
                        out.append(float(text) if kind == 'f' else int(text) if kind in 'iu' else complex(text) if kind == 'c'
                                   else text.lower() == 'true')
                    except ValueError:
                        out.append(fill)
        columns.append(out)
    table = [list(row) for row in zip(*columns)]
    if kind is None:
        arr = np.array(table)
    else:
        arr = np.array(table, str if kind == 'U' and np.dtype(dtype).itemsize == 0 else dtype)
    return _shape_result(arr, ncols, ndmin, unpack)
