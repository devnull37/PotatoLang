```
      .-~~~~~~-.          ___     _        _       _
    .'  o    .  '.       | _ \___| |_ __ _| |_ ___| |   __ _ _ _  __ _
   /  .   ___  o  \      |  _/ _ \  _/ _` |  _/ _ \ |__/ _` | ' \/ _` |
  |  o   (o o)   . |     |_| \___/\__\__,_|\__\___/____\__,_|_||_\__, |
  |      \___/  o  |                                             |___/
   \  .        .  /
    '.  o   .   .'       PotatoLang 2.0.0 "Yukon"
      '-.......-'        the one built for agents
```

**The language your agent gets right the first time, and it runs 20x faster than Python.**

That sentence is the goal, and this README says which parts are measured and which are not yet.
Every number below comes from a measurements file in this repo, and it is named next to the number.

## What it is

PotatoLang (ptl) Yukon is Python 3 with three changes that make it safe for agents: every block
closes with `end`, names are made with `let` (never changes) or `var` (can change), and values
copy instead of sharing. There are no classes, no `try` and no imports to guess.
Types are optional; typed code gets native speed. Tensors and autodiff are built in.
The whole language is one page: [SPEC.md](SPEC.md), or `potato spec`.

Every problem comes back as one line (or JSON) with a stable code and, often, a ready-made fix,
so an agent can check, fix and test in a loop. Programs run on a bytecode VM with a tiered JIT,
and `potato bake --to exe` makes a native program through gcc.

## Guides

- [Evaluate ptl](docs/guides/evaluating-ptl.md)
- [From Python](docs/guides/from-python.md)
- [Performance](docs/guides/performance.md)
- [Coding agents](docs/guides/agents.md)
- [Team adoption](docs/guides/team-adoption.md)

## Install and build

On Linux or macOS, install the latest release without Rust or `sudo`:

```sh
curl -fsSL https://raw.githubusercontent.com/devnull37/PotatoLang/main/scripts/install.sh | sh
potato new demo && cd demo           # main.ptl, a test and AGENTS.md
potato run main.ptl
potato spec                          # the whole language on one page
```

For a pinned version, set `PTL_VERSION=v2.0.0` before `sh` in the install command. See [install details](docs/install.md) for checksums, offline installs, upgrades and source builds. `potato bake --to exe` also needs GCC on Linux.

Or try the [playground](https://devnull37.github.io/PotatoLang/) (the interpreter, in WebAssembly).

## A 30-second tour

```ptl
type Spud(name: str, grams: int)

fn total(bag: list[Spud]) -> int
    var sum = 0
    for s in bag
        sum += s.grams
    end
    return sum
end

let bag = [Spud("Russet", 200), Spud("Yukon Gold", 150)]
print(f"{len(bag)} spuds, {total(bag)} g")        # 2 spuds, 350 g

var w = randn(3, 1)                                # tensors and autodiff are built in
let x = randn(8, 3)
let y = x @ tensor([[1.0], [2.0], [3.0]])
fn loss(w: tensor) -> float
    return mean((x @ w - y) ** 2)
end
for _ in range(100)
    w -= 0.1 * grad(loss)(w)
end

test "total adds grams"
    assert total(bag) == 350
end
draw potato
```

`potato run tour.ptl` runs it, `potato test tour.ptl` runs the `test` blocks, `potato fmt` prints the one
canonical form. If you write `x = 1` instead of `let x = 1`, you get this, not a surprise at run time:

```text
main.ptl:12:5-10 E107 `total` is a let, it cannot change; fix(machine) 11:5-8 => var
```

## Speed

Measured on a shared 8-vCPU VPS with CPython 3.13.5, best-of-7 fresh processes. Numbers vary with load;
raw samples are in the files named.

**VM and JIT against CPython** (default tier, includes startup and compilation, best time over best
time; `bench/perf` from [yukon_p5/measurements.txt](potato_lang/tests/yukon_p5/measurements.txt),
`bench/speed` from the P6 "AFTER" table in [yukon_p6/measurements.txt](potato_lang/tests/yukon_p6/measurements.txt)):

| Workload | Speedup vs CPython |
|---|---|
| `bench/perf` fib | 15.74x |
| `bench/perf` loop3m | 27.45x |
| `bench/speed` fib | 14.86x |
| `bench/speed` loops | 21.58x |
| `bench/speed` strings | 7.15x |
| `bench/speed` lists | 8.28x |

The four `bench/speed` workloads have a best-time geomean of 11.7x.
**The 20x claim is not met for all programs.** [yukon_p6/measurements.txt](potato_lang/tests/yukon_p6/measurements.txt)
says it directly: the plain-code 20x target stays open, and no all-program 20x result may be advertised.
Typed kernels alone reach 27.21x (fib(32)) and 19.30x (loop3m) in
[yukon_p4/measurements.txt](potato_lang/tests/yukon_p4/measurements.txt), which is two kernels, not a suite.

**Native (`potato bake --to exe`, optimizing C through gcc) against C and Rust**
([yukon_p8/measurements.txt](potato_lang/tests/yukon_p8/measurements.txt), P8b, median whole-process ms,
long sizes where C runs at least 300 ms; goal: ptl at most 1.0x of both C and Rust):

| Task | ptl | C | Rust | ptl/C | ptl/Rust |
|---|---|---|---|---|---|
| fib(41) | 34.240 | 1041.265 | 1586.276 | 0.033x | 0.022x |
| loop3m | 1424.158 | 1046.929 | 969.664 | 1.360x | 1.469x |
| nbody | 2128.615 | 873.092 | 381.947 | 2.438x | 5.573x |
| spectral-norm | 3481.801 | 730.832 | 1232.915 | 4.764x | 2.824x |
| mandelbrot | 926.533 | 601.448 | 791.424 | 1.541x | 1.171x |
| binary-trees | 3867.047 | 852.722 | 2350.273 | 4.535x | 1.645x |
| list-sort | 396.807 | 954.945 | 321.223 | 0.416x | 1.235x |
| points | 5.101 | 607.178 | 2.991 | 0.008x | 1.705x |

**The native goal is not met**: ptl is at or below both C and Rust on 1 of 8 long tasks (2 of 8 at the original
sizes). The fib and points rows are won by compiler tricks (recursion optimization, a closed form for an affine loop),
not by faster general code. The file lists what still costs time (checked arithmetic, copy-on-write list headers).

**ML against PyTorch CPU** ([yukon_m6/measurements-2.txt](potato_lang/tests/yukon_m6/measurements-2.txt), two
threads each, same initial weights and data, best / median):

| Task | ptl | PyTorch 2.8.0 CPU | ptl / PyTorch (best) |
|---|---|---|---|
| MNIST epoch (784-128-10, Adam, batch 64), seconds | 1.357 / 1.752 | 2.235 / 2.907 | 0.607x |
| linear regression, ms | 3.743 / 4.440 | 33.407 / 42.962 | 0.112x |
| MLP, ms | 5.395 / 8.039 | 79.281 / 105.884 | 0.068x |
| CNN, ms | 6.821 / 8.149 | 68.401 / 84.430 | 0.100x |
| char bigram, ms | 3.558 / 4.051 | 51.282 / 69.259 | 0.069x |
| k-means, ms | 0.525 / 0.649 | 3.888 / 5.466 | 0.135x |

All pass the goal of ptl time at most 1.0x PyTorch time. The small examples include a narrower PyTorch scope
(training and evaluation only), as the file explains, so read those ratios as "comfortably faster", not as exact factors.

The first-try pass rate for agents is a release gate ([docs/DESIGN-YUKON.md](docs/DESIGN-YUKON.md), section 7.3) with
a harness in `bench/agents/`. This README does not claim a pass rate: no measurements file reports it yet.

## Built for agents

```sh
potato check f.ptl --json     # one JSON document: code, span, message, hint, fix
potato fix f.ptl              # apply the sure ("machine") fixes, re-check, repeat (at most 5 passes)
potato test f.ptl --json      # NDJSON test events
potato explain E107           # what a code means, with a wrong and a right example
potato profile f.ptl --json   # ranked hot spots with P8xx notes and a suggested fix
potato outline f.ptl          # symbols with guarded-edit hashes (see also `potato show`, `potato edit`)
```

- **MCP is opt-in.** `potato mcp` is a stdio MCP server (spec, check, fix, fmt, run, test, outline, show, edit,
  profile, repl). Nothing starts it for you and nothing switches an agent to ptl: the developer adds it to their
  agent's config on purpose.
- **LSP.** `potato lsp` gives diagnostics with quick-fix actions, hover, go to definition, symbols, formatting and
  completion. The [VS Code extension](editors/vscode/) uses it.
- **Docs for models.** `potato docs --llms` and `--llms-full`; [llms.txt](llms.txt); `potato new` writes an `AGENTS.md`.
- The loop an agent follows: `check --json`, `fix`, `test --json`, `run`.

## Batteries, no installs

`json`, `csv`, files, `os`/`path`/`glob`, `re`, `datetime`, `requests`, `subprocess`, `random`, `time` and a few
`plot` helpers are built in, with tensors and autodiff (`grad`, `adam`, `batches`, `conv2d`). `potato spec --section builtins`
lists them. Examples in [examples/](examples/) and [examples/ml/](examples/ml/).

## Python interop

```ptl
import py "numpy" as np
let a = np.arange(6)
print(a.sum())
```

Python modules load on first use (set `PTL_PYTHON_LIB` or `VIRTUAL_ENV` if needed). Plain values cross by value,
NumPy arrays become tensors, other objects stay handles. This runs on the VM tier (the JIT and native code call it
through the VM), and Python cannot call back into ptl yet. Errors have codes P900 to P903.

## Packages and editions

```sh
potato add <git-url|path>[@rev]    # pins the full commit and installs
potato install --locked            # verifies every sha256 in potato.lock
```

`potato.lock` pins a sha256 of each package tree; nothing runs at install (no build scripts). There is no registry yet.
Set `edition = "2026"` in `potato.toml` (or `# edition: 2026` atop a file): code of a supported edition keeps building,
and a breaking change ships only in a new edition.

## Threads

```ptl
fn square(n: int) -> int
    return n * n
end

let h = spawn square(7)
print(h.join())                       # 49
print(par_map(square, [1, 2, 3, 4]))  # [1, 4, 9, 16], in input order
let tx, rx = chan()
```

Threads are isolated: values are moved or copied across, never shared, so there are no data races.
They run on the VM and JIT tiers; `PTL_THREADS=n` caps how many run at once. Not yet: select over channels,
deadlock detection and shared state.

## Easter eggs

Spud lives. `draw potato` draws him, `spud()` and `potato_fact()` talk, `potato fact` tells a true fact, and the
errors keep their friendly voice (`--pretty`). Try `potato` with no arguments for the menu, and
`potato race examples/fibonacci.ptl` to watch the backends race.

## Coming from 1.0 "Russet"

2.0 is a breaking release. `potato migrate old.ptl -o new.ptl` rewrites 1.0 code. The 1.0 words (`say`,
`otherwise`, `give back`, `count i from`) are gone. The Rust, JavaScript, Python and hand-written x86-64
assembly bakers from 1.0 are still in `potato bake`; `legacy/` keeps the original Windows transpiler builds.
See [CHANGELOG.md](CHANGELOG.md).

## Hacking on PotatoLang

```
potato_lang/          the Rust crate: parser, checker, VM, JIT glue, CLI, bakers (src/backends/)
ptl_rt/ ptl_vm/       runtime values and the register VM
ptl_jit/              the Cranelift JIT and code cache
ptl_tensor/           tensor kernels and autodiff
bench/                perf, speed, native and agents suites
examples/             example programs with .out golden output
SPEC.md               the language on one page          docs/DESIGN-YUKON.md   the design and WP notes
editors/vscode/       VS Code extension                 launch-video/          the launch video, made with code
```

```sh
cd potato_lang
cargo test --release -- --test-threads=2
```

## License

Apache 2.0. See [LICENSE](LICENSE).
