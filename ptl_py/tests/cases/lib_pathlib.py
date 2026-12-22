import os
import pathlib
from pathlib import Path, PurePath, PurePosixPath, PureWindowsPath


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


SAMPLES = ['', '.', '/', '//', '///x', '//a/b', 'a', 'a/b', 'a//b/./c/', '/a/b/c.tar.gz', '.bashrc', '..', '../x', 'a.', '..a.b',
           'x/.hidden.txt', 'sp ace/é.py', 'a/..', './a', 'a/b.c/d']
for s in SAMPLES:
    q = PurePosixPath(s)
    print(repr(s), repr(q), str(q), q.parts, repr(q.name), repr(q.stem), repr(q.suffix), q.suffixes, q.root, q.anchor,
          q.is_absolute(), repr(q.parent), len(q.parents), list(q.parents))
a = PurePosixPath('/srv/data/report.final.csv')
p(lambda: a.with_name('x.txt'))
p(lambda: a.with_stem('s'))
p(lambda: a.with_suffix('.md'))
p(lambda: a.with_suffix(''))
p(lambda: a.with_suffix('md'))
p(lambda: a.with_suffix('.'))
p(lambda: a.with_name(''))
p(lambda: a.with_name('a/b'))
p(lambda: a.with_stem(''))
p(lambda: PurePosixPath('.').with_name('a'))
p(lambda: PurePosixPath('/').with_suffix('.a'))
p(lambda: a.parents[0])
p(lambda: a.parents[-1])
p(lambda: a.parents[1:])
p(lambda: a.parents[9])
p(lambda: a.parents)
p(lambda: a.relative_to('/srv'))
p(lambda: a.relative_to(PurePosixPath('/srv/data')))
p(lambda: a.relative_to('/var'))
p(lambda: a.relative_to('/var/log', walk_up=True))
p(lambda: a.relative_to('rel', walk_up=True))
p(lambda: PurePosixPath('a/b').relative_to('c/..', walk_up=True))
p(lambda: a.is_relative_to('/srv'))
p(lambda: a.is_relative_to('srv'))
p(lambda: a.is_relative_to(a))
p(lambda: a.joinpath('x', 'y/z'))
p(lambda: a.joinpath('/etc'))
p(lambda: a / 'q' / PurePosixPath('r/s'))
p(lambda: 'top' / PurePosixPath('r'))
p(lambda: a / 3)
p(lambda: 3 / a)
p(lambda: PurePosixPath(3))
p(lambda: PurePosixPath(b'x'))
p(lambda: PurePath('a', '/b', 'c'))
p(lambda: PurePath('a', '', 'b'))
p(lambda: os.fspath(a))
p(lambda: a.as_posix())
p(lambda: a.as_uri())
p(lambda: PurePosixPath('/a b/é#').as_uri())
p(lambda: PurePosixPath('a').as_uri())
for pat in ['*.csv', 'data/*', 'srv/*/*.csv', '/srv/*', '/*.csv', 'report*', '*.CSV', 'r?port.[!x]*', '**', 'data/**', '']:
    p(lambda: (pat, a.match(pat)))
p(lambda: a.match('*.CSV', case_sensitive=False))
for pat in ['/srv/**', '/srv/**/*.csv', '**/*.csv', '*.csv', '/srv/*/report*', '/**', 'srv/**', '/srv/data/report.final.csv', '**']:
    p(lambda: (pat, a.full_match(pat)))
p(lambda: PurePosixPath('.').full_match(''))
p(lambda: PurePosixPath('a/b').full_match('a/**'))
paths = [PurePosixPath(x) for x in ['b', 'a/c', 'a', 'a.b', 'A', '/z']]
print(sorted(paths))
print(PurePosixPath('a') == PurePosixPath('a/'), PurePosixPath('a') == 'a', PurePosixPath('a') != PurePosixPath('b'))
print(len({PurePosixPath('a/b'), PurePosixPath('a//b'), Path('a/b')}), PurePosixPath('a') == Path('a'))
p(lambda: PurePosixPath('a') < 'b')
print({PurePosixPath('k'): 1}[Path('k')], isinstance(Path('a'), PurePath), isinstance(a, os.PathLike), type(Path('.')).__name__)
print(f'{a}|{a!r:>10}'[:60], str(a).upper(), os.path.basename(a), os.path.join(a, 'b'), os.path.splitext(a))

# Windows flavour
for s in ['c:\\Users\\a.txt', 'C:/x/y', 'c:rel', '\\\\srv\\share\\f', '//srv/share', 'a\\b', '\\top', '']:
    w = PureWindowsPath(s)
    print(repr(w), str(w), w.parts, w.drive, repr(w.root), w.name, w.is_absolute())
print(PureWindowsPath('C:/A') == PureWindowsPath('c:\\a'), PureWindowsPath('c:/x') / 'd:y', PureWindowsPath('c:/x') / '/y',
      PureWindowsPath('c:/x') / 'c:y', PureWindowsPath('a/B.TXT').match('*.txt'), PurePosixPath(PureWindowsPath('a\\b')))


# subclass
class MyPath(PurePosixPath):
    def shout(self):
        return str(self).upper()


m = MyPath('a') / 'b'
print(type(m).__name__, m.shout(), type(m.parent).__name__, m.with_suffix('.q').shout(), repr(m))

# concrete operations (relative names only)
root = Path('lib_pathlib_tmp')
print(root.exists(), root.is_dir())
root.mkdir()
p(lambda: root.mkdir())
p(lambda: root.mkdir(exist_ok=True))
p(lambda: (root / 'x' / 'y').mkdir())
p(lambda: (root / 'x' / 'y').mkdir(parents=True))
p(lambda: (root / 'x' / 'y').is_dir())
(root / 'empty').mkdir()
p(lambda: (root / 'a.txt').write_text('hello\nworld\n'))
p(lambda: (root / 'a.txt').read_text())
p(lambda: (root / 'b.bin').write_bytes(b'\x00\x01\x02'))
p(lambda: (root / 'b.bin').read_bytes())
p(lambda: (root / 'b.bin').stat().st_size)
p(lambda: (root / 'x' / 'c.py').write_text('print(1)'))
p(lambda: (root / 'x' / 'y' / 'd.py').write_text('é€', encoding='utf-8'))
p(lambda: (root / 'x' / 'y' / 'd.py').read_text(encoding='utf-8'))
p(lambda: (root / '.hidden').touch())
p(lambda: (root / '.hidden').touch())
p(lambda: (root / '.hidden').touch(exist_ok=False))
p(lambda: (root / 'no' / 'f').write_text('x'))
p(lambda: (root / 'a.txt' / 'f').write_text('x'))
p(lambda: (root / 'a.txt').write_text(5))
p(lambda: (root / 'nope').read_text())
p(lambda: (root / 'x').read_text())
p(lambda: (root / 'nope').stat())
p(lambda: (root / 'nope').iterdir())
p(lambda: (root / 'a.txt').iterdir())
p(lambda: (root / 'a.txt').mkdir())
p(lambda: (root / 'a.txt').mkdir(exist_ok=True))
p(lambda: (root / 'a.txt' / 'sub').mkdir(parents=True))
with (root / 'a.txt').open() as f:
    print([line.rstrip() for line in f])
with (root / 'a.txt').open('a') as f:
    f.write('more\n')
with open(root / 'a.txt') as f:
    print(f.read().split())
p(lambda: sorted(root.iterdir()))
for pattern in ['*', '*.txt', '*.py', '**', '**/*', '**/*.py', 'x/*', '*/', '**/', 'x', 'nothing', 'x/c.py', '.*', '*/*.py',
                '[ab].*', '?.txt', 'a.txt/', '**/y/*']:
    p(lambda: (pattern, sorted(str(q) for q in root.glob(pattern))))
p(lambda: sorted(root.rglob('*.py')))
p(lambda: sorted(root.rglob('y')))
p(lambda: sorted(Path().glob('lib_pathlib_tmp/*.txt')))
p(lambda: root.glob(''))
p(lambda: root.glob('/abs'))
p(lambda: sorted((str(d), sorted(ds), sorted(fs)) for d, ds, fs in root.walk()))
p(lambda: [str(d) for d, ds, fs in (root / 'x').walk(top_down=False)])
p(lambda: list((root / 'nope').walk()))
print((root / 'a.txt').is_file(), (root / 'x').is_file(), (root / 'a.txt').is_symlink(), (root / 'nope').exists())
p(lambda: Path.cwd().is_absolute())
p(lambda: (root / 'a.txt').absolute().is_absolute())
p(lambda: (root / 'x' / '..' / 'a.txt').resolve().relative_to(Path.cwd().resolve()))
try:
    (root / 'nope').resolve(strict=True)
except FileNotFoundError:
    print('strict: missing')
p(lambda: Path('~/q').expanduser().name)
p(lambda: Path.home().is_absolute())
p(lambda: (root / 'a.txt').samefile(root / 'x' / '..' / 'a.txt'))
p(lambda: (root / 'a.txt').rename(root / 'r.txt'))
p(lambda: (root / 'r.txt').replace(root / 'b.bin'))
p(lambda: (root / 'b.bin').read_text())
p(lambda: (root / 'b.bin').rename(root / 'b.bin'))
p(lambda: (root / 'b.bin').exists())
p(lambda: (root / 'nope').rename(root / 'z'))
p(lambda: (root / 'x').rename(root / 'moved'))
p(lambda: sorted(root.rglob('*.py')))
p(lambda: (root / 'nope').unlink())
p(lambda: (root / 'nope').unlink(missing_ok=True))
p(lambda: (root / 'moved').unlink())
p(lambda: (root / 'moved').rmdir())
p(lambda: (root / 'b.bin').rmdir())
p(lambda: (root / 'empty').rmdir())
p(lambda: (root / 'empty').exists())

for d, ds, fs in root.walk(top_down=False):
    for name in fs:
        (d / name).unlink()
    for name in ds:
        (d / name).rmdir()
root.rmdir()
print(root.exists())
p(lambda: pathlib.WindowsPath('a'))
