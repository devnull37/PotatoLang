# `ast.parse`, `ast.dump` and `ast.unparse` for the parts that are easy to get wrong
import ast
print(ast.dump(ast.parse('def f[T: str, *U, **P](): pass')))
print(ast.dump(ast.parse('type A[T: (int, str) = int] = T')))
for t in ['-1', '- -1', '-0', '-1.5', '-x', '-1 ** 2', 'f(-1, *a)', 'x[-1]', "f''", "f'a' 'b'", "'a' f'{b}' 'c'", '(a := 1)', 'f((a := b + 1))', 'x[(a := 1)]',
    "f'({', '.join(a)})'", "f'{x=}'", "f'{x!s:>{w}.{p}}'", 'lambda x, *y, z=-1: x', '''f"{'\\t'.join(a)}"''', '''f"{d + '\\n'}"''', r'''f"{x!r:>{w}} {{}} \n {'a' "b"}"''', '''f"{a['b']}"''', r"""f'''{'\\'}'''""", '''f"{f'{x}'}"''', '''f"{'"'}\\""''']:
    tree = ast.parse(t); u = ast.unparse(tree)
    print(u, ast.dump(ast.parse(u)) == ast.dump(tree))
for text in """def f(a: int=1, *, b: str='x', **k) -> int:
    yield (a + 1)
    x = (yield)
    yield from g()
    if (m := f()): pass
    while (m := f() + 1): pass
class C[T: int, *Ts, **P](B, metaclass=M):
    x: int = -1
type A[T = int] = list[T]
match x:
    case -1 | 1.5: pass
    case {'a': [1, *r], **k} if k: pass
    case P(1, b=2) as p: pass
try: pass
except* (A, B) as e: raise X from e
async def g():
    async with a as b, c: await d
    return [x async for x in y if x if z]""",:
    tree = ast.parse(text)
    print(ast.unparse(tree))
    print(ast.dump(tree))
    print(ast.dump(ast.parse(ast.unparse(tree))) == ast.dump(tree))
