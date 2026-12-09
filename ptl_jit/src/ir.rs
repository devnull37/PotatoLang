//! The typed IR for the ptl2 Yukon native path (IR v2).
//!
//! The IR is a typed tree (structured control flow, no gotos). It is independent of the ptl
//! parser: a front end lowers fully typed Yukon functions into it, the [`verify`](crate::verify)
//! pass checks it, and the JIT ([`crate::Jit`]) or the reference interpreter
//! ([`crate::refinterp`]) runs it. Every expression and statement carries a source line, which
//! runtime errors report.
//!
//! # Types
//!
//! Scalars `i64`, `f64`, `bool`; records ([`Ty::Rec`], inline values: no heap, no tag); unboxed
//! lists ([`Ty::List`], one contiguous array of inline elements, reference counted with
//! copy-on-write); `T | None` ([`Ty::Opt`], a tag plus the inline `T`); opaque `ptl_rt` handles
//! ([`Ty::Handle`], e.g. `str`, `dict`, reference counted by the runtime); tensors
//! ([`Ty::Tensor`], a pointer to a [`crate::abi::TensorDesc`]). All values have **value
//! semantics**: assignment, argument passing and returning copy the value (big values share
//! storage until a write).
//!
//! # Numeric semantics (Yukon §2.4, Python 3 where Python and Yukon agree)
//!
//! - `i64` `+ - *`, unary `-`, `abs` are checked: overflow is `IntOverflow` (R202).
//! - `i64 / i64` is **true division** and gives `f64`, correctly rounded (like Python).
//!   `x / 0` is `DivByZero` (R201).
//! - `//` is floor division and `%` is floor modulo (sign of the right side), for `i64` and
//!   `f64`. `x // 0`, `x % 0` are `DivByZero` / `ModByZero` (both R201). `MIN // -1` overflows.
//!   Float `//` and `%` follow CPython's `float_floor_div` / `float_rem` exactly.
//! - `i64 ** i64` gives `i64` (exponent must be `>= 0`, else `IntPowNegative` (R206) because
//!   Python would give a float; `0 ** -1` is `DivByZero`); overflow is `IntOverflow`.
//!   `f64 ** f64` follows CPython's `float_pow` (`0.0 ** -1.0` is `DivByZero`; a negative base
//!   with a non-integer exponent would be complex: `FloatRange`).
//! - Bitwise `& | ^ ~` on `i64` (two's complement, as Python). `x << n` overflow is
//!   `IntOverflow`; a negative shift count is `NegativeShift` (R202); `x >> n` with `n >= 64` is
//!   `0` or `-1`.
//! - **Finite rule**: `inf` (either sign) is a legal value and constant; NaN never is.
//!   An `f64` op whose result is NaN, or whose result is infinite while all its operands are
//!   finite, is `FloatRange` (R202). So `inf + 1.0 == inf`, but `1e308 * 10.0` and
//!   `inf - inf` are errors.
//! - `f64` comparisons are IEEE. Comparisons between `i64` and `f64` are **exact** (Python), not
//!   done by converting the integer.
//! - `FloatToInt` truncates toward zero (`int(x)`), `Round` is half-to-even (`round(x)`); a
//!   result outside `i64` (or an infinite input) is `IntOverflow`.
//! - `Min`/`Max` are `if b < a { b } else { a }` / `if b > a { b } else { a }`.
//! - Operands are evaluated left to right; `And`/`Or` and `Cond` short-circuit.
//! - Locals start as zero (`0`, `0.0`, `False`, `None`, empty fields). Locals whose type holds
//!   a handle or a tensor must be assigned before they are read (the verifier checks this).
//! - `for v in start..end step s`: `start`, `end`, `s` are evaluated once, in that order;
//!   `s == 0` is `StepZero`. A hidden counter drives the loop, so assigning `v` in the body
//!   does not change the iteration. After the loop `v` keeps its last value.
//! - `a[i] = v` evaluates `v` first, then the indexes from left to right (Python order).
//!   Indexes may be negative (count from the end); out of range is `IndexOutOfRange` (R205).

use std::fmt;

/// Tensor element type. The numeric codes are the `dtype` field of
/// [`crate::abi::TensorDesc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum DType {
    F32 = 0,
    F64 = 1,
    I32 = 2,
    I64 = 3,
    Bool = 4,
}

impl DType {
    pub fn from_code(c: u32) -> Option<DType> {
        Some(match c {
            0 => DType::F32,
            1 => DType::F64,
            2 => DType::I32,
            3 => DType::I64,
            4 => DType::Bool,
            _ => return None,
        })
    }
    /// Bytes per element.
    pub fn size(self) -> usize {
        match self {
            DType::F32 | DType::I32 => 4,
            DType::F64 | DType::I64 => 8,
            DType::Bool => 1,
        }
    }
    /// The scalar type an element reads as (`f32` widens to `f64`, `i32` to `i64`).
    pub fn scalar(self) -> Ty {
        match self {
            DType::F32 | DType::F64 => Ty::F64,
            DType::I32 | DType::I64 => Ty::I64,
            DType::Bool => Ty::Bool,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            DType::F32 => "f32",
            DType::F64 => "f64",
            DType::I32 => "i32",
            DType::I64 => "i64",
            DType::Bool => "bool",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecId(pub u32);
/// An interned type of a module (see [`Module::intern`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TyRef(pub u32);
/// A handle type declared by the module (see [`Module::handle_type`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HandleTy(pub u32);

/// A type. Compound types refer to module tables, so `Ty` is `Copy` and two equal types
/// compare equal (types are interned).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    I64,
    F64,
    Bool,
    /// A record (`type Point(x: float, y: float)`), stored inline.
    Rec(RecId),
    /// `list[T]` (the element type is `module.ty(r)`), an unboxed contiguous array.
    List(TyRef),
    /// `T | None` (the inner type is `module.ty(r)`).
    Opt(TyRef),
    /// An opaque reference-counted runtime value (`str`, `dict`, ...).
    Handle(HandleTy),
    /// A tensor of this dtype and rank (`tensor[f32, (B, N)]` is `Tensor(F32, 2)`).
    Tensor(DType, u8),
}

impl Ty {
    pub fn is_scalar(self) -> bool {
        matches!(self, Ty::I64 | Ty::F64 | Ty::Bool)
    }
}

impl fmt::Display for Ty {
    /// Module-free display (compound types show their table index). Use [`Module::ty_name`]
    /// for the full name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::I64 => f.write_str("i64"),
            Ty::F64 => f.write_str("f64"),
            Ty::Bool => f.write_str("bool"),
            Ty::Rec(r) => write!(f, "record#{}", r.0),
            Ty::List(t) => write!(f, "list[#{}]", t.0),
            Ty::Opt(t) => write!(f, "#{} | None", t.0),
            Ty::Handle(h) => write!(f, "handle#{}", h.0),
            Ty::Tensor(d, r) => write!(f, "tensor[{}, rank {r}]", d.name()),
        }
    }
}

/// A runtime value (used at the call boundary and by the reference interpreter).
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    I64(i64),
    F64(f64),
    Bool(bool),
    /// The result of a function that returns nothing.
    Unit,
    /// Record fields in declaration order.
    Rec(Vec<Value>),
    List(Vec<Value>),
    /// A `T | None` value.
    Opt(Option<Box<Value>>),
    /// A raw handle pointer. At the call boundary the caller keeps its reference to argument
    /// handles; a returned handle carries one reference that the caller owns.
    Handle(usize),
    /// A raw `*mut TensorDesc` (same ownership rule as handles).
    Tensor(usize),
}

impl Value {
    /// The zero value of a type (see the module docs: handles and tensors are null).
    pub fn zero(m: &Module, ty: Ty) -> Value {
        match ty {
            Ty::I64 => Value::I64(0),
            Ty::F64 => Value::F64(0.0),
            Ty::Bool => Value::Bool(false),
            Ty::Rec(r) => Value::Rec(m.record(r).fields.iter().map(|(_, t)| Value::zero(m, *t)).collect()),
            Ty::List(_) => Value::List(Vec::new()),
            Ty::Opt(_) => Value::Opt(None),
            Ty::Handle(_) => Value::Handle(0),
            Ty::Tensor(..) => Value::Tensor(0),
        }
    }

    /// Bit-exact equality (so `-0.0` differs from `0.0`), used by differential tests.
    pub fn same(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::F64(a), Value::F64(b)) => a.to_bits() == b.to_bits(),
            (Value::Rec(a), Value::Rec(b)) | (Value::List(a), Value::List(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same(y))
            }
            (Value::Opt(a), Value::Opt(b)) => match (a, b) {
                (None, None) => true,
                (Some(x), Some(y)) => x.same(y),
                _ => false,
            },
            _ => self == other,
        }
    }

    /// Does this value have type `ty`? (Handles and tensors are checked only by kind.)
    pub fn has_type(&self, m: &Module, ty: Ty) -> bool {
        match (self, ty) {
            (Value::I64(_), Ty::I64) | (Value::Bool(_), Ty::Bool) => true,
            (Value::F64(v), Ty::F64) => !v.is_nan(),
            (Value::Rec(vs), Ty::Rec(r)) => {
                let fs = &m.record(r).fields;
                fs.len() == vs.len() && vs.iter().zip(fs).all(|(v, (_, t))| v.has_type(m, *t))
            }
            (Value::List(vs), Ty::List(e)) => vs.iter().all(|v| v.has_type(m, m.ty(e))),
            (Value::Opt(None), Ty::Opt(_)) => true,
            (Value::Opt(Some(v)), Ty::Opt(e)) => v.has_type(m, m.ty(e)),
            (Value::Handle(_), Ty::Handle(_)) | (Value::Tensor(_), Ty::Tensor(..)) => true,
            _ => false,
        }
    }
}

pub type Line = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FuncId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);

/// A host (runtime) function the module calls. Arguments are passed **borrowed** (the host
/// must retain a handle/list/tensor it keeps); a returned handle/list/tensor is **owned** by
/// the caller. Only single-slot types (scalars, lists, handles, tensors) may cross the host ABI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostImport {
    pub name: String,
    pub params: Vec<Ty>,
    pub ret: Option<Ty>,
}

#[derive(Clone, Debug)]
pub struct Local {
    pub name: String,
    pub ty: Ty,
}

/// A record type: named fields in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordDef {
    pub name: String,
    pub fields: Vec<(String, Ty)>,
}

/// A function. Parameters are `locals[0..n_params]` and are mutable like other locals (the
/// front end enforces Yukon's immutable parameters; a parameter is a private copy anyway).
#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub n_params: usize,
    pub ret: Option<Ty>,
    pub locals: Vec<Local>,
    pub body: Vec<Stmt>,
    /// Line of the definition (stack overflow errors point here).
    pub line: Line,
}

impl Function {
    pub fn new(name: impl Into<String>, params: &[(&str, Ty)], ret: Option<Ty>) -> Function {
        Function {
            name: name.into(),
            n_params: params.len(),
            ret,
            locals: params.iter().map(|(n, t)| Local { name: n.to_string(), ty: *t }).collect(),
            body: Vec::new(),
            line: 0,
        }
    }
    pub fn param(&self, i: usize) -> LocalId {
        assert!(i < self.n_params);
        LocalId(i as u32)
    }
    pub fn local(&mut self, name: impl Into<String>, ty: Ty) -> LocalId {
        self.locals.push(Local { name: name.into(), ty });
        LocalId(self.locals.len() as u32 - 1)
    }
    pub fn param_types(&self) -> Vec<Ty> {
        self.locals[..self.n_params].iter().map(|l| l.ty).collect()
    }
    pub fn local_ty(&self, l: LocalId) -> Ty {
        self.locals[l.0 as usize].ty
    }
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub funcs: Vec<Function>,
    pub hosts: Vec<HostImport>,
    pub records: Vec<RecordDef>,
    /// Interned types (`TyRef` indexes this table; each type appears once).
    pub types: Vec<Ty>,
    /// Handle type names (`HandleTy` indexes this table). A `Jit` must register each of them.
    pub handles: Vec<String>,
}

impl Module {
    pub fn new() -> Module {
        Module::default()
    }
    /// Add a function; its body may be filled in later through `func_mut` (for recursion).
    pub fn add(&mut self, f: Function) -> FuncId {
        self.funcs.push(f);
        FuncId(self.funcs.len() as u32 - 1)
    }
    pub fn func_mut(&mut self, id: FuncId) -> &mut Function {
        &mut self.funcs[id.0 as usize]
    }
    pub fn func(&self, id: FuncId) -> &Function {
        &self.funcs[id.0 as usize]
    }
    pub fn find(&self, name: &str) -> Option<FuncId> {
        self.funcs.iter().position(|f| f.name == name).map(|i| FuncId(i as u32))
    }
    /// Import a host function (it must be registered on the `Jit` under the same name and type).
    pub fn import_host(&mut self, name: &str, params: &[Ty], ret: Option<Ty>) -> HostId {
        if let Some(i) = self.hosts.iter().position(|h| h.name == name) {
            return HostId(i as u32);
        }
        self.hosts.push(HostImport { name: name.to_string(), params: params.to_vec(), ret });
        HostId(self.hosts.len() as u32 - 1)
    }

    /// Declare a record type and return it.
    pub fn record_type(&mut self, name: &str, fields: &[(&str, Ty)]) -> Ty {
        self.records.push(RecordDef { name: name.to_string(), fields: fields.iter().map(|(n, t)| (n.to_string(), *t)).collect() });
        Ty::Rec(RecId(self.records.len() as u32 - 1))
    }
    pub fn record(&self, r: RecId) -> &RecordDef {
        &self.records[r.0 as usize]
    }
    /// Field types of a record type (panics if `ty` is not a record).
    pub fn fields(&self, ty: Ty) -> Vec<Ty> {
        match ty {
            Ty::Rec(r) => self.record(r).fields.iter().map(|f| f.1).collect(),
            _ => panic!("not a record type: {ty}"),
        }
    }

    /// Intern a type and return its reference.
    pub fn intern(&mut self, t: Ty) -> TyRef {
        if let Some(i) = self.types.iter().position(|x| *x == t) {
            return TyRef(i as u32);
        }
        self.types.push(t);
        TyRef(self.types.len() as u32 - 1)
    }
    pub fn ty(&self, r: TyRef) -> Ty {
        self.types[r.0 as usize]
    }
    /// `list[t]`
    pub fn list_of(&mut self, t: Ty) -> Ty {
        Ty::List(self.intern(t))
    }
    /// `t | None`
    pub fn opt_of(&mut self, t: Ty) -> Ty {
        Ty::Opt(self.intern(t))
    }
    /// Declare (or find) a handle type by name.
    pub fn handle_type(&mut self, name: &str) -> Ty {
        if let Some(i) = self.handles.iter().position(|h| h == name) {
            return Ty::Handle(HandleTy(i as u32));
        }
        self.handles.push(name.to_string());
        Ty::Handle(HandleTy(self.handles.len() as u32 - 1))
    }
    /// Element type of a list type, if `t` is one.
    pub fn elem_of(&self, t: Ty) -> Option<Ty> {
        match t {
            Ty::List(e) => Some(self.ty(e)),
            _ => None,
        }
    }
    /// Inner type of an optional type, if `t` is one.
    pub fn inner_of(&self, t: Ty) -> Option<Ty> {
        match t {
            Ty::Opt(e) => Some(self.ty(e)),
            _ => None,
        }
    }

    /// The Yukon spelling of a type.
    pub fn ty_name(&self, t: Ty) -> String {
        match t {
            Ty::I64 => "int".into(),
            Ty::F64 => "float".into(),
            Ty::Bool => "bool".into(),
            Ty::Rec(r) => self.records.get(r.0 as usize).map(|d| d.name.clone()).unwrap_or_else(|| format!("record#{}", r.0)),
            Ty::List(e) => match self.types.get(e.0 as usize) {
                Some(t) => format!("list[{}]", self.ty_name(*t)),
                None => format!("list[#{}]", e.0),
            },
            Ty::Opt(e) => match self.types.get(e.0 as usize) {
                Some(t) => format!("{} | None", self.ty_name(*t)),
                None => format!("#{} | None", e.0),
            },
            Ty::Handle(h) => self.handles.get(h.0 as usize).cloned().unwrap_or_else(|| format!("handle#{}", h.0)),
            Ty::Tensor(d, r) => format!("tensor[{}, rank {r}]", d.name()),
        }
    }

    /// Does `t` (transitively) contain a handle or a tensor? Such locals must be assigned
    /// before they are read, and such values cannot be compared with `==`.
    pub fn has_opaque(&self, t: Ty) -> bool {
        self.has_opaque_in(t, &mut Vec::new())
    }

    fn has_opaque_in(&self, t: Ty, seen: &mut Vec<RecId>) -> bool {
        match t {
            Ty::I64 | Ty::F64 | Ty::Bool => false,
            Ty::Rec(r) => {
                // A record can reach itself through a list (`type Node(kids: list[Node])`).
                if seen.contains(&r) {
                    return false;
                }
                seen.push(r);
                self.record(r).fields.iter().any(|(_, t)| self.has_opaque_in(*t, seen))
            }
            Ty::List(e) | Ty::Opt(e) => self.has_opaque_in(self.ty(e), seen),
            Ty::Handle(_) | Ty::Tensor(..) => true,
        }
    }

    /// Does `t` contain reference-counted storage (lists, handles, tensors)?
    pub fn has_rc(&self, t: Ty) -> bool {
        match t {
            Ty::I64 | Ty::F64 | Ty::Bool => false,
            Ty::Rec(r) => self.record(r).fields.iter().any(|(_, t)| self.has_rc(*t)),
            Ty::Opt(e) => self.has_rc(self.ty(e)),
            Ty::List(_) | Ty::Handle(_) | Ty::Tensor(..) => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnOp {
    /// i64 (checked) or f64.
    Neg,
    /// bool.
    Not,
    /// i64 (checked) or f64.
    Abs,
    /// i64 `~x`.
    BitNot,
    IntToFloat,
    /// `int(x)`: truncates; checked range.
    FloatToInt,
    /// `round(x)`: half to even, to i64; checked range.
    Round,
    // f64 -> f64
    Sqrt,
    Floor,
    Ceil,
    Sin,
    Cos,
    Tan,
    Exp,
    /// Natural log.
    Ln,
    Log2,
    Log10,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    /// True division: `i64 / i64 -> f64`, `f64 / f64 -> f64`.
    Div,
    /// Floor division `//`.
    FloorDiv,
    /// Floor modulo `%` (sign of the right side).
    Mod,
    /// `**`
    Pow,
    Min,
    Max,
    /// i64 `&`.
    BitAnd,
    /// i64 `|`.
    BitOr,
    /// i64 `^`.
    BitXor,
    /// i64 `<<` (checked).
    Shl,
    /// i64 `>>` (arithmetic).
    Shr,
    /// f64 `math.atan2(y, x)`.
    Atan2,
    /// f64 `math.hypot(x, y)`.
    Hypot,
    /// Structural equality (scalars, records, lists, optionals without handles/tensors). `i64`
    /// against `f64` compares exactly.
    Eq,
    Ne,
    /// Ordering: `i64`, `f64`, or one of each (exact).
    Lt,
    Le,
    Gt,
    Ge,
    /// bool, short-circuit.
    And,
    /// bool, short-circuit.
    Or,
}

impl BinOp {
    pub fn is_compare(self) -> bool {
        matches!(self, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
    }
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    I64(i64),
    /// Any non-NaN value (`inf` is allowed).
    F64(f64),
    Bool(bool),
    Local(LocalId),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `a if c else b` (only the chosen side is evaluated).
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    /// Call an IR function of the same module.
    Call(FuncId, Vec<Expr>),
    /// Call a host function. A unit host call may only be used as a statement.
    CallHost(HostId, Vec<Expr>),
    /// `None` of the given `Opt` type.
    NoneOf(Ty),
    /// Wrap a value of type `T` into the given `Opt` type `T | None`.
    Some(Ty, Box<Expr>),
    /// `x is None` for an optional `x`.
    IsNone(Box<Expr>),
    /// The `T` inside a `T | None` (`NoneValue` (R215) if it is `None`). A front end emits it
    /// where the checker narrowed the type.
    Unwrap(Box<Expr>),
    /// Construct a record from all its fields in order.
    Record(RecId, Vec<Expr>),
    /// Read field `i` of a record.
    Field(Box<Expr>, u32),
    /// A list literal of the given list type.
    List(Ty, Vec<Expr>),
    /// `[elem] * count` of the given list type (`count <= 0` gives an empty list).
    ListRepeat(Ty, Box<Expr>, Box<Expr>),
    /// `len(xs)` of a list.
    Len(Box<Expr>),
    /// `xs[i]` of a list (negative counts from the end).
    Index(Box<Expr>, Box<Expr>),
    /// `x.shape[axis]` of a tensor (negative counts from the end).
    TensorDim(Box<Expr>, Box<Expr>),
    /// `x[i, j, ...]` of a tensor with exactly `rank` indexes, as a scalar.
    TensorGet(Box<Expr>, Vec<Expr>),
    /// A handle or tensor that the embedder keeps alive for the life of the compiled code
    /// (e.g. an interned string literal), as a raw pointer of the given type.
    Static(Ty, u64),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub line: Line,
}

/// A step of an assignment target path.
#[derive(Clone, Debug)]
pub enum PlaceElem {
    /// A record field.
    Field(u32),
    /// A list element.
    Index(Expr),
}

/// An assignment target: a local and a path into it (`p.pos.x`, `xs[i]`, `grid[r][c]`).
#[derive(Clone, Debug)]
pub struct Place {
    pub local: LocalId,
    pub path: Vec<PlaceElem>,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    /// `let`/`var` and assignment of a whole local.
    Set(LocalId, Expr),
    /// Assignment into part of a local (`p.x = v`, `xs[i] = v`). The value is evaluated first.
    Assign(Place, Expr),
    /// `place.append(v)` on a list. The value is evaluated first.
    Push(Place, Expr),
    /// `[dest =] place.pop()` on a list (`EmptyPop` (R212) if empty).
    Pop(Place, Option<LocalId>),
    /// Evaluate for effects (calls).
    Expr(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    While(Expr, Vec<Stmt>),
    ForRange {
        var: LocalId,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        body: Vec<Stmt>,
    },
    Break,
    Continue,
    Return(Option<Expr>),
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: Line,
}

impl Expr {
    pub fn at(mut self, line: Line) -> Expr {
        self.line = line;
        self
    }
}

impl Stmt {
    pub fn at(mut self, line: Line) -> Stmt {
        self.line = line;
        self
    }
}

/// Short constructors for building IR by hand (tests, benchmarks, front ends).
pub mod build {
    use super::*;

    fn e(kind: ExprKind) -> Expr {
        Expr { kind, line: 0 }
    }
    fn s(kind: StmtKind) -> Stmt {
        Stmt { kind, line: 0 }
    }
    fn bx(x: Expr) -> Box<Expr> {
        Box::new(x)
    }

    pub fn int(v: i64) -> Expr {
        e(ExprKind::I64(v))
    }
    pub fn float(v: f64) -> Expr {
        e(ExprKind::F64(v))
    }
    pub fn boolean(v: bool) -> Expr {
        e(ExprKind::Bool(v))
    }
    pub fn var(l: LocalId) -> Expr {
        e(ExprKind::Local(l))
    }
    pub fn un(op: UnOp, a: Expr) -> Expr {
        e(ExprKind::Unary(op, bx(a)))
    }
    pub fn bin(op: BinOp, a: Expr, b: Expr) -> Expr {
        e(ExprKind::Binary(op, bx(a), bx(b)))
    }
    pub fn add(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Add, a, b)
    }
    pub fn sub(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Sub, a, b)
    }
    pub fn mul(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Mul, a, b)
    }
    /// True division `/`.
    pub fn div(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Div, a, b)
    }
    /// Floor division `//`.
    pub fn floordiv(a: Expr, b: Expr) -> Expr {
        bin(BinOp::FloorDiv, a, b)
    }
    /// Floor modulo `%`.
    pub fn rem(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Mod, a, b)
    }
    pub fn pow(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Pow, a, b)
    }
    pub fn lt(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Lt, a, b)
    }
    pub fn le(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Le, a, b)
    }
    pub fn gt(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Gt, a, b)
    }
    pub fn ge(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Ge, a, b)
    }
    pub fn eq(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Eq, a, b)
    }
    pub fn ne(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Ne, a, b)
    }
    pub fn and(a: Expr, b: Expr) -> Expr {
        bin(BinOp::And, a, b)
    }
    pub fn or(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Or, a, b)
    }
    pub fn not(a: Expr) -> Expr {
        un(UnOp::Not, a)
    }
    pub fn to_float(a: Expr) -> Expr {
        un(UnOp::IntToFloat, a)
    }
    pub fn cond(c: Expr, a: Expr, b: Expr) -> Expr {
        e(ExprKind::Cond(bx(c), bx(a), bx(b)))
    }
    pub fn call(f: FuncId, args: Vec<Expr>) -> Expr {
        e(ExprKind::Call(f, args))
    }
    pub fn host(h: HostId, args: Vec<Expr>) -> Expr {
        e(ExprKind::CallHost(h, args))
    }
    /// `None` of the optional type `opt_ty`.
    pub fn none(opt_ty: Ty) -> Expr {
        e(ExprKind::NoneOf(opt_ty))
    }
    /// Wrap `v` into the optional type `opt_ty`.
    pub fn some(opt_ty: Ty, v: Expr) -> Expr {
        e(ExprKind::Some(opt_ty, bx(v)))
    }
    pub fn is_none(v: Expr) -> Expr {
        e(ExprKind::IsNone(bx(v)))
    }
    pub fn unwrap(v: Expr) -> Expr {
        e(ExprKind::Unwrap(bx(v)))
    }
    /// Construct a record of type `rec_ty` (a `Ty::Rec`).
    pub fn record(rec_ty: Ty, fields: Vec<Expr>) -> Expr {
        match rec_ty {
            Ty::Rec(r) => e(ExprKind::Record(r, fields)),
            _ => panic!("record(): {rec_ty} is not a record type"),
        }
    }
    pub fn field(v: Expr, i: u32) -> Expr {
        e(ExprKind::Field(bx(v), i))
    }
    /// A list literal of the list type `list_ty`.
    pub fn list(list_ty: Ty, items: Vec<Expr>) -> Expr {
        e(ExprKind::List(list_ty, items))
    }
    pub fn list_repeat(list_ty: Ty, elem: Expr, count: Expr) -> Expr {
        e(ExprKind::ListRepeat(list_ty, bx(elem), bx(count)))
    }
    pub fn len(v: Expr) -> Expr {
        e(ExprKind::Len(bx(v)))
    }
    pub fn index(v: Expr, i: Expr) -> Expr {
        e(ExprKind::Index(bx(v), bx(i)))
    }
    pub fn tensor_dim(t: Expr, axis: Expr) -> Expr {
        e(ExprKind::TensorDim(bx(t), bx(axis)))
    }
    pub fn tensor_get(t: Expr, idx: Vec<Expr>) -> Expr {
        e(ExprKind::TensorGet(bx(t), idx))
    }
    pub fn static_ptr(ty: Ty, ptr: u64) -> Expr {
        e(ExprKind::Static(ty, ptr))
    }

    /// A place: `local` followed by a path.
    pub fn place(local: LocalId, path: Vec<PlaceElem>) -> Place {
        Place { local, path }
    }
    pub fn pf(i: u32) -> PlaceElem {
        PlaceElem::Field(i)
    }
    pub fn pi(i: Expr) -> PlaceElem {
        PlaceElem::Index(i)
    }

    pub fn set(l: LocalId, v: Expr) -> Stmt {
        s(StmtKind::Set(l, v))
    }
    pub fn assign(p: Place, v: Expr) -> Stmt {
        s(StmtKind::Assign(p, v))
    }
    pub fn push(p: Place, v: Expr) -> Stmt {
        s(StmtKind::Push(p, v))
    }
    pub fn pop(p: Place, dest: Option<LocalId>) -> Stmt {
        s(StmtKind::Pop(p, dest))
    }
    pub fn expr(v: Expr) -> Stmt {
        s(StmtKind::Expr(v))
    }
    pub fn if_(c: Expr, then: Vec<Stmt>, els: Vec<Stmt>) -> Stmt {
        s(StmtKind::If(c, then, els))
    }
    pub fn while_(c: Expr, body: Vec<Stmt>) -> Stmt {
        s(StmtKind::While(c, body))
    }
    pub fn for_range(var: LocalId, start: Expr, end: Expr, body: Vec<Stmt>) -> Stmt {
        s(StmtKind::ForRange { var, start, end, step: None, body })
    }
    pub fn for_range_step(var: LocalId, start: Expr, end: Expr, step: Expr, body: Vec<Stmt>) -> Stmt {
        s(StmtKind::ForRange { var, start, end, step: Some(step), body })
    }
    pub fn ret(v: Expr) -> Stmt {
        s(StmtKind::Return(Some(v)))
    }
    pub fn ret_unit() -> Stmt {
        s(StmtKind::Return(None))
    }
    pub fn brk() -> Stmt {
        s(StmtKind::Break)
    }
    pub fn cont() -> Stmt {
        s(StmtKind::Continue)
    }
}

// ---- pretty printer (debugging / fuzz reports) ----

impl fmt::Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for r in &self.records {
            let fs: Vec<String> = r.fields.iter().map(|(n, t)| format!("{n}: {}", self.ty_name(*t))).collect();
            writeln!(f, "type {}({})", r.name, fs.join(", "))?;
        }
        for func in &self.funcs {
            let params: Vec<String> =
                func.locals[..func.n_params].iter().map(|l| format!("{}: {}", l.name, self.ty_name(l.ty))).collect();
            let ret = func.ret.map(|t| format!(" -> {}", self.ty_name(t))).unwrap_or_default();
            writeln!(f, "fn {}({}){}    # line {}", func.name, params.join(", "), ret, func.line)?;
            for l in &func.locals[func.n_params..] {
                writeln!(f, "    var {}: {}", l.name, self.ty_name(l.ty))?;
            }
            fmt_block(self, func, &func.body, 1, f)?;
        }
        Ok(())
    }
}

fn place_str(m: &Module, func: &Function, p: &Place) -> String {
    let mut s = func.locals[p.local.0 as usize].name.clone();
    for el in &p.path {
        match el {
            PlaceElem::Field(i) => s.push_str(&format!(".{i}")),
            PlaceElem::Index(e) => s.push_str(&format!("[{}]", ExprFmt(m, func, e))),
        }
    }
    s
}

fn fmt_block(m: &Module, func: &Function, b: &[Stmt], ind: usize, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let pad = "    ".repeat(ind);
    for s in b {
        let ln = s.line;
        match &s.kind {
            StmtKind::Set(l, e) => writeln!(f, "{pad}{} = {}    # {ln}", func.locals[l.0 as usize].name, ExprFmt(m, func, e))?,
            StmtKind::Assign(p, e) => writeln!(f, "{pad}{} = {}    # {ln}", place_str(m, func, p), ExprFmt(m, func, e))?,
            StmtKind::Push(p, e) => writeln!(f, "{pad}{}.append({})    # {ln}", place_str(m, func, p), ExprFmt(m, func, e))?,
            StmtKind::Pop(p, d) => {
                let d = d.map(|d| format!("{} = ", func.locals[d.0 as usize].name)).unwrap_or_default();
                writeln!(f, "{pad}{d}{}.pop()    # {ln}", place_str(m, func, p))?
            }
            StmtKind::Expr(e) => writeln!(f, "{pad}{}    # {ln}", ExprFmt(m, func, e))?,
            StmtKind::If(c, t, e) => {
                writeln!(f, "{pad}if {}    # {ln}", ExprFmt(m, func, c))?;
                fmt_block(m, func, t, ind + 1, f)?;
                if !e.is_empty() {
                    writeln!(f, "{pad}else")?;
                    fmt_block(m, func, e, ind + 1, f)?;
                }
            }
            StmtKind::While(c, body) => {
                writeln!(f, "{pad}while {}    # {ln}", ExprFmt(m, func, c))?;
                fmt_block(m, func, body, ind + 1, f)?;
            }
            StmtKind::ForRange { var, start, end, step, body } => {
                let st = step.as_ref().map(|s| format!(" step {}", ExprFmt(m, func, s))).unwrap_or_default();
                writeln!(
                    f,
                    "{pad}for {} in {}..{}{st}    # {ln}",
                    func.locals[var.0 as usize].name,
                    ExprFmt(m, func, start),
                    ExprFmt(m, func, end)
                )?;
                fmt_block(m, func, body, ind + 1, f)?;
            }
            StmtKind::Break => writeln!(f, "{pad}break")?,
            StmtKind::Continue => writeln!(f, "{pad}continue")?,
            StmtKind::Return(None) => writeln!(f, "{pad}return")?,
            StmtKind::Return(Some(e)) => writeln!(f, "{pad}return {}    # {ln}", ExprFmt(m, func, e))?,
        }
    }
    Ok(())
}

/// Formats an expression as `(op a b)@line`.
pub struct ExprFmt<'a>(pub &'a Module, pub &'a Function, pub &'a Expr);

impl fmt::Display for ExprFmt<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ExprFmt(m, func, e) = *self;
        let sub = |x: &'_ Expr| ExprFmt(m, func, x).to_string();
        let list = |xs: &[Expr]| xs.iter().map(sub).collect::<Vec<_>>().join(", ");
        let ln = e.line;
        match &e.kind {
            ExprKind::I64(v) => write!(f, "{v}"),
            ExprKind::F64(v) => write!(f, "{v:?}"),
            ExprKind::Bool(v) => write!(f, "{v}"),
            ExprKind::Local(l) => write!(f, "{}", func.locals[l.0 as usize].name),
            ExprKind::Unary(op, a) => write!(f, "({op:?} {})@{ln}", sub(a)),
            ExprKind::Binary(op, a, b) => write!(f, "({op:?} {} {})@{ln}", sub(a), sub(b)),
            ExprKind::Cond(c, a, b) => write!(f, "({} if {} else {})@{ln}", sub(a), sub(c), sub(b)),
            ExprKind::Call(id, args) => write!(f, "{}({})@{ln}", m.funcs[id.0 as usize].name, list(args)),
            ExprKind::CallHost(id, args) => write!(f, "{}({})@{ln}", m.hosts[id.0 as usize].name, list(args)),
            ExprKind::NoneOf(_) => write!(f, "None"),
            ExprKind::Some(_, v) => write!(f, "some({})", sub(v)),
            ExprKind::IsNone(v) => write!(f, "({} is None)", sub(v)),
            ExprKind::Unwrap(v) => write!(f, "unwrap({})@{ln}", sub(v)),
            ExprKind::Record(r, xs) => write!(f, "{}({})", m.records[r.0 as usize].name, list(xs)),
            ExprKind::Field(v, i) => write!(f, "{}.{i}", sub(v)),
            ExprKind::List(_, xs) => write!(f, "[{}]", list(xs)),
            ExprKind::ListRepeat(_, v, n) => write!(f, "([{}] * {})@{ln}", sub(v), sub(n)),
            ExprKind::Len(v) => write!(f, "len({})", sub(v)),
            ExprKind::Index(v, i) => write!(f, "{}[{}]@{ln}", sub(v), sub(i)),
            ExprKind::TensorDim(v, i) => write!(f, "{}.shape[{}]@{ln}", sub(v), sub(i)),
            ExprKind::TensorGet(v, ix) => write!(f, "{}[{}]@{ln}", sub(v), list(ix)),
            ExprKind::Static(t, p) => write!(f, "static<{}>({p:#x})", m.ty_name(*t)),
        }
    }
}
