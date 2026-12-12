//! Single-pass direct bytecode compiler for simple straight-line expressions and multi-statement
//! scripts.
//!
//! Compiles pure expressions, `print(<expr>, ...)`, and straight-line variable bindings/updates
//! (`x = <expr>`, `x += <expr>`, and `let`/`var` in Yukon) directly from UTF-8 bytes into a
//! `ptl_vm::Program` without invoking `py_dialect`, the Yukon AST/resolver/checker, or HIR
//! construction. Any construct outside the strictly verified subset returns `None` and falls
//! back immediately to the full compiler pipeline, guaranteeing 100% identical diagnostics,
//! static type errors, runtime faults, fuel counts, and receipts.

use crate::py_dialect::Dialect;
use crate::sandbox::SANDBOX_FILE;
use ptl_rt::{Fault, Value};
use ptl_vm::bytecode::{self as bc, Binary, Call, Callee, Compare, Op, Proto, Reg, Span, Unary};
use std::cell::OnceCell;
use std::rc::Rc;

const MAX_FAST_BYTES: usize = 2048;
const MAX_FAST_STMTS: usize = 64;
const MAX_REGS: Reg = 512;
const MAX_DEPTH: u32 = 64;
const RESULT_NAME: &str = "__sandbox_result";

/// Compiled fast-expression program ready to execute on `ptl_vm::Vm`.
pub(crate) struct FastProgram {
    pub program: bc::Program,
    pub capture: bool,
    pub result_slot: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FastTy {
    Int,
    Float,
    Bool,
    Str,
    None,
}

#[derive(Clone, Copy, PartialEq)]
enum TokKind<'a> {
    Int(i64),
    Float(f64),
    Str(&'a str),
    Ident(&'a str),
    Plus,
    Minus,
    Star,
    Slash,
    DSlash,
    Percent,
    DStar,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Shl,
    Shr,
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    DSlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    Comma,
    Semi,
    Eof,
}

#[derive(Clone, Copy)]
struct Tok<'a> {
    kind: TokKind<'a>,
    line: u32,
    col: u32,
    end_col: u32,
}

impl Tok<'_> {
    fn span(self) -> Span {
        Span {
            line: self.line,
            col: self.col,
            end_line: self.line,
            end_col: self.end_col,
        }
    }
}

struct Var<'a> {
    name: &'a str,
    reg: Reg,
    ty: FastTy,
    mutable: bool,
}

enum LastStmt {
    None,
    Expr { reg: Reg, span: Span },
    Other { span: Span },
}

/// Attempt to compile `source` directly to VM bytecode.
/// Returns `None` on anything outside the verified straight-line subset (including syntax or
/// type errors, which the full compiler reports with full diagnostics).
pub(crate) fn try_compile(
    source: &str,
    dialect: Dialect,
    inputs: &[(String, String)],
) -> Option<FastProgram> {
    if source.len() > MAX_FAST_BYTES || !source.is_ascii() {
        return None;
    }

    // Parse simple scalar inputs (if any). Complex inputs fall back to the full pipeline.
    let mut input_vals: Vec<(&str, Value, FastTy)> = Vec::with_capacity(inputs.len());
    for (name, lit) in inputs {
        let (v, ty) = parse_scalar_literal(lit)?;
        input_vals.push((name.as_str(), v, ty));
    }

    let mut em = Emitter {
        dialect,
        vars: Vec::with_capacity(input_vals.len() + 4),
        next_reg: 0,
        proto: Proto {
            name: "<module>".into(),
            file: SANDBOX_FILE.into(),
            // `crate::vm::yukon::diagnostic` falls back to the caller's `&str` when empty.
            source: String::new(),
            definition: Span::default(),
            ..Proto::default()
        },
        stmt_span: Span::default(),
    };

    // Initialize input bindings straight into VM registers (immutable like `let` in prelude).
    for (name, val, ty) in &input_vals {
        let r = em.emit_const(val.clone(), Span::default())?;
        em.vars.push(Var {
            name,
            reg: r,
            ty: *ty,
            mutable: false,
        });
    }

    let mut line_toks: Vec<Tok<'_>> = Vec::with_capacity(24);
    let mut stmt_count = 0usize;
    let mut last_stmt = LastStmt::None;

    for (idx, raw) in source.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('#') {
            if trimmed.contains("edition") {
                return None;
            }
            continue;
        }
        // Fast reject: leading indentation (col != 1) doesn't capture in `try_capture_last` and
        // may be an indentation error or block body.
        if line.as_bytes().first().is_some_and(|b| b.is_ascii_whitespace()) {
            return None;
        }

        let line_no = idx as u32 + 1;
        line_toks.clear();
        lex_line(line, line_no, &mut line_toks)?;
        // Only the sentinel Eof token (shouldn't happen after trimmed check, guard anyway).
        if line_toks.len() <= 1 {
            continue;
        }

        // Split the line into one or more statements separated by `;` (Python only).
        let mut s_start = 0usize;
        let last_tok_idx = line_toks.len() - 1; // Eof sentinel
        loop {
            let mut s_end = s_start;
            while s_end < last_tok_idx && line_toks[s_end].kind != TokKind::Semi {
                s_end += 1;
            }
            if s_end < last_tok_idx {
                // Semicolon separator: only allow in Python, and reject trailing `;` or `;;`.
                if dialect != Dialect::Python || s_end == s_start || s_end + 1 == last_tok_idx {
                    return None;
                }
            }
            if s_end == s_start {
                return None;
            }
            stmt_count += 1;
            if stmt_count > MAX_FAST_STMTS {
                return None;
            }

            let stmt_span = Span {
                line: line_no,
                col: line_toks[s_start].col,
                end_line: line_no,
                end_col: line_toks[s_end - 1].end_col,
            };
            // For single-statement lines, match full-line span (`col: 1..line.len()+1`).
            let stmt_span = if s_start == 0 && s_end == last_tok_idx {
                Span {
                    line: line_no,
                    col: 1,
                    end_line: line_no,
                    end_col: line.len() as u32 + 1,
                }
            } else {
                stmt_span
            };

            em.stmt_span = stmt_span;
            let mut parser = Parser {
                em: &mut em,
                toks: &line_toks,
                i: s_start,
                end: s_end,
                depth: 0,
            };
            last_stmt = parser.parse_stmt()?;

            if s_end == last_tok_idx {
                break;
            }
            s_start = s_end + 1;
        }
    }

    if stmt_count == 0 {
        return None;
    }

    let (capture, globals, result_slot, end_span) = match last_stmt {
        LastStmt::None => return None,
        LastStmt::Expr { reg, span } => {
            em.stmt_span = span;
            em.emit(Op::GlobalSet(0, reg), span);
            let name = RESULT_NAME.to_string();
            em.proto.globals.push((name.clone(), 0));
            (true, vec![name], Some(0), span)
        }
        LastStmt::Other { span } => {
            if let Some(v) = em.vars.iter().find(|v| v.name == "result") {
                let reg = v.reg;
                em.stmt_span = span;
                em.emit(Op::GlobalSet(0, reg), span);
                let name = "result".to_string();
                em.proto.globals.push((name.clone(), 0));
                (false, vec![name], Some(0), span)
            } else {
                (false, Vec::new(), None, span)
            }
        }
    };

    em.stmt_span = end_span;
    let ret_r = em.emit_const(Value::None, end_span)?;
    em.emit(Op::Return(ret_r), end_span);

    let proto = Rc::new(em.proto);
    let func = bc::Function {
        name: "<module>".into(),
        file: SANDBOX_FILE.into(),
        code: OnceCell::from(proto),
        compile: Box::new(|| Err(Fault::new("I799", "fast_expr proto already initialized"))),
    };

    Some(FastProgram {
        program: bc::Program {
            functions: vec![func],
            globals,
            entry: 0,
            tests: Vec::new(),
        },
        capture,
        result_slot,
    })
}

fn is_valid_var_name(name: &str) -> bool {
    if name.starts_with("__") {
        return false;
    }
    if matches!(
        name,
        "False"
            | "None"
            | "True"
            | "and"
            | "as"
            | "assert"
            | "async"
            | "await"
            | "break"
            | "case"
            | "class"
            | "const"
            | "continue"
            | "def"
            | "del"
            | "elif"
            | "else"
            | "end"
            | "enum"
            | "except"
            | "exit"
            | "extern"
            | "fail"
            | "false"
            | "finally"
            | "fn"
            | "for"
            | "from"
            | "global"
            | "if"
            | "impl"
            | "import"
            | "in"
            | "inf"
            | "is"
            | "lambda"
            | "let"
            | "match"
            | "module"
            | "mut"
            | "nan"
            | "nonlocal"
            | "not"
            | "null"
            | "or"
            | "par_for"
            | "par_map"
            | "pass"
            | "print"
            | "pub"
            | "raise"
            | "return"
            | "self"
            | "spawn"
            | "struct"
            | "super"
            | "tools"
            | "trait"
            | "true"
            | "try"
            | "type"
            | "use"
            | "var"
            | "while"
            | "with"
            | "yield"
    ) {
        return false;
    }
    ptl_rt::builtins::lookup("", name).is_none() && ptl_rt::builtins::constant(name).is_none()
}

fn parse_scalar_literal(lit: &str) -> Option<(Value, FastTy)> {
    let s = lit.trim();
    match s {
        "None" => Some((Value::None, FastTy::None)),
        "True" => Some((Value::Bool(true), FastTy::Bool)),
        "False" => Some((Value::Bool(false), FastTy::Bool)),
        _ => {
            if let Ok(n) = s.parse::<i64>() {
                return Some((Value::Int(n), FastTy::Int));
            }
            let inner = s.strip_prefix('(').and_then(|t| t.strip_suffix(')')).unwrap_or(s);
            if inner.contains('.') || inner.contains('e') || inner.contains('E') {
                if let Ok(f) = inner.parse::<f64>() {
                    if f.is_finite() {
                        return Some((Value::Float(f), FastTy::Float));
                    }
                }
            }
            None
        }
    }
}

fn lex_line<'a>(line: &'a str, line_no: u32, out: &mut Vec<Tok<'a>>) -> Option<()> {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0usize;

    while i < n {
        let c = b[i];
        if c == b' ' || c == b'\t' {
            i += 1;
            continue;
        }
        if c == b'#' {
            break;
        }
        let start = i;
        let col = start as u32 + 1;
        let kind = match c {
            b'0'..=b'9' => {
                // Reject leading zero like `01` (or `0x`, `0b`, `0o`) -> let full lexer handle.
                if c == b'0'
                    && i + 1 < n
                    && (b[i + 1].is_ascii_alphanumeric() || b[i + 1] == b'_')
                {
                    return None;
                }
                while i < n && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i < n && (b[i] == b'_' || b[i].is_ascii_alphabetic()) {
                    if b[i] != b'e' && b[i] != b'E' {
                        return None;
                    }
                }
                let mut is_float = false;
                if i < n && b[i] == b'.' {
                    is_float = true;
                    i += 1;
                    while i < n && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < n && (b[i] == b'e' || b[i] == b'E') {
                    is_float = true;
                    i += 1;
                    if i < n && (b[i] == b'+' || b[i] == b'-') {
                        i += 1;
                    }
                    let exp_start = i;
                    while i < n && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i == exp_start {
                        return None;
                    }
                }
                if i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    return None;
                }
                let text = &line[start..i];
                if is_float {
                    let f = text.parse::<f64>().ok()?;
                    if !f.is_finite() {
                        return None;
                    }
                    TokKind::Float(f)
                } else {
                    let v = text.parse::<i64>().ok()?;
                    TokKind::Int(v)
                }
            }
            b'"' | b'\'' => {
                // Reject triple quotes and any escapes -> full lexer handles them.
                if i + 2 < n && b[i + 1] == c && b[i + 2] == c {
                    return None;
                }
                let quote = c;
                i += 1;
                let s_start = i;
                while i < n && b[i] != quote {
                    if b[i] == b'\\' {
                        return None;
                    }
                    i += 1;
                }
                if i >= n {
                    return None;
                }
                let text = &line[s_start..i];
                i += 1;
                TokKind::Str(text)
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                i += 1;
                while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                // Reject string prefixes like f"...", r"...", b"...", u"...".
                if i < n && (b[i] == b'"' || b[i] == b'\'') {
                    return None;
                }
                TokKind::Ident(&line[start..i])
            }
            b'+' => {
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::PlusEq
                } else {
                    i += 1;
                    TokKind::Plus
                }
            }
            b'-' => {
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::MinusEq
                } else if i + 1 < n && b[i + 1] == b'>' {
                    return None;
                } else {
                    i += 1;
                    TokKind::Minus
                }
            }
            b'*' => {
                if i + 1 < n && b[i + 1] == b'*' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::DStar
                } else if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::StarEq
                } else {
                    i += 1;
                    TokKind::Star
                }
            }
            b'/' => {
                if i + 1 < n && b[i + 1] == b'/' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        i += 1;
                        TokKind::DSlashEq
                    } else {
                        TokKind::DSlash
                    }
                } else if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::SlashEq
                } else {
                    i += 1;
                    TokKind::Slash
                }
            }
            b'%' => {
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::PercentEq
                } else {
                    i += 1;
                    TokKind::Percent
                }
            }
            b'&' => {
                if i + 1 < n && b[i + 1] == b'&' {
                    return None;
                }
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::AmpEq
                } else {
                    i += 1;
                    TokKind::Amp
                }
            }
            b'|' => {
                if i + 1 < n && b[i + 1] == b'|' {
                    return None;
                }
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::PipeEq
                } else {
                    i += 1;
                    TokKind::Pipe
                }
            }
            b'^' => {
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::CaretEq
                } else {
                    i += 1;
                    TokKind::Caret
                }
            }
            b'~' => {
                i += 1;
                TokKind::Tilde
            }
            b'<' => {
                if i + 1 < n && b[i + 1] == b'<' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        i += 1;
                        TokKind::ShlEq
                    } else {
                        TokKind::Shl
                    }
                } else if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::Le
                } else {
                    i += 1;
                    TokKind::Lt
                }
            }
            b'>' => {
                if i + 1 < n && b[i + 1] == b'>' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        i += 1;
                        TokKind::ShrEq
                    } else {
                        TokKind::Shr
                    }
                } else if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    TokKind::Ge
                } else {
                    i += 1;
                    TokKind::Gt
                }
            }
            b'=' => {
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::EqEq
                } else {
                    i += 1;
                    TokKind::Eq
                }
            }
            b'!' => {
                if i + 1 < n && b[i + 1] == b'=' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::Ne
                } else {
                    return None;
                }
            }
            b'(' => {
                i += 1;
                TokKind::LParen
            }
            b')' => {
                i += 1;
                TokKind::RParen
            }
            b',' => {
                i += 1;
                TokKind::Comma
            }
            b';' => {
                i += 1;
                TokKind::Semi
            }
            _ => return None,
        };
        out.push(Tok {
            kind,
            line: line_no,
            col,
            end_col: i as u32 + 1,
        });
    }

    out.push(Tok {
        kind: TokKind::Eof,
        line: line_no,
        col: n as u32 + 1,
        end_col: n as u32 + 1,
    });
    Some(())
}

struct Emitter<'a> {
    dialect: Dialect,
    vars: Vec<Var<'a>>,
    next_reg: Reg,
    proto: Proto,
    stmt_span: Span,
}

impl<'a> Emitter<'a> {
    #[inline]
    fn alloc_reg(&mut self) -> Option<Reg> {
        if self.next_reg >= MAX_REGS {
            return None;
        }
        let r = self.next_reg;
        self.next_reg += 1;
        self.proto.nregs = self.proto.nregs.max(self.next_reg as usize);
        Some(r)
    }

    #[inline]
    fn emit(&mut self, op: Op, span: Span) -> usize {
        let idx = self.proto.code.len();
        self.proto.code.push(op);
        self.proto.spans.push(span);
        self.proto.statement_spans.push(self.stmt_span);
        idx
    }

    #[inline]
    fn emit_const(&mut self, v: Value, span: Span) -> Option<Reg> {
        let r = self.alloc_reg()?;
        let k = self.proto.constants.len() as u32;
        self.proto.constants.push(v);
        self.emit(Op::Const(r, k), span);
        Some(r)
    }
}

struct Parser<'a, 't, 'e> {
    em: &'e mut Emitter<'a>,
    toks: &'t [Tok<'a>],
    i: usize,
    end: usize,
    depth: u32,
}

impl<'a, 't, 'e> Parser<'a, 't, 'e> {
    #[inline]
    fn at_end(&self) -> bool {
        self.i >= self.end
    }

    #[inline]
    fn peek(&self) -> Tok<'a> {
        if self.i < self.end {
            self.toks[self.i]
        } else {
            // Return the Eof sentinel at the end of `self.toks`.
            self.toks[self.toks.len() - 1]
        }
    }

    #[inline]
    fn peek_at(&self, offset: usize) -> Option<Tok<'a>> {
        let idx = self.i + offset;
        (idx < self.end).then(|| self.toks[idx])
    }

    fn parse_stmt(&mut self) -> Option<LastStmt> {
        let t0 = self.peek();
        let t1 = self.peek_at(1);
        let t2 = self.peek_at(2);

        // Case A (Yukon only): `let ident = <expr>` or `var ident = <expr>`.
        if self.em.dialect == Dialect::Yukon {
            if let (
                TokKind::Ident(kw @ ("let" | "var")),
                Some(Tok { kind: TokKind::Ident(name), .. }),
                Some(Tok { kind: TokKind::Eq, .. }),
            ) = (t0.kind, t1, t2)
            {
                if !is_valid_var_name(name) || self.em.vars.iter().any(|v| v.name == name) {
                    return None;
                }
                self.i += 3;
                let (reg, ty) = self.parse_expr(0)?;
                if !self.at_end() {
                    return None;
                }
                self.em.vars.push(Var {
                    name,
                    reg,
                    ty,
                    mutable: kw == "var",
                });
                return Some(LastStmt::Other { span: self.em.stmt_span });
            }
        }

        // Case B: `ident = <expr>`.
        if let (TokKind::Ident(name), Some(Tok { kind: TokKind::Eq, .. })) = (t0.kind, t1) {
            if !is_valid_var_name(name) {
                return None;
            }
            self.i += 2;
            // Parse RHS before inserting `name` so `x = x + 1` on undeclared `x` falls back.
            let (reg, ty) = self.parse_expr(0)?;
            if !self.at_end() {
                return None;
            }
            if let Some(v) = self.em.vars.iter_mut().find(|v| v.name == name) {
                if !v.mutable || v.ty != ty {
                    return None;
                }
                v.reg = reg;
            } else {
                // Only Python introduces a new variable via bare `ident = expr`.
                if self.em.dialect != Dialect::Python {
                    return None;
                }
                self.em.vars.push(Var {
                    name,
                    reg,
                    ty,
                    mutable: true,
                });
            }
            return Some(LastStmt::Other { span: self.em.stmt_span });
        }

        // Case C: `ident <augop> <expr>`.
        if let (TokKind::Ident(name), Some(op_tok)) = (t0.kind, t1) {
            if let Some(bin) = match op_tok.kind {
                TokKind::PlusEq => Some(Binary::Add),
                TokKind::MinusEq => Some(Binary::Sub),
                TokKind::StarEq => Some(Binary::Mul),
                TokKind::SlashEq => Some(Binary::Div),
                TokKind::DSlashEq => Some(Binary::FloorDiv),
                TokKind::PercentEq => Some(Binary::Mod),
                TokKind::AmpEq => Some(Binary::BitAnd),
                TokKind::PipeEq => Some(Binary::BitOr),
                TokKind::CaretEq => Some(Binary::BitXor),
                TokKind::ShlEq => Some(Binary::Shl),
                TokKind::ShrEq => Some(Binary::Shr),
                _ => None,
            } {
                let pos = self.em.vars.iter().position(|v| v.name == name)?;
                if !self.em.vars[pos].mutable {
                    return None;
                }
                let lhs_reg = self.em.vars[pos].reg;
                let lhs_ty = self.em.vars[pos].ty;
                self.i += 2;
                let (rhs_reg, rhs_ty) = self.parse_expr(0)?;
                if !self.at_end() {
                    return None;
                }
                let out_ty = check_binary(bin, lhs_ty, rhs_ty, false)?;
                if out_ty != lhs_ty {
                    return None;
                }
                let dst = self.em.alloc_reg()?;
                self.em.emit(Op::Binary(bin, dst, lhs_reg, rhs_reg), op_tok.span());
                self.em.vars[pos].reg = dst;
                return Some(LastStmt::Other { span: self.em.stmt_span });
            }
        }

        // Case D: `print(e1, e2, ...)` when `print` is not shadowed.
        if matches!(t0.kind, TokKind::Ident("print"))
            && t1.is_some_and(|t| t.kind == TokKind::LParen)
            && !self.em.vars.iter().any(|v| v.name == "print")
        {
            let call_span = t0.span();
            self.i += 2; // skip `print` and `(`
            let mut arg_regs: Vec<(Reg, bool)> = Vec::new();
            if self.peek().kind != TokKind::RParen {
                loop {
                    // Reject keyword arguments like `end=...` or `sep=...`.
                    if matches!(self.peek().kind, TokKind::Ident(_))
                        && self.peek_at(1).is_some_and(|t| t.kind == TokKind::Eq)
                    {
                        return None;
                    }
                    let (r, _) = self.parse_expr(0)?;
                    arg_regs.push((r, false));
                    if self.peek().kind == TokKind::Comma {
                        self.i += 1;
                        if self.peek().kind == TokKind::RParen {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            if self.peek().kind != TokKind::RParen {
                return None;
            }
            self.i += 1;
            if !self.at_end() {
                return None;
            }
            let dst = self.em.alloc_reg()?;
            let call_idx = self.em.proto.calls.len() as u32;
            self.em.proto.calls.push(Call {
                callee: Callee::Builtin("print".into()),
                args: arg_regs,
                kwargs: Vec::new(),
                dst,
            });
            self.em.emit(Op::Call(call_idx), call_span);
            return Some(LastStmt::Other { span: self.em.stmt_span });
        }

        // Case E: pure expression statement.
        let (reg, _) = self.parse_expr(0)?;
        if !self.at_end() {
            return None;
        }
        Some(LastStmt::Expr {
            reg,
            span: self.em.stmt_span,
        })
    }

    /// Pratt expression parser matching Python / Yukon precedence:
    /// 1: or
    /// 2: and
    /// 3: not (prefix)
    /// 4: == != < <= > >= (non-chained only; chained falls back)
    /// 5: |
    /// 6: ^
    /// 7: &
    /// 8: << >>
    /// 9: + -
    /// 10: * / // %
    /// 11: unary + - ~
    /// 12: ** (right-assoc; binds tighter than unary on left)
    fn parse_expr(&mut self, min_bp: u8) -> Option<(Reg, FastTy)> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let res = self.parse_expr_inner(min_bp);
        self.depth -= 1;
        res
    }

    fn parse_expr_inner(&mut self, min_bp: u8) -> Option<(Reg, FastTy)> {
        let mut lhs = self.parse_prefix()?;

        loop {
            let tok = self.peek();
            // Short-circuit boolean operators (strictly Bool operands only).
            if matches!(tok.kind, TokKind::Ident("or")) {
                if 2 < min_bp {
                    break;
                }
                if lhs.1 != FastTy::Bool {
                    return None;
                }
                self.i += 1;
                let dst = self.em.alloc_reg()?;
                self.em.emit(Op::Move(dst, lhs.0), tok.span());
                let jmp = self.em.emit(Op::Branch(dst, true, 0), tok.span());
                let rhs = self.parse_expr(3)?;
                if rhs.1 != FastTy::Bool {
                    return None;
                }
                self.em.emit(Op::Move(dst, rhs.0), tok.span());
                let target = self.em.proto.code.len() as u32;
                self.em.proto.code[jmp].patch(target);
                lhs = (dst, FastTy::Bool);
                continue;
            }
            if matches!(tok.kind, TokKind::Ident("and")) {
                if 4 < min_bp {
                    break;
                }
                if lhs.1 != FastTy::Bool {
                    return None;
                }
                self.i += 1;
                let dst = self.em.alloc_reg()?;
                self.em.emit(Op::Move(dst, lhs.0), tok.span());
                let jmp = self.em.emit(Op::Branch(dst, false, 0), tok.span());
                let rhs = self.parse_expr(5)?;
                if rhs.1 != FastTy::Bool {
                    return None;
                }
                self.em.emit(Op::Move(dst, rhs.0), tok.span());
                let target = self.em.proto.code.len() as u32;
                self.em.proto.code[jmp].patch(target);
                lhs = (dst, FastTy::Bool);
                continue;
            }

            // Comparison operators (non-chained only).
            if let Some(cmp) = match tok.kind {
                TokKind::EqEq => Some(Compare::Eq),
                TokKind::Ne => Some(Compare::Ne),
                TokKind::Lt => Some(Compare::Lt),
                TokKind::Le => Some(Compare::Le),
                TokKind::Gt => Some(Compare::Gt),
                TokKind::Ge => Some(Compare::Ge),
                _ => None,
            } {
                if 8 < min_bp {
                    break;
                }
                self.i += 1;
                let rhs = self.parse_expr(9)?;
                // Reject chained comparisons like `1 < 2 < 3` (fall back to full compiler).
                if matches!(
                    self.peek().kind,
                    TokKind::EqEq
                        | TokKind::Ne
                        | TokKind::Lt
                        | TokKind::Le
                        | TokKind::Gt
                        | TokKind::Ge
                ) || matches!(self.peek().kind, TokKind::Ident("in" | "is" | "not"))
                {
                    return None;
                }
                let ok = match (lhs.1, rhs.1) {
                    (FastTy::Int | FastTy::Float, FastTy::Int | FastTy::Float) => true,
                    (FastTy::Str, FastTy::Str) => true,
                    (FastTy::Bool, FastTy::Bool) | (FastTy::None, FastTy::None) => {
                        matches!(cmp, Compare::Eq | Compare::Ne)
                    }
                    _ => false,
                };
                if !ok {
                    return None;
                }
                let dst = self.em.alloc_reg()?;
                self.em.emit(Op::Compare(cmp, dst, lhs.0, rhs.0), tok.span());
                lhs = (dst, FastTy::Bool);
                continue;
            }

            // Binary arithmetic and bitwise operators.
            let (l_bp, r_bp, bin) = match tok.kind {
                TokKind::Pipe => (10, 11, Binary::BitOr),
                TokKind::Caret => (12, 13, Binary::BitXor),
                TokKind::Amp => (14, 15, Binary::BitAnd),
                TokKind::Shl => (16, 17, Binary::Shl),
                TokKind::Shr => (16, 17, Binary::Shr),
                TokKind::Plus => (18, 19, Binary::Add),
                TokKind::Minus => (18, 19, Binary::Sub),
                TokKind::Star => (20, 21, Binary::Mul),
                TokKind::Slash => (20, 21, Binary::Div),
                TokKind::DSlash => (20, 21, Binary::FloorDiv),
                TokKind::Percent => (20, 21, Binary::Mod),
                TokKind::DStar => (25, 24, Binary::Pow), // right-associative, binds tighter than unary (22)
                _ => break,
            };
            if l_bp < min_bp {
                break;
            }
            self.i += 1;
            // Remember if RHS is a non-negative integer literal for `Int ** Int`.
            let rhs_nonneg_int_lit = matches!(self.peek().kind, TokKind::Int(v) if v >= 0)
                && match self.peek_at(1) {
                    None => true,
                    Some(t) => matches!(t.kind, TokKind::Eof | TokKind::RParen | TokKind::Comma | TokKind::Semi),
                };
            let rhs = self.parse_expr(r_bp)?;
            let out_ty = check_binary(bin, lhs.1, rhs.1, rhs_nonneg_int_lit)?;
            let dst = self.em.alloc_reg()?;
            self.em.emit(Op::Binary(bin, dst, lhs.0, rhs.0), tok.span());
            lhs = (dst, out_ty);
        }

        Some(lhs)
    }

    fn parse_prefix(&mut self) -> Option<(Reg, FastTy)> {
        let tok = self.peek();
        match tok.kind {
            TokKind::Int(v) => {
                self.i += 1;
                Some((self.em.emit_const(Value::Int(v), tok.span())?, FastTy::Int))
            }
            TokKind::Float(v) => {
                self.i += 1;
                Some((self.em.emit_const(Value::Float(v), tok.span())?, FastTy::Float))
            }
            TokKind::Str(s) => {
                self.i += 1;
                Some((self.em.emit_const(Value::str(s), tok.span())?, FastTy::Str))
            }
            TokKind::Ident("True") => {
                self.i += 1;
                Some((self.em.emit_const(Value::Bool(true), tok.span())?, FastTy::Bool))
            }
            TokKind::Ident("False") => {
                self.i += 1;
                Some((self.em.emit_const(Value::Bool(false), tok.span())?, FastTy::Bool))
            }
            TokKind::Ident("None") => {
                self.i += 1;
                Some((self.em.emit_const(Value::None, tok.span())?, FastTy::None))
            }
            TokKind::Ident("not") => {
                self.i += 1;
                let (r, ty) = self.parse_expr(6)?;
                if ty != FastTy::Bool {
                    return None;
                }
                let dst = self.em.alloc_reg()?;
                self.em.emit(Op::Unary(Unary::Not, dst, r), tok.span());
                Some((dst, FastTy::Bool))
            }
            TokKind::Ident(name) => {
                // Reject keywords and unknown names (fall back to full compiler).
                let pos = self.em.vars.iter().position(|v| v.name == name)?;
                self.i += 1;
                Some((self.em.vars[pos].reg, self.em.vars[pos].ty))
            }
            TokKind::Minus | TokKind::Plus | TokKind::Tilde => {
                self.i += 1;
                // Unary precedence 22 < DStar (25), so `-2 ** 2 == -(2 ** 2)`.
                let (r, ty) = self.parse_expr(22)?;
                let (op, out_ty) = match (tok.kind, ty) {
                    (TokKind::Minus, FastTy::Int) => (Unary::Neg, FastTy::Int),
                    (TokKind::Minus, FastTy::Float) => (Unary::Neg, FastTy::Float),
                    (TokKind::Plus, FastTy::Int) => (Unary::Pos, FastTy::Int),
                    (TokKind::Plus, FastTy::Float) => (Unary::Pos, FastTy::Float),
                    (TokKind::Tilde, FastTy::Int) => (Unary::Invert, FastTy::Int),
                    _ => return None,
                };
                let dst = self.em.alloc_reg()?;
                self.em.emit(Op::Unary(op, dst, r), tok.span());
                Some((dst, out_ty))
            }
            TokKind::LParen => {
                self.i += 1;
                if self.peek().kind == TokKind::RParen {
                    return None; // empty tuple `()`
                }
                let inner = self.parse_expr(0)?;
                if self.peek().kind != TokKind::RParen {
                    return None; // tuple `(a, b)` or syntax error
                }
                self.i += 1;
                Some(inner)
            }
            _ => None,
        }
    }
}

fn check_binary(op: Binary, a: FastTy, b: FastTy, rhs_nonneg_int: bool) -> Option<FastTy> {
    match op {
        Binary::Add => match (a, b) {
            (FastTy::Int, FastTy::Int) => Some(FastTy::Int),
            (FastTy::Float, FastTy::Float)
            | (FastTy::Int, FastTy::Float)
            | (FastTy::Float, FastTy::Int) => Some(FastTy::Float),
            (FastTy::Str, FastTy::Str) => Some(FastTy::Str),
            _ => None,
        },
        Binary::Sub | Binary::Mul | Binary::FloorDiv | Binary::Mod => match (a, b) {
            (FastTy::Int, FastTy::Int) => Some(FastTy::Int),
            (FastTy::Float, FastTy::Float)
            | (FastTy::Int, FastTy::Float)
            | (FastTy::Float, FastTy::Int) => Some(FastTy::Float),
            _ => None,
        },
        Binary::Div => match (a, b) {
            (FastTy::Int | FastTy::Float, FastTy::Int | FastTy::Float) => Some(FastTy::Float),
            _ => None,
        },
        Binary::Pow => match (a, b) {
            (FastTy::Int, FastTy::Int) if rhs_nonneg_int => Some(FastTy::Int),
            (FastTy::Float, FastTy::Float)
            | (FastTy::Int, FastTy::Float)
            | (FastTy::Float, FastTy::Int) => Some(FastTy::Float),
            _ => None,
        },
        Binary::BitAnd | Binary::BitOr | Binary::BitXor | Binary::Shl | Binary::Shr => {
            if a == FastTy::Int && b == FastTy::Int {
                Some(FastTy::Int)
            } else {
                None
            }
        }
        Binary::MatMul => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::{Sandbox, SandboxPolicy};

    #[test]
    fn fast_multi_stmt_matches_full_compiler() {
        let py_cases = [
            "1 + 2 * 3",
            "x = 42\ny = x * 3 + 1\ny",
            "x = 10\nx += 5\ny = x * 2\ny -= 3\ny",
            "x = 5; y = x * 4 + 2; y",
            "a = 2.0\na /= 4\na + 0.5",
            "a = 15\na //= 4\na %= 3\na",
            "b = 7\nb &= 3\nb |= 8\nb ^= 1\nb <<= 2\nb >>= 1\nb",
            "x = 10\ny = x\nx = 20\ny",
            "x = 3\nprint('hi', x)\nx * 10",
            "result = 10\nresult += 5",
            "result = 10\nprint(result)",
            "# comment\nx = 7\n# another\ny = x ** 2\ny\n",
            "flag = True and not False\nflag or False",
            "s = 'hello' + ' ' + 'world'\ns == 'hello world'",
        ];
        for src in py_cases {
            assert!(try_compile(src, Dialect::Python, &[]).is_some(), "expected fast_expr hit: {src:?}");
            let r_fast = Sandbox::strict_python().eval(src);
            assert!(r_fast.ok, "{src:?}: {}", r_fast.to_json());
            // Compare against full compiler (worker path via start_session never uses fast_expr).
            let mut sb = Sandbox::strict_python();
            let mut session = sb.start_session(src).unwrap_or_else(|e| panic!("{src:?}: {}", e.to_json()));
            let crate::sandbox::SessionStep::Completed(r_full) = session.step() else { panic!() };
            assert_eq!(r_fast.ok, r_full.ok, "{src:?}");
            assert_eq!(r_fast.result_json, r_full.result_json, "{src:?}");
            assert_eq!(r_fast.stdout, r_full.stdout, "{src:?}");
            assert_eq!(r_fast.fuel_used, r_full.fuel_used, "{src:?}");
        }

        let yukon_cases = [
            "let x = 42\nlet y = x * 3 + 1\ny",
            "var x = 10\nx += 5\nlet y = x * 2\ny",
            "var result = 7\nresult *= 6",
        ];
        for src in yukon_cases {
            assert!(try_compile(src, Dialect::Yukon, &[]).is_some(), "expected fast_expr hit: {src:?}");
            let r_fast = Sandbox::strict().eval(src);
            assert!(r_fast.ok, "{src:?}: {}", r_fast.to_json());
            let mut sb = Sandbox::strict();
            let mut session = sb.start_session(src).unwrap_or_else(|e| panic!("{src:?}: {}", e.to_json()));
            let crate::sandbox::SessionStep::Completed(r_full) = session.step() else { panic!() };
            assert_eq!(r_fast.result_json, r_full.result_json, "{src:?}");
            assert_eq!(r_fast.stdout, r_full.stdout, "{src:?}");
            assert_eq!(r_fast.fuel_used, r_full.fuel_used, "{src:?}");
        }
    }

    #[test]
    fn fast_multi_stmt_rejects_unsafe_or_invalid_constructs() {
        let py_reject = [
            "x = x + 1",
            "x = 1\nx = 'str'",
            "x = 1\nx /= 2",
            "x = 1\nx += 'a'",
            "let x = 1\nx",
            "var x = 1\nx",
            "if = 1",
            "def f():\n    return 1\nf()",
            "a = b = 1",
            "a, b = 1, 2",
            "print(1, end='')",
            "x = 1;",
            "sum = 1\nsum",
            "__x = 1\n__x",
            "x = [1, 2]\nx[0]",
            "  x = 1",
            "1 < 2 < 3",
            "1 or 2",
        ];
        for src in py_reject {
            assert!(try_compile(src, Dialect::Python, &[]).is_none(), "expected fallback: {src:?}");
        }

        let yukon_reject = [
            "x = 1\nx",
            "let x = 1\nx = 2\nx",
            "let x = 1\nx += 2\nx",
            "let x = 1\nlet x = 2\nx",
            "let x = 1; x",
        ];
        for src in yukon_reject {
            assert!(try_compile(src, Dialect::Yukon, &[]).is_none(), "expected fallback: {src:?}");
        }

        // Reassigning an input must fall back.
        let inputs = vec![("n".to_string(), "10".to_string())];
        assert!(try_compile("n = 20\nn", Dialect::Python, &inputs).is_none());
        assert!(try_compile("n += 1\nn", Dialect::Python, &inputs).is_none());
        assert!(try_compile("y = n * 2\ny", Dialect::Python, &inputs).is_some());

        // Runtime fault line parity on multi-statement fast path.
        let div_src = "x = 10\ny = x / 0\ny";
        assert!(try_compile(div_src, Dialect::Python, &[]).is_some());
        let r_fast = Sandbox::new(SandboxPolicy::strict_python()).eval(div_src);
        assert!(!r_fast.ok);
        let err = r_fast.error.as_ref().unwrap();
        assert_eq!(err.code, "R201");
        assert_eq!(err.line, 2);
    }
}
