# numbers
print(7 // 2, -7 // 2, 7 % -3, -7 % 3, 2 ** 100, 2 ** -1, 7 / 2, 10 ** 20 // 3)
print(divmod(-7, 2), divmod(7.5, 2), round(2.5), round(3.5), round(2.675, 2), round(1234, -2), round(-0.5))
print(0.1 + 0.2, 1e100, 1e16, 123456789012345678, 1e-5, 0.0001, float('inf'), -float('inf'), float('nan'))
print(int('0x1f', 16), int('1010', 2), int(' 42 '), int('-1_000'), int(3.99), int(-3.99), 0b101, 0o17, 0xff, 1_000_000)
print(True + True, True * 3, bool(0), bool(''), bool([0]), not 1, 5 and 0, 0 or 'x', None or [])
print((255).to_bytes(2, 'big'), int.from_bytes(b'\x01\x00', 'big'), (10).bit_length(), (7).bit_count(), (-5).__abs__())
print(3 .__add__(4), (3.0).is_integer(), (0.5).as_integer_ratio(), (3.7).__int__())
print(1 < 2 < 3, 1 < 3 < 2, 1 == 1.0, 1 is 1, 'a' < 'b', [1, 2] < [1, 3], (1,) < (1, 0), {1, 2} <= {1, 2, 3})
print(5 & 3, 5 | 3, 5 ^ 3, ~5, 1 << 70, (1 << 70) >> 68, -1 >> 3, -(1 << 65) >> 3)
print(abs(-3), abs(-2.5), max(3, 1, 2), min([4, 2, 8]), max('abc', key=lambda c: -ord(c)), max([], default=0), sum([1, 2, 3], 10), sum([[1], [2]], []))
print(pow(2, 10), pow(2, 10, 1000), pow(3, -1, 7), 2 ** 0.5, (-8) ** (1/3) if False else '')
print(hash(1) == hash(1.0) == hash(True), hash('a') == hash('a'), hash((1, 2)) == hash((1, 2)))
print(float('1e3'), float(' 2.5 '), float('-inf'), str(1.0), repr(1.5e300), 1.0e15, 1e15 + 0.5)
print(format(1234567.891, ',.2f'), format(255, '#x'), format(255, '08b'), format(0.25, '.1%'), format('ab', '*^10'), format(3, '+d'), format(1e10, 'g'), format(12, '5'), format(-12, '=6'))
for bad in ("int('x')", "int('')", "float('abc')", "1/0", "1//0", "1%0", "1.0/0", "'a'+1", "1+'a'", "[]+()", "int([])", "len(5)", "None+1", "'a'*'b'", "-'a'", "[1][5]", "{}['k']", "(1,2)[9]", "'abc'[10]", "[1,2]['a']", "{}[[]]", "{[]}", "x_undefined", "None.foo", "(1).foo", "'a'.foo()", "int.foo", "[].foo", "max([])", "range(1,2,0)", "chr(-1)", "ord('ab')", "sum(['a'])", "abs('a')", "round('a')", "1 < 'a'", "[1] < 2", "sorted([1,'a'])", "iter(5)", "next(iter([]))", "next(5)", "list(5)", "dict([1])", "dict([(1,2,3)])", "set([[]])", "2**'a'", "3()", "'a'()", "[].pop()", "{}.pop('a')", "{}.popitem()", "set().pop()", "[].remove(1)", "[].index(1)", "''.index('a')", "(1,).index(2)", "'a'.join([1])", "'%d' % 'a'", "'%s %s' % 1", "'%s' % (1,2)", "'{}'.format()", "'{a}'.format()", "'{0}{}'.format(1,2)", "format(1,'q')", "format('a','d')", "format(1.5,'d')", "bytes([300])", "bytes('a')", "b'a'+'a'", "'a'.encode('ascii2')", "'é'.encode('ascii')", "b'\\xff'.decode()", "int('9'*5000)", "isinstance(1, 5)", "issubclass(1,int)", "type('A',(),{})()+1", "complex", "10**400*1.0", "float(10**400)", "[1,2,3][::0]", "slice(1,2,3)[0]", "print(1,sep=1)", "list(zip([1],[1,2],strict=True))", "int(float('nan'))", "int(float('inf'))", "a.b.c", "hash([])", "hash({})", "{}|1", "{1}|[1]", "lambda:0+1", "eval('1+')", "exec('a b')", "getattr(1,'zz')", "getattr(1,2)", "setattr(1,'a',2)", "del_x"):
    try:
        r = eval(bad)
        print(bad, '->', 'ok' if callable(r) else r)
    except BaseException as e:
        print(bad, '->', type(e).__name__, e)
