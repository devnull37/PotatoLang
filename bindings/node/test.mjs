// End-to-end tests of @potatolang/sandbox over a real `potato code-mode` worker.
// Run: node bindings/node/test.mjs   (needs potato_lang/target/release/potato, or PTL_BIN)

import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { CodeModeClient, CodeModeError, Sandbox, findPotato } from "./index.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const MANIFEST = join(HERE, "..", "..", "examples", "code_mode_tools.json");

describe("Sandbox over potato code-mode", () => {
  let sb;
  before(async () => {
    sb = await Sandbox.strictPython({ fuel: 200_000, memoryMb: 16, timeoutMs: 2000, toolsManifest: MANIFEST });
  });
  after(async () => {
    await sb.close();
  });

  test("finds the binary and lists three tools", async () => {
    assert.ok(findPotato().endsWith("potato") || findPotato().endsWith("potato.exe"));
    const tools = await sb.listTools();
    assert.deepEqual(tools.map((t) => t.name), ["run_code", "check_code", "sandbox_info"]);
  });

  test("runs Python and returns a ptl.receipt/1 receipt", async () => {
    const r = await sb.eval("xs = [x * x for x in range(10)]\nprint('n', len(xs))\n{'sum': sum(xs)}\n");
    assert.equal(r.schema, "ptl.receipt/1");
    assert.equal(r.ok, true, JSON.stringify(r));
    assert.deepEqual(r.result, { sum: 285 });
    assert.equal(r.stdout, "n 10\n");
    assert.equal(r.limits.fuel, 200_000);
    assert.equal(r.source_sha256.length, 64);
  });

  test("files, inputs, Counter and numpy", async () => {
    const code = `import csv
import numpy as np
from collections import Counter
with open("orders.csv", newline="") as f:
    rows = list(csv.DictReader(f))
c = Counter(r["sku"] for r in rows)
q = np.array([float(r["qty"]) for r in rows])
{"by_sku": dict(c), "total": float(np.sum(q)) * scale}
`;
    const r = await sb.runCode(code, { files: { "orders.csv": "sku,qty\na,2\nb,1\na,5\n" }, inputs: { scale: 10 } });
    assert.equal(r.ok, true, JSON.stringify(r));
    assert.deepEqual(r.result, { by_sku: { a: 2, b: 1 }, total: 80 });
  });

  test("host tools from the example manifest", async () => {
    const r = await sb.eval("p = tools.get_price('spud-002')\nc = tools.get_customer(7)\n[p['name'], p['price'] * 2, c['tier']]\n");
    assert.equal(r.ok, true, JSON.stringify(r));
    assert.deepEqual(r.result, ["Yukon Gold", 7.5, "silver"]);
    assert.deepEqual(r.tool_calls.map((t) => t.name), ["get_price", "get_customer"]);
  });

  test("escapes and runaway code come back as failed receipts", async () => {
    const cases = [
      ["import subprocess\nsubprocess.run(['id'])\n", "R222"],
      ["print(open('/etc/passwd').read())\n", "R222"],
      ["import os\ntry:\n    os.listdir('/')\nexcept Exception:\n    pass\n", "R222"],
      ["while True:\n    pass\n", "R223"],
      ["x = 'a' * 100000000\n", "R224"],
    ];
    const receipts = await Promise.all(cases.map(([code]) => sb.eval(code)));
    receipts.forEach((r, i) => {
      assert.equal(r.ok, false);
      assert.equal(r.error.code, cases[i][1], JSON.stringify(r));
    });
    // A call may lower the budget, never raise it.
    const low = await sb.eval("while True:\n    pass\n", { fuel: 500 });
    assert.equal(low.fuel_used, 500);
    const high = await sb.eval("while True:\n    pass\n", { fuel: 10 ** 12 });
    assert.equal(high.fuel_used, 200_000);
  });

  test("concurrent calls are multiplexed and repeated scripts hit the compiled cache", async () => {
    const code = "total = 0\nfor i in range(n):\n    total += i\ntotal\n";
    const runs = await Promise.all(Array.from({ length: 24 }, (_, i) => sb.eval(code, { inputs: { n: i % 4 } })));
    runs.forEach((r, i) => {
      const n = i % 4;
      assert.equal(r.result, [0, 0, 1, 3][n], JSON.stringify(r));
    });
    assert.equal(runs.filter((r) => r.cache === "hit").length, 20);
    const info = await sb.info();
    assert.equal(info.compiled_cache.capacity, 64);
    assert.ok(info.compiled_cache.hits >= 20, JSON.stringify(info.compiled_cache));
  });

  test("check_code reports diagnostics without running", async () => {
    const good = await sb.check("x = 1\nprint(x)\n");
    assert.equal(good.ok, true);
    const bad = await sb.check("def f(a: int) -> int:\n    return a\n\nf('x')\n");
    assert.equal(bad.ok, false);
    assert.equal(bad.diagnostics[0].line, 4);
    const ptl = await sb.check("let x = 1\nx = 2\n", { dialect: "ptl" });
    assert.equal(ptl.ok, false);
  });

  test("invalid arguments reject with CodeModeError", async () => {
    await assert.rejects(sb.eval("1", { dialect: "cobol" }), CodeModeError);
    await assert.rejects(sb.request("no/such/method"), (e) => e instanceof CodeModeError && e.code === -32601);
  });
});

describe("CodeModeClient lifecycle", () => {
  test("inline manifests, close() and calls after close", async () => {
    const client = await CodeModeClient.start({
      fuel: 50_000,
      toolsManifest: { tools: [{ name: "echo", description: "echo", kind: "echo" }] },
    });
    const r = await client.runCode("tools.echo({'a': [1, 2]})");
    assert.deepEqual(r.result, { a: [1, 2] });
    const info = await client.sandboxInfo();
    assert.equal(info.limits.fuel, 50_000);
    assert.equal(info.tools[0].name, "echo");
    await client.close();
    assert.equal(client.closed, true);
    await client.close(); // twice is fine
    await assert.rejects(client.runCode("1"), CodeModeError);
  });

  test("a missing binary fails clearly", () => {
    const old = process.env.PTL_BIN;
    process.env.PTL_BIN = "/nonexistent/potato";
    try {
      assert.throws(() => new CodeModeClient(), /PTL_BIN/);
    } finally {
      if (old === undefined) delete process.env.PTL_BIN;
      else process.env.PTL_BIN = old;
    }
  });
});
