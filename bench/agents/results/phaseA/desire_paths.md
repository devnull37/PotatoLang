Drafts: 300 (231 non-empty) from 5 models. Threshold: 3% of drafts = 6.9 drafts.

| # | Form | Drafts | Share | Occ. | Models | deepseek | gpt | haiku | kimi | sonnet | Origin | Rule 1 | Design today | Decision |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | trailing `:` on block header | 101 | 43.7% | 719 | 5 | 9 | 41 | 2 | 10 | 39 | Python | one | W510 accept | ACCEPT (W + machine fix) |
| 2 | `let` name later changed (reassign, `+=`, `xs.append`, `xs[i] =`) | 62 | 26.8% | 265 | 5 | 1 | 32 | 11 | 2 | 16 | JS `const` / phase-1 ptl | one (conflict) | E107 reject (fix: var) | CONFLICT: rule 1 says accept, §2.2 says E107 |
| 3 | parameter changed inside its function | 18 | 7.8% | 100 | 5 | 1 | 4 | 5 | 2 | 6 | Python | differs | E107 reject | REJECT (error + fix) |
| 4 | `'text'` single-quoted string | 11 | 4.8% | 48 | 5 | 1 | 4 | 3 | 1 | 2 | Python | one | W512 accept | ACCEPT (W + machine fix) |
| 5 | `true/false/none/null/nil` lowercase literals | 10 | 4.3% | 25 | 3 | 0 | 0 | 1 | 2 | 7 | JS/Rust/Lua/ptl-1 | one | W513 accept | ACCEPT (W + machine fix) |
| 6 | method Yukon does not list (`.isnumeric()`, `.rsplit()`, ...) | 9 | 3.9% | 9 | 4 | 0 | 6 | 1 | 1 | 1 | Python | differs | T303 / R2 gap | REJECT (error + fix) |
| 7 | truthiness: `if xs`, `if not s`, `while queue` on non-bool | 5 | 2.2% | 18 | 4 | 0 | 1 | 1 | 2 | 1 | Python | differs | T308 reject (fix: len(xs) > 0) | rare: error + fix |
| 8 | call of a builtin Yukon does not have (`next`, `iter`, `hex`, `Counter`, ...) | 5 | 2.2% | 8 | 1 | 0 | 5 | 0 | 0 | 0 | Python | differs | E105 / R2 gap | rare: error + fix |
| 9 | `then` / `do` after a header | 2 | 0.9% | 6 | 1 | 0 | 0 | 0 | 0 | 2 | Lua/Ruby | one | new | rare: error + fix |
| 10 | block without `end` (Python indentation only) | 2 | 0.9% | 2 | 1 | 0 | 0 | 0 | 0 | 2 | Python | differs | E122 reject (machine fix) | rare: error + fix |
| 11 | `x == None` / `x != None` | 1 | 0.4% | 1 | 1 | 0 | 1 | 0 | 0 | 0 | Python | one | W517 accept | keep accepted (design) / rare |
| 12 | `for let x in ...` / `for var x in ...` | 1 | 0.4% | 1 | 1 | 0 | 1 | 0 | 0 | 0 | JS/Swift | one | new | rare: error + fix |

Not seen in any draft: bare call whose result is lost (`sorted(xs)`, `s.strip()`); `{`/`}` blocks or `;` line ends; `class` / `@dataclass`; `&&`, `||`, `!x`; other decorators (`@lru_cache`, `@cache`, ...); `def f(x)` for `fn f(x)`; `else if` / `elseif` / `elsif`; `end` directly before `elif`/`else`; more `end`s than blocks (e.g. `end` before `else`); `float('inf')`; `function`/`func`/`fun`/`def ... end` keyword; `global x`; `import math/random/json/time/sys` (builtin module); `import`/`from` of a non-Yukon module (collections, re, heapq, ...); `is`/`is not` with a value other than None; `.length`, `.push(`, `console.log`, `.toUpperCase()`; `for/while ... else`; `if __name__ == "__main__"`; `match`/`case`; `np.`/`numpy.`/`torch.`/`F.` prefix; nested named `fn`/`def` inside a function; assignment to a never-declared name (no `let`/`var`); draft with no `end` at all; `nonlocal x`; `pass`; `"%d" % x` printf formatting; `++` / `--` / `===`; `print(..., file=...)`; `print x` without parentheses; phase-1 ptl (`say`, `ret`, `..` ranges, `repeat`, `ask(`, `text(`); `raise E("m")`; same name declared twice in one function (`let x` ... `let x`); `let mut`, `const`, `::`, `println!`; `"{}".format(...)`; `sys.exit(n)`; other `sys.` names (`sys.stderr`, `sys.setrecursionlimit`, `sys.maxsize`); `sys.stdin` (read/readline/readlines/iterate); `try`/`except`/`finally`; `typing` spellings (`Optional[T]`, `List[int]`, `Dict`, `Tuple`, `Callable`); `math.`/`random.`/`json.`/`time.` name Yukon does not list; walrus `:=`; `with` block; `yield` / generators / `async`.

### API names Yukon does not have (drafts using each)

- **unknown_builtin**: `open` 3, `bytearray` 2
- **unknown_method**: `.bit_length` 3, `.read` 3, `.isascii` 3

### Idioms (drafts using each)

| Idiom | All | deepseek | gpt | haiku | kimi | sonnet |
|---|---|---|---|---|---|---|
| stdin: input() | 228 | 14 | 57 | 60 | 37 | 60 |
| stdin: read_all() | 0 | 0 | 0 | 0 | 0 | 0 |
| stdin: read_lines() | 0 | 0 | 0 | 0 | 0 | 0 |
| stdin: sys.stdin | 0 | 0 | 0 | 0 | 0 | 0 |
| stdin: open(0) | 3 | 0 | 3 | 0 | 0 | 0 |
| canonical: fn | 77 | 5 | 13 | 27 | 15 | 17 |
| canonical: end | 225 | 14 | 60 | 55 | 37 | 59 |
| canonical: let | 224 | 13 | 60 | 57 | 34 | 60 |
| canonical: var | 200 | 13 | 56 | 50 | 37 | 44 |
| canonical: type record | 0 | 0 | 0 | 0 | 0 | 0 |
| canonical: f-string | 81 | 2 | 27 | 23 | 14 | 15 |
| canonical: test block | 0 | 0 | 0 | 0 | 0 | 0 |
| canonical: fail() | 0 | 0 | 0 | 0 | 0 | 0 |
| canonical: lambda | 10 | 0 | 1 | 3 | 2 | 4 |
| canonical: comprehension | 37 | 2 | 0 | 18 | 3 | 14 |
| style: top-level fn main() called | 8 | 0 | 0 | 3 | 3 | 2 |

### Per model

| Model | Drafts | Empty | Used tools | Mean lines | Mean out tok | Phase-1 check pass | Shadow parses | Shadow passes tests | Strict est. pass | Drafts with no foreign form |
|---|---|---|---|---|---|---|---|---|---|---|
| deepseek-v4-pro | 60 | 46 | 0 | 44.4 | 8480 | 0/14 | 14/14 | 14/14 | 13/14 | 5/14 |
| gpt-6.1-sol | 60 | 0 | 0 | 37.2 | 370 | 0/60 | 60/60 | 60/60 | 27/60 | 6/60 |
| haiku-5.5 | 60 | 0 | 0 | 38.0 | 2259 | 0/60 | 60/60 | 58/60 | 44/60 | 43/60 |
| kimi-k3 | 60 | 23 | 0 | 42.5 | 2599 | 0/37 | 37/37 | 37/37 | 32/37 | 20/37 |
| sonnet-5.5 | 60 | 0 | 0 | 32.5 | 646 | 0/60 | 60/60 | 59/60 | 42/60 | 13/60 |
