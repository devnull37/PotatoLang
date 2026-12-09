//! `potato test`: run a program's `test "name" ... end` blocks.
//!
//! The program's top level runs first (its output is captured), so tests can use its
//! functions and globals. Then each test runs in order, like a function with no parameters.
//! A test passes when it reaches its `end` without a problem (a failed `assert` is a problem).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::ast::{Program, TestDef};
use crate::error::PotatoError;
use crate::interp::{Interp, Io};
use crate::vm::Vm;

pub struct TestResult {
    pub name: String,
    pub line: usize,
    pub ok: bool,
    pub error: Option<PotatoError>,
    /// What the test printed.
    pub output: String,
}

pub struct TestReport {
    /// A problem in the top level of the program (tests still run after it).
    pub setup_error: Option<PotatoError>,
    pub setup_output: String,
    pub results: Vec<TestResult>,
}

impl TestReport {
    pub fn passed(&self) -> usize {
        self.results.iter().filter(|r| r.ok).count()
    }
    pub fn failed(&self) -> usize {
        self.results.len() - self.passed()
    }
    pub fn ok(&self) -> bool {
        self.setup_error.is_none() && self.failed() == 0
    }
}

struct CaptureIo {
    out: Rc<RefCell<String>>,
    input: VecDeque<String>,
    clock: f64,
}

impl Io for CaptureIo {
    fn print(&mut self, text: &str) {
        self.out.borrow_mut().push_str(text);
    }
    fn read_line(&mut self) -> Option<String> {
        self.input.pop_front()
    }
    fn sleep(&mut self, ms: u64) {
        self.clock += ms as f64;
    }
    fn now_ms(&mut self) -> f64 {
        self.clock
    }
}

/// Run every test in a parsed program (with the bytecode VM). Sleeps are skipped; input comes
/// from `stdin`.
pub fn run_tests(prog: &Program, stdin: &str, seed: u64) -> TestReport {
    run_tests_with(prog, stdin, seed, false)
}

/// `run_tests`, with the tree-walking interpreter when `tree` is true.
pub fn run_tests_with(prog: &Program, stdin: &str, seed: u64, tree: bool) -> TestReport {
    let out = Rc::new(RefCell::new(String::new()));
    let mut io = CaptureIo { out: out.clone(), input: stdin.lines().map(|s| s.to_string()).collect(), clock: 1_700_000_000_000.0 };
    let mut engine: Box<dyn Engine> = if tree {
        let mut it = Interp::new(&mut io, Some(seed));
        it.no_sleep = true;
        it.assert_details = true;
        Box::new(it)
    } else {
        let mut vm = Vm::new(&mut io, Some(seed));
        vm.no_sleep = true;
        vm.assert_details = true;
        Box::new(vm)
    };
    let setup_error = engine.run(prog).err();
    let setup_output = std::mem::take(&mut *out.borrow_mut());
    let mut results = Vec::new();
    for t in &prog.tests {
        let r = engine.run_test(t);
        let output = std::mem::take(&mut *out.borrow_mut());
        let (ok, error) = match r {
            Ok(None) | Ok(Some(0)) => (true, None),
            Ok(Some(code)) => (false, Some(PotatoError::runtime(t.line, 0, 0, format!("The test called exit({}).", code)))),
            Err(e) => (false, Some(e)),
        };
        results.push(TestResult { name: t.name.clone(), line: t.line, ok, error, output });
    }
    TestReport { setup_error, setup_output, results }
}

/// The two engines, as far as `potato test` cares.
trait Engine {
    fn run(&mut self, prog: &Program) -> Result<i32, PotatoError>;
    fn run_test(&mut self, t: &TestDef) -> Result<Option<i32>, PotatoError>;
}

impl Engine for Interp<'_> {
    fn run(&mut self, prog: &Program) -> Result<i32, PotatoError> {
        Interp::run(self, prog)
    }
    fn run_test(&mut self, t: &TestDef) -> Result<Option<i32>, PotatoError> {
        Interp::run_test(self, t)
    }
}

impl Engine for Vm<'_> {
    fn run(&mut self, prog: &Program) -> Result<i32, PotatoError> {
        Vm::run(self, prog)
    }
    fn run_test(&mut self, t: &TestDef) -> Result<Option<i32>, PotatoError> {
        Vm::run_test(self, t)
    }
}

// R4's Yukon APIs are independent of the phase-1 test runner above.
pub mod assertions;
pub mod cli;
pub mod run;
pub mod yukon;
pub mod warnings;
