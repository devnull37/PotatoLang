# verify: tests with made inputs

`potato verify FILE.py...` finds the tests in plain Python files. It loads each file once, and runs each test in
its own copy of that sandbox, so the tests share nothing.

| In the file | What happens |
|---|---|
| `def test_x():` | runs once |
| `async def test_x():` | runs with other orders of the ready tasks, to find races (up to 1000 in order, then random ones) |
| `def prop_x(n: int, s: str):` | runs with many inputs made from the annotations |
| `@requires(..)` or `@ensures(..)` on a function | the function runs with made inputs, and the conditions must hold |
| `class X(Model):` | every state that the model can reach is checked |

A test fails when it raises. A `prop_` function also fails when it returns `False`. A test with `yield` fails,
because a call does not run its body.

## Annotations that make inputs

`int`, `float`, `bool`, `str`, `bytes`, `None`, `list[T]`, `tuple[T, U]`, `set[T]`, `dict[K, V]`, `T | None`,
`Literal[...]`, enums, dataclasses, named tuples, typed dicts, `Decimal`, `Fraction`, `date`, `datetime`,
and each class whose `__init__` has annotations. `*args: T` and `**kwargs: T` get values too. Values that a constructor refuses with `ValueError` are
skipped. Limits go in `Annotated`, and all of them count:

```python
from typing import Annotated
from ptl_verify import Between, From, Len, assume

type Month = Annotated[int, range(1, 13)]                 # 1 to 12
type Price = Annotated[float, Between(0, 1000)]           # both ends included
type Name = Annotated[str, Len(1, 20)]                    # 1 to 20 characters
type Even = Annotated[int, lambda n: n % 2 == 0]          # any function that returns a bool


def make_user(name: Name, age: Annotated[int, Between(0, 120)]) -> dict:
    return {'name': name, 'age': age}


type User = Annotated[dict, From(make_user)]              # your own way to make a value


def prop_user(user: User, month: Month, a: int, b: int):
    assume(b != 0)                                        # skip these inputs
    assert user['name'] and month and a // b * b + a % b == a
```

## Read the result

- `all 24 cases`: every possible input ran. For these inputs the property holds, with no exception.
  Types with very many values (`str`, `float`, `Decimal`, `time`) never give `all`.
- `proved for every input`: see the next section. `proved for lists of up to 3 items` is a proof only for those.
- `200 random cases`: no failure was found. This is a test, not a proof. Use `--runs 5000` for more.
- `all 4 schedules`: every order of the ready tasks ran.
- `the limit R223 ended the search after 90 cases`: no case failed, but all of them together used the budget.
  Raise `--fuel`, or make each case smaller. A case that goes over a limit on its own is a failure.
- `replay: ...`: copy the line to run the same case again. The same seed always gives the same cases.
- `(saved)`: the test passed before, and neither the flags nor the code that it can reach changed since. It did
  not run again. `--no-cache` runs everything. The results are in `~/.cache/potato/verify`, or in `POTATO_CACHE_DIR`.
  What a test can reach is read from the names in the code. Code that hides a name, for example one that it builds
  from pieces of text, can escape this, so use `--no-cache` for the run that decides, such as the one in CI.

## Proofs

After the random cases of a property or a contract, a short search for a proof runs. It follows every path of the
code with unknown numbers in place of the inputs. `proved for every input` means that no whole number of any size
makes the assert fail. The search can also end with an input that fails, one that random cases rarely hit.

It knows whole numbers, `bool`, conditions, dataclasses, `sorted`, `min`, `max`, `divmod` and short lists. It
does not know floats, text, or products of many unknown numbers. `potato verify --prove`
searches longer, says for each test why there is no proof, and then fails:

```
NO PROOF  prop_half  200 random cases
          it computes with a float
```

A loop with a known small number of passes needs no help. For another loop, start its body with asserts that hold
in every pass. The proof shows that they hold before the loop and after each pass, and then uses only them:

```python
from typing import Annotated
from ptl_verify import Between


def total(n: int) -> int:
    s = 0
    for i in range(1, n + 1):
        assert i >= 1 and 2 * s == i * (i - 1)            # holds in each pass
        s += i
    return s


def prop_total(n: Annotated[int, Between(0, 20_000)]):
    assert 2 * total(n) == n * (n + 1)
```

The proof is about the Python code, with Python's meaning of it. It says nothing about the interpreter or the machine
below it, and nothing about time or memory: `proved, if the loops end` means what it says. It also leaves out the limit
of Python for the text of a number with more than 4300 digits.

An input that is an object is made from the class in the annotation, never from a subclass. The proof says nothing about
subclasses that change a method.

In a program for `potato sandbox`, `print(prove(prop_total))` does the same; `prove` and `check` come from
`ptl_verify`, and these lines stand at the end of the program.

## Contracts

```python
from ptl_verify import ensures, requires


@requires(lambda xs: len(xs) > 0)
@ensures(lambda result, xs: result in xs and all(result >= x for x in xs))
def biggest(xs: list[int]) -> int:
    best = xs[0]
    for x in xs:
        best = max(best, x)
    return best
```

The conditions find their parameters by name; `result` is the return value. They also run on each normal
call, so a caller that breaks `requires` gets a `ContractError`. `potato verify` and `check` also compare the
result with the return annotation; a normal call does not.

## Models

```python
from ptl_verify import Model


class Airlock(Model):
    def init(self):
        return (False, False)                # inner door open, outer door open

    def actions(self, state):
        return ['inner', 'outer']

    def step(self, state, action):           # the next state, or None: not possible
        inner, outer = state
        if action == 'inner':
            return None if outer else (not inner, outer)
        return None if inner else (inner, not outer)

    def check(self, state):
        return not (state[0] and state[1])   # must hold in every state

    def goal(self, state):                   # optional: always reachable
        return state == (False, False)
```

`step` gives a new state and does not change the old one. For several first states, write `inits` and
return a list. A failure shows the shortest way to the bad state. `done(state)` is optional too: it tells which
states may have no next action, and every other such state is a deadlock. Two dicts with another order of the
keys are two states; use a set or a sorted tuple when the order means nothing.

Three more methods say what must happen in the end:

- `eventually(state)`: each run comes to such a state, whatever happens. A failure shows a run that ends before
  it, or one that goes round forever.
- `waits(state)`: ask this only from these states ("a request that waits gets an answer").
- `fair(action)`: an action that does not wait forever while it is possible.

The model is only a sketch until the real code does the same. `real(state)` makes the real object, `do(real, action)`
does an action on it and `view(real)` gives its state. Then each move of the model runs in the real code too, and so do
100 long random walks:

```python
from ptl_verify import Model


class Pool:
    def __init__(self):
        self.free, self.used = ['a', 'b'], []

    def take(self):
        self.used.append(self.free.pop())

    def give(self):
        self.free.append(self.used.pop())


class PoolModel(Model):
    def init(self):
        return 0                             # how many are in use

    def actions(self, used):
        return ['take', 'give']

    def step(self, used, action):
        if action == 'take':
            return used + 1 if used < 2 else None
        return used - 1 if used else None

    def real(self, used):
        pool = Pool()
        for _ in range(used):
            pool.take()
        return pool

    def do(self, pool, action):
        pool.take() if action == 'take' else pool.give()

    def view(self, pool):
        return len(pool.used)

    def waits(self, used):                   # from a full pool
        return used == 2

    def eventually(self, used):              # one always comes back
        return used < 2
```

## What code can touch

`potato effects FILE.py...` reads the files and runs nothing. For each function it lists what the function can
touch, also through the functions that it calls: `read`, `write`, `network`, `environment`, `processes`, `clock`,
`random`, `input`, `unknown` (a module that it does not know) and `anything` (`eval` and the like).

```
  report  read, network
    read: open(name)  (shop.py:14, through load)
```

`--allow read,clock` makes it fail when a function can do more. `@needs('read')` from `ptl_verify` says the same for one
function or all methods of a class, and `@needs()` that it touches nothing.

It follows imports, annotations, objects, decorators, values of the file and tables or lists of functions. So
`session.get(url)` counts when `session` is a `requests.Session()`, and `COMMANDS[name]()` counts as every function that
the code puts into `COMMANDS`. A file or a session that a function gets as an argument counts where it is opened, or by
its annotation. `perhaps` means that a method like `x.get()` can be one of yours, but nothing shows what `x` is; it does not
count for the limits. So this is advice before a run. The sandbox is what stops a program: it checks each operation
while the code runs.
