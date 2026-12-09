"""potatolang_sandbox quickstart: run untrusted Python in a sub-millisecond sandbox.

Build the library once, from the repository root:
  CARGO_TARGET_DIR=potato_lang/target cargo build --release --manifest-path ptl_sandbox_c/Cargo.toml
Then:
  PYTHONPATH=bindings/python python3 bindings/python/examples/quickstart.py
"""

import time

from potatolang_sandbox import Sandbox, version

print(f"potatolang sandbox {version()}")

# 1. A strict sandbox: no disk, network, env or subprocess; fuel, memory, time and output budgets.
sb = (
    Sandbox.strict_python(fuel=500_000, memory_mb=16, timeout_ms=1000)
    .with_read_only_file("data/sales.csv", "region,qty,price\nnorth,3,2.5\nsouth,5,1.0\nnorth,2,4.0\n")
    .with_input("currency", "AED")
    .register_tool("fx_rate", lambda code: {"AED": 1.0, "USD": 3.6725}[code])
)

# 2. Agent-written code: files, collections, numpy, host tools. The last expression is the result.
code = """import csv
import numpy as np
from collections import Counter

with open("data/sales.csv", newline="") as f:
    rows = list(csv.DictReader(f))
qty = Counter()
for r in rows:
    qty[r["region"]] += int(r["qty"])
revenue = np.array([int(r["qty"]) * float(r["price"]) for r in rows])
rate = tools.fx_rate(currency)
{"by_region": dict(qty), "revenue": float(np.sum(revenue)) * rate, "currency": currency}
"""
r = sb.eval(code)
print("result:", r.result)
print(f"ok={r.ok} fuel={r.fuel_used} peak={r.memory_peak_bytes}B elapsed={r.elapsed_ms:.3f}ms tools={[c['name'] for c in r.tool_calls]}")

# 3. Escapes are refused with stable codes, and try/except cannot hide them.
for attack in [
    "import subprocess\nsubprocess.run(['cat', '/etc/passwd'])",
    "try:\n    open('/etc/shadow').read()\nexcept Exception:\n    pass",
    "while True:\n    pass",
    "x = 'a' * 10**9",
]:
    bad = sb.eval(attack)
    print(f"blocked {bad.error.code}: {attack.splitlines()[0]!r}")

# 4. Compile once, run many times in microseconds (fresh VM, heap and budget each run).
with sb.compile(code) as prog:
    sb.eval_compiled(prog)
    n = 1000
    t = time.perf_counter()
    for _ in range(n):
        out = sb.eval_compiled(prog)
    per = (time.perf_counter() - t) / n * 1e6
    print(f"eval_compiled: {per:.1f} us per run from Python, result {out.result['revenue']}")
