import csv, io
samples = ['a,b,c\n1,2,3\n4,5,6\n', 'name;age\n"x;y";3\n"z";4\n', 'a|b|c\n1|2|3\n', 'a\tb\n1\t2\n', 'id, name, score\n1, ann, 3.5\n2, bo, 4\n', "'a','b'\n'c','d'\n", 'x:y:z\n1:2:3\n', '"he said ""hi""",2\n"b",3\n']
for s in samples:
    try:
        d = csv.Sniffer().sniff(s)
        print(repr(d.delimiter), repr(d.quotechar), d.doublequote, d.skipinitialspace, list(csv.reader(io.StringIO(s), d))[:2], end=' ')
        print(csv.Sniffer().has_header(s))
    except csv.Error as e: print('error', e)
print(csv.Sniffer().sniff('a;b,c\nd;e,f\n', delimiters=';,').delimiter)
class M(type):
    "meta doc"
    extra = 1
class A(metaclass=M): pass
class B(A): pass
print(A.__doc__, B.__doc__, A().__doc__, A.extra, M.__doc__, A.__dict__.get('__doc__', 'missing'), B.__dict__['__doc__'])
import inspect, abc
class C(abc.ABC): pass
print(C.__doc__, inspect.signature(C), inspect.signature(B), inspect.signature(A))
import ast, abc
print(ast.literal_eval('[3+4j, -1-2j, 1.5+0j]'))
class Base(abc.ABC):
    def __init_subclass__(cls, /, name=None, **kw):
        super().__init_subclass__(**kw); cls.label = name
class Up(Base, name='up'): pass
print(Up.label, inspect.signature(Up), '__doc__' in vars(Up), vars(Up)['__doc__'])
gen = (x for x in [1, 2])
print(inspect.getgeneratorstate(gen), next(gen), inspect.getgeneratorstate(gen), list(gen), inspect.getgeneratorstate(gen), gen.gi_running, gen.gi_suspended)
async def co(): return 1
c = co()
print(inspect.getcoroutinestate(c))
try: c.send(None)
except StopIteration as e: print(e.value, inspect.getcoroutinestate(c))
import os, tempfile, pathlib
start = os.getcwd()
with tempfile.TemporaryDirectory() as d:
    os.chdir(d)
    (pathlib.Path(d) / 'sub').mkdir(); os.mkdir('rel')
    print(os.path.isabs(d), os.getcwd() == d, sorted(os.listdir(d)), sorted(os.listdir('.')))
    os.chdir(start)
print(os.path.exists(d), os.path.isabs(tempfile.gettempdir()))
