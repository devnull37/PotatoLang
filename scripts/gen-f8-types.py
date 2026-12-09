#!/usr/bin/env python3
"""Generate the 300 F8 type-dump golden programs from independently specified expectations."""
from pathlib import Path

# Each expectation names every binding, including lambda/comprehension/parameter bindings.
CASES = [
    ('integer', 'let result = @\nprint(result)', 'top result: int'),
    ('float', 'let result = @.5\nprint(result)', 'top result: float'),
    ('bool', 'let result = @ > 0\nprint(result)', 'top result: bool'),
    ('string', 'let result = "@"\nprint(result)', 'top result: str'),
    ('none', 'let result = None\nprint(result)', 'top result: None'),
    ('division', 'let result = @ / 2\nprint(result)', 'top result: float'),
    ('floor', 'let result = -@ // 2\nprint(result)', 'top result: int'),
    ('power', 'let result = @ ** -2\nprint(result)', 'top result: float'),
    ('bitwise', 'let result = @ ^ 2\nprint(result)', 'top result: int'),
    ('promotion', 'let result = @ + 2.5\nprint(result)', 'top result: float'),
    ('coercion', 'let result = "n=" + @\nprint(result)', 'top result: str'),
    ('fstring', 'let result = f"n={@}"\nprint(result)', 'top result: str'),
    ('slice', 'let result = "@abc"[::-1]\nprint(result)', 'top result: str'),
    ('split', 'let result = "@ a".split()\nprint(result)', 'top result: list[str]'),
    ('partition', 'let result = "@ a".partition(" ")\nprint(result)', 'top result: tuple[str, str, str]'),
    ('list', 'let result = [@, 2]\nprint(result)', 'top result: list[int]'),
    ('mixed-list', 'let result = [@, "a"]\nprint(result)', 'top result: list[Any]'),
    ('tuple', 'let result = (@, "a", True)\nprint(result)', 'top result: tuple[int, str, bool]'),
    ('dict', 'let result = {"a": @}\nprint(result)', 'top result: dict[str, int]'),
    ('set', 'let result = {@, 2}\nprint(result)', 'top result: set[int]'),
    ('range', 'let result = range(@)\nprint(list(result))', 'top result: range'),
    ('enumerate', 'let result = enumerate([@])\nprint(result)', 'top result: list[tuple[int, int]]'),
    ('zip', 'let result = zip([@], ["a"])\nprint(result)', 'top result: list[tuple[int, str]]'),
    ('divmod', 'let result = divmod(@, 2)\nprint(result)', 'top result: tuple[int, int]'),
    ('round', 'let result = round(@.5)\nprint(result)', 'top result: int'),
    ('precision', 'let result = round(@.5, 2)\nprint(result)', 'top result: float'),
    ('sum', 'let result = sum([@, 2])\nprint(result)', 'top result: int'),
    ('math', 'let result = math.sqrt(@)\nprint(result)', 'top result: float'),
    ('parse', 'let result = parse_int("@")\nprint(result)', 'top result: int | None'),
    ('list-infer', 'var result = []\nresult.append(@)\nprint(result)', 'top result: list[int]'),
    ('set-infer', 'var result = set()\nresult.add(@)\nprint(result)', 'top result: set[int]'),
    ('dict-infer', 'var result = {}\nresult["a"] = @\nprint(result)', 'top result: dict[str, int]'),
    ('list-annotate', 'let result: list[int] = []\nprint(@, result)', 'top result: list[int]'),
    ('dict-annotate', 'let result: dict[str, int] = {}\nprint(@, result)', 'top result: dict[str, int]'),
    ('comprehension', 'let result = [x * @ for x in [1, 2]]\nprint(result)', 'top result: list[int]\ntop x: int'),
    ('dict-comp', 'let result = {str(x): x * @ for x in [1, 2]}\nprint(result)', 'top result: dict[str, int]\ntop x: int'),
    ('set-comp', 'let result = {x * @ for x in [1, 2]}\nprint(result)', 'top result: set[int]\ntop x: int'),
    ('unpack', 'let a, result = (@, "a")\nprint(a, result)', 'top a: int\ntop result: str'),
    ('record', 'type P(x: int)\nlet result = P(@)\nprint(result.x)', 'top P: type\ntop result: P'),
    ('function', 'fn f(x)\n    return x * 2\nend\nlet result = f(@)\nprint(result)', 'top f: fn(int) -> int\nfn f x: int\ntop result: int'),
    ('typed-function', 'fn f(x: int) -> int\n    return x * 2\nend\nlet result = f(@)\nprint(result)', 'top f: fn(int) -> int\nfn f x: int\ntop result: int'),
    ('default', 'fn f(x=@)\n    return x * 2\nend\nlet result = f()\nprint(result)', 'top f: fn(int) -> int\nfn f x: int\ntop result: int'),
    ('keyword', 'fn f(x)\n    return x * 2\nend\nlet result = f(x=@)\nprint(result)', 'top f: fn(int) -> int\nfn f x: int\ntop result: int'),
    ('lambda', 'let f = lambda x: x * 2\nlet result = f(@)\nprint(result)', 'top f: fn(int) -> int\ntop x: int\ntop result: int'),
    ('key-lambda', 'let result = sorted([@], key=lambda x: -x)\nprint(result)', 'top result: list[int]\ntop x: int'),
    ('map-lambda', 'let result = map(lambda x: x * 2, [@])\nprint(result)', 'top result: list[int]\ntop x: int'),
    ('filter-lambda', 'let result = filter(lambda x: x > 0, [@])\nprint(result)', 'top result: list[int]\ntop x: int'),
    ('optional-guard', 'fn f(x: int | None) -> int\n    if x is None\n        return 0\n    end\n    return x + 1\nend\nlet result = f(@)\nprint(result)', 'top f: fn(int | None) -> int\nfn f x: int | None\ntop result: int'),
    ('recursion', 'fn f(x)\n    if x == 0\n        return 1\n    end\n    return x * f(x - 1)\nend\nlet result = f(@)\nprint(result)', 'top f: fn(int) -> int\nfn f x: int\ntop result: int'),
    ('function-value', 'fn f(x)\n    return x + 1\nend\nlet g = f\nlet result = g(@)\nprint(result)', 'top f: fn(int) -> int\nfn f x: int\ntop g: fn(int) -> int\ntop result: int'),
]
root = Path(__file__).resolve().parents[1]
path = root / 'potato_lang/tests/yukon_types/golden.txt'
path.parent.mkdir(exist_ok=True)
parts=[]
for n in range(1,7):
    for name, source, expected in CASES:
        parts.append(f'=== {name}-{n}\n{source.replace("@",str(n))}\n--- types\n{expected}\n')
assert len(parts) == 300
path.write_text('\n'.join(parts))
print(f'{path}: {len(parts)} programs')
