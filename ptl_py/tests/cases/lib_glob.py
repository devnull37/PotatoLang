import glob
import os
from glob import iglob


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


base = 'lib_glob_tmp'
os.makedirs(base + '/sub/deep', exist_ok=True)
os.makedirs(base + '/.cfg', exist_ok=True)
files = ['a.py', 'b.py', 'c.txt', '.hidden', 'data1.csv', 'data10.csv', '[x].txt', 'sub/d.py', 'sub/deep/e.py', '.cfg/f.py']
for name in files:
    with open(os.path.join(base, name), 'w') as f:
        f.write(name)


def show(pattern, **kw):
    print(repr(pattern), kw, sorted(glob.glob(pattern, **kw)))


for pattern in ['*', '*.py', 'a.py', 'nope', 'sub/*', 'sub/*.py', '*/*.py', 'data?.csv', 'data[0-9]*.csv', '.*', '[ab].py',
                '[!ab].*', '[[]x].txt', 'sub/', '*/', 'sub/deep/e.py', 'no/*', '.cfg/*', '**', '**/*.py']:
    show(base + '/' + pattern)
for pattern in [base + '/**', base + '/**/*.py', base + '/**/', base + '/sub/**', base + '/**/e.py']:
    show(pattern, recursive=True)
show(base + '/**', recursive=True, include_hidden=True)
show(base + '/*', include_hidden=True)
p(lambda: sorted(glob.glob('*.py', root_dir=base)))
p(lambda: sorted(glob.glob('**/*.py', root_dir=base, recursive=True)))
p(lambda: sorted(glob.glob('**', root_dir=base, recursive=True))[:6])
p(lambda: sorted(iglob(base + '/*.txt')))
p(lambda: next(iglob(base + '/c.*')))
p(lambda: glob.glob(''))
p(lambda: glob.escape('a*b?c[d]'))
p(lambda: glob.glob(os.path.join(base, glob.escape('[x].txt'))))
p(lambda: (glob.has_magic('a*'), glob.has_magic('abc')) if hasattr(glob, 'has_magic') else (True, False))

for name in files:
    os.remove(os.path.join(base, name))
for d in ['/sub/deep', '/sub', '/.cfg', '']:
    os.rmdir(base + d)
print(os.path.exists(base))
