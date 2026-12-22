import io
import os
import tomllib


def p(s):
    try:
        print(repr(s)[:50], tomllib.loads(s))
    except tomllib.TOMLDecodeError as e:
        print(repr(s)[:50], '!', e)


DOC = '''
# a config file
title = "Demo \\u00e9 \\t tab"
'lit.key' = 'C:\\path'
"quoted key" = 1
a.b.c = true
a.b.d = false
big = 1_000_000
hex = 0xDEADBEEF
oct = 0o755
bin = 0b1010
neg = -17
pos = +5
zero = 0
pi = 3.1415
exp = 5e+22
exp2 = -2E-2
under = 9_224.000_1
inf1 = inf
ninf = -inf
date = 1979-05-27
dt = 1979-05-27T07:32:00Z
dt2 = 1979-05-27 00:32:00.999999-07:00
local = 1979-05-27T07:32:00
time = 07:32:00.5
multi = """
Roses are red
Violets are \\
    blue""  "quoted" """
raw = \'\'\'
first \\n
'second'\'\'\'
empty = ""
array = [ 1, 2,
  3,  # comment
]
nested = [[1, 2], ["a", 'b'], []]
inline = { x = 1, y = { z = "deep" }, d.e = 2 }

[server]
host = "localhost"
port = 8080

[server.limits]
max = 10

[database."main one"]
enabled = true

[[products]]
name = "Hammer"
sku = 738594937

[[products]]

[[products]]
name = "Nail"
[products.meta]
color = "gray"
[[products.variants]]
size = 1

[x.y.z]
q = 1
[x]
r = 2
'''

data = tomllib.loads(DOC)
for key in data:
    print(key, repr(data[key]))
print(tomllib.loads('v = 1.5\nw = [2.25]', parse_float=str))
print(tomllib.loads('a = 1\r\nb = "x\ny"'.replace('x\ny', 'xy')))
for s in ['', '# only', 'a', 'a =', 'a = 1 b', '[a', 'a = "x', "a = 'x", 'a = 1\na = 2', '[a]\n[a]', 'a = [1,', 'a = {b=1,}', 'a = 01',
          '= 1', 'a = tru', 'a.b = 1\n[a.b]', 'a = {}\n[a.b]', '[[a]]\n[a]', 'a = "\\q"', 'a = 1979-13-01', 'a = """x', '[]',
          'a = "\x01"', '# c\x01', 'a=1\n[a]', '[a]\nb=1\n[a.b]', 'a = [1]\n[[a]]', '[a.b]\n[a]\nb.c = 1', 'x = +', '"a" = 1\n"a" = 2',
          'a = 1\n\n  b = @', 'a.b=1\na.b.c=2', 't = {a=1, a=2}', 'x = 1.e5', 'x = .5', 'x=[1 2]', 'x={a=1 b=2}', 'x = """a\\ b"""',
          'x = "\\ud800"', '[a]\n[a.b]\n[a.c]', '[a.b]\nx=1\n[a]\ny=2']:
    p(s)
with open('lib_tomllib_tmp.toml', 'w') as f:
    f.write('[tool]\nname = "x"\nversions = [1, 2]\n')
with open('lib_tomllib_tmp.toml', 'rb') as f:
    print(tomllib.load(f))
os.remove('lib_tomllib_tmp.toml')
print(tomllib.load(io.BytesIO(b'k = "v"')))
try:
    tomllib.load(io.StringIO('a=1'))
except TypeError as e:
    print(e)
print(issubclass(tomllib.TOMLDecodeError, ValueError))
