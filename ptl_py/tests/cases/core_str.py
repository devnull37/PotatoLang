s = 'Hello, World'
print(s[0], s[-1], s[1:5], s[::-1], s[::2], s[100:], s[-3:], len(s), s.upper(), s.lower(), s.swapcase(), s.title(), s.capitalize())
print(s.find('o'), s.rfind('o'), s.find('z'), s.count('l'), s.index('W'), s.replace('l', 'L'), s.replace('l', 'L', 1), s.startswith('He'), s.endswith(('x', 'ld')), s.startswith('World', 7))
print('a,b,,c'.split(','), 'a b  c'.split(), ' a b '.split(' '), 'a,b,c'.split(',', 1), 'a,b,c'.rsplit(',', 1), 'a\nb\r\nc'.splitlines(), 'a\nb\n'.splitlines(True), ''.split(), ''.split(','))
print('  x '.strip(), 'xxaxx'.strip('x'), 'xxaxx'.lstrip('x'), 'xxaxx'.rstrip('x'), 'abc'.center(9, '-'), 'abc'.ljust(5) + '|', 'abc'.rjust(5), '42'.zfill(5), '-42'.zfill(5))
print('a=b=c'.partition('='), 'a=b=c'.rpartition('='), 'abc'.partition('x'), ','.join(['a', 'b']), ''.join(map(str, range(5))))
print('abc'.isalpha(), 'ab1'.isalnum(), '12'.isdigit(), ' \t'.isspace(), 'Ab'.isupper(), 'AB'.isupper(), 'Ab Cd'.istitle(), 'a_1'.isidentifier(), '½'.isnumeric(), '²'.isdigit(), '²'.isdecimal())
print('{} {}'.format(1, 'a'), '{0} {1} {0}'.format(1, 2), '{x} {y!r}'.format(x=1, y='q'), '{:>5}|{:<5}|{:^5}'.format(1, 2, 3), '{:05d} {:.3f} {:,}'.format(42, 3.14159, 1234567), '{0[a]} {1.real}'.format({'a': 1}, 5), '{{}}'.format(), '{:{w}.{p}f}'.format(3.14159, w=10, p=2))
print('%s %d %5.2f %x %o %e %g %r %%' % ('a', 5, 3.14159, 255, 8, 12345.678, 0.0001, 'q'), '%(a)s-%(b)03d' % {'a': 1, 'b': 2}, '%-5s|%5s' % ('a', 'b'), '%+d % d' % (3, 4), '%c%c' % ('a', 66), '%.3s' % 'abcdef', '%*d' % (5, 3))
x = 5; y = 'hi'; d = {'k': 1}
print(f'{x} {y!r} {x + 1:>4} {d["k"]} {x=} {y = } {x:03d} {3.14159:.2f} {"nested"} {x!s:>3} {{}} {x:{x}}', f'{"a" if x > 3 else "b"}', f'{(lambda q: q * 2)(4)}', f"{'a' 'b'}", f'''{
    x}''')
print(repr('it\'s'), repr("a\"b'c"), repr('a\nb\t\\'), repr('é\x00\x7f\u200b'), ascii('é€😀'), 'a' 'b', r'\n', '\x41\u0042\N{BULLET}' if True else '')
print('😀é'[0], len('😀é'), '😀é'[::-1], 'ß'.upper(), 'İ'.lower() == 'i̇', 'ǆ'.title(), 'ŉ'.upper(), 'Straße'.casefold(), 'ΑΣ'.lower())
print('abc'.translate(str.maketrans('ab', 'xy')), 'abc'.translate(str.maketrans({'a': 'zz', 'b': None})), 'abc'.translate(str.maketrans('', '', 'b')), 'a\tb'.expandtabs(4), 'prefix_x'.removeprefix('prefix_'), 'x.py'.removesuffix('.py'))
print('b' in 'abc', '' in 'abc', 'z' not in 'abc', 'a' * 3, 3 * 'ab', 'a' < 'B', 'abc' == 'abc', max('hello'), sorted('hello'), list('abc'), tuple('ab'), set('aa'))
b = b'abc\xff'
print(b, b[0], b[1:3], b.hex(), bytes.fromhex('41 42'), b'a' + b'b', b'a,b'.split(b','), bytearray(b'xy'), bytes(3), bytes([65, 66]), 'é'.encode(), 'é'.encode('latin-1'), b'\xe9'.decode('latin-1'), b'ab'.upper(), b'a' in b, list(b'ab'), b.find(b'c'), b'x'.join([b'1', b'2']))
ba = bytearray(b'hello'); ba[0] = 72; ba.append(33); ba += b'!!'; del ba[1]; ba[1:2] = b'LL'; print(ba, len(ba), bytes(ba), ba.decode())
print('a-b_c d'.replace('-', ' ').replace('_', ' ').split(), 'x' .join('abc'), 'abcabc'.rindex('b'), 'aXbXc'.split('X', maxsplit=1), 'abc' 'def'[1:], 'tEST'.capitalize())
print(b'\xff\xfe'.decode('utf-8', 'replace'), b'a\xffb'.decode('ascii', 'ignore'), 'a\u20acb'.encode('ascii', 'xmlcharrefreplace'), 'a\u20acb'.encode('ascii', 'backslashreplace'), 'aé'.encode('utf-16'), 'é'.encode('utf-8').decode('utf-8'))
print("%s" % None, "%s" % [1, 'a'], "%r" % (1,), "%s" % {'a': 1}, str(None), str(True), str([1, 'a', None, 2.0]), str({'a': [1]}), str((1,)), str(()), str(set()), str(frozenset([1])), repr({1: 'a', 'b': 2}), str(range(3)), str(b'a'))
