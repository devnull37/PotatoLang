import ast, operator
for src in ['', 'None', 'def f(): pass', 'return_ = None\nx: int\nfrom . import a\nraise\ny = f(*a, **b)\n{**a, 1: 2}', 'class A: pass\nif a: pass\nelif b: pass\nfor x, y in z: break\nwith a as (b, c): pass\ntry: pass\nexcept E as e: pass', 'f"{x!r:>{w}} {y=}"', 'match p:\n case [1, *r] | {"a": None, **k}: pass\n case C(x=_) if 1: pass']:
    print(ast.dump(ast.parse(src)))
print(ast.dump(ast.parse('a+b', mode='eval')))
print(ast.dump(ast.parse('def f(a, /, b=1, *c, d, **e) -> int:\n  return a\nx[1:2] = -y\nprint(f(1, k=2))'), indent=2))
m = ast.parse('x = 1\ny = [i for i in range(3) if i]\ndef g(x):\n    a = 1\n    return (a,\n x)\n')
print(m.body[0].lineno, m.body[0].col_offset, m.body[1].value.col_offset, m.body[1].end_lineno, m.body[2].lineno, m.body[2].end_lineno, ast.Name._fields, ast.Add.__mro__[1].__name__, isinstance(m.body[0], ast.stmt), type(m.body[0]).__name__)
print(ast.unparse(ast.parse('def f(a, /, b=1, *c, d, **e) -> int:\n  """Doc."""\n  if a and not b or c: return -a ** 2\n  elif d: x = (1, 2)[0]; y = lambda q=1: q\n  else:\n    for i in range(3): print(f"{i}!", end="")\n  return (a + b) * (c - d) / 2')))
src = '''
import os
class A(B, metaclass=M):
    x: int = 0
    @property
    def p(self) -> str: return self._p
    async def q(self, *, k=2):
        async with self.lock as l, other():
            await l.go(x for x in range(3))
        try:
            yield
        except* ValueError:
            raise KeyError("x") from None
        finally:
            del self.a, self.b[1:, ::2]
while True:
    a, *b = c = 1, 2
    a += b[0] if a else {1, 2}
    assert a, "m"
    print(*b, sep="", **{}); global_ = not (a in b) and a is not None
    z = -1 ** -2
    w = (-1) ** 2
    v = 2 ** (-x) ** 2
    u = (a or b) and (c or d)
    t = a < b <= c
    s = [y := 1, {k: v for k, v in d.items() if k if v}]
    r = 1 .real + ...
    match t:
        case Point(0, y=0) as o if o: pass
        case {"a": 1, **rest} | [1, 2, *_]: pass
        case -1 | 2+3j | a.b: pass
        case _: break
'''
out = ast.unparse(ast.parse(src))
print(out)
print(ast.dump(ast.parse(out)) == ast.dump(ast.parse(src)))
OPS = {ast.Add: operator.add, ast.Sub: operator.sub, ast.Mult: operator.mul, ast.Div: operator.truediv, ast.Pow: operator.pow, ast.USub: operator.neg}
def ev(n):
    match n:
        case ast.Expression(body=b): return ev(b)
        case ast.Constant(value=v) if isinstance(v, (int, float)): return v
        case ast.BinOp(left=l, op=o, right=r): return OPS[type(o)](ev(l), ev(r))
        case ast.UnaryOp(op=o, operand=x): return OPS[type(o)](ev(x))
        case ast.Name(id=i): raise NameError(i)
        case _: raise ValueError(f'unsupported {type(n).__name__}')
for e in ['2+3*4', '-(2**8)/4', '1/0', 'x+1', '__import__("os")', '1 if 1 else 2', '((((1))))', '(1,']:
    try: print(e, '=', ev(ast.parse(e, mode='eval')))
    except (ValueError, NameError, ZeroDivisionError, SyntaxError) as err: print(e, '!', type(err).__name__, err if not isinstance(err, SyntaxError) else '')
class Count(ast.NodeVisitor):
    def __init__(self): self.calls, self.names = [], set()
    def visit_Call(self, n): self.calls.append(ast.unparse(n.func)); self.generic_visit(n)
    def visit_Name(self, n): self.names.add(n.id)
c = Count(); tree = ast.parse(src); c.visit(tree)
print(c.calls, sorted(c.names))
print(sorted({type(n).__name__ for n in ast.walk(tree)}))
print([n.name for n in ast.walk(tree) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))])
class Ren(ast.NodeTransformer):
    def visit_Name(self, n): return ast.copy_location(ast.Name(id=n.id.upper(), ctx=n.ctx), n)
    def visit_Constant(self, n): return ast.Constant(n.value * 10) if type(n.value) is int else n
    def visit_Pass(self, n): return None
new = ast.fix_missing_locations(Ren().visit(ast.parse('a = b + 1\nc = f(a, 2)\npass')))
print(ast.unparse(new)); ns = {'B': 1, 'F': lambda *a: a}
exec(compile(ast.unparse(new), '<x>', 'exec'), ns); print(ns['C'])
print(ast.get_docstring(ast.parse('"""\n  Hello\n  there\n"""')), ast.literal_eval('[1, {2: 3}]'), [f for f, _ in ast.iter_fields(tree.body[0])])
print(ast.unparse(ast.Module(body=[ast.Assign(targets=[ast.Name(id='q', ctx=ast.Store())], value=ast.Constant(value=3), lineno=1)], type_ignores=[])), ast.dump(ast.Call(ast.Name('f'), [], [])))
import ast
for s in ['return a, b', 'for x in a, b: pass', 'x = yield a, b', 'del (a, b)', 'x[a, b] = 1,', 'x[()] = x[*a]', 'for (a, b) in c: pass','with (yield): pass','lambda: (yield)','x = a if b else c if d else e', 'f(a for a in b, )','f(*a or b, **c or d)', 'print((a, b))', 'x = -(1.5)', 'x = 1j - -2', '(a := 1)', 'if (n := 10) > 5: pass', 'a ** -b ** c', '(-a) ** b', 'not (a or b)', 'await a ** b', '(await a)()', 'x = "a\\nb" \'c"d\'', 'x = b"\\x00"', 'x: (int) = 1']:
    try: print(repr(ast.unparse(ast.parse(s))))
    except SyntaxError as e: print('SE', s)
import ast
tree = ast.parse('x = 21\ny = x * 2\nprint(y)')
ns = {}
exec(compile(tree, '<a>', 'exec'), ns); print(ns['y'])
print(eval(compile(ast.parse('2**10', mode='eval'), '', 'eval')))
t = compile('a+1', '', 'eval', ast.PyCF_ONLY_AST); print(ast.dump(t))
print(eval(compile(ast.fix_missing_locations(ast.Expression(body=ast.BinOp(left=ast.Constant(1), op=ast.Add(), right=ast.Constant(2)))), '', 'eval')))
try: compile(5, '', 'exec')
except TypeError as e: print(e)
