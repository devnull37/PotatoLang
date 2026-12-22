# bytearray and list mutation in place: extended slices, += and *=.
b = bytearray(range(10))
b[::2] = b"abcde"
print(b)
b[1::3] = [65, 66, 67]
print(b)
del b[::2]
print(b)
del b[1:3]
print(b)
del b[::-2]
print(b)
b[1:1] = b"zz"
b[-1:] = b""
print(b)
s = bytearray(20)
for i in range(2, 5):
    s[i * i::i] = bytes(len(range(i * i, 20, i)))
    s[i::7] = b"\x01" * len(range(i, 20, 7))
print(list(s))

def show(label, f):
    try:
        print(label, repr(f()))
    except Exception as e:
        print(label, type(e).__name__, e)

a = bytearray(b"ab")
c = a
a += b"cd"
a *= 2
print(a, c is a, c)
print(a.__iadd__(b"!"), c)
x = [1, 2]
y = x
x *= 3
print(x, y is x, y.__imul__(0), x)
show("size", lambda: exec("t = bytearray(4); t[::2] = b'abc'"))
show("int", lambda: exec("t = bytearray(4); t[0:2] = 5"))
show("insert", lambda: bytearray().insert(0, 256))
show("byte", lambda: exec("t = bytearray(1); t[0] = -1"))
