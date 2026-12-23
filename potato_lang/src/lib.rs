//! # PotatoLang 🥔
//!
//! A small language built for agents: few tokens, one way to write each thing, and
//! machine-readable diagnostics. This crate holds the lexer, parser, interpreter, formatter,
//! the 1.0 -> 2.0 migrator, the test runner and the four "bakers" (transpilers to Rust,
//! JavaScript, Python and x86-64 assembly). The `potato` binary is a thin command line around
//! it, and the same code compiles to WebAssembly for the playground.

pub mod agent;
pub mod ast;
pub mod backends;
pub mod builtins;
pub mod error;
pub mod docs;
pub mod facts;
pub(crate) mod fast_expr;
pub mod fmt;
pub mod interp;
pub mod legacy;
pub mod lexer;
pub mod migrate;
pub mod lsp;
pub mod mcp;
pub mod parser;
pub mod pkg;
pub mod testing;
pub mod value;
pub mod vm;
pub mod yukon;
/// Phase 1: embeddable deny-by-default sandbox with budgets, host tools, sessions and receipts.
pub mod sandbox;
/// Phase 3: `potato sandbox`, the sandbox on the command line.
pub mod sandbox_cli;
/// `potato verify`: property tests, contracts and model checks in the sandbox.
pub mod verify_cli;
mod verify_keys;
/// `potato effects`: what each function of a Python file can touch.
pub mod effects_cli;
/// Phase 3: `potato code-mode`, a three-tool Code Mode MCP server over the sandbox.
pub mod code_mode;
/// Phase 2: the Python 3 dialect (`Dialect::Python`), lowered onto the Yukon pipeline.
pub mod py_dialect;
/// P4: typed Yukon HIR lowering and dynamic entry boundaries for the native tier.
#[cfg(feature = "jit")]
pub mod jit;

#[cfg(target_arch = "wasm32")]
mod wasm;

pub use error::{ErrorKind, PotatoError};
pub use interp::{Interp, Io};
pub use parser::parse_program;
pub use py_dialect::{check_source_with_dialect, Dialect};
pub use sandbox::{CompiledProgram, ExecutionReceipt, Sandbox, SandboxError, SandboxPolicy, SandboxSession, SandboxWorkspace, SessionStep, ToolCallRecord, WorkspaceSnapshot};

use std::collections::VecDeque;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CODENAME: &str = "Yukon";
/// P5 four-tier race, also available in VM-only builds with an unavailable JIT row.
#[path = "jit/race.rs"]
pub mod tier_race;
pub const TAGLINE: &str = "the one built for agents";

/// The whole language on one page (`potato spec`, also SPEC.md at the top of the repo).
pub const SPEC: &str = include_str!("../../SPEC.md");

pub fn version_line() -> String {
    format!("PotatoLang {} \"{}\" - {}", VERSION, CODENAME, TAGLINE)
}

/// Options for running a program.
#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    pub seed: Option<u64>,
    pub no_sleep: bool,
    /// 0 means the default.
    pub max_depth: usize,
    /// Use the tree-walking interpreter (the reference) instead of the bytecode VM.
    pub tree: bool,
}

/// Parse and run a program (with the bytecode VM, or the tree walker when `opts.tree`).
/// Returns the exit code, or the error.
pub fn run_program(src: &str, io: &mut dyn Io, opts: &RunOptions) -> Result<i32, PotatoError> {
    let prog = parse_program(src)?;
    if !opts.tree {
        let mut vm = vm::Vm::new(io, opts.seed);
        vm.no_sleep = opts.no_sleep;
        if opts.max_depth > 0 {
            vm.max_depth = opts.max_depth;
        }
        match vm.load(&prog) {
            Ok(main) => return vm.run_main(&main),
            // Too big for the VM's 16-bit registers: the tree walker can still run it. Nothing
            // has run yet, so nothing happens twice.
            Err(_) => {
                drop(vm);
            }
        }
    }
    let mut it = Interp::new(io, opts.seed);
    it.no_sleep = opts.no_sleep;
    if opts.max_depth > 0 {
        it.max_depth = opts.max_depth;
    }
    it.run(&prog)
}

/// An `Io` that reads from a list of lines and collects output in a string. Great for tests.
#[derive(Default)]
pub struct BufferIo {
    pub input: VecDeque<String>,
    pub output: String,
    pub slept_ms: u64,
    pub clock: f64,
}

impl BufferIo {
    pub fn new(stdin: &str) -> Self {
        BufferIo { input: stdin.lines().map(|s| s.to_string()).collect(), output: String::new(), slept_ms: 0, clock: 1_700_000_000_000.0 }
    }
}

impl Io for BufferIo {
    fn print(&mut self, text: &str) {
        self.output.push_str(text);
    }
    fn read_line(&mut self) -> Option<String> {
        self.input.pop_front()
    }
    fn sleep(&mut self, ms: u64) {
        self.slept_ms += ms;
        self.clock += ms as f64;
    }
    fn now_ms(&mut self) -> f64 {
        self.clock
    }
}

/// Run a program with canned input. Returns (output, exit code). Errors are rendered (without
/// colour) onto the end of the output, which is exactly what the golden tests want.
pub fn run_to_string(src: &str, stdin: &str, seed: u64) -> (String, i32) {
    run_to_string_with(src, stdin, seed, false)
}

/// `run_to_string` with the tree-walking interpreter (the reference, for differential tests).
pub fn run_to_string_tree(src: &str, stdin: &str, seed: u64) -> (String, i32) {
    run_to_string_with(src, stdin, seed, true)
}

pub fn run_to_string_with(src: &str, stdin: &str, seed: u64, tree: bool) -> (String, i32) {
    // Deeply recursive programs need a big stack; test threads only have a small one.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (src, stdin) = (src.to_string(), stdin.to_string());
        return std::thread::Builder::new()
            .stack_size(512 * 1024 * 1024)
            .spawn(move || run_to_string_here(&src, &stdin, seed, tree))
            .expect("could not start the potato thread")
            .join()
            .expect("the potato thread crashed");
    }
    #[allow(unreachable_code)]
    run_to_string_here(src, stdin, seed, tree)
}

fn run_to_string_here(src: &str, stdin: &str, seed: u64, tree: bool) -> (String, i32) {
    let mut io = BufferIo::new(stdin);
    let opts = RunOptions { seed: Some(seed), no_sleep: true, max_depth: 0, tree };
    let r = run_program(src, &mut io, &opts);
    let mut out = io.output;
    match r {
        Ok(code) => (out, code),
        Err(e) => {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&e.render("program.ptl", src, false));
            (out, e.exit_code())
        }
    }
}

/// P10 source-attributed VM/JIT profiler.
pub mod profiler;

/// W-FFI: C ABI interop.
pub mod ffi;
