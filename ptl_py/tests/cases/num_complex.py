import cmath, math
z = 3 + 4j
print(z, abs(z), z.real, z.imag, z.conjugate(), -z, +z, z == 3+4j, z != 3, z == 3)
print(z * 2, 2 * z, z / 2, 1 / z, z - 1, 1 - z, z ** 2, z ** 0.5, 2 ** z, z ** -1, z ** 0)
print(1j ** 2, (-8) ** (1/3), (-2.0) ** 0.5, 0j, -0j, 1e10j, complex(1.5, -2), complex(0.0, -0.0), complex(-0.0, 1))
print(complex('1+2j'), complex('j'), complex('-1.5e3-2.5e-1j'), complex(' (3-4J) '), complex('7'), complex(), complex(2), complex(True), complex(imag=3), complex(1j, 1j))
print(repr(1+0j), str(1-1j), f'{z}', f'{z:.2f}', f'{1/3+2j/3:.3f}', f'{z!r:>12}', '{:+.1f}'.format(1.25-2.5j), f'{z:20.1f}|')
print(bool(0j), bool(1j), type(z).__name__, isinstance(z, complex), isinstance(1, complex), hash(3+0j) == hash(3), {1j: 5}[1j], hash(1+2j))
print(sum([1j, 2, 3.5]), sum([1.5, 2j]), max([1j, -3j, 2], key=abs), [x * 1j for x in range(3)])
def t(f):
    try: print(repr(f()))
    except Exception as e: print(type(e).__name__, e)
t(lambda: z < 1); t(lambda: int(z)); t(lambda: float(z)); t(lambda: z // 2); t(lambda: z % 2); t(lambda: z / 0); t(lambda: 0j ** -1); t(lambda: complex('1 + 2j')); t(lambda: complex('x'))
t(lambda: complex('1', 2)); t(lambda: complex(1, '2')); t(lambda: complex([])); t(lambda: math.sqrt(z)); t(lambda: round(z)); t(lambda: z + 'a'); t(lambda: ~z); t(lambda: f'{z:d}'); t(lambda: divmod(z, 1)); t(lambda: sorted([1j, 2j]))
def r(z, n=12):
    z = complex(z); return complex(round(z.real, n) + 0.0, round(z.imag, n) + 0.0)
for f in 'exp log sqrt sin cos tan sinh cosh tanh asin acos atan asinh acosh atanh log10'.split():
    g = getattr(cmath, f)
    print(f, [r(g(v)) for v in (0.5+0.25j, -1.5+2j, 2-0.5j, 0.3, 1j/3)])
print(cmath.polar(1+1j), cmath.phase(-1), r(cmath.rect(2, math.pi / 3)), cmath.isclose(1+1e-12j, 1), cmath.sqrt(-1), r(cmath.exp(1j * cmath.pi)), cmath.log(100, 10), cmath.isnan(complex('nan')), cmath.inf)
t(lambda: cmath.log(0))
class V(complex):
    pass
v = V(1, 2); print(v, v + 1, type(v + 1).__name__, v.real, abs(v), isinstance(v, complex))
class C:
    def __complex__(self): return 5+6j
print(complex(C()))
def fft(x):
    n = len(x)
    if n == 1: return x
    a, b = fft(x[::2]), fft(x[1::2])
    w = [cmath.exp(-2j * cmath.pi * k / n) * b[k] for k in range(n // 2)]
    return [a[k] + w[k] for k in range(n // 2)] + [a[k] - w[k] for k in range(n // 2)]
print([round(abs(v), 6) for v in fft([1, 2, 3, 4, 0, 0, 1, 1])])
