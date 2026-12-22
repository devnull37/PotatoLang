import io
import os
import shutil


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


def tree(top):
    out = []
    for d, ds, fs in os.walk(top):
        out.append((d, sorted(ds), sorted(fs)))
    return sorted(out)


def write(path, text):
    with open(path, 'w') as f:
        f.write(text)


def read(path):
    with open(path) as f:
        return f.read()


base = 'lib_shutil_tmp'
os.makedirs(base + '/src/inner', exist_ok=True)
os.makedirs(base + '/out', exist_ok=True)
write(base + '/src/a.txt', 'alpha')
write(base + '/src/b.log', 'beta')
write(base + '/src/inner/c.txt', 'gamma')

p(lambda: shutil.copy(base + '/src/a.txt', base + '/out'))
p(lambda: shutil.copy(base + '/src/a.txt', base + '/out/a2.txt'))
p(lambda: shutil.copy2(base + '/src/b.log', base + '/out/b.log'))
p(lambda: shutil.copyfile(base + '/src/a.txt', base + '/out/a3.txt'))
p(lambda: read(base + '/out/a3.txt'))
p(lambda: shutil.copyfile(base + '/src/a.txt', base + '/src/a.txt'))
p(lambda: shutil.copy(base + '/src/a.txt', base + '/src'))
p(lambda: shutil.copyfile(base + '/none', base + '/x'))
p(lambda: shutil.copyfile(base + '/src/a.txt', base + '/out'))
p(lambda: shutil.copy(base + '/src/a.txt', base + '/nodir/a'))
p(lambda: issubclass(shutil.SameFileError, shutil.Error))
p(lambda: tree(base + '/out'))
p(lambda: shutil.copytree(base + '/src', base + '/copy'))
p(lambda: tree(base + '/copy'))
p(lambda: shutil.copytree(base + '/src', base + '/copy', dirs_exist_ok=True))
p(lambda: shutil.copytree(base + '/src', base + '/filtered', ignore=shutil.ignore_patterns('*.log', 'inn*')))
p(lambda: tree(base + '/filtered'))
try:
    shutil.copytree(base + '/src', base + '/copy')
except FileExistsError:
    print('exists')
try:
    shutil.copytree(base + '/absent', base + '/x')
except FileNotFoundError:
    print('missing source')
p(lambda: shutil.move(base + '/copy/a.txt', base + '/copy/moved.txt'))
p(lambda: shutil.move(base + '/copy/moved.txt', base + '/filtered'))
p(lambda: shutil.move(base + '/copy/b.log', base + '/filtered/'))
p(lambda: shutil.move(base + '/filtered', base + '/out'))
p(lambda: tree(base + '/out'))
p(lambda: shutil.move(base + '/copy', base + '/renamed'))
p(lambda: tree(base + '/renamed'))
write(base + '/a.txt', 'other')
write(base + '/out/dup', 'x')
p(lambda: shutil.move(base + '/a.txt', base + '/out'))
try:
    shutil.move(base + '/absent', base + '/x')
except FileNotFoundError:
    print('missing source')
p(lambda: shutil.move(base + '/renamed', base + '/renamed/inner'))
p(lambda: os.path.exists(base + '/copy'))

src, dst = io.StringIO('x' * 100000), io.StringIO()
shutil.copyfileobj(src, dst)
print(len(dst.getvalue()))
b = io.BytesIO()
shutil.copyfileobj(io.BytesIO(b'0123456789'), b, 3)
print(b.getvalue())
p(lambda: shutil.which('definitely-not-a-program'))
p(lambda: shutil.get_terminal_size())
p(lambda: shutil.get_terminal_size((100, 30)).columns)
p(lambda: tuple(shutil.get_terminal_size()))

p(lambda: shutil.rmtree(base + '/absent'))
p(lambda: shutil.rmtree(base + '/absent', ignore_errors=True))
p(lambda: shutil.rmtree(base + '/a.txt' if os.path.exists(base + '/a.txt') else base + '/out/dup'))
seen = []
shutil.rmtree(base + '/absent', onerror=lambda fn, path, info: seen.append((path, info[0].__name__)))
print(seen)
shutil.rmtree(base + '/out')
print(os.path.exists(base + '/out'), os.path.exists(base))
shutil.rmtree(base)
print(os.path.exists(base))
