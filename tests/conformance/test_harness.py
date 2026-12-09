#!/usr/bin/env python3
"""Harness regressions: validity-aware reduction and exact engine result comparison."""
import unittest
from generate import FAMILIES, batch_source, fault_program, program, sweep_program
from reduce import shrink, units
from run import framed, outcome, semantic


class HarnessTests(unittest.TestCase):
    def test_seed_is_independent_of_batching(self):
        cases = [program(7, i) for i in range(32)]
        self.assertEqual([c.source for c in cases], [program(7, i).source for i in range(32)])
        self.assertEqual({c.family for c in cases}, set(FAMILIES))
        self.assertEqual({c.typed for c in cases}, {False, True})
        source = batch_source(cases)
        for c in cases:
            self.assertIn(c.call, source)
            self.assertEqual(source.count(f'print("@CONF_BEGIN:{c.index}")'), 1)
            self.assertEqual(source.count(f'print("@CONF_END:{c.index}")'), 1)

    def test_sweeps_have_unique_sources_and_shared_definitions(self):
        cases = [sweep_program(7, i) for i in range(0, 1024, 16)]
        self.assertEqual(len({c.source for c in cases}), len(cases))
        source = batch_source(cases)
        self.assertEqual(source.count('fn sweep_integer_typed('), 1)
        self.assertEqual(source.count('fn sweep_integer_dynamic('), 1)
        for c in cases:
            self.assertIn(', '.join(c.arguments), source)
        records = [sweep_program(7, i) for i in (7, 23)]
        self.assertEqual(batch_source(records).count('type SweepPoint('), 1)

    def test_framing_keeps_whitespace_and_empty_output(self):
        cases = [program(3, i) for i in range(2)]
        output = '@CONF_BEGIN:0\n a\n\n@CONF_END:0\n@CONF_BEGIN:1\n@CONF_END:1\n'
        self.assertEqual(framed(output, cases), {0: ' a\n\n', 1: ''})

    def test_result_is_exact_except_nonsemantic_metadata(self):
        a = outcome((1, '{"stdout":"before\\n","exit":1,"error":{"code":"R202"},"ms":9}', ''))
        b = outcome((1, '{"stdout":"before\\n","exit":1,"error":{"code":"R202"},"ms":1}', ''))
        self.assertEqual(semantic(a), semantic(b))
        for field, value in [('stdout', 'before'), ('status', 0), ('exit', 4), ('code', 'R201')]:
            self.assertNotEqual(semantic(a), semantic(dict(b, **{field: value})))
        self.assertEqual(outcome((1, '', 'f.ptl:2:1 R205 bounds'), False)['code'], 'R205')

    def test_reducer_keeps_required_fault_and_balanced_blocks(self):
        source = 'let unused = 42\nif True\n    print(7)\nend\nprint(9223372036854775807 + 1)\n'
        def predicate(candidate):
            # Emulate validation and preservation of the original mismatch.
            return candidate.count('if True') == candidate.count('end') and '9223372036854775807 + 1' in candidate
        reduced = shrink(source, predicate, 100)
        self.assertEqual(reduced, 'print(9223372036854775807 + 1)\n')
        self.assertIn((1, 4), units(source.splitlines(True)))

    def test_uncaught_errors_cover_codes_and_call_limit(self):
        cases = [fault_program(7, i) for i in range(32)]
        self.assertTrue({'R202', 'R201', 'R205', 'R214', 'R217', 'R213', 'R208', 'R216', 'X408', 'X406', 'X403'} <= {c.expected_code for c in cases})


if __name__ == '__main__':
    unittest.main()
