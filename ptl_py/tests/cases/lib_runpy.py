import os
import pkgutil
import runpy
import shutil
import sys

os.makedirs('rp_dir/pkg/sub', exist_ok=True)
os.makedirs('rp_dir/plain', exist_ok=True)
os.makedirs('rp_pkg/sub', exist_ok=True)


def put(path, text, root='rp_dir/'):
    with open(root + path, 'w') as f:
        f.write(text)


put('script.py', 'import sys\nvalue = base * 2 if "base" in globals() else 1\nprint("running", __name__, value, sys.argv[0].endswith("script.py"))\n')
put('pkg/__init__.py', 'kind = "package"\n')
put('pkg/mod.py', 'print("in mod", __name__, __package__)\nanswer = 42\n')
put('pkg/__main__.py', 'print("main of pkg", __name__, __package__)\n')
put('pkg/sub/__init__.py', '')
put('pkg/sub/deep.py', 'x = 1\n')
put('pkg/data.txt', 'data here')
put('plain/notmodule.txt', '')
put('zeta.py', '')

sys.path.insert(0, os.getcwd())
argv0 = sys.argv[0]
ns = runpy.run_path('rp_dir/script.py')
print(ns['value'], ns['__name__'], ns['__file__'].endswith('script.py'), sys.argv[0] == argv0)
ns = runpy.run_path('rp_dir/script.py', init_globals={'base': 21}, run_name='__main__')
print(ns['value'], ns['__name__'])
put('rp_pkg/__init__.py', 'kind = "package"\n', '')
put('rp_pkg/mod.py', 'print("in mod", __name__, __package__)\nanswer = 42\n', '')
put('rp_pkg/__main__.py', 'print("main of pkg", __name__, __package__)\n', '')
put('rp_pkg/sub/__init__.py', '', '')
put('rp_pkg/sub/deep.py', 'x = 1\n', '')
put('rp_pkg/data.txt', 'data here', '')
ns = runpy.run_module('rp_pkg.mod')
print(ns['answer'], ns['__name__'])
runpy.run_module('rp_pkg', run_name='__main__')
try:
    runpy.run_module('nothing_here')
except ImportError as e:
    print('ImportError', e)

for info in pkgutil.iter_modules(['rp_dir']):
    print(info.name, info.ispkg)
for info in pkgutil.walk_packages(['rp_pkg'], prefix='rp_pkg.'):
    print(info.name, info.ispkg, type(info.module_finder).__name__)
print([i.name for i in pkgutil.iter_modules(['rp_dir/pkg'], 'p.')])
print(pkgutil.get_data('rp_pkg', 'data.txt'))
print(pkgutil.resolve_name('rp_pkg.mod:answer'), pkgutil.resolve_name('rp_pkg.sub.deep.x'))
shutil.rmtree('rp_dir')
shutil.rmtree('rp_pkg')
