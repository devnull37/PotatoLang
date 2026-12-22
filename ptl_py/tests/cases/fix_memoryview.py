# memoryview over bytes and bytearray: windows, writes through, attributes, bytes-like use.
import hashlib
import struct

data = b"hello world"
m = memoryview(data)
print(isinstance(m, memoryview), isinstance(b"", (memoryview, bytes)), type(m).__name__, len(m), m[0], m[-1])
print(m[6:].tobytes(), bytes(m[:5]), m[::2].tobytes(), m[::-1].tobytes(), m[1:8][2:4].tolist())
print(m == data, data == m, m[:5] == b"hello", m != b"x", b"o w" in bytes(m), 111 in m, m.hex(":"), list(m[:3]))
print(m.readonly, m.nbytes, m.itemsize, m.format, m.ndim, m.shape, m.strides, m.contiguous, m[::2].contiguous)
buf = bytearray(b"abcdefgh")
v = memoryview(buf)
v[0] = 65
v[1:3] = b"XY"
v[::4] = b"12"
s = v[4:]
s[1] = ord("Z")
print(buf, v.tobytes(), s.tobytes(), v.readonly)
buf[7] = ord("!")
print(s.tobytes(), v.obj is buf)
for bad in (lambda: m.__getitem__(100), lambda: memoryview("text"), lambda: hash(v)):
    try:
        bad()
    except (IndexError, TypeError, ValueError) as e:
        print(type(e).__name__, e)
try:
    m[0] = 1
except TypeError as e:
    print(e)
try:
    v[0:2] = b"123"
except ValueError as e:
    print(e)
print(hash(m) == hash(data), {m: 1}[data])
print(hashlib.sha1(m).hexdigest()[:12], b"-".join([m[:2], m[2:4]]), b"x" + m[:2], int.from_bytes(m[:2], "big"))
print(struct.unpack_from(">H", m, 0), struct.unpack("<2s", m[:2]))
with memoryview(data) as w:
    print(w[0])
try:
    w[0]
except ValueError as e:
    print(e)
total = 0
view = memoryview(bytes(range(256)))
for i in range(0, 256, 64):
    total += sum(view[i:i + 64])
print(total, view[10:20].tolist(), bytes(view[250:]))
