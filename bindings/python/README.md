# potatolang-sandbox (Python)

Run untrusted Python 3 code, for example code an LLM agent wrote, in the PotatoLang sandbox.
Zero dependencies: the standard library and `ctypes` over `libptl_sandbox_c`.

- Deny by default: no real disk, network, environment, subprocess or FFI (error `R222`).
- Hard budgets: fuel (`R223`), live heap memory (`R224`), wall time (`R225`), output (`R226`).
  `try`/`except` in the program can never catch these.
- Virtual files (`with open(...)`, `csv`, `json`), typed inputs, Python host tools
  (`tools.NAME(...)`), `collections`, `itertools`, `statistics`, `numpy` on SIMD tensors.
- Every run returns a receipt (`ptl.receipt/1`): result, stdout, fuel, peak memory, tool calls,
  denied capabilities, files written, source SHA-256.
- Compile once, then run in microseconds with `compile()` + `eval_compiled()`, or get just the
  result with `eval_compiled_value()` (raises `SandboxError` on failure).

## Build the library

From the repository root:

```sh
CARGO_TARGET_DIR=potato_lang/target cargo build --release --manifest-path ptl_sandbox_c/Cargo.toml
```

The module finds the library in this order: `$PTL_SANDBOX_LIB`, next to the module (for
wheels: copy `libptl_sandbox_c.so` into `potatolang_sandbox/`), then
`potato_lang/target/release` or `debug` in the repository.

## Use

```python
from potatolang_sandbox import Sandbox

sb = (
    Sandbox.strict_python(fuel=500_000, memory_mb=16, timeout_ms=1000)
    .with_read_only_file("sales.csv", "region,qty\nnorth,3\nsouth,5\n")
    .with_input("bonus", 2)
    .register_tool("get_price", lambda item: {"north": 2.5, "south": 1.0}[item])
)
r = sb.eval("""
import csv
with open("sales.csv") as f:
    rows = list(csv.DictReader(f))
sum(int(r["qty"]) * tools.get_price(r["region"]) for r in rows) + bonus
""")
print(r.ok, r.result, r.fuel_used, r.error)

with sb.compile("sum(range(100))") as prog:   # compile once
    for _ in range(1000):
        sb.eval_compiled(prog)                # fresh state each run, microseconds
    print(sb.eval_compiled_value(prog))       # 4950: no receipt, every budget still holds
sb.close()                                    # frees the native runner (also on __del__)
```

Compiled runs go through a native runner the `Sandbox` keeps: the policy, files and inputs are
parsed once, and the sandbox state, host and VM storage are reset in place before every run
(nothing a run does reaches the next one). Changing the policy, files, inputs or tools makes a
new runner. `eval_compiled_value` raises `SandboxError` (code `R222`, `R223`, `R224`, ...; `EXIT`
for `exit(n)` with `n != 0`). One `Sandbox` may be used from several threads; its runner serves
one call at a time.

## Test

```sh
PYTHONPATH=bindings/python python3 -m unittest discover -s bindings/python/tests -v
PYTHONPATH=bindings/python python3 bindings/python/examples/quickstart.py
```

The C contract (request fields, memory rules, threads) is in
[`ptl_sandbox_c/include/ptl_sandbox.h`](../../ptl_sandbox_c/include/ptl_sandbox.h).
