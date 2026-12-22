import array
import copy
import pickle
from array import array as arr


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


for tc in 'bBhHiIlLqQ':
    a = arr(tc)
    bits = a.itemsize * 8
    lo = -(1 << (bits - 1)) if tc.islower() else 0
    hi = (1 << (bits - 1)) - 1 if tc.islower() else (1 << bits) - 1
    a.extend([lo, hi, 1])
    print(tc, a.itemsize, a, a.tobytes().hex())
    p(lambda: a.append(hi + 1))
    p(lambda: a.append(lo - 1))
    p(lambda: a.append(10**30))
    p(lambda: a.append(-10**30))
    b = arr(tc)
    b.frombytes(a.tobytes())
    print(b == a, len(b))
    a.byteswap()
    print(a.tolist())

print(arr('d', [1, 2.5, -3]), arr('f', [0.1, 1e40, -1e-50]))
print(arr('d', [1.5]).tobytes().hex(), bytes(arr('f', [1.5, -2])).hex())
print(arr('u', 'héllo'), arr('w', 'ab'), arr('u', 'xy').tounicode())
print(arr('i'), arr('b', b'\x01\xff'), arr('i', b'\x01\x00\x00\x00'), arr('H', range(5)))
p(lambda: arr('d', ['a']))
p(lambda: arr('i', [1.5]))
p(lambda: arr('i', 'abc'))
p(lambda: arr('x'))
p(lambda: arr('i', b'abc'))

a = arr('i', [5, 1, 4, 1, 5, 9, 2, 6])
print(a[0], a[-1], a[2:5], a[::-1], a[100:])
a[1] = 100
a[2:4] = arr('i', [7, 7, 7])
del a[0]
del a[-2:]
print(a, len(a), sum(a), max(a), sorted(a), list(reversed(a)))
print(a.index(7), a.index(7, 2), a.count(7), 100 in a, 3 in a)
a.insert(1, -1)
a.insert(100, -2)
print(a.pop(), a.pop(0), a)
a.remove(7)
a.reverse()
print(a, a.tolist())
a.fromlist([1, 2])
a += arr('i', [3])
print(a + arr('i', [4]), a * 2, a)
p(lambda: a[100])
p(lambda: a.__setitem__(100, 1))
p(lambda: a['x'])
p(lambda: a.pop(100))
p(lambda: arr('i').pop())
p(lambda: a.remove(999))
p(lambda: a.index(999))
p(lambda: a + [1])
p(lambda: a.extend(arr('b', [1])))
p(lambda: a.tounicode())
p(lambda: a.fromlist((1,)))
print(a == arr('d', a), a == a.tolist(), a < arr('i', [1000]), arr('i', [1, 2]) >= arr('i', [1, 1]))
c = copy.copy(a)
c.append(1)
print(len(c) - len(a), copy.deepcopy(a) == a)
print(pickle.loads(pickle.dumps([arr('d', [1, 2]), arr('b', [-1])])))
print(array.typecodes, isinstance(a, array.array), a.typecode)
big = arr('q', range(20000))
print(sum(big), len(big.tobytes()), big[-1])
