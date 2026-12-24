"""array.array: typed values kept in a list, converted on the way in and out."""
import operator
import struct

typecodes = 'bBuwhHiIlLqQfd'
_SIZES = {'b': 1, 'B': 1, 'u': 4, 'w': 4, 'h': 2, 'H': 2, 'i': 4, 'I': 4, 'l': 8, 'L': 8,
          'q': 8, 'Q': 8, 'f': 4, 'd': 8}
_RANGE_NAMES = {'b': 'signed char', 'B': 'unsigned byte integer', 'h': 'signed short integer',
                'H': 'unsigned short', 'i': 'signed integer', 'I': 'unsigned int'}
_FLOAT_MAX = 3.4028235677973366e38


def _overflow(code, value):
    if code in 'qQ':
        if code == 'Q' and value < 0:
            return "can't convert negative int to unsigned"
        return 'int too big to convert'
    if code in 'IL':
        if value < 0:
            return "can't convert negative value to unsigned int"
        if value >= 1 << 64 or code == 'L':
            return 'Python int too large to convert to C unsigned long'
    elif code == 'l' or not -(1 << 63) <= value < 1 << 63:
        return 'Python int too large to convert to C long'
    side = 'less than minimum' if value < 0 else 'greater than maximum'
    return f'{_RANGE_NAMES[code]} is {side}'


def _converter(code):
    if code in 'uw':
        def convert(value):
            if not isinstance(value, str) or len(value) != 1:
                raise TypeError('array item must be unicode character')
            return value
    elif code in 'fd':
        def convert(value):
            if value is None or isinstance(value, (str, bytes, bytearray)):
                raise TypeError(f'must be real number, not {type(value).__name__}')
            value = float(value)
            if code == 'd' or value != value:
                return value
            if abs(value) >= _FLOAT_MAX:
                return float('inf') if value > 0 else float('-inf')
            return struct.unpack('<f', struct.pack('<f', value))[0]
    else:
        bits = _SIZES[code] * 8
        low = -(1 << bits - 1) if code.islower() else 0
        high = (1 << bits - 1) - 1 if code.islower() else (1 << bits) - 1

        def convert(value):
            value = operator.index(value)
            if low <= value <= high:
                return value
            raise OverflowError(_overflow(code, value))
    return convert


class array:
    __class_getitem__ = classmethod(type(list[int]))
    __hash__ = None

    def __init__(self, typecode, initializer=None):
        if not isinstance(typecode, str) or len(typecode) != 1:
            raise TypeError(f'array() argument 1 must be a unicode character, not {type(typecode).__name__}')
        if typecode not in typecodes:
            raise ValueError('bad typecode (must be b, B, u, w, h, H, i, I, l, L, q, Q, f or d)')
        self._code = typecode
        self._convert = _converter(typecode)
        self._items = []
        if initializer is None:
            return
        if isinstance(initializer, str):
            if typecode not in 'uw':
                raise TypeError(f"cannot use a str to initialize an array with typecode '{typecode}'")
            self._items = list(initializer)
        elif isinstance(initializer, array):
            if initializer._code in 'uw' and typecode not in 'uw':
                raise TypeError(f"cannot use a unicode array to initialize an array with typecode '{typecode}'")
            self._items = [self._convert(v) for v in initializer._items]
        elif isinstance(initializer, (bytes, bytearray)):
            self.frombytes(initializer)
        else:
            self._items = [self._convert(v) for v in initializer]

    def _new(self, items):
        out = array(self._code)
        out._items = items
        return out

    @property
    def typecode(self):
        return self._code

    @property
    def itemsize(self):
        return _SIZES[self._code]

    def __repr__(self):
        if not self._items:
            return f"array('{self._code}')"
        if self._code in 'uw':
            return f"array('{self._code}', {''.join(self._items)!r})"
        return f"array('{self._code}', {self._items!r})"

    def __len__(self):
        return len(self._items)

    def __iter__(self):
        return iter(self._items)

    def __reversed__(self):
        return reversed(self._items)

    def __contains__(self, value):
        return value in self._items

    def __getitem__(self, index):
        if isinstance(index, slice):
            return self._new(self._items[index])
        try:
            index = operator.index(index)
        except TypeError:
            raise TypeError('array indices must be integers') from None
        try:
            return self._items[index]
        except IndexError:
            raise IndexError('array index out of range') from None

    def __setitem__(self, index, value):
        if isinstance(index, slice):
            if not isinstance(value, array):
                raise TypeError(f'can only assign array (not "{type(value).__name__}") to array slice')
            if value._code != self._code:
                raise TypeError('bad argument type for built-in operation')
            if not value._items and index.step not in (None, 1):
                del self._items[index]
            else:
                self._items[index] = value._items[:]
            return
        try:
            index = operator.index(index)
        except TypeError:
            raise TypeError('array indices must be integers') from None
        if not -len(self._items) <= index < len(self._items):
            raise IndexError('array assignment index out of range')
        self._items[index] = self._convert(value)

    def __delitem__(self, index):
        if not isinstance(index, slice) and not -len(self._items) <= index < len(self._items):
            raise IndexError('array assignment index out of range')
        del self._items[index]

    def append(self, value):
        self._items.append(self._convert(value))

    def extend(self, values):
        if isinstance(values, array):
            if values._code != self._code:
                raise TypeError('can only extend with array of same kind')
            self._items.extend(values._items[:])
            return
        convert = self._convert
        for value in values:
            self._items.append(convert(value))

    def fromlist(self, values):
        if not isinstance(values, list):
            raise TypeError('arg must be list')
        self._items.extend([self._convert(v) for v in values])

    def tolist(self):
        return self._items[:]

    def insert(self, index, value):
        self._items.insert(index, self._convert(value))

    def pop(self, index=-1):
        if not self._items:
            raise IndexError('pop from empty array')
        if not -len(self._items) <= index < len(self._items):
            raise IndexError('pop index out of range')
        return self._items.pop(index)

    def remove(self, value):
        if value not in self._items:
            raise ValueError('array.remove(x): x not in array')
        self._items.remove(value)

    def index(self, value, start=0, stop=None):
        try:
            return self._items.index(value, start, len(self._items) if stop is None else stop)
        except ValueError:
            raise ValueError('array.index(x): x not in array') from None

    def count(self, value):
        return self._items.count(value)

    def reverse(self):
        self._items.reverse()

    def tobytes(self):
        code, items = self._code, self._items
        if code in 'fd':
            return struct.pack(f'<{len(items)}{code}', *items)
        if code == 'B':
            return bytes(items)
        if code in 'uw':
            return ''.join(items).encode('utf-32-le')
        size, signed = _SIZES[code], code.islower()
        return b''.join([v.to_bytes(size, 'little', signed=signed) for v in items])

    __bytes__ = tobytes

    def frombytes(self, data):
        data = bytes(data)
        code, size = self._code, _SIZES[self._code]
        if len(data) % size:
            raise ValueError('bytes length not a multiple of item size')
        count = len(data) // size
        if code in 'fd':
            self._items.extend(struct.unpack(f'<{count}{code}', data))
        elif code == 'B':
            self._items.extend(data)
        elif code in 'uw':
            self._items.extend([chr(int.from_bytes(data[i:i + 4], 'little')) for i in range(0, len(data), 4)])
        else:
            signed = code.islower()
            self._items.extend([int.from_bytes(data[i:i + size], 'little', signed=signed)
                                for i in range(0, len(data), size)])

    def byteswap(self):
        size = _SIZES[self._code]
        if size == 1:
            return
        data = self.tobytes()
        self._items = []
        self.frombytes(b''.join([data[i:i + size][::-1] for i in range(0, len(data), size)]))

    def fromunicode(self, text):
        if self._code not in 'uw':
            raise ValueError("fromunicode() may only be called on unicode type arrays ('u' or 'w')")
        self._items.extend(text)

    def tounicode(self):
        if self._code not in 'uw':
            raise ValueError("tounicode() may only be called on unicode type arrays ('u' or 'w')")
        return ''.join(self._items)

    def tofile(self, f):
        f.write(self.tobytes())

    def fromfile(self, f, n):
        size = _SIZES[self._code]
        data = f.read(n * size)
        self.frombytes(data[:len(data) - len(data) % size])
        if len(data) < n * size:
            raise EOFError('read() didn\'t return enough bytes')

    def buffer_info(self):
        return (id(self._items), len(self._items))

    def __eq__(self, other):
        if not isinstance(other, array):
            return NotImplemented
        return self._items == other._items

    def __ne__(self, other):
        if not isinstance(other, array):
            return NotImplemented
        return self._items != other._items

    def __lt__(self, other):
        if not isinstance(other, array):
            return NotImplemented
        return self._items < other._items

    def __le__(self, other):
        if not isinstance(other, array):
            return NotImplemented
        return self._items <= other._items

    def __gt__(self, other):
        if not isinstance(other, array):
            return NotImplemented
        return self._items > other._items

    def __ge__(self, other):
        if not isinstance(other, array):
            return NotImplemented
        return self._items >= other._items

    def __add__(self, other):
        if not isinstance(other, array):
            raise TypeError(f'can only append array (not "{type(other).__name__}") to array')
        if other._code != self._code:
            raise TypeError('bad argument type for built-in operation')
        return self._new(self._items + other._items)

    def __iadd__(self, other):
        if not isinstance(other, array):
            raise TypeError(f'can only extend array with array (not "{type(other).__name__}")')
        self.extend(other)
        return self

    def __mul__(self, count):
        return self._new(self._items * count)

    __rmul__ = __mul__

    def __imul__(self, count):
        self._items *= count
        return self

    def __copy__(self):
        return self._new(self._items[:])

    def __deepcopy__(self, memo):
        return self._new(self._items[:])

    def __reduce__(self):
        return (array, (self._code, self._items[:]))


ArrayType = array
