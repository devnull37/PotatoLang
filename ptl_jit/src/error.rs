use std::fmt;

use crate::ir::Line;

/// A compile-time error (bad IR, unknown host function, Cranelift failure).
#[derive(Clone, Debug, PartialEq)]
pub enum JitError {
    /// The IR failed verification (type error, bad id, missing return, ...).
    Verify { func: String, line: Line, msg: String },
    /// The module imports a host function that was not registered on the `Jit`.
    UnknownHost(String),
    /// The module declares a handle type that was not registered on the `Jit`.
    UnknownHandle(String),
    /// The module imports a host function with a type different from its registration.
    HostSignature { name: String, msg: String },
    /// Cranelift (codegen / module) failed. This is a bug in the lowering.
    Codegen(String),
}

impl fmt::Display for JitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JitError::Verify { func, line, msg } => write!(f, "IR error in '{func}' at line {line}: {msg}"),
            JitError::UnknownHost(n) => write!(f, "unknown host function '{n}'"),
            JitError::UnknownHandle(n) => write!(f, "unknown handle type '{n}'"),
            JitError::HostSignature { name, msg } => write!(f, "host function '{name}': {msg}"),
            JitError::Codegen(m) => write!(f, "codegen error: {m}"),
        }
    }
}

impl std::error::Error for JitError {}

/// What went wrong at run time. The numeric values are the codes passed to the runtime error
/// callback by generated code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ErrorKind {
    /// i64 overflow, or a float -> int conversion out of range.
    IntOverflow = 1,
    /// `/` or `//` by zero (int or float), or `0 ** negative`.
    DivByZero = 2,
    /// `%` by zero (int or float).
    ModByZero = 3,
    /// A float result that is NaN, or infinite from finite operands.
    FloatRange = 4,
    /// A for-range step of zero.
    StepZero = 5,
    /// Recursion went past the stack budget.
    StackOverflow = 6,
    /// A host function raised an error (see `RuntimeError::message`).
    Host = 7,
    /// A list/tensor index (or tensor axis) out of range.
    IndexOutOfRange = 8,
    /// `None` used where the checker expected a value (`Unwrap` of `None`).
    NoneValue = 9,
    /// `int ** negative int` where the IR expects an int (Python gives a float).
    IntPowNegative = 10,
    /// `x << n` or `x >> n` with `n < 0`.
    NegativeShift = 11,
    /// `pop()` from an empty list.
    EmptyPop = 12,
    /// An allocation was too big.
    Memory = 13,
}

impl ErrorKind {
    pub fn from_code(c: u32) -> ErrorKind {
        match c {
            1 => ErrorKind::IntOverflow,
            2 => ErrorKind::DivByZero,
            3 => ErrorKind::ModByZero,
            4 => ErrorKind::FloatRange,
            5 => ErrorKind::StepZero,
            6 => ErrorKind::StackOverflow,
            8 => ErrorKind::IndexOutOfRange,
            9 => ErrorKind::NoneValue,
            10 => ErrorKind::IntPowNegative,
            11 => ErrorKind::NegativeShift,
            12 => ErrorKind::EmptyPop,
            13 => ErrorKind::Memory,
            _ => ErrorKind::Host,
        }
    }

    /// The Yukon diagnostic code (`ptl.diag/2` `code`) for this error. `Host` errors carry
    /// their own code in the message when the host provides one; `R200` is the generic fault.
    pub fn code(&self) -> &'static str {
        match self {
            ErrorKind::IntOverflow | ErrorKind::FloatRange | ErrorKind::NegativeShift => "R202",
            ErrorKind::DivByZero | ErrorKind::ModByZero => "R201",
            ErrorKind::IndexOutOfRange => "R205",
            ErrorKind::IntPowNegative => "R206",
            ErrorKind::StackOverflow => "R208",
            ErrorKind::EmptyPop => "R212",
            ErrorKind::NoneValue => "R215",
            ErrorKind::Memory => "I702",
            ErrorKind::StepZero | ErrorKind::Host => "R200",
        }
    }

    /// The default message for this error (a front end may replace it).
    pub fn message(&self) -> &'static str {
        match self {
            ErrorKind::IntOverflow => "number out of range: the result does not fit in an int (64 bits)",
            ErrorKind::FloatRange => "number out of range: the float result is not finite",
            ErrorKind::DivByZero => "division by zero",
            ErrorKind::ModByZero => "modulo by zero",
            ErrorKind::StepZero => "range() step must not be zero",
            ErrorKind::StackOverflow => "too much recursion",
            ErrorKind::Host => "a built-in failed",
            ErrorKind::IndexOutOfRange => "index out of range",
            ErrorKind::NoneValue => "None used as a value",
            ErrorKind::IntPowNegative => "int ** negative int gives a float here; write float(x) ** y",
            ErrorKind::NegativeShift => "negative shift count",
            ErrorKind::EmptyPop => "pop from an empty list",
            ErrorKind::Memory => "out of memory",
        }
    }
}

/// An error raised while running compiled (or reference-interpreted) code.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeError {
    pub kind: ErrorKind,
    /// Source line of the failing operation (for `StackOverflow`: the callee's definition line).
    pub line: Line,
    /// Name of the IR function that failed.
    pub func: String,
    /// The message: a host's message, a detailed message (e.g. index and length for
    /// `IndexOutOfRange`), or `kind.message()`.
    pub message: String,
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {} in {}: {}", self.line, self.func, self.message)
    }
}

impl std::error::Error for RuntimeError {}

impl RuntimeError {
    /// The Yukon diagnostic code (see [`ErrorKind::code`]).
    pub fn code(&self) -> &'static str {
        self.kind.code()
    }
}

/// An error from `CompiledModule::call*`.
#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    NoSuchFunction(String),
    BadArguments(String),
    Runtime(RuntimeError),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::NoSuchFunction(n) => write!(f, "no function '{n}'"),
            CallError::BadArguments(m) => write!(f, "bad arguments: {m}"),
            CallError::Runtime(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CallError {}

impl CallError {
    pub fn runtime(&self) -> Option<&RuntimeError> {
        match self {
            CallError::Runtime(e) => Some(e),
            _ => None,
        }
    }
}
