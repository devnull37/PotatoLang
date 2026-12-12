//! Yukon tier 0: lazy register bytecode, stable Rust match dispatch, RC/COW values.
pub mod bytecode;
pub(crate) mod fuse;
pub mod ops;
pub mod quicken;
mod vm;
pub use bytecode::{Program, Proto, Span};
pub use vm::{catchable, NativeExecutor, Outcome, TraceFrame, Vm, VmBuffers, VmFault};

mod sampling;
