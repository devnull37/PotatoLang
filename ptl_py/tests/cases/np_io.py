import io
import os

import numpy as np

a = np.arange(12).reshape(3, 4)
b = np.linspace(0, 1, 5)
c = np.array([True, False, True])
s = np.array(['ab', 'cde'])
z = np.array([1 + 2j, -3.5j])
u = np.arange(6, dtype=np.uint8).reshape(2, 3)
for arr in (a, b, c, s, z, u, np.float32([1.5, 2.5]), np.zeros((0, 3)), np.array(7)):
    buf = io.BytesIO()
    np.save(buf, arr)
    raw = buf.getvalue()
    buf.seek(0)
    back = np.load(buf)
    print(len(raw), raw[:10], raw[10:70].decode().rstrip(), back.dtype, back.shape, np.array_equal(back, arr))
    print(arr.tobytes()[:24].hex(), len(arr.tobytes()))
print(a.T.tobytes() == a.T.copy().tobytes(), a.tobytes('F')[:32].hex())
print(np.frombuffer(a.tobytes(), dtype=np.int64)[:5])
print(np.frombuffer(b'\x01\x02\x03\x04\x05\x06', dtype=np.uint8), np.frombuffer(b'\x01\x02\x03\x04\x05\x06', dtype=np.int16, offset=2))
print(np.frombuffer(b'\x00\x00\xc0?\x00\x00 @', dtype='<f4'), np.frombuffer(bytes(16)), np.frombuffer(bytes(range(8)), dtype=np.uint32, count=1))
for bad in (lambda: np.frombuffer(b'abc', dtype=np.int16), lambda: np.frombuffer(b'ab', dtype=np.uint8, offset=3), lambda: np.frombuffer(b'ab', dtype=np.uint8, count=5)):
    try:
        bad()
    except ValueError as e:
        print(e)

np.save('arr', a)
print(os.path.exists('arr.npy'), np.load('arr.npy')[1])
np.savez('many.npz', a, second=b)
with np.load('many.npz') as data:
    print(sorted(data.files), data['arr_0'].sum(), data['second'], 'second' in data, len(data))
np.savez_compressed('small', x=a, y=s)
data = np.load('small.npz')
print(sorted(data.keys()), data['x'].shape, data['y'])
for name in ('arr.npy', 'many.npz', 'small.npz'):
    os.remove(name)

out = io.StringIO()
np.savetxt(out, a, fmt='%d', delimiter=',')
print(out.getvalue())
out = io.StringIO()
np.savetxt(out, b)
print(out.getvalue())
out = io.StringIO()
np.savetxt(out, np.array([[1.5, -2.25], [3.0, 4.0]]), fmt=['%.2f', '%.1e'], delimiter=' | ', header='one two\nmore', footer='end', comments='% ')
print(out.getvalue())
np.savetxt('t.csv', a, fmt='%.3f', delimiter=',', header='a,b,c,d', comments='')
print(open('t.csv').read())
print(np.loadtxt('t.csv', delimiter=',', skiprows=1))
x, y = np.loadtxt('t.csv', delimiter=',', skiprows=1, usecols=(0, 2), unpack=True)
print(x, y)
os.remove('t.csv')
print(np.loadtxt(io.StringIO('1 2\n# skip\n\n3 4 # tail\n'), dtype=int))
print(np.loadtxt(io.StringIO('1,2,3'), delimiter=','), np.loadtxt(['5']), np.loadtxt(['1', '2'], ndmin=2).shape)
print(np.loadtxt(io.StringIO('a 1\nbb 2'), dtype=str))
print(np.loadtxt(['1;2', '3;4'], delimiter=';', converters={1: lambda v: float(v) * 10}))
for bad in (['1 2', '3'], ['1 x']):
    try:
        np.loadtxt(bad)
    except ValueError as e:
        print(e)

print(np.genfromtxt(io.StringIO('1,,3\n4,5,nan\n7,abc,9'), delimiter=','))
print(np.genfromtxt(io.StringIO('h1,h2\n1,2\n3,'), delimiter=',', skip_header=1, dtype=int))
print(np.genfromtxt(io.StringIO('1 2\n3 4\n5 6'), skip_footer=1, filling_values=0))
print(np.genfromtxt(['1,NA', '2,3'], delimiter=',', missing_values='NA', filling_values=-1.0))
print(np.genfromtxt(['1,2.5', '2,3.5'], delimiter=',', dtype=None).sum(axis=0) if False else 'skip')
try:
    np.genfromtxt(['1,2', '3'], delimiter=',')
except ValueError as e:
    print(e)
