# names with other values
def f(xs): return max(x for x in xs), any(x for x in xs), list(x for x in xs)
print(f([1, 2]))
def max(it): return "mine", [x for x in it]
print(f([1, 2]))
import builtins
old = builtins.any
print(f([0, 2]))
exec("list = tuple")
print(f([0, 2]))
