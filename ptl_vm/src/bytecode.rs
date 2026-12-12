//! Register bytecode. Operands and jump targets are frame-relative; metadata is cold.
use ptl_rt::{Fault, Value};
use std::{cell::OnceCell, rc::Rc};
pub type Reg = u32;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    MatMul,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}
impl Binary {
    pub fn text(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::FloorDiv => "//",
            Self::Mod => "%",
            Self::Pow => "**",
            Self::MatMul => "@",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
            Self::Shl => "<<",
            Self::Shr => ">>",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    Neg,
    Pos,
    Invert,
    Not,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
    Is,
    IsNot,
}
impl Compare {
    #[inline]
    pub fn flip(self) -> Option<Self> {
        Some(match self {
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Op {
    /// P5 native entry after the bytecode call binder/default prologue.
    Native,
    Clear(Reg, Reg),
    Const(Reg, u32),
    Move(Reg, Reg),
    GlobalGet(Reg, u32),
    GlobalSet(u32, Reg),
    /// Cached resolved slot; always reads the current value and checks liveness.
    GlobalCached(Reg, u32),
    Check(Reg),
    Guard(Reg, u32, bool),
    Provided(Reg, u32),
    Binary(Binary, Reg, Reg, Reg),
    IntAdd(Reg, Reg, Reg),
    IntSub(Reg, Reg, Reg),
    IntMul(Reg, Reg, Reg),
    IntFloorDiv(Reg, Reg, Reg),
    IntMod(Reg, Reg, Reg),
    IntBitAnd(Reg, Reg, Reg),
    IntBitOr(Reg, Reg, Reg),
    IntBitXor(Reg, Reg, Reg),
    FloatAdd(Reg, Reg, Reg),
    FloatSub(Reg, Reg, Reg),
    FloatMul(Reg, Reg, Reg),
    FloatDiv(Reg, Reg, Reg),
    FloatFloorDiv(Reg, Reg, Reg),
    FloatMod(Reg, Reg, Reg),
    FloatPow(Reg, Reg, Reg),
    TextAdd(Reg, Reg, Reg),
    Unary(Unary, Reg, Reg),
    Compare(Compare, Reg, Reg, Reg),
    CompareInt(Compare, Reg, Reg, Reg),
    CompareFloat(Compare, Reg, Reg, Reg),
    CompareText(Compare, Reg, Reg, Reg),
    Jump(u32),
    Branch(Reg, bool, u32),
    Bool(Reg, Reg),
    Call(u32),
    /// Positional call plan: call descriptor and guarded user function index.
    CallDirect(u32, u32),
    CallUser(u32, u32),
    Return(Reg),
    List(Reg),
    Tuple(Reg),
    Set(Reg),
    Dict(Reg),
    Append(Reg, Reg),
    DictInsert(Reg, Reg, Reg),
    Extend(Reg, Reg),
    DictUpdate(Reg, Reg),
    PlaceGet(Reg, u32),
    PlaceSet(u32, Reg),
    PlaceDel(u32),
    TensorIndex(Reg, Reg, u32),
    SetLiteral(Reg, bool),
    Attr(Reg, Reg, u32),
    AttrCached(Reg, Reg, u32),
    SetAttrCached(Reg, u32, Reg),
    Index(Reg, Reg, Reg),
    Slice(Reg, Reg, Reg, Reg, Reg),
    SetIndex(Reg, Reg, Reg),
    SetAttr(Reg, u32, Reg),
    SetSlice(Reg, Reg, Reg, Reg, Reg),
    DelIndex(Reg, Reg),
    DelSlice(Reg, Reg, Reg, Reg),
    Iter(Reg, Reg),
    Next(Reg, Reg, u32),
    Unpack(Reg, u32),
    Record(Reg, Reg, u32),
    Closure(Reg, u32),
    Format(Reg, Reg, Reg, u8),
    Concat(Reg, Reg),
    Assert(Reg, u32),
    Fail(Reg),
    /// Python dialect `try`: push a handler (handler pc, filter constant, global slot that
    /// receives the caught fault as `(code, message, class, text)`). Sandbox faults R222-R226
    /// are never caught.
    TryBegin(u32, u32, u32),
    /// Leave the innermost `try` body normally.
    TryEnd,
    // --- Fused adaptive superinstructions (installed only in `Adaptive.code`, never in `Proto.code`) ---
    /// Resolved 1-arg pure scalar builtin (`int`, `float`, `len`, `str`, `abs`, `bool`, `ord`, `chr`).
    CallScalar1(Reg, Reg, ptl_rt::builtins::ScalarBuiltin),
    /// Fused `Next(tmp, it, exit); GlobalSet(g, tmp)`.
    NextGlobal(u32, Reg, u32),
    /// Fused `Next(tmp, it, exit); Move(d, tmp)`.
    NextLocal(Reg, Reg, u32),
    /// Fused `GlobalGet(a, g); Const(i, k); Index(d, a, i); [Clear]` with shape inline cache.
    IndexGlobalConst(Reg, u32, u32, u8),
    /// Fused `[Check(s)]; [Move(a, s)]; Const(i, k); Index(d, a/s, i); [Clear]` with shape inline cache.
    IndexLocalConst(Reg, Reg, u32, u8),
    /// Fused `GlobalGet + Const + Index + [Clear] + CallScalar1` borrowing `&Value` from shape cache.
    IndexGlobalConstScalar(Reg, u32, u32, ptl_rt::builtins::ScalarBuiltin, u8),
    /// Fused `Const(c, k); Compare(cmp, d, reg, c); Branch(d, want, target)`.
    CompareConstBranch(Compare, Reg, u32, u32, bool, u8),
    /// Fused `GlobalGet(a, g); Const(c, k); Compare(cmp, d, a, c); Branch(d, want, target)`.
    CompareGlobalConstBranch(Compare, u32, u32, u32, bool, u8),
    /// Fused `PlaceGet(global); Const(int); Binary(Add|Sub); PlaceSet(global)`.
    IncGlobalConst(u32, i32, u8),
    /// Fused `PlaceGet(local); Const(int); Binary(Add|Sub); PlaceSet(local)`.
    IncLocalConst(Reg, i32, u8),
    /// Fused `d[k] = d.get(k, default) op rhs` in a single dict probe (plan stored in `Adaptive.accums`).
    DictAccum(u32),
}
const _: () = assert!(std::mem::size_of::<Op>() <= 24);
impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "Native",
            Self::Clear(..) => "Clear",
            Self::Const(..) => "Const",
            Self::Move(..) => "Move",
            Self::GlobalGet(..) => "GlobalGet",
            Self::GlobalSet(..) => "GlobalSet",
            Self::GlobalCached(..) => "GlobalCached",
            Self::Check(..) => "Check",
            Self::Guard(..) => "Guard",
            Self::Provided(..) => "Provided",
            Self::Binary(..) => "Binary",
            Self::IntAdd(..) => "IntAdd",
            Self::IntSub(..) => "IntSub",
            Self::IntMul(..) => "IntMul",
            Self::IntFloorDiv(..) => "IntFloorDiv",
            Self::IntMod(..) => "IntMod",
            Self::IntBitAnd(..) => "IntBitAnd",
            Self::IntBitOr(..) => "IntBitOr",
            Self::IntBitXor(..) => "IntBitXor",
            Self::FloatAdd(..) => "FloatAdd",
            Self::FloatSub(..) => "FloatSub",
            Self::FloatMul(..) => "FloatMul",
            Self::FloatDiv(..) => "FloatDiv",
            Self::FloatFloorDiv(..) => "FloatFloorDiv",
            Self::FloatMod(..) => "FloatMod",
            Self::FloatPow(..) => "FloatPow",
            Self::TextAdd(..) => "TextAdd",
            Self::Unary(..) => "Unary",
            Self::Compare(..) => "Compare",
            Self::CompareInt(..) => "CompareInt",
            Self::CompareFloat(..) => "CompareFloat",
            Self::CompareText(..) => "CompareText",
            Self::Jump(..) => "Jump",
            Self::Branch(..) => "Branch",
            Self::Bool(..) => "Bool",
            Self::Call(..) => "Call",
            Self::CallDirect(..) => "CallDirect",
            Self::CallUser(..) => "CallUser",
            Self::Return(..) => "Return",
            Self::List(..) => "List",
            Self::Tuple(..) => "Tuple",
            Self::Set(..) => "Set",
            Self::Dict(..) => "Dict",
            Self::Append(..) => "Append",
            Self::DictInsert(..) => "DictInsert",
            Self::Extend(..) => "Extend",
            Self::DictUpdate(..) => "DictUpdate",
            Self::PlaceGet(..) => "PlaceGet",
            Self::PlaceSet(..) => "PlaceSet",
            Self::PlaceDel(..) => "PlaceDel",
            Self::TensorIndex(..) => "TensorIndex",
            Self::SetLiteral(..) => "SetLiteral",
            Self::Attr(..) => "Attr",
            Self::AttrCached(..) => "AttrCached",
            Self::SetAttrCached(..) => "SetAttrCached",
            Self::Index(..) => "Index",
            Self::Slice(..) => "Slice",
            Self::SetIndex(..) => "SetIndex",
            Self::SetAttr(..) => "SetAttr",
            Self::SetSlice(..) => "SetSlice",
            Self::DelIndex(..) => "DelIndex",
            Self::DelSlice(..) => "DelSlice",
            Self::Iter(..) => "Iter",
            Self::Next(..) => "Next",
            Self::Unpack(..) => "Unpack",
            Self::Record(..) => "Record",
            Self::Closure(..) => "Closure",
            Self::Format(..) => "Format",
            Self::Concat(..) => "Concat",
            Self::Assert(..) => "Assert",
            Self::Fail(..) => "Fail",
            Self::TryBegin(..) => "TryBegin",
            Self::TryEnd => "TryEnd",
            Self::CallScalar1(..) => "CallScalar1",
            Self::NextGlobal(..) => "NextGlobal",
            Self::NextLocal(..) => "NextLocal",
            Self::IndexGlobalConst(..) => "IndexGlobalConst",
            Self::IndexLocalConst(..) => "IndexLocalConst",
            Self::IndexGlobalConstScalar(..) => "IndexGlobalConstScalar",
            Self::CompareConstBranch(..) => "CompareConstBranch",
            Self::CompareGlobalConstBranch(..) => "CompareGlobalConstBranch",
            Self::IncGlobalConst(..) => "IncGlobalConst",
            Self::IncLocalConst(..) => "IncLocalConst",
            Self::DictAccum(..) => "DictAccum",
        }
    }

    pub(crate) fn is_specialized(self) -> bool {
        matches!(
            self,
            Self::GlobalCached(..)
                | Self::IntAdd(..)
                | Self::IntSub(..)
                | Self::IntMul(..)
                | Self::IntFloorDiv(..)
                | Self::IntMod(..)
                | Self::IntBitAnd(..)
                | Self::IntBitOr(..)
                | Self::IntBitXor(..)
                | Self::FloatAdd(..)
                | Self::FloatSub(..)
                | Self::FloatMul(..)
                | Self::FloatDiv(..)
                | Self::FloatFloorDiv(..)
                | Self::FloatMod(..)
                | Self::FloatPow(..)
                | Self::TextAdd(..)
                | Self::CompareInt(..)
                | Self::CompareFloat(..)
                | Self::CompareText(..)
                | Self::CallDirect(..)
                | Self::CallUser(..)
                | Self::AttrCached(..)
                | Self::SetAttrCached(..)
                | Self::CallScalar1(..)
                | Self::NextGlobal(..)
                | Self::NextLocal(..)
                | Self::IndexGlobalConst(..)
                | Self::IndexLocalConst(..)
                | Self::IndexGlobalConstScalar(..)
                | Self::CompareConstBranch(..)
                | Self::CompareGlobalConstBranch(..)
                | Self::IncGlobalConst(..)
                | Self::IncLocalConst(..)
                | Self::DictAccum(..)
        )
    }
    pub fn patch(&mut self, target: u32) {
        match self {
            Self::Jump(t) | Self::Branch(_, _, t) | Self::Provided(_, t) | Self::Next(_, _, t) | Self::TryBegin(t, _, _) => {
                *t = target
            }
            _ => panic!("not a jump"),
        }
    }
}
#[derive(Clone, Debug)]
pub enum Callee {
    Direct(u32),
    Value(Reg),
    Builtin(String),
    Method { receiver: Reg, name: String },
    MutBuiltin { receiver: Reg, name: String },
}
#[derive(Clone, Debug)]
pub struct Call {
    pub callee: Callee,
    pub args: Vec<(Reg, bool)>,
    pub kwargs: Vec<(Option<String>, Reg)>,
    pub dst: Reg,
}
#[derive(Clone, Debug)]
pub struct Closure {
    pub function: u32,
    pub captures: Vec<Reg>,
}
#[derive(Clone, Debug)]
pub struct Assertion {
    pub text: String,
    pub message: Option<Reg>,
    pub sides: Option<(Reg, Reg)>,
}
#[derive(Clone, Debug)]
pub enum Segment {
    Item(Reg),
    Slice(Reg, Reg, Reg),
    Tensor(Vec<Segment>),
    Ellipsis,
    Field(String),
}
#[derive(Clone, Debug)]
pub struct Place {
    pub guard: Option<u32>,
    pub root: Reg,
    pub global: bool,
    pub parts: Vec<Segment>,
    pub name: String,
}
#[derive(Debug, Default)]
pub struct Proto {
    pub name: String,
    pub file: String,
    pub nregs: usize,
    pub definition: Span,
    pub source: String,
    pub params: Vec<String>,
    pub required: usize,
    pub capture_slots: Vec<Reg>,
    pub code: Vec<Op>,
    /// Lazy, same-length executable copy. Original bytecode and span indexes never change.
    pub adaptive: OnceCell<crate::quicken::Adaptive>,
    pub spans: Vec<Span>,
    pub constants: Vec<Value>,
    pub names: Vec<String>,
    pub locals: Vec<(String, Reg)>,
    pub calls: Vec<Call>,
    pub closures: Vec<Closure>,
    pub unpacks: Vec<Vec<Reg>>,
    pub assertions: Vec<Assertion>,
    pub places: Vec<Place>,
    pub indices: Vec<Vec<Segment>>,
    pub statement_spans: Vec<Span>,
    pub globals: Vec<(String, u32)>,
    pub guards: Vec<(TypeSpec, String)>,
    pub record: Option<Rc<ptl_rt::RecordType>>,
}
/// Translation is deferred until first entry. The compiler owns its captured AST/HIR.
pub struct Function {
    pub name: String,
    pub file: String,
    pub code: OnceCell<Rc<Proto>>,
    pub compile: Box<dyn Fn() -> Result<Proto, Fault>>,
}
impl Function {
    #[inline]
    fn translated(&self) -> Result<&Rc<Proto>, Fault> {
        if self.code.get().is_none() {
            let p = Rc::new((self.compile)()?);
            let _ = self.code.set(p);
        }
        Ok(self.code.get().unwrap())
    }
    #[inline]
    pub fn get(&self) -> Result<Rc<Proto>, Fault> {
        Ok(self.translated()?.clone())
    }
    /// Cached code belongs to the immutable Program. Frames borrow it without RC traffic.
    #[inline]
    pub fn get_ref(&self) -> Result<&Proto, Fault> {
        Ok(self.translated()?.as_ref())
    }
}

pub struct Program {
    pub functions: Vec<Function>,
    pub globals: Vec<String>,
    pub entry: u32,
    pub tests: Vec<(String, u32)>,
}

#[derive(Clone, Debug)]
pub enum TypeSpec {
    Name(String),
    Union(Vec<TypeSpec>),
    Apply(String, Vec<TypeSpec>),
    Function,
    Tensor,
}
impl TypeSpec {
    pub fn matches(&self, v: &Value) -> bool {
        match self {
            Self::Name(n) => match n.as_str() {
                "Any" => true,
                "int" => matches!(v, Value::Int(_)),
                "float" => {
                    matches!(v, Value::Int(_) | Value::Float(_))
                        || matches!(v,Value::Tensor(t) if t.raw().ndim()==0&&t.raw().dtype().is_float()&&t.raw().is_tracked())
                }
                "bool" => matches!(v, Value::Bool(_)),
                "str" => matches!(v, Value::Str(_)),
                "None" => v.is_none(),
                "list" => matches!(v, Value::List(_)),
                "dict" => matches!(v, Value::Dict(_)),
                "set" => matches!(v, Value::Set(_)),
                "tuple" => matches!(v, Value::Tuple(_)),
                "tensor" => matches!(v, Value::Tensor(_)),
                "range" => matches!(v, Value::Range(_)),
                name => matches!(v,Value::Record(r) if r.type_name()==name),
            },
            Self::Union(ts) => ts.iter().any(|t| t.matches(v)),
            Self::Function => matches!(v, Value::Func(_)),
            Self::Tensor => matches!(v, Value::Tensor(_)),
            Self::Apply(n, ts) => match (n.as_str(), v, ts.as_slice()) {
                ("list", Value::List(xs), [t]) => xs.iter().all(|v| t.matches(v)),
                ("set", Value::Set(xs), [t]) => xs.iter().all(|v| t.matches(v)),
                ("dict", Value::Dict(xs), [k, t]) => {
                    xs.iter().all(|(key, v)| k.matches(key) && t.matches(v))
                }
                ("tuple", Value::Tuple(xs), ts) => {
                    xs.len() == ts.len() && xs.iter().zip(ts).all(|(v, t)| t.matches(v))
                }
                _ => false,
            },
        }
    }
}
