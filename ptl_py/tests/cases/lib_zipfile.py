import io
import os
import shutil
import zipfile
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED, ZIP_STORED


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


buf = io.BytesIO()
with ZipFile(buf, 'w') as z:
    z.writestr('a.txt', 'alpha')
    z.writestr('dir/b.txt', b'beta ' * 40, compress_type=ZIP_DEFLATED)
    z.writestr('dir/', '')
    info = ZipInfo('fixed.bin', date_time=(2001, 2, 3, 4, 5, 6))
    info.external_attr = 0o644 << 16
    z.writestr(info, b'\0\1\2')
    z.writestr('é.txt', 'unicode name')
    print(z.namelist())
print(len(buf.getvalue()) > 100, buf.getvalue()[:4])
with ZipFile(buf) as z:
    print(z.namelist(), z.testzip())
    for i in z.infolist():
        print(i.filename, i.file_size, i.compress_size, i.compress_type, i.CRC, i.is_dir(), i.external_attr)
    print(z.read('a.txt'), z.read('dir/b.txt')[:12], z.read('é.txt'))
    print(z.getinfo('fixed.bin').date_time, z.getinfo('fixed.bin'))
    print(repr(z.getinfo('dir/b.txt')))
    print(repr(z.getinfo('dir/')))
    with z.open('a.txt') as f:
        print(f.read())
    p(lambda: z.read('missing'))
    p(lambda: z.getinfo('missing'))
    p(lambda: z.writestr('x', 'y'))
p(lambda: z.read('a.txt'))
print(zipfile.is_zipfile(buf))

# an archive with known bytes
one = io.BytesIO()
with ZipFile(one, 'w', compression=ZIP_DEFLATED) as z:
    i = ZipInfo('h.txt', (2000, 1, 1, 0, 0, 0))
    i.compress_type = ZIP_DEFLATED
    z.writestr(i, 'hello hello hello')
    z.comment = b'note'
print(len(one.getvalue()), one.getvalue()[-30:])
print(ZipFile(one).comment)

os.makedirs('lib_zip_tmp/src/sub', exist_ok=True)
for name, text in [('src/one.txt', 'one\n' * 10), ('src/sub/two.txt', 'two')]:
    with open('lib_zip_tmp/' + name, 'w') as f:
        f.write(text)
with zipfile.ZipFile('lib_zip_tmp/out.zip', 'w', zipfile.ZIP_DEFLATED) as z:
    for root, dirs, files in os.walk('lib_zip_tmp/src'):
        dirs.sort()
        for name in sorted(files):
            full = os.path.join(root, name)
            z.write(full, os.path.relpath(full, 'lib_zip_tmp/src'))
    z.write('lib_zip_tmp/src/one.txt', arcname='renamed.txt', compress_type=ZIP_STORED)
with zipfile.ZipFile('lib_zip_tmp/out.zip', 'a') as z:
    z.writestr('added.txt', 'later')
    with z.open('streamed.txt', 'w') as f:
        f.write(b'part1 ')
        f.write(b'part2')
with zipfile.ZipFile('lib_zip_tmp/out.zip') as z:
    print(z.namelist())
    print([z.read(n)[:8] for n in z.namelist()])
    z.extractall('lib_zip_tmp/unpacked')
    target = z.extract('added.txt', 'lib_zip_tmp/single')
    print(target.endswith('added.txt'))
for root, dirs, files in sorted(os.walk('lib_zip_tmp/unpacked')):
    print(root, sorted(files))
with open('lib_zip_tmp/unpacked/sub/two.txt') as f:
    print(f.read())
p(lambda: zipfile.is_zipfile('lib_zip_tmp/out.zip'))
p(lambda: zipfile.is_zipfile('lib_zip_tmp/src/one.txt'))
p(lambda: zipfile.is_zipfile('lib_zip_tmp/nope'))
p(lambda: ZipFile('lib_zip_tmp/src/one.txt'))
p(lambda: ZipFile('lib_zip_tmp/nope.zip'))
p(lambda: ZipFile(io.BytesIO(), 'q'))
p(lambda: ZipFile('lib_zip_tmp/out.zip', 'x'))

archive = shutil.make_archive('lib_zip_tmp/made', 'zip', 'lib_zip_tmp/src')
print(os.path.basename(archive))
with ZipFile(archive) as z:
    print(sorted(z.namelist()))
shutil.unpack_archive(archive, 'lib_zip_tmp/again')
print(sorted(os.listdir('lib_zip_tmp/again')))
shutil.rmtree('lib_zip_tmp')
print(issubclass(zipfile.BadZipFile, Exception), zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
