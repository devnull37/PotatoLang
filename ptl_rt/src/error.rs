//! Runtime faults raised by the containers and values of `ptl_rt`.
//!
//! A `Fault` carries the stable diagnostic code (`R2xx`, see DESIGN-YUKON §3.4) and a message.
//! The tiers turn it into a `ptl.diag/2` diagnostic with a span; `ptl_rt` never knows spans.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: &'static str,
    pub msg: String,
    pub hint: Option<String>,
    /// Tensor operand shapes; tiers retain these in `ptl.diag/2.shapes`.
    pub shapes: Option<(Vec<usize>, Vec<usize>)>,
}

pub type RtResult<T> = Result<T, Fault>;

impl Fault {
    pub fn new(code: &'static str, msg: impl Into<String>) -> Self {
        Fault { code, msg: msg.into(), hint: None, shapes: None }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// R202: a number or a size is out of range.
    pub fn out_of_range(msg: impl Into<String>) -> Self {
        Fault::new("R202", msg)
    }

    /// R205: index `index` is outside a sequence of length `len`.
    pub fn index(what: &str, index: i64, len: usize) -> Self {
        Fault::new("R205", format!("{what} index {index} is out of range (length {len})"))
            .with_hint(format!("valid indices are 0 to {} or -{} to -1", len as i64 - 1, len))
    }

    /// R205: a bad slice (step 0, or an extended slice assignment of the wrong size).
    pub fn slice(msg: impl Into<String>) -> Self {
        Fault::new("R205", msg)
    }

    /// R206: an operation got a value of the wrong type.
    pub fn wrong_type(msg: impl Into<String>) -> Self {
        Fault::new("R206", msg)
    }

    /// R206: the value cannot be a dict key or a set item.
    pub fn unhashable(type_name: &str) -> Self {
        Fault::new("R206", format!("unhashable type: '{type_name}'"))
            .with_hint("dict keys and set items must be int, float, str, bool, None, or tuples/records of those")
    }

    /// R211: the value is not in the list.
    pub fn not_in_list(what: &str) -> Self {
        Fault::new("R211", format!("value is not in the {what}"))
    }

    /// R212: the container is empty.
    pub fn empty(msg: impl Into<String>) -> Self {
        Fault::new("R212", msg)
    }

    /// R214: the key is not in the dict (or the item is not in the set).
    pub fn missing_key(msg: impl Into<String>) -> Self {
        Fault::new("R214", msg).with_hint("use `k in d` or `d.get(k)` to check first")
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.code, self.msg)?;
        if let Some(h) = &self.hint {
            write!(f, " (hint: {h})")?;
        }
        Ok(())
    }
}

impl std::error::Error for Fault {}

impl From<ptl_tensor::TensorError> for Fault {
    fn from(e: ptl_tensor::TensorError) -> Self {
        let hint = match e.diag_code() {
            "X402" => Some("give operands the same rank with x[:, None], x[:, 0], or x[None, :]".into()),
            "X406" => Some("check the operation domain and scale; --allow-nonfinite permits non-finite tensor results".into()),
            "X403" => Some("cast explicitly with .astype(f32) (or the required dtype)".into()),
            _ => None,
        };
        Self { code: e.diag_code(), msg: e.message, hint, shapes: e.shapes }
    }
}
