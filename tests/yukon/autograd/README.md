# M4 Yukon autodiff smoke corpus

Five native Yukon programs cover structured records, tuples/repeated use, bias
broadcast reduction, scalar-loss branching, and an X405 non-scalar loss. Expected values are analytic,
not implementation-generated. Success programs use exact comparisons for their
integer/half-valued inputs and also call `assert_grad_close`.

```sh
python3 tests/yukon/run.py --potato /path/to/potato --tiers interp,vm --category autograd --json
```

R3 and P1 currently pass all five, including the two
`value_and_grad(f)(...)` cases with capture-preserving dispatch. See `ptl_rt/M4.md` for the exact hook, acceptance
measurements, primitive FD tests, RSS harness and remaining boundaries.
