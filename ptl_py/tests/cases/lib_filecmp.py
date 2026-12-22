import filecmp
import os
import shutil

for d in ('fc_l/sub', 'fc_l/onlyl', 'fc_r/sub/deep', 'fc_l/sub/deep', 'fc_r/funny', 'fc_r/__pycache__'):
    os.makedirs(d, exist_ok=True)


def put(path, text):
    with open(path, 'w') as f:
        f.write(text)


put('fc_l/same', 'x\n')
put('fc_r/same', 'x\n')
put('fc_l/diff', 'a\n')
put('fc_r/diff', 'bbb\n')
put('fc_l/funny', 'x')
put('fc_l/z', 'x')
put('fc_r/a', 'x')
put('fc_l/sub/s', '1')
put('fc_r/sub/s', '22')
put('fc_l/sub/deep/d', 'same')
put('fc_r/sub/deep/d', 'same')

print(filecmp.DEFAULT_IGNORES)
print(filecmp.cmp('fc_l/same', 'fc_r/same'), filecmp.cmp('fc_l/diff', 'fc_r/diff'), filecmp.cmp('fc_l/same', 'fc_r/same', shallow=False), filecmp.cmp('fc_l', 'fc_r'))
print(filecmp.cmpfiles('fc_l', 'fc_r', ['same', 'diff', 'nope'], shallow=False))
d = filecmp.dircmp('fc_l', 'fc_r')
d.report()
print('---')
d.report_partial_closure()
print('---')
d.report_full_closure()
print(d.left_list, d.right_list, d.common)
print(d.left_only, d.right_only, d.common_dirs, d.common_files, d.common_funny)
print(d.same_files, d.diff_files, d.funny_files, sorted(d.subdirs))
e = filecmp.dircmp('fc_l', 'fc_r', ignore=['z', 'a'])
print(e.left_only, e.right_only)
filecmp.clear_cache()
try:
    filecmp.cmp('fc_l/same', 'fc_l/missing')
except FileNotFoundError as err:
    print('missing', err.filename)
shutil.rmtree('fc_l')
shutil.rmtree('fc_r')
