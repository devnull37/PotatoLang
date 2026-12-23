# bounds, constraints and defaults of type parameters: they are made on first use
def f[T: str, *Ts, **P](x: T): pass
print(f.__type_params__, f.__type_params__[0].__bound__, [type(p).__name__ for p in f.__type_params__])
def g[T: (int, str)](x: T): pass
print(g.__type_params__[0].__bound__, g.__type_params__[0].__constraints__)
class C[T: int]: pass
print(C.__type_params__[0].__bound__)
type A[T: float] = list[T]
print(A.__type_params__[0].__bound__, A.__value__)
def late[T: Later](x: T): pass
class Later: pass
print(late.__type_params__[0].__bound__)
class D[T = int]: pass
print(D.__type_params__[0].__default__, C.__type_params__[0].has_default(), D.__type_params__[0].has_default())
class Box[T: int = bool]:
    def __init__(self, x: T): self.x = x
    def get(self) -> T: return self.x
print(Box[int](3).get(), Box.__type_params__, Box[int], Box.__type_params__[0].__default__)
def outer():
    class Inner[T: 'str', *Ts = tuple[int, str]]:
        def f(self, x: T) -> T: return x
    return Inner
I = outer()
print(I().f('a'), I.__type_params__, I.__type_params__[0].__bound__, I.__type_params__[1].has_default())
type Pair[A, B: int = int] = tuple[A, B]
print(Pair.__value__, [p.__bound__ for p in Pair.__type_params__], Pair.__type_params__[1].__default__)
for bad in ['def f[T, T](): pass', 'def f[](): pass', 'def f[T = int, U](): pass', 'def f[T', 'def f[1](): pass']:
    try: compile(bad, 's', 'exec')
    except SyntaxError: print('SyntaxError')
