# Yukon M8: ML examples

Five runnable Yukon programs demonstrate the built-in tensor and functional
training APIs. Everything runs offline with the VM-only build; no Python ML
package, data download, or model registry is needed. Each script trains once,
prints held-out metrics, asserts its quality bounds, and contains two `test`
blocks. `potato test` runs the training setup before executing those tests.

- `linear_regression.ptl`: fit a slope and intercept with structured parameters,
  `mse`, `grad` and SGD. Uses f64 and explicitly reshapes the one-element bias
  to `(1, 1)` to obey Yukon's strict broadcasting rule. Held-out MSE < 1e-8;
  slope/intercept recovery and central finite-difference tests.
- `mlp.ptl`: 2→8→2 tanh network classifies noisy XOR quadrants. Adam, shuffled
  mini-batches, global gradient clipping, record parameters and stable
  cross-entropy on logits. Held-out loss < 0.05, accuracy ≥ 95%; optimizer step,
  shape and finite-difference tests.
- `cnn.ptl`: conv3×3(1→4), ReLU, pool2, flatten, 16→2 classifier distinguishes
  vertical/horizontal bars with independent train/test noise. NHWC input,
  HWIO weight, Adam and functional gradients through convolution and pooling.
  Held-out loss < 0.05, accuracy ≥ 95%; shape/step and f64 gradient tests.
- `char_bigram.ptl`: encode a local potato/spud corpus, train an 8×8 character
  transition table with `embedding`, cross-entropy and Adam, then sample using
  the shared seeded RNG. Held-out loss < 0.8 and less than half initial loss;
  normalized probability and repeated-index embedding gradient tests.
- `kmeans.ptl`: Lloyd updates for three separated noisy point clusters, with
  explicit `(N, 1, 2)` and `(1, K, 2)` distance broadcasting and boolean gathers.
  Held-out distortion < 0.05, accuracy ≥ 95%; recovered-center, convergence and
  empty-cluster tests. Cluster order follows the initial seeds, so labels do
  not require a permutation match.

Seeds are 8/18/28/38/48 respectively. Dtypes and shapes are explicit at model
boundaries. The classification and clustering tasks are small synthetic
fixtures; their accuracy is not an MNIST or general model-quality claim.
Full MNIST acceptance harnesses remain in
`ptl_tensor/examples/mnist_mlp.ptl` and `mnist_cnn.ptl` (M5/M7).
M8 specifies no PyTorch/NumPy comparison gate; this package installs neither.

## Run

From the repository root, build separately from the timed gate:

```sh
CARGO_TARGET_DIR=/root/.cache/ptl-targets/m8 "$HOME/.cargo/bin/cargo" build --release --locked --no-default-features --manifest-path potato_lang/Cargo.toml --bin potato
PTL_THREADS=1 /root/.cache/ptl-targets/m8/release/potato run examples/ml/mlp.ptl --tier vm
PTL_THREADS=1 /root/.cache/ptl-targets/m8/release/potato test examples/ml/mlp.ptl --tier interp --seed 0 --json
python3 examples/ml/test_check.py
python3 examples/ml/check.py --potato /root/.cache/ptl-targets/m8/release/potato --report examples/ml/m8-verification.json
rm -rf /root/.cache/ptl-targets/m8
```

`check.py` checks all five files without warnings, runs each twice per tier
with fixed seeds, requires byte-identical output between repeated runs and
between VM/interpreter, then requires exactly two passing tests with zero
failures or skips per example/tier. One wall-clock budget (default and maximum
60 seconds) covers **all** checks, 20 training runs and 10 test commands;
subprocess timeouts consume the remaining shared budget. Build time is excluded.
The stdlib harness tests verify that missing/skipped tests, nonzero exits,
nondeterministic output, tier divergence and exhausted budgets fail the gate.

`.github/workflows/yukon-ml.yml` runs this gate on pushes and pull requests,
uploads its JSON report, and cleans its dedicated Cargo target directory.
CI uses one tensor thread and needs only Rust and Python's standard library.
The report records command timings, stdout, test counts, source SHA-256s and
the binary SHA-256. Local measured results and any integration limitations
are recorded in `M8.md` and `m8-verification.json`.
