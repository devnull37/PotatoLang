import csv
import gzip
import io
import json
import os
import shutil


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


data = b'gzip me please, gzip me again\n' * 3
c = gzip.compress(data, mtime=0)
print(c.hex())
print(gzip.decompress(c) == data, gzip.compress(b'a', compresslevel=1, mtime=5).hex())
print(gzip.decompress(c + gzip.compress(b'second', mtime=0))[-12:])
print(len(gzip.compress(data)) == len(c), gzip.decompress(gzip.compress(b'')))

buf = io.BytesIO()
with gzip.GzipFile(fileobj=buf, mode='wb', mtime=0) as f:
    print(f.write(b'x' * 10), f.write(b'\ny\n'))
print(buf.getvalue().hex())
buf.seek(0)
with gzip.GzipFile(fileobj=buf, mode='rb') as f:
    print(f.read(3), f.readline(), f.read(), f.read(), f.mtime)

with gzip.open('lib_gzip_tmp.gz', 'wb') as f:
    f.write(b'line 1\nline 2\n')
with gzip.open('lib_gzip_tmp.gz') as f:
    print(list(f))
with gzip.open('lib_gzip_tmp.gz', 'ab') as f:
    f.write(b'line 3\n')
with gzip.open('lib_gzip_tmp.gz', 'rb') as f:
    print(f.readlines())
with gzip.open('lib_gzip_tmp.gz', 'wt', encoding='utf-8') as f:
    f.write('héllo\n')
    print('printed', 1, file=f)
with gzip.open('lib_gzip_tmp.gz', 'rt', encoding='utf-8') as f:
    for line in f:
        print(line.rstrip())
with gzip.open('lib_gzip_tmp.gz', 'rt') as f:
    print(repr(f.readline()), repr(f.read()))
with gzip.open('lib_gzip_tmp.gz', 'wt', newline='') as f:
    w = csv.writer(f)
    w.writerow(['a', 'b'])
    w.writerows([[1, 2], [3, 4]])
with gzip.open('lib_gzip_tmp.gz', 'rt', newline='') as f:
    print(list(csv.reader(f)))
with gzip.open('lib_gzip_tmp.gz', 'wt') as f:
    json.dump({'k': [1, 2]}, f)
with gzip.open('lib_gzip_tmp.gz', 'rt') as f:
    print(json.load(f))
with open('lib_gzip_tmp.gz', 'rb') as f:
    print(f.read()[:4].hex())
with open('lib_gzip_tmp.txt', 'wb') as f:
    f.write(data)
with open('lib_gzip_tmp.txt', 'rb') as src, gzip.open('lib_gzip_tmp.gz', 'wb') as dst:
    shutil.copyfileobj(src, dst)
with gzip.open('lib_gzip_tmp.gz') as f:
    print(f.read() == data)
os.remove('lib_gzip_tmp.gz')
os.remove('lib_gzip_tmp.txt')

p(lambda: gzip.decompress(b'nope'))
p(lambda: gzip.decompress(c[:-3]))
p(lambda: gzip.decompress(c[:-8] + b'\0' * 8))
p(lambda: gzip.open('x', 'rt', encoding='utf-8') if False else gzip.open('x', 'rb', encoding='utf-8'))
print(issubclass(gzip.BadGzipFile, OSError))
