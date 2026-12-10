//! The Yukon expression parser (work package F3; F4 adds statements and blocks on top).
//!
//! Precedence is Python's, loosest first (DESIGN-YUKON §2.4):
//!
//! | Level | Forms |
//! |---|---|
//! | 1 | `lambda` |
//! | 2 | `a if c else b` (right-assoc) |
//! | 3 | `or` |
//! | 4 | `and` |
//! | 5 | `not x` |
//! | 6 | `in`, `not in`, `is`, `is not`, `<`, `<=`, `>`, `>=`, `!=`, `==` (chained) |
//! | 7 | `\|` |
//! | 8 | `^` (xor) |
//! | 9 | `&` |
//! | 10 | `<<`, `>>` |
//! | 11 | `+`, `-` |
//! | 12 | `*`, `@`, `/`, `//`, `%` |
//! | 13 | unary `+x`, `-x`, `~x` |
//! | 14 | `**` (right-assoc; binds tighter than a unary on its left: `-2 ** 2 == -4`) |
//! | 15 | `x[i]`, `x(...)`, `x.name` |
//!
//! Foreign spellings with one meaning are parsed and flagged: `&&`, `||`, `!x` (W522, machine
//! fix) and `===`, `!==` (E112, machine fix). On any other problem the parser reports one
//! diagnostic and gives up on the expression (`Err(Stop)`); the caller (F4) skips to the next
//! line, so one slip gives one diagnostic.

use super::ast::*;
use super::lexer::{attach_source, lex, FTokPart, Kw, Op, Tok, Token};
use crate::error::diag::{App, Diag, Fix, Span};

#[path = "statements.rs"]
mod statements;
pub use statements::{parse_program, parse_program_unverified};

/// The parser gave up on the current expression; a diagnostic was already reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stop;

pub type PResult<T> = Result<T, Stop>;

/// Deepest nesting of expressions (brackets, unary chains, `**` chains) before E100.
pub const MAX_DEPTH: u32 = 100;

/// Parse `src` as one expression (or a bare tuple `a, b`). Returns the tree when it parsed and
/// every diagnostic (warnings too) in source order. Every fix in the result was applied to a
/// copy and checked (`verify_fixes`).
pub fn parse_expr(src: &str, file: &str) -> (Option<Expr>, Vec<Diag>) {
    let (e, mut diags) = parse_expr_unchecked(src, file);
    verify_fixes(&mut diags, src, file, |s| parse_expr_unchecked(s, file).1);
    (e, diags)
}

/// The fix-publication rule of DESIGN-YUKON §3.3, for one file. Each fix is applied to a copy of
/// `src` and `reparse` checks the result:
/// - a `machine` fix stays only if its own code occurs less often, the number of errors drops,
///   and no error code appears that was not there before;
/// - a `maybe` fix stays only if the number of errors does not grow;
/// - `placeholder` fixes are kept (they are never applied automatically).
pub fn verify_fixes(diags: &mut [Diag], src: &str, file: &str, reparse: impl Fn(&str) -> Vec<Diag>) {
    if diags.iter().all(|d| d.fixes.is_empty()) {
        return;
    }
    let errors = |ds: &[Diag]| ds.iter().filter(|d| d.is_error()).count();
    let before_errors = errors(diags);
    let before_codes: Vec<String> = diags.iter().filter(|d| d.is_error()).map(|d| d.code.clone()).collect();
    for i in 0..diags.len() {
        let code = diags[i].code.clone();
        let own_before = diags.iter().filter(|d| d.code == code).count();
        let fixes = std::mem::take(&mut diags[i].fixes);
        let mut kept = Vec::with_capacity(fixes.len());
        for f in fixes {
            if f.app == App::Placeholder {
                kept.push(f);
                continue;
            }
            if f.files() != [file] {
                continue;
            }
            let Ok(fixed) = f.apply(file, src) else { continue };
            let after = reparse(&fixed);
            let ok = match f.app {
                App::Machine => {
                    after.iter().filter(|d| d.code == code).count() < own_before
                        && errors(&after) < before_errors.max(1)
                        && after.iter().filter(|d| d.is_error()).all(|d| before_codes.contains(&d.code))
                }
                _ => errors(&after) <= before_errors,
            };
            if ok {
                kept.push(f);
            }
        }
        diags[i].fixes = kept;
    }
}

fn parse_expr_unchecked(src: &str, file: &str) -> (Option<Expr>, Vec<Diag>) {
    let lexed = lex(src, file);
    let mut p = Parser::new(lexed.tokens, file);
    let mut out = None;
    if !matches!(p.peek(), Tok::Eof) {
        match p.expr_list() {
            Ok(e) => {
                if matches!(p.peek(), Tok::Newline) {
                    p.i += 1;
                }
                if matches!(p.peek(), Tok::Eof) {
                    out = Some(e);
                } else {
                    let _ = p.unexpected::<()>("the end of the expression");
                }
            }
            Err(Stop) => {}
        }
    } else {
        let _ = p.unexpected::<()>("an expression");
    }
    let mut diags = lexed.diags;
    // A lexer error already explains a parse error on the same line; keep the lexer's.
    for d in p.diags {
        let dup = d.is_error() && diags.iter().any(|l| l.is_error() && l.at.as_ref().map(|a| a.line) == d.at.as_ref().map(|a| a.line));
        if !dup {
            diags.push(d);
        }
    }
    attach_source(&mut diags, src);
    crate::error::diag::sort_diags(&mut diags);
    if diags.iter().any(|d| d.is_error()) {
        out = None;
    }
    (out, diags)
}

/// Parse `src` as one expression per logical line (the REPL and the throughput test use it).
/// A line that does not parse gives its diagnostics and is skipped; the others still parse.
/// Fixes are not checked here (that costs a re-parse per fix); run `verify_fixes` before
/// publishing them.
pub fn parse_expr_lines(src: &str, file: &str) -> (Vec<Expr>, Vec<Diag>) {
    let lexed = lex(src, file);
    let mut p = Parser::new(lexed.tokens, file);
    let mut out = Vec::new();
    while !matches!(p.peek(), Tok::Eof) {
        match p.expr_list() {
            Ok(e) if matches!(p.peek(), Tok::Newline | Tok::Eof) => out.push(e),
            Ok(_) => {
                let _ = p.unexpected::<()>("the end of the line");
            }
            Err(Stop) => {}
        }
        p.skip_line();
    }
    let mut diags = lexed.diags;
    diags.extend(p.diags);
    attach_source(&mut diags, src);
    crate::error::diag::sort_diags(&mut diags);
    (out, diags)
}

pub struct Parser<'f> {
    pub toks: Vec<Token>,
    pub i: usize,
    pub file: &'f str,
    pub diags: Vec<Diag>,
    depth: u32,
}

fn is_expr_start(t: &Tok) -> bool {
    match t {
        Tok::Int(_) | Tok::Float(_) | Tok::Str(..) | Tok::FStr(..) | Tok::Name(_) => true,
        Tok::Kw(k) => matches!(k, Kw::Not | Kw::Lambda | Kw::None | Kw::True | Kw::False),
        Tok::Op(o) => matches!(o, Op::LParen | Op::LBrack | Op::LBrace | Op::Minus | Op::Plus | Op::Tilde | Op::Ellipsis | Op::Bang | Op::Star),
        _ => false,
    }
}

impl<'f> Parser<'f> {
    /// `toks` must end with `Eof` (as `lex` gives).
    pub fn new(toks: Vec<Token>, file: &'f str) -> Parser<'f> {
        Parser { toks, i: 0, file, diags: Vec::new(), depth: 0 }
    }

    // ---- tokens -------------------------------------------------------------------------

    pub fn peek(&self) -> &Tok {
        &self.toks[self.i.min(self.toks.len() - 1)].tok
    }
    pub fn peek_at(&self, k: usize) -> &Tok {
        &self.toks[(self.i + k).min(self.toks.len() - 1)].tok
    }
    pub fn tok(&self) -> &Token {
        &self.toks[self.i.min(self.toks.len() - 1)]
    }
    pub fn pos(&self) -> Pos {
        self.tok().pos
    }
    /// The end of the last token taken.
    pub fn prev_end(&self) -> Pos {
        if self.i == 0 {
            return self.pos().start();
        }
        self.toks[(self.i - 1).min(self.toks.len() - 1)].pos.end()
    }
    /// Skip to just after the next `Newline` (error recovery).
    pub fn skip_line(&mut self) {
        while !matches!(self.peek(), Tok::Eof) {
            let nl = matches!(self.peek(), Tok::Newline);
            self.advance();
            if nl {
                break;
            }
        }
    }
    fn advance(&mut self) -> Pos {
        let p = self.pos();
        if self.i < self.toks.len() - 1 {
            self.i += 1;
        }
        p
    }
    pub fn is_op(&self, op: Op) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }
    pub fn is_kw(&self, kw: Kw) -> bool {
        matches!(self.peek(), Tok::Kw(k) if *k == kw)
    }
    fn eat_op(&mut self, op: Op) -> bool {
        if self.is_op(op) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn eat_kw(&mut self, kw: Kw) -> bool {
        if self.is_kw(kw) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn span(&self, p: Pos) -> Span {
        p.span(self.file)
    }
    pub fn report(&mut self, d: Diag) {
        self.diags.push(d);
    }

    /// E101 "expected X, found Y" at the current token.
    pub fn unexpected<T>(&mut self, expected: &str) -> PResult<T> {
        let t = self.tok().clone();
        if matches!(t.tok, Tok::Eof | Tok::Newline) {
            let opens = self.open_brackets();
            if let Some(&(op, open)) = opens.first() {
                // Right after an opener or a comma, adding the closers finishes the expression.
                let prev = if self.i > 0 { Some(&self.toks[self.i - 1].tok) } else { None };
                let finished = matches!(prev, Some(Tok::Op(Op::LParen | Op::LBrack | Op::LBrace | Op::Comma)));
                let closers: String = opens
                    .iter()
                    .map(|(o, _)| match o {
                        Op::LParen => ')',
                        Op::LBrack => ']',
                        _ => '}',
                    })
                    .collect();
                let mut d = Diag::new("E101", format!("`{}` is never closed", op.text())).at(self.span(open)).hint(format!("add `{}`", closers));
                if finished {
                    d = d.fix(Fix::machine("E101.close", format!("add `{}`", closers)).edit(self.span(self.prev_end()), closers));
                }
                self.report(d);
                return Err(Stop);
            }
        }
        let found = t.tok.describe();
        let d = Diag::new("E101", format!("expected {}, found {}", expected, found)).at(self.span(t.pos)).expected(expected.to_string()).found(found);
        self.report(d);
        Err(Stop)
    }

    /// The brackets still open at the current token on this logical line, innermost first.
    fn open_brackets(&self) -> Vec<(Op, Pos)> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut k = self.i.min(self.toks.len() - 1);
        while k > 0 {
            k -= 1;
            match &self.toks[k].tok {
                Tok::Newline => break,
                Tok::Op(Op::RParen | Op::RBrack | Op::RBrace) => depth += 1,
                Tok::Op(o @ (Op::LParen | Op::LBrack | Op::LBrace)) => {
                    if depth == 0 {
                        out.push((*o, self.toks[k].pos));
                    } else {
                        depth -= 1;
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Expect a closing bracket; on a wrong or missing closer give a fix.
    fn close(&mut self, op: Op, open: Pos) -> PResult<Pos> {
        if self.is_op(op) {
            return Ok(self.advance());
        }
        let t = self.tok().clone();
        let closer = op.text();
        let opener = match op {
            Op::RParen => "(",
            Op::RBrack => "[",
            _ => "{",
        };
        let d = match &t.tok {
            Tok::Op(o @ (Op::RParen | Op::RBrack | Op::RBrace)) => Diag::new("E101", format!("`{}` closes `{}`", o.text(), opener))
                .at(self.span(t.pos))
                .related(self.span(open), format!("`{}` opens here", opener))
                .fix(Fix::maybe("E101.closer", format!("use `{}`", closer)).edit(self.span(t.pos), closer)),
            Tok::Eof | Tok::Newline => {
                let at = self.prev_end();
                Diag::new("E101", format!("`{}` is never closed", opener))
                    .at(self.span(open))
                    .hint(format!("add `{}`", closer))
                    .fix(Fix::machine("E101.close", format!("add `{}`", closer)).edit(self.span(at), closer))
            }
            other => Diag::new("E101", format!("expected `{}` or `,`, found {}", closer, other.describe()))
                .at(self.span(t.pos))
                .related(self.span(open), format!("`{}` opens here", opener)),
        };
        self.report(d);
        Err(Stop)
    }

    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            let d = Diag::new("E100", "expression nested too deeply").at(self.span(self.pos())).hint("split it with `let` names");
            self.report(d);
            self.depth -= 1;
            return Err(Stop);
        }
        Ok(())
    }
    fn leave(&mut self) {
        self.depth -= 1;
    }

    // ---- expressions --------------------------------------------------------------------

    /// `a, b, c` (a tuple without brackets) or one expression. `*x` items are allowed.
    pub fn expr_list(&mut self) -> PResult<Expr> {
        let first = self.expr_or_star()?;
        if !self.is_op(Op::Comma) {
            if matches!(first.kind, ExprKind::Starred(_)) {
                let d = Diag::new("E101", "`*x` works only inside a call, list, tuple or set").at(self.span(first.pos)).hint("write `(*x,)` for a tuple");
                self.report(d);
                return Err(Stop);
            }
            return Ok(first);
        }
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if !is_expr_start(self.peek()) {
                break;
            }
            items.push(self.expr_or_star()?);
        }
        let pos = items[0].pos.to(self.prev_end());
        Ok(Expr::new(ExprKind::Tuple(items), pos))
    }

    fn expr_or_star(&mut self) -> PResult<Expr> {
        if self.is_op(Op::Star) {
            let p = self.advance();
            let e = self.bitor()?;
            let pos = p.to(e.pos);
            return Ok(Expr::new(ExprKind::Starred(Box::new(e)), pos));
        }
        self.expr()
    }

    /// One expression: `lambda`, ternary, and everything tighter.
    pub fn expr(&mut self) -> PResult<Expr> {
        self.enter()?;
        let r = self.expr_inner();
        self.leave();
        r
    }

    fn expr_inner(&mut self) -> PResult<Expr> {
        if self.is_kw(Kw::Lambda) {
            return self.lambda();
        }
        let then = self.or_test()?;
        if self.is_op(Op::Walrus) {
            let d = Diag::new("E126", "`:=` is not supported").at(self.span(self.pos())).hint("make the name with `let` on its own line first");
            self.report(d);
            return Err(Stop);
        }
        if !self.is_kw(Kw::If) {
            return Ok(then);
        }
        self.advance();
        let cond = self.or_test()?;
        if !self.eat_kw(Kw::Else) {
            return self.unexpected("`else` (a conditional expression needs both sides)");
        }
        let other = self.expr()?;
        let pos = then.pos.to(other.pos);
        Ok(Expr::new(ExprKind::IfExp { cond: Box::new(cond), then: Box::new(then), other: Box::new(other) }, pos))
    }

    fn lambda(&mut self) -> PResult<Expr> {
        let start = self.advance();
        let mut params: Vec<LambdaParam> = Vec::new();
        while !self.is_op(Op::Colon) {
            let ppos = self.pos();
            let name = match self.peek() {
                Tok::Name(_) => self.take_name(),
                Tok::Op(Op::Star | Op::DStar) => {
                    let d = Diag::new("E126", "`*args` and `**kwargs` in a lambda are not supported").at(self.span(ppos));
                    self.report(d);
                    return Err(Stop);
                }
                _ => return self.unexpected("a parameter name or `:`"),
            };
            self.advance();
            if params.iter().any(|p| p.name == name) {
                let d = Diag::new("E129", format!("parameter `{}` appears twice", name)).at(self.span(ppos));
                self.report(d);
            }
            let default = if self.eat_op(Op::Assign) { Some(self.expr()?) } else { None };
            let pos = ppos.to(self.prev_end());
            params.push(LambdaParam { name, default, pos });
            if !self.eat_op(Op::Comma) {
                break;
            }
        }
        if !self.eat_op(Op::Colon) {
            return self.unexpected("`:` after the lambda parameters");
        }
        let body = self.expr()?;
        let pos = start.to(body.pos);
        Ok(Expr::new(ExprKind::Lambda { params, body: Box::new(body) }, pos))
    }

    /// `or` (and the foreign `||`).
    fn or_test(&mut self) -> PResult<Expr> {
        let first = self.and_test()?;
        if !(self.is_kw(Kw::Or) || self.is_op(Op::OrOr)) {
            return Ok(first);
        }
        let mut values = vec![first];
        loop {
            if self.is_op(Op::OrOr) {
                self.foreign_op("||", "or");
            } else if !self.is_kw(Kw::Or) {
                break;
            }
            self.advance();
            values.push(self.and_test()?);
        }
        let pos = values[0].pos.to(values.last().unwrap().pos);
        Ok(Expr::new(ExprKind::BoolOp { op: BoolOp::Or, values }, pos))
    }

    fn and_test(&mut self) -> PResult<Expr> {
        let first = self.not_test()?;
        if !(self.is_kw(Kw::And) || self.is_op(Op::AndAnd)) {
            return Ok(first);
        }
        let mut values = vec![first];
        loop {
            if self.is_op(Op::AndAnd) {
                self.foreign_op("&&", "and");
            } else if !self.is_kw(Kw::And) {
                break;
            }
            self.advance();
            values.push(self.not_test()?);
        }
        let pos = values[0].pos.to(values.last().unwrap().pos);
        Ok(Expr::new(ExprKind::BoolOp { op: BoolOp::And, values }, pos))
    }

    /// W522 for `&&`, `||`, `!` at the current token.
    fn foreign_op(&mut self, written: &str, canonical: &str) {
        let t = self.tok().clone();
        // `!x` becomes `not x`: keep one space after `not`.
        let new = if written == "!" { "not ".to_string() } else { canonical.to_string() };
        let d = Diag::new("W522", format!("`{}` is written `{}` in ptl", written, canonical))
            .at(self.span(t.pos))
            .fix(Fix::machine("W522.keyword", format!("write `{}`", canonical)).edit(self.span(t.pos), new));
        self.report(d);
    }

    fn not_test(&mut self) -> PResult<Expr> {
        if self.is_kw(Kw::Not) || self.is_op(Op::Bang) {
            if self.is_op(Op::Bang) {
                self.foreign_op("!", "not");
            }
            self.enter()?;
            let start = self.advance();
            let r = self.not_test();
            self.leave();
            let e = r?;
            let pos = start.to(e.pos);
            return Ok(Expr::new(ExprKind::Unary { op: UnaryOp::Not, operand: Box::new(e) }, pos));
        }
        self.comparison()
    }

    fn cmp_op(&mut self) -> Option<CmpOp> {
        let op = match self.peek() {
            Tok::Op(Op::EqEq) => CmpOp::Eq,
            Tok::Op(Op::Ne) => CmpOp::Ne,
            Tok::Op(Op::Lt) => CmpOp::Lt,
            Tok::Op(Op::Le) => CmpOp::Le,
            Tok::Op(Op::Gt) => CmpOp::Gt,
            Tok::Op(Op::Ge) => CmpOp::Ge,
            Tok::Op(o @ (Op::EqEqEq | Op::NotEqEq)) => {
                let (w, c, op) = if *o == Op::EqEqEq { ("===", "==", CmpOp::Eq) } else { ("!==", "!=", CmpOp::Ne) };
                let p = self.pos();
                let d = Diag::new("E112", format!("`{}` is not ptl; `{}` compares values", w, c))
                    .at(self.span(p))
                    .fix(Fix::machine("E112.compare", format!("write `{}`", c)).edit(self.span(p), c));
                self.report(d);
                op
            }
            Tok::Kw(Kw::In) => CmpOp::In,
            Tok::Kw(Kw::Not) if matches!(self.peek_at(1), Tok::Kw(Kw::In)) => {
                self.advance();
                CmpOp::NotIn
            }
            Tok::Kw(Kw::Is) => {
                if matches!(self.peek_at(1), Tok::Kw(Kw::Not)) {
                    self.advance();
                    CmpOp::IsNot
                } else {
                    CmpOp::Is
                }
            }
            _ => return None,
        };
        self.advance();
        Some(op)
    }

    fn comparison(&mut self) -> PResult<Expr> {
        let first = self.bitor()?;
        let mut ops = Vec::new();
        let mut rest = Vec::new();
        while let Some(op) = self.cmp_op() {
            ops.push(op);
            rest.push(self.bitor()?);
        }
        if ops.is_empty() {
            return Ok(first);
        }
        let pos = first.pos.to(rest.last().unwrap().pos);
        Ok(Expr::new(ExprKind::Compare { first: Box::new(first), ops, rest }, pos))
    }

    /// The binary operator at the current token and its level (1 = `|` ... 6 = `* / // % @`).
    fn binop(&self) -> Option<(u8, BinOp)> {
        let Tok::Op(op) = self.peek() else { return None };
        Some(match op {
            Op::Pipe => (1, BinOp::BitOr),
            Op::Caret => (2, BinOp::BitXor),
            Op::Amp => (3, BinOp::BitAnd),
            Op::Shl => (4, BinOp::Shl),
            Op::Shr => (4, BinOp::Shr),
            Op::Plus => (5, BinOp::Add),
            Op::Minus => (5, BinOp::Sub),
            Op::Star => (6, BinOp::Mul),
            Op::Slash => (6, BinOp::Div),
            Op::DSlash => (6, BinOp::FloorDiv),
            Op::Percent => (6, BinOp::Mod),
            Op::At => (6, BinOp::MatMul),
            _ => return None,
        })
    }

    /// Levels 7–12 of the table (`|` down to `*`), left-associative, by precedence climbing.
    fn bitor(&mut self) -> PResult<Expr> {
        self.climb(1)
    }

    fn climb(&mut self, min: u8) -> PResult<Expr> {
        let mut left = self.factor()?;
        while let Some((level, op)) = self.binop() {
            if level < min {
                break;
            }
            self.advance();
            let right = self.climb(level + 1)?;
            let pos = left.pos.to(right.pos);
            left = Expr::new(ExprKind::Binary { op, left: Box::new(left), right: Box::new(right) }, pos);
        }
        Ok(left)
    }

    /// Unary `+ - ~`, then `**`.
    fn factor(&mut self) -> PResult<Expr> {
        let op = match self.peek() {
            Tok::Op(Op::Minus) => UnaryOp::Neg,
            Tok::Op(Op::Plus) => UnaryOp::Pos,
            Tok::Op(Op::Tilde) => UnaryOp::Invert,
            _ => return self.power(),
        };
        let start = self.pos();
        // `-9223372036854775808` is the smallest int; its digits alone are too big.
        if op == UnaryOp::Neg {
            if let Tok::Int(v) = self.peek_at(1) {
                if *v == i64::MAX as u64 + 1 && !matches!(self.peek_at(2), Tok::Op(Op::DStar | Op::Dot | Op::LBrack | Op::LParen)) {
                    self.advance();
                    let p = self.advance();
                    return Ok(Expr::new(ExprKind::Int(i64::MIN), start.to(p)));
                }
            }
        }
        self.enter()?;
        self.advance();
        let r = self.factor();
        self.leave();
        let e = r?;
        let pos = start.to(e.pos);
        Ok(Expr::new(ExprKind::Unary { op, operand: Box::new(e) }, pos))
    }

    fn power(&mut self) -> PResult<Expr> {
        let base = self.primary()?;
        if !self.is_op(Op::DStar) {
            return Ok(base);
        }
        self.advance();
        self.enter()?;
        let r = self.factor();
        self.leave();
        let exp = r?;
        let pos = base.pos.to(exp.pos);
        Ok(Expr::new(ExprKind::Binary { op: BinOp::Pow, left: Box::new(base), right: Box::new(exp) }, pos))
    }

    #[inline(never)]
    fn spawn_sugar(&mut self) -> PResult<Expr> {
        let start = self.pos();
        let kw = self.advance();
        let call = self.primary()?;
        match call.kind {
            ExprKind::Call { func, args, kwargs } if kwargs.is_empty() => {
                let mut all = vec![*func];
                all.extend(args);
                let callee = Expr::new(ExprKind::Name("spawn".into()), kw);
                Ok(Expr::new(ExprKind::Call { func: Box::new(callee), args: all, kwargs: vec![] }, start.to(call.pos)))
            }
            _ => {
                let d = Diag::new("E101", "`spawn` needs a call: `spawn f(args)`").at(self.span(start));
                self.report(d);
                Err(Stop)
            }
        }
    }

    /// An atom and its trailers: calls, indexing, attributes.
    fn primary(&mut self) -> PResult<Expr> {
        // W-THREAD: `spawn f(args)` is `spawn(f, args)`.
        if matches!(self.peek(), Tok::Name(n) if n == "spawn") && matches!(self.peek_at(1), Tok::Name(_)) {
            return self.spawn_sugar();
        }
        let mut e = self.atom()?;
        loop {
            match self.peek() {
                Tok::Op(Op::LParen) => {
                    let open = self.advance();
                    let (args, kwargs) = self.call_args(open)?;
                    let pos = e.pos.to(self.prev_end());
                    e = Expr::new(ExprKind::Call { func: Box::new(e), args, kwargs }, pos);
                }
                Tok::Op(Op::LBrack) => {
                    let open = self.advance();
                    let index = self.subscript(open)?;
                    let pos = e.pos.to(self.prev_end());
                    e = Expr::new(ExprKind::Index { obj: Box::new(e), index: Box::new(index) }, pos);
                }
                Tok::Op(Op::Dot) => {
                    self.advance();
                    // Any word works after `.`: `x.var()`, `x.type`, `x.end`.
                    let name = match self.peek() {
                        Tok::Name(_) => self.take_name(),
                        Tok::Kw(k) => k.text().to_string(),
                        _ => return self.unexpected("a name after `.`"),
                    };
                    let name_pos = self.advance();
                    let pos = e.pos.to(name_pos);
                    e = Expr::new(ExprKind::Attr { obj: Box::new(e), name, name_pos }, pos);
                }
                _ => return Ok(e),
            }
        }
    }

    /// Take the current token's text out (each token is read once; this saves a copy).
    fn take_name(&mut self) -> String {
        let i = self.i.min(self.toks.len() - 1);
        match &mut self.toks[i].tok {
            Tok::Name(n) => std::mem::take(n),
            t => t.describe(),
        }
    }

    fn atom(&mut self) -> PResult<Expr> {
        let pos = self.pos();
        let kind = match *self.peek() {
            Tok::Int(v) => {
                self.advance();
                if v > i64::MAX as u64 {
                    let d = Diag::new("E115", "`9223372036854775808` is too big for an int (64-bit)").at(self.span(pos)).hint("ptl ints are 64-bit; there are no big ints");
                    self.report(d);
                }
                ExprKind::Int(v.min(i64::MAX as u64) as i64)
            }
            Tok::Float(f) => {
                self.advance();
                ExprKind::Float(f)
            }
            Tok::Str(..) | Tok::FStr(..) => return self.strings(),
            Tok::Name(_) => {
                let n = self.take_name();
                self.advance();
                ExprKind::Name(n)
            }
            Tok::Kw(Kw::True) => {
                self.advance();
                ExprKind::Bool(true)
            }
            Tok::Kw(Kw::False) => {
                self.advance();
                ExprKind::Bool(false)
            }
            Tok::Kw(Kw::None) => {
                self.advance();
                ExprKind::None
            }
            Tok::Op(Op::Ellipsis) => {
                self.advance();
                ExprKind::Ellipsis
            }
            Tok::Op(Op::LParen) => return self.paren(),
            Tok::Op(Op::LBrack) => return self.list(),
            Tok::Op(Op::LBrace) => return self.brace(),
            Tok::Kw(Kw::Type) => {
                let d = Diag::new("E101", "expected an expression, found `type`")
                    .at(self.span(pos))
                    .hint("`type` makes a record; to test a value's type write `isinstance(x, int)`");
                self.report(d);
                return Err(Stop);
            }
            _ => return self.unexpected("an expression"),
        };
        Ok(Expr::new(kind, pos))
    }

    // ---- text literals ------------------------------------------------------------------

    /// One or more adjacent text literals (`"a" "b"` joins, as in Python).
    fn strings(&mut self) -> PResult<Expr> {
        let start = self.pos();
        let mut parts: Vec<FPart> = Vec::new();
        let mut any_f = false;
        let mut quote = None;
        loop {
            let i = self.i.min(self.toks.len() - 1);
            if !matches!(self.toks[i].tok, Tok::Str(..) | Tok::FStr(..)) {
                break;
            }
            // Taken out: nothing reads a token twice.
            let tok = std::mem::replace(&mut self.toks[i].tok, Tok::Str(String::new(), Quote::Double));
            match tok {
                Tok::Str(s, q) => {
                    quote.get_or_insert(q);
                    push_lit(&mut parts, s);
                }
                Tok::FStr(ps, q) => {
                    quote.get_or_insert(q);
                    any_f = true;
                    let converted = self.fparts(ps);
                    for p in converted {
                        match p {
                            FPart::Lit(s) => push_lit(&mut parts, s),
                            f => parts.push(f),
                        }
                    }
                }
                _ => break,
            }
            self.advance();
        }
        let pos = start.to(self.prev_end());
        let quote = quote.unwrap_or(Quote::Double);
        if !any_f {
            let value = match parts.pop() {
                Some(FPart::Lit(s)) => s,
                _ => String::new(),
            };
            return Ok(Expr::new(ExprKind::Str { value, quote }, pos));
        }
        Ok(Expr::new(ExprKind::FStr { parts, quote }, pos))
    }

    fn fparts(&mut self, ps: Vec<FTokPart>) -> Vec<FPart> {
        let mut out = Vec::with_capacity(ps.len());
        for p in ps {
            match p {
                FTokPart::Lit(s) => {
                    if !s.is_empty() {
                        out.push(FPart::Lit(s));
                    }
                }
                FTokPart::Field(f) => {
                    let f = *f;
                    let mut sub = Parser::new(f.tokens, self.file);
                    sub.depth = self.depth;
                    let expr = if matches!(sub.peek(), Tok::Eof) {
                        let d = Diag::new("E102", "empty f-string field").at(self.span(f.pos)).hint("put an expression inside `{ }`, or write `{{` for a brace");
                        sub.report(d);
                        Expr::new(ExprKind::Error, f.pos)
                    } else {
                        match sub.expr_list() {
                            Ok(e) if matches!(sub.peek(), Tok::Eof) => e,
                            Ok(_) => {
                                let _ = sub.unexpected::<()>("`}`");
                                Expr::new(ExprKind::Error, f.pos)
                            }
                            Err(Stop) => Expr::new(ExprKind::Error, f.pos),
                        }
                    };
                    self.diags.append(&mut sub.diags);
                    let spec = f.spec.map(|sp| self.fspec(sp, f.spec_pos));
                    out.push(FPart::Field(Box::new(FField { expr, debug: f.debug, conv: f.conv, spec, pos: f.pos })));
                }
            }
        }
        out
    }

    fn fspec(&mut self, parts: Vec<FTokPart>, pos: Pos) -> FSpec {
        if parts.iter().all(|p| matches!(p, FTokPart::Lit(_))) {
            let text: String = parts.into_iter().map(|p| if let FTokPart::Lit(s) = p { s } else { String::new() }).collect();
            return match parse_format_spec(&text) {
                Ok(s) => FSpec::Static(s),
                Err(msg) => {
                    let d = Diag::new("E102", format!("bad format spec `{}`: {}", text, msg))
                        .at(self.span(pos))
                        .hint("[[fill]align][sign][#][0][width][,|_][.precision][type], like `>8.2f`");
                    self.report(d);
                    FSpec::Static(FormatSpec::default())
                }
            };
        }
        FSpec::Dynamic(self.fparts(parts))
    }

    // ---- brackets -----------------------------------------------------------------------

    /// `( ... )`: grouping, tuple, or generator expression.
    fn paren(&mut self) -> PResult<Expr> {
        let open = self.advance();
        if self.is_op(Op::RParen) {
            let close = self.advance();
            return Ok(Expr::new(ExprKind::Tuple(Vec::new()), open.to(close)));
        }
        self.enter()?;
        let r = self.paren_inner(open);
        self.leave();
        r
    }

    fn paren_inner(&mut self, open: Pos) -> PResult<Expr> {
        let first = self.expr_or_star()?;
        if self.is_kw(Kw::For) {
            let gens = self.comp_fors()?;
            let close = self.close(Op::RParen, open)?;
            return Ok(Expr::new(ExprKind::Comp { kind: CompKind::Gen, elt: Box::new(first), gens }, open.to(close)));
        }
        if !self.is_op(Op::Comma) {
            self.close(Op::RParen, open)?;
            if matches!(first.kind, ExprKind::Starred(_)) {
                let d = Diag::new("E101", "`*x` needs a tuple: write `(*x,)`").at(self.span(first.pos));
                self.report(d);
                return Err(Stop);
            }
            return Ok(first);
        }
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.is_op(Op::RParen) {
                break;
            }
            items.push(self.expr_or_star()?);
        }
        let close = self.close(Op::RParen, open)?;
        Ok(Expr::new(ExprKind::Tuple(items), open.to(close)))
    }

    fn list(&mut self) -> PResult<Expr> {
        let open = self.advance();
        self.enter()?;
        let r = self.list_inner(open);
        self.leave();
        r
    }

    fn list_inner(&mut self, open: Pos) -> PResult<Expr> {
        if self.is_op(Op::RBrack) {
            let close = self.advance();
            return Ok(Expr::new(ExprKind::List(Vec::new()), open.to(close)));
        }
        let first = self.expr_or_star()?;
        if self.is_kw(Kw::For) {
            let gens = self.comp_fors()?;
            let close = self.close(Op::RBrack, open)?;
            return Ok(Expr::new(ExprKind::Comp { kind: CompKind::List, elt: Box::new(first), gens }, open.to(close)));
        }
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.is_op(Op::RBrack) {
                break;
            }
            items.push(self.expr_or_star()?);
        }
        let close = self.close(Op::RBrack, open)?;
        Ok(Expr::new(ExprKind::List(items), open.to(close)))
    }

    /// `{}` dict, `{k: v}` dict, `{x}` set, and their comprehensions.
    fn brace(&mut self) -> PResult<Expr> {
        let open = self.advance();
        self.enter()?;
        let r = self.brace_inner(open);
        self.leave();
        r
    }

    fn brace_inner(&mut self, open: Pos) -> PResult<Expr> {
        if self.is_op(Op::RBrace) {
            let close = self.advance();
            return Ok(Expr::new(ExprKind::Dict(Vec::new()), open.to(close)));
        }
        if self.is_op(Op::DStar) {
            return self.dict_items(open, Vec::new());
        }
        let first = self.expr_or_star()?;
        if self.is_op(Op::Colon) && !matches!(first.kind, ExprKind::Starred(_)) {
            self.advance();
            let value = self.expr()?;
            if self.is_kw(Kw::For) {
                let gens = self.comp_fors()?;
                let close = self.close(Op::RBrace, open)?;
                return Ok(Expr::new(ExprKind::DictComp { key: Box::new(first), value: Box::new(value), gens }, open.to(close)));
            }
            let items = vec![DictItem::Pair(first, value)];
            if !self.eat_op(Op::Comma) {
                let close = self.close(Op::RBrace, open)?;
                return Ok(Expr::new(ExprKind::Dict(items), open.to(close)));
            }
            return self.dict_items(open, items);
        }
        if self.is_kw(Kw::For) {
            let gens = self.comp_fors()?;
            let close = self.close(Op::RBrace, open)?;
            return Ok(Expr::new(ExprKind::Comp { kind: CompKind::Set, elt: Box::new(first), gens }, open.to(close)));
        }
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.is_op(Op::RBrace) {
                break;
            }
            items.push(self.expr_or_star()?);
        }
        let close = self.close(Op::RBrace, open)?;
        Ok(Expr::new(ExprKind::Set(items), open.to(close)))
    }

    /// The rest of a dict literal, after `items` (and their trailing comma).
    fn dict_items(&mut self, open: Pos, mut items: Vec<DictItem>) -> PResult<Expr> {
        while !self.is_op(Op::RBrace) {
            if self.eat_op(Op::DStar) {
                items.push(DictItem::Spread(self.bitor()?));
            } else {
                let k = self.expr()?;
                if !self.eat_op(Op::Colon) {
                    return self.unexpected("`:` in a dict item");
                }
                let v = self.expr()?;
                items.push(DictItem::Pair(k, v));
            }
            if !self.eat_op(Op::Comma) {
                break;
            }
        }
        let close = self.close(Op::RBrace, open)?;
        Ok(Expr::new(ExprKind::Dict(items), open.to(close)))
    }

    /// `for t in xs if c ...` clauses of a comprehension (at least one).
    fn comp_fors(&mut self) -> PResult<Vec<CompFor>> {
        let mut gens = Vec::new();
        while self.eat_kw(Kw::For) {
            let target = self.target_list()?;
            if !self.eat_kw(Kw::In) {
                return self.unexpected("`in`");
            }
            let iter = self.or_test()?;
            let mut conds = Vec::new();
            while self.eat_kw(Kw::If) {
                conds.push(self.or_test()?);
            }
            gens.push(CompFor { target, iter, conds });
        }
        Ok(gens)
    }

    /// `a`, `a, b`, `(a, b)`, `[a, b]`: names to bind (comprehensions; F4 uses it for `for`).
    pub fn target_list(&mut self) -> PResult<Target> {
        let first = self.target()?;
        if !self.is_op(Op::Comma) {
            return Ok(first);
        }
        let start = first.pos();
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if !matches!(self.peek(), Tok::Name(_) | Tok::Op(Op::LParen | Op::LBrack)) {
                break;
            }
            items.push(self.target()?);
        }
        Ok(Target::Tuple(items, start.to(self.prev_end())))
    }

    fn target(&mut self) -> PResult<Target> {
        match *self.peek() {
            Tok::Name(_) => {
                let n = self.take_name();
                let p = self.advance();
                Ok(Target::Name(n, p))
            }
            Tok::Op(o @ (Op::LParen | Op::LBrack)) => {
                let open = self.advance();
                self.enter()?;
                let close_op = if o == Op::LParen { Op::RParen } else { Op::RBrack };
                let mut items = Vec::new();
                let r = (|| {
                    while !self.is_op(close_op) {
                        items.push(self.target()?);
                        if !self.eat_op(Op::Comma) {
                            break;
                        }
                    }
                    self.close(close_op, open)
                })();
                self.leave();
                let close = r?;
                Ok(Target::Tuple(items, open.to(close)))
            }
            Tok::Kw(k) => {
                let p = self.pos();
                let d = Diag::new("E114", format!("`{}` is a keyword, not a name", k.text())).at(self.span(p));
                self.report(d);
                Err(Stop)
            }
            _ => self.unexpected("a name to bind"),
        }
    }

    /// Call arguments after `(`, up to and over `)`.
    fn call_args(&mut self, open: Pos) -> PResult<(Vec<Expr>, Vec<Keyword>)> {
        self.enter()?;
        let r = self.call_args_inner(open);
        self.leave();
        r
    }

    fn call_args_inner(&mut self, open: Pos) -> PResult<(Vec<Expr>, Vec<Keyword>)> {
        let mut args: Vec<Expr> = Vec::new();
        let mut kwargs: Vec<Keyword> = Vec::new();
        while !self.is_op(Op::RParen) {
            let start = self.pos();
            if self.eat_op(Op::DStar) {
                let value = self.expr()?;
                let pos = start.to(value.pos);
                kwargs.push(Keyword { name: None, value, pos });
            } else if matches!(self.peek_at(1), Tok::Op(Op::Assign)) && is_kwarg_name(self.peek()) {
                let name = match self.peek() {
                    Tok::Kw(k) => k.text().to_string(),
                    _ => self.take_name(),
                };
                self.advance();
                self.advance();
                let value = self.expr()?;
                let pos = start.to(value.pos);
                if kwargs.iter().any(|k| k.name.as_deref() == Some(name.as_str())) {
                    let d = Diag::new("E129", format!("keyword argument `{}` appears twice", name)).at(self.span(pos));
                    self.report(d);
                }
                kwargs.push(Keyword { name: Some(name), value, pos });
            } else {
                let arg = self.expr_or_star()?;
                if self.is_kw(Kw::For) {
                    let gens = self.comp_fors()?;
                    let pos = arg.pos.to(self.prev_end());
                    let g = Expr::new(ExprKind::Comp { kind: CompKind::Gen, elt: Box::new(arg), gens }, pos);
                    if !args.is_empty() || !kwargs.is_empty() || self.is_op(Op::Comma) {
                        let d = Diag::new("E101", "a generator expression must be the only argument").at(self.span(pos)).hint("put it in ( )");
                        self.report(d);
                        return Err(Stop);
                    }
                    args.push(g);
                } else {
                    let starred = matches!(arg.kind, ExprKind::Starred(_));
                    let after_spread = kwargs.iter().any(|k| k.name.is_none());
                    if !kwargs.is_empty() && (!starred || after_spread) {
                        let d = Diag::new("E128", "positional argument after a keyword argument")
                            .at(self.span(arg.pos))
                            .hint("put positional arguments first");
                        self.report(d);
                    }
                    args.push(arg);
                }
            }
            if !self.eat_op(Op::Comma) {
                break;
            }
        }
        self.close(Op::RParen, open)?;
        Ok((args, kwargs))
    }

    /// The inside of `x[...]`, up to and over `]`: an index, a slice, or a tuple of them.
    fn subscript(&mut self, open: Pos) -> PResult<Expr> {
        self.enter()?;
        let r = self.subscript_inner(open);
        self.leave();
        r
    }

    fn subscript_inner(&mut self, open: Pos) -> PResult<Expr> {
        if self.is_op(Op::RBrack) {
            return self.unexpected("an index");
        }
        let first = self.slice_item()?;
        if !self.is_op(Op::Comma) {
            self.close(Op::RBrack, open)?;
            if matches!(first.kind, ExprKind::Starred(_)) {
                let pos = first.pos;
                return Ok(Expr::new(ExprKind::Tuple(vec![first]), pos)); // `x[*i]` is `x[(*i,)]`
            }
            return Ok(first);
        }
        let start = first.pos;
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.is_op(Op::RBrack) {
                break;
            }
            items.push(self.slice_item()?);
        }
        let pos = start.to(self.prev_end());
        self.close(Op::RBrack, open)?;
        Ok(Expr::new(ExprKind::Tuple(items), pos))
    }

    fn slice_item(&mut self) -> PResult<Expr> {
        let start = self.pos();
        let lo = if self.is_op(Op::Colon) {
            None
        } else {
            let e = self.expr_or_star()?;
            if !self.is_op(Op::Colon) {
                return Ok(e);
            }
            Some(Box::new(e))
        };
        self.advance(); // `:`
        let ends = |p: &Self| p.is_op(Op::Colon) || p.is_op(Op::Comma) || p.is_op(Op::RBrack);
        let hi = if ends(self) { None } else { Some(Box::new(self.expr()?)) };
        let step = if self.eat_op(Op::Colon) {
            if self.is_op(Op::Comma) || self.is_op(Op::RBrack) {
                None
            } else {
                Some(Box::new(self.expr()?))
            }
        } else {
            None
        };
        let pos = start.to(self.prev_end());
        Ok(Expr::new(ExprKind::Slice { lo, hi, step }, pos))
    }
}

/// A word that can name a keyword argument: any name, and the ptl keywords that are not Python
/// keywords (`f(type=1)`, `print(x, end="")`).
fn is_kwarg_name(t: &Tok) -> bool {
    matches!(t, Tok::Name(_) | Tok::Kw(Kw::Fn | Kw::Let | Kw::Var | Kw::End | Kw::Test | Kw::Type))
}

fn push_lit(parts: &mut Vec<FPart>, s: String) {
    if let Some(FPart::Lit(last)) = parts.last_mut() {
        last.push_str(&s);
    } else {
        parts.push(FPart::Lit(s));
    }
}

/// Parse Python's format-spec mini-language: `[[fill]align][sign][z][#][0][width][grouping]
/// [.precision][type]`.
pub fn parse_format_spec(text: &str) -> Result<FormatSpec, String> {
    let cs: Vec<char> = text.chars().collect();
    let mut s = FormatSpec::default();
    let mut i = 0;
    let is_align = |c: char| matches!(c, '<' | '>' | '^' | '=');
    if cs.len() >= 2 && is_align(cs[1]) {
        s.fill = Some(cs[0]);
        s.align = Some(cs[1]);
        i = 2;
    } else if !cs.is_empty() && is_align(cs[0]) {
        s.align = Some(cs[0]);
        i = 1;
    }
    if i < cs.len() && matches!(cs[i], '+' | '-' | ' ') {
        s.sign = Some(cs[i]);
        i += 1;
    }
    if i < cs.len() && cs[i] == 'z' {
        s.z = true;
        i += 1;
    }
    if i < cs.len() && cs[i] == '#' {
        s.alt = true;
        i += 1;
    }
    if i < cs.len() && cs[i] == '0' {
        s.zero = true;
        i += 1;
    }
    let digits = |i: &mut usize| -> Option<Result<u32, String>> {
        let a = *i;
        while *i < cs.len() && cs[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i == a {
            return None;
        }
        let t: String = cs[a..*i].iter().collect();
        Some(t.parse::<u32>().map_err(|_| "number too big".to_string()))
    };
    if let Some(w) = digits(&mut i) {
        s.width = Some(w?);
    }
    if i < cs.len() && matches!(cs[i], ',' | '_') {
        s.grouping = Some(cs[i]);
        i += 1;
    }
    if i < cs.len() && cs[i] == '.' {
        i += 1;
        match digits(&mut i) {
            Some(p) => s.precision = Some(p?),
            None => return Err("`.` needs a precision".into()),
        }
    }
    if i < cs.len() && "bcdeEfFgGnosxX%".contains(cs[i]) {
        s.ty = Some(cs[i]);
        i += 1;
    }
    if i < cs.len() {
        return Err(format!("unexpected `{}`", cs[i]));
    }
    if s.grouping.is_some() && matches!(s.ty, Some('s' | 'c')) {
        return Err(format!("grouping does not work with `{}`", s.ty.unwrap()));
    }
    if s.precision.is_some() && matches!(s.ty, Some('d' | 'b' | 'o' | 'x' | 'X' | 'c' | 'n')) {
        return Err(format!("precision does not work with `{}`", s.ty.unwrap()));
    }
    Ok(s)
}
