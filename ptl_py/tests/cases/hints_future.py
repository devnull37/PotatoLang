from __future__ import annotations

from typing import Annotated, Callable, Literal


class Between:
    def __init__(self, a, b=None, *, c=1): self.v = (a, b, c)


def f(a: Annotated[int, Between(1, 12)], b: Annotated[int, range(1, -13, -2)], c: Annotated[str, Between(b='x"\'', a=-1.5)],
      d: Annotated[int, lambda n, /, m=2, *r, k, **w: n > 1 and not m < 2 or k is None], *e: int | None, g: Literal['a', b'c', None, True],
      h: Annotated[int, (1 + 2) * 3 ** -2 - 4 % 5, (1,), (), {'a': 1, **{}}, {1, 2}, [1, *[2]], 1 if a else 2, ~1 << 2, 'a' in 'b', 2j, 10 ** 30, x[1:2, ::3]],
      **i: Callable[[int, str], bool]) -> dict[str, tuple[int, ...]]: pass


for name, text in f.__annotations__.items(): print(name, text)


class C:
    Al = int
    x: Annotated[Al, Between(1)]
    def m(self, q: Al, r: list[Al]) -> 'C': pass


print(C.__annotations__, C.m.__annotations__)
