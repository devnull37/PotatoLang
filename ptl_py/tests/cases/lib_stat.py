import os
import os.path
import posixpath
import stat

for m in (0, 0o100644, 0o040755, 0o120777, 0o104755, 0o102750, 0o041777, 0o041666, 0o010600, 0o140000, 0o020620, 0o060660, 0o106001, 0o170000, 0o644):
    print(oct(m), stat.filemode(m), stat.S_IMODE(m), oct(stat.S_IFMT(m)), [n for n in ('REG', 'DIR', 'LNK', 'FIFO', 'SOCK', 'CHR', 'BLK') if getattr(stat, 'S_IS' + n)(m)])
print(sorted((n, getattr(stat, n)) for n in dir(stat) if n.startswith(('S_I', 'ST_', 'UF_', 'SF_')) and isinstance(getattr(stat, n), int) and n not in ('SF_DATALESS', 'SF_FIRMLINK', 'SF_MNTBASE', 'SF_RESTRICTED', 'SF_SUPPORTED', 'SF_SYNTHETIC')))

os.makedirs('statdir/sub', exist_ok=True)
with open('statdir/a.txt', 'w') as f:
    f.write('hello world\n')
st = os.stat('statdir/a.txt')
print(stat.S_ISREG(st.st_mode), stat.S_ISDIR(st.st_mode), st.st_size, st[stat.ST_SIZE], len(st), type(st).__name__)
mode, ino, dev, nlink, uid, gid, size, atime, mtime, ctime = st
print(size, nlink, isinstance(mtime, float), repr(st).startswith('os.stat_result(st_mode='))
print(stat.S_ISDIR(os.stat('statdir').st_mode), stat.S_ISDIR(os.lstat('statdir/sub').st_mode) if hasattr(os, 'lstat') else True)
print(os.path.samestat(os.stat('statdir/a.txt'), os.stat('./statdir/a.txt')), os.path.samestat(os.stat('statdir/a.txt'), os.stat('statdir')))

print(posixpath is os.path, os.path.__name__, posixpath.__name__)
from posixpath import join, splitext, normpath, relpath, splitroot, commonpath
print(join('a', 'b', '/c', 'd'), splitext('.bashrc'), splitext('a.tar.gz'), normpath('a//b/../c/./d/..'))
print(relpath('/a/b/c', '/a/d'), commonpath(['/usr/lib', '/usr/local/lib']), posixpath.commonprefix(['abc', 'abd']))
for p in ('', 'a/b', '/a', '//a/b', '///a'):
    print(repr(p), splitroot(p), posixpath.splitdrive(p), posixpath.normcase(p), posixpath.isabs(p), posixpath.split(p))
print(posixpath.sep, posixpath.extsep, posixpath.pardir, posixpath.curdir, posixpath.altsep, posixpath.pathsep, posixpath.devnull, posixpath.defpath)
print(posixpath.ismount('/'), posixpath.ismount('statdir'), posixpath.isjunction('statdir'), posixpath.lexists('statdir/a.txt'))
os.remove('statdir/a.txt')
os.rmdir('statdir/sub')
os.rmdir('statdir')

print(os.fsdecode(b'a/b'), os.fsencode('a/b'), os.fsdecode('x'), os.fsencode(b'y'))
