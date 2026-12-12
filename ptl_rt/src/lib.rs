//! `ptl_rt`: the PotatoLang 2.0 "Yukon" runtime shared by every tier.
//!
//! - R1a (values and containers): `value`, `string`, `list`, `dict`, `set`, `record`, `hash`, `error`.
//! - R1b (numerics and formatting): `num`, `fmt`.

pub mod num;
pub mod clock;
pub mod fmt;

pub mod error;
pub mod hash;
pub(crate) mod slab;
pub mod string;
pub mod list;
pub mod dict;
pub mod set;
pub mod record;
pub mod value;

/// Bounded walks over nested values (iterative drop, depth limit) and the native stack left.
pub mod nest;
pub mod stack;

pub use dict::Dict;
pub use error::{Fault, RtResult};
pub use list::{List, Tuple};
pub use record::{Record, RecordType};
pub use set::Set;
pub use string::Str;
pub use value::{Func, FuncKind, Range, Value, ValueIter};

/// R2 Python-compatible builtin library and injected host effects.
pub mod builtins;

/// M3 tensor values, indexing and operator dispatch shared by interpreter and VM.
pub mod tensor;
pub use tensor::Tensor;

/// I1 Python interop (libpython loaded with dlopen at run time).
pub mod py;

/// M4 functional gradients and callable dispatch over structured parameters.
pub mod autograd;

/// M5 functional optimizers and minibatches.
pub mod model;
pub mod training;

/// R4 scalar and tensor assertions.
pub mod testing;

/// W-THREAD isolate-style threads: `spawn`, `chan`, `par_map`.
pub mod thread;

/// W-FFI: C ABI calls and explicitly owned buffers.
pub mod ffi;

/// Phase 1 sandbox: deny-by-default capabilities, hard budgets, virtual filesystem host.
pub mod sandbox;
