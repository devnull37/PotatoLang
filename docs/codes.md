# PotatoLang (ptl) Yukon: diagnostic codes

<!-- Generated from potato_lang/codes.toml by scripts/codes.py. Do not edit. -->

Codes never change meaning. `potato explain CODE [--json]` returns the same explanation.

## E100 — syntax error

Any other syntax problem.

The source must have one unambiguous parse. Split complex expressions into named steps; use brackets for continuation.

Wrong:

```text
print(1) \

```

Right:

```text
print(1)
```

Fix kinds: none.

## E101 — unexpected token

A token that cannot go here.

The parser found a token where another form is required. Repair the earliest unexpected token before later lines.

Wrong:

```text
print(1 + )
```

Right:

```text
print(1 + 2)
```

Fix kinds: machine, maybe.

## E102 — bad text literal

Text that never ends, or a bad escape in text.

Quotes, escapes and f-string braces must balance so text cannot consume surrounding code.

Wrong:

```text
print("never closed)
```

Right:

```text
print("closed")
```

Fix kinds: machine.

## E103 — block not closed

A block (if, while, for, fn, test) never gets its `end`.

Every block needs an explicit end aligned with its header; indentation identifies where the missing end belongs.

Wrong:

```text
let n = 3
if n > 2
    print("big")
```

Right:

```text
let n = 3
if n > 2
    print("big")
end
```

Fix kinds: machine.

Related: E104, E122.

## E104 — stray closer

An `end`, `elif` or `else` with no matching block.

A closer must belong to an open block. Remove an extra end or restore its missing header.

Wrong:

```text
let n = 3
print(n)
end
```

Right:

```text
let n = 3
print(n)
```

Fix kinds: machine.

Related: E103, E122.

## E105 — unknown function

A call to a function that does not exist (did-you-mean).

Calls resolve statically. Use a registered builtin, its Python method form, or define a top-level fn.

Wrong:

```text
let xs = [3, 1]
print(sortd(xs))
```

Right:

```text
print("spud".upper())
let xs = [3, 1]
print(sorted(xs))
```

Fix kinds: machine, maybe.

## E106 — wrong number of arguments

A call with the wrong number of arguments.

Every required parameter needs one argument; defaults supply only optional parameters.

Wrong:

```text
fn area(w, h)
    return w * h
end
print(area(2))
```

Right:

```text
fn area(w, h)
    return w * h
end
print(area(2, 3))
```

Fix kinds: none.

## E107 — let cannot change

Changing a `let` or a parameter (deep: also items, fields and in-place methods).

Values copy on assignment and call. A let and a plain parameter are deeply immutable; use var and return changed values.

Wrong:

```text
let total = 0
total += 5
print(total)
```

Right:

```text
var total = 0
total += 5
print(total)
```

Fix kinds: machine.

Related: E109, E120, W505.

## E108 — name made twice

Making the same name twice in one block, or hiding a name of an enclosing block.

A name ends with the block (if, for, while, fn) that made it, so sibling blocks may reuse it. Inside one block, or inside a block nested in the name's block, a second declaration is an accident: assign the existing var (`x = ...`) or choose another name.

Wrong:

```text
let x = 1
let x = 2
print(x)
```

Right:

```text
let x = 1
let y = 2
print(x, y)
```

Fix kinds: maybe.

## E109 — name never made

Assigning a name that was never made with `let`/`var`.

Assignments update existing names. Declare a new name with let, or var when it changes later.

Wrong:

```text
count = 0
print(count)
```

Right:

```text
let count = 0
print(count)
```

Fix kinds: machine.

## E110 — break/continue outside a loop

`break` or `continue` outside a loop.

break and continue need an enclosing loop to identify where control goes.

Wrong:

```text
break
```

Right:

```text
for i in range(3)
    print(i)
    break
end
```

Fix kinds: none.

## E111 — return outside fn

`return` outside a function.

return exits the enclosing fn. Use print at top level or move the return inside a function.

Wrong:

```text
print("top")
return 5
```

Right:

```text
fn five() -> int
    return 5
end
print(five())
```

Fix kinds: none.

## E112 — foreign or old syntax

Phase-1 or another language's syntax with one meaning (`{}` blocks, `;`, `===`, `++`).

Foreign punctuation is rejected when it could change meaning. The suggested rewrite uses Yukon syntax.

Wrong:

```text
print(1);
```

Right:

```text
print(1)
```

Fix kinds: machine.

## E113 — not a statement

A line that is not a statement (a bare value or an unknown word).

A standalone value has no effect. Print it, bind it, or use it in a larger expression.

Wrong:

```text
42
```

Right:

```text
print(42)
```

Fix kinds: none.

## E114 — keyword used as a name

A keyword used as a name.

Reserved keywords identify syntax and cannot identify bindings. Choose a descriptive non-keyword name.

Wrong:

```text
let for = 3
```

Right:

```text
let four = 3
print(four)
print(1, end="!\n")
```

Fix kinds: machine, maybe.

## E115 — bad number literal

A number that cannot be read (too big, or a name that starts with a digit).

A numeric literal must have valid digits and fit its representation. int is a signed 64-bit value.

Wrong:

```text
let n = 0x
print(n)
```

Right:

```text
let n = 0x1f
print(n)
```

Fix kinds: none.

## E116 — = instead of ==

A single `=` where a comparison was meant.

A condition compares with ==. A single = assigns and cannot serve as a condition.

Wrong:

```text
if 1 = 1
    print(1)
end
```

Right:

```text
if 1 == 1
    print(1)
end
```

Fix kinds: machine.

## E117 — chained comparison (retired)

Retired in Yukon: chained comparisons have Python meaning.

This code is retired. Yukon evaluates chained comparisons as Python does, evaluating middle operands once.

Status: retired. No wrong program emits this code.

Wrong:

```text
# Historical: chained comparisons were rejected.
print(1 < 2 < 3)
```

Right:

```text
print(1 < 2 < 3)
```

Fix kinds: none.

## E118 — bad fn definition

A function defined twice, or not at the top level.

Named functions are unique top-level symbols. Use a top-level fn or a lambda for a local callable.

Wrong:

```text
fn f()
    fn g()
        return 1
    end
end
```

Right:

```text
fn g()
    return 1
end
print(g())
```

Fix kinds: none.

## E119 — bad test definition

A `test` block that is not at the top level, or has no name.

Tests are named top-level blocks. Quote the test name and keep the block outside functions and other tests.

Wrong:

```text
test case
    assert True
end
```

Right:

```text
test "case"
    assert True
end
```

Fix kinds: none.

## E120 — loop variable cannot change

Assigning a loop variable.

Loop variables are immutable iteration values. Bind a separate var if a local calculation needs mutation.

Wrong:

```text
for i in range(3)
    i = 5
    print(i)
end
```

Right:

```text
for i in range(3)
    let j = i + 5
    print(j)
end
```

Fix kinds: none.

## E121 — statement-only call used as a value

A statement-only call (`exit`, `clear`, `time.sleep`) inside an expression.

A statement-only operation does not produce a usable value. Call it as a standalone statement.

Wrong:

```text
let code = exit(0)
print(code)
```

Right:

```text
exit(0)
```

Fix kinds: none.

## E122 — indentation and end disagree

A block body is not 4 spaces deeper than its header, `end` does not align, or a tab is used.

Four-space indentation and explicit end must agree. Checking both catches slips that either alone would miss.

Wrong:

```text
if True
  print(1)
end
```

Right:

```text
if True
    print(1)
end
```

Fix kinds: machine.

## E123 — unknown name

A name (not a call) that does not exist (did-you-mean).

Names must resolve to a declaration. Correct the spelling or declare the value before using it; a name made inside an if, for or while block ends with that block.

Wrong:

```text
let total = 10
print(total, totl)
```

Right:

```text
let total = 10
print(total)
```

Fix kinds: machine, maybe.

## E124 — unused pure result

A bare call to a pure builtin whose result is thrown away (`sorted(xs)`).

Pure operations return new values; discarding one often hides a missing update. Use the result or an in-place var method.

Wrong:

```text
let xs = [2, 1]
sorted(xs)
```

Right:

```text
let xs = [2, 1]
print(sorted(xs))
```

Fix kinds: maybe.

## E125 — reserved

Reserved.

This number is reserved and must not be emitted or reused for another meaning.

Status: reserved. No wrong program emits this code.

Wrong:

```text
# Reserved; no program emits E125.
```

Right:

```text
print(1)
```

Fix kinds: none.

## E126 — unsupported Python feature

`class`, `try`, `with`, `yield`, `async`, `while ... else`, `if __name__ == ...`.

Yukon has records, top-level functions and explicit condition checks. Classes, exceptions, generators and async are unsupported.

Wrong:

```text
yield 1
```

Right:

```text
print(1)
```

Fix kinds: maybe, placeholder.

## E127 — unknown keyword argument

A keyword argument the function does not have.

Keyword names must match the callable signature. Correct the name shown in the diagnostic.

Wrong:

```text
fn greet(name: str, loud: bool = False) -> str
    return name.upper() if loud else name
end
print(greet("spud", shout=True))
```

Right:

```text
fn greet(name: str, loud: bool = False) -> str
    return name.upper() if loud else name
end
print(greet("spud", loud=True))
```

Fix kinds: machine, maybe.

## E128 — positional after keyword

A positional argument after a keyword argument.

Positional arguments must precede keyword arguments, matching Python call syntax.

Wrong:

```text
print(1, sep=" ", 2)
```

Right:

```text
print(1, 2, sep=" ")
```

Fix kinds: none.

## E129 — duplicate field or parameter

A field or parameter name used twice.

Each parameter or field can receive only one value. Remove a duplicate name or duplicate argument.

Wrong:

```text
type P(x: int, x: int)
print(P(1, 2))
```

Right:

```text
type P(x: int, y: int)
print(P(1, 2))
```

Fix kinds: none.

## E130 — bad import

An `import` of a file that does not exist or is not allowed, or an unsupported `edition`.

User imports load a sibling name.ptl file. Missing files, forbidden paths and cyclic imports cannot resolve. An edition (`potato.toml` or `# edition:`) that this compiler does not support cannot be checked.

Wrong:

```text
import no_such_module_here
```

Right:

```text
print(math.sqrt(9.0))
```

Fix kinds: none.

## R200 — runtime problem

Any other problem while running.

The runtime encountered a fault without a more specific code. Read the diagnostic context and report unexpected faults.

Wrong:

```text
# Fallback for an uncategorized runtime fault.
print(1)
```

Right:

```text
print(1)
```

Fix kinds: none.

## R201 — division by zero

Division or modulo by zero (int or float).

Division and modulo require a nonzero divisor. Check the divisor before the operation.

Wrong:

```text
let z = float(len(""))
print(1.5 / z)
```

Right:

```text
let n = len("ab")
print(10 // n, 1 / n, 7 % n, 1.5 / n)
```

Fix kinds: none.

## R202 — number out of range

Int overflow, a non-finite result from finite operands, or NaN.

int is i64. Scalar NaN and new non-finite results from finite operands abort at the operation that creates them.

Wrong:

```text
let big = 9223372036854775807
print(big + int("1"))
```

Right:

```text
let big = 9223372036854775807
print(big - 1, 2 ** 62, 1 << 62, float("inf") + 1.0)
```

Fix kinds: none.

Related: R201, X406.

## R203 — no such variable

A name with no value at run time.

Dynamic execution found a name without a value. Declare it; static resolution usually catches this earlier as E123.

Wrong:

```text
print(missing)
```

Right:

```text
let missing = 1
print(missing)
```

Fix kinds: none.

## R204 — used before it has a value

A local read before its `let`/`var` ran.

A local declaration exists but has not executed on this path. Initialize the local before every possible read.

Wrong:

```text
fn f()
    print(x)
    let x = 1
end
f()
```

Right:

```text
fn f()
    let x = 1
    print(x)
end
f()
```

Fix kinds: none.

## R205 — index out of range

An index outside the list or str, or not an int (names index and length).

Indices must be integers within the container length; negative indices count from the end. Slices clamp their bounds.

Wrong:

```text
var xs = [0]
xs[int("1")] = 5
```

Right:

```text
let xs = [1, 2, 3]
print(xs[2], xs[-3], "abc"[2], xs[1:10])
```

Fix kinds: none.

## R206 — wrong type

Wrong type for an operation or builtin (dynamic code).

Dynamic values must satisfy the operation at runtime. Convert deliberately or narrow with isinstance before the operation.

Wrong:

```text
let data = json.loads("[1, \"a\"]")
print(data[0] - data[1])
```

Right:

```text
let data = json.loads("[1, \"a\"]")
print(str(data[0]) + data[1])
```

Fix kinds: none.

## R207 — not a bool

A condition that is not `True`/`False` (dynamic code).

Conditions require bool; Yukon does not use Python truthiness. Compare explicitly or call bool intentionally.

Wrong:

```text
let flag = json.loads("1")
if flag
    print("yes")
end
```

Right:

```text
let flag = json.loads("true")
if flag
    print("yes")
end
```

Fix kinds: none.

Related: T308.

## R208 — too deep

Recursion deeper than the call limit, or a value nested deeper than 256 containers in a walk that recurses (`<`, `hash`, thread and tool packets).

The call limit and the nesting limit bound stack use. Add a base case or replace deep recursion with a loop; flatten deeply nested data.

Wrong:

```text
fn f(n)
    return f(n + 1)
end
print(f(0))
```

Right:

```text
fn f(n)
    return n + 1
end
print(f(0))
```

Fix kinds: none.

## R209 — assert failed

An `assert` was false (carries `left`/`right` for `==`).

The assertion evaluated to False. Equality assertions report both sides so the mismatch can be repaired.

Wrong:

```text
print("checking")
let xs = [1, 2]
assert len(xs) > 2
```

Right:

```text
let x = 3
assert x == 3, "x should be three"
print("ok")
```

Fix kinds: none.

## R210 — input ran out

`input()` with no more input.

input needs a line of stdin. Supply enough input lines or read_all/read_lines when the input length is unknown.

Wrong:

```text
# stdin is empty
print(input())
```

Right:

```text
print("supply stdin when calling input()")
```

Fix kinds: none.

## R211 — not in list

`xs.index(v)` or `xs.remove(v)` with `v` not in the list.

index and remove require the value to be present. Check membership first when absence is expected.

Wrong:

```text
let xs = [1, 2, 3]
print(xs.index(9))
```

Right:

```text
var xs = [1, 2, 3]
xs.remove(2)
print(xs.index(3), xs)
```

Fix kinds: none.

## R212 — empty

An empty list or str where items are needed (`min([])`, `xs.pop()`).

This operation requires at least one item. Guard with len or provide an appropriate default.

Wrong:

```text
let xs = [int(v) for v in "".split()]
print(max(xs))
```

Right:

```text
let xs = [int(v) for v in "4 9 2".split()]
print(max(xs), min(xs))
```

Fix kinds: none.

## R213 — no real answer

Math with no real answer (sqrt of a negative, range step 0).

This argument lies outside the real-valued operation domain. Check the domain before calling the operation.

Wrong:

```text
let x = float("-1")
print(math.sqrt(x))
```

Right:

```text
let x = float("4")
print(math.sqrt(x))
```

Fix kinds: none.

## R214 — missing key

`d[k]` with `k` not in the dict.

A direct dict lookup requires an existing key. Use get with a default or check membership for expected absence.

Wrong:

```text
let d = {"a": 1}
print(d["b"])
```

Right:

```text
let d = {"a": 1}
print(d.get("b", 0), d["a"], "b" in d)
```

Fix kinds: none.

## R215 — None used

`None` used as a value (dynamic code).

A dynamic value is None where an actual value is required. Check is None before using it.

Wrong:

```text
let v = json.loads("null")
print(v + 1)
```

Right:

```text
let v = json.loads("null")
if v is None
    print("nothing there")
end
```

Fix kinds: none.

## R216 — fail()

The program called `fail(msg)`.

fail intentionally aborts with your message. Use it for violated assumptions; check expected absence without aborting.

Wrong:

```text
fail("age must not be negative")
```

Right:

```text
print("age accepted")
```

Fix kinds: none.

## R217 — bad conversion

A conversion that cannot work (`int("x")`).

The conversion cannot read this input. Use parse_int or parse_float for expected bad input and check for None.

Wrong:

```text
print(float("abc"))
```

Right:

```text
print(int("12"), float("2.5"), parse_int("12x"), parse_float("abc"))
```

Fix kinds: none.

## R218 — I/O error

File not found or another I/O problem.

The I/O operation failed. Check the path, permissions and the operation described in the diagnostic.

Wrong:

```text
print(read_file("no_such_file_here.txt"))
```

Right:

```text
print("check that the file exists before reading it")
```

Fix kinds: none.

## R219 — JSON error

`json.loads` got text that is not JSON.

json.loads requires valid JSON, including quoted object keys. Correct the input JSON before parsing it.

Wrong:

```text
print(json.loads("{bad json"))
```

Right:

```text
print(json.loads("{\"good\": [1]}"))
```

Fix kinds: none.

## R220 — thread faulted

A spawned thread or a `par_map` call stopped with a fault; it is re-raised at `join` (or at the `par_map` call) with the thread's own JSON diagnostic in the hint.

Threads are isolated: a fault ends only that thread, and the parent sees it when it asks for the result. Fix the fault named in the message (the full diagnostic is in the hint), or check inputs before the work is spawned.

Wrong:

```text
fn first(xs)
    return xs[0]
end
let h = spawn first([])
print(h.join())
```

Right:

```text
fn first(xs)
    return xs[0]
end
let h = spawn first([7])
print(h.join())
```

Fix kinds: none.

Related: R221.

## R221 — thread misuse

A thread or channel was used wrongly: joined twice, sent on a closed channel, a value that cannot cross threads, or threads on a tier without them.

A handle can be joined once. Only plain values, tensors, functions and channel ends cross a thread boundary (Python handles cannot). Threads run on the vm and jit tiers.

Wrong:

```text
let tx, rx = chan()
tx.close()
tx.send(1)
```

Right:

```text
let tx, rx = chan()
tx.send(1)
tx.close()
print(rx.recv())
```

Fix kinds: none.

Related: R220.

## R222 — capability denied

A sandboxed program used a side effect its capability policy does not grant (host files, environment, subprocess, network, Python/FFI, threads).

Sandboxes deny ambient authority by default. Read and write the embedder's virtual files, call a registered host tool with tool_call, or ask the embedder to grant the capability.

Wrong:

```text
print(read_file("/etc/passwd"))
```

Right:

```text
print(read_file("data/input.txt"))
```

Fix kinds: none.

Related: R223, R224, R225, R226.

## R223 — fuel exhausted

A sandboxed program used up its fuel budget (loop iterations and calls, in the VM and in native code).

Fuel bounds the work a sandboxed program may do, so an endless loop always stops. Bound the loop or ask the embedder for more fuel.

Wrong:

```text
while True
end
```

Right:

```text
for i in range(3)
    print(i)
end
```

Fix kinds: none.

Related: R225, I700.

## R224 — memory budget exceeded

A sandboxed program's live heap (strings, containers, tensors, virtual files) passed its memory budget.

Large allocations are refused before they happen and growing data stops at the budget, so the host process never runs out of memory. Process smaller pieces or ask for a larger budget.

Wrong:

```text
let s = "a" * 100000000000
print(len(s))
```

Right:

```text
let s = "a" * 10
print(len(s))
```

Fix kinds: none.

Related: I702.

## R225 — wall-time limit exceeded

A sandboxed program ran longer than its wall-time budget, slept past its virtual sleep budget, or was cancelled by its host.

The wall-time budget counts active execution only (time spent waiting for a host tool is excluded). Bound the work or ask for a longer timeout.

Wrong:

```text
while True
end
```

Right:

```text
print("bounded work")
```

Fix kinds: none.

Related: R223, I700.

## R226 — output limit exceeded

A sandboxed program printed more than its output budget.

Output is captured up to the byte limit and the program stops there. Print a summary instead of every item.

Wrong:

```text
while True
    print("x" * 1000)
end
```

Right:

```text
print("summary")
```

Fix kinds: none.

Related: I701.

## T300 — type mismatch

A value of one type where another is expected (expected/found).

The inferred or annotated types disagree. Convert explicitly or use an operation defined for those types.

Wrong:

```text
var xs = [1, 2]
xs += 4
print(xs)
```

Right:

```text
var xs = [1, 2]
xs.append(4)
print(xs)
```

Fix kinds: machine, maybe.

## T301 — None not narrowed

A `T | None` used as `T` before an `is None` check.

Only a None guard narrows T | None to T. Test is None/is not None before the value operation.

Wrong:

```text
let d = {"a": 1}
let v = d.get("a")
print(v + 1)
```

Right:

```text
let d = {"a": 1}
let v = d.get("a")
if v is not None
    print(v + 1)
end
```

Fix kinds: machine.

Related: R215, T305.

## T302 — unknown field

A record field that does not exist (did-you-mean).

Record fields are fixed by their type declaration. Correct the spelling or declare the intended field.

Wrong:

```text
type Point(x: float, y: float)
let p = Point(1.0, 2.0)
print(p.z)
```

Right:

```text
type Point(x: float, y: float)
let p = Point(1.0, 2.0)
print(p.y)
```

Fix kinds: machine.

## T303 — builtin argument type

A builtin called with an argument of the wrong type.

Builtin signatures specify accepted argument types. Convert the argument deliberately rather than relying on coercion.

Wrong:

```text
print(len(5))
```

Right:

```text
print(len("5"))
```

Fix kinds: maybe.

## T304 — inconsistent returns

The `return`s of a function give types that do not join.

Return paths must join to one type, optionally with None. Return consistent types or represent absence with None.

Wrong:

```text
fn pick(flag: bool)
    if flag
        return 1
    end
    return "one"
end
```

Right:

```text
fn pick(flag: bool)
    if flag
        return 1
    end
    return None
end
```

Fix kinds: placeholder.

## T305 — union not allowed

A union other than `T | None`.

Only optional unions T | None exist. Use a record or Any boundary for unrelated alternatives.

Wrong:

```text
fn show(x: int | str) -> str
    return str(x)
end
print(show(1))
```

Right:

```text
fn show(x: int | None) -> str
    return str(x)
end
print(show(1), show(None))
```

Fix kinds: none.

## T306 — unhashable key

A dict key or set item that is not hashable (a list).

Hash keys must be immutable hashable values. Use a tuple instead of a list key.

Wrong:

```text
let d = {[1, 2]: "pair"}
print(d)
```

Right:

```text
let d = {(1, 2): "pair"}
print(d)
```

Fix kinds: maybe.

## T307 — cannot infer empty literal

An empty `[]`/`{}` whose element type nothing fixes.

No later use determines the empty container element type. Add a concrete annotation.

Wrong:

```text
let xs = []
print(len(xs))
```

Right:

```text
let xs: list[int] = []
print(len(xs))
```

Fix kinds: machine, placeholder.

## T308 — not a bool

A non-bool condition where the type is known (no truthiness).

A known non-bool cannot control a branch or loop. Compare explicitly, such as len(xs) > 0.

Wrong:

```text
if 1
    print(1)
end
```

Right:

```text
if 1 != 0
    print(1)
end
```

Fix kinds: machine.

Related: R207.

## T309 — str is immutable

Assigning into a str by index.

str values are immutable even in a var. Build a replacement string with slices and assign the new value.

Wrong:

```text
var s = "cat"
s[0] = "b"
print(s)
```

Right:

```text
var s = "cat"
s = "b" + s[1:]
print(s)
```

Fix kinds: machine, maybe.

## T310 — wrong arity for fn value

A lambda or fn value with the wrong number of parameters.

A function value or lambda must receive its declared number of arguments, just like a named function.

Wrong:

```text
let f = lambda x: x + 1
print(f(1, 2))
```

Right:

```text
let f = lambda x: x + 1
print(f(1))
```

Fix kinds: none.

## X400 — shape mismatch

Tensor shapes that must be equal are not (both shapes shown).

Tensor dimensions must satisfy the declared equalities. Match the supplied shape to the function or operation contract.

Wrong:

```text
print(concatenate([zeros(2, 3), zeros(3, 4)], axis=0))
```

Right:

```text
print(concatenate([zeros(2, 3), zeros(3, 3)], axis=0).shape)
```

Fix kinds: maybe.

## X401 — matmul inner dims

`a @ b` where the inner dims differ.

Matrix multiplication requires the left last dimension to equal the right second-last dimension. Transpose only when intended.

Wrong:

```text
let a = zeros(2, 3)
let b = zeros(2, 3)
print(a @ b)
```

Right:

```text
let a = zeros(2, 3)
let b = zeros(3, 4)
print((a @ b).shape)
```

Fix kinds: maybe.

## X402 — broadcast refused

Shapes outside the strict broadcast rule.

Broadcasting allows equal ranks, scalars, or the last-dimension bias rule. Insert an explicit axis to make intent clear.

Wrong:

```text
let a = zeros(3)
let b = zeros(3, 1)
print(a + b)
```

Right:

```text
let a = zeros(3)
let b = zeros(3, 1)
print(a[:, None] + b)
```

Fix kinds: maybe.

Related: X400, X401.

## X403 — dtype mismatch

Mixed dtypes in one op.

Tensor arithmetic requires matching dtypes. Choose one dtype and cast explicitly with astype.

Wrong:

```text
let a = tensor([1, 2])
let b = tensor([1.0, 2.0])
print(a + b)
```

Right:

```text
let a = tensor([1, 2])
let b = tensor([1.0, 2.0])
print((a.astype(f32) + b).shape)
```

Fix kinds: maybe.

## X404 — bad axis

An axis outside the tensor's rank, or an unknown dim name.

An axis must identify an existing dimension of the tensor. Check rank and the declared symbolic dim names.

Wrong:

```text
let a = zeros(2, 3)
print(sum(a, axis=2))
```

Right:

```text
let a = ones(2, 3)
print(sum(a, axis=1).shape, a.sum(axis=0).shape)
```

Fix kinds: maybe.

## X405 — grad of non-scalar

`grad(f)` where `f` does not return a scalar.

grad differentiates a scalar loss. Reduce vector outputs with sum or mean before differentiating.

Wrong:

```text
let w = ones(3)
let g = grad(lambda v: v * 2.0)(w)
print(g)
```

Right:

```text
let w = ones(3)
let g = grad(lambda v: sum(v * 2.0))(w)
print(g.shape)
```

Fix kinds: maybe.

## X406 — non-finite created

A tensor op made NaN/Inf from finite inputs.

The first tensor operation that creates NaN or Inf aborts at its source. Check its input domain or use a stable formulation.

Wrong:

```text
let z = zeros(3)
let l = log(z)
print(l.shape)
```

Right:

```text
let z = ones(3)
let l = log(z)
print(l.shape)
```

Fix kinds: none.

## X407 — view outlives parent

A view used after its parent was written, or outliving the op.

A view cannot remain live across an invalidating parent write. Finish reading it first or create the view after the write.

Wrong:

```text
var x = zeros(3)
let view = x[:]
x[0] = 1.0
print(view)
```

Right:

```text
var x = zeros(3)
x[0] = 1.0
let view = x[:]
print(view)
```

Fix kinds: maybe.

## X408 — reshape size

`reshape` to a shape with a different element count.

Reshape preserves the number of elements. The product of requested dimensions must equal the original size.

Wrong:

```text
let a = zeros(6)
print(a.reshape(4, 2).shape)
```

Right:

```text
let a = zeros(6)
print(a.reshape(3, 2).shape)
```

Fix kinds: maybe.

## X409 — rearrange pattern

A bad `rearrange` pattern.

A rearrange pattern must account for input axes and preserve their total size. Correct missing or invented axes.

Wrong:

```text
let img = zeros(2, 3, 4, 5)
print(rearrange(img, "B C H W -> B (C H) Q").shape)
```

Right:

```text
let img = zeros(2, 3, 4, 5)
print(rearrange(img, "B C H W -> B (C H W)").shape)
```

Fix kinds: maybe.

## W500 — unused name

A name that is made but never read.

The binding is never read. Remove it or use it; unused names often reveal a typo in another name.

Wrong:

```text
let unused = 5
print("hi")
```

Right:

```text
let used = 5
print(used)
```

Fix kinds: none.

## W501 — unreachable code

Code after `return`, `break`, `continue`, `fail` or `exit`.

Control already left this path. Move the operation before the exit or remove the unreachable code.

Wrong:

```text
fn f()
    return 1
    print(2)
end
print(f())
```

Right:

```text
fn f()
    print(2)
    return 1
end
print(f())
```

Fix kinds: maybe.

## W502 — test without assert

A `test` block with no `assert`.

A test with no assertion cannot verify behavior. Add an assertion for the intended result.

Wrong:

```text
test "double"
    print(2 * 2)
end
```

Right:

```text
test "double"
    assert 2 * 2 == 4
end
```

Fix kinds: none.

## W503 — non-canonical format

The file is not in `potato fmt` form.

Canonical formatting keeps program text stable for guarded edits. Run potato fmt.

Wrong:

```text
print( 1+2 )
```

Right:

```text
print(1 + 2)
```

Fix kinds: machine.

## W504 — var never assigned

A `var` that is never assigned again (use `let`).

This var is never changed. Declare it with let to express deep immutability.

Wrong:

```text
var limit = 10
print(limit)
```

Right:

```text
let limit = 10
print(limit)
```

Fix kinds: machine.

## W505 — mutated copy never read

A copy is changed but never read (aliasing reflex).

Assignment copies values. Changing a local copy does not update its source; read or return the changed copy.

Wrong:

```text
let a = [1, 2]
var b = a
b.append(3)
print(a)
```

Right:

```text
let a = [1, 2]
var b = a
b.append(3)
print(a, b)
```

Fix kinds: none.

## W507 — parameter inferred as Any

An unannotated parameter gets several types from its call sites.

Call sites supply unrelated parameter types, so inference uses Any. Annotate or separate functions to retain static checking.

Wrong:

```text
fn show(x)
    return str(x)
end
print(show(1), show("a"))
```

Right:

```text
fn show(x)
    return str(x)
end
print(show(1), show(2))
```

Fix kinds: maybe.

## W510 — trailing colon

A trailing `:` on a block header.

Blocks use end rather than a trailing colon. The colon is accepted and can be removed without changing meaning.

Wrong:

```text
if True:
    print(1)
end
```

Right:

```text
if True
    print(1)
end
```

Fix kinds: machine.

Related: W511, E122.

## W511 — def

`def f(x):` instead of `fn f(x)`.

def is accepted as a desire path. Canonical named functions start with fn and still close with end.

Wrong:

```text
def double(x)
    return x * 2
end
print(double(4))
```

Right:

```text
fn double(x)
    return x * 2
end
print(double(4))
```

Fix kinds: machine.

Related: W510, E118.

## W512 — single quotes

`'text'` instead of `"text"`.

Single and double quotes mean the same thing. Canonical formatting prints double quotes.

Wrong:

```text
print('spud')
```

Right:

```text
print("spud")
```

Fix kinds: machine.

## W513 — lowercase constant

`true`, `false`, `none`, `nothing` instead of `True`, `False`, `None`.

Python constants are True, False and None. Lowercase foreign spellings are accepted and rewritten.

Wrong:

```text
print(true)
```

Right:

```text
print(True)
```

Fix kinds: machine.

## W514 — module prefix

`np.`, `numpy.`, `torch.`, `F.`, `sys.` prefixes.

Tensor constructors and operations are available without numpy/torch prefixes. Use the builtin name directly.

Wrong:

```text
print(np.zeros(2).shape)
```

Right:

```text
print(zeros(2).shape)
```

Fix kinds: machine.

## W515 — builtin import

`import math`, `import numpy as np`, `from x import y` of builtin modules.

Builtin modules are already present. Removing their imports keeps the same meaning; sibling file imports remain valid.

Wrong:

```text
import math
print(math.sqrt(4))
```

Right:

```text
print(math.sqrt(4))
```

Fix kinds: machine.

## W516 — foreign spelling

`dim=`, `keepdim=`, `Optional[T]`, `T?`, `Callable[[A], B]`, `float32`.

Use Python/NumPy keyword names and Yukon type spellings. The accepted aliases have one canonical equivalent.

Wrong:

```text
fn f(x: Optional[int])
    return x
end
print(f(None))
```

Right:

```text
fn f(x: int | None)
    return x
end
print(f(None))
```

Fix kinds: machine.

## W517 — == None

`x == None` instead of `x is None`.

Only identity checks against None exist. Use is None or is not None to express optional narrowing.

Wrong:

```text
let v = None
print(v == None)
```

Right:

```text
let v = None
print(v is None)
```

Fix kinds: machine.

## W518 — global or pass

`global x` and `pass` are not needed.

Globals are resolved automatically and an empty block needs no pass. These accepted statements can be deleted.

Wrong:

```text
if True
    pass
end
```

Right:

```text
if True
end
```

Fix kinds: machine.

## W519 — str.format

`"{}".format(x)` instead of an f-string.

Use an f-string for formatted text. Fields are expressions and retain the Python format specifiers.

Wrong:

```text
let name = "spud"
print("hi {}".format(name))
```

Right:

```text
let name = "spud"
print(f"hi {name}")
```

Fix kinds: machine.

## W520 — raise

`raise E("m")` instead of `fail("m")`.

fail(msg) is the Yukon spelling for an intentional abort. There is no exception recovery.

Wrong:

```text
raise ValueError("bad")
```

Right:

```text
fail("bad")
```

Fix kinds: machine.

## W521 — else if

`else if c` instead of `elif c`.

The canonical branch header is elif. else if is accepted with the same meaning.

Wrong:

```text
if False
    print(0)
else if True
    print(1)
end
```

Right:

```text
if False
    print(0)
elif True
    print(1)
end
```

Fix kinds: machine.

## W522 — C-style logic

`&&`, `||`, `!x` instead of `and`, `or`, `not x`.

Boolean operators are and, or and not. Accepted symbolic forms are rewritten to those words.

Wrong:

```text
print(True && False)
```

Right:

```text
print(True and False)
```

Fix kinds: machine.

## W550 — softmax into cross_entropy

`cross_entropy` takes logits; the softmax is applied twice.

cross_entropy takes logits and applies its own stable normalization. Passing softmax applies normalization twice.

Wrong:

```text
let logits = randn(4, 3)
let labels = tensor([0, 1, 2, 1])
print(cross_entropy(softmax(logits, axis=1), labels))
```

Right:

```text
let logits = randn(4, 3)
let labels = tensor([0, 1, 2, 1])
print(cross_entropy(logits, labels))
```

Fix kinds: machine, maybe.

Related: W551, X406.

## W551 — log(softmax(x))

Use `log_softmax(x)` (stable).

log_softmax is numerically stable. Taking log of a separately computed softmax can underflow.

Wrong:

```text
let x = randn(2, 3)
print(log(softmax(x, axis=1)))
```

Right:

```text
let x = randn(2, 3)
print(log_softmax(x, axis=1))
```

Fix kinds: machine, maybe.

Related: W550, X406.

## W552 — unseeded randomness in a test

A test uses randomness without `random.seed`.

Seed randomness explicitly in a test to make the expected stream visible and reproducible.

Wrong:

```text
test "random pick"
    let v = random.randint(1, 6)
    assert 1 <= v <= 6
end
print("ok")
```

Right:

```text
test "random pick"
    random.seed(7)
    let v = random.randint(1, 6)
    assert 1 <= v <= 6
end
print("ok")
```

Fix kinds: maybe.

## A600 — target not found

The edit target does not exist (closest names listed).

Symbol edits require an existing selector. Use outline and the closest names to choose the target.

Wrong:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"delete_symbol":"fn missing"}]}
```

Right:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"replace_symbol":"fn f","with":"fn f()\n    print(1)\n    print(1)\nend\n"}]}
```

Fix kinds: none.

## A601 — text matches more than once

`old_text` matches more than once (count and symbols listed).

Text edits must match exactly once in their scope. Narrow with in or explicitly request all matches.

Wrong:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"old_text":"print(1)","new_text":"print(2)"}]}
```

Right:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"old_text":"print(1)","new_text":"print(2)","all":true}]}
```

Fix kinds: none.

## A602 — stale hash

`if_hash` does not match the symbol's current hash.

The symbol changed since it was read. Read show again and review the new content before retrying with its hash.

Wrong:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"replace_symbol":"fn f","if_hash":"000000","with":"fn f()\n    print(1)\n    print(1)\nend\n"}]}
```

Right:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"replace_symbol":"fn f","if_hash":"e87992","with":"fn f()\n    print(1)\n    print(1)\nend\n"}]}
```

Fix kinds: none.

## A603 — result does not parse

The edited file does not parse; nothing was written.

Edits are atomic and must parse. Repair the replacement; the original file is unchanged.

Wrong:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"replace_symbol":"fn f","with":"fn f("}]}
```

Right:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"replace_symbol":"fn f","with":"fn f()\n    print(1)\n    print(1)\nend\n"}]}
```

Fix kinds: none.

Related: A604, A602.

## A604 — result breaks check

The edit adds errors under `require: "check"`; nothing was written.

require: check rejects new check errors. Repair the proposed edit; the original file is unchanged.

Wrong:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"old_text":"print(1)","new_text":"print(missing)","all":true}]}
```

Right:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"old_text":"print(1)","new_text":"print(2)","all":true}]}
```

Fix kinds: none.

Related: A603.

## A605 — overlapping edits

Two edits in one request overlap.

Overlapping edits have ambiguous ordering and are rejected atomically. Combine them into one replacement.

Wrong:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"old_text":"print(1)","new_text":"print(2)","all":true},{"old_text":"print(1)","new_text":"print(3)","all":true}]}
```

Right:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"old_text":"print(1)","new_text":"print(3)","all":true}]}
```

Fix kinds: none.

## A606 — bad selector

A selector that cannot be read.

Selectors use fn NAME, test "NAME", type NAME, let NAME or var NAME, optionally preceded by path::.

Wrong:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"replace_symbol":"function f","with":"fn f()\n    print(1)\n    print(1)\nend\n"}]}
```

Right:

```text
{"schema":"ptl.edit/2","file":"example.ptl","require":"check","edits":[{"replace_symbol":"fn f","with":"fn f()\n    print(1)\n    print(1)\nend\n"}]}
```

Fix kinds: none.

## I700 — timeout

The program ran longer than the time limit.

The configured time budget was exceeded. Bound the work or increase the timeout deliberately.

Wrong:

```text
while True
end
```

Right:

```text
for i in range(3)
    print(i)
end
```

Fix kinds: none.

## I701 — output cap

The program printed more than the output limit.

Output exceeded the configured byte cap. Summarize results or narrow what the program prints.

Wrong:

```text
for i in range(10000000)
    print(i)
end
```

Right:

```text
print("bounded output")
```

Fix kinds: none.

## I702 — memory cap

The program used more than the memory limit.

Memory use exceeded the configured cap. Process smaller batches or avoid materializing huge containers.

Wrong:

```text
let xs = list(range(1000000000))
print(len(xs))
```

Right:

```text
let xs = list(range(10))
print(len(xs))
```

Fix kinds: none.

## I703 — checker recursion cap

The checker hit its recursion limit.

Unbounded recursive inference can keep expanding a type. Add parameter and return annotations, or split deeply nested expressions into named steps.

Wrong:

```text
fn f(x)
    return (f(x), f(x))
end
print(f(1))
```

Right:

```text
fn f(x: int) -> int
    return x
end
print(f(1))
```

Fix kinds: none.

## I799 — internal bug

A bug in potato itself (exit code 70). Please report it.

This is a compiler/tool defect, not an ordinary program fault. Report the smallest input that reproduces it and the version.

Wrong:

```text
# An internal compiler defect; no source program should cause it.
print(1)
```

Right:

```text
# Report the input and potato version when I799 occurs.
print(1)
```

Fix kinds: none.

## P800 — hot function is dynamic

A hot function runs boxed because a type is `Any` (names the source).

Any reaches a hot function. Annotate the source of Any so the native tier can use concrete machine types.

Wrong:

```text
fn square(x)
    return x * x
end
let value = json.loads("2")
print(square(value))
```

Right:

```text
fn square(x: int) -> int
    return x * x
end
let value = int(json.loads("2"))
print(square(value))
```

Fix kinds: maybe.

## P801 — copy because storage is shared

A write copied a big value whose storage was shared.

A write copies a shared buffer under value semantics. Avoid retaining an unnecessary copy across a hot write.

Wrong:

```text
var a = ones(100)
let b = a
a[0] = 2.0
print(a, b)
```

Right:

```text
var a = ones(100)
a[0] = 2.0
print(a)
```

Fix kinds: none.

## P802 — op breaks fusion

An op stops loop fusion of tensor kernels.

This operation forms a fusion boundary. Compute it outside the elementwise chain when doing so preserves intent.

Wrong:

```text
let x = ones(3)
print(relu(x + (x @ x)))
```

Right:

```text
let x = ones(3)
let product = x @ x
print(relu(x + product))
```

Fix kinds: none.

## P803 — list growth in hot loop

A list grows one item at a time in a hot loop.

Repeated list growth allocates in the hot loop. Construct the final list with a comprehension when possible.

Wrong:

```text
var xs: list[int] = []
for i in range(100)
    xs.append(i * i)
end
print(xs)
```

Right:

```text
let xs = [i * i for i in range(100)]
print(xs)
```

Fix kinds: none.

## P804 — boundary check in hot loop

A dynamic-to-typed boundary check repeats in a hot loop.

A dynamic-to-typed boundary check repeats in a hot loop. Convert or narrow once before the loop.

Wrong:

```text
let xs = json.loads("[1, 2]")
var total = 0
for _ in range(1000000)
    total += xs[0]
end
print(total)
```

Right:

```text
let xs: list[int] = json.loads("[1, 2]")
var total = 0
for _ in range(1000000)
    total += xs[0]
end
print(total)
```

Fix kinds: none.

## P805 — non-contiguous view copied

A non-contiguous view was copied for a kernel.

A non-contiguous view was copied. Keep the hot path contiguous when the algorithm permits it.

Wrong:

```text
let x = ones(2, 3).T
print(x.reshape(6))
```

Right:

```text
let x = ones(2, 3)
print(x.reshape(6))
```

Fix kinds: none.

## P900 — python not available

libpython could not be loaded at run time (nothing links it at build time).

Python interop loads a shared libpython with dlopen on first use. Install python3-dev / libpython3.x or set PTL_PYTHON_LIB to its path; a VIRTUAL_ENV is honored.

Wrong:

```text
import py "math" as m
print(m.pi)  # PTL_PYTHON_LIB=/nonexistent
```

Right:

```text
import py "math" as m
print(m.pi)  # libpython found
```

Fix kinds: none.

## P901 — python import failed

An import of a Python module that Python cannot import.

The module is not installed in the Python that was loaded (check VIRTUAL_ENV and the package name), or a tensor was passed to Python without numpy installed.

Wrong:

```text
import py "no_such_module" as m
```

Right:

```text
import py "math" as m
```

Fix kinds: none.

## P902 — python raised an exception

A Python call raised; the text is the Python exception, the hint its traceback.

Python exceptions are faults (no try/except). Fix the arguments, or check them before the call.

Wrong:

```text
import py "math" as m
print(m.sqrt(-1.0))
```

Right:

```text
import py "math" as m
print(m.sqrt(4.0))
```

Fix kinds: none.

## P903 — python value cannot convert

A value cannot cross the ptl/Python boundary (record, function, NaN, int over 64 bits, numpy dtype without a tensor type).

Only None, bool, int, float, str, list, tuple, dict, set, tensors and Python objects cross. Cast numpy data first, e.g. x.astype("float64").

Wrong:

```text
import py "math" as m
fn f(x)
    return x
end
print(m.floor(f))
```

Right:

```text
import py "math" as m
print(m.floor(2.5))
```

Fix kinds: none.

## P910 — invalid C declaration

A C ABI declaration has an invalid or missing signature.

Annotate every parameter and return; use extern "library" fn name(...) -> type = "symbol", closed by end.

Wrong:

```text
extern "c" fn c_abs(x) -> i32 = "abs"
end
```

Right:

```text
extern "c" fn c_abs(x: i32) -> i32 = "abs"
end
print(c_abs(-1))
```

Fix kinds: none.

## P911 — C library or symbol unavailable

The C library or named symbol could not be loaded.

Install the library, use an explicit path, and expose unmangled C symbols.

Wrong:

```text
extern "c" fn missing() -> int = "ptl_missing_c_symbol"
end
print(missing())
```

Right:

```text
extern "c" fn c_abs(x: i32) -> i32 = "abs"
end
print(c_abs(-1))
```

Fix kinds: none.

## P912 — C boundary value invalid

A C boundary value has the wrong width, string encoding, or buffer lifetime.

Strings are borrowed only during calls. Use ptr for nullable pointers, check ranges, and free only live ptl-owned buffers.

Wrong:

```text
extern "c" fn c_abs(x: i32) -> i32 = "abs"
end
print(c_abs(2147483648))
```

Right:

```text
extern "c" fn c_abs(x: i32) -> i32 = "abs"
end
print(c_abs(-1))
```

Fix kinds: none.

## P913 — C export unavailable

An exported function cannot be baked to the requested C ABI library.

Exports need explicit scalar or string signatures and a fully native implementation without mutable module dependencies.

Wrong:

```text
var state = 1
export fn ptl_state() -> int
    return state
end
# potato bake source.ptl --to lib
```

Right:

```text
export fn ptl_add(a: int, b: int) -> int
    return a + b
end
```

Fix kinds: none.

