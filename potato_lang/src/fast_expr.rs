//! Single-pass direct bytecode compiler for simple single-line expressions.
//!
//! Compiles pure expression-only programs (and `print(<expr>, ...)`) directly from UTF-8 bytes
//! into a `ptl_vm::Program` without invoking `py_dialect`, the Yukon AST/resolver/checker, or
//! HIR construction. Any construct outside the strictly verified subset returns `None` and falls
//! back immediately to the full compiler pipeline, guaranteeing 100% identical diagnostics,
//! static type errors, runtime faults, fuel counts, and receipts.

use crate::py_dialect::Dialect;
use crate::sandbox::SANDBOX_FILE;
use ptl_rt::{Fault, Value};
use ptl_vm::bytecode::{self as bc, Binary, Call, Callee, Compare, Op, Proto, Reg, Span, Unary};
use std::cell::OnceCell;
use std::rc::Rc;

const MAX_FAST_BYTES: usize = 2048;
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
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    Comma,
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

/// Attempt to compile `source` directly to VM bytecode.
/// Returns `None` on anything outside the verified pure-expression subset (including syntax or
/// type errors, which the full compiler reports with full diagnostics).
pub(crate) fn try_compile(
    source: &str,
    _dialect: Dialect,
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

    // Extract the single non-empty, non-comment line (with its 1-based line number).
    let (expr_line_no, expr_line) = single_code_line(source)?;

    // Fast reject: leading indentation (col != 1) doesn't capture in `try_capture_last` and may
    // be an indentation error in Python.
    if expr_line.as_bytes().first().is_some_and(|b| b.is_ascii_whitespace()) {
        return None;
    }

    // Tokenize the single line in one byte pass.
    let toks = lex_line(expr_line, expr_line_no)?;
    if toks.len() <= 1 {
        return None;
    }

    // Check for `print(arg1, arg2, ...)` when `print` is not shadowed by an input.
    let is_print = matches!(toks[0].kind, TokKind::Ident("print"))
        && toks.get(1).is_some_and(|t| t.kind == TokKind::LParen)
        && !input_vals.iter().any(|(n, _, _)| *n == "print");

    let mut globals: Vec<String> = Vec::with_capacity(input_vals.len() + usize::from(!is_print));
    for (n, _, _) in &input_vals {
        globals.push((*n).to_string());
    }
    let result_slot = if is_print {
        globals.iter().position(|n| n == "result")
    } else {
        let slot = globals.len();
        globals.push(RESULT_NAME.to_string());
        Some(slot)
    };

    let stmt_span = Span {
        line: expr_line_no,
        col: 1,
        end_line: expr_line_no,
        end_col: expr_line.len() as u32 + 1,
    };

    let mut em = Emitter {
        toks: &toks,
        i: 0,
        depth: 0,
        inputs: &input_vals,
        next_reg: 0,
        proto: Proto {
            name: "<module>".into(),
            file: SANDBOX_FILE.into(),
            source: source.to_string(),
            definition: Span::default(),
            globals: globals
                .iter()
                .enumerate()
                .map(|(idx, n)| (n.clone(), idx as u32))
                .collect(),
            ..Proto::default()
        },
        stmt_span,
    };

    // Initialize input globals if any.
    for (slot, (_, val, _)) in input_vals.iter().enumerate() {
        let r = em.emit_const(val.clone(), Span::default());
        em.emit(Op::GlobalSet(slot as u32, r), Span::default());
    }

    if is_print {
        // Parse `print(e1, e2, ...)`
        let call_span = toks[0].span();
        em.i = 2; // skip `print` and `(`
        let mut arg_regs: Vec<(Reg, bool)> = Vec::new();
        if em.peek().kind != TokKind::RParen {
            loop {
                // Reject keyword arguments like `end=...` (fall back to full compiler).
                if matches!(em.peek().kind, TokKind::Ident(_))
                    && em.toks.get(em.i + 1).is_some_and(|t| matches!(t.kind, TokKind::Ident(_)))
                {
                    return None;
                }
                let (r, _) = em.parse_expr(0)?;
                arg_regs.push((r, false));
                if em.peek().kind == TokKind::Comma {
                    em.i += 1;
                    if em.peek().kind == TokKind::RParen {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        if em.peek().kind != TokKind::RParen {
            return None;
        }
        em.i += 1;
        if em.peek().kind != TokKind::Eof {
            return None;
        }
        let dst = em.alloc_reg();
        let call_idx = em.proto.calls.len() as u32;
        em.proto.calls.push(Call {
            callee: Callee::Builtin("print".into()),
            args: arg_regs,
            kwargs: Vec::new(),
            dst,
        });
        em.emit(Op::Call(call_idx), call_span);
    } else {
        let (r, _) = em.parse_expr(0)?;
        if em.peek().kind != TokKind::Eof {
            return None;
        }
        em.emit(Op::GlobalSet(result_slot.unwrap() as u32, r), stmt_span);
    }

    let ret_r = em.emit_const(Value::None, stmt_span);
    em.emit(Op::Return(ret_r), stmt_span);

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
        capture: !is_print,
        result_slot,
    })
}

/// Find the single non-blank, non-comment line in `source`. Returns `None` if there are 0 or >1
/// code lines (or any header directive like `# edition`).
fn single_code_line(source: &str) -> Option<(u32, &str)> {
    let mut found: Option<(u32, &str)> = None;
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
        if found.is_some() {
            return None;
        }
        found = Some((idx as u32 + 1, line));
    }
    found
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

fn lex_line<'a>(line: &'a str, line_no: u32) -> Option<Vec<Tok<'a>>> {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0usize;
    let mut out = Vec::with_capacity(16);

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
                i += 1;
                if i < n && b[i] == b'=' {
                    return None;
                }
                TokKind::Plus
            }
            b'-' => {
                i += 1;
                if i < n && (b[i] == b'=' || b[i] == b'>') {
                    return None;
                }
                TokKind::Minus
            }
            b'*' => {
                if i + 1 < n && b[i + 1] == b'*' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::DStar
                } else {
                    i += 1;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::Star
                }
            }
            b'/' => {
                if i + 1 < n && b[i + 1] == b'/' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::DSlash
                } else {
                    i += 1;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::Slash
                }
            }
            b'%' => {
                i += 1;
                if i < n && b[i] == b'=' {
                    return None;
                }
                TokKind::Percent
            }
            b'&' => {
                i += 1;
                if i < n && (b[i] == b'=' || b[i] == b'&') {
                    return None;
                }
                TokKind::Amp
            }
            b'|' => {
                i += 1;
                if i < n && (b[i] == b'=' || b[i] == b'|') {
                    return None;
                }
                TokKind::Pipe
            }
            b'^' => {
                i += 1;
                if i < n && b[i] == b'=' {
                    return None;
                }
                TokKind::Caret
            }
            b'~' => {
                i += 1;
                TokKind::Tilde
            }
            b'<' => {
                if i + 1 < n && b[i + 1] == b'<' {
                    i += 2;
                    if i < n && b[i] == b'=' {
                        return None;
                    }
                    TokKind::Shl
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
                        return None;
                    }
                    TokKind::Shr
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
                    return None;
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
    Some(out)
}

struct Emitter<'a> {
    toks: &'a [Tok<'a>],
    i: usize,
    depth: u32,
    inputs: &'a [(&'a str, Value, FastTy)],
    next_reg: Reg,
    proto: Proto,
    stmt_span: Span,
}

impl<'a> Emitter<'a> {
    #[inline]
    fn peek(&self) -> Tok<'a> {
        self.toks[self.i]
    }

    #[inline]
    fn alloc_reg(&mut self) -> Reg {
        let r = self.next_reg;
        self.next_reg += 1;
        self.proto.nregs = self.proto.nregs.max(self.next_reg as usize);
        r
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
    fn emit_const(&mut self, v: Value, span: Span) -> Reg {
        let r = self.alloc_reg();
        let k = self.proto.constants.len() as u32;
        self.proto.constants.push(v);
        self.emit(Op::Const(r, k), span);
        r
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
                let dst = self.alloc_reg();
                self.emit(Op::Move(dst, lhs.0), tok.span());
                let jmp = self.emit(Op::Branch(dst, true, 0), tok.span());
                let rhs = self.parse_expr(3)?;
                if rhs.1 != FastTy::Bool {
                    return None;
                }
                self.emit(Op::Move(dst, rhs.0), tok.span());
                let target = self.proto.code.len() as u32;
                self.proto.code[jmp].patch(target);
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
                let dst = self.alloc_reg();
                self.emit(Op::Move(dst, lhs.0), tok.span());
                let jmp = self.emit(Op::Branch(dst, false, 0), tok.span());
                let rhs = self.parse_expr(5)?;
                if rhs.1 != FastTy::Bool {
                    return None;
                }
                self.emit(Op::Move(dst, rhs.0), tok.span());
                let target = self.proto.code.len() as u32;
                self.proto.code[jmp].patch(target);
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
                let dst = self.alloc_reg();
                self.emit(Op::Compare(cmp, dst, lhs.0, rhs.0), tok.span());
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
                && self
                    .toks
                    .get(self.i + 1)
                    .is_some_and(|t| matches!(t.kind, TokKind::Eof | TokKind::RParen | TokKind::Comma));
            let rhs = self.parse_expr(r_bp)?;
            let out_ty = check_binary(bin, lhs.1, rhs.1, rhs_nonneg_int_lit)?;
            let dst = self.alloc_reg();
            self.emit(Op::Binary(bin, dst, lhs.0, rhs.0), tok.span());
            lhs = (dst, out_ty);
        }

        Some(lhs)
    }

    fn parse_prefix(&mut self) -> Option<(Reg, FastTy)> {
        let tok = self.peek();
        match tok.kind {
            TokKind::Int(v) => {
                self.i += 1;
                Some((self.emit_const(Value::Int(v), tok.span()), FastTy::Int))
            }
            TokKind::Float(v) => {
                self.i += 1;
                Some((self.emit_const(Value::Float(v), tok.span()), FastTy::Float))
            }
            TokKind::Str(s) => {
                self.i += 1;
                Some((self.emit_const(Value::str(s), tok.span()), FastTy::Str))
            }
            TokKind::Ident("True") => {
                self.i += 1;
                Some((self.emit_const(Value::Bool(true), tok.span()), FastTy::Bool))
            }
            TokKind::Ident("False") => {
                self.i += 1;
                Some((self.emit_const(Value::Bool(false), tok.span()), FastTy::Bool))
            }
            TokKind::Ident("None") => {
                self.i += 1;
                Some((self.emit_const(Value::None, tok.span()), FastTy::None))
            }
            TokKind::Ident("not") => {
                self.i += 1;
                let (r, ty) = self.parse_expr(6)?;
                if ty != FastTy::Bool {
                    return None;
                }
                let dst = self.alloc_reg();
                self.emit(Op::Unary(Unary::Not, dst, r), tok.span());
                Some((dst, FastTy::Bool))
            }
            TokKind::Ident(name) => {
                // Reject keywords and unknown names (fall back to full compiler).
                let pos = self.inputs.iter().position(|(n, _, _)| *n == name)?;
                self.i += 1;
                let dst = self.alloc_reg();
                self.emit(Op::GlobalGet(dst, pos as u32), tok.span());
                Some((dst, self.inputs[pos].2))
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
                let dst = self.alloc_reg();
                self.emit(Op::Unary(op, dst, r), tok.span());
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
