"""ZIP archives (stored and deflated), in memory or on the sandbox's files."""
import io
import os
import time
import zlib

ZIP_STORED = 0
ZIP_DEFLATED = 8
ZIP_BZIP2 = 12
ZIP_LZMA = 14
_NAMES = {0: 'store', 8: 'deflate', 12: 'bzip2', 14: 'lzma'}


class BadZipFile(Exception):
    pass


BadZipfile = error = BadZipFile


class LargeZipFile(Exception):
    pass


def _u2(value):
    return value.to_bytes(2, 'little')


def _u4(value):
    return value.to_bytes(4, 'little')


def _int(data, start, size):
    return int.from_bytes(data[start:start + size], 'little')


def _filemode(mode):
    kind = {0o040000: 'd', 0o100000: '-', 0o120000: 'l'}.get(mode & 0o170000, '?')
    bits = ''.join(['rwxrwxrwx'[i] if mode & (0o400 >> i) else '-' for i in range(9)])
    return kind + bits


class ZipInfo:
    def __init__(self, filename='NoName', date_time=(1980, 1, 1, 0, 0, 0)):
        self.orig_filename = filename
        null = filename.find(chr(0))
        if null >= 0:
            filename = filename[:null]
        if date_time[0] < 1980:
            raise ValueError('ZIP does not support timestamps before 1980')
        self.filename = filename
        self.date_time = tuple(date_time)
        self.compress_type = ZIP_STORED
        self.compress_level = None
        self.comment = b''
        self.extra = b''
        self.create_system = 3
        self.create_version = 20
        self.extract_version = 20
        self.reserved = 0
        self.flag_bits = 0
        self.volume = 0
        self.internal_attr = 0
        self.external_attr = 0
        self.header_offset = 0
        self.CRC = 0
        self.compress_size = 0
        self.file_size = 0

    def is_dir(self):
        return self.filename.endswith('/')

    def __repr__(self):
        out = f'<{type(self).__name__} filename={self.filename!r}'
        if self.compress_type != ZIP_STORED:
            out += f' compress_type={_NAMES.get(self.compress_type, self.compress_type)}'
        high, low = self.external_attr >> 16, self.external_attr & 0xffff
        if high:
            out += f' filemode={_filemode(high)!r}'
        if low:
            out += f' external_attr={low:#x}'
        folder = self.is_dir()
        if not folder or self.file_size:
            out += f' file_size={self.file_size!r}'
        if (not folder or self.compress_size) and (self.compress_type != ZIP_STORED
                                                   or self.file_size != self.compress_size):
            out += f' compress_size={self.compress_size!r}'
        return out + '>'


def _dos(date_time):
    y, mo, d, h, mi, s = date_time[:6]
    return h << 11 | mi << 5 | s // 2, (y - 1980) << 9 | mo << 5 | d


def _central(data):
    """(entries, offset of the central directory, comment)."""
    end = data.rfind(b'PK\x05\x06', max(0, len(data) - 65557))
    if end < 0 or len(data) < end + 22:
        raise BadZipFile('File is not a zip file')
    count = _int(data, end + 10, 2)
    size = _int(data, end + 12, 4)
    offset = _int(data, end + 16, 4)
    shift = end - size - offset
    pos = offset + shift
    if pos < 0:
        raise BadZipFile('Bad offset for central directory')
    entries = []
    for _ in range(count):
        if data[pos:pos + 4] != b'PK\x01\x02':
            raise BadZipFile('Bad magic number for central directory')
        flags = _int(data, pos + 8, 2)
        t, d = _int(data, pos + 12, 2), _int(data, pos + 14, 2)
        n, m, k = _int(data, pos + 28, 2), _int(data, pos + 30, 2), _int(data, pos + 32, 2)
        name = data[pos + 46:pos + 46 + n]
        name = name.decode('utf-8') if flags & 0x800 else name.decode('latin-1')
        info = ZipInfo(name, ((d >> 9) + 1980, (d >> 5) & 15, d & 31, t >> 11, (t >> 5) & 63, (t & 31) * 2))
        info.create_version = data[pos + 4]
        info.create_system = data[pos + 5]
        info.extract_version = _int(data, pos + 6, 2)
        info.flag_bits = flags
        info.compress_type = _int(data, pos + 10, 2)
        info.CRC = _int(data, pos + 16, 4)
        info.compress_size = _int(data, pos + 20, 4)
        info.file_size = _int(data, pos + 24, 4)
        info.internal_attr = _int(data, pos + 36, 2)
        info.external_attr = _int(data, pos + 38, 4)
        info.header_offset = _int(data, pos + 42, 4) + shift
        info.extra = data[pos + 46 + n:pos + 46 + n + m]
        info.comment = data[pos + 46 + n + m:pos + 46 + n + m + k]
        entries.append(info)
        pos += 46 + n + m + k
    comment = data[end + 22:end + 22 + _int(data, end + 20, 2)]
    return entries, offset + shift, comment


def is_zipfile(filename):
    try:
        if hasattr(filename, 'read'):
            where = filename.tell()
            filename.seek(0)
            data = filename.read()
            filename.seek(where)
        else:
            with open(filename, 'rb') as f:
                data = f.read()
        _central(data)
    except (OSError, BadZipFile):
        return False
    return True


class _EntryWriter:
    def __init__(self, archive, info):
        self._archive = archive
        self._info = info
        self._buffer = io.BytesIO()
        self.closed = False

    def write(self, data):
        return self._buffer.write(data)

    def writable(self):
        return True

    def flush(self):
        pass

    def close(self):
        if not self.closed:
            self.closed = True
            self._archive.writestr(self._info, self._buffer.getvalue())

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


class ZipFile:
    fp = None

    def __init__(self, file, mode='r', compression=ZIP_STORED, allowZip64=True, compresslevel=None, *,
                 strict_timestamps=True, metadata_encoding=None):
        if mode not in ('r', 'w', 'x', 'a'):
            raise ValueError("ZipFile requires mode 'r', 'w', 'x', or 'a'")
        if compression not in (ZIP_STORED, ZIP_DEFLATED):
            if compression in (ZIP_BZIP2, ZIP_LZMA):
                raise RuntimeError('Compression requires the (missing) bz2 or lzma module')
            raise NotImplementedError('That compression method is not supported')
        self.mode = mode
        self.compression = compression
        self.compresslevel = compresslevel
        self.filelist = []
        self.NameToInfo = {}
        self._comment = b''
        self._data = bytearray()
        self._changed = mode in ('w', 'x')
        if isinstance(file, (str, os.PathLike)):
            self.filename = os.fspath(file)
            self._stream = None
            if mode == 'r' or (mode == 'a' and os.path.exists(self.filename)):
                with open(self.filename, 'rb') as f:
                    self._load(f.read())
            else:
                with open(self.filename, 'xb' if mode == 'x' else 'wb'):
                    pass
                self._changed = True
        else:
            self._stream = file
            self.filename = getattr(file, 'name', None)
            if mode == 'r':
                file.seek(0)
                self._load(file.read())
            elif mode == 'a':
                file.seek(0)
                content = file.read()
                if content:
                    self._load(content)
                else:
                    self._changed = True
        self.fp = True

    def _load(self, content):
        if self.mode == 'r':
            entries, _, self._comment = _central(content)
            self._data = content
        else:
            try:
                entries, start, self._comment = _central(content)
            except BadZipFile:
                entries, start = [], len(content)
                self._changed = True
            self._data = bytearray(content[:start])
        for info in entries:
            self.filelist.append(info)
            self.NameToInfo[info.filename] = info

    def __repr__(self):
        out = f'<zipfile.{type(self).__name__}'
        if self.fp is None:
            return out + ' [closed]>'
        if self._stream is not None:
            out += f' file={self._stream!r}'
        elif self.filename is not None:
            out += f' filename={self.filename!r}'
        return out + f' mode={self.mode!r}>'

    def _open_check(self):
        if self.fp is None:
            raise ValueError('Attempt to use ZIP archive that was already closed')

    def _write_check(self):
        if self.mode not in ('w', 'x', 'a'):
            raise ValueError("write() requires mode 'w', 'x', or 'a'")
        if self.fp is None:
            raise ValueError('Attempt to write to ZIP archive that was already closed')

    @property
    def comment(self):
        return self._comment

    @comment.setter
    def comment(self, comment):
        if not isinstance(comment, bytes):
            raise TypeError(f'comment: expected bytes, got {type(comment).__name__}')
        self._comment = comment[:65535]
        self._changed = True

    def namelist(self):
        return [info.filename for info in self.filelist]

    def infolist(self):
        return self.filelist

    def getinfo(self, name):
        info = self.NameToInfo.get(name)
        if info is None:
            raise KeyError(f'There is no item named {name!r} in the archive')
        return info

    def printdir(self, file=None):
        print('%-46s %19s %12s' % ('File Name', 'Modified    ', 'Size'), file=file)
        for info in self.filelist:
            date = '%d-%02d-%02d %02d:%02d:%02d' % info.date_time[:6]
            print('%-46s %s %12d' % (info.filename, date, info.file_size), file=file)

    def setpassword(self, pwd):
        if pwd:
            raise NotImplementedError('encrypted ZIP files are not supported')

    def read(self, name, pwd=None):
        self._open_check()
        info = name if isinstance(name, ZipInfo) else self.getinfo(name)
        if info.flag_bits & 1:
            raise RuntimeError(f'File {info.filename!r} is encrypted, password required for extraction')
        data = self._data
        at = info.header_offset
        if data[at:at + 4] != b'PK\x03\x04':
            raise BadZipFile('Bad magic number for file header')
        start = at + 30 + _int(data, at + 26, 2) + _int(data, at + 28, 2)
        raw = bytes(data[start:start + info.compress_size])
        if info.compress_type == ZIP_DEFLATED:
            raw = zlib.decompress(raw, -15)
        elif info.compress_type != ZIP_STORED:
            raise NotImplementedError('That compression method is not supported')
        if zlib.crc32(raw) != info.CRC:
            raise BadZipFile(f'Bad CRC-32 for file {info.filename!r}')
        return raw

    def open(self, name, mode='r', pwd=None, *, force_zip64=False):
        if mode not in ('r', 'w'):
            raise ValueError('open() requires mode "r" or "w"')
        self._open_check()
        if mode == 'r':
            return io.BytesIO(self.read(name, pwd))
        self._write_check()
        if isinstance(name, str):
            name = self._new_info(name, self.compression)
        return _EntryWriter(self, name)

    def testzip(self):
        for info in self.filelist:
            try:
                self.read(info)
            except (BadZipFile, zlib.error):
                return info.filename

    def _new_info(self, name, compress_type):
        info = ZipInfo(name, time.localtime(time.time())[:6])
        info.compress_type = compress_type
        info.compress_level = self.compresslevel
        if info.filename.endswith('/'):
            info.external_attr = 0o40775 << 16 | 0x10
        else:
            info.external_attr = 0o600 << 16
        return info

    def _add(self, info, data):
        if info.filename in self.NameToInfo:
            import warnings
            warnings.warn(f'Duplicate name: {info.filename!r}', stacklevel=3)
        info.file_size = len(data)
        info.CRC = zlib.crc32(data)
        if info.compress_type == ZIP_DEFLATED and not info.is_dir():
            level = -1 if info.compress_level is None else info.compress_level
            data = zlib.compress(data, level, wbits=-15)
        else:
            info.compress_type = ZIP_STORED
        info.compress_size = len(data)
        info.header_offset = len(self._data)
        name, info.flag_bits = self._name(info)
        t, d = _dos(info.date_time)
        head = (b'PK\x03\x04' + _u2(20) + _u2(info.flag_bits) + _u2(info.compress_type) + _u2(t) + _u2(d)
                + _u4(info.CRC) + _u4(info.compress_size) + _u4(info.file_size) + _u2(len(name)) + _u2(0))
        self._data += head + name
        self._data += data
        self.filelist.append(info)
        self.NameToInfo[info.filename] = info
        self._changed = True

    def _name(self, info):
        try:
            return info.filename.encode('ascii'), info.flag_bits & ~0x800
        except UnicodeEncodeError:
            return info.filename.encode('utf-8'), info.flag_bits | 0x800

    def writestr(self, zinfo_or_arcname, data, compress_type=None, compresslevel=None):
        self._write_check()
        if isinstance(data, str):
            data = data.encode('utf-8')
        if isinstance(zinfo_or_arcname, ZipInfo):
            info = zinfo_or_arcname
        else:
            info = self._new_info(zinfo_or_arcname, self.compression)
        if compress_type is not None:
            info.compress_type = compress_type
        if compresslevel is not None:
            info.compress_level = compresslevel
        self._add(info, bytes(memoryview(data)))

    def write(self, filename, arcname=None, compress_type=None, compresslevel=None):
        self._write_check()
        filename = os.fspath(filename)
        folder = os.path.isdir(filename)
        status = os.stat(filename)
        name = os.path.normpath(filename if arcname is None else os.fspath(arcname)).lstrip('/')
        if folder:
            name += '/'
        date = time.localtime(status.st_mtime)[:6]
        info = ZipInfo(name, date if date[0] >= 1980 else (1980, 1, 1, 0, 0, 0))
        info.external_attr = (status.st_mode & 0xffff) << 16
        if folder:
            info.external_attr |= 0x10
            self._add(info, b'')
            return
        info.compress_type = self.compression if compress_type is None else compress_type
        info.compress_level = self.compresslevel if compresslevel is None else compresslevel
        with open(filename, 'rb') as f:
            data = f.read()
        self._add(info, data)

    def mkdir(self, zinfo_or_directory_name, mode=511):
        self._write_check()
        if isinstance(zinfo_or_directory_name, ZipInfo):
            info = zinfo_or_directory_name
        else:
            name = zinfo_or_directory_name
            if not name.endswith('/'):
                name += '/'
            info = ZipInfo(name)
            info.external_attr = (0o40000 | mode) << 16 | 0x10
        self._add(info, b'')

    def extract(self, member, path=None, pwd=None):
        info = member if isinstance(member, ZipInfo) else self.getinfo(member)
        root = os.getcwd() if path is None else os.fspath(path)
        parts = [p for p in info.filename.split('/') if p not in ('', '.', '..')]
        target = os.path.normpath(os.path.join(root, '/'.join(parts)))
        parent = os.path.dirname(target)
        if parent and not os.path.isdir(parent):
            os.makedirs(parent, exist_ok=True)
        if info.is_dir():
            if not os.path.isdir(target):
                os.mkdir(target)
            return target
        with open(target, 'wb') as f:
            f.write(self.read(info))
        return target

    def extractall(self, path=None, members=None, pwd=None):
        for member in self.namelist() if members is None else members:
            self.extract(member, path, pwd)

    def close(self):
        if self.fp is None:
            return
        self.fp = None
        if self.mode == 'r' or not self._changed:
            return
        start = len(self._data)
        directory = bytearray()
        for info in self.filelist:
            name, flags = self._name(info)
            t, d = _dos(info.date_time)
            directory += (b'PK\x01\x02' + bytes([info.create_version, info.create_system])
                          + _u2(info.extract_version) + _u2(flags) + _u2(info.compress_type) + _u2(t) + _u2(d)
                          + _u4(info.CRC) + _u4(info.compress_size) + _u4(info.file_size) + _u2(len(name))
                          + _u2(len(info.extra)) + _u2(len(info.comment)) + _u2(0) + _u2(info.internal_attr)
                          + _u4(info.external_attr) + _u4(info.header_offset))
            directory += name + info.extra + info.comment
        count = len(self.filelist)
        end = (b'PK\x05\x06' + _u2(0) + _u2(0) + _u2(count) + _u2(count) + _u4(len(directory)) + _u4(start)
               + _u2(len(self._comment)) + self._comment)
        content = bytes(self._data + directory + end)
        if self._stream is None:
            with open(self.filename, 'wb') as f:
                f.write(content)
        else:
            self._stream.seek(0)
            self._stream.truncate()
            self._stream.write(content)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
