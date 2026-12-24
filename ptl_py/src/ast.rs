//! The Python syntax tree.
use crate::bigint::BigInt;
use crate::sym::Sym;

#[derive(Clone, Debug, PartialEq)]
pub enum K {
    None,
    Bool(bool),
    Int(i64),
    Big(BigInt),
    Float(f64),
    Imag(f64),
    Str(std::sync::Arc<str>),
    Bytes(Vec<u8>),
    Ellipsis,
    Tuple(Vec<K>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BinOp { Add, Sub, Mul, Div, FloorDiv, Mod, Pow, MatMul, And, Or, Xor, Shl, Shr }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp { Neg, Pos, Inv, Not }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CmpOp { Lt, Le, Gt, Ge, Eq, Ne, Is, IsNot, In, NotIn }

#[derive(Clone, Debug)]
pub struct E {
    pub k: Ek,
    pub line: u32,
    pub col: u32,
    /// Height of the tree below (bounds every recursive walk).
    pub h: u16,
}

#[derive(Clone, Debug)]
pub enum FPart {
    Lit(String),
    Expr { e: Box<E>, conv: Option<char>, spec: Vec<FPart>, debug: Option<String> },
}

#[derive(Clone, Debug)]
pub enum Arg {
    Pos(E),
    Star(E),
    Kw(Sym, E),
    DStar(E),
}

#[derive(Clone, Debug)]
pub enum Ek {
    Const(K),
    Name(Sym),
    FStr(Vec<FPart>),
    Bin(BinOp, Box<E>, Box<E>),
    Un(UnOp, Box<E>),
    Bool(bool, Vec<E>),
    Cmp(Box<E>, Vec<(CmpOp, E)>),
    Call(Box<E>, Vec<Arg>),
    Attr(Box<E>, Sym),
    Index(Box<E>, Box<E>),
    Slice(Option<Box<E>>, Option<Box<E>>, Option<Box<E>>),
    List(Vec<E>),
    Tuple(Vec<E>),
    Set(Vec<E>),
    Dict(Vec<(Option<E>, E)>),
    Star(Box<E>),
    Lambda(Box<Func>),
    IfExp(Box<(E, E, E)>),
    Comp(Box<Comp>),
    Yield(Option<Box<E>>),
    YieldFrom(Box<E>),
    Await(Box<E>),
    Walrus(Sym, Box<E>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompKind { List, Set, Dict, Gen }

#[derive(Clone, Debug)]
pub struct Comp {
    pub id: u32,
    pub kind: CompKind,
    pub elt: E,
    pub val: Option<E>,
    pub gens: Vec<CompFor>,
}

#[derive(Clone, Debug)]
pub struct CompFor {
    pub target: E,
    pub iter: E,
    pub ifs: Vec<E>,
    pub is_async: bool,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: Sym,
    pub default: Option<E>,
    pub ann: Option<E>,
}

#[derive(Clone, Debug, Default)]
pub struct Params {
    pub pos: Vec<Param>,
    pub pos_only: usize,
    pub vararg: Option<Param>,
    pub kwonly: Vec<Param>,
    pub kwarg: Option<Param>,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub id: u32,
    pub name: Sym,
    pub params: Params,
    pub body: Vec<S>,
    pub is_async: bool,
    pub is_lambda: bool,
    pub decorators: Vec<E>,
    pub returns: Option<E>,
    pub tparams: Vec<TParam>,
}

/// A type parameter. `kind`: 0 for `T`, 1 for `*Ts`, 2 for `**P`.
#[derive(Clone, Debug)]
pub struct TParam {
    pub name: Sym,
    pub kind: u8,
    /// How to make it when it is more than a plain `T`:
    /// `__type_param__(shape, lambda: bound, lambda: default)`, where the first function is named `T`.
    pub make: Option<E>,
}

#[derive(Clone, Debug)]
pub struct Class {
    pub id: u32,
    pub name: Sym,
    pub args: Vec<Arg>,
    pub tparams: Vec<TParam>,
    pub body: Vec<S>,
    pub decorators: Vec<E>,
}

#[derive(Clone, Debug)]
pub struct Handler {
    pub ty: Option<E>,
    pub name: Option<Sym>,
    pub body: Vec<S>,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub enum Pat {
    Wild,
    Capture(Sym),
    Value(E),
    Seq(Vec<Pat>),
    Star(Option<Sym>),
    Map(Vec<(E, Pat)>, Option<Sym>),
    Class(E, Vec<Pat>, Vec<(Sym, Pat)>),
    Or(Vec<Pat>),
    As(Box<Pat>, Sym),
}

#[derive(Clone, Debug)]
pub struct Case {
    pub pat: Pat,
    pub guard: Option<E>,
    pub body: Vec<S>,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub struct S {
    pub k: Sk,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub enum Sk {
    Expr(E),
    Assign(Vec<E>, E),
    Aug(E, BinOp, E),
    Ann(E, E, Option<E>),
    If(Vec<(E, Vec<S>)>, Vec<S>),
    While(E, Vec<S>, Vec<S>),
    For { target: E, iter: E, body: Vec<S>, orelse: Vec<S>, is_async: bool },
    Def(Box<Func>),
    Class(Box<Class>),
    Return(Option<E>),
    Raise(Option<E>, Option<E>),
    Try { body: Vec<S>, handlers: Vec<Handler>, orelse: Vec<S>, fin: Vec<S>, star: bool },
    With(Vec<(E, Option<E>)>, Vec<S>, bool),
    /// (dotted module, alias)
    Import(Vec<(Vec<Sym>, Option<Sym>)>),
    /// module, level, names (`None`: star)
    From(Vec<Sym>, u32, Option<Vec<(Sym, Option<Sym>)>>),
    Global(Vec<Sym>),
    Nonlocal(Vec<Sym>),
    Del(Vec<E>),
    Assert(E, Option<E>),
    Match(E, Vec<Case>),
    Pass,
    Break,
    Continue,
}
