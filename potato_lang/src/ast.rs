//! The shape of a PotatoLang program after parsing.

use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub line: usize,
    pub col: usize,
    pub len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    In,
    NotIn,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::Pow => "^",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::Le => "<=",
            BinOp::Ge => ">=",
            BinOp::In => "in",
            BinOp::NotIn => "not in",
        }
    }
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Text(String),
    Bool(bool),
    Nothing,
    List(Vec<Expr>),
    Var(String),
    /// Text interpolation: every part is turned into text and joined.
    Interp(Vec<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
}

/// Something you can assign to: `x` or `x[1][2]`.
#[derive(Debug, Clone)]
pub struct Target {
    pub name: String,
    pub indexes: Vec<Expr>,
    pub col: usize,
    pub len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintStyle {
    /// `say`: the values, a space between each, then a newline.
    Normal,
    /// `write`: the same, without the newline.
    NoNewline,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: usize,
    /// 1-based column of the statement's first token.
    pub col: usize,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Print { args: Vec<Expr>, style: PrintStyle },
    /// `let name = value` (mutable: false) or `var name = value` (mutable: true).
    NewVar { name: String, value: Expr, mutable: bool },
    Assign { target: Target, value: Expr },
    /// `x += e` (on a list: append), `x -= e`, `x *= e`, `x /= e`.
    Compound { target: Target, op: CompoundOp, value: Expr },
    /// `remove(xs, v)`: take the first `v` out of the list.
    Remove { value: Expr, target: Target },
    If { branches: Vec<(Expr, Vec<Stmt>)>, otherwise: Option<Vec<Stmt>> },
    While { cond: Expr, body: Vec<Stmt> },
    /// `repeat n`.
    Repeat { times: Expr, body: Vec<Stmt> },
    /// `for var in from..to`: whole numbers from `from` up to, not including, `to`.
    Count { var: String, from: Expr, to: Expr, body: Vec<Stmt> },
    /// `for var in xs`: every item of a list, or every character of text.
    ForEach { var: String, iter: Expr, body: Vec<Stmt> },
    Break,
    Continue,
    Return(Option<Expr>),
    /// A function call used as a statement.
    Call(Expr),
    /// `assert cond`. `src` is the condition as written, for the message.
    Assert { cond: Expr, src: String },
    /// `sleep(ms)`.
    Sleep { amount: Expr },
    /// `clear()`.
    ClearScreen,
    /// `draw potato`.
    DrawPotato,
    /// `exit()` or `exit(code)`.
    Exit(Option<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompoundOp {
    AddTo,
    Sub,
    Mul,
    Div,
}

#[derive(Debug)]
pub struct FuncDef {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<Stmt>,
    /// Every name that is local to this function (params + things made with `let`/`var`/`for`).
    pub locals: Vec<String>,
    pub line: usize,
}

/// A `test "name"` block. Its body runs like a function with no parameters.
#[derive(Debug)]
pub struct TestDef {
    pub name: String,
    pub func: Rc<FuncDef>,
    pub line: usize,
}

#[derive(Debug, Default)]
pub struct Program {
    pub stmts: Vec<Stmt>,
    /// Functions in the order they were written.
    pub funcs: Vec<Rc<FuncDef>>,
    pub func_map: HashMap<String, Rc<FuncDef>>,
    /// Every name that is (or may become) a global variable, in first-seen order.
    pub globals: Vec<String>,
    /// `test` blocks, in order. Only `potato test` runs them; `run` and the bakers skip them.
    pub tests: Vec<TestDef>,
}

/// Walk a block and collect every name it declares (let, var, loop variables).
pub fn declared_names(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        let mut add = |n: &String| {
            if !out.contains(n) {
                out.push(n.clone());
            }
        };
        match &s.kind {
            StmtKind::NewVar { name, .. } => add(name),
            StmtKind::Count { var, body, .. } | StmtKind::ForEach { var, body, .. } => {
                add(var);
                declared_names(body, out);
            }
            StmtKind::If { branches, otherwise } => {
                for (_, b) in branches {
                    declared_names(b, out);
                }
                if let Some(b) = otherwise {
                    declared_names(b, out);
                }
            }
            StmtKind::While { body, .. } | StmtKind::Repeat { body, .. } => declared_names(body, out),
            _ => {}
        }
    }
}

/// Collect every assignment target name in a block.
pub fn assigned_names(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Assign { target, .. } | StmtKind::Compound { target, .. } | StmtKind::Remove { target, .. } => {
                if !out.contains(&target.name) {
                    out.push(target.name.clone());
                }
            }
            StmtKind::Count { body, .. } | StmtKind::ForEach { body, .. } | StmtKind::While { body, .. } | StmtKind::Repeat { body, .. } => {
                assigned_names(body, out)
            }
            StmtKind::If { branches, otherwise } => {
                for (_, b) in branches {
                    assigned_names(b, out);
                }
                if let Some(b) = otherwise {
                    assigned_names(b, out);
                }
            }
            _ => {}
        }
    }
}
