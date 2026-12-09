# ptl2 Yukon: lessons from ML languages, and an ML feature set for agents

Scope: what makes Mojo, Julia, JAX, Triton, Futhark, Dex, Zig, Halide, tinygrad, PyTorch 2
(`torch.compile`) and Taichi fast; how they type shapes; how they reach GPUs; and where users and
LLMs get hurt. Ends with a ranked, concrete ML feature set and semantics for ptl2, written to
extend `DESIGN-2.0.md` §3 and `docs/research/speed-and-ml.md` §3 (tensor storage, tape autodiff,
CPU kernels), not to replace them.

Source quality note: claims about Mojo's current status come mostly from secondary write-ups;
claims about PyTorch, JAX, Dex, Triton, Halide, Futhark, Taichi, Enzyme, einops and the bug
studies come from official docs or papers. Speed numbers are the authors' own, on their workloads.

---

## 1. What makes each system fast

| System | Core speed idea | Shape story | GPU path | Main pain point |
|---|---|---|---|---|
| **JAX** | Trace a pure function once into a graph (jaxpr), hand it to XLA, which fuses and compiles it. `grad`, `vmap`, `jit` are composable function transforms. | Shapes are static at trace time (`x.shape` is a Python int even when `x` is traced). | XLA → GPU/TPU. | Recompiles when a static arg or a shape changes; Python `if`/`for` on traced values fails, needs `lax.cond`/`fori_loop`. |
| **PyTorch 2** | TorchDynamo captures FX graphs from Python bytecode; Inductor fuses ops into generated Triton (GPU) or C++ (CPU) kernels. ASPLOS 2024 paper. | Guards on shapes; "automatic dynamic" marks a dim symbolic after the first mismatch. | Inductor → Triton. | Graph breaks (unsupported Python, data-dependent `if`) fall back to eager and lose fusion; guard failures recompile until a cache limit, then silently run eager. |
| **tinygrad** | Everything lazy: ops build a UOp DAG, realized only on demand, so whole chains (even matmul-like expressions) fuse into one kernel. Small RISC-like op set that each backend must implement. | Shapes tracked on the lazy graph. | Many small backends (CUDA, Metal, OpenCL, …) over the small op set. | Fusing elementwise ops is easy; matching vendor matmul speed is hard. |
| **Triton** | Programmer writes *tiles* (statically shaped blocks); compiler handles coalescing, shared memory, sync. Matmul/conv on par with cuBLAS/cuDNN in the 2019 paper. | Tile shapes are compile-time constants. | Native (NVIDIA, AMD). | Still a kernel language: you write the blocking. |
| **Halide** | Separate the *algorithm* (what) from the *schedule* (tiling, fusion, recompute vs store, vectorize, parallel). | Image-pipeline domains. | x86, ARM, GPU from one algorithm. | Good schedules need experts or an autoscheduler. |
| **Futhark** | Pure data-parallel functional language; fusion removes intermediate arrays; flattening maps nested parallelism to GPUs. | Size-dependent types: `[n]f32`, sizes are symbols the compiler reasons about. | CUDA/OpenCL backends. | Restricted language (no general mutation, no irregular data). |
| **Dex** | Arrays are memoized functions over typed index sets; pointful `for i. …` loops compile to parallel code; typed effects allow safe parallel in-place accumulation; reverse-mode AD keeps parallelism. Close to Futhark speed. | Index sets *are* types (`n => Float`); named record indices (`image.{h=…, w=…}`) remove axis-order mix-ups. | Research (LLVM/GPU). | Research project, Haskell-style syntax, not maintained for production. |
| **Julia** | Type-specializing JIT through LLVM: each method is compiled per concrete argument types. Enzyme does AD on optimized LLVM IR. | Types carry rank, not sizes. | CUDA.jl etc. | Time-to-first-X (compile latency every new session); a type-unstable function is silently slow; Zygote forbids mutation, Enzyme needs type-stable code. |
| **Mojo** | Python-like syntax on MLIR; `SIMD[dtype, width]` types and compile-time parameters; `LayoutTensor` with explicit layouts and tiling algebra. | Layouts with compile-time or runtime (`RuntimeLayout`) dims. | NVIDIA and AMD via MLIR. | Large surface (ownership, parameters, layouts); ecosystem small; 1.0 still landing. |
| **Zig** | No hidden control flow; `@Vector(n, T)` maps elementwise ops to SIMD; `comptime` specializes code. | n/a | n/a | Big comptime work is slow to compile; vector width choice is manual. |
| **Taichi** | Python-embedded kernels; data layout (incl. sparse multi-level structures) declared separately from compute; megakernels; AsyncTaichi optimizes across kernels. Differentiable. | Fields with declared layouts. | CUDA/Vulkan/Metal. | Kernel-boundary rules and a second language inside Python. |
| **Enzyme** (for AD) | Differentiate *after* LLVM optimization: geomean 4.2x faster gradients than AD before optimization on its ML benchmark set. | n/a | GPU kernels too. | Needs statically analyzable IR. |

### The common pattern

1. **Fusion is the biggest win** for ML-shaped code (JAX/XLA, Inductor, tinygrad, Futhark,
   Halide). Elementwise chains and reductions must not write every temporary to memory.
2. **Fusion needs to see the whole program.** Python systems get this by tracing (JAX), bytecode
   capture (Dynamo) or laziness (tinygrad). Each has a seam: trace-time vs run-time values,
   graph breaks, or surprise realization points. A language that *is* its own compiler (Futhark,
   Dex, Julia, Mojo) has no seam: control flow is just control flow.
3. **Matmul and conv are special.** Every system either calls vendor libraries or has a
   dedicated tiled code generator (Triton, Halide schedules, Mojo layouts). Generic fusion does
   not make GEMM fast.
4. **Static shapes make codegen easy but cause recompilation** (JAX, torch.compile). Symbolic
   sizes (Futhark, Dex, PyTorch dynamic shapes) avoid the recompile storm.
5. **AD on an optimized, typed IR beats AD on surface code** (Enzyme). A tape is the simple,
   correct first step.

## 2. Shape typing: what exists

- **jaxtyping** (Python, runtime): `Float[Array, "batch dim"]`. Same name in two annotations
  binds the same size across arguments and return (`"m k"`, `"k n"` → `"m n"`). Checked at runtime
  by beartype/typeguard. Popular because it is cheap to adopt and reads like documentation.
- **Dex** (static): index sets are types; named record indices remove "is it `[h, w]` or
  `[w, h]`?" bugs.
- **Futhark** (static): size-dependent types `[n][m]f32`, with sizes inferred and checked.
- **Named tensors in PyTorch: a failure to learn from.** Prototype since 2019; development
  stalled in 2021 with many ops unsupported; hard-removed in PyTorch 2.13 "to reduce overhead and
  code bloat". Lesson: names as *runtime metadata* bolted on op-by-op do not survive. Names must
  live in the type system and be erased before codegen.
- **Rush, "Tensors considered harmful"**: positional dims leak private structure, broadcasting
  by absolute position hides bugs, and shape info lives in comments. Named dims fix all three.
- **einops** (ICLR 2022 oral): `rearrange(x, "b c h w -> b (c h w)")`. Pattern strings are
  self-documenting and checked; the paper notes that plain `reshape`/`view` can silently break
  tensor structure.
- **xmap** (JAX named axes) was deprecated in favor of `shard_map`/`vmap`: named axes for
  *parallelism* proved too complex; named axes for *shape checking* (jaxtyping) won.

## 3. Pain points for users and for LLMs

1. **Shape faults dominate.** Wu et al. find tensor shape faults are the most common DL fault
   class (SFData, 146 crashing programs). Deep-Bench (2025) finds tensor mismatches and dimension
   errors are *more* frequent in LLM-generated DL code than in human code. PyTea shows a static
   checker can find many of them, and stresses that a shape crash mid-training loses all compute
   spent so far.
2. **Silent broadcasting.** `(N,) + (N, 1)` gives `(N, N)` without error; `loss = (pred - y)`
   with `pred: (B, 1)`, `y: (B,)` trains a wrong model quietly. Deep-Bench's GPT-4o example is
   this class of bug (a per-channel value applied to the wrong axis). No error is raised, so no
   diagnostic can save the agent: the language must refuse.
3. **Numerical traps.** `log(softmax(x))` instead of `log_softmax`; softmax applied before a loss
   that expects logits; NaN appearing many steps after its cause.
4. **Recompilation and graph breaks** (JAX, torch.compile): performance silently collapses and
   only special logs (`TORCH_LOGS=recompiles`) explain why. Agents cannot see this.
5. **Two languages in one** (JAX `lax.cond`, Taichi kernels, Triton): rules about which Python
   is allowed where. LLMs mix them up.
6. **Silent slowness** (Julia type instability): correct code, 10–100x slower, no message.
7. **Kernel writing is hard for LLMs.** KernelBench (Stanford, 2025): frontier reasoning models
   match the PyTorch baseline in under 20% of tasks out of the box; execution and profiling
   feedback improves results. Agents should not be asked to write schedules or tiles.
8. **Mutation vs AD** (Zygote forbids mutation; PyTorch errors on in-place ops on saved tensors).

## 4. Recommended ML feature set for ptl2, ranked by value for agents

Ranking criterion: how many agent failures (first-try pass, silent wrong results, wasted repair
rounds) the feature removes, weighted by build cost. Items 1–6 are the 2.0 tensor milestone;
7–10 next; 11–13 later.

### 1. Shape types with symbolic dims (jaxtyping semantics, checked by the compiler)

```
fn linear(x: tensor[f32, (B, In)], w: tensor[f32, (In, Out)], b: tensor[f32, (Out)]) -> tensor[f32, (B, Out)]
    return x @ w + b
```

- A capitalized name in a shape is a **dim variable**, bound per call (like jaxtyping); integer
  literals are fixed sizes; `_` is "any size"; `...` is "any leading dims" (allowed once, first).
- `potato check` infers shapes through ops (`@`, elementwise, reductions, reshape, slices,
  concat) with a small symbolic solver (equalities and products only). Mismatch known at compile
  time → error. Unknown at compile time (data from `load_npy`) → **one check at function entry**,
  never per op inside typed code.
- Diagnostic must show both shapes with dim names, the op span, and a fix:
  `E-SHAPE matmul (B, 784) @ (10, 784): inner dims 784 vs 10. fix: w.T`.
- Shapes are erased after checking; codegen sees only rank, dtype and symbolic sizes. This is
  the Futhark/Dex lesson and avoids PyTorch named-tensor overhead.
- `potato check --json --shapes` prints the inferred shape of every `let` (cheap for agents to
  read; acts as a shape "print debugging" tool without running).

### 2. Strict, explicit broadcasting

Rule (proposed): elementwise ops require **equal rank**. Size-1 dims broadcast; scalars
broadcast. **No implicit rank promotion.** `(N,) + (N, 1)` is error `E-BCAST` with fix
`x[:, new] + y` or `x + y[:, 0]`. Bias add `(B, Out) + (Out)` is the one common case that
breaks; allow it only when the trailing dims match **by name** in typed code
(`(B, Out) + (Out)` OK, `(B, 1) + (B)` error), and require `x[new, :]` otherwise.

Reductions drop the axis by default; `keep: true` keeps it as size 1. Because rank promotion is
off, the classic "dropped axis then broadcast wrong" bug becomes a compile error.

This is the highest-leverage *semantic* choice: it converts the most common silent ML bug into a
loud one, with a mechanical fix the agent can apply.

### 3. Axis by name

When a tensor's type has named dims, axis arguments take names: `sum(x, axis: B)`,
`softmax(logits, axis: Out)`, `mean(x, axis: (H, W))`. Integer axes stay legal. Plus a checked
einops-style op, the only reshaping verb agents need:

```
let flat = rearrange(img, "B C H W -> B (C H W)")
```

Pattern dims bind to type dims; the checker verifies products. `reshape` stays for raw sizes.

### 4. Functional autodiff over records

- `grad(f)` returns a function (JAX style) and `value_and_grad(f)` returns `(loss, grads)`.
  `grad(f, w)` from the draft stays as sugar for `grad(f)(w)`.
- Parameters are a **record** of tensors (`type Mlp = {w1: tensor, b1: tensor, …}`); the
  gradient is a record of the same type, so update code is one line:
  `p = sgd(p, g, lr: 0.1)` / `p, st = adam(p, g, st, lr: 1e-3)`. No module system, no hidden
  parameter registry.
- Mutating a tensor that is live on the tape is error `E-AD-MUT` (fix: rebind with `let`).
- `potato test` gets `assert_grad_close(f, x)` (finite-difference check), so agents can test
  custom losses.
- Implementation path: the tape from `speed-and-ml.md` §3 first; later, AD as a transform on the
  typed IR **after** optimization (Enzyme lesson), keeping the tape for dynamic code.

### 5. Safe numerics by construction

- `cross_entropy(logits, labels)` takes **logits** and integer labels (fused, stable). Passing
  the output of `softmax` is detected (value provenance in the IR) and warned: `W-SOFTMAX-CE`.
- `log_softmax`, `logsumexp` built in; `log(softmax(x))` is rewritten or warned.
- Extend ptl's existing finite-float rule to tensors: ops that create NaN/Inf raise an error with
  span and the op name *at the op that created it* (checked in fused kernels via a cheap flag,
  not a per-element branch). `--fast` turns it off. This turns "loss is nan at step 900" into a
  pointed diagnostic.
- f32 default, no silent dtype promotion (as `speed-and-ml.md` §3 says); mixed f32/f64 is error
  with a `to(f32)` fix.

### 6. Whole-program fusion with no seams and no recompile storms

- No tracing, no `jit` decorator, no graph breaks: the ptl compiler sees the real program, so
  `if`/`for` on tensor values are normal code (the Dex/Futhark advantage over JAX/PyTorch).
- Within a typed function, chains of elementwise ops and their final reduction compile into one
  loop nest (Inductor/tinygrad style fusion). Matmul/conv stay library or hand-tuned kernels
  (BLAS first, per `speed-and-ml.md`).
- Kernels are compiled for **symbolic sizes** and specialized on rank and dtype only. A new batch
  size never recompiles. Optional size specialization only for small constant dims after profiling.
- Compiled kernels are cached on disk by content hash (avoid Julia's time-to-first-X).

### 7. Performance diagnostics an agent can read

`potato profile --json` reports per-kernel time, fused op groups, allocations, and *why* code is
slow: `P-DYNAMIC fn step is dynamic: param x has no type` (the Julia type-instability fix),
`P-COPY reshape of non-contiguous view copies 3.1 MB`, `P-UNFUSED op breaks fusion: …`. Agents
do well with execution and profiling feedback (KernelBench) and badly at guessing.

### 8. Deterministic randomness

`seed(42)` at program start makes every `randn`/`shuffle`/dropout deterministic across runs and
backends (counter-based generator, e.g. Philox, so parallel kernels stay deterministic). JAX-style
explicit key splitting is more correct but is a frequent source of LLM mistakes; offer
`rng = key(42)` / `randn(rng, …)` as an advanced form only.

### 9. Data in one line, batches in one loop

`load_npy`, `load_csv(…, as: tensor)`, and `for xb, yb in batches(x, y, size: 64, shuffle: true)`.
Most small-ML agent tasks fail in glue code, not in math.

### 10. Pointful tensor comprehensions (Dex style)

```
let dist = for i in N, j in M: sum((a[i] - b[j]) ^ 2)
```

Index variables range over named dims; the compiler infers the result shape `(N, M)` and emits a
parallel fused loop. Agents write loops naturally; this makes loops fast instead of forbidden, and
removes most need for `vmap`/broadcast tricks.

### 11. Small standard model kit

`linear`, `relu`, `gelu`, `layer_norm`, `dropout`, `embedding`, `attention(q, k, v, mask)`,
`conv2d` (NHWC, per `speed-and-ml.md`), `max_pool2d`, `sgd`, `adam`, `clip_grad_norm`. Fused
attention is one kernel. Each with a shape-typed signature in `potato spec`.

### 12. GPU (post-2.0)

Keep the fused-loop IR target-neutral so a GPU backend can be added later: elementwise/reduction
groups map to one GPU kernel; matmul/attention call vendor libraries or a Triton-like tile
generator *inside the compiler*. Do **not** expose Halide schedules, Triton tiles, Mojo layouts
or SIMD types to programs in 2.0: they enlarge the spec and agents are weak at writing them
(KernelBench). A `device: gpu` placement flag on the program is enough at first.

### 13. Things not to adopt

- A separate kernel sublanguage or a `jit` decorator (two-language seam).
- Named tensors as runtime metadata (PyTorch removed them).
- Implicit NumPy rank promotion broadcasting.
- `vmap`/`xmap`/sharding APIs in 2.0 (comprehensions and named dims cover the agent cases).
- User-visible SIMD/`comptime` metaprogramming (Mojo/Zig power, too much spec surface for agents).

## 5. Suggested spec text (for `potato spec`, about 150 tokens)

```
tensor[f32, (B, N)]   dims: Name = bound per call, 7 = fixed, _ = any
elementwise ops need equal rank; size-1 and scalars broadcast; x[new, :] adds a dim
sum mean max argmax softmax take axis: Name or int; keep: true keeps the dim
rearrange(x, "B C H W -> B (C H W)")
grad(f) / value_and_grad(f); params are records; sgd(p, g, lr:) adam(p, g, st, lr:)
cross_entropy(logits, labels)   never pass softmax output
seed(n) makes all randomness deterministic
for i in N, j in M: expr        builds a tensor (N, M)
```

## 6. Benchmark additions (for the agent eval in DESIGN-2.0 §6)

Add mutation tasks that plant each pain point and measure detection + fix rate: transposed
weight, `(B,1)` vs `(B,)` loss, softmax before cross-entropy, log of softmax, wrong reduction
axis, in-place update of a tape tensor, unseeded randomness in a test. Compare with the same tasks
in PyTorch/NumPy: ptl should turn silent wrong results into compile errors with fixes.

## Sources

- JAX: [tracing docs](https://docs.jax.dev/en/latest/tracing.html); [xmap deprecation](https://jax.readthedocs.io/en/latest/_autosummary/jax.experimental.maps.xmap.html); [shard_map JEP](https://docs.jax.dev/en/latest/jep/14273-shard-map.html); [Sharp edges mirror](https://janssen.readthedocs.io/en/latest/guides/sharp_edges.html).
- PyTorch 2: [Dynamo core concepts](https://docs.pytorch.org/docs/2.11/user_guide/torch_compiler/compile/programming_model.dynamo_core_concepts.html); [compiler FAQ](https://pytorch.org/docs/2.4/_sources/torch.compiler_faq.rst.txt); [troubleshooting](https://pytorch.org/docs/main/torch.compiler_troubleshooting); [PyTorch 2 paper (ASPLOS 2024) blog](https://pytorch.org/blog/pytorch-pytorch-2-paper-tutorial/); [kernel fusion in Inductor](https://pytorch.org/blog/why-is-pytorch-compile-so-fast-kernel-fusion/); [GraphMend](https://arxiv.org/html/2509.16248v1).
- PyTorch named tensors: [2.13 release notes (removal)](https://newreleases.io/project/pypi/torch/release/2.13.0); [status thread](https://discuss.pytorch.org/t/status-of-named-tensors/172278).
- [Rush, Tensors Considered Harmful](https://nlp.seas.harvard.edu/NamedTensor); [Chiang, Rush, Barak, Named Tensor Notation](https://arxiv.org/abs/2102.13196).
- [jaxtyping](https://pypi.org/project/jaxtyping); [einops paper, ICLR 2022](https://iclr.cc/virtual/2022/oral/6603).
- Dex: [Maclaurin et al., Dex: Array Programming with Typed Indices (2019)](https://mlanthology.org/neuripsw/2019/maclaurin2019neuripsw-dex); [Paszke et al., Getting to the Point (ICFP 2021)](https://arxiv.org/abs/2104.05372); [Oxford Dex slides](https://www.cs.ox.ac.uk/files/13396/Getting%20to%20the%20Point%20with%20Dex.pdf).
- Futhark: [flattening / size types paper summary](https://hgpu.org/?p=17903); [reference manual](https://futhark.readthedocs.io/en/latest/genindex.html).
- [Triton (Tillet, Kung, Cox, MAPL 2019)](https://www.eecs.harvard.edu/~htk/publication/2019-mapl-tillet-kung-cox.pdf); [Anatomy of a Triton attention kernel](https://arxiv.org/pdf/2511.11581).
- [Halide, CACM research highlight](https://cacm.acm.org/?p=93590); [Halide project](https://people.csail.mit.edu/jrk/halide12/).
- tinygrad: [PyPI/README](https://pypi.org/project/tinygrad/); [unofficial walkthrough](https://tinygrad.q42.duckdns.org/).
- Taichi: [Taichi sparse paper](https://www.csail.mit.edu/node/8389); [AsyncTaichi](https://arxiv.org/pdf/2012.08141); [Hu thesis](https://yuanming.taichi.graphics/publication/2021-taichi-thesis/).
- Julia: [LWN on Julia 1.6 latency](https://lwn.net/Articles/856819); [State of AD in 2024](https://discourse.julialang.org/t/state-of-ad-in-2024/112601); [Lux AD guide](https://lux.csail.mit.edu/stable/manual/autodiff); [Enzyme NeurIPS 2020](https://neurips.cc/virtual/2020/poster/17428); [Enzyme](https://enzyme.mit.edu/).
- Mojo: [LayoutTensor docs](https://docs.modular.com/stable/api/mojo/layout/layout_tensor/LayoutTensor/); [layout package](https://docs.modular.com/stable/api/mojo/layout/); [Mojo for financial AI (2026)](https://arxiv.org/pdf/2606.16059); [community guide (secondary)](https://cuberoot.me/code/language/mojo).
- Zig: [vectors and SIMD](https://www.luisllamas.es/en/zig-vectors-simd/); [comptime limits thread](https://ziggit.dev/t/comptime-performance-limits/12552).
- Bugs: [Wu et al., tensor shape faults](https://arxiv.org/abs/2106.02887v1); [Deep-Bench](https://arxiv.org/pdf/2502.18726); [PyTea](https://ar5iv.labs.arxiv.org/html/2112.09037); [KernelBench](https://arxiv.org/pdf/2502.10517).
