# Python interop for ptl2 Yukon

Research note, 2026-10-09. Scope: importing and calling installed CPython modules
from ptl2 (`numpy`, `pandas`, `requests`, `torch`), with a fast native language
remaining the primary execution path. This follows the North star in
[`DESIGN-2.0.md`](../../DESIGN-2.0.md#north-star-from-the-user-2026-10-09): keep
the Python ecosystem without making Python calls look like native ptl code or
putting Python startup on every run.

## Recommendation

Embed CPython in the Rust host through **optional PyO3 support**, initially
behind a Cargo feature such as `python` (and a user-facing `--features python`
or separately built executable). Keep `ptl_tensor` usable with no Python
dependency. Initialize one CPython interpreter lazily per process; cache
modules and Python object handles; enter Python only around Python operations.
Do not create a subprocess per call and do not translate arbitrary Python
modules into ptl.

Represent Python objects as opaque handles in ptl's dynamic `Value`, and make
conversion at the boundary explicit and predictable. Scalars and basic
containers convert naturally; unknown instances stay Python objects. Tensor
exchange should first support safe CPU copies, then add carefully constrained
shared buffers and DLPack. JIT/native ptl code must never silently call through
to an opaque Python object: crossing the boundary is a dynamic call / deopt
point and pays interpreter-call overhead.

Suggested surface syntax:

```ptl
let np = py("numpy")        # importlib.import_module, cached in this runtime
let a = np.arange(12).reshape(3, 4)
let y = np.mean(a)

let pd = py("pandas")
let frame = pd.read_csv("data.csv")

let requests = py("requests")
let response = requests.get(url, timeout=10)
```

The north-star spelling can also be accepted as sugar:

```ptl
import py "numpy" as np
```

Keep `py("...")` an ordinary expression for the MVP, so users can store and
pass module handles and import conditionally. The parser can later add the
import declaration without changing runtime semantics. Attribute lookup,
calling, indexing, iteration, and keyword arguments on a Python handle should
use Python behavior. `py("no_such_module")` raises a language `PyImportError`
with the module name and original Python exception as its cause.

## What the other runtimes teach us

| System | Relevant design | Lesson for ptl2 |
|---|---|---|
| Mojo | `Python.import_module("numpy")` returns a `PythonObject`; use normal Python module APIs and provide a Python environment at runtime. It reuses CPython and does not bundle packages into a built executable. | Keep the wrapper thin and familiar, retain opaque Python objects, and make runtime Python selection/dependencies visible. [Mojo: calling Python](https://docs.modular.com/mojo/manual/python/python-from-mojo), [Mojo project setup](https://docs.modular.com/mojo/manual/get-started/index.html) |
| PyO3 | Rust bindings to CPython with owned `Py<T>` references, GIL/thread-state attachment, initialization, exception conversion, and embedding/linking modes. | This is the lowest-friction bridge for a Rust-hosted language. Hide PyO3 in a backend module so `Value`/VM APIs do not expose PyO3 types directly. [PyO3 guide](https://pyo3.rs/v0.29.3/), [embedding and distribution](https://pyo3.rs/v0.29.3/building-and-distribution) |
| Julia PyCall / PythonCall | `pyimport` / `pyimport("math")`, generic `PyObject`/`Py`, automatic basic conversions, explicit escape hatch to retain a Python object, keyword calls, and opt-in array wrappers that avoid copies. | Offer a simple common path plus explicit typed conversions and an opaque-object escape hatch. Make copy/view semantics selectable and documented. [PyCall](https://github.com/JuliaPy/PyCall.jl), [PythonCall](https://juliapy.github.io/PythonCall.jl/stable/) |
| Lupa | Lupa embeds Lua in CPython (the reverse direction from this request). It distinguishes converted primitive values from wrapped object references and exposes explicit table conversion helpers. | Useful precedent for a bridge's wrapper/conversion rules, but not a Python embedding backend for ptl2. Make lossy container conversion explicit and preserve reference identity for opaque values. [Lupa](https://github.com/scoder/lupa) |
| GraalPy | Embeds a Python runtime via a polyglot `Context`, with configurable runtime access and packaging through Maven/Gradle. | A managed guest runtime can be attractive when the host is JVM-based; for ptl2's Rust/Cranelift host it means adopting another runtime and package-compatibility surface. Prefer CPython/PyO3 for compatibility with native extension packages. [GraalPy embedding](https://graalpy.org/jvm-developers/docs/) |

## Runtime and value model

### Runtime ownership and GIL

Add a `PythonRuntime` owned by the process-level ptl runtime, not by an
individual function frame. It owns initialization state, selected Python
configuration, module cache, and any global Python references. Initialize on
first `py(...)` use and do not finalize CPython during normal ptl execution:
extension modules and Python global state may not be safely torn down and
reinitialized. If a process embeds multiple ptl runtimes, they should share
this one interpreter initially.

Every operation on a Python object must run while attached to its interpreter
thread state. With the ordinary GIL build this means holding the GIL; PyO3's
attachment API is the boundary. Do not hold the GIL while ptl runs native tensor
kernels or long native computations: detach around those operations when no
Python values are accessed. Python calls remain serialized by the GIL unless
the called extension releases it.

CPython 3.13 introduced an optional free-threaded build (`t` ABI); it is not a
blanket switch that makes all packages parallel. Extensions may be unsupported
or turn the GIL back on, and attached thread states remain necessary in
free-threaded mode. First release should target the regular GIL-enabled CPython
ABI. Treat free-threaded support as a later compatibility target after
PyO3 and the selected NumPy/Pandas/PyTorch stack have been validated; never
assume ptl's threads can concurrently touch Python objects. [Python
free-threading status](https://docs.python.org/3/howto/free-threading-python.html),
[PEP 703](https://peps.python.org/pep-0703/), [thread states](https://docs.python.org/3/c-api/threads.html),
[PyO3 free-threading guide](https://pyo3.rs/v0.29.3/free-threading)

### Mapping ptl values to Python

Add a feature-gated internal variant conceptually equivalent to
`Value::PythonObject(Py<PyAny>)`; keep the actual PyO3 type behind an internal
wrapper. The wrapper owns a Python reference and records/validates interpreter
identity if alternate interpreters ever become supported. Python handles are
not serializable, hashable by default, or valid after interpreter shutdown.

| ptl value | Python value on argument conversion |
|---|---|
| `null` | `None` |
| `bool` | `bool` (test before integer; Python `bool` subclasses `int`) |
| `int` | arbitrary-precision Python `int` |
| `float` | Python `float` |
| `text` | Unicode `str` |
| list / tuple | recursive Python `list` / `tuple`, preserving ptl's container kind |
| map / record | `dict` with converted keys and values |
| callable | initially reject with a clear conversion error; later wrap as a Python callable that re-enters ptl |
| tensor | explicit `py_tensor(...)` conversion policy below |
| Python object | pass the same referenced Python object through without conversion |

For Python returns, convert `None`, `bool`, integers that fit ptl's integer
range, floats, strings, and recursive basic `list`/`tuple`/`dict` values.
Return out-of-range Python integers or unsupported/cyclic containers as opaque
Python objects rather than truncating or recursing forever. Keep unknown user
classes, `numpy.ndarray`, `pandas.DataFrame`, `torch.Tensor`, generators, and
callables opaque unless the user requests a conversion. Add explicit helpers
such as `int(x)`, `float(x)`, `str(x)`, `list(x)`, and `tensor(x, copy: true)`;
conversion failure is a typed error, not an implicit lossy cast.

Python attribute/method lookup should happen dynamically on each execution
initially; cache the imported module and optionally cache resolved attributes
once profiles justify it. Preserve keyword arguments and positional argument
order. Do not promise that Python calls can be specialized by the JIT: the call
is an opaque side effect, and ptl must spill live values and re-enter the VM at
the boundary.

### Error mapping

Catch PyO3 `PyErr` at the ptl operation boundary and produce a language error
with stable category/code (`python.import`, `python.attribute`,
`python.call`, `python.convert`, `python.tensor`). Include the Python exception
class, `str(exception)`, and formatted traceback in diagnostic metadata; show
the ptl source span first and append the Python traceback as a nested cause.
Keep the original Python exception object only while the runtime is alive if
`catch`/inspection is eventually supported. Import-not-found maps separately
from an exception thrown inside an imported module. Do not panic or flatten a
Python traceback into an unstructured Rust string. PyO3 represents Python
exceptions as `PyErr`/`PyResult`, allowing propagation through Rust `?` paths.
([PyO3 error handling](https://pyo3.rs/v0.29.3/function/error-handling))

## Tensor exchange and zero-copy

`ptl_tensor` currently owns dtype-tagged, 32-byte-aligned buffers behind
`Arc<Storage>`; views share that storage and carry shape, positive strides, and
offset. That is a good base for retaining ptl-owned memory, but the storage
enum is private and assumes its own allocation. A Python view must keep the
owner alive and must not let Python mutate memory while Rust has an aliased
immutable reference. Current kernels and the ptl tensor API also need an audit
before arbitrary foreign alignment/mutability can be accepted.

### Staged contract

1. **MVP copies:** `tensor(py_value)` copies supported numeric NumPy arrays to
   ptl row-major storage; `np.asarray(t)`/`to_numpy(t)` returns a NumPy-owned
   copy. Support `f32`, `f64`, `i32` first. This is safe for arbitrary
   contiguity and starts the ecosystem path without an unsound FFI boundary.
2. **CPU shared buffers:** add opt-in `tensor(py_array, copy: false)` and
   `to_numpy(t, copy: false)` for supported CPU dtype, positive-stride arrays.
   Implement an external-buffer storage owner in `ptl_tensor` holding a stable
   pointer plus a ref-counted Python/buffer owner and a release callback. On
   NumPy input, acquire a `Py_buffer` and retain its exporter until the final
   ptl view drops; always pair acquisition with `PyBuffer_Release`. For ptl to
   NumPy, create an ndarray whose base object owns an `Arc<Tensor>` so storage
   cannot be freed early. Reject writes or use copy-on-write / explicit
   `mutable_view` until aliasing rules are defined. Ensure alignment is
   sufficient for ptl kernels or use unaligned loads/fallback kernels.
3. **DLPack CPU, then device:** implement `__dlpack__` and
   `__dlpack_device__` for a ptl-owned tensor exporter; import compatible
   NumPy/Torch objects through the same protocol. DLPack describes dtype,
   device, shape, strides, byte offset, and managed lifetime/deleter, and
   supports CPU and accelerator devices. It is the right cross-framework
   tensor protocol, but its capsule ownership is one-shot and must obey the
   negotiated stream semantics. Start with CPU and supported dtypes; support
   GPU only when ptl_tensor has a matching device backend. [DLPack](https://github.com/dmlc/dlpack),
   [NumPy interoperability](https://numpy.org/doc/stable/user/basics.interoperability.html),
   [PyTorch `from_dlpack`](https://docs.pytorch.org/docs/stable/generated/torch.from_dlpack.html)

The Python buffer protocol is suited to CPU memory and includes shape/stride
metadata, but it is not a GPU tensor protocol. DLPack is device-aware. NumPy's
`from_dlpack` produces a view where possible; PyTorch documents that
`torch.from_dlpack` shares memory and in-place writes are visible through both
objects. Therefore the API should distinguish `copy: true` (safe, independent
ownership) from `copy: false` (shared mutation, caller accepts aliasing) and
should never imply a copy-free transfer where conversion, layout normalization,
device movement, or dtype conversion is necessary. [Python buffer protocol](https://docs.python.org/3/c-api/buffer.html),
[NumPy DLPack details](https://numpy.org/doc/stable/user/basics.interoperability.html#dlpack-protocol)

Zero-copy eligibility should be checked at runtime. Initially reject or copy
when dtype is unsupported (including object, `f16`/`bf16`, or incompatible
bool), device is not CPU, strides are negative, the layout cannot be represented
by ptl, memory is read-only for a mutable request, storage alignment fails, or
the lifetime cannot be retained. ptl currently uses unsigned strides, so
negative-stride arrays need a copy. pandas columns/blocks are not one uniform
array contract; preserve DataFrames as opaque Python values and let users pass
individual NumPy/extension arrays through the tensor conversion API.

## Startup, environments, and packaging

CPython's cold initialization and importing a large package are inherently
different costs from a native ptl call. Do not claim a fixed startup penalty
without benchmarks. Initialize only when Python interop is first used, reuse
the interpreter and module objects for process lifetime, and benchmark these
separately: no-Python ptl startup; first Python use; first `import numpy`;
repeated warm Python calls; scalar conversion; and array copy/share. The
normal ptl path should not link or initialize Python when the feature is off.
With interop enabled but unused, preserve lazy initialization.

At build time PyO3 discovers a Python interpreter (active virtualenv first by
default) to configure headers/linking. At runtime, a dynamically embedded
binary also needs a compatible `libpython` discoverable by the OS loader and a
valid standard library / `sys.path`; the build-time interpreter is not a
reliable package manager for the user's runtime. Python's embedding config
(`PyConfig`, `home`, `program_name`, module search paths) exists to control
these paths. Virtualenv prefixes affect `sys.prefix` and module lookup, while
the Python shared library can be installed separately. [PyO3 build config and
embedding](https://pyo3.rs/v0.29.3/building-and-distribution), [Python
embedding](https://docs.python.org/3/extending/embedding.html), [Python
initialization path configuration](https://docs.python.org/3/c-api/init_config.html),
[venv path initialization](https://docs.python.org/3/library/sys_path_init.html)

Recommended user contract:

- `potato run --python PATH` or `PTL_PYTHON=PATH` selects a CPython executable
  / environment; otherwise use the configured/default compatible CPython.
- Resolve Python home, version, standard library, and environment package paths
  from that executable using `sysconfig`/`sys.prefix`; fail early with a
  diagnostic when the runtime library or stdlib is absent.
- Build/deploy guidance: install `numpy`, `pandas`, `requests`, and `torch` in
  that environment (uv/venv or conda); the ptl executable does not vendor these
  packages. Document platform loader paths for `libpython` and use a launcher
  or rpath strategy where appropriate. PyO3 notes that dynamic linking is the
  practical embedding mode; static linking is complicated, while shipping a
  complete self-contained environment is a separate packaging project.
- Provide `potato doctor --python` (or equivalent) to show selected executable,
  Python version, `libpython`, `sys.prefix`, `sys.path`, and import test status.
- Do not support mixing a libpython from one minor ABI with extension modules
  installed for another. Start with CPython 3.11–3.13 regular ABI, then expand
  only after CI covers the package wheels and platforms.

There is a tradeoff between predictable setup and relying on system Python.
For Yukon, prefer user-selected venv/conda environments (matching the
"ecosystem, no setup friction" goal) over bundling CPython into every ptl
binary. `requests` and pandas then work naturally, and users can install
PyTorch's platform-specific build in the same environment. A future optional
managed environment can improve onboarding, but should not silently download
large packages at ptl startup.

## Minimal implementation plan

1. **Feature and host lifecycle (small vertical slice).** Add an optional PyO3
   dependency in the executable crate only. Create `PythonRuntime`, initialize
   once on first request, enter an attached Python context, import/cache a
   module, and return an opaque `PythonObject` value. Preserve the zero-Python
   default build. Pin a supported PyO3 release and CPython range.
2. **Dynamic operations.** Add attribute, call, index, iteration, and kwargs
   operations for that value in the interpreter. Define what Python values
   print as and ensure Python object identity is stable. Keep opaque Python
   objects out of JIT/native typed regions; compile the boundary as a VM call.
3. **Conversions and diagnostics.** Implement the scalar/container mapping
   table, explicit conversion builtins, trace-preserving Python errors, and
   import-time diagnostics for a missing interpreter/package. Add smoke examples
   for `math`, `json`, `numpy`, `pandas`, and `requests`; Torch is a separate
   optional integration check because install size/platform wheels vary.
4. **Environment tooling.** Add `--python` / `PTL_PYTHON`, runtime probing,
   documented venv instructions, and `doctor --python`. CI should test a fresh
   ordinary Python install plus a venv; do not make Python tests mandatory for
   users without the feature.
5. **Measure overhead.** Benchmark first-use/import/warm-call/copy paths and
   compare loops kept in ptl versus Python callback loops. Document that Python
   is for ecosystem calls and that ptl hot loops/tensor kernels should remain
   native. Cache module handles; only add attribute inline caches if measured.
6. **Tensor copies, then safe sharing.** First implement NumPy copy-in/copy-out
   for `f32`, `f64`, `i32`. Then evolve storage to retain foreign buffer owners
   with read-only semantics / explicit mutable borrowing. Add zero-copy NumPy
   tests that verify shared mutation and lifetime after Python and ptl handles
   are dropped. Add DLPack exporter/importer for CPU and verify with
   `np.from_dlpack` and `torch.from_dlpack`; defer GPU until ptl has a device
   backend.
7. **Compatibility work.** Test GIL-enabled CPython 3.11–3.13 first. Track
   free-threaded 3.13+ separately and validate package-level behavior and
   PyO3 support before advertising it.

## Verification matrix for implementation

| Case | Expected contract |
|---|---|
| Module absent / wrong Python selected | Stable import error identifies environment and module |
| Python exception in module call | ptl span plus exception class/message/traceback retained |
| int overflow / cyclic list / unknown object | No truncation or recursion loop; return opaque handle or explicit conversion error |
| repeated import and method calls | One interpreter, cached module, no repeated module initialization |
| ptl tensor copy | Independent data; dtype/shape preserved or explicit unsupported-dtype error |
| shared CPU tensor | Owner retained, strides/dtype/alignment validated, aliasing visibly shared, no premature free |
| read-only, non-contiguous, negative-stride, GPU input | Copy when requested and possible; otherwise clear error; never silently claim zero-copy |
| Python feature disabled | Existing ptl2 build/runtime remains free of Python linkage and initialization |

## Sources

Primary references are linked in the relevant sections. Main source set:

- Modular, [Calling Python from Mojo](https://docs.modular.com/mojo/manual/python/python-from-mojo) and [project setup](https://docs.modular.com/mojo/manual/get-started/index.html).
- PyO3, [user guide](https://pyo3.rs/v0.29.3/), [types and object ownership](https://pyo3.rs/v0.29.3/types), [errors](https://pyo3.rs/v0.29.3/function/error-handling), [embedding/distribution](https://pyo3.rs/v0.29.3/building-and-distribution), [free threading](https://pyo3.rs/v0.29.3/free-threading).
- Julia, [PyCall](https://github.com/JuliaPy/PyCall.jl), [PythonCall overview](https://juliapy.github.io/PythonCall.jl/stable/), [PythonCall reference](https://juliapy.github.io/PythonCall.jl/stable/pythoncall-reference/).
- Lupa, [project documentation](https://github.com/scoder/lupa).
- GraalPy, [embedding in Java](https://graalpy.org/jvm-developers/docs/).
- Python, [embedding](https://docs.python.org/3/extending/embedding.html), [initialization config](https://docs.python.org/3/c-api/init_config.html), [buffer protocol](https://docs.python.org/3/c-api/buffer.html), [thread states](https://docs.python.org/3/c-api/threads.html), [free-threading](https://docs.python.org/3/howto/free-threading-python.html), [PEP 703](https://peps.python.org/pep-0703/), [path initialization](https://docs.python.org/3/library/sys_path_init.html).
- Tensor interoperability, [DLPack](https://github.com/dmlc/dlpack), [NumPy interoperability](https://numpy.org/doc/stable/user/basics.interoperability.html), [PyTorch `from_dlpack`](https://docs.pytorch.org/docs/stable/generated/torch.from_dlpack.html).
