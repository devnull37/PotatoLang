import os
import tempfile


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


d = tempfile.mkdtemp(prefix='lib_tempfile_', suffix='_d')
print(os.path.isdir(d), os.path.basename(d).startswith('lib_tempfile_'), d.endswith('_d'), len(os.path.basename(d)) == 23)
d2 = tempfile.mkdtemp(dir=d)
print(os.path.dirname(d2) == d, os.path.basename(d2).startswith('tmp'), d2 != d)

fd, path = tempfile.mkstemp(suffix='.txt', dir=d)
print(os.path.isfile(path), path.endswith('.txt'), isinstance(fd, int))
with os.fdopen(fd, 'w') as f:
    f.write('via fd\n')
with open(path) as f:
    print(f.read().strip())
fd, path2 = tempfile.mkstemp(dir=d)
os.write(fd, b'raw bytes')
os.close(fd)
with open(path2, 'rb') as f:
    print(f.read())
p(lambda: os.close(fd))

with tempfile.NamedTemporaryFile('w', delete=False, suffix='.csv', dir=d) as f:
    f.write('a,b\n1,2\n')
    name = f.name
print(os.path.exists(name), name.endswith('.csv'))
with open(name) as g:
    print(g.read().split())
os.remove(name)

with tempfile.NamedTemporaryFile(mode='w+', dir=d) as f:
    f.write('line one\nline two\n')
    f.flush()
    f.seek(0)
    print([x.strip() for x in f])
    f.seek(0)
    print(f.read().count('line'))
    with open(f.name) as g:
        print(g.readline().strip())
    name = f.name
print(os.path.exists(name))

with tempfile.NamedTemporaryFile(dir=d) as f:
    f.write(b'binary')
    f.seek(0)
    print(f.read())

with tempfile.TemporaryFile('w+') as f:
    f.write('abc\ndef\n')
    f.seek(0)
    print(f.readlines())
with tempfile.TemporaryFile() as f:
    f.write(b'\x01\x02')
    f.seek(0)
    print(f.read())
with tempfile.SpooledTemporaryFile(max_size=10, mode='w+') as f:
    f.write('12345')
    print(f.tell())
    f.write('6789012345')
    f.seek(0)
    print(f.read())

with tempfile.TemporaryDirectory(prefix='lib_tempfile_') as name:
    with open(os.path.join(name, 'x.txt'), 'w') as f:
        f.write('x')
    os.makedirs(os.path.join(name, 'y/z'))
    print(sorted(os.listdir(name)))
print(os.path.exists(name))
td = tempfile.TemporaryDirectory()
print(os.path.isdir(td.name), repr(td).startswith('<TemporaryDirectory '))
td.cleanup()
td.cleanup()
print(os.path.exists(td.name))
print(tempfile.gettempprefix(), isinstance(tempfile.gettempdir(), str))
try:
    tempfile.mkdtemp(dir='lib_tempfile_nope')
except FileNotFoundError:
    print('no such dir')

os.remove(path)
os.remove(path2)
os.rmdir(d2)
os.rmdir(d)
print(os.path.exists(d))
