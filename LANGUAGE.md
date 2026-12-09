# The PotatoLang Language Reference 🥔

PotatoLang 2.0 "Yukon". This file is the full, friendly reference. [SPEC.md](SPEC.md) (also
`potato spec`) is the whole language on one page and is the final word if the two ever disagree.
[syntax.txt](syntax.txt) is the one-screen cheat sheet.

PotatoLang is a small, line-based, dynamically typed language. Version 2.0 is built for AI
agents first and humans a very close second: the fewest tokens, zero ambiguity, and exactly
**one way to write each thing**. There are no aliases and no optional words. If a program
means something, there is one canonical way to spell it, and `potato fmt` writes it.

Coming from 1.0 "Russet"? Jump to [Migrating from 1.0](#migrating-from-10), or just run
`potato migrate old.ptl -o new.ptl`.

## The shape of a program

- **One statement per line.** A list or a call must fit on one line.
- **Blocks** open with a keyword line (`if`, `elif`, `else`, `while`, `for`, `repeat`, `fn`,
  `test`) and close with `end`. There are no braces, no `then`, no `do`.
- **Indent 4 spaces** inside a block. The interpreter doesn't need it, but `potato fmt`
  writes it, and `potato fmt --check` fails if a file is not in canonical form.
- **Comments** start with `#` and run to the end of the line, also after code. There are no
  other comment styles.
- Blank lines are fine anywhere.

```ptl
# A whole program
let name = "Spud"
say "Hello, {name}!" # prints Hello, Spud!
```

## Values

| Type      | Example            | `type_of`   | Printed as        |
|-----------|--------------------|-------------|-------------------|
| int       | `42`               | `"int"`     | `42`              |
| float     | `2.5`              | `"float"`   | `2.5`, `2.0`      |
| text      | `"spud"`           | `"text"`    | `spud`            |
| truth     | `true`, `false`    | `"truth"`   | `true` / `false`  |
| list      | `[1, "two", [3]]`  | `"list"`    | `[1, "two", [3]]` |
| nothing   | `nothing`          | `"nothing"` | `nothing`         |

- **Ints** are 64-bit. If a result gets too big, that is error R202, not a silent wrap.
- **Floats** always have a `.` in the source (`2.5`, `10.0`) and always print with one
  (`2.0`, `1e+20`, `1e-5`).
- **Text** is always in double quotes. There are no single-quoted strings.
- **Truths** are `true` and `false`. That's it.
- **`nothing`** is the empty value. A function that doesn't `ret` a value gives `nothing`.
- **Lists** hold anything, including other lists.

### Text

Code inside `{}` in a text is run and put into the text:

```ptl
let name = "Spud"
let age = 3
say "Hi {name}, next year you are {age + 1}!"
```

Escapes: `\n` (new line), `\t` (tab), `\r`, `\0`, `\"`, `\\`, and `\{` / `\}` for a literal
brace. Text can be read by index (`"spud"[0]` is `"s"`), but not changed by index.

### Lists are shared

Lists are shared, like in Python and JavaScript. `let b = a` makes `b` the same list as `a`.
Use `copy(a)` to get a separate list:

```ptl
var a = [1, 2]
let b = a
let c = copy(a)
a += 3
say b # [1, 2, 3]
say c # [1, 2]
```

Indexes start at 0. `xs[-1]` is the last item, `xs[-2]` the one before it. A bad index is
error R205.

### How values print

Text prints as is. Inside a list, text is quoted so you can see where it starts and ends:

```ptl
say ["a", 1, 2.5, true, nothing] # ["a", 1, 2.5, true, nothing]
say 4.0 # 4.0
```

## Names: `let` and `var`

```ptl
let x = 5 # never changes
var n = 0 # can change
n = n + 1
n += 1 # also -= *= /=
```

- `let` makes a name that never changes. Assigning to it is error **E107**, found before the
  program runs. The friendly fix is to make it with `var` instead.
- `var` makes a name that can change.
- A name is made **once per block** and ends with the block (`if`, `for`, `while`, `fn`): sibling blocks may reuse it. Making it again in the same block, or hiding an enclosing block's name, is error **E108**. Changing a name that
  was never made is error **E109** (no accidental new variables from a typo).
- Names are letters, digits and `_`, not starting with a digit, and case sensitive. Keywords
  can't be names (E114).

A `let` list can still have its items changed by index: the name stays the same list, but
the list itself changes. `xs += v` counts as changing the name, so it needs a `var`:

```ptl
let sack = [1, 2, 3]
sack[0] = 9 # fine: the list changes, not the name
say sack # [9, 2, 3]

var basket = ["Russet"]
basket += "Yukon Gold" # on a list, += appends one item (the name must be a var)
remove(basket, "Russet") # takes out the first "Russet"
say basket # ["Yukon Gold"]
```

### Scope

There are two kinds of scope: the top level, and the inside of one `fn` or `test`. Blocks like
`if`, `while` and `for` do **not** make a new scope. Functions can read and change top-level
`var`s. Parameters and names made inside a function are local to it. Loop variables can't be
changed inside the loop (E120).

```ptl
var total = 0

fn add_sack(n)
    total += n
end

add_sack(5)
add_sack(7)
say total # 12
```

## Operators

Loosest first:

| Level | Operators | Notes |
|---|---|---|
| 1 | `or` | short-circuit; both sides must be truths |
| 2 | `and` | short-circuit |
| 3 | `not` | |
| 4 | `== != < > <= >=`, `in`, `not in` | don't chain |
| 5 | `+ -` | |
| 6 | `* / %` | |
| 7 | unary `-` | |
| 8 | `^` | power, right to left |
| 9 | `x[i]`, `f(x)`, `( )`, literals | |

- `7 / 2` is `3`: int divided by int stays an int and rounds toward zero. `7.0 / 2` is `3.5`.
- `%` keeps the sign of the left side. Dividing by zero is error R201.
- `+` with text on either side joins as text: `"n=" + 5` is `"n=5"`.
- `"ab" * 3` is `"ababab"`. `[1] + [2]` is a new list `[1, 2]`.
- `==` and `!=` work on any two values (`1 == 1.0` is true; different types are just not equal).
- `<`, `>`, `<=`, `>=` work on two numbers or on two texts (alphabetical). Anything else is R206.
- Comparisons don't chain: write `a < b and b < c`, not `a < b < c` (E117).
- `x in xs` checks if a list has an item, or if a text contains a smaller text
  (`"ell" in "hello"`).
- `and`, `or`, `not`, `if` and `while` need real truths. There is no "truthiness":
  `if 5` is error R207.
- `=` is never a comparison. `if x = 5` is error E116, and the fix is `==`.

## Statements

### Printing

```ptl
say "x =", 5 # prints several values with a space between, then a newline
write "no newline " # the same, but no newline at the end
say "" # an empty line
```

### if / elif / else

```ptl
let age = 7
if age > 10
    say "big spud"
elif age > 5
    say "medium spud"
else
    say "tiny tater"
end
```

One `end` closes the whole chain.

### Loops

```ptl
for i in 0..3 # 0, 1, 2 (the end is left out)
    say i
end

for x in ["a", "b"] # each item of a list
    say x
end

for ch in "spud" # or each character of a text
    write ch
end
say ""

var n = 3
while n > 0
    n -= 1
end

repeat 2
    say "mash"
end
```

- `a..b` counts from `a` up to, but not including, `b`. It is empty when `a >= b`. To count
  down or by steps, use `for i in range(10, 0, -2)`.
- `break` leaves the innermost loop. `continue` goes to its next round. Using them outside a
  loop is E110.
- There is no forever loop keyword: write `while true` and `break` out.

```ptl
var tries = 0
while true
    tries += 1
    if tries == 3
        break
    end
end
say tries
```

### Functions

```ptl
fn area(w, h)
    ret w * h
end

fn greet(who)
    say "Hello, {who}!"
end

say area(2, 3)
greet("Spud") # a line that is only a call runs it
```

- `fn` is only allowed at the top level. Functions can be called before the line that defines
  them, and they can call themselves (up to 3000 calls deep, then R208).
- `ret value` gives back a value. `ret` alone, or falling off the end, gives `nothing`.
  `ret` outside a function is E111.
- Calling a function that doesn't exist is E105, and calling it with the wrong number of
  arguments is E106. Both are found before the program runs.

### Tests

```ptl
fn double(n)
    ret n * 2
end

say double(21)

test "double works"
    assert double(2) == 4
    assert double(-3) == -6
end
```

- `test "name"` ... `end` is only allowed at the top level.
- `potato run` skips tests. `potato test` runs the top level first, then every test, and
  reports each one. It exits with 1 if any test fails.
- `assert c` stops with R209 "This assert failed: c" when `c` is false. You can use `assert`
  outside tests too.

### Input

`ask(prompt)` prints the prompt, reads one line and gives it back as trimmed text.
`ask_num(prompt)` keeps asking until it gets a number, and gives back an int or a float. If
the input runs out, that is R210.

```
let name = ask("Your name? ")
let n = ask_num("How many potatoes? ")
say "{name} has {n * 2} half potatoes."
```

### The other statements

| Statement | What it does |
|---|---|
| `sleep(500)` | Wait 500 milliseconds (`--no-sleep` or `POTATO_NO_SLEEP=1` skips it) |
| `exit()` / `exit(3)` | Stop the program (with exit code 0, or the code you give) |
| `clear()` | Clear the screen |
| `remove(xs, v)` | Take the first `v` out of the list (R211 if it isn't there) |
| `draw potato` | Draws Spud the potato. Very important. |

`sleep`, `exit`, `clear` and `remove` are statements, not values: `let x = sleep(5)` is E121.

## Built-in functions (the Pantry)

**Text:** `len(x)` (also lists), `upper(t)`, `lower(t)`, `trim(t)`, `split(t)` (on spaces) /
`split(t, sep)`, `join(xs)` / `join(xs, sep)`, `replace(t, old, new)`, `starts_with(t, p)`,
`ends_with(t, p)`, `chars(t)` (a list of characters), `index_of(x, v)` (-1 if missing),
`slice(x, from)` / `slice(x, from, to)` (`to` is left out, negatives count from the end),
`contains(x, v)`.

**Numbers:** `number(t)` (text to int or float), `int(x)` (cuts decimals), `float(x)`,
`text(x)`, `round(x)` (half away from zero), `floor(x)`, `ceil(x)`, `abs(x)`, `sqrt(x)`
(always a float), `min(...)` / `max(...)` (several values or one list), `random(a, b)` (an int
from a to b, both included), `random()` (a float from 0 to 1), `time()` (milliseconds).

**Lists:** `range(a, b)` / `range(a, b, step)` (like `a..b`: the end is left out; a negative
step counts down), `sort(xs)` (numbers or texts, gives a new list), `reverse(x)`, `copy(xs)`,
`pop(xs)` (takes off and gives back the last item, R212 if empty), `pick(xs)` (a random item),
`shuffle(xs)` (a new shuffled list), `sum(xs)`, `type_of(x)`.

**The spud shelf:** `potato()` (a random potato variety), `potato_fact()` (a true potato
fact), `spud()` (the potato emoji), `mash(xs)` (join with no gap), `peel(t)` (trims spaces and
punctuation).

```ptl
say len("spud"), upper("yukon"), split("a,b,c", ",")
say range(0, 5), range(10, 0, -3), slice([1, 2, 3, 4], 1, -1)
say min(3, 1, 2), max([4, 9]), round(2.5), sqrt(16)
say mash(chars("spud")), peel("  spud!! ")
```

## Errors and diagnostics

Problems give the file, the line, a caret under the spot, and a hint. Syntax and check
problems (`E1xx`) stop the program before it runs. Runtime problems (`R2xx`) stop it where
they happen.

```
🥔 Potato problem in farm.ptl, line 2 (while running)
   |
 2 | say "Harvest: " + harvets
   |                   ^^^^^^^ There is no variable called 'harvets'.
   = hint: Did you mean 'harvest'?
```

With `--json` (on `run`, `check` and `test`), every problem is one object with a stable code:

```
{"code": "E116", "severity": "error", "file": "oops.ptl",
 "span": {"line": 3, "col": 6, "len": 1},
 "message": "A single '=' can't go here.",
 "hint": "Use '==' to compare. '=' only changes a variable.",
 "fix": {"span": {"line": 3, "col": 6, "len": 1}, "replacement": "=="}}
```

`fix` is `null` when there is no sure fix. When it is there, replace the text at `span` with
`replacement`. The full list of codes is in [SPEC.md](SPEC.md). Exit codes: `0` fine, `1` a
runtime problem or a failed test, `2` a syntax problem, `3` usage or a missing file, `4` a
needed tool is missing, and `exit(n)` gives `n`.

## The tools

| Command | What it does |
|---|---|
| `potato run f.ptl` | Run a program (`--json`, `--seed N`, `--no-sleep`, `--time`) |
| `potato test f.ptl` | Run the `test` blocks (`--json`) |
| `potato check f.ptl` | Find problems without running (`--json`) |
| `potato fmt f.ptl` | Rewrite in canonical form (`--check` only reports) |
| `potato spec` | Print the whole language |
| `potato migrate old.ptl -o new.ptl` | Rewrite a 1.0 program in 2.0 |
| `potato bake f.ptl --to rust\|js\|python\|asm\|exe` | Transpile, or build a native program |
| `potato race f.ptl` | Bake into every backend, run them all, check they agree |

## The transpilers ("baking")

`potato bake file.ptl --to rust|js|python|asm` writes a stand-alone program. Each backend puts a
small runtime at the top, so the baked program behaves like the interpreter (same printing, same
errors, same random numbers for the same seed). Baked programs read the environment variables
`POTATO_SEED` (random seed) and `POTATO_NO_SLEEP=1` (skip sleeps). Tests are not baked; use
`potato test` for them.

`--to asm` writes x86-64 assembly for Linux (GNU `as`, Intel syntax) with a hand-written runtime
and no libc; `--to exe` also assembles and links it into a native program. Native programs also
read `POTATO_GC_STATS=1` (print what the garbage collector did) and `POTATO_GC_STRESS=n`
(collect every n allocations: a torture test for the collector). One small known difference: a
float raised to a power (such as `2.0 ^ 0.3`) may, rarely, differ in the last printed digit,
because the interpreter uses the C library's `pow`.

`potato race file.ptl` bakes the program into every backend, runs them all with the same seed,
checks that they print the same thing, and shows the race.

## Migrating from 1.0

2.0 is a breaking release. The easy way across is:

```sh
potato migrate old.ptl -o new.ptl    # without -o it prints the new program
potato check new.ptl
```

`migrate` handles everything in the table below. 1.0 forms inside a 2.0 program are error
**E112**, and the hint names the 2.0 form.

| 1.0 "Russet" | 2.0 "Yukon" |
|---|---|
| `print to terminal x`, `print x` | `say x` |
| `yell x` / `whisper x` | `say upper(x)` / `say lower(x)` |
| `new var x = 5` | `let x = 5` (never changes) or `var x = 5` |
| `set x to 5` | `x = 5` |
| `add 1 to x` / `subtract 1 from x` | `x += 1` / `x -= 1` (`+=` on a list appends) |
| `remove v from xs` | `remove(xs, v)` |
| `}`, `end if`, `endfunc` | `end` |
| `if c then` / `if c {` | `if c` |
| `otherwise if c`, `else if c` | `elif c` |
| `otherwise` | `else` |
| `func name a, b` / `func name(a, b)` | `fn name(a, b)` |
| `give back x`, `return x` | `ret x` |
| `call f`, `call f with 1, 2` | `f()`, `f(1, 2)` |
| `length of x`, `NAME of x` | `len(x)`, `NAME(x)` |
| `length(x)` | `len(x)` |
| `chips(t)` | `chars(t)` |
| `random from 1 to 6` | `random(1, 6)` |
| `count i from 1 to 10` | `for i in 1..11` |
| `count i from 1 to 10 by 2` | `for i in range(1, 11, 2)` |
| `for each x in xs` | `for x in xs` |
| `range(1, 5)` (5 included) | `range(1, 6)` (the end is left out) |
| `repeat 3 times` | `repeat 3` |
| `loop do` ... `quit_loop`, `loop forever` | `while true` ... `break` ... `end` |
| `stop`, `quit_loop` | `break` |
| `skip` | `continue` |
| `ask "Name? " into n` | `let n = ask("Name? ")` |
| `ask "Age? " into n as number` | `let n = ask_num("Age? ")` |
| `in con x int` | `let x = int(ask("Enter input: "))` (or `ask_num`) |
| `sleep 500`, `nap 500`, `sleep 2 seconds` | `sleep(500)`, `sleep(2000)` |
| `clear screen` | `clear()` |
| `exit`, `exit 3`, `goodbye` | `exit()`, `exit(3)` |
| `x is y`, `x is not y` | `x == y`, `x != y` |
| `&&`, `\|\|`, `!` | `and`, `or`, `not` |
| `yes` / `no` | `true` / `false` |
| `// comment`, `btw comment` | `# comment` |
| `'raw text'` | `"text"` (use `\{` for a literal brace) |
| `{{` | `\{` |
| `potato tidy` | `potato fmt` |
