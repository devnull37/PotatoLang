from __future__ import annotations
from typing import Annotated, get_type_hints
MAX = 5
W = 3


def f(n: Annotated[int, f"max {MAX}"], m: Annotated[int, [i for i in range(3)]]) -> None: ...


def g(a: Annotated[int, f'{MAX!r:>{W}} {{x}} {MAX=} {"q"} {MAX + 1:.2f}'], b: Annotated[int, {k: v for k, v in [(1, 2)] if k if v}],
      c: Annotated[int, sum(x for x in (1, 2))], d: Annotated[int, {i for i in range(2)}, (x for x in [1])],
      e: Annotated[int, sum((x for x in (1, 2)), 3), f'{ {1: 2}[1] }', f"it's {MAX}"]): ...


for one in (f, g):
    for name, text in one.__annotations__.items():
        print(name, text)
print(get_type_hints(f, include_extras=True))
print({k: v.__metadata__[0] for k, v in get_type_hints(g, include_extras=True).items() if k != 'd'})
