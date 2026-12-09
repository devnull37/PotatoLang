//! Runtime values.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Value {
    Int(i64),
    Float(f64),
    /// A thin pointer (`Rc<String>`, not `Rc<str>`) keeps a Value at 16 bytes, and lets the VM
    /// append to text in place when nobody else holds it.
    Text(Rc<String>),
    Bool(bool),
    List(Rc<RefCell<Vec<Value>>>),
    Nothing,
    /// Internal to the bytecode VM: a variable slot that has no value yet. Programs never see
    /// it (the VM checks before every read that could find it); it prints like `nothing`.
    Unset,
}

impl Value {
    pub fn text(s: impl Into<String>) -> Value {
        Value::Text(Rc::new(s.into()))
    }

    pub fn list(items: Vec<Value>) -> Value {
        Value::List(Rc::new(RefCell::new(items)))
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Text(_) => "text",
            Value::Bool(_) => "truth",
            Value::List(_) => "list",
            Value::Nothing | Value::Unset => "nothing",
        }
    }

    /// A short description for error messages, like "the number 5" or "the text \"hi\"".
    pub fn describe(&self) -> String {
        match self {
            Value::Int(_) | Value::Float(_) => format!("the number {}", self),
            Value::Text(s) => {
                let s: String = s.chars().take(30).collect();
                format!("the text \"{}\"", s)
            }
            Value::Bool(b) => format!("{}", b),
            Value::List(l) => format!("a list of {} item{}", l.borrow().len(), if l.borrow().len() == 1 { "" } else { "s" }),
            Value::Nothing | Value::Unset => "nothing".into(),
        }
    }

    /// How a value looks inside a list: text gets quotes.
    pub fn repr(&self) -> String {
        match self {
            Value::Text(s) => format!("\"{}\"", s),
            other => other.to_string(),
        }
    }

    pub fn is_number(&self) -> bool {
        matches!(self, Value::Int(_) | Value::Float(_))
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(n) => Some(*n as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }
}

pub fn format_float(f: f64) -> String {
    let a = f.abs();
    if a >= 1e16 || (a < 1e-4 && a != 0.0) {
        // Exponent form, the same in every backend: 1e+16, 1.5e-7
        let s = format!("{:e}", f);
        return match s.find('e') {
            Some(i) if !s[i + 1..].starts_with('-') => format!("{}e+{}", &s[..i], &s[i + 1..]),
            _ => s,
        };
    }
    if f.fract() == 0.0 {
        format!("{:.1}", f)
    } else {
        format!("{}", f)
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{}", n),
            Value::Float(x) => write!(f, "{}", format_float(*x)),
            Value::Text(s) => write!(f, "{}", s),
            Value::Bool(b) => write!(f, "{}", b),
            Value::Nothing | Value::Unset => write!(f, "nothing"),
            Value::List(l) => {
                write!(f, "[")?;
                for (i, v) in l.borrow().iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", v.repr())?;
                }
                write!(f, "]")
            }
        }
    }
}

/// Equality: different types are never equal, except that 2 == 2.0.
pub fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Int(_), Value::Float(_)) | (Value::Float(_), Value::Int(_)) | (Value::Float(_), Value::Float(_)) => a.as_f64() == b.as_f64(),
        (Value::Text(x), Value::Text(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Nothing, Value::Nothing) => true,
        (Value::List(x), Value::List(y)) => {
            if Rc::ptr_eq(x, y) {
                return true;
            }
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| values_equal(a, b))
        }
        _ => false,
    }
}

/// xorshift32. Small, fast, and identical in every backend, so a seed gives the same
/// random numbers in the interpreter, Rust, JavaScript and Python.
#[derive(Clone, Debug)]
pub struct Rng {
    pub state: u32,
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut s = (seed as u32) ^ ((seed >> 32) as u32);
        if s == 0 {
            s = 0x9E37_79B9;
        }
        Rng { state: s }
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        x
    }

    /// A whole number from a to b, both included. Caller makes sure a <= b.
    pub fn range(&mut self, a: i64, b: i64) -> i64 {
        let span = (b as i128 - a as i128 + 1) as u128;
        let r = self.next_u32() as u128 % span;
        (a as i128 + r as i128) as i64
    }

    pub fn float(&mut self) -> f64 {
        self.next_u32() as f64 / 4294967296.0
    }
}
