//! The Yukon front end (ptl2, DESIGN-YUKON §2 and §6.2).
//!
//! - `lexer`: the full literal grammar, f-strings, implicit line joining (F3).
//! - `ast`: the syntax tree (F3: expressions; F4 adds statements, blocks and types).
//! - `parser`: Python-precedence expressions (F3) and recovering statements, blocks and types
//!   (F4). `parse_program(source, file)` returns a recovered `Program` and verified diagnostics.
//!
//! The phase-1 front end (`crate::lexer`, `crate::parser`, `crate::ast`) stays in use by the
//! interpreter, the VM and the bakers until R3/P1 move them onto this one.

pub mod ast;
pub(crate) mod fx;
pub mod lexer;
pub mod parser;
pub mod resolver;

pub use parser::{parse_expr, parse_expr_lines, verify_fixes};
pub use crate::fmt::foreign::{parse_program, parse_program_unverified};
pub use resolver::{check_program, check_with_loader, resolve_program, CheckedProgram, Resolution};

// F8 typed HIR and whole-program checker. Resolver-only entry points remain available for
// clients that intentionally inspect bindings before inference.
pub mod hir;
pub mod checker;
mod signatures;
pub use checker::{check_typed_fast, check_typed_on_host, check_typed_program, check_typed_sandbox, check_typed_unverified, check_typed_with_loader, infer_program, SandboxCheckOpts, TypedProgram};
pub mod type_query;
pub mod type_cli;
/// F9 symbolic tensor constraints, entry guards and named-axis lowering.
pub mod shapes;

/// M5 stable-loss misuse diagnostics.
pub mod ml;
