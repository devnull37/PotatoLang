//! ptl_jit: a typed IR and a Cranelift JIT for ptl2 Yukon's native path.
//!
//! IR v2 (work package P3): Yukon numerics (true `/`, floor `//` and `%`, `**`, bitwise ops,
//! the `inf` rule), records, unboxed `list[T]` with copy-on-write, `T | None`, opaque runtime
//! handles and tensor descriptors. See [`ir`] for the semantics and [`abi`] for the memory ABI.
//!
//! ```
//! use ptl_jit::{ir::*, ir::build::*, Jit};
//! let mut m = Module::new();
//! let mut f = Function::new("add1", &[("x", Ty::I64)], Some(Ty::I64));
//! let x = f.param(0);
//! f.body = vec![ret(add(var(x), int(1)).at(3))];
//! m.add(f);
//! let code = Jit::new().compile(&m).unwrap();
//! assert_eq!(code.call_i64("add1", &[41]).unwrap(), 42);
//! let err = code.call_i64("add1", &[i64::MAX]).unwrap_err();
//! assert_eq!(err.runtime().unwrap().line, 3);
//! ```

pub mod abi;
pub mod error;
pub mod ir;
pub mod divmagic;
mod jit;
mod opt;
mod range;
mod simd;
pub mod cache;
pub mod background;
pub mod layout;
pub mod num;
pub mod refinterp;
pub mod runtime;
pub mod verify;
#[cfg(test)]
mod strength_tests;

pub use error::{CallError, ErrorKind, JitError, RuntimeError};
pub use ir::{Module, Ty, Value};
pub use jit::{CallOptions, CompiledModule, Jit, OptLevel};
pub use runtime::RtCtx;
pub use verify::verify;

/// P10 opt-in cost callbacks for native execution.
pub mod profiling;
