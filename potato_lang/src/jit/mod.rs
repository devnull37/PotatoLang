//! P4: Yukon HIR → P3 typed IR. This module does no tier selection or execution (P5).
//!
//! `lower_checked` is the safe front-end entry point; `lower_hir` consumes an already valid
//! F8 HIR. Unsupported/dynamic functions and their callers are reported for VM fallback.
//! The resulting module has stable source-order IDs, passes P3's verifier, and includes
//! an entry stub for every native function. Stubs check dynamic arguments once before
//! entering its unboxed body. Direct typed-to-typed calls bypass the stubs.
//!
//! Runtime imports retain semantic operation names and concrete signatures. P5/M6 register
//! their implementations before compiling; no dynamic `Any` operation is silently emitted.

pub mod boundary;
mod lower;
pub mod outline;
pub mod tier;
pub(crate) mod hosts;
mod native_values;
pub(crate) mod walk;
mod semantics;
mod specialize;
pub mod tensors;
pub use lower::{lower_checked, lower_hir, EntryStub, Fallback, HostBinding, LowerError, Lowered};

pub(crate) mod aot;

mod profiling;
