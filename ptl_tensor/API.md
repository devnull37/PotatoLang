# `ptl_tensor` API (frozen at M1, `API_VERSION = "yukon-m1"`)

This is the Rust surface that the Yukon runtime (`ptl_rt`, M3), the shape
checker's op table (F9), the fused executor (M2), autodiff (M4) and the JIT
tensor path (M6) build on. "Frozen" means: names, argument order, result
dtypes/shapes and error kinds below change only through a design-doc change.
Additions are allowed. Internal modules (`kernels`, `ops`) are private.

Design reference: `docs/DESIGN-YUKON.md` §2.12 (semantics), §4.5 (kernels),
§3.4 (codes), work package M1 in §6.6.

## 1. Descriptor and storage

```text
Tensor { storage: Arc<Storage>, shape: Vec<usize>, strides: Vec<isize>, offset: usize, node }
```

* `t.desc() -> Desc { data, dtype, shape, strides, offset }` — read-only view
  for kernels/JIT. `data` is storage element 0 (64-byte aligned); element
  `ix` is at `offset + Σ ix[d] * strides[d]` (elements, signed).
* Strides are **signed**: reversed slices (`x[::-1]`) have negative strides,
  broadcast axes stride 0.
* Storage: 64-byte aligned (`storage::ALIGN`), reference counted, shared by
  views. Buffers ≥ 64 KiB return to a process-wide cache on drop
  (`PTL_BUFFER_CACHE_MB`, default 256; `set_buffer_cache_limit`,
  `buffer_cache_bytes`), so loops that make same-size temporaries do not page
  fault. Fresh big buffers come from `calloc` (lazily zeroed pages).
* Value semantics (copy-on-write): `clone()` is O(rank) and shares storage.
  Every `&mut self` write — `set`, `assign`, `fill`, `data_mut`,
  `make_unique` — copies first when the storage is shared (`is_unique()` is
  false), so a write never changes another value. M4 records VJPs for `set`,
  `assign` and `fill`; raw `data_mut`/`make_unique` detach the written value.
  Writes to a unique untracked tensor happen in place.
* Data access: `as_slice::<T>()` (contiguous, no copy), `to_vec::<T>()`,
  `to_f64_vec()`, `item()`, `get(&[usize])`, `contiguous()` (tiled copy for
  transposed views), `contiguous_copy()`.

## 2. Dtypes

`DType::{F32, F64, I32, I64, Bool}` (`ALL_DTYPES`). `f32` is the default
float. `DType::parse` takes `f32 f64 i32 i64 bool` and NumPy spellings
(`float32`, `int64`, ...; `float` = f64, `int` = i64). Rust element types
implement `Elem` (`f32 f64 i32 i64 bool`).

Rules:

* No implicit promotion: mixed dtypes in an op are X403 (`astype` first).
  The interpreter turns a Python `int` scalar into a tensor of the other
  operand's dtype (`scalar_dtype(v, x.dtype())`).
* Integer tensors wrap on overflow (NumPy). `//` and `%` by integer zero are
  R201. `int ** negative int` is R206.
* `/` on integer tensors is true division and returns **f64** (NumPy).
* Float `//` and `%` follow Python/NumPy `divmod` (sign of the divisor).
  Float division by zero raises X406 when finite operands create inf/NaN.
  `allow_nonfinite(true)` provides a scoped IEEE override (M5).
* `maximum`, `minimum`, `max`, `min` propagate NaN; `argmax`/`argmin` return
  the first NaN if there is one (NumPy).
* Casts: float → int truncates toward zero, saturating, NaN → 0; any → bool is
  `!= 0`; bool → number is 0/1; i32 ↔ i64 exact.

## 3. Broadcasting

Elementwise ops (`+ - * / // % **`, comparisons, `maximum`, `minimum`,
`where_`, `clip`) use the **Yukon rule** (`broadcast_yukon`): equal rank with
1s, or a 0-d scalar, or the bias rule (rank-1 operand whose size equals the
other's last dim and is not 1). Everything else is X402 with both shapes in
`TensorError::shapes` and a fix hint (`x[:, 0]`, `v[:, None]`,
`expand_dims`). NumPy's general rule (`broadcast_shapes`) is used only for
matmul batch dims, `broadcast_to` and `assign`.

## 4. Ops (§2.12 name → Rust)

Free functions: `concat`/`concatenate`, `stack`, `where_`, `maximum`,
`minimum`, `cross_entropy`, `mse`, `onehot`, `sum_to_shape`, `load_npy`,
`save_npy`, `read_npy`, `write_npy`, `load_csv(_with)`, `parse_csv`.

| §2.12 | Rust |
|---|---|
| `tensor(list, dtype=)` | `Tensor::from_vec / from_slice / from_f64s(data, shape, dtype)` |
| `zeros ones full` | `zeros(_dtype) ones(_dtype) full full_dtype zeros_like ones_like full_like` |
| `arange linspace eye` | `arange(_dtype)(start, end, step)`, `linspace(start, end, n, dtype)`, `eye(n, m, dtype)` |
| `randn rand randint` | `randn rand` (f32), `randint(low, high, shape)` (i64); `*_with(rng)` variants; `manual_seed` |
| `x.shape x.dtype x.T len(x)` | `shape() dtype() transpose_all() len()`; `t()` swaps the last two axes |
| `+ - * / // % **` | `add sub mul div floor_div rem pow` (+ `*_scalar` forms; `std::ops` `+ - * /` panic on error) |
| comparisons | `eq ne lt le gt ge compare(CmpOp)` → bool |
| `@` | `matmul` (NumPy 1-D promotion, broadcast batch dims) |
| `exp log sqrt tanh sigmoid relu gelu abs` | same names (`gelu` is exact erf form); `neg` |
| `maximum minimum where clip` | `maximum minimum where_ clip(lo, hi)` |
| `sum mean max min prod` | `sum() / sum_axis(ax, keepdims) / sum_opt(Option<ax>, keepdims)`; same triple for `mean max min prod logsumexp` |
| `argmax argmin` | `argmax argmax_axis argmax_opt` (i64), same for `argmin` |
| `std var` | `std var` / `*_axis` / `*_opt(ax, keepdims, ddof)` (ddof 0 default) |
| `reshape transpose` | `reshape(&[isize])` (one `-1`), `permute`, `transpose(a, b)`, `flatten` |
| `concatenate stack` | `concat/concatenate(&[&T], axis)`, `stack` |
| `squeeze expand_dims` | `squeeze(ax)`, `squeeze_all()`, `expand_dims(ax)` (= `unsqueeze`) |
| `rearrange("B C H W -> B (C H W)")` | `rearrange(pattern, &[("N", 4)])` (X409 / X408 errors) |
| `x[0:32, :]`, `x[:, None]`, `x[::-1]`, `x[..., 0]` | `slice(&[Idx])`, `Idx::{At, Range{start,end,step}, All, NewAxis, Ellipsis}`; views |
| `x[mask]`, `x[idx]` | `masked_select(mask)`, `take(indices, axis)` |
| `x[i] = v`, `x[a:b] = y` | `set(&[usize], v)`, `assign(&[Idx], &src)`, `fill(v)` (copy-on-write) |
| `softmax log_softmax logsumexp` | `softmax(ax) log_softmax(ax) logsumexp_opt(ax, keepdims)` |
| `cross_entropy(logits, labels)` | `cross_entropy` (labels i64/i32 indices, or dense probabilities) |
| `mse one_hot` | `mse(pred, target)`, `one_hot/onehot(classes)` (f32) |
| `.astype(f32)` | `astype` / `cast` |

Printing (`Display`): `tensor([[1.0, 2.0]], f32)`, Python float repr
(`1e-05`, `inf`, `nan`), `True/False`, summarized above 1,000 elements;
`py_float_repr` is exported. M3 owns the final language printer.

## 5. Errors

Every op returns `Result<_, TensorError { kind, message, shapes }>`.
`kind.diag_code()` gives the Yukon code:

| `ErrorKind` | code | `ErrorKind` | code |
|---|---|---|---|
| `Shape` | X400 | `Index` | R205 |
| `Matmul` | X401 | `ZeroDivision` | R201 |
| `Broadcast` | X402 | `Empty` (max/argmax of nothing) | R212 |
| `DType` | X403 | `Value` | R206 |
| `Axis` | X404 | `Io`, `Parse` | R218 |
| `Reshape` | X408 | `Autograd` (incl. "no gradient yet") | X405 |
| `Pattern` | X409 | | |

X406 (non-finite created) and X407 (view outlives parent) are not raised here
yet: X406 is M5, X407 belongs to the checker/runtime.

## 6. Autodiff (M4)

The frozen Rust `grad(f, &[&T]) -> (loss, grads)` remains; `value_and_grad`
is an alias. `GradTape::{start, watch, gradient}`, `no_grad`,
`is_grad_enabled` remain. The language's functional API lives in
`ptl_rt::autograd`: `grad(f)(p)` returns only gradients and
`value_and_grad(f)(p)` returns `(loss, gradients)` over tensor/record/tuple
parameter trees (including float leaves).

Every floating primitive above has a VJP, including zero-safe `prod`,
copy, COW assignment and broadcast reduction. Comparisons, index results,
one-hot labels and integer conversions are discrete and cut the graph;
`floor_div` has zero derivative away from discontinuities. Extremum ties
use the existing M1 conventions (elementwise ties split; reductions select
the first extreme). Scalar means rank zero; a non-scalar loss is X405.

Nodes occupy a contiguous table; VJP captures use 16 KiB bump arena pages
(with larger/overaligned pages as needed). Every capture runs or drops once,
then the arena is released on success, errors or unwinding. One thread-local
tape is active at a time; `GradTape` cannot move across threads.

`assert_grad_close(f, &[&T], GradCheckOptions)` checks central differences
and returns a `GradCheckReport`. Defaults: rtol=1e-6, atol=1e-8. f64 checks
honor the supplied tolerance; f32 loss samples additionally allow their
finite-difference rounding error. Callbacks must be deterministic.
See `ptl_rt/M4.md` for tier dispatch and measured acceptance results.

## 7. Kernels, SIMD, threads, BLAS

* `KernelSet::{Baseline (SSE2 on x86-64), Avx2Fma}` (non-exhaustive for
  AVX-512/NEON). `kernel_set()`, `set_kernel_set()`, env
  `PTL_SIMD=baseline|avx2` (legacy `PTL_NO_SIMD=1`).
* GEMM: Goto/BLIS packed panels, AVX2+FMA 6×16 f32 and 6×8 f64
  microkernels; portable kernels for the baseline set and ints. Strided and
  transposed operands are absorbed by packing (`gemm::gemm`, `MatRef` with
  signed strides).
* Threads: one persistent pool (`PTL_THREADS`, else CPU count);
  `set_num_threads(n)` lowers it at runtime. Elementwise ops go parallel above
  `par_min_elems()` (default `DEFAULT_PAR_MIN_ELEMS` = 32,768, the measured
  crossover on the dev VPS); `set_par_min_elems` tunes it.
* Determinism: reductions use a fixed tree (1,024-element leaves, pairwise
  combine; 64-row blocks for strided axes), so results are bit-identical for
  any thread count.
* Feature `blas`: `blas::{library, enabled, set_enabled}`; a system CBLAS is
  `dlopen`ed at runtime (`PTL_BLAS_LIB`, `PTL_BLAS=0`) and used for f32/f64
  GEMMs ≥ 32³ with row/column-major operands.

## 8. Benchmarks and gates

`cargo bench --bench kernels [--features blas] [-- quick]` prints GEMM,
elementwise, reduction, threshold and dispatch numbers and the M1 gates
(sgemm 512 1-thread ≥ 50% of OpenBLAS; `a + b` 16M ≥ 70% of STREAM add).

## 9. Changes from the pre-M1 crate (for callers)

* Strides are `isize`; `Idx` gained `NewAxis`, `Ellipsis` and negative steps.
* `I64` dtype; `argmax` returns i64; `.npy` `<i8`/`u4`/`u8` load as i64.
* Elementwise ops refuse NumPy rank promotion (X402) — see §3.
* Integer `/` returns f64; `//`, `%` added; integer division by zero is R201.
* Error kinds split (`Matmul`, `Broadcast`, `Axis`, `Reshape`, `Pattern`,
  `ZeroDivision`, `Empty`); `TensorError` has `shapes`.
* Display format is `tensor([...], f32)`.

## 10. M5 training additions

`sgd(p, g, lr)` returns an updated tensor. `adam_state(p)` initializes
`AdamState { step, m, v }`; `adam(p, g, &state, AdamOptions)` returns the
updated tensor and state. `AdamOptions` defaults to lr=1e-3, beta1=0.9,
beta2=0.999, eps=1e-8. Shapes and floating dtypes must match exactly.
Updates detach from AD and preserve all prior parameter/state snapshots.

`clip_grad_norm(&[&Tensor], max_norm)` returns clipped leaves using a scaled
global L2 norm; `batches(x, y, size, shuffle, &mut Rng)` returns aligned batches
including the final short batch. Language batching uses Runtime's shared Philox
stream; the frozen Rust Rng remains xoshiro256**.

Cross-entropy fuses stable row normalization with the mean loss, without a
full log-softmax allocation on untracked inputs. Dense target VJPs remain
supported. Log-softmax centers before subtracting the log-normalizer; fused
logsumexp stores stable normalized weights for its VJP.

`allow_nonfinite(bool)` returns a thread-local `NonfiniteGuard` that restores
the prior policy on drop. The default is false. Float arithmetic, casts,
reductions, matmul and ML primitives check results before recording VJPs.
Tile programs check each instruction and report its index; ReLU cannot hide
a preceding overflow. ErrorKind::Nonfinite maps to X406. CLI tier owners enter
the guard using their `--allow-nonfinite` run option. Low-level SIMD/GEMM slice
APIs remain raw kernels; language and Tensor APIs enforce the policy.

## 11. M7 model operations

Free functions and Tensor methods are additive; all model inputs are f32/f64
with matching dtypes. Strided inputs are supported. No input is mutated.

- `conv2d(x, weight, bias, stride, padding)` / `x.conv2d(...)`: NHWC input,
  HWIO weight, optional `(Cout,)` bias, positive scalar stride, symmetric
  nonnegative zero padding. Output spatial sizes use floor division; a kernel
  larger than the padded image produces an empty spatial output. Forward is
  im2col + packed GEMM. VJPs use GEMM and deterministic overlap-adding col2im.
- `max_pool2d(x, kernel, Option<stride>)`: NHWC, square window, no padding,
  default stride=kernel. First maximum wins ties; overlapping gradients add.
- `attention(q, k, v, mask)`: scaled dot product over the last two dimensions;
  Q/K depths and leading batch dimensions match, K/V sequence lengths match.
  V depth may differ. Boolean True allows a key; matching floating masks are
  additive, with -inf excluding keys. Masks explicitly broadcast to the score
  shape. Fully masked/empty-key rows give zero output and zero gradients.
  Inference fuses normalization and value aggregation using one score row;
  AD retains probabilities and supplies Q/K/V and floating-mask VJPs.
- `layer_norm(x, weight, bias, eps)`: population variance over the last axis,
  optional per-feature weight and bias, finite positive epsilon (default
  language epsilon 1e-5). VJPs cover the input and both affine parameters.
- `embedding(weight, indices)`: rank-2 vocabulary table, any-rank i32/i64
  indices. Output appends the feature dimension to the index shape. Negative
  or out-of-range indices are R205; repeated indices accumulate gradients.
- `dropout(x, p, train)` / `dropout_with(x, p, train, draw)`: inverted dropout,
  finite p in [0,1]. Eval, p=0 and p=1 draw nothing; p=1 training yields zeros.
  The backward pass reuses the sampled mask. Rust convenience calls use the
  existing Rust RNG; the language draws from Runtime's shared Philox stream.

M7 validates X403 dtypes, X400 shapes, R206 parameters and X406 nonfinite
creation before recording the tape. The language exposes the six function
forms. `ptl_rt::model::MODEL_SIGNATURES` supplies symbolic shape contracts
and constraints for F9/M6 without changing the frozen M3 primitive table.
See `ptl_tensor/M7.md` for acceptance, reproduction and integration boundaries.
