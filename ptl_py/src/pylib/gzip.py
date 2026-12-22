"""gzip files on top of zlib."""
import builtins
import io
import os
import time
import zlib

READ, WRITE = 1, 2
_TRUNCATED = 'Compressed file ended before the end-of-stream marker was reached'


class BadGzipFile(OSError):
    pass


def _member(data, pos, detail=False):
    """One gzip member at `pos`: (content, mtime, next position)."""
    if data[pos:pos + 2] != b'\x1f\x8b':
        raise BadGzipFile(f'Not a gzipped file ({data[pos:pos + 2]!r})')
    if len(data) < pos + 10:
        raise EOFError(_TRUNCATED)
    if data[pos + 2] != 8:
        raise BadGzipFile('Unknown compression method')
    flags = data[pos + 3]
    mtime = int.from_bytes(data[pos + 4:pos + 8], 'little')
    i = pos + 10
    if flags & 4:
        i += 2 + int.from_bytes(data[i:i + 2], 'little')
    for bit in (8, 16):
        if flags & bit:
            i = data.find(b'\0', i) + 1
            if not i:
                raise EOFError(_TRUNCATED)
    if flags & 2:
        i += 2
    try:
        out, i = zlib._inflate(data, i)
    except zlib._Short:
        raise EOFError(_TRUNCATED) from None
    out = bytes(out)
    if len(data) < i + 8:
        raise EOFError(_TRUNCATED)
    crc = int.from_bytes(data[i:i + 4], 'little')
    if crc != zlib.crc32(out):
        extra = f' {crc:#x} != {zlib.crc32(out):#x}' if detail else ''
        raise BadGzipFile('CRC check failed' + extra)
    if int.from_bytes(data[i + 4:i + 8], 'little') != len(out) & 0xffffffff:
        raise BadGzipFile('Incorrect length of data produced')
    return out, mtime, i + 8


def _pack(data, level, mtime, name=b''):
    if mtime is None:
        mtime = time.time()
    xfl = 2 if level == 9 else 4 if level == 1 else 0
    head = b'\x1f\x8b\x08' + bytes([8 if name else 0]) + (int(mtime) & 0xffffffff).to_bytes(4, 'little')
    head += bytes([xfl, 255]) + (name + b'\0' if name else b'')
    tail = zlib.crc32(data).to_bytes(4, 'little') + (len(data) & 0xffffffff).to_bytes(4, 'little')
    return head + zlib.compress(data, level, wbits=-15) + tail


def compress(data, compresslevel=9, *, mtime=None):
    return _pack(bytes(memoryview(data)), compresslevel, mtime)


def decompress(data):
    data = bytes(memoryview(data))
    parts = []
    pos = 0
    while pos < len(data):
        out, _, pos = _member(data, pos)
        parts.append(out)
        while pos < len(data) and data[pos] == 0:
            pos += 1
    return b''.join(parts)


class GzipFile:
    def __init__(self, filename=None, mode=None, compresslevel=9, fileobj=None, mtime=None):
        if mode and ('t' in mode or 'U' in mode):
            raise ValueError(f'Invalid mode: {mode!r}')
        if mode and 'b' not in mode:
            mode += 'b'
        self._own = None
        if fileobj is None:
            fileobj = self._own = builtins.open(filename, mode or 'rb')
        if filename is None:
            filename = getattr(fileobj, 'name', '')
            if not isinstance(filename, str):
                filename = ''
        else:
            filename = os.fspath(filename)
        if mode is None:
            mode = getattr(fileobj, 'mode', 'rb')
        self.name = filename
        self.fileobj = fileobj
        self.compresslevel = compresslevel
        self._write_mtime = mtime
        self._mtime = None
        self.closed = False
        if mode.startswith('r'):
            self.mode = READ
            self._buffer = None
        elif mode.startswith(('w', 'a', 'x')):
            self.mode = WRITE
            self._buffer = io.BytesIO()
        else:
            raise ValueError(f'Invalid mode: {mode!r}')

    def __repr__(self):
        return f'<gzip {self.fileobj!r} {hex(id(self))}>'

    def _reader(self):
        if self.closed:
            raise ValueError('I/O operation on closed file.')
        if self.mode != READ:
            raise OSError(9, 'read() on write-only GzipFile object')
        if self._buffer is None:
            data = self.fileobj.read()
            parts = []
            pos = 0
            while pos < len(data):
                out, self._mtime, pos = _member(data, pos, True)
                parts.append(out)
                while pos < len(data) and data[pos] == 0:
                    pos += 1
            self._buffer = io.BytesIO(b''.join(parts))
        return self._buffer

    @property
    def mtime(self):
        return self._mtime

    def write(self, data):
        if self.mode != WRITE:
            raise OSError(9, 'write() on read-only GzipFile object')
        if self.closed:
            raise ValueError('write() on closed GzipFile object')
        if isinstance(data, str):
            raise TypeError("memoryview: a bytes-like object is required, not 'str'")
        return self._buffer.write(data)

    def read(self, size=-1):
        return self._reader().read(size)

    def read1(self, size=-1):
        return self.read(size)

    def peek(self, n=1):
        buffer = self._reader()
        pos = buffer.tell()
        out = buffer.read(max(n, 1))
        buffer.seek(pos)
        return out

    def readline(self, size=-1):
        return self._reader().readline(size)

    def readlines(self, hint=-1):
        return self._reader().readlines()

    def __iter__(self):
        while True:
            line = self.readline()
            if not line:
                return
            yield line

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def tell(self):
        return self._reader().tell() if self.mode == READ else self._buffer.tell()

    def seek(self, offset, whence=0):
        if self.mode == READ:
            return self._reader().seek(offset, whence)
        if whence == 1:
            offset += self._buffer.tell()
        if offset < self._buffer.tell():
            raise OSError('Negative seek in write mode')
        self._buffer.write(bytes(offset - self._buffer.tell()))
        return offset

    def readable(self):
        return self.mode == READ

    def writable(self):
        return self.mode == WRITE

    def seekable(self):
        return True

    def flush(self):
        pass

    def close(self):
        if self.closed:
            return
        self.closed = True
        if self.mode == WRITE:
            name = os.path.basename(self.name)
            if name.endswith('.gz'):
                name = name[:-3]
            try:
                name = name.encode('latin-1')
            except UnicodeEncodeError:
                name = b''
            self.fileobj.write(_pack(self._buffer.getvalue(), self.compresslevel, self._write_mtime, name))
        if self._own is not None:
            self._own.close()

    def __enter__(self):
        if self.closed:
            raise ValueError('I/O operation on closed file.')
        return self

    def __exit__(self, *exc):
        self.close()


class _TextFile:
    """Text mode: the whole content lives in a StringIO."""

    def __init__(self, raw, encoding, errors, newline):
        self.buffer = raw
        self.encoding = encoding or 'utf-8'
        self.errors = errors or 'strict'
        self._newline = newline
        if raw.mode == READ:
            text = raw.read().decode(self.encoding, self.errors)
            if newline is None:
                text = text.replace('\r\n', '\n').replace('\r', '\n')
            self._text = io.StringIO(text)
        else:
            self._text = io.StringIO()
        self.closed = False

    def write(self, text):
        if self.buffer.mode != WRITE:
            raise io.UnsupportedOperation('write')
        return self._text.write(text)

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def read(self, size=-1):
        if self.buffer.mode != READ:
            raise io.UnsupportedOperation('not readable')
        return self._text.read(size)

    def readline(self, size=-1):
        return self._text.readline(size)

    def readlines(self, hint=-1):
        return self._text.readlines()

    def __iter__(self):
        while True:
            line = self._text.readline()
            if not line:
                return
            yield line

    def __next__(self):
        line = self._text.readline()
        if not line:
            raise StopIteration
        return line

    def seek(self, offset, whence=0):
        return self._text.seek(offset, whence)

    def tell(self):
        return self._text.tell()

    def flush(self):
        pass

    def readable(self):
        return self.buffer.mode == READ

    def writable(self):
        return self.buffer.mode == WRITE

    def close(self):
        if self.closed:
            return
        self.closed = True
        if self.buffer.mode == WRITE:
            text = self._text.getvalue()
            if self._newline not in (None, '', '\n'):
                text = text.replace('\n', self._newline)
            self.buffer.write(text.encode(self.encoding, self.errors))
        self.buffer.close()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def open(filename, mode='rb', compresslevel=9, encoding=None, errors=None, newline=None):
    if 't' in mode:
        if 'b' in mode:
            raise ValueError(f'Invalid mode: {mode!r}')
    else:
        if encoding is not None:
            raise ValueError("Argument 'encoding' not supported in binary mode")
        if errors is not None:
            raise ValueError("Argument 'errors' not supported in binary mode")
        if newline is not None:
            raise ValueError("Argument 'newline' not supported in binary mode")
    gz_mode = mode.replace('t', '')
    if isinstance(filename, (str, bytes, os.PathLike)):
        raw = GzipFile(filename, gz_mode, compresslevel)
    elif hasattr(filename, 'read') or hasattr(filename, 'write'):
        raw = GzipFile(None, gz_mode, compresslevel, filename)
    else:
        raise TypeError('filename must be a str or bytes object, or a file')
    if 't' in mode:
        return _TextFile(raw, encoding, errors, newline)
    return raw
