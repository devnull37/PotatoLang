# @potatolang/sandbox (Node.js / TypeScript)

Run untrusted Python 3 code, for example code an LLM agent wrote, from Node.js in the
PotatoLang sandbox. Zero dependencies.

The client starts one persistent `potato code-mode` worker (a stdio MCP server) and
multiplexes calls to it. Each run gets a fresh VM, heap, virtual filesystem and budget.
Repeated scripts hit the worker's compiled-program cache, so they skip parsing and checking.

- Deny by default: no real disk, network, environment or subprocess (error `R222`).
- Hard budgets: fuel (`R223`), live heap memory (`R224`), wall time (`R225`), output (`R226`).
- Host tools from a declarative manifest (`static`, `echo`, `http_get`), called as
  `tools.NAME(...)` in the program.

## Use

```js
import { Sandbox } from "@potatolang/sandbox";

const sb = await Sandbox.strictPython({
  fuel: 500_000,
  memoryMb: 16,
  timeoutMs: 2000,
  toolsManifest: "examples/code_mode_tools.json", // or the manifest object
});

const r = await sb.eval(
  `import csv
with open("orders.csv") as f:
    rows = list(csv.DictReader(f))
sum(int(r["qty"]) * tools.get_price(r["sku"])["price"] for r in rows)`,
  { files: { "orders.csv": "sku,qty\nspud-001,4\nspud-003,2\n" } },
);
console.log(r.ok, r.result, r.fuel_used, r.cache); // true 18 ... "miss"

await sb.close();
```

`eval` resolves with the `ptl.receipt/1` receipt, also when the program fails
(`r.ok === false`, `r.error.code`). It rejects with `CodeModeError` only for invalid
arguments or a dead worker.

The worker binary is `$PTL_BIN`, else `potato_lang/target/release/potato` (or `debug`) in
the repository, else `potato` on `PATH`. Build it with
`cargo build --release --bin potato` in `potato_lang/`.

## Test

```sh
node bindings/node/test.mjs
```
