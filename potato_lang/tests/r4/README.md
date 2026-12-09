# R4: test runner and run JSON

Thirty `.ptl` / `.ndjson` pairs pin the start/pass/fail/summary protocol. Only `ms`
is normalized when comparing a golden. Equality failures retain both evaluated
sides; failed test output is bounded to 4096 UTF-8 bytes.

Each test initializes a fresh module and Philox stream. Top-level output stays
out of test capture. This makes an exact rerun independent of earlier tests.
`--filter TEXT` is a substring filter; repeated filters are OR-ed. Rerun commands
use repeated `--only FILE NAME` selectors, shell-quote every argument, and preserve
`--seed` and `--input`. `--fail-fast` counts remaining tests as skipped.

Structured runs and explicitly limited text runs supervise a worker process for both `--tier interp` and `--tier vm`.
`--timeout S` bounds wall time, including blocking input and sleeps.
`--output-cap BYTES` defaults to 1 MiB; `--memory-cap BYTES` defaults to 512 MiB.
Limit failures use I700/I701/I702 and exit 4. Memory accounting reads Linux RSS;
it counts live tensor storage too. The child is killed and reaped before return.
`--stream` writes stdout events and ends with the `ptl.run/2` result. Plain text runs
without limit flags keep the existing tier adapter and startup path.

`fails(expr[, code])` is lazy, test-only, and works through helper functions.
It catches runtime faults without retaining their diagnostic context. It does
not turn `exit()` into a caught fault. `assert_close` supports numeric scalars
and matching tensor shapes, with `rtol=1e-5` and `atol=1e-8` defaults.

Validation:

```sh
/root/.cargo/bin/cargo test --release --manifest-path potato_lang/Cargo.toml --test yukon_r4
python3 scripts/r4.py --potato potato_lang/target/release/potato
```

W502 and W552 are additive resolver diagnostics. W502 recognizes assertions in
reachable helper functions. W552 follows resolved random calls, explicit seeds,
and reachable helpers; test CLI `--seed` suppresses its text warning.
