"""End-to-end tests of potatolang_sandbox over the real libptl_sandbox_c.

Run: PYTHONPATH=bindings/python python3 -m unittest discover -s bindings/python/tests -v
"""

import ctypes
import json
import os
import tempfile
import time
import unittest
from pathlib import Path

from potatolang_sandbox import (
    BudgetExceededError,
    CapabilityDeniedError,
    CompileError,
    CompiledProgram,
    PotatoError,
    Receipt,
    Sandbox,
    SandboxError,
    SandboxRunError,
    Workspace,
    WorkspaceSnapshot,
    _load,
    library_path,
    version,
)


SALES_CSV = "region,qty,price\nnorth,3,2.5\nsouth,5,1.0\nnorth,2,4.0\n"


class LibraryTests(unittest.TestCase):
    def test_library_loads_and_reports_a_version(self):
        self.assertTrue(library_path().is_file())
        self.assertRegex(version(), r"^\d+\.\d+\.\d+")

    def test_unknown_request_fields_are_refused(self):
        lib = _load()
        ptr = lib.ptl_sandbox_eval_json(json.dumps({"code": "1", "shell": "rm -rf /"}).encode())
        try:
            r = json.loads(ctypes.string_at(ptr))
        finally:
            lib.ptl_sandbox_free_string(ptr)
        self.assertFalse(r["ok"])
        self.assertEqual(r["error"]["code"], "A606")
        self.assertIn("shell", r["error"]["message"])

    def test_null_and_bad_json_requests_give_receipts(self):
        lib = _load()
        for arg in (None, b"{not json", b"[1, 2]"):
            ptr = lib.ptl_sandbox_eval_json(arg)
            try:
                r = json.loads(ctypes.string_at(ptr))
            finally:
                lib.ptl_sandbox_free_string(ptr)
            self.assertEqual((r["schema"], r["ok"], r["error"]["code"]), ("ptl.receipt/1", False, "A606"), r)


class EvalTests(unittest.TestCase):
    def test_cold_eval_returns_the_last_expression_and_stdout(self):
        r = Sandbox.strict_python().eval("xs = [x * x for x in range(5)]\nprint('sum', sum(xs))\n{'n': len(xs), 'max': max(xs)}\n")
        self.assertTrue(r.ok, r.raw_json)
        self.assertEqual(r.exit_code, 0)
        self.assertEqual(r.result, {"n": 5, "max": 16})
        self.assertEqual(r.stdout, "sum 30\n")
        self.assertGreater(r.fuel_used, 0)
        self.assertEqual(len(r.source_sha256), 64)
        self.assertIsNone(r.error)
        self.assertIsInstance(r, Receipt)
        self.assertEqual(json.loads(r.raw_json)["schema"], "ptl.receipt/1")

    def test_ptl_dialect(self):
        r = Sandbox.strict().eval("var total = 0\nfor i in range(4)\n    total += i\nend\ntotal\n")
        self.assertTrue(r.ok, r.raw_json)
        self.assertEqual(r.result, 6)

    def test_inputs_are_typed_globals(self):
        sb = Sandbox.strict_python().with_input("prices", {"spud": 2.5, "yam": 4.0}).with_input("qty", 3)
        r = sb.eval("{k: v * qty for k, v in prices.items()}")
        self.assertTrue(r.ok, r.raw_json)
        self.assertEqual(r.result, {"spud": 7.5, "yam": 12.0})

    def test_with_open_on_virtual_csv_and_json_files(self):
        sb = (
            Sandbox.strict_python()
            .with_read_only_file("data/sales.csv", SALES_CSV)
            .with_read_only_file("cfg.json", json.dumps({"currency": "AED", "min_qty": 3}))
        )
        code = """import csv, json
from collections import Counter
with open("cfg.json") as f:
    cfg = json.load(f)
with open("data/sales.csv", newline="") as f:
    rows = list(csv.DictReader(f))
by_region = Counter()
for r in rows:
    by_region[r["region"]] += int(r["qty"])
revenue = sum(int(r["qty"]) * float(r["price"]) for r in rows)
with open("out/summary.json", "w") as f:
    json.dump({"revenue": revenue}, f)
{"currency": cfg["currency"], "regions": dict(by_region), "big": [k for k, v in by_region.items() if v >= cfg["min_qty"]], "revenue": revenue}
"""
        r = sb.eval(code)
        self.assertTrue(r.ok, r.raw_json)
        self.assertEqual(r.result, {"currency": "AED", "regions": {"north": 5, "south": 5}, "big": ["north", "south"], "revenue": 20.5})
        self.assertEqual(json.loads(r.files["out/summary.json"]), {"revenue": 20.5})

    def test_writable_virtual_files_never_touch_the_disk(self):
        with tempfile.TemporaryDirectory(dir=os.path.expanduser("~/.cache")) as d:
            target = Path(d) / "pwn.txt"
            sb = Sandbox.strict_python().with_virtual_text("notes.txt", "a\n")
            r = sb.eval(f"with open('notes.txt', 'a') as f:\n    f.write('b\\n')\nread_file('notes.txt')\n")
            self.assertTrue(r.ok, r.raw_json)
            self.assertEqual((r.result, r.files), ("a\nb\n", {"notes.txt": "a\nb\n"}))
            r = sb.eval(f"with open({str(target)!r}, 'w') as f:\n    f.write('owned')\n")
            self.assertEqual(r.error_code, "R222", r.raw_json)
            self.assertFalse(target.exists())

    def test_read_only_files_refuse_writes(self):
        r = Sandbox.strict_python().with_read_only_file("ro.txt", "x").eval("with open('ro.txt', 'w') as f:\n    f.write('y')\n")
        self.assertEqual(r.error_code, "R222", r.raw_json)

    def test_numpy_simd_tensors(self):
        code = """import numpy as np
a = np.array([[1.0, 2.0], [3.0, 4.0]])
b = np.ones((2, 2))
c = a @ b + np.eye(2) * 10
{"shape": list(c.shape), "sum": float(np.sum(c)), "mean": float(np.mean(a)), "dot": float(np.dot(np.array([1.0, 2.0]), np.array([3.0, 4.0]))), "max": float(np.max(np.maximum(a, 2.5)))}
"""
        r = Sandbox.strict_python().eval(code)
        self.assertTrue(r.ok, r.raw_json)
        self.assertEqual(r.result, {"shape": [2, 2], "sum": 40.0, "mean": 2.5, "dot": 11.0, "max": 4.0})

    def test_deterministic_receipts(self):
        code = "import random\nprint(random.random())\n[random.randint(1, 100) for _ in range(5)]\n"
        a = Sandbox.strict_python(seed=7).eval(code)
        b = Sandbox.strict_python(seed=7).eval(code)
        c = Sandbox.strict_python(seed=8).eval(code)
        self.assertTrue(a.ok, a.raw_json)
        self.assertEqual((a.result, a.stdout, a.fuel_used, a.source_sha256), (b.result, b.stdout, b.fuel_used, b.source_sha256))
        self.assertNotEqual(a.result, c.result)
        self.assertTrue(a.deterministic)

    def test_check_errors_have_positions(self):
        # annotations are not checked, as in Python; a wrong operation is
        r = Sandbox.strict_python().eval("def f(a: int) -> int:\n    return a\n\nf('x') + 1\n")
        self.assertFalse(r.ok)
        self.assertEqual(r.error.line, 4, r.raw_json)
        with self.assertRaises(SandboxRunError):
            r.raise_for_error()


class SecurityTests(unittest.TestCase):
    def assertFault(self, code, expected, sb=None):
        r = (sb or Sandbox.strict_python()).eval(code)
        self.assertFalse(r.ok, r.raw_json)
        self.assertEqual(r.error_code, expected, r.raw_json)
        self.assertEqual(r.exit_code, 4 if expected in ("R223", "R224", "R225", "R226") else 1)
        return r

    def test_host_file_subprocess_os_and_env_are_denied(self):
        r = self.assertFault("print(open('/etc/passwd').read())\n", "R222")
        self.assertTrue(any(d.startswith("filesystem:") for d in r.capabilities_denied), r.capabilities_denied)
        r = self.assertFault("import subprocess\nsubprocess.run(['id'])\n", "R222")
        self.assertTrue(any(d.startswith("subprocess:") for d in r.capabilities_denied), r.capabilities_denied)
        self.assertFault("import os\nprint(os.listdir('/'))\n", "R222")
        self.assertFault("import os\nprint(os.environ)\n", "R222")
        self.assertFault("import requests\nrequests.get('https://example.com')\n", "R222")

    def test_infinite_loop_runs_out_of_fuel(self):
        r = self.assertFault("while True:\n    pass\n", "R223", Sandbox.strict_python(fuel=50_000))
        self.assertEqual(r.fuel_used, 50_000)

    def test_wall_time_stops_jitted_code(self):
        sb = Sandbox.strict_python(fuel=10**15, timeout_ms=100)
        t = time.perf_counter()
        self.assertFault("def spin(n: int) -> int:\n    i = 0\n    while True:\n        i += 1\n    return i\n\nspin(1)\n", "R225", sb)
        self.assertLess(time.perf_counter() - t, 5.0)

    def test_memory_bomb_hits_the_heap_budget(self):
        self.assertFault("x = 'a' * 100000000\nprint(len(x))\n", "R224", Sandbox.strict_python(memory_mb=8))
        self.assertFault("xs = []\nwhile True:\n    xs.append([0] * 1000)\n", "R224", Sandbox.strict_python(memory_mb=8, fuel=10**9))

    def test_output_flood_hits_the_output_budget(self):
        self.assertFault("while True:\n    print('flood' * 100)\n", "R226", Sandbox.strict_python(output_kb=4, fuel=10**9))

    def test_try_except_cannot_swallow_sandbox_faults(self):
        r = self.assertFault("import os\ntry:\n    print(os.listdir('/'))\nexcept Exception:\n    print('swallowed')\n", "R222")
        self.assertNotIn("swallowed", r.stdout)
        self.assertFault("try:\n    while True:\n        pass\nexcept:\n    pass\nprint('after')\n", "R223", Sandbox.strict_python(fuel=20_000))
        self.assertFault("try:\n    x = 'a' * 100000000\nexcept Exception:\n    x = ''\n", "R224", Sandbox.strict_python(memory_mb=8))


class ToolTests(unittest.TestCase):
    def test_python_host_tools(self):
        calls = []

        def get_price(item):
            calls.append(item)
            return {"spud": 2.5, "yam": 4.0}[item]

        sb = Sandbox.strict_python().register_tool("get_price", get_price).register_tool("tax", lambda amount, rate: round(amount * rate, 2))
        r = sb.eval("total = sum(tools.get_price(i) for i in ['spud', 'yam', 'spud'])\n{'total': total, 'tax': tools.tax(total, 0.05)}\n")
        self.assertTrue(r.ok, r.raw_json)
        self.assertEqual(r.result, {"total": 9.0, "tax": 0.45})
        self.assertEqual(calls, ["spud", "yam", "spud"])
        self.assertEqual([c["name"] for c in r.tool_calls], ["get_price"] * 3 + ["tax"])
        self.assertTrue(all(c["ok"] for c in r.tool_calls))

    def test_tool_exceptions_are_catchable_tool_errors(self):
        def boom(x):
            raise ValueError(f"no item {x}")

        sb = Sandbox.strict_python().register_tool("lookup", boom)
        r = sb.eval("tools.lookup(3)\n")
        self.assertFalse(r.ok)
        self.assertEqual(r.error_code, "R218", r.raw_json)
        self.assertIn("no item 3", r.error.message)
        r = sb.eval("try:\n    tools.lookup(3)\n    out = 'no'\nexcept Exception as e:\n    out = 'caught'\nout\n")
        self.assertEqual(r.result, "caught", r.raw_json)
        self.assertFalse(r.tool_calls[0]["ok"])

    def test_unregistered_tools_are_denied(self):
        r = Sandbox.strict_python().register_tool("a", lambda: 1).eval("tools.b()\n")
        self.assertEqual(r.error_code, "R222", r.raw_json)

    def test_tool_results_that_are_not_json_fail_cleanly(self):
        r = Sandbox.strict_python().register_tool("obj", lambda: object()).eval("tools.obj()\n")
        self.assertEqual(r.error_code, "R218", r.raw_json)

    def test_keyboard_interrupt_in_a_tool_is_raised_after_the_run(self):
        def stop():
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            Sandbox.strict_python().register_tool("stop", stop).eval("tools.stop()\n")


class CompiledTests(unittest.TestCase):
    def test_compiled_runs_match_eval_and_are_fast(self):
        sb = Sandbox.strict_python().with_input("n", 10)
        code = "def tri(k):\n    return k * (k + 1) // 2\n[tri(i) for i in range(n)]\n"
        cold = sb.eval(code)
        with sb.compile(code) as prog:
            self.assertIsInstance(prog, CompiledProgram)
            self.assertEqual(prog.source_sha256, cold.source_sha256)
            warm = sb.eval_compiled(prog)
            self.assertTrue(warm.ok, warm.raw_json)
            self.assertEqual((warm.result, warm.stdout, warm.fuel_used), (cold.result, cold.stdout, cold.fuel_used))
            # Fresh state every run.
            for _ in range(20):
                self.assertEqual(sb.eval_compiled(prog).result, cold.result)
            runs = 500
            t = time.perf_counter()
            for _ in range(runs):
                sb.eval_compiled(prog)
            per_run_us = (time.perf_counter() - t) / runs * 1e6
            t = time.perf_counter()
            for i in range(20):
                sb.eval(f"# cold {i}\n" + code)
            cold_us = (time.perf_counter() - t) / 20 * 1e6
        print(f"\n    eval {cold_us:.1f} us/run, eval_compiled {per_run_us:.1f} us/run (from Python, incl. JSON)")
        self.assertLess(per_run_us, cold_us)
        self.assertLess(per_run_us, 5000)
        self.assertTrue(prog.closed)
        with self.assertRaises(ValueError):
            sb.eval_compiled(prog)

    def test_compiled_runs_have_isolated_state_and_files(self):
        sb = Sandbox.strict_python().with_virtual_text("log.txt", "")
        with sb.compile("with open('log.txt', 'a') as f:\n    f.write('run\\n')\nread_file('log.txt')\n") as prog:
            self.assertEqual([sb.eval_compiled(prog).result for _ in range(3)], ["run\n"] * 3)

    def test_compiled_programs_take_tools_and_new_inputs(self):
        sb = Sandbox.strict_python().with_input("ids", [1, 2]).register_tool("double", lambda x: 2 * x)
        prog = sb.compile("[tools.double(i) for i in ids]\n")
        self.assertEqual(sb.eval_compiled(prog).result, [2, 4])
        # Other input values still give the right answer (compiled again for that run).
        self.assertEqual(sb.with_input("ids", [5]).eval_compiled(prog).result, [10])
        del prog  # __del__ frees it

    def test_compile_errors_raise(self):
        with self.assertRaises(CompileError) as cm:
            Sandbox.strict_python().compile("def f(:\n")
        self.assertFalse(cm.exception.receipt.ok)
        self.assertTrue(cm.exception.receipt.error.code)

    def test_denied_capabilities_stay_denied_when_compiled(self):
        sb = Sandbox.strict_python()
        with sb.compile("import os\ntry:\n    print(os.listdir('/'))\nexcept Exception:\n    pass\nprint('escaped')\n") as prog:
            for _ in range(2):
                r = sb.eval_compiled(prog)
                self.assertEqual(r.error_code, "R222", r.raw_json)
                self.assertNotIn("escaped", r.stdout)

    def test_low_level_compile_api(self):
        lib = _load()
        err = ctypes.c_void_p()
        handle = lib.ptl_sandbox_compile(b"1 + 2", b"py", ctypes.byref(err))
        self.assertTrue(handle)
        self.assertIsNone(err.value)
        ptr = lib.ptl_sandbox_eval_compiled_json(handle, None)
        try:
            self.assertEqual(json.loads(ctypes.string_at(ptr))["result"], 3)
        finally:
            lib.ptl_sandbox_free_string(ptr)
            lib.ptl_sandbox_free_program(handle)
        handle = lib.ptl_sandbox_compile(b"1 +", b"cobol", ctypes.byref(err))
        self.assertFalse(handle)
        self.assertTrue(err.value)
        lib.ptl_sandbox_free_string(err.value)
        lib.ptl_sandbox_free_program(None)
        lib.ptl_sandbox_free_string(None)


class RunnerTests(unittest.TestCase):
    """Compiled runs go through a native runner the sandbox keeps and resets in place."""

    def test_eval_compiled_value_returns_the_result(self):
        with Sandbox.strict_python().with_input("n", 4) as sb:
            with sb.compile("sum(i * i for i in range(n))\n") as prog:
                self.assertEqual(sb.eval_compiled_value(prog), 14)
                self.assertEqual(sb.eval_compiled(prog).result, 14)
            with sb.compile("print('x')\n") as prog:
                self.assertIsNone(sb.eval_compiled_value(prog))
            with sb.compile("{'a': [1, 2.5, 'z', None, True]}\n") as prog:
                self.assertEqual(sb.eval_compiled_value(prog), {"a": [1, 2.5, "z", None, True]})

    def test_eval_compiled_value_raises_sandbox_errors(self):
        sb = Sandbox.strict_python(fuel=50_000)
        cases = {
            "R222": "import os\nos.listdir('/')\n",
            "R223": "i = 0\nwhile True:\n    i += 1\n",
            "R224": "x = 'a' * 100_000_000\nlen(x)\n",
            "EXIT": "exit(3)\n",
        }
        for code, src in cases.items():
            with sb.compile(src) as prog:
                for _ in range(2):
                    with self.assertRaises(SandboxError) as cm:
                        sb.eval_compiled_value(prog)
                    self.assertEqual(cm.exception.code, code, src)
                    self.assertIsInstance(cm.exception, Exception)
        # A fault never outlives its run.
        with sb.compile("40 + 2\n") as prog:
            self.assertEqual(sb.eval_compiled_value(prog), 42)

    def test_runs_are_isolated(self):
        sb = Sandbox.strict_python().with_virtual_text("log.txt", "start\n")
        src = "import random\nwith open('log.txt', 'a') as f:\n    f.write('run\\n')\nprint(random.random())\nread_file('log.txt')\n"
        with sb.compile(src) as prog:
            first = sb.eval_compiled(prog)
            for _ in range(5):
                r = sb.eval_compiled(prog)
                self.assertEqual((r.result, r.stdout, r.files), (first.result, first.stdout, first.files))
                self.assertEqual(sb.eval_compiled_value(prog), "start\nrun\n")

    def test_policy_changes_rebuild_the_runner(self):
        sb = Sandbox.strict_python()
        with sb.compile("i = 0\nwhile i < 10_000:\n    i += 1\ni\n") as prog:
            self.assertEqual(sb.eval_compiled_value(prog), 10_000)
            sb.fuel = 1_000
            with self.assertRaises(SandboxError) as cm:
                sb.eval_compiled_value(prog)
            self.assertEqual(cm.exception.code, "R223")
            sb.fuel = 1_000_000
            self.assertEqual(sb.eval_compiled(prog).result, 10_000)
        with sb.with_read_only_file("ro.txt", "abc").compile("read_file('ro.txt')\n") as prog:
            self.assertEqual(sb.eval_compiled_value(prog), "abc")
            sb.with_read_only_file("ro.txt", "xyz")
            self.assertEqual(sb.eval_compiled_value(prog), "xyz")
        sb.close()
        sb.close()

    def test_tools_on_the_runner(self):
        calls = []
        sb = Sandbox.strict_python().register_tool("double", lambda x: calls.append(x) or 2 * x)
        with sb.compile("tools.double(3) + tools.double(4)\n") as prog:
            for _ in range(3):
                r = sb.eval_compiled(prog)
                self.assertEqual(r.result, 14, r.raw_json)
                self.assertEqual([c["call_id"] for c in r.tool_calls], [1, 2])
                self.assertEqual(sb.eval_compiled_value(prog), 14)
        self.assertEqual(calls, [3, 4] * 6)

        def stop(_x):
            raise KeyboardInterrupt

        sb.register_tool("double", stop)
        with sb.compile("tools.double(1)\n") as prog:
            with self.assertRaises(KeyboardInterrupt):
                sb.eval_compiled_value(prog)

    def test_threads_share_one_sandbox(self):
        import threading

        sb = Sandbox.strict_python()
        prog = sb.compile("total = 0\nfor i in range(200):\n    total += (i * 31) % 17\ntotal\n")
        want = sb.eval_compiled_value(prog)
        errors = []

        def work():
            try:
                for _ in range(50):
                    assert sb.eval_compiled_value(prog) == want
                    assert sb.eval_compiled(prog).result == want
            except BaseException as e:  # reported below
                errors.append(e)

        threads = [threading.Thread(target=work) for _ in range(4)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(errors, [])
        prog.close()

    def test_value_path_is_fast(self):
        sb = Sandbox.strict_python()
        with sb.compile("1 + 2 * 3\n") as prog:
            for _ in range(200):
                sb.eval_compiled_value(prog)
            runs = 3000
            t = time.perf_counter()
            for _ in range(runs):
                sb.eval_compiled_value(prog)
            value_us = (time.perf_counter() - t) / runs * 1e6
            t = time.perf_counter()
            for _ in range(runs):
                sb.eval_compiled(prog)
            receipt_us = (time.perf_counter() - t) / runs * 1e6
        print(f"\n    eval_compiled_value {value_us:.1f} us/run, eval_compiled {receipt_us:.1f} us/run (from Python)")
        self.assertLess(value_us, 1000)

    def test_low_level_runner_api(self):
        lib = _load()
        err = ctypes.c_void_p()
        prog = lib.ptl_sandbox_compile_json(b'{"code": "x + 1", "inputs": {"x": 41}}', ctypes.byref(err))
        self.assertTrue(prog)
        # A runner takes no code; unknown fields and bad inputs are refused.
        for bad in (b'{"code": "1"}', b'{"shell": 1}', b"{not json", b'{"tools": ["t"]}'):
            runner = lib.ptl_sandbox_runner_new(bad, ctypes.byref(err))
            self.assertFalse(runner, bad)
            self.assertEqual(json.loads(ctypes.string_at(err.value))["error"]["code"], "A606")
            lib.ptl_sandbox_free_string(err.value)
        runner = lib.ptl_sandbox_runner_new(b'{"inputs": {"x": 41}}', ctypes.byref(err))
        self.assertTrue(runner)
        self.assertIsNone(err.value)
        ok = ctypes.c_int(-1)
        for _ in range(3):
            ptr = lib.ptl_sandbox_runner_run_compiled_value(runner, prog, ctypes.byref(ok))
            self.assertEqual((ok.value, ctypes.string_at(ptr)), (1, b"42"))
            lib.ptl_sandbox_free_string(ptr)
            ptr = lib.ptl_sandbox_runner_run_compiled(runner, prog)
            self.assertEqual(json.loads(ctypes.string_at(ptr))["result"], 42)
            lib.ptl_sandbox_free_string(ptr)
        # NULL objects give errors, never crashes.
        ptr = lib.ptl_sandbox_runner_run_compiled_value(None, prog, ctypes.byref(ok))
        self.assertEqual((ok.value, json.loads(ctypes.string_at(ptr))["code"]), (0, "A606"))
        lib.ptl_sandbox_free_string(ptr)
        ptr = lib.ptl_sandbox_runner_run_compiled(runner, None)
        self.assertEqual(json.loads(ctypes.string_at(ptr))["error"]["code"], "A606")
        lib.ptl_sandbox_free_string(ptr)
        lib.ptl_sandbox_runner_free(runner)
        lib.ptl_sandbox_runner_free(None)
        lib.ptl_sandbox_free_program(prog)


if __name__ == "__main__":
    unittest.main()


class WorkspaceTests(unittest.TestCase):
    def test_turns_keep_variables_functions_and_files(self):
        with Sandbox.strict_python().with_virtual_text("data.csv", "a,b\n1,2\n3,4\n").workspace() as ws:
            self.assertIsInstance(ws, Workspace)
            r = ws.eval("import numpy as np\nrows = csv.read_dicts('data.csv')\nw = np.ones((4, 4))")
            self.assertTrue(r.ok, r.raw_json)
            r = ws.eval("def score(xs): return len(xs) * float(np.mean(w))\nscore(rows)")
            self.assertEqual(r.result, 2.0, r.raw_json)
            r = ws.eval("with open('out.txt', 'w') as f: f.write(str(score(rows)))")
            self.assertTrue(r.ok, r.raw_json)
            self.assertEqual(r.files, {"out.txt": "2.0"})
            self.assertEqual(ws.eval("read_file('out.txt') + '!'").result, "2.0!")
            self.assertEqual(ws.variables(), ["rows", "w", "f"])
            # A turn in PotatoLang syntax sees the same state.
            self.assertEqual(ws.eval("len(rows) + 1", dialect="ptl").result, 3)

    def test_failed_turns_roll_back(self):
        ws = Sandbox.strict_python(fuel=50_000).workspace()
        ws.eval("xs = [1, 2]\nd = {'k': 1}").raise_for_error()
        for bad, code in (
            ("1 // 0", "R201"),
            ("open('/etc/hostname').read()", "R222"),
            ("while True:\n    pass", "R223"),
            ("big = 'a' * 100000000", "R224"),
            ("syntax error here", None),
        ):
            r = ws.eval(f"xs.append(3)\nd['k'] = 2\nwith open('n.txt', 'w') as fh: fh.write('x')\n{bad}")
            self.assertFalse(r.ok, bad)
            if code:
                self.assertEqual(r.error_code, code, r.raw_json)
            self.assertEqual(ws.eval("[xs, d]").result, [[1, 2], {"k": 1}], bad)
            self.assertFalse(ws.eval("read_file('n.txt')").ok, "the file write rolled back")
        ws.close()
        self.assertTrue(ws.closed)

    def test_snapshot_fork_restore_reset(self):
        ws = Sandbox.strict_python().workspace()
        ws.eval("import numpy as np\nxs = [0]\nm = np.zeros((2, 2))").raise_for_error()
        snap = ws.snapshot()
        self.assertIsInstance(snap, WorkspaceSnapshot)
        forks = [snap.fork() for _ in range(5)]
        for i, f in enumerate(forks):
            f.eval(f"xs.append({i})\nm[0, 0] = {i}.0\nwith open('f.txt', 'w') as fh: fh.write('{i}')").raise_for_error()
        for i, f in enumerate(forks):
            self.assertEqual(f.eval("[xs, float(m[0, 0]), read_file('f.txt')]").result, [[0, i], float(i), str(i)])
            f.close()
        self.assertEqual(ws.eval("[xs, float(np.sum(m))]").result, [[0], 0.0])
        ws.eval("xs.append(99)\ny = 1").raise_for_error()
        ws.restore(snap)
        self.assertEqual(ws.eval("xs").result, [0])
        self.assertEqual(ws.variables(), ["xs", "m"])
        ws.reset()
        self.assertEqual(ws.variables(), [])
        self.assertFalse(ws.eval("xs").ok)
        # Snapshots of another workspace cannot be restored here.
        other = Sandbox.strict_python().workspace()
        with self.assertRaises(ValueError):
            other.restore(snap)
        snap.close()
        with self.assertRaises(ValueError):
            snap.fork()
        t = time.perf_counter()
        for _ in range(200):
            ws.snapshot().close()
        per = (time.perf_counter() - t) / 200
        self.assertLess(per, 0.005, f"snapshot+close took {per * 1e6:.1f} us")

    def test_tools_in_workspaces_and_forks(self):
        calls = []

        def price(i):
            calls.append(i)
            return i * 10

        ws = Sandbox.strict_python().register_tool("price", price).workspace()
        ws.eval("total = tools.price(1)").raise_for_error()
        fork = ws.snapshot().fork()
        r = fork.eval("total += tools.price(2)\ntotal")
        self.assertEqual(r.result, 30, r.raw_json)
        self.assertEqual(ws.eval("total").result, 10)
        self.assertEqual(calls, [1, 2])
        # A failing tool fails (and rolls back) the turn.
        r = ws.eval("total = 0\ntools.missing()")
        self.assertEqual(r.error_code, "R222", r.raw_json)
        self.assertEqual(ws.eval("total").result, 10)

    def test_a_tool_cannot_reenter_its_workspace(self):
        holder = {}

        def reenter():
            r = holder["ws"].eval("1")
            return r.error_code

        ws = Sandbox.strict_python().register_tool("reenter", reenter).workspace()
        holder["ws"] = ws
        r = ws.eval("tools.reenter()")
        self.assertEqual(r.result, "A606", r.raw_json)
        holder.clear()

    def test_a_tool_that_calls_its_own_sandbox_gets_a606(self):
        sb = Sandbox.strict_python()
        seen = []

        def again():
            try:
                return sb.eval("1").result
            except SandboxError as e:
                seen.append(e.code)
                return "busy"

        sb.register_tool("again", again)
        self.assertEqual(sb.eval("tools.again()").result, "busy")
        with sb.compile("tools.again()") as program:
            self.assertEqual(sb.eval_compiled(program).result, "busy")
        self.assertEqual(seen, ["A606", "A606"])
        # close() in a tool takes effect after the run
        sb.register_tool("close", sb.close)
        self.assertTrue(sb.eval("tools.close()").ok)

    def test_errors_and_receipts_can_be_pickled_and_noted(self):
        import contextlib
        import pickle

        @contextlib.contextmanager
        def scope():
            yield

        with Sandbox.strict_python() as sb:
            with sb.compile("1 / 0") as program:
                with self.assertRaises(SandboxError) as cm:
                    with scope():
                        sb.eval_compiled_value(program)
                cm.exception.add_note("a note")
            r = pickle.loads(pickle.dumps(sb.eval("1 / 0")))
            self.assertEqual(r.error.code, "R201")
            self.assertEqual(pickle.loads(pickle.dumps(cm.exception)).code, "R201")

    def test_stderr_is_in_every_receipt(self):
        code = "import sys\nprint('e', file=sys.stderr)\nprint('o')\n1"
        with Sandbox.strict_python() as sb, sb.compile(code) as program, sb.workspace() as ws:
            for r in (sb.eval(code), sb._eval_json(code), sb.eval_compiled(program), ws.eval(code)):
                self.assertEqual((r.stdout, r.stderr, r.result), ("o\n", "e\n", 1))
                self.assertEqual(json.loads(r.raw_json)["stderr"], "e\n")

    def test_every_way_to_run_gives_the_same_result(self):
        cases = {
            "10 ** 30": 10**30,
            "[1, 10 ** 30]": [1, 10**30],
            "{'a': -10 ** 30}": {"a": -(10**30)},
            "float('inf')": "inf",
            "[float('nan')]": "[nan]",
            "'a\\x00b'": "a\x00b",
            "'line\\n'": "line\n",
            "{1: 2, None: 3}": {"1": 2, "null": 3},
            "(1, 2)": [1, 2],
            "{1, 2}": "{1, 2}",
            "b'ab'": "b'ab'",
            "1 + 2j": "(1+2j)",
            "import numpy as np\nnp.arange(3)": [0, 1, 2],
            "import numpy as np\nnp.int64(5)": 5,
            "import numpy as np\n{'m': np.eye(2), 'n': [np.float32(1.5)]}": {"m": [[1.0, 0.0], [0.0, 1.0]], "n": [1.5]},
        }
        with Sandbox.strict_python() as sb, sb.workspace() as ws:
            for code, expected in cases.items():
                with sb.compile(code) as program:
                    got = [
                        sb.eval(code).result,
                        sb._eval_json(code).result,
                        sb.eval_compiled(program).result,
                        ws.eval(code).result,
                        sb.eval_value(code),
                        sb.eval_compiled_value(program),
                        ws.eval_value(code),
                    ]
                self.assertEqual(got, [expected] * len(got), code)

    def test_fake_pyobject_does_not_abort_python_host(self):
        src = (
            "class PyObject:\n"
            "    def __init__(self, a, b):\n"
            "        self.a = a\n"
            "        self.b = b\n"
            "h = PyObject('x', 0)\n"
            "xs = [h, 1]\n"
            "print(xs[0] + 1)\n"
        )
        r = Sandbox.strict_python().eval(src)
        self.assertFalse(r.ok)
        self.assertEqual(r.error_code, "R206", r.raw_json)

    def test_cross_thread_workspace_single_char_strings(self):
        import threading
        ws = Sandbox.strict_python().workspace()
        ws.eval("ch = 'xyz'[1]\nempty = ''").raise_for_error()
        errors = []

        def worker():
            try:
                for _ in range(15):
                    r = ws.eval("t = [ch, empty, ch]\nlen(t)")
                    if not r.ok or r.result != 3:
                        errors.append(r.raw_json)
            except Exception as exc:
                errors.append(str(exc))

        t = threading.Thread(target=worker)
        t.start()
        other = Sandbox.strict_python()
        for _ in range(15):
            r = other.eval("s = 'y' * 64\nlen([s[i % 64] for i in range(64)])")
            self.assertTrue(r.ok and r.result == 64, r.raw_json)
        t.join()
        ws.close()
        self.assertEqual(errors, [])

    def test_python_objects_move_between_threads(self):
        import threading
        code = (
            "class Node:\n    def __init__(self, v, next=None): self.v, self.next = v, next\n"
            "    def __iter__(self):\n        n = self\n        while n: yield n.v; n = n.next\n"
            "class Odd(ValueError): pass\n"
            "head = None\nfor i in range(5): head = Node(i, head)\nhead.loop = head\n"
        )
        use = "head = Node(len(list(head)), head)\ntry: raise Odd(head.v)\nexcept ValueError as e: r = e.args[0]\n[r, sum(head)]"
        ws = Sandbox.strict_python().workspace()
        ws.eval(code).raise_for_error()
        errors, forks = [], []

        def worker(n):
            try:
                for _ in range(10):
                    r = ws.eval(use)
                    if not r.ok:
                        errors.append(r.raw_json)
                snap = ws.snapshot()
                forks.append(snap.fork())
                snap.close()
            except Exception as exc:
                errors.append(repr(exc))

        threads = [threading.Thread(target=worker, args=(n,)) for n in range(4)]
        for t in threads:
            t.start()
        # the same built-in classes in this thread's own sandboxes
        for _ in range(30):
            r = Sandbox.strict_python().eval(code + use)
            self.assertEqual((r.ok, r.result), (True, [5, 15]), r.raw_json)
        for t in threads:
            t.join()
        self.assertEqual(errors, [])
        r = ws.eval("[len(list(head)), sorted(head)[-1]]")
        self.assertEqual(r.result, [45, 44], r.raw_json)
        for f in forks:
            self.assertTrue(f.eval("isinstance(head, Node) and issubclass(Odd, Exception)").result)
            f.close()
        ws.close()

    def test_closed_workspaces_leave_no_memory(self):
        def rss():
            with open("/proc/self/statm") as f:
                return int(f.read().split()[1]) * 4
        if not os.path.exists("/proc/self/statm"):
            self.skipTest("needs /proc")

        def once():
            ws = Sandbox.strict_python().workspace()
            ws.eval("class A:\n    pass\na = A()\na.me = a\nxs = [a] * 1000\nimport json").raise_for_error()
            ws.close()
        for _ in range(30):
            once()
        before = rss()
        for _ in range(200):
            once()
        self.assertLess(rss() - before, 4000)

    def test_error_hierarchy_and_eval_value(self):
        sb = Sandbox.strict_python(fuel=5000)
        self.assertEqual(sb.eval_value("sum(range(10))"), 45)
        with self.assertRaises(CapabilityDeniedError) as cm:
            sb.eval_value("open('/etc/passwd').read()")
        self.assertIsInstance(cm.exception, SandboxRunError)
        self.assertIsInstance(cm.exception, PotatoError)
        self.assertEqual(cm.exception.code, "R222")
        self.assertTrue(cm.exception.error.is_capability_denied)
        self.assertFalse(cm.exception.error.is_limit)

        with self.assertRaises(BudgetExceededError) as cm2:
            sb.eval_value("while True:\n    pass\n")
        self.assertIsInstance(cm2.exception, SandboxRunError)
        self.assertIsInstance(cm2.exception, PotatoError)
        self.assertEqual(cm2.exception.code, "R223")
        self.assertTrue(cm2.exception.error.is_limit)
        self.assertFalse(cm2.exception.error.is_capability_denied)

        with self.assertRaises(CompileError) as cm3:
            sb.compile("def (:")
        self.assertIsInstance(cm3.exception, PotatoError)

        with sb.workspace() as ws:
            ws.eval_value("x = 10")
            self.assertEqual(ws.eval_value("x * 3"), 30)

        # PEP 561 marker is bundled with the package.
        import potatolang_sandbox
        py_typed = Path(potatolang_sandbox.__file__).with_name("py.typed")
        self.assertTrue(py_typed.is_file())

    def test_flat_and_scalar_compiled_paths(self):
        with Sandbox.strict_python() as sb:
            cases = [
                ("None", None),
                ("True", True),
                ("False", False),
                ("1 + 2 * 3", 7),
                ("-9876543210", -9876543210),
                ("1.5 + 2.25", 3.75),
                ("'hello potato'", "hello potato"),
                ("'x' * 1500", "x" * 1500),
                ("[1, 2, {'a': 3}]", [1, 2, {"a": 3}]),
            ]
            for src, expected in cases:
                with sb.compile(src) as prog:
                    self.assertEqual(sb.eval_compiled_value(prog), expected, src)
                    r = sb.eval_compiled(prog)
                    self.assertTrue(r.ok, src)
                    self.assertEqual(r.result, expected, src)
                    self.assertEqual(r.source_sha256, prog.source_sha256)
                    parsed = json.loads(r.raw_json)
                    self.assertEqual(parsed["schema"], "ptl.receipt/1")
                    self.assertEqual(parsed["ok"], True)
                    self.assertEqual(parsed["result"], expected)
                    self.assertEqual(parsed["source_sha256"], prog.source_sha256)

            with sb.compile("print('hi')\n42") as prog:
                r = sb.eval_compiled(prog)
                self.assertTrue(r.ok)
                self.assertEqual(r.stdout, "hi\n")
                self.assertEqual(r.result, 42)
                self.assertEqual(json.loads(r.raw_json)["stdout"], "hi\n")

            with sb.compile("1 / 0") as prog:
                with self.assertRaises(SandboxError) as cm:
                    sb.eval_compiled_value(prog)
                self.assertEqual(cm.exception.code, "R201")
                r = sb.eval_compiled(prog)
                self.assertFalse(r.ok)
                self.assertEqual(r.error_code, "R201")

    def test_flat_and_scalar_eval_paths_and_json_parity(self):
        with Sandbox.strict_python(fuel=20_000, memory_mb=8) as sb:
            cases = [
                ("None", None, ""),
                ("True", True, ""),
                ("False", False, ""),
                ("1 + 2 * 3", 7, ""),
                ("-9876543210", -9876543210, ""),
                ("1.5 + 2.25", 3.75, ""),
                ("'hello potato'", "hello potato", ""),
                ("'x' * 1500", "x" * 1500, ""),
                ("[1, 2, {'a': 3}]", [1, 2, {"a": 3}], ""),
                ("x = 42\ny = x * 3 + 1\ny", 127, ""),
                ("x = 10\nx += 5\ny = x * 2\ny -= 3\ny", 27, ""),
                ("x = 5; y = x * 4 + 2; y", 22, ""),
                ("x = 7\nprint('v=', x)\nx * 2", 14, "v= 7\n"),
                ("result = 99\nresult += 1", 100, ""),
                ("print('only stdout')", None, "only stdout\n"),
            ]
            for src, expected, expected_out in cases:
                r_flat = sb.eval(src)
                r_json = sb._eval_json(src)
                self.assertTrue(r_flat.ok, src)
                self.assertEqual(r_flat.result, expected, src)
                self.assertEqual(r_flat.stdout, expected_out, src)
                self.assertEqual(r_flat.exit_code, r_json.exit_code, src)
                self.assertEqual(r_flat.result, r_json.result, src)
                self.assertEqual(r_flat.stdout, r_json.stdout, src)
                self.assertEqual(r_flat.source_sha256, r_json.source_sha256, src)
                self.assertEqual(r_flat.fuel_used, r_json.fuel_used, src)
                self.assertEqual(r_flat.deterministic, r_json.deterministic, src)
                self.assertEqual(r_flat.capabilities_denied, r_json.capabilities_denied, src)
                # Lazy raw_json validates ptl.receipt/1 and matches JSON path fields.
                parsed_flat = json.loads(r_flat.raw_json)
                parsed_json = json.loads(r_json.raw_json)
                self.assertEqual(parsed_flat["schema"], "ptl.receipt/1")
                for k in (
                    "schema",
                    "ok",
                    "exit_code",
                    "result",
                    "stdout",
                    "error",
                    "fuel_used",
                    "deterministic",
                    "source_sha256",
                    "tool_calls",
                    "capabilities_denied",
                    "virtual_files_written",
                    "native_calls",
                    "files",
                ):
                    self.assertEqual(parsed_flat[k], parsed_json[k], f"{src}: field {k}")
                # eval_value scalar fast path matches.
                self.assertEqual(sb.eval_value(src), expected, src)

            # Runtime division by zero -> R201
            r_div = sb.eval("x = 10\ny = x / 0\ny")
            self.assertFalse(r_div.ok)
            self.assertEqual(r_div.error_code, "R201")
            self.assertEqual(r_div.error.line, 2)
            with self.assertRaises(SandboxRunError) as cm_div:
                sb.eval_value("x = 10\ny = x / 0\ny")
            self.assertEqual(cm_div.exception.code, "R201")
            self.assertEqual(cm_div.exception.receipt.error.line, 2)

            # Syntax error
            r_syn = sb.eval("x = 1 +\n")
            self.assertFalse(r_syn.ok)
            self.assertTrue(r_syn.error_code)
            with self.assertRaises(SandboxRunError):
                sb.eval_value("x = 1 +\n")

            # Denied capability -> R222
            r_cap = sb.eval("open('/etc/passwd').read()")
            self.assertFalse(r_cap.ok)
            self.assertEqual(r_cap.error_code, "R222")
            self.assertTrue(any(d.startswith("filesystem:") for d in r_cap.capabilities_denied))
            with self.assertRaises(CapabilityDeniedError) as cm_cap:
                sb.eval_value("open('/etc/passwd').read()")
            self.assertEqual(cm_cap.exception.code, "R222")
            self.assertTrue(cm_cap.exception.receipt.capabilities_denied)

            # Fuel limit -> R223
            r_fuel = sb.eval("while True:\n    pass\n")
            self.assertFalse(r_fuel.ok)
            self.assertEqual(r_fuel.error_code, "R223")
            with self.assertRaises(BudgetExceededError) as cm_fuel:
                sb.eval_value("while True:\n    pass\n")
            self.assertEqual(cm_fuel.exception.code, "R223")

            # Memory limit -> R224
            r_mem = sb.eval("x = 'a' * 100000000\nlen(x)\n")
            self.assertFalse(r_mem.ok)
            self.assertEqual(r_mem.error_code, "R224")
            with self.assertRaises(BudgetExceededError) as cm_mem:
                sb.eval_value("x = 'a' * 100000000\nlen(x)\n")
            self.assertEqual(cm_mem.exception.code, "R224")

            # Non-zero exit -> SandboxRunError with exit_code
            with self.assertRaises(SandboxRunError) as cm_exit:
                sb.eval_value("exit(3)")
            self.assertEqual(cm_exit.exception.receipt.exit_code, 3)

            # Yukon dialect multi-statement fast path
            with Sandbox.strict() as ptl_sb:
                self.assertEqual(ptl_sb.eval_value("let x = 10\nvar y = x * 3\ny += 2\ny"), 32)
                self.assertFalse(ptl_sb.eval("x = 10\nx").ok)

            # Fused np.arange(...).astype(np.float64) matches tensor.py result
            t_src = (
                "import numpy as np\n"
                "a = np.arange(4096).astype(np.float64).reshape((64, 64)) * 0.001\n"
                "b = np.arange(4096).astype(np.float64).reshape((64, 64)) * 0.002\n"
                "c = a @ b\n"
                "c = c / np.max(np.abs(c))\n"
                "round(float(np.mean(c)), 6)\n"
            )
            self.assertEqual(Sandbox.strict_python(fuel=500_000_000).eval_value(t_src), 0.49754)
