"""File objects over compressors that work on whole buffers (bz2, lzma)."""
import builtins
import io
import os


class CompressedFile:
    """Reading decompresses the whole file at once; writing compresses it on close."""

    def __init__(self, filename, mode, pack, unpack):
        if mode not in ('', 'r', 'rb', 'w', 'wb', 'x', 'xb', 'a', 'ab'):
            raise ValueError(f'Invalid mode: {mode!r}')
        self._reading = mode in ('', 'r', 'rb')
        self._pack, self._unpack = pack, unpack
        self._own = False
        self._buffer = None
        if isinstance(filename, (str, bytes, os.PathLike)):
            self._raw = builtins.open(filename, mode[:1] + 'b' if mode else 'rb')
            self._own = True
        elif hasattr(filename, 'read') or hasattr(filename, 'write'):
            self._raw = filename
        else:
            raise TypeError('filename must be a str, bytes, file or PathLike object')
        if not self._reading:
            self._buffer = io.BytesIO()

    def _check(self, reading=None):
        if self._raw is None:
            raise ValueError('I/O operation on closed file')
        if reading is True and not self._reading:
            raise io.UnsupportedOperation('File not open for reading')
        if reading is False and self._reading:
            raise io.UnsupportedOperation('File not open for writing')

    def _data(self):
        self._check(True)
        if self._buffer is None:
            self._buffer = io.BytesIO(self._unpack(self._raw.read()))
        return self._buffer

    @property
    def closed(self):
        return self._raw is None

    @property
    def mode(self):
        return 'rb' if self._reading else 'wb'

    @property
    def name(self):
        self._check()
        return self._raw.name

    def readable(self):
        self._check()
        return self._reading

    def writable(self):
        self._check()
        return not self._reading

    def seekable(self):
        return self.readable()

    def read(self, size=-1):
        return self._data().read(-1 if size is None else size)

    read1 = read

    def peek(self, size=-1):
        buffer = self._data()
        pos = buffer.tell()
        out = buffer.read(size if size > 0 else 8192)
        buffer.seek(pos)
        return out

    def readinto(self, into):
        data = self.read(len(into))
        into[:len(data)] = data
        return len(data)

    def readline(self, size=-1):
        return self._data().readline(size)

    def readlines(self, size=-1):
        return self._data().readlines()

    def __iter__(self):
        self._data()
        return self

    def __next__(self):
        line = self.readline()
        if not line:
            raise StopIteration
        return line

    def write(self, data):
        self._check(False)
        return self._buffer.write(data)

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def flush(self):
        pass

    def seek(self, offset, whence=0):
        self._check()
        if not self._reading:
            raise io.UnsupportedOperation('Seeking is only supported on files open for reading')
        return self._data().seek(offset, whence)

    def tell(self):
        self._check()
        return self._data().tell() if self._reading else self._buffer.tell()

    def close(self):
        if self._raw is None:
            return
        try:
            if not self._reading:
                self._raw.write(self._pack(self._buffer.getvalue()))
        finally:
            if self._own:
                self._raw.close()
            self._raw = self._buffer = None

    def __enter__(self):
        self._check()
        return self

    def __exit__(self, *exc):
        self.close()


def open_file(make, mode, encoding, errors, newline):
    """The body of `bz2.open` and `lzma.open`; `make(mode)` builds the binary file."""
    if 't' in mode:
        if 'b' in mode:
            raise ValueError(f'Invalid mode: {mode!r}')
    else:
        for name, value in (('encoding', encoding), ('errors', errors), ('newline', newline)):
            if value is not None:
                raise ValueError(f"Argument '{name}' not supported in binary mode")
    raw = make(mode.replace('t', ''))
    if 't' not in mode:
        return raw
    from gzip import _TextFile
    return _TextFile(raw, encoding, errors, newline)
