//! The 1.0 "Russet" syntax tree, kept only so `potato migrate` can read old programs.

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
    Normal,
    Yell,
    Whisper,
    NoNewline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Int,
    Float,
    Text,
    /// `ask ... as number`: keeps asking until it gets a number.
    Number,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Print { args: Vec<Expr>, style: PrintStyle },
    NewVar { name: String, value: Expr },
    Assign { target: Target, value: Expr },
    /// `x += e`, `add e to x`, `subtract e from x`. `AddTo` is the smart "add".
    Compound { target: Target, op: CompoundOp, value: Expr },
    Remove { value: Expr, target: Target },
    If { branches: Vec<(Expr, Vec<Stmt>)>, otherwise: Option<Vec<Stmt>> },
    While { cond: Expr, body: Vec<Stmt> },
    Loop { body: Vec<Stmt> },
    Repeat { times: Expr, body: Vec<Stmt> },
    Count { var: String, from: Expr, to: Expr, step: Option<Expr>, body: Vec<Stmt> },
    ForEach { var: String, iter: Expr, body: Vec<Stmt> },
    Break,
    Continue,
    Return(Option<Expr>),
    /// A function call used as a statement.
    Call(Expr),
    /// `in con x int` (legacy, prints "Enter input: ") or `ask "prompt" into x [as number]`.
    Input { var: String, kind: InputKind, prompt: Option<Expr> },
    Sleep { amount: Expr, ms_per_unit: u64 },
    ClearScreen,
    DrawPotato,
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
    /// Every name that is local to this function (params + things made with `new var` etc.).
    pub locals: Vec<String>,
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
}

/// Walk a block and collect every name it declares (new var, loop variables, inputs).
pub fn declared_names(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        let mut add = |n: &String| {
            if !out.contains(n) {
                out.push(n.clone());
            }
        };
        match &s.kind {
            StmtKind::NewVar { name, .. } => add(name),
            StmtKind::Input { var, .. } => add(var),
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
            StmtKind::While { body, .. } | StmtKind::Loop { body } | StmtKind::Repeat { body, .. } => declared_names(body, out),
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
            StmtKind::Count { body, .. } | StmtKind::ForEach { body, .. } | StmtKind::While { body, .. } | StmtKind::Loop { body } | StmtKind::Repeat { body, .. } => {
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
