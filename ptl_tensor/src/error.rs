//! Error type shared by every tensor operation.

use std::fmt;

/// Broad error category. Each kind maps to one Yukon diagnostic code
/// ([`ErrorKind::diag_code`]); the interpreter and JIT report that code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Shapes do not match (X400).
    Shape,
    /// Matmul inner dimensions differ (X401).
    Matmul,
    /// Elementwise operands refused by the Yukon broadcast rule (X402).
    Broadcast,
    /// Wrong or mismatched dtype (X403).
    DType,
    /// Axis out of range (X404).
    Axis,
    /// Reshape to a different number of elements (X408).
    Reshape,
    /// Bad `rearrange` pattern (X409).
    Pattern,
    /// Index out of range (R205).
    Index,
    /// Integer division or modulo by zero (R201).
    ZeroDivision,
    /// Reduction that needs at least one element got none (R212).
    Empty,
    /// Bad argument value (R206).
    Value,
    /// File system error (R218).
    Io,
    /// Malformed file contents, npy or csv (R218).
    Parse,
    /// Misuse of the autodiff tape, or an op without a gradient (X405).
    Autograd,
    /// An operation created NaN/Inf from finite operands (X406).
    Nonfinite,
}

impl ErrorKind {
    /// Stable machine-readable code, e.g. `tensor.shape`.
    pub fn code(self) -> &'static str {
        match self {
            ErrorKind::Shape => "tensor.shape",
            ErrorKind::Matmul => "tensor.matmul",
            ErrorKind::Broadcast => "tensor.broadcast",
            ErrorKind::DType => "tensor.dtype",
            ErrorKind::Axis => "tensor.axis",
            ErrorKind::Reshape => "tensor.reshape",
            ErrorKind::Pattern => "tensor.pattern",
            ErrorKind::Index => "tensor.index",
            ErrorKind::ZeroDivision => "tensor.zero_division",
            ErrorKind::Empty => "tensor.empty",
            ErrorKind::Value => "tensor.value",
            ErrorKind::Io => "tensor.io",
            ErrorKind::Parse => "tensor.parse",
            ErrorKind::Autograd => "tensor.autograd",
            ErrorKind::Nonfinite => "tensor.nonfinite",
        }
    }

    /// The Yukon diagnostic code (`docs/DESIGN-YUKON.md` §3.4).
    pub fn diag_code(self) -> &'static str {
        match self {
            ErrorKind::Shape => "X400",
            ErrorKind::Matmul => "X401",
            ErrorKind::Broadcast => "X402",
            ErrorKind::DType => "X403",
            ErrorKind::Axis => "X404",
            ErrorKind::Reshape => "X408",
            ErrorKind::Pattern => "X409",
            ErrorKind::Index => "R205",
            ErrorKind::ZeroDivision => "R201",
            ErrorKind::Empty => "R212",
            ErrorKind::Value => "R206",
            ErrorKind::Io | ErrorKind::Parse => "R218",
            ErrorKind::Autograd => "X405",
            ErrorKind::Nonfinite => "X406",
        }
    }
}

/// Error returned by fallible tensor operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorError {
    pub kind: ErrorKind,
    pub message: String,
    /// The two operand shapes, for shape/broadcast/matmul errors (diagnostics
    /// print them as `shapes: {left, right}`).
    pub shapes: Option<(Vec<usize>, Vec<usize>)>,
}

impl TensorError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        TensorError {
            kind,
            message: message.into(),
            shapes: None,
        }
    }
    /// Attach the two operand shapes.
    pub fn with_shapes(mut self, left: &[usize], right: &[usize]) -> Self {
        self.shapes = Some((left.to_vec(), right.to_vec()));
        self
    }
    /// Stable code (`tensor.shape`, ...).
    pub fn code(&self) -> &'static str {
        self.kind.code()
    }
    /// Yukon diagnostic code (`X400`, ...).
    pub fn diag_code(&self) -> &'static str {
        self.kind.diag_code()
    }
}

impl fmt::Display for TensorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.code(), self.message)
    }
}

impl std::error::Error for TensorError {}

impl From<std::io::Error> for TensorError {
    fn from(e: std::io::Error) -> Self {
        TensorError::new(ErrorKind::Io, e.to_string())
    }
}

/// Result alias used across the crate.
pub type Result<T> = std::result::Result<T, TensorError>;

macro_rules! bail {
    ($kind:ident, $($arg:tt)*) => {
        return Err($crate::error::TensorError::new($crate::error::ErrorKind::$kind, format!($($arg)*)))
    };
}
pub(crate) use bail;

/// Like `bail!`, with the two operand shapes attached.
macro_rules! bail_shapes {
    ($kind:ident, $l:expr, $r:expr, $($arg:tt)*) => {
        return Err($crate::error::TensorError::new($crate::error::ErrorKind::$kind, format!($($arg)*)).with_shapes($l, $r))
    };
}
pub(crate) use bail_shapes;
