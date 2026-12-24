from __future__ import annotations
import typing
from dataclasses import dataclass
from typing import Annotated, Callable, Dict, List, Literal, Optional


@dataclass
class Tree:
    value: int
    left: Optional[Tree] = None
    kids: list[Tree] = ()
    tag: Literal['a', 'b'] = 'a'


type Alias = Annotated[int, 'note']


def f(a: int, b: list[Tree], c: Dict[str, List[int]], d: Tree | None, e: Alias, g: Annotated[list[int], 3] = (), *h: str) -> None:
    pass


for name, hint in typing.get_type_hints(f, include_extras=True).items():
    print(name, hint)
for name, hint in typing.get_type_hints(f).items():
    print(name, hint)
print(typing.get_type_hints(Tree))


def quoted(a: 'missing'):
    pass


try:
    typing.get_type_hints(quoted)
except NameError as error:
    print(error)
print(typing.get_type_hints(quoted, {'missing': int}))
print(typing.get_type_hints(quoted, None, {'missing': str}))


def nested(a: List['Tree'], b: Callable[['Tree'], 'int'], c: Dict[str, Optional['Tree']]):
    pass


print(typing.get_type_hints(nested))
