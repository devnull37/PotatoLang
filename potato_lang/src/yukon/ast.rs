//! The Yukon syntax tree: expressions (F3), statements, blocks and type annotations (F4).
//!
//! Every node carries a compact `Pos` (no file name, no allocation); `Pos::span` turns it into a
//! `ptl.diag/2` span. `Expr::dump` prints the tree as a one-line S-expression. The golden tests
//! and the CPython cross-check (`scripts/gen-expr-cases.py`) use that dump, so change it only
//! together with both.

use crate::error::Span;
use std::fmt::Write;

/// A source range: 1-based line and column (columns count Unicode scalars), end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

impl Pos {
    pub fn new(line: u32, col: u32, end_line: u32, end_col: u32) -> Pos {
        Pos { line, col, end_line, end_col }
    }
    /// From the start of `self` to the end of `other`.
    pub fn to(self, other: Pos) -> Pos {
        Pos { line: self.line, col: self.col, end_line: other.end_line, end_col: other.end_col }
    }
    /// The zero-length point where `self` starts.
    pub fn start(self) -> Pos {
        Pos { end_line: self.line, end_col: self.col, ..self }
    }
    /// The zero-length point where `self` ends.
    pub fn end(self) -> Pos {
        Pos { line: self.end_line, col: self.end_col, ..self }
    }
    pub fn span(self, file: &str) -> Span {
        Span::new(file, self.line as usize, self.col as usize, self.end_line as usize, self.end_col as usize)
    }
}

/// How a text literal was quoted (fmt prints `"`; F5 warns W512 on `'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quote {
    Double,
    Single,
    TripleDouble,
    TripleSingle,
}

impl Quote {
    pub fn text(self) -> &'static str {
        match self {
            Quote::Double => "\"",
            Quote::Single => "'",
            Quote::TripleDouble => "\"\"\"",
            Quote::TripleSingle => "'''",
        }
    }
    pub fn is_triple(self) -> bool {
        matches!(self, Quote::TripleDouble | Quote::TripleSingle)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    /// `/` true division (always a float).
    Div,
    /// `//` floor division.
    FloorDiv,
    /// `%` floor modulo.
    Mod,
    /// `**` power.
    Pow,
    /// `@` matrix multiply.
    MatMul,
    BitAnd,
    BitOr,
    /// `^` xor (never power).
    BitXor,
    Shl,
    Shr,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::FloorDiv => "//",
            BinOp::Mod => "%",
            BinOp::Pow => "**",
            BinOp::MatMul => "@",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    /// `-x`
    Neg,
    /// `+x`
    Pos,
    /// `~x`
    Invert,
    /// `not x`
    Not,
}

impl UnaryOp {
    pub fn symbol(self) -> &'static str {
        match self {
            UnaryOp::Neg => "-",
            UnaryOp::Pos => "+",
            UnaryOp::Invert => "~",
            UnaryOp::Not => "not",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoolOp {
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
    /// Only `is None` is valid Yukon; the checker rejects other right sides.
    Is,
    IsNot,
}

impl CmpOp {
    pub fn symbol(self) -> &'static str {
        match self {
            CmpOp::Eq => "==",
            CmpOp::Ne => "!=",
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
            CmpOp::In => "in",
            CmpOp::NotIn => "not in",
            CmpOp::Is => "is",
            CmpOp::IsNot => "is not",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Str { value: String, quote: Quote },
    FStr { parts: Vec<FPart>, quote: Quote },
    Bool(bool),
    None,
    Name(String),
    /// `...` (tensor shapes).
    Ellipsis,
    Unary { op: UnaryOp, operand: Box<Expr> },
    Binary { op: BinOp, left: Box<Expr>, right: Box<Expr> },
    /// `a and b and c` is one node with three values (as in Python's `ast`).
    BoolOp { op: BoolOp, values: Vec<Expr> },
    /// `a < b <= c`: `ops.len() == rest.len()`; `b` is evaluated once.
    Compare { first: Box<Expr>, ops: Vec<CmpOp>, rest: Vec<Expr> },
    /// `then if cond else other`
    IfExp { cond: Box<Expr>, then: Box<Expr>, other: Box<Expr> },
    Lambda { params: Vec<LambdaParam>, body: Box<Expr> },
    Call { func: Box<Expr>, args: Vec<Expr>, kwargs: Vec<Keyword> },
    /// `x.name` (also `x.T`, and the callee of a method call).
    Attr { obj: Box<Expr>, name: String, name_pos: Pos },
    /// `x[i]`; several indices (`x[0:2, :]`) are a `Tuple` index.
    Index { obj: Box<Expr>, index: Box<Expr> },
    /// Only inside `Index`: `lo:hi:step`, each part optional.
    Slice { lo: Option<Box<Expr>>, hi: Option<Box<Expr>>, step: Option<Box<Expr>> },
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Set(Vec<Expr>),
    Dict(Vec<DictItem>),
    /// `*xs` in a call, list, tuple or set (the checker decides where it is allowed).
    Starred(Box<Expr>),
    Comp { kind: CompKind, elt: Box<Expr>, gens: Vec<CompFor> },
    /// `{k: v for ...}`
    DictComp { key: Box<Expr>, value: Box<Expr>, gens: Vec<CompFor> },
    /// A part that did not parse (a diagnostic was reported for it).
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompKind {
    List,
    Set,
    /// `(x for x in xs)` and `sum(x for x in xs)`; it means the same as the list comprehension.
    Gen,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompFor {
    pub target: Target,
    pub iter: Expr,
    pub conds: Vec<Expr>,
}

/// A binding target in `for` clauses (and, from F4, in `let`/`var` and `for` statements).
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Name(String, Pos),
    Tuple(Vec<Target>, Pos),
}

impl Target {
    pub fn pos(&self) -> Pos {
        match self {
            Target::Name(_, p) | Target::Tuple(_, p) => *p,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DictItem {
    Pair(Expr, Expr),
    /// `**d`
    Spread(Expr),
}

/// `name=value` in a call; `name == None` is `**kwargs`.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyword {
    pub name: Option<String>,
    pub value: Expr,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LambdaParam {
    pub name: String,
    pub default: Option<Expr>,
    pub pos: Pos,
}

/// One piece of an f-string.
#[derive(Debug, Clone, PartialEq)]
pub enum FPart {
    Lit(String),
    Field(Box<FField>),
}

/// `{expr=!r:spec}` inside an f-string.
#[derive(Debug, Clone, PartialEq)]
pub struct FField {
    pub expr: Expr,
    /// `{x=}`: the text before the value, exactly as written (`"x="`, `"x = "`). As in Python,
    /// a debug field with no `conv` and no `spec` formats with `!r`.
    pub debug: Option<String>,
    /// `!r`, `!s` or `!a`.
    pub conv: Option<char>,
    pub spec: Option<FSpec>,
    /// The whole field, braces included.
    pub pos: Pos,
}

/// A format spec after `:`.
#[derive(Debug, Clone, PartialEq)]
pub enum FSpec {
    /// Known at parse time (and checked then).
    Static(FormatSpec),
    /// Contains `{...}` fields (`{x:>{w}}`); checked at run time.
    Dynamic(Vec<FPart>),
}

/// Python's format-spec mini-language:
/// `[[fill]align][sign][z][#][0][width][grouping][.precision][type]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormatSpec {
    pub fill: Option<char>,
    /// `<`, `>`, `^` or `=`.
    pub align: Option<char>,
    /// `+`, `-` or ` `.
    pub sign: Option<char>,
    /// `z`: negative zero becomes positive.
    pub z: bool,
    /// `#`
    pub alt: bool,
    /// A `0` before the width.
    pub zero: bool,
    pub width: Option<u32>,
    /// `,` or `_`.
    pub grouping: Option<char>,
    pub precision: Option<u32>,
    /// One of `b c d e E f F g G n o s x X %`.
    pub ty: Option<char>,
}

impl FormatSpec {
    /// The spec as written in canonical form (`>8.2f`).
    pub fn text(&self) -> String {
        let mut s = String::new();
        if let Some(f) = self.fill {
            s.push(f);
        }
        if let Some(a) = self.align {
            s.push(a);
        }
        if let Some(c) = self.sign {
            s.push(c);
        }
        if self.z {
            s.push('z');
        }
        if self.alt {
            s.push('#');
        }
        if self.zero {
            s.push('0');
        }
        if let Some(w) = self.width {
            let _ = write!(s, "{}", w);
        }
        if let Some(g) = self.grouping {
            s.push(g);
        }
        if let Some(p) = self.precision {
            let _ = write!(s, ".{}", p);
        }
        if let Some(t) = self.ty {
            s.push(t);
        }
        s
    }
}

impl Expr {
    pub fn new(kind: ExprKind, pos: Pos) -> Expr {
        Expr { kind, pos }
    }

    /// The tree as a one-line S-expression, for golden tests and debugging.
    pub fn dump(&self) -> String {
        let mut s = String::new();
        dump_expr(self, &mut s);
        s
    }
}

fn dump_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Floats print like Python's `repr` for the values the tests use (`2.5`, `1e+20`, `inf`).
fn dump_float(f: f64, out: &mut String) {
    if f.is_infinite() {
        out.push_str(if f > 0.0 { "inf" } else { "-inf" });
        return;
    }
    let s = format!("{:?}", f);
    // Rust: `1e20`, `1e-5`; Python: `1e+20`, `1e-05`.
    match s.split_once('e') {
        Some((m, e)) => {
            let (sign, digits) = if let Some(d) = e.strip_prefix('-') { ("-", d) } else { ("+", e) };
            let _ = write!(out, "{}e{}{:0>2}", m.trim_end_matches(".0"), sign, digits);
        }
        None => out.push_str(&s),
    }
}

fn dump_list(items: &[Expr], out: &mut String) {
    for e in items {
        out.push(' ');
        dump_expr(e, out);
    }
}

fn dump_target(t: &Target, out: &mut String) {
    match t {
        Target::Name(n, _) => out.push_str(n),
        Target::Tuple(ts, _) => {
            out.push_str("(tuple");
            for t in ts {
                out.push(' ');
                dump_target(t, out);
            }
            out.push(')');
        }
    }
}

fn dump_gens(gens: &[CompFor], out: &mut String) {
    for g in gens {
        out.push_str(" (for ");
        dump_target(&g.target, out);
        out.push(' ');
        dump_expr(&g.iter, out);
        for c in &g.conds {
            out.push_str(" (if ");
            dump_expr(c, out);
            out.push(')');
        }
        out.push(')');
    }
}

fn dump_fparts(parts: &[FPart], out: &mut String) {
    for p in parts {
        out.push(' ');
        match p {
            FPart::Lit(s) => dump_str(s, out),
            FPart::Field(f) => {
                out.push_str("(fmt ");
                dump_expr(&f.expr, out);
                if let Some(d) = &f.debug {
                    out.push_str(" (debug ");
                    dump_str(d, out);
                    out.push(')');
                }
                if let Some(c) = f.conv {
                    let _ = write!(out, " !{}", c);
                }
                match &f.spec {
                    None => {}
                    Some(FSpec::Static(s)) => {
                        out.push_str(" (spec ");
                        dump_str(&s.text(), out);
                        out.push(')');
                    }
                    Some(FSpec::Dynamic(parts)) => {
                        out.push_str(" (spec");
                        dump_fparts(parts, out);
                        out.push(')');
                    }
                }
                out.push(')');
            }
        }
    }
}

fn dump_opt(e: &Option<Box<Expr>>, out: &mut String) {
    out.push(' ');
    match e {
        Some(e) => dump_expr(e, out),
        None => out.push('_'),
    }
}

fn dump_expr(e: &Expr, out: &mut String) {
    match &e.kind {
        ExprKind::Int(n) => {
            let _ = write!(out, "{}", n);
        }
        ExprKind::Float(f) => dump_float(*f, out),
        ExprKind::Str { value, .. } => dump_str(value, out),
        ExprKind::FStr { parts, .. } => {
            out.push_str("(fstr");
            dump_fparts(parts, out);
            out.push(')');
        }
        ExprKind::Bool(b) => out.push_str(if *b { "True" } else { "False" }),
        ExprKind::None => out.push_str("None"),
        ExprKind::Name(n) => out.push_str(n),
        ExprKind::Ellipsis => out.push_str("..."),
        ExprKind::Unary { op, operand } => {
            let name = match op {
                UnaryOp::Neg => "neg",
                UnaryOp::Pos => "pos",
                UnaryOp::Invert => "~",
                UnaryOp::Not => "not",
            };
            let _ = write!(out, "({} ", name);
            dump_expr(operand, out);
            out.push(')');
        }
        ExprKind::Binary { op, left, right } => {
            let _ = write!(out, "({} ", op.symbol());
            dump_expr(left, out);
            out.push(' ');
            dump_expr(right, out);
            out.push(')');
        }
        ExprKind::BoolOp { op, values } => {
            out.push_str(if *op == BoolOp::And { "(and" } else { "(or" });
            dump_list(values, out);
            out.push(')');
        }
        ExprKind::Compare { first, ops, rest } => {
            out.push_str("(cmp ");
            dump_expr(first, out);
            for (op, r) in ops.iter().zip(rest) {
                let _ = write!(out, " {} ", op.symbol());
                dump_expr(r, out);
            }
            out.push(')');
        }
        ExprKind::IfExp { cond, then, other } => {
            out.push_str("(if ");
            dump_expr(cond, out);
            out.push(' ');
            dump_expr(then, out);
            out.push(' ');
            dump_expr(other, out);
            out.push(')');
        }
        ExprKind::Lambda { params, body } => {
            out.push_str("(lambda (");
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                match &p.default {
                    Some(d) => {
                        let _ = write!(out, "(= {} ", p.name);
                        dump_expr(d, out);
                        out.push(')');
                    }
                    None => out.push_str(&p.name),
                }
            }
            out.push_str(") ");
            dump_expr(body, out);
            out.push(')');
        }
        ExprKind::Call { func, args, kwargs } => {
            out.push_str("(call ");
            dump_expr(func, out);
            dump_list(args, out);
            for k in kwargs {
                match &k.name {
                    Some(n) => {
                        let _ = write!(out, " (kw {} ", n);
                    }
                    None => out.push_str(" (** "),
                }
                dump_expr(&k.value, out);
                out.push(')');
            }
            out.push(')');
        }
        ExprKind::Attr { obj, name, .. } => {
            out.push_str("(. ");
            dump_expr(obj, out);
            let _ = write!(out, " {})", name);
        }
        ExprKind::Index { obj, index } => {
            out.push_str("(idx ");
            dump_expr(obj, out);
            out.push(' ');
            dump_expr(index, out);
            out.push(')');
        }
        ExprKind::Slice { lo, hi, step } => {
            out.push_str("(slice");
            dump_opt(lo, out);
            dump_opt(hi, out);
            dump_opt(step, out);
            out.push(')');
        }
        ExprKind::Tuple(items) => {
            out.push_str("(tuple");
            dump_list(items, out);
            out.push(')');
        }
        ExprKind::List(items) => {
            out.push_str("(list");
            dump_list(items, out);
            out.push(')');
        }
        ExprKind::Set(items) => {
            out.push_str("(set");
            dump_list(items, out);
            out.push(')');
        }
        ExprKind::Dict(items) => {
            out.push_str("(dict");
            for it in items {
                match it {
                    DictItem::Pair(k, v) => {
                        out.push_str(" (");
                        dump_expr(k, out);
                        out.push(' ');
                        dump_expr(v, out);
                        out.push(')');
                    }
                    DictItem::Spread(d) => {
                        out.push_str(" (** ");
                        dump_expr(d, out);
                        out.push(')');
                    }
                }
            }
            out.push(')');
        }
        ExprKind::Starred(e) => {
            out.push_str("(* ");
            dump_expr(e, out);
            out.push(')');
        }
        ExprKind::Comp { kind, elt, gens } => {
            out.push_str(match kind {
                CompKind::List => "(listcomp ",
                CompKind::Set => "(setcomp ",
                CompKind::Gen => "(genexp ",
            });
            dump_expr(elt, out);
            dump_gens(gens, out);
            out.push(')');
        }
        ExprKind::DictComp { key, value, gens } => {
            out.push_str("(dictcomp ");
            dump_expr(key, out);
            out.push(' ');
            dump_expr(value, out);
            dump_gens(gens, out);
            out.push(')');
        }
        ExprKind::Error => out.push_str("<error>"),
    }
}

/// A recovered program. Statements with invalid syntax become `StmtKind::Error`; callers must
/// check the accompanying diagnostics before execution. Functions and tests retain source order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub body: Vec<Stmt>,
}

pub type Block = Vec<Stmt>;

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    Bind { mutable: bool, target: Target, annotation: Option<Type>, value: Expr },
    /// Assignment targets may be names, tuple/list destructuring, fields, indices or slices.
    Assign { target: Expr, value: Expr },
    AugAssign { target: Expr, op: BinOp, value: Expr },
    Del(Expr),
    Import { name: String, name_pos: Pos },
    Fail(Expr),
    Assert { cond: Expr, message: Option<Expr> },
    Expr(Expr),
    Return(Option<Expr>),
    Break,
    Continue,
    Pass,
    DrawPotato,
    If { arms: Vec<IfArm>, otherwise: Option<Block> },
    While { cond: Expr, body: Block },
    For { target: Target, iter: Expr, body: Block },
    Fn { name: String, name_pos: Pos, params: Vec<Param>, returns: Option<Type>, body: Block },
    Test { name: String, name_pos: Pos, body: Block },
    Record { name: String, name_pos: Pos, fields: Vec<Param> },
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IfArm {
    pub cond: Expr,
    pub body: Block,
    /// The arm header (including the condition).
    pub pos: Pos,
}

/// A function parameter or record field. Absent annotations mean inferred types (parameters)
/// or `Any` (record fields); defaults remain expressions and are evaluated per call.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub name_pos: Pos,
    pub mutable: bool,
    pub annotation: Option<Type>,
    pub default: Option<Expr>,
    pub pos: Pos,
}

/// A syntactic annotation. Semantic restrictions (allowed unions, arity, names and shapes)
/// belong to F8/F9; the parser preserves their spelling and source positions.
#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    Name(String),
    None,
    Apply { name: String, args: Vec<Type> },
    Union(Vec<Type>),
    Fn { params: Vec<Type>, returns: Box<Type> },
    Tensor { dtype: Option<Box<Type>>, shape: Option<Vec<Dim>> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dim {
    pub kind: DimKind,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DimKind {
    Name(String),
    Fixed(i64),
    Any,
    Ellipsis,
}

impl Program {
    /// Canonical structural dump, independent of whitespace and source positions.
    pub fn dump(&self) -> String {
        let mut out = String::from("(program");
        dump_block(&self.body, &mut out);
        out.push(')');
        out
    }
}

impl Type {
    pub fn dump(&self) -> String {
        let mut out = String::new();
        dump_type(self, &mut out);
        out
    }
}

fn dump_type(ty: &Type, out: &mut String) {
    match &ty.kind {
        TypeKind::Name(n) => out.push_str(n),
        TypeKind::None => out.push_str("None"),
        TypeKind::Apply { name, args } => {
            let _ = write!(out, "({}", name);
            for arg in args { out.push(' '); dump_type(arg, out); }
            out.push(')');
        }
        TypeKind::Union(types) => {
            out.push_str("(|");
            for ty in types { out.push(' '); dump_type(ty, out); }
            out.push(')');
        }
        TypeKind::Fn { params, returns } => {
            out.push_str("(fn (");
            for (i, ty) in params.iter().enumerate() {
                if i > 0 { out.push(' '); }
                dump_type(ty, out);
            }
            out.push_str(") "); dump_type(returns, out); out.push(')');
        }
        TypeKind::Tensor { dtype, shape } => {
            out.push_str("(tensor");
            if let Some(dtype) = dtype { out.push(' '); dump_type(dtype, out); }
            if let Some(dims) = shape {
                out.push_str(" (shape");
                for dim in dims {
                    out.push(' ');
                    match &dim.kind {
                        DimKind::Name(n) => out.push_str(n),
                        DimKind::Fixed(n) => { let _ = write!(out, "{}", n); }
                        DimKind::Any => out.push('_'),
                        DimKind::Ellipsis => out.push_str("..."),
                    }
                }
                out.push(')');
            }
            out.push(')');
        }
    }
}

fn dump_annotation(ty: &Option<Type>, out: &mut String) {
    if let Some(ty) = ty { out.push_str(" (: "); dump_type(ty, out); out.push(')'); }
}

fn dump_params(params: &[Param], out: &mut String) {
    out.push('(');
    for (i, p) in params.iter().enumerate() {
        if i > 0 { out.push(' '); }
        out.push('(');
        if p.mutable { out.push_str("var "); }
        out.push_str(&p.name);
        dump_annotation(&p.annotation, out);
        if let Some(e) = &p.default { out.push_str(" (= "); dump_expr(e, out); out.push(')'); }
        out.push(')');
    }
    out.push(')');
}

fn dump_block(body: &Block, out: &mut String) {
    for s in body {
        out.push(' ');
        dump_stmt(s, out);
    }
}

fn dump_suite(body: &Block, out: &mut String) {
    out.push_str(" (block"); dump_block(body, out); out.push(')');
}

fn dump_stmt(stmt: &Stmt, out: &mut String) {
    match &stmt.kind {
        StmtKind::Bind { mutable, target, annotation, value } => {
            out.push_str(if *mutable { "(var " } else { "(let " });
            dump_target(target, out); dump_annotation(annotation, out); out.push(' '); dump_expr(value, out); out.push(')');
        }
        StmtKind::Assign { target, value } | StmtKind::AugAssign { target, value, .. } => {
            if let StmtKind::AugAssign { op, .. } = &stmt.kind { let _ = write!(out, "({}= ", op.symbol()); }
            else { out.push_str("(= "); }
            dump_expr(target, out); out.push(' '); dump_expr(value, out); out.push(')');
        }
        StmtKind::Del(e) | StmtKind::Fail(e) | StmtKind::Expr(e) => {
            out.push_str(match stmt.kind { StmtKind::Del(_) => "(del ", StmtKind::Fail(_) => "(fail ", _ => "(expr " });
            dump_expr(e, out); out.push(')');
        }
        StmtKind::Import { name, .. } => { let _ = write!(out, "(import {})", name); }
        StmtKind::Assert { cond, message } => {
            out.push_str("(assert "); dump_expr(cond, out);
            if let Some(e) = message { out.push(' '); dump_expr(e, out); }
            out.push(')');
        }
        StmtKind::Return(e) => {
            out.push_str("(return");
            if let Some(e) = e { out.push(' '); dump_expr(e, out); }
            out.push(')');
        }
        StmtKind::Break => out.push_str("(break)"),
        StmtKind::Continue => out.push_str("(continue)"),
        StmtKind::Pass => out.push_str("(pass)"),
        StmtKind::DrawPotato => out.push_str("(draw potato)"),
        StmtKind::If { arms, otherwise } => {
            out.push_str("(if");
            for arm in arms {
                out.push_str(" (arm "); dump_expr(&arm.cond, out); dump_suite(&arm.body, out); out.push(')');
            }
            if let Some(body) = otherwise { out.push_str(" (else"); dump_suite(body, out); out.push(')'); }
            out.push(')');
        }
        StmtKind::While { cond, body } => { out.push_str("(while "); dump_expr(cond, out); dump_suite(body, out); out.push(')'); }
        StmtKind::For { target, iter, body } => {
            out.push_str("(for "); dump_target(target, out); out.push(' '); dump_expr(iter, out); dump_suite(body, out); out.push(')');
        }
        StmtKind::Fn { name, params, returns, body, .. } => {
            let _ = write!(out, "(fn {} ", name); dump_params(params, out); dump_annotation(returns, out); dump_suite(body, out); out.push(')');
        }
        StmtKind::Test { name, body, .. } => { out.push_str("(test "); dump_str(name, out); dump_suite(body, out); out.push(')'); }
        StmtKind::Record { name, fields, .. } => { let _ = write!(out, "(type {} ", name); dump_params(fields, out); out.push(')'); }
        StmtKind::Error => out.push_str("<error>"),
    }
}
