"""Compare files and directories."""
import os
import stat

__all__ = ['clear_cache', 'cmp', 'dircmp', 'cmpfiles', 'DEFAULT_IGNORES']

DEFAULT_IGNORES = ['RCS', 'CVS', 'tags', '.git', '.hg', '.bzr', '_darcs', '__pycache__']
BUFSIZE = 8 * 1024


def clear_cache():
    pass


def cmp(f1, f2, shallow=True):
    """True if the two files hold the same bytes (file times carry no information here)."""
    s1, s2 = os.stat(f1), os.stat(f2)
    if not stat.S_ISREG(s1.st_mode) or not stat.S_ISREG(s2.st_mode) or s1.st_size != s2.st_size:
        return False
    with open(f1, 'rb') as a, open(f2, 'rb') as b:
        return a.read() == b.read()


def cmpfiles(a, b, common, shallow=True):
    same, different, errors = [], [], []
    for name in common:
        try:
            equal = cmp(os.path.join(a, name), os.path.join(b, name), shallow)
        except OSError:
            errors.append(name)
        else:
            (same if equal else different).append(name)
    return same, different, errors


def _kind(path):
    try:
        return stat.S_IFMT(os.stat(path).st_mode)
    except (OSError, ValueError):
        return None


class dircmp:
    """Compare two directory trees; attributes are computed when first read."""
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, a, b, ignore=None, hide=None, *, shallow=True):
        self.left, self.right = a, b
        self.hide = [os.curdir, os.pardir] if hide is None else hide
        self.ignore = DEFAULT_IGNORES if ignore is None else ignore
        self.shallow = shallow

    def _list(self, path):
        skip = self.hide + self.ignore
        return sorted(n for n in os.listdir(path) if n not in skip)

    def phase0(self):
        self.left_list, self.right_list = self._list(self.left), self._list(self.right)

    def phase1(self):
        left, right = set(self.left_list), set(self.right_list)
        self.common = [n for n in self.left_list if n in right]
        self.left_only = [n for n in self.left_list if n not in right]
        self.right_only = [n for n in self.right_list if n not in left]

    def phase2(self):
        self.common_dirs, self.common_files, self.common_funny = [], [], []
        for name in self.common:
            a, b = _kind(os.path.join(self.left, name)), _kind(os.path.join(self.right, name))
            if a is None or a != b:
                self.common_funny.append(name)
            elif a == stat.S_IFDIR:
                self.common_dirs.append(name)
            elif a == stat.S_IFREG:
                self.common_files.append(name)
            else:
                self.common_funny.append(name)

    def phase3(self):
        self.same_files, self.diff_files, self.funny_files = cmpfiles(self.left, self.right, self.common_files, self.shallow)

    def phase4(self):
        self.subdirs = {n: type(self)(os.path.join(self.left, n), os.path.join(self.right, n), self.ignore, self.hide, shallow=self.shallow)
                        for n in self.common_dirs}

    def phase4_closure(self):
        self.phase4()
        for sub in self.subdirs.values():
            sub.phase4_closure()

    def report(self):
        print('diff', self.left, self.right)
        for title, names in ((f'Only in {self.left} :', self.left_only), (f'Only in {self.right} :', self.right_only),
                             ('Identical files :', self.same_files), ('Differing files :', self.diff_files),
                             ('Trouble with common files :', self.funny_files), ('Common subdirectories :', self.common_dirs),
                             ('Common funny cases :', self.common_funny)):
            if names:
                names.sort()
                print(title, names)

    def report_partial_closure(self):
        self.report()
        for sub in self.subdirs.values():
            print()
            sub.report()

    def report_full_closure(self):
        self.report()
        for sub in self.subdirs.values():
            print()
            sub.report_full_closure()

    methodmap = {'subdirs': phase4, 'same_files': phase3, 'diff_files': phase3, 'funny_files': phase3, 'common_dirs': phase2,
                 'common_files': phase2, 'common_funny': phase2, 'common': phase1, 'left_only': phase1, 'right_only': phase1,
                 'left_list': phase0, 'right_list': phase0}

    def __getattr__(self, name):
        if name not in self.methodmap:
            raise AttributeError(name)
        self.methodmap[name](self)
        return getattr(self, name)
