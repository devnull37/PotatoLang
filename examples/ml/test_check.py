"""Regression checks for the CI gate itself (stdlib only)."""
import importlib.util
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("m8_check", Path(__file__).with_name("check.py"))
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


def response(args, **kwargs):
    if args[1] == "check":
        output = '{"ok":true,"diags":[]}'
    elif args[1] == "test":
        output = ('{"type":"start"}\n{"type":"pass"}\n{"type":"pass"}\n'
                  '{"type":"summary","ok":true,"passed":2,"failed":0,"skipped":0}\n')
    else:
        output = Path(args[2]).stem + " initial_loss=1 test_loss=0\n"
    return subprocess.CompletedProcess(args, 0, output, "")


class GateTests(unittest.TestCase):
    def verify(self, call):
        with patch.object(check.subprocess, "run", side_effect=call), patch("builtins.print"):
            return check.verify(Path("potato"), ["vm", "interp"], 60)

    def test_success_runs_every_example_twice_and_tests_both_tiers(self):
        report = self.verify(response)
        self.assertEqual(len(report["examples"]), 5)
        self.assertEqual(len(report["commands"]), 31)

    def test_nonzero_exit_fails(self):
        def failed(args, **kwargs):
            return subprocess.CompletedProcess(args, 1, "planted assertion failure", "")
        with self.assertRaisesRegex(AssertionError, "failed"):
            self.verify(failed)

    def test_zero_or_skipped_tests_fail(self):
        def skipped(args, **kwargs):
            result = response(args, **kwargs)
            if args[1] == "test":
                result.stdout = '{"type":"summary","passed":0,"failed":0,"skipped":2}\n'
            return result
        with self.assertRaises(AssertionError):
            self.verify(skipped)

    def test_changed_output_fails(self):
        runs = 0
        def changed(args, **kwargs):
            nonlocal runs
            result = response(args, **kwargs)
            if args[1] == "run":
                runs += 1
                result.stdout += str(runs)
            return result
        with self.assertRaisesRegex(AssertionError, "fixed seed output changed"):
            self.verify(changed)

    def test_different_tier_output_fails(self):
        def changed(args, **kwargs):
            result = response(args, **kwargs)
            if args[1] == "run" and "interp" in args:
                result.stdout += "changed\n"
            return result
        with self.assertRaisesRegex(AssertionError, "tier output differs"):
            self.verify(changed)

    def test_total_budget_includes_checker(self):
        with patch.object(check.time, "perf_counter", side_effect=[0, 61]), \
                patch.object(check.subprocess, "run") as run:
            with self.assertRaisesRegex(AssertionError, "total budget"):
                check.verify(Path("potato"), ["vm"], 60)
            run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
