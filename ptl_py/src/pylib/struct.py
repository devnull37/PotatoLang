"""Convert between Python values and C structs held in bytes."""

import math
import operator

__all__ = ['Struct', 'calcsize', 'error', 'iter_unpack', 'pack', 'pack_into', 'unpack',
           'unpack_from']


class error(Exception):
    pass


_STANDARD = {'x': 1, 'c': 1, 'b': 1, 'B': 1, '?': 1, 'h': 2, 'H': 2, 'i': 4, 'I': 4, 'l': 4,
             'L': 4, 'q': 8, 'Q': 8, 'e': 2, 'f': 4, 'd': 8, 's': 1, 'p': 1}
_NATIVE = dict(_STANDARD, l=8, L=8, n=8, N=8, P=8)
_SIGNED = 'bhilqn'
_UNSIGNED = 'BHILQNP'
_FLOATS = {'e': (5, 10), 'f': (8, 23), 'd': (11, 52)}
_cache = {}


class Struct:
    def __init__(self, format):
        if isinstance(format, (bytes, bytearray)):
            format = format.decode('latin-1')
        elif not isinstance(format, str):
            raise TypeError('Struct() argument 1 must be a str or bytes object, not '
                            + type(format).__name__)
        self.format = format
        order, sizes, body = 'little', _NATIVE, format
        native = True
        if format[:1] in ('<', '>', '!', '=', '@'):
            body = format[1:]
            if format[0] != '@':
                native = False
                sizes = _STANDARD
                if format[0] in '>!':
                    order = 'big'
        items = []
        size = count_args = 0
        digits = ''
        for char in body:
            if '0' <= char <= '9':
                digits += char
                continue
            if char in ' \t\n\r\v\f':
                if digits:
                    raise error('bad char in struct format')
                continue
            width = sizes.get(char)
            if width is None:
                raise error('bad char in struct format')
            count = int(digits) if digits else 1
            digits = ''
            if native and width > 1 and char not in 'sp':
                size += -size % width
            items.append((char, count, size, width))
            size += count * width
            if char in 'sp':
                count_args += 1
            elif char != 'x':
                count_args += count
        if digits:
            raise error('repeat count given without format specifier')
        self._items = items
        self._native = native
        self._order = order
        self._args = count_args
        self.size = size

    def __repr__(self):
        return '%s(%r)' % (type(self).__name__, self.format)

    def pack(self, *values):
        if len(values) != self._args:
            raise error('pack expected %d items for packing (got %d)' % (self._args, len(values)))
        out = bytearray(self.size)
        order = self._order
        index = 0
        for code, count, offset, width in self._items:
            if code == 'x':
                continue
            if code == 's' or code == 'p':
                value = values[index]
                index += 1
                if not isinstance(value, (bytes, bytearray)):
                    raise error("argument for '%s' must be a bytes object" % code)
                if code == 's':
                    data = value[:count]
                    out[offset:offset + len(data)] = data
                elif count:
                    data = value[:min(count - 1, 255)]
                    out[offset] = len(data)
                    out[offset + 1:offset + 1 + len(data)] = data
                continue
            if code == 'f' and self._native:
                code = 'F'
            for _ in range(count):
                out[offset:offset + width] = _encode(code, width, order, values[index])
                index += 1
                offset += width
        return bytes(out)

    def _read(self, data, base):
        order = self._order
        result = []
        for code, count, offset, width in self._items:
            offset += base
            if code == 'x':
                continue
            if code == 's':
                result.append(data[offset:offset + count])
                continue
            if code == 'p':
                length = min(data[offset], count - 1) if count else 0
                result.append(data[offset + 1:offset + 1 + length])
                continue
            for _ in range(count):
                if code == 'c':
                    result.append(data[offset:offset + 1])
                elif code == '?':
                    result.append(data[offset] != 0)
                elif code == 'B':
                    result.append(data[offset])
                else:
                    value = int.from_bytes(data[offset:offset + width], order)
                    if code in _SIGNED:
                        if value >> (8 * width - 1):
                            value -= 1 << (8 * width)
                    elif code in _FLOATS:
                        value = _decode_float(value, *_FLOATS[code])
                    result.append(value)
                offset += width
        return tuple(result)

    def unpack(self, buffer):
        data = _bytes_of(buffer)
        if len(data) != self.size:
            raise error('unpack requires a buffer of %d bytes' % self.size)
        return self._read(data, 0)

    def unpack_from(self, buffer, offset=0):
        data = _bytes_of(buffer)
        offset = self._offset(data, offset, 'unpack_from', 'unpacking')
        return self._read(data, offset)

    def _offset(self, data, offset, name, doing):
        offset = operator.index(offset)
        length = len(data)
        if offset < 0:
            if offset + self.size > 0:
                raise error('not enough data to unpack %d bytes at offset %d' % (self.size, offset)
                            if name == 'unpack_from' else
                            'no space to pack %d bytes at offset %d' % (self.size, offset))
            if offset + length < 0:
                raise error('offset %d out of range for %d-byte buffer' % (offset, length))
            offset += length
        if length - offset < self.size:
            raise error('%s requires a buffer of at least %d bytes for %s %d bytes at offset %d '
                        '(actual buffer size is %d)'
                        % (name, self.size + offset, doing, self.size, offset, length))
        return offset

    def pack_into(self, buffer, offset, *values):
        if isinstance(buffer, (bytes, str)):
            raise TypeError('argument must be read-write bytes-like object, not '
                            + type(buffer).__name__)
        if len(values) != self._args:
            raise error('pack_into expected %d items for packing (got %d)'
                        % (self._args, len(values)))
        offset = self._offset(buffer, offset, 'pack_into', 'packing')
        buffer[offset:offset + self.size] = self.pack(*values)

    def iter_unpack(self, buffer):
        if not self.size:
            raise error('cannot iteratively unpack with a struct of length 0')
        data = _bytes_of(buffer)
        if len(data) % self.size:
            raise error('iterative unpacking requires a buffer of a multiple of %d bytes'
                        % self.size)
        return (self._read(data, start) for start in range(0, len(data), self.size))


def _bytes_of(buffer):
    if type(buffer) is bytes:
        return buffer
    if isinstance(buffer, (str, int, list, tuple)) or buffer is None:
        raise TypeError("a bytes-like object is required, not '%s'" % type(buffer).__name__)
    return bytes(buffer)


def _encode(code, width, order, value):
    if code == 'c':
        if not isinstance(value, (bytes, bytearray)) or len(value) != 1:
            raise error('char format requires a bytes object of length 1')
        return value
    if code == '?':
        return b'\x01' if value else b'\x00'
    if code == 'F' or code in _FLOATS:
        if not isinstance(value, (int, float)):
            if not (hasattr(value, '__float__') or hasattr(value, '__index__')):
                raise error('required argument is not a float')
        elif code == 'e' and isinstance(value, int) and not -1 << 63 <= value < 1 << 63:
            if abs(value) < 1 << 1023:
                raise error('int too large to convert')
        try:
            number = float(value)
        except OverflowError:
            raise error('required argument is not a float')
        if code == 'F':
            try:
                bits = _encode_float(number, 8, 23, 'f')
            except OverflowError:
                bits = _encode_float(math.copysign(math.inf, number), 8, 23, 'f')
        else:
            bits = _encode_float(number, *_FLOATS[code], code)
        return bits.to_bytes(width, order)
    if not isinstance(value, int):
        try:
            value = operator.index(value)
        except TypeError:
            raise error('required argument is not an integer')
    span = 1 << (8 * width)
    if code == 'P':
        if not -(span >> 1) <= value < span:
            raise error('int too large to convert')
    else:
        low = -(span >> 1) if code in _SIGNED else 0
        high = low + span - 1
        if not low <= value <= high:
            raise error("'%s' format requires %d <= number <= %d" % (code, low, high))
    return (value & (span - 1)).to_bytes(width, order)


def _encode_float(value, ebits, mbits, code):
    bias = (1 << (ebits - 1)) - 1
    top = (1 << ebits) - 1
    sign = 1 if math.copysign(1.0, value) < 0 else 0
    if value != value:
        exponent, mantissa = top, 1 << (mbits - 1)
    elif value == math.inf or value == -math.inf:
        exponent, mantissa = top, 0
    elif value == 0:
        exponent = mantissa = 0
    else:
        magnitude = abs(value)
        fraction, power = math.frexp(magnitude)
        power -= 1
        if power < 1 - bias:
            exponent = 0
            mantissa = round(math.ldexp(magnitude, bias - 1 + mbits))
        else:
            exponent = power + bias
            mantissa = round(math.ldexp(fraction * 2 - 1, mbits))
        if mantissa >> mbits:
            mantissa = 0
            exponent += 1
        if exponent >= top:
            raise OverflowError('float too large to pack with %s format' % code)
    return (sign << (ebits + mbits)) | (exponent << mbits) | mantissa


def _decode_float(bits, ebits, mbits):
    bias = (1 << (ebits - 1)) - 1
    exponent = (bits >> mbits) & ((1 << ebits) - 1)
    mantissa = bits & ((1 << mbits) - 1)
    if exponent == (1 << ebits) - 1:
        value = math.nan if mantissa else math.inf
    elif exponent == 0:
        value = math.ldexp(mantissa, 1 - bias - mbits)
    else:
        value = math.ldexp(mantissa | (1 << mbits), exponent - bias - mbits)
    return -value if bits >> (ebits + mbits) else value


def _compiled(format):
    found = _cache.get(format)
    if found is None:
        if len(_cache) >= 100:
            _cache.clear()
        found = _cache[format] = Struct(format)
    return found


def calcsize(format):
    return _compiled(format).size


def pack(format, *values):
    return _compiled(format).pack(*values)


def pack_into(format, buffer, offset, *values):
    _compiled(format).pack_into(buffer, offset, *values)


def unpack(format, buffer):
    return _compiled(format).unpack(buffer)


def unpack_from(format, /, buffer, offset=0):
    return _compiled(format).unpack_from(buffer, offset)


def iter_unpack(format, buffer):
    return _compiled(format).iter_unpack(buffer)
