import contextlib
import cProfile
import io
import profile
import pstats
from pstats import SortKey


def fib(n):
    return n if n < 2 else fib(n - 1) + fib(n - 2)


def helper(x):
    return x * 2


def work():
    total = 0
    for i in range(50):
        total += helper(i)
    return total + fib(10)


def gen():
    yield 1
    yield 2


class Shape:
    def area(self):
        return 4


def fails():
    raise KeyError('x')


NAMES = ('fib', 'helper', 'work', 'gen', 'area', 'fails', 'outer')


def outer():
    work()
    list(gen())
    Shape().area()
    try:
        fails()
    except KeyError:
        pass


def rows(stats):
    for func, row in sorted(stats.stats.items(), key=lambda kv: kv[0][2]):
        if func[2] in NAMES:
            print(func[2], func[1], row[0], row[1], row[3] >= row[2] >= 0)


def table(text):
    print('Ordered by:' in text, '   ncalls  tottime  percall  cumtime  percall filename:lineno(function)' in text)
    for line in text.split('\n'):
        parts = line.split()
        if 'Ordered by' in line:
            print(line.strip())
        elif parts and parts[-1].endswith(tuple('(%s)' % n for n in NAMES)):
            print(parts[0], parts[-1].split(':', 1)[1])


pr = cProfile.Profile()
pr.enable()
outer()
pr.disable()
stats = pstats.Stats(pr, stream=io.StringIO()).strip_dirs()
rows(stats)
for key in ('calls', SortKey.PCALLS, 'name', 'nfl', 'line'):
    out = io.StringIO()
    ties = key == SortKey.PCALLS
    pstats.Stats(pr, stream=out).strip_dirs().sort_stats(key).print_stats('fib|helper|gen' if ties else 'fib|helper|area|gen')
    table(out.getvalue())

with cProfile.Profile() as pr:
    work()
    work()
rows(pstats.Stats(pr))

pr = profile.Profile()
print(pr.runcall(fib, 5))
rows(pstats.Stats(pr))

out = io.StringIO()
with contextlib.redirect_stdout(out):
    cProfile.run('work()', sort='cumulative')
text = out.getvalue()
print('function calls' in text, 'primitive calls' in text)
table(out.getvalue())

pr = cProfile.Profile()
pr.enable()
try:
    cProfile.Profile().enable()
except ValueError as e:
    print(e)
work()
pr.disable()
pr.disable()
rows(pstats.Stats(pr))
