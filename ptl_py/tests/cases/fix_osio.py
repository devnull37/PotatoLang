import binascii
import os
import sys
import tempfile
import _thread

for data in (b'abc', b'zz', b'0aFF'):
    try:
        print(binascii.unhexlify(data))
    except ValueError as e:
        print(type(e).__name__, e)

print([n for n in ('close', 'fdopen', 'write') if not hasattr(os, n)])
fd, path = tempfile.mkstemp(suffix='.txt')
print(os.write(fd, b'one\n'))
with os.fdopen(fd, 'a') as f:
    f.write('two\n')
print(open(path).read().split())
os.remove(path)
fd, path = tempfile.mkstemp()
os.close(fd)
try:
    os.close(fd)
except OSError as e:
    print(e.errno)
os.remove(path)

open('eb_r', 'w').close()
os.rename('eb_r', 'eb_r')
print(os.path.exists('eb_r'))
os.remove('eb_r')

os.mkdir('eb_d')
open('eb_d/a', 'w').close()
try:
    os.rmdir('eb_d')
except OSError as e:
    print(e.errno, type(e).__name__)
os.remove('eb_d/a')
os.rmdir('eb_d')
print(os.path.exists('eb_d'))

sys.stdout.flush()
print(sys.stdout.buffer.write(b'raw\n'))
sys.stdout.buffer.flush()
print(sys.version_info[:2], sys.version_info >= (3, 8), sys.thread_info is not None)
print(_thread.get_ident() > 0)
print(os.urandom(8) == os.urandom(8), len(os.urandom(5)))

e = UnicodeDecodeError('x', b'ab', 0, 1, 'why')
print(e)
print(e.start, e.end, e.reason, e.encoding, e.object)
print(UnicodeEncodeError('y', 'héllo', 1, 2, 'no'))
print(UnicodeEncodeError('y', 'héllo', 1, 4, 'no'))
print(repr(e))
for data in (b'\xe2\x82', b'\xe2\x28\xa1', b'ab\xff', b'\xe2\x82\x28'):
    try:
        data.decode('utf-8')
    except UnicodeDecodeError as e:
        print(e, '|', e.start, e.end, e.reason, isinstance(e, ValueError))
for text, codec in (('aébc', 'ascii'), ('ééz', 'ascii'), ('a€', 'latin-1')):
    try:
        text.encode(codec)
    except UnicodeEncodeError as e:
        print(e, '|', e.start, e.end, e.object == text)
try:
    b'\x80abc'.decode('ascii')
except UnicodeError as e:
    print(type(e).__name__, e)

# opening a directory, read1, readinto, seek names, closed files
os.mkdir('adir')
for mode in ('r', 'w', 'ab'):
    try:
        open('adir', mode)
    except OSError as e:
        print(type(e).__name__, e.errno, e.strerror, e.filename)
with open('r1.bin', 'wb') as f:
    f.write(b'0123456789')
with open('r1.bin', 'rb') as f:
    f.seek(-4, os.SEEK_END)
    print(f.read1(2), f.tell())
    buf = bytearray(5)
    print(f.readinto(buf), buf, f.readinto(memoryview(buf)[1:]))
    print(f.seek(1, os.SEEK_SET), f.seek(1, os.SEEK_CUR), f.read1())
import io
for obj in (io.StringIO('x'), io.BytesIO(b'x'), open('r1.bin')):
    obj.close()
    try:
        obj.read()
    except ValueError as e:
        print(e)
import pprint
pprint.pprint(bytes(range(70)), width=40)
pprint.pprint([b'ab' * 30, bytearray(b'z' * 50)], width=36)
import xml.etree.ElementTree as ET
el = ET.Element('a', {'k': '1'})
print(el.keys(), el.items())
