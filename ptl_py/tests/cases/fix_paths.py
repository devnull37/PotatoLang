# absolute paths, os.chdir and sys.path inside the program's own directory
import glob
import os
import shutil
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
start = os.getcwd()
print(start.startswith('/'), os.path.isdir(start), os.path.abspath('q') == os.path.join(start, 'q'))
top = os.path.abspath(tempfile.mkdtemp())
os.chdir(top)
here = os.getcwd()
print(os.path.basename(here) == os.path.basename(top), os.listdir('.'))
with open(os.path.join(here, 'a.txt'), 'w') as f:
    f.write('hello')
print(os.path.exists(os.path.join(here, 'a.txt')), open('a.txt').read(), Path('a.txt').resolve().read_text())
os.makedirs(os.path.join(here, 'lib', 'deep'))
os.chdir('lib')
print(os.path.basename(os.getcwd()), os.listdir(), open('../a.txt').read())
(Path.cwd() / 'greet.py').write_text('def hi(n): return "hi " + n\n')
sys.path.insert(0, os.getcwd())
import greet
print(greet.hi('you'))
os.rename(os.path.join(here, 'a.txt'), 'b.txt')
print(sorted(os.listdir(here)), sorted(p.name for p in Path(here).rglob('*.txt')), len(glob.glob(here + '/lib/*.txt')))
for bad in ('nope', 'b.txt'):
    try: os.chdir(bad)
    except OSError as e: print(type(e).__name__, e)
try: open(os.path.join(here, 'missing.txt'))
except FileNotFoundError as e: print(e.errno, e.strerror, e.filename == os.path.join(here, 'missing.txt'))
for bad in ('',):
    try: open(bad)
    except FileNotFoundError as e: print(e)
os.remove(os.path.join(here, 'lib', 'b.txt'))
print(os.path.exists('b.txt'), [os.path.relpath(r, here) for r, d, f in os.walk(here)])
os.chdir(start)
print(os.getcwd() == start)
shutil.rmtree(top)
print(os.path.exists(top))
