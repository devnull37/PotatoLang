//! The parser: Python 3.13 statements and expressions.
use crate::ast::*;
use crate::lex::{FTok, Lexer, SynErr, Tok, Token};
use crate::sym::{is_keyword, s, Interner, Sym};

type P<T> = Result<T, SynErr>;
/// The greatest expression height and block depth (bounds every recursive walk).
const MAX_H: u16 = 400;
const MAX_NEST: u32 = 100;

pub struct Parser {
    t: Vec<Token>,
    i: usize,
    next_id: u32,
    depth: u32,
    blocks: u32,
}

/// Private names (`__x`) in a class body become `_Class__x`, before anything looks at them.
fn mangle(t: &mut [Token], names: &mut Interner) {
    // (indent depth of the body, class); depth 0: the body is the rest of the header line
    let mut classes: Vec<(u32, Sym)> = vec![];
    let (mut depth, mut brackets, mut header) = (0u32, 0u32, None);
    for i in 0..t.len() {
        match &t[i].t {
            Tok::Indent => depth += 1,
            Tok::Dedent => { depth = depth.saturating_sub(1); while classes.last().is_some_and(|c| c.0 > depth) { classes.pop(); } }
            Tok::Newline => while classes.last().is_some_and(|c| c.0 == 0) { classes.pop(); },
            Tok::Op("(" | "[" | "{") => brackets += 1,
            Tok::Op(")" | "]" | "}") => brackets = brackets.saturating_sub(1),
            Tok::Name(s::kw_class) => if let Some(Token { t: Tok::Name(n), .. }) = t.get(i + 1) { header = Some(*n) },
            Tok::Op(":") if brackets == 0 => if let Some(c) = header.take() {
                let block = matches!(t.get(i + 1), Some(Token { t: Tok::Newline, .. }));
                classes.push((if block { depth + 1 } else { 0 }, c));
            },
            _ => {}
        }
        if let Some(c) = classes.last() { private(&mut t[i], c.1, names) }
    }
}

fn private(t: &mut Token, class: Sym, names: &mut Interner) {
    match &mut t.t {
        Tok::Name(n) => {
            let text = names.name(*n);
            if !text.starts_with("__") || text.ends_with("__") { return }
            let c = names.name(class).trim_start_matches('_');
            if c.is_empty() { return }
            let full = format!("_{c}{text}");
            *n = names.sym(&full);
        }
        Tok::FStr(parts) => private_parts(parts, class, names),
        _ => {}
    }
}
fn private_parts(parts: &mut [FTok], class: Sym, names: &mut Interner) {
    for p in parts {
        if let FTok::Expr { toks, spec, .. } = p {
            for t in toks { private(t, class, names) }
            private_parts(spec, class, names);
        }
    }
}

pub fn parse_module(src: &str, names: &mut Interner) -> P<Vec<S>> {
    let mut t = Lexer::new(src, names).run()?;
    mangle(&mut t, names);
    let mut p = Parser { t, i: 0, next_id: 1, depth: 0, blocks: 0 };
    let mut out = vec![];
    while !matches!(p.cur(), Tok::End) {
        if matches!(p.cur(), Tok::Newline) { p.i += 1; continue }
        if matches!(p.cur(), Tok::Indent) { return p.fail_kind("IndentationError", "unexpected indent") }
        p.stmt(&mut out)?;
    }
    Ok(out)
}

/// The statements as written, private names not rewritten (for the `ast` module).
pub fn parse_tree(src: &str, names: &mut Interner) -> P<Vec<S>> {
    let t = Lexer::new(src, names).run()?;
    let mut p = Parser { t, i: 0, next_id: 1, depth: 0, blocks: 0 };
    let mut out = vec![];
    while !matches!(p.cur(), Tok::End) {
        if matches!(p.cur(), Tok::Newline) { p.i += 1; continue }
        if matches!(p.cur(), Tok::Indent) { return p.fail_kind("IndentationError", "unexpected indent") }
        p.stmt(&mut out)?;
    }
    Ok(out)
}

#[path = "pyast.rs"]
pub mod pyast;

/// One expression (for `eval`).
pub fn parse_expression(src: &str, names: &mut Interner) -> P<E> {
    let t = Lexer::new(src.trim_start_matches([' ', '\t']), names).run()?;
    let mut p = Parser { t, i: 0, next_id: 1, depth: 0, blocks: 0 };
    let e = p.testlist_star()?;
    while matches!(p.cur(), Tok::Newline) { p.i += 1 }
    if !matches!(p.cur(), Tok::End) { return p.fail("invalid syntax") }
    Ok(e)
}

fn h(xs: &[&E]) -> u16 { xs.iter().map(|e| e.h).max().unwrap_or(0) }
fn hs(xs: &[E]) -> u16 { xs.iter().map(|e| e.h).max().unwrap_or(0) }

impl Parser {
    fn cur(&self) -> &Tok { self.t.get(self.i).map_or(&Tok::End, |t| &t.t) }
    fn at(&self, o: usize) -> &Tok { self.t.get(self.i + o).map_or(&Tok::End, |t| &t.t) }
    fn pos(&self) -> (u32, u32) { self.t.get(self.i).or(self.t.last()).map_or((1, 1), |t| (t.line, t.col)) }
    fn fail_kind<T>(&self, kind: &'static str, msg: impl Into<String>) -> P<T> {
        let (line, col) = self.pos();
        Err(SynErr { kind, msg: msg.into(), line, col })
    }
    fn fail<T>(&self, msg: impl Into<String>) -> P<T> { self.fail_kind("SyntaxError", msg) }
    fn fail_at<T>(&self, line: u32, col: u32, msg: impl Into<String>) -> P<T> {
        Err(SynErr { kind: "SyntaxError", msg: msg.into(), line, col })
    }
    fn is(&self, op: &str) -> bool { matches!(self.cur(), Tok::Op(o) if *o == op) }
    fn is_kw(&self, k: Sym) -> bool { matches!(self.cur(), Tok::Name(n) if *n == k) }
    fn eat(&mut self, op: &str) -> bool { let r = self.is(op); if r { self.i += 1 } r }
    fn eat_kw(&mut self, k: Sym) -> bool { let r = self.is_kw(k); if r { self.i += 1 } r }
    fn need(&mut self, op: &str) -> P<()> {
        if self.eat(op) { return Ok(()) }
        if op == ":" { return self.fail("expected ':'") }
        if op == ")" || op == "]" || op == "}" {
            if self.starts_expr() { return self.fail("invalid syntax. Perhaps you forgot a comma?") }
        }
        self.fail(if self.is("=") { "invalid syntax. Maybe you meant '==' or ':=' instead of '='?" } else { "invalid syntax" })
    }
    fn need_kw(&mut self, k: Sym, text: &str) -> P<()> {
        if self.eat_kw(k) { Ok(()) } else { self.fail(format!("expected '{text}'")) }
    }
    fn starts_expr(&self) -> bool {
        match self.cur() {
            Tok::Name(n) => !is_keyword(*n) || matches!(*n, s::kw_false | s::kw_none | s::kw_true | s::kw_not | s::kw_lambda | s::kw_await),
            Tok::Int(_) | Tok::Big(_) | Tok::Float(_) | Tok::Imag(_) | Tok::Str(_) | Tok::Bytes(_) | Tok::FStr(_) => true,
            _ => false,
        }
    }
    fn name(&mut self) -> P<Sym> {
        match self.cur() {
            Tok::Name(n) if !is_keyword(*n) => { let n = *n; self.i += 1; Ok(n) }
            _ => self.fail("invalid syntax"),
        }
    }
    fn id(&mut self) -> u32 { self.next_id += 1; self.next_id }
    fn mk(&self, k: Ek, at: (u32, u32), h: u16) -> P<E> {
        if h >= MAX_H { return self.fail_at(at.0, at.1, "too many nested expressions (split the expression)") }
        Ok(E { k, line: at.0, col: at.1, h: h + 1 })
    }

    // ----------------------------------------------------------------------------------- statements

    fn block(&mut self) -> P<Vec<S>> {
        self.need(":")?;
        if !matches!(self.cur(), Tok::Newline) {
            let mut out = vec![];
            self.simple_line(&mut out)?;
            return Ok(out);
        }
        self.i += 1;
        if !matches!(self.cur(), Tok::Indent) {
            return self.fail_kind("IndentationError", "expected an indented block");
        }
        self.i += 1;
        self.blocks += 1;
        if self.blocks > MAX_NEST { return self.fail("too many statically nested blocks") }
        let mut out = vec![];
        while !matches!(self.cur(), Tok::Dedent | Tok::End) {
            if matches!(self.cur(), Tok::Newline) { self.i += 1; continue }
            if matches!(self.cur(), Tok::Indent) { return self.fail_kind("IndentationError", "unexpected indent") }
            self.stmt(&mut out)?;
        }
        if matches!(self.cur(), Tok::Dedent) { self.i += 1 }
        self.blocks -= 1;
        Ok(out)
    }

    fn stmt(&mut self, out: &mut Vec<S>) -> P<()> {
        let (line, col) = self.pos();
        let k = match self.cur().clone() {
            Tok::Name(s::kw_if) => {
                self.i += 1;
                let mut arms = vec![];
                let c = self.named()?;
                arms.push((c, self.block()?));
                let mut orelse = vec![];
                loop {
                    if self.eat_kw(s::kw_elif) {
                        let c = self.named()?;
                        arms.push((c, self.block()?));
                    } else if self.eat_kw(s::kw_else) {
                        orelse = self.block()?;
                        break;
                    } else { break }
                }
                Sk::If(arms, orelse)
            }
            Tok::Name(s::kw_while) => {
                self.i += 1;
                let c = self.named()?;
                let body = self.block()?;
                let orelse = if self.eat_kw(s::kw_else) { self.block()? } else { vec![] };
                Sk::While(c, body, orelse)
            }
            Tok::Name(s::kw_for) => self.for_stmt(false)?,
            Tok::Name(s::kw_try) => self.try_stmt()?,
            Tok::Name(s::kw_with) => self.with_stmt(false)?,
            Tok::Name(s::kw_def) => Sk::Def(Box::new(self.def(vec![], false)?)),
            Tok::Name(s::kw_class) => Sk::Class(Box::new(self.class(vec![])?)),
            Tok::Name(s::kw_async) => {
                self.i += 1;
                if self.is_kw(s::kw_def) { Sk::Def(Box::new(self.def(vec![], true)?)) }
                else if self.is_kw(s::kw_for) { self.for_stmt(true)? }
                else if self.is_kw(s::kw_with) { self.with_stmt(true)? }
                else { return self.fail("invalid syntax") }
            }
            Tok::Op("@") => {
                let mut decs = vec![];
                while self.eat("@") {
                    decs.push(self.named()?);
                    if !matches!(self.cur(), Tok::Newline) { return self.fail("invalid syntax") }
                    self.i += 1;
                }
                let is_async = self.eat_kw(s::kw_async);
                if self.is_kw(s::kw_def) { Sk::Def(Box::new(self.def(decs, is_async)?)) }
                else if self.is_kw(s::kw_class) && !is_async { Sk::Class(Box::new(self.class(decs)?)) }
                else { return self.fail("invalid syntax") }
            }
            Tok::Name(s::match_) if self.looks_like_match() => self.match_stmt()?,
            Tok::Name(s::kw_elif | s::kw_else | s::kw_except | s::kw_finally) => return self.fail("invalid syntax"),
            _ => return self.simple_line(out),
        };
        out.push(S { k, line, col });
        Ok(())
    }

    fn for_stmt(&mut self, is_async: bool) -> P<Sk> {
        self.i += 1;
        let target = self.target_list()?;
        self.need_kw(s::kw_in, "in")?;
        let iter = self.testlist_star()?;
        let body = self.block()?;
        let orelse = if self.eat_kw(s::kw_else) { self.block()? } else { vec![] };
        Ok(Sk::For { target, iter, body, orelse, is_async })
    }

    /// `a, b.c, *d` before `in`.
    fn target_list(&mut self) -> P<E> {
        let at = self.pos();
        let mut xs = vec![];
        let mut tuple = false;
        loop {
            let a = self.pos();
            let e = if self.eat("*") { let e = self.bitor()?; let hh = e.h; self.mk(Ek::Star(Box::new(e)), a, hh)? } else { self.bitor()? };
            xs.push(e);
            if !self.eat(",") { break }
            tuple = true;
            if self.is_kw(s::kw_in) || self.is("=") { break }
        }
        let e = if tuple { let hh = hs(&xs); self.mk(Ek::Tuple(xs), at, hh)? } else { xs.pop().unwrap() };
        self.check_target(&e, "assign to")?;
        Ok(e)
    }

    fn try_stmt(&mut self) -> P<Sk> {
        self.i += 1;
        let body = self.block()?;
        let (mut handlers, mut orelse, mut fin, mut star) = (vec![], vec![], vec![], false);
        while self.is_kw(s::kw_except) {
            let (line, col) = self.pos();
            self.i += 1;
            if self.eat("*") { star = true }
            let (mut ty, mut name) = (None, None);
            if !self.is(":") {
                let at = self.pos();
                let e = self.test()?;
                if self.is(",") {
                    // 3.14 allows `except A, B:`; 3.13 does not
                    return self.fail_at(at.0, at.1, "multiple exception types must be parenthesized");
                }
                ty = Some(e);
                if self.eat_kw(s::kw_as) { name = Some(self.name()?) }
            }
            let body = self.block()?;
            if ty.is_none() && self.is_kw(s::kw_except) { return self.fail_at(line, col, "default 'except:' must be last") }
            handlers.push(Handler { ty, name, body, line, col });
        }
        if !handlers.is_empty() && self.eat_kw(s::kw_else) { orelse = self.block()? }
        if self.eat_kw(s::kw_finally) { fin = self.block()? }
        else if handlers.is_empty() { return self.fail("expected 'except' or 'finally' block") }
        Ok(Sk::Try { body, handlers, orelse, fin, star })
    }

    fn with_stmt(&mut self, is_async: bool) -> P<Sk> {
        self.i += 1;
        // try the parenthesized form first
        if self.is("(") {
            let save = (self.i, self.next_id);
            self.i += 1;
            if let Ok(items) = self.with_items(true) {
                if self.eat(")") && self.is(":") {
                    return Ok(Sk::With(items, self.block()?, is_async));
                }
            }
            (self.i, self.next_id) = save;
        }
        let items = self.with_items(false)?;
        Ok(Sk::With(items, self.block()?, is_async))
    }
    fn with_items(&mut self, paren: bool) -> P<Vec<(E, Option<E>)>> {
        let mut items = vec![];
        loop {
            let e = self.test()?;
            let mut target = None;
            if self.eat_kw(s::kw_as) {
                let t = self.bitor()?;
                self.check_target(&t, "assign to")?;
                target = Some(t);
            }
            items.push((e, target));
            if !self.eat(",") || (paren && self.is(")")) { return Ok(items) }
        }
    }

    fn def(&mut self, decorators: Vec<E>, is_async: bool) -> P<Func> {
        self.i += 1;
        let name = self.name()?;
        let id = self.id();
        let tparams = if self.is("[") { self.type_params()? } else { vec![] };
        self.need("(")?;
        let params = self.params(")", true)?;
        self.need(")")?;
        let returns = if self.eat("->") { Some(self.test()?) } else { None };
        let body = self.block()?;
        Ok(Func { id, name, params, body, is_async, is_lambda: false, decorators, returns, tparams })
    }

    /// A function without parameters that gives `e`: the value is made on first use.
    fn later(&mut self, name: Sym, params: Params, e: E) -> P<E> {
        let (id, at, line, col, depth) = (self.id(), (e.line, e.col), e.line, e.col, e.h);
        let f = Func { id, name, params, body: vec![S { k: Sk::Return(Some(e)), line, col }], is_async: false, is_lambda: false, decorators: vec![], returns: None, tparams: vec![] };
        self.mk(Ek::Lambda(Box::new(f)), at, depth)
    }
    /// `type N[T] = v` is `N = __type_alias__(f)` with `def N(T): return v`, so that `v` is
    /// made on first use with the type parameters as variables. The second argument has the
    /// parameters that are more than a plain `T`.
    fn type_alias(&mut self, name: Sym, types: Vec<TParam>) -> P<Sk> {
        let at = self.pos();
        let value = self.test()?;
        let depth = value.h;
        let params = Params { pos: types.iter().map(|t| Param { name: t.name, default: None, ann: None }).collect(), ..Default::default() };
        let thunk = self.later(name, params, value)?;
        let helper = self.mk(Ek::Name(s::__type_alias__), at, 0)?;
        let mut args = vec![Arg::Pos(thunk)];
        if types.iter().any(|t| t.make.is_some()) {
            let mut made = vec![];
            for t in types { made.push(match t.make { Some(m) => m, None => self.mk(Ek::Const(K::None), at, 0)? }) }
            let h = hs(&made);
            args.push(Arg::Pos(self.mk(Ek::Tuple(made), at, h)?));
        }
        let call = self.mk(Ek::Call(Box::new(helper), args), at, depth + 1)?;
        let target = self.mk(Ek::Name(name), at, 0)?;
        Ok(Sk::Assign(vec![target], call))
    }
    /// `[T, U: bound = default, *Ts, **P]`.
    fn type_params(&mut self) -> P<Vec<TParam>> {
        self.need("[")?;
        let mut out: Vec<TParam> = vec![];
        let mut defaults = false;
        while !self.is("]") {
            let at = self.pos();
            let kind = if self.eat("**") { 2 } else if self.eat("*") { 1 } else { 0 };
            let name = self.name()?;
            if out.iter().any(|t| t.name == name) { return self.fail_at(at.0, at.1, "duplicate type parameter") }
            // (what the first argument says: 0 a bound, 1 `*Ts`, 2 `**P`, 3 constraints, 4 no bound)
            let mut shape = if kind == 0 { 4 } else { kind };
            let none = self.mk(Ek::Const(K::None), at, 0)?;
            let bound = if kind == 0 && self.eat(":") {
                let e = self.test()?;
                shape = if matches!(e.k, Ek::Tuple(_)) { 3 } else { 0 };
                self.later(name, Params::default(), e)?
            } else { self.later(name, Params::default(), none.clone())? };
            let default = if self.eat("=") {
                defaults = true;
                let e = if kind == 1 && self.eat("*") { let e = self.test()?; let h = e.h; self.mk(Ek::Tuple(vec![E { k: Ek::Star(Box::new(e)), line: at.0, col: at.1, h }]), at, h + 1)? } else { self.test()? };
                self.later(name, Params::default(), e)?
            } else {
                if defaults { return self.fail_at(at.0, at.1, "non-default type parameter follows default type parameter") }
                none
            };
            let make = if shape == 4 && matches!(default.k, Ek::Const(_)) { None } else {
                let h = bound.h.max(default.h) + 1;
                let args = vec![Arg::Pos(self.mk(Ek::Const(K::Int(shape)), at, 0)?), Arg::Pos(bound), Arg::Pos(default)];
                let helper = self.mk(Ek::Name(s::__type_param__), at, 0)?;
                Some(self.mk(Ek::Call(Box::new(helper), args), at, h)?)
            };
            out.push(TParam { name, kind: kind as u8, make });
            if !self.eat(",") { break }
        }
        if out.is_empty() { return self.fail("Type parameter list cannot be empty") }
        self.need("]")?;
        Ok(out)
    }

    fn params(&mut self, end: &str, ann: bool) -> P<Params> {
        let mut p = Params::default();
        let mut seen: Vec<Sym> = vec![];
        let (mut star, mut defaults) = (false, false);
        while !self.is(end) {
            let at = self.pos();
            if self.eat("/") {
                if star || p.pos.is_empty() || p.pos_only > 0 { return self.fail_at(at.0, at.1, "/ must be ahead of *") }
                p.pos_only = p.pos.len();
            } else if self.eat("**") {
                let x = self.param(ann, false)?;
                seen.push(x.name);
                p.kwarg = Some(x);
                self.eat(",");
                if !self.is(end) { return self.fail("arguments cannot follow var-keyword argument") }
                break;
            } else if self.eat("*") {
                if star { return self.fail_at(at.0, at.1, "* argument may appear only once") }
                star = true;
                if self.is(",") {
                    if matches!(self.at(1), Tok::Op(o) if *o == end || *o == "**") { return self.fail("named arguments must follow bare *") }
                } else {
                    if self.is(end) { return self.fail("named arguments must follow bare *") }
                    let x = self.param(ann, false)?;
                    seen.push(x.name);
                    p.vararg = Some(x);
                }
            } else {
                let x = self.param(ann, true)?;
                if seen.contains(&x.name) { return self.fail_at(at.0, at.1, "duplicate argument in function definition") }
                seen.push(x.name);
                if star { p.kwonly.push(x) } else {
                    if x.default.is_some() { defaults = true }
                    else if defaults { return self.fail_at(at.0, at.1, "parameter without a default follows parameter with a default") }
                    p.pos.push(x);
                }
            }
            if !self.eat(",") { break }
        }
        Ok(p)
    }
    fn param(&mut self, ann: bool, default: bool) -> P<Param> {
        let name = self.name()?;
        let ann = if ann && self.eat(":") { if self.eat("*") {} Some(self.test()?) } else { None };
        let default = if default && self.eat("=") { Some(self.test()?) } else { None };
        Ok(Param { name, default, ann })
    }

    fn class(&mut self, decorators: Vec<E>) -> P<Class> {
        self.i += 1;
        let name = self.name()?;
        let id = self.id();
        let tparams = if self.is("[") { self.type_params()? } else { vec![] };
        let args = if self.eat("(") { let a = self.args()?; self.need(")")?; a } else { vec![] };
        let body = self.block()?;
        Ok(Class { id, name, args, tparams, body, decorators })
    }

    fn simple_line(&mut self, out: &mut Vec<S>) -> P<()> {
        loop {
            let (line, col) = self.pos();
            let k = self.simple()?;
            out.push(S { k, line, col });
            if self.eat(";") {
                if matches!(self.cur(), Tok::Newline | Tok::End) { break }
                continue;
            }
            break;
        }
        match self.cur() {
            Tok::Newline => { self.i += 1; Ok(()) }
            Tok::End => Ok(()),
            _ => {
                if self.starts_expr() {
                    // `print "x"` and friends
                    if let (Some(Token { t: Tok::Name(s::print), .. }), true) = (self.i.checked_sub(1).and_then(|i| self.t.get(i)), true) {
                        return self.fail("Missing parentheses in call to 'print'. Did you mean print(...)?");
                    }
                }
                self.fail("invalid syntax")
            }
        }
    }

    fn simple(&mut self) -> P<Sk> {
        let at = self.pos();
        if let Tok::Name(n) = *self.cur() {
            match n {
                s::kw_pass => { self.i += 1; return Ok(Sk::Pass) }
                s::kw_break => { self.i += 1; return Ok(Sk::Break) }
                s::kw_continue => { self.i += 1; return Ok(Sk::Continue) }
                s::kw_return => {
                    self.i += 1;
                    if matches!(self.cur(), Tok::Newline | Tok::End | Tok::Op(";")) { return Ok(Sk::Return(None)) }
                    return Ok(Sk::Return(Some(self.testlist_star()?)));
                }
                s::kw_raise => {
                    self.i += 1;
                    if matches!(self.cur(), Tok::Newline | Tok::End | Tok::Op(";")) { return Ok(Sk::Raise(None, None)) }
                    let e = self.test()?;
                    let c = if self.eat_kw(s::kw_from) { Some(self.test()?) } else { None };
                    return Ok(Sk::Raise(Some(e), c));
                }
                s::kw_global | s::kw_nonlocal => {
                    self.i += 1;
                    let mut names = vec![self.name()?];
                    while self.eat(",") { names.push(self.name()?) }
                    return Ok(if n == s::kw_global { Sk::Global(names) } else { Sk::Nonlocal(names) });
                }
                s::kw_del => {
                    self.i += 1;
                    let mut xs = vec![];
                    loop {
                        let e = self.bitor()?;
                        self.check_target(&e, "delete")?;
                        xs.push(e);
                        if !self.eat(",") || matches!(self.cur(), Tok::Newline | Tok::End) { break }
                    }
                    return Ok(Sk::Del(xs));
                }
                s::kw_assert => {
                    self.i += 1;
                    let e = self.test()?;
                    let m = if self.eat(",") { Some(self.test()?) } else { None };
                    return Ok(Sk::Assert(e, m));
                }
                s::kw_import => {
                    self.i += 1;
                    let mut xs = vec![];
                    loop {
                        let m = self.dotted()?;
                        let a = if self.eat_kw(s::kw_as) { Some(self.name()?) } else { None };
                        xs.push((m, a));
                        if !self.eat(",") { break }
                    }
                    return Ok(Sk::Import(xs));
                }
                s::kw_from => return self.from_import(),
                s::type_ => {
                    if let (Tok::Name(name), true) = (self.at(1).clone(), matches!(self.at(2), Tok::Op("=" | "["))) {
                        if !is_keyword(name) {
                            self.i += 2;
                            let params = if self.is("[") { self.type_params()? } else { vec![] };
                            self.need("=")?;
                            return self.type_alias(name, params);
                        }
                    }
                }
                _ => {}
            }
        }
        let e = self.testlist_star()?;
        if let Tok::Op(o) = *self.cur() {
            let op = match o {
                "+=" => Some(BinOp::Add), "-=" => Some(BinOp::Sub), "*=" => Some(BinOp::Mul), "/=" => Some(BinOp::Div),
                "//=" => Some(BinOp::FloorDiv), "%=" => Some(BinOp::Mod), "**=" => Some(BinOp::Pow), "@=" => Some(BinOp::MatMul),
                "&=" => Some(BinOp::And), "|=" => Some(BinOp::Or), "^=" => Some(BinOp::Xor), "<<=" => Some(BinOp::Shl),
                ">>=" => Some(BinOp::Shr), _ => None,
            };
            if let Some(op) = op {
                if !matches!(e.k, Ek::Name(_) | Ek::Attr(..) | Ek::Index(..)) {
                    return self.fail_at(at.0, at.1, format!("'{}' is an illegal expression for augmented assignment", kind_name(&e)));
                }
                self.i += 1;
                let v = if self.is_kw(s::kw_yield) { self.yield_expr()? } else { self.testlist_star()? };
                return Ok(Sk::Aug(e, op, v));
            }
            if o == ":" {
                if !matches!(e.k, Ek::Name(_) | Ek::Attr(..) | Ek::Index(..)) {
                    return self.fail("invalid syntax");
                }
                self.i += 1;
                let a = self.test()?;
                let v = if self.eat("=") { Some(if self.is_kw(s::kw_yield) { self.yield_expr()? } else { self.testlist_star()? }) } else { None };
                return Ok(Sk::Ann(e, a, v));
            }
            if o == "=" {
                let mut targets = vec![e];
                let mut value = None;
                while self.eat("=") {
                    let v = if self.is_kw(s::kw_yield) { self.yield_expr()? } else { self.testlist_star()? };
                    if let Some(p) = value.replace(v) { targets.push(p) }
                }
                for t in &targets { self.check_target(t, "assign to")? }
                return Ok(Sk::Assign(targets, value.unwrap()));
            }
        }
        Ok(Sk::Expr(e))
    }

    fn dotted(&mut self) -> P<Vec<Sym>> {
        let mut out = vec![self.name()?];
        while self.eat(".") { out.push(self.name()?) }
        Ok(out)
    }

    fn from_import(&mut self) -> P<Sk> {
        self.i += 1;
        let mut level = 0;
        loop {
            if self.eat(".") { level += 1 } else if self.eat("...") { level += 3 } else { break }
        }
        let module = if self.is_kw(s::kw_import) && level > 0 { vec![] } else { self.dotted()? };
        self.need_kw(s::kw_import, "import")?;
        if self.eat("*") { return Ok(Sk::From(module, level, None)) }
        let paren = self.eat("(");
        let mut names = vec![];
        loop {
            let n = self.name()?;
            let a = if self.eat_kw(s::kw_as) { Some(self.name()?) } else { None };
            names.push((n, a));
            if !self.eat(",") || (paren && self.is(")")) { break }
        }
        if paren { self.need(")")? }
        Ok(Sk::From(module, level, Some(names)))
    }

    fn check_target(&self, e: &E, what: &str) -> P<()> {
        match &e.k {
            Ek::Name(_) | Ek::Attr(..) | Ek::Index(..) => Ok(()),
            Ek::Tuple(xs) | Ek::List(xs) => {
                if what == "assign to" && xs.iter().filter(|x| matches!(x.k, Ek::Star(_))).count() > 1 {
                    return self.fail_at(e.line, e.col, "multiple starred expressions in assignment");
                }
                xs.iter().try_for_each(|x| self.check_target(x, what))
            }
            Ek::Star(x) if what == "assign to" => self.check_target(x, what),
            _ => {
                let k = kind_name(e);
                let tail = if what == "assign to" && matches!(e.k, Ek::Call(..) | Ek::Cmp(..) | Ek::Bin(..) | Ek::Un(..)) { " here. Maybe you meant '==' instead of '='?" } else { "" };
                self.fail_at(e.line, e.col, format!("cannot {what} {k}{tail}"))
            }
        }
    }

    // --------------------------------------------------------------------------------------- match

    fn looks_like_match(&self) -> bool {
        // `match subject:` + newline + indent + case; anything else is a name
        match self.at(1) {
            Tok::Op("(" | "[" | "{" | "-" | "*" | "~") | Tok::Int(_) | Tok::Big(_) | Tok::Float(_) | Tok::Imag(_) | Tok::Str(_) | Tok::FStr(_) | Tok::Bytes(_) => {}
            Tok::Name(n) if !is_keyword(*n) || matches!(*n, s::kw_none | s::kw_true | s::kw_false | s::kw_not | s::kw_await | s::kw_lambda) => {}
            _ => return false,
        }
        let (mut d, mut j) = (0i32, self.i + 1);
        while let Some(t) = self.t.get(j) {
            match &t.t {
                Tok::Op("(" | "[" | "{") => d += 1,
                Tok::Op(")" | "]" | "}") => d -= 1,
                Tok::Newline | Tok::End => break,
                _ => {}
            }
            j += 1;
        }
        d == 0
            && matches!(self.t.get(j - 1).map(|t| &t.t), Some(Tok::Op(":")))
            && matches!(self.t.get(j + 1).map(|t| &t.t), Some(Tok::Indent))
            && matches!(self.t.get(j + 2).map(|t| &t.t), Some(Tok::Name(s::case)))
    }

    fn match_stmt(&mut self) -> P<Sk> {
        self.i += 1;
        let subject = self.testlist(true)?;
        self.need(":")?;
        if !matches!(self.cur(), Tok::Newline) || !matches!(self.at(1), Tok::Indent) { return self.fail("invalid syntax") }
        self.i += 2;
        let mut cases = vec![];
        while !matches!(self.cur(), Tok::Dedent | Tok::End) {
            if matches!(self.cur(), Tok::Newline) { self.i += 1; continue }
            let (line, col) = self.pos();
            if !self.eat_kw(s::case) { return self.fail("expected 'case'") }
            let first = self.pat()?;
            let pat = if self.is(",") {
                let mut xs = vec![first];
                while self.eat(",") {
                    if self.is(":") || self.is_kw(s::kw_if) { break }
                    xs.push(self.pat()?);
                }
                Pat::Seq(xs)
            } else { if let Pat::Star(_) = first { Pat::Seq(vec![first]) } else { first } };
            let guard = if self.eat_kw(s::kw_if) { Some(self.named()?) } else { None };
            let body = self.block()?;
            cases.push(Case { pat, guard, body, line, col });
        }
        if matches!(self.cur(), Tok::Dedent) { self.i += 1 }
        Ok(Sk::Match(subject, cases))
    }

    fn pat(&mut self) -> P<Pat> {
        self.depth += 1;
        if self.depth > 90 { return self.fail("too many nested patterns") }
        let r = self.pat_inner();
        self.depth -= 1;
        r
    }
    fn pat_inner(&mut self) -> P<Pat> {
        if self.eat("*") {
            let n = self.name()?;
            return Ok(Pat::Star((n != s::underscore).then_some(n)));
        }
        let first = self.pat_atom()?;
        let mut p = first;
        if self.is("|") {
            let mut xs = vec![p];
            while self.eat("|") { xs.push(self.pat_atom()?) }
            p = Pat::Or(xs);
        }
        if self.eat_kw(s::kw_as) {
            let n = self.name()?;
            p = Pat::As(Box::new(p), n);
        }
        Ok(p)
    }
    fn pat_atom(&mut self) -> P<Pat> {
        let at = self.pos();
        match self.cur().clone() {
            Tok::Name(s::underscore) if !matches!(self.at(1), Tok::Op("." | "(")) => { self.i += 1; Ok(Pat::Wild) }
            Tok::Name(n) if !is_keyword(n) => {
                self.i += 1;
                if !self.is(".") && !self.is("(") { return Ok(Pat::Capture(n)) }
                let mut e = self.mk(Ek::Name(n), at, 0)?;
                while self.eat(".") {
                    let a = self.name()?;
                    let hh = e.h;
                    e = self.mk(Ek::Attr(Box::new(e), a), at, hh)?;
                }
                if !self.eat("(") { return Ok(Pat::Value(e)) }
                let (mut pos, mut kw) = (vec![], vec![]);
                while !self.is(")") {
                    if let (Tok::Name(k), Tok::Op("=")) = (self.cur().clone(), self.at(1)) {
                        self.i += 2;
                        kw.push((k, self.pat()?));
                    } else {
                        if !kw.is_empty() { return self.fail("positional patterns follow keyword patterns") }
                        pos.push(self.pat()?);
                    }
                    if !self.eat(",") { break }
                }
                self.need(")")?;
                Ok(Pat::Class(e, pos, kw))
            }
            Tok::Op(o @ ("(" | "[")) => {
                self.i += 1;
                let close = if o == "(" { ")" } else { "]" };
                let mut xs = vec![];
                let mut comma = o == "[";
                while !self.is(close) {
                    xs.push(self.pat()?);
                    if !self.eat(",") { break }
                    comma = true;
                }
                self.need(close)?;
                if !comma && xs.len() == 1 && !matches!(xs[0], Pat::Star(_)) { return Ok(xs.pop().unwrap()) }
                Ok(Pat::Seq(xs))
            }
            Tok::Op("{") => {
                self.i += 1;
                let (mut xs, mut rest) = (vec![], None);
                while !self.is("}") {
                    if self.eat("**") { rest = Some(self.name()?) } else {
                        let k = self.bitor()?;
                        self.need(":")?;
                        xs.push((k, self.pat()?));
                    }
                    if !self.eat(",") { break }
                }
                self.need("}")?;
                Ok(Pat::Map(xs, rest))
            }
            _ => Ok(Pat::Value(self.arith()?)),
        }
    }

    // --------------------------------------------------------------------------------- expressions

    /// `a, *b, c` or one expression (also `yield`).
    pub fn testlist_star(&mut self) -> P<E> { self.testlist(false) }
    /// `walrus`: `name := value` may stand here without parentheses.
    fn testlist(&mut self, walrus: bool) -> P<E> {
        if self.is_kw(s::kw_yield) { return self.yield_expr() }
        let at = self.pos();
        self.no_walrus(walrus)?;
        let first = self.star_or_named()?;
        if !self.is(",") {
            if matches!(first.k, Ek::Star(_)) && !self.is("=") { return self.fail_at(at.0, at.1, "can't use starred expression here") }
            return Ok(first);
        }
        let mut xs = vec![first];
        while self.eat(",") {
            if matches!(self.cur(), Tok::Newline | Tok::End | Tok::Op(")" | "]" | "}" | "=" | ":" | ";")) { break }
            self.no_walrus(walrus)?;
            xs.push(self.star_or_named()?);
        }
        let hh = hs(&xs);
        self.mk(Ek::Tuple(xs), at, hh)
    }
    fn no_walrus(&mut self, ok: bool) -> P<()> {
        if !ok && matches!((self.cur(), self.at(1)), (Tok::Name(_), Tok::Op(":="))) { self.i += 1; return self.fail("invalid syntax") }
        Ok(())
    }
    fn star_or_named(&mut self) -> P<E> {
        let at = self.pos();
        if self.eat("*") {
            let e = self.bitor()?;
            let hh = e.h;
            return self.mk(Ek::Star(Box::new(e)), at, hh);
        }
        self.named()
    }
    fn yield_expr(&mut self) -> P<E> {
        let at = self.pos();
        self.i += 1;
        if self.eat_kw(s::kw_from) {
            let e = self.test()?;
            let hh = e.h;
            return self.mk(Ek::YieldFrom(Box::new(e)), at, hh);
        }
        if matches!(self.cur(), Tok::Newline | Tok::End | Tok::Op(")" | "]" | "}" | "=" | ";")) { return self.mk(Ek::Yield(None), at, 0) }
        let e = self.testlist_star()?;
        let hh = e.h;
        self.mk(Ek::Yield(Some(Box::new(e))), at, hh)
    }

    /// A test, with `name := value` allowed.
    fn named(&mut self) -> P<E> {
        if let (Tok::Name(n), Tok::Op(":=")) = (self.cur().clone(), self.at(1)) {
            if is_keyword(n) { return self.fail("invalid syntax") }
            let at = self.pos();
            self.i += 2;
            let v = self.test()?;
            let hh = v.h;
            return self.mk(Ek::Walrus(n, Box::new(v)), at, hh);
        }
        self.test()
    }

    pub fn test(&mut self) -> P<E> {
        self.depth += 1;
        if self.depth > 90 { return self.fail("too many nested parentheses") }
        let r = self.test_inner();
        self.depth -= 1;
        r
    }
    fn test_inner(&mut self) -> P<E> {
        let at = self.pos();
        if self.is_kw(s::kw_lambda) {
            self.i += 1;
            let id = self.id();
            let params = self.params(":", false)?;
            self.need(":")?;
            let e = self.test()?;
            let hh = e.h;
            let (line, col) = (e.line, e.col);
            let f = Func { id, name: s::lambda_name, params, body: vec![S { k: Sk::Return(Some(e)), line, col }], is_async: false, is_lambda: true, decorators: vec![], returns: None, tparams: vec![] };
            return self.mk(Ek::Lambda(Box::new(f)), at, hh);
        }
        let e = self.or_test()?;
        if self.is_kw(s::kw_if) {
            self.i += 1;
            let c = self.or_test()?;
            if !self.eat_kw(s::kw_else) { return self.fail_at(at.0, at.1, "expected 'else' after 'if' expression") }
            let o = self.test()?;
            let hh = h(&[&e, &c, &o]);
            return self.mk(Ek::IfExp(Box::new((c, e, o))), at, hh);
        }
        Ok(e)
    }
    fn or_test(&mut self) -> P<E> {
        let at = self.pos();
        let e = self.and_test()?;
        if !self.is_kw(s::kw_or) { return Ok(e) }
        let mut xs = vec![e];
        while self.eat_kw(s::kw_or) { xs.push(self.and_test()?) }
        let hh = hs(&xs);
        self.mk(Ek::Bool(false, xs), at, hh)
    }
    fn and_test(&mut self) -> P<E> {
        let at = self.pos();
        let e = self.not_test()?;
        if !self.is_kw(s::kw_and) { return Ok(e) }
        let mut xs = vec![e];
        while self.eat_kw(s::kw_and) { xs.push(self.not_test()?) }
        let hh = hs(&xs);
        self.mk(Ek::Bool(true, xs), at, hh)
    }
    fn not_test(&mut self) -> P<E> {
        let at = self.pos();
        let mut n = 0;
        while self.eat_kw(s::kw_not) { n += 1 }
        let mut e = self.comparison()?;
        for _ in 0..n { let hh = e.h; e = self.mk(Ek::Un(UnOp::Not, Box::new(e)), at, hh)? }
        Ok(e)
    }
    fn comparison(&mut self) -> P<E> {
        let at = self.pos();
        let e = self.bitor()?;
        let mut ops = vec![];
        loop {
            let op = match self.cur() {
                Tok::Op("<") => CmpOp::Lt, Tok::Op("<=") => CmpOp::Le, Tok::Op(">") => CmpOp::Gt, Tok::Op(">=") => CmpOp::Ge,
                Tok::Op("==") => CmpOp::Eq, Tok::Op("!=") => CmpOp::Ne,
                Tok::Name(s::kw_in) => CmpOp::In,
                Tok::Name(s::kw_is) => { if matches!(self.at(1), Tok::Name(s::kw_not)) { self.i += 1; CmpOp::IsNot } else { CmpOp::Is } }
                Tok::Name(s::kw_not) if matches!(self.at(1), Tok::Name(s::kw_in)) => { self.i += 1; CmpOp::NotIn }
                _ => break,
            };
            self.i += 1;
            ops.push((op, self.bitor()?));
        }
        if ops.is_empty() { return Ok(e) }
        let hh = ops.iter().map(|o| o.1.h).max().unwrap_or(0).max(e.h);
        self.mk(Ek::Cmp(Box::new(e), ops), at, hh)
    }
    fn bitor(&mut self) -> P<E> { self.binary(0) }
    fn arith(&mut self) -> P<E> { self.binary(4) }

    /// Precedence climbing over `| ^ & <<>> +- */`.
    fn binary(&mut self, min: u8) -> P<E> {
        let at = self.pos();
        let mut l = self.unary()?;
        loop {
            let (p, op) = match self.cur() {
                Tok::Op(o) => match *o {
                    "|" => (0, BinOp::Or), "^" => (1, BinOp::Xor), "&" => (2, BinOp::And), "<<" => (3, BinOp::Shl), ">>" => (3, BinOp::Shr),
                    "+" => (4, BinOp::Add), "-" => (4, BinOp::Sub), "*" => (5, BinOp::Mul), "/" => (5, BinOp::Div),
                    "//" => (5, BinOp::FloorDiv), "%" => (5, BinOp::Mod), "@" => (5, BinOp::MatMul), _ => return Ok(l),
                },
                _ => return Ok(l),
            };
            if p < min { return Ok(l) }
            self.i += 1;
            let r = self.binary(p + 1)?;
            // adjacent constants stay as they are; the compiler folds them
            let hh = h(&[&l, &r]);
            l = self.mk(Ek::Bin(op, Box::new(l), Box::new(r)), at, hh)?;
        }
    }
    fn unary(&mut self) -> P<E> {
        let at = self.pos();
        let mut ops = vec![];
        loop {
            let o = match self.cur() { Tok::Op("-") => UnOp::Neg, Tok::Op("+") => UnOp::Pos, Tok::Op("~") => UnOp::Inv, _ => break };
            self.i += 1;
            ops.push(o);
            if ops.len() > 200 { return self.fail("too many nested expressions") }
        }
        let mut e = self.power()?;
        while let Some(o) = ops.pop() {
            e = match (o, &e.k) {
                (UnOp::Neg, Ek::Const(K::Int(n))) if *n > 0 => self.mk(Ek::Const(K::Int(-n)), at, 0)?,
                (UnOp::Neg, Ek::Const(K::Float(f))) if f.is_sign_positive() => self.mk(Ek::Const(K::Float(-f)), at, 0)?,
                _ => { let hh = e.h; self.mk(Ek::Un(o, Box::new(e)), at, hh)? }
            };
        }
        Ok(e)
    }
    fn power(&mut self) -> P<E> {
        let at = self.pos();
        let b = if self.eat_kw(s::kw_await) {
            let e = self.postfix()?;
            let hh = e.h;
            self.mk(Ek::Await(Box::new(e)), at, hh)?
        } else { self.postfix()? };
        if self.eat("**") {
            self.depth += 1;
            if self.depth > 90 { return self.fail("too many nested expressions") }
            let e = self.unary()?;
            self.depth -= 1;
            let hh = h(&[&b, &e]);
            return self.mk(Ek::Bin(BinOp::Pow, Box::new(b), Box::new(e)), at, hh);
        }
        Ok(b)
    }
    fn postfix(&mut self) -> P<E> {
        let mut e = self.atom()?;
        loop {
            let at = self.pos();
            let start = (e.line, e.col);
            if self.eat(".") {
                let n = match self.cur() {
                    Tok::Name(n) if !is_keyword(*n) => *n,
                    _ => return self.fail("invalid syntax"),
                };
                self.i += 1;
                let hh = e.h;
                e = self.mk(Ek::Attr(Box::new(e), n), (at.0, at.1 + 1), hh)?;
            } else if self.eat("(") {
                let args = self.args()?;
                if !self.is(")") && self.starts_expr() { return self.fail("invalid syntax. Perhaps you forgot a comma?") }
                self.need(")")?;
                let hh = args.iter().map(|a| match a { Arg::Pos(x) | Arg::Star(x) | Arg::Kw(_, x) | Arg::DStar(x) => x.h }).max().unwrap_or(0).max(e.h);
                e = self.mk(Ek::Call(Box::new(e), args), start, hh)?;
            } else if self.eat("[") {
                let i = self.subscript()?;
                self.need("]")?;
                let hh = h(&[&e, &i]);
                e = self.mk(Ek::Index(Box::new(e), Box::new(i)), start, hh)?;
            } else { return Ok(e) }
        }
    }

    pub fn args(&mut self) -> P<Vec<Arg>> {
        let mut out = vec![];
        let (mut kw, mut dstar) = (false, false);
        while !self.is(")") {
            let at = self.pos();
            if self.eat("**") { out.push(Arg::DStar(self.test()?)); dstar = true }
            else if self.eat("*") {
                if dstar { return self.fail_at(at.0, at.1, "iterable argument unpacking follows keyword argument unpacking") }
                out.push(Arg::Star(self.test()?));
            } else if let (Tok::Name(n), Tok::Op("=")) = (self.cur().clone(), self.at(1)) {
                if is_keyword(n) { return self.fail(format!("cannot assign to {}", match n { s::kw_true => "True", s::kw_false => "False", _ => "None" })) }
                if out.iter().any(|a| matches!(a, Arg::Kw(k, _) if *k == n)) { return self.fail("keyword argument repeated") }
                self.i += 2;
                out.push(Arg::Kw(n, self.test()?));
                kw = true;
            } else {
                let e = self.named()?;
                if self.is_kw(s::kw_for) || (self.is_kw(s::kw_async) && matches!(self.at(1), Tok::Name(s::kw_for))) {
                    let g = self.comp(CompKind::Gen, e, None, at)?;
                    if !out.is_empty() || !self.is(")") { return self.fail_at(at.0, at.1, "Generator expression must be parenthesized") }
                    out.push(Arg::Pos(g));
                    return Ok(out);
                }
                if dstar { return self.fail_at(at.0, at.1, "positional argument follows keyword argument unpacking") }
                if kw { return self.fail_at(at.0, at.1, "positional argument follows keyword argument") }
                if self.is("=") { return self.fail_at(at.0, at.1, "expression cannot contain assignment, perhaps you meant \"==\"?") }
                out.push(Arg::Pos(e));
            }
            if !self.eat(",") { break }
        }
        Ok(out)
    }

    fn subscript(&mut self) -> P<E> {
        let at = self.pos();
        let first = self.slice()?;
        if !self.is(",") { return Ok(first) }
        let mut xs = vec![first];
        while self.eat(",") { if self.is("]") { break } xs.push(self.slice()?) }
        let hh = hs(&xs);
        self.mk(Ek::Tuple(xs), at, hh)
    }
    fn slice(&mut self) -> P<E> {
        let at = self.pos();
        if self.is("*") { return self.star_or_named() }
        let a = if self.is(":") { None } else { Some(self.named()?) };
        if !self.is(":") { return Ok(a.unwrap()) }
        self.i += 1;
        let b = if self.is(":") || self.is("]") || self.is(",") { None } else { Some(self.test()?) };
        let c = if self.eat(":") && !self.is("]") && !self.is(",") { Some(self.test()?) } else { None };
        let hh = [&a, &b, &c].iter().filter_map(|x| x.as_ref().map(|e| e.h)).max().unwrap_or(0);
        self.mk(Ek::Slice(a.map(Box::new), b.map(Box::new), c.map(Box::new)), at, hh)
    }

    fn comp(&mut self, kind: CompKind, elt: E, val: Option<E>, at: (u32, u32)) -> P<E> {
        let id = self.id();
        let mut gens = vec![];
        loop {
            let is_async = self.is_kw(s::kw_async) && matches!(self.at(1), Tok::Name(s::kw_for));
            if is_async { self.i += 1 }
            if !self.eat_kw(s::kw_for) { break }
            let target = self.target_list()?;
            self.need_kw(s::kw_in, "in")?;
            let iter = self.or_test()?;
            let mut ifs = vec![];
            while self.eat_kw(s::kw_if) { ifs.push(self.comp_cond()?) }
            gens.push(CompFor { target, iter, ifs, is_async });
        }
        let mut hh = elt.h.max(val.as_ref().map_or(0, |v| v.h));
        for g in &gens { hh = hh.max(g.iter.h).max(hs(&g.ifs)) }
        self.mk(Ek::Comp(Box::new(Comp { id, kind, elt, val, gens })), at, hh)
    }
    fn comp_cond(&mut self) -> P<E> {
        if let (Tok::Name(n), Tok::Op(":=")) = (self.cur().clone(), self.at(1)) {
            if !is_keyword(n) { return self.named() }
        }
        self.or_test()
    }

    fn atom(&mut self) -> P<E> {
        let at = self.pos();
        match self.cur().clone() {
            Tok::Name(n) => {
                let k = match n {
                    s::kw_none => Ek::Const(K::None),
                    s::kw_true => Ek::Const(K::Bool(true)),
                    s::kw_false => Ek::Const(K::Bool(false)),
                    s::kw_yield => return self.yield_expr(),
                    s::kw_lambda | s::kw_not => return self.fail("invalid syntax"),
                    n if is_keyword(n) => return self.fail("invalid syntax"),
                    n => Ek::Name(n),
                };
                self.i += 1;
                self.mk(k, at, 0)
            }
            Tok::Int(n) => { self.i += 1; self.mk(Ek::Const(K::Int(n)), at, 0) }
            Tok::Big(n) => { self.i += 1; self.mk(Ek::Const(K::Big(n)), at, 0) }
            Tok::Imag(n) => { self.i += 1; self.mk(Ek::Const(K::Imag(n)), at, 0) }
            Tok::Float(n) => { self.i += 1; self.mk(Ek::Const(K::Float(n)), at, 0) }
            Tok::Op("...") => { self.i += 1; self.mk(Ek::Const(K::Ellipsis), at, 0) }
            Tok::Str(_) | Tok::FStr(_) => self.strings(at),
            Tok::Bytes(b) => {
                self.i += 1;
                let mut b = b;
                while let Tok::Bytes(c) = self.cur() { b.extend_from_slice(c); self.i += 1 }
                if matches!(self.cur(), Tok::Str(_) | Tok::FStr(_)) { return self.fail_at(at.0, at.1, "cannot mix bytes and nonbytes literals") }
                self.mk(Ek::Const(K::Bytes(b)), at, 0)
            }
            Tok::Op("(") => {
                self.i += 1;
                if self.eat(")") { return self.mk(Ek::Tuple(vec![]), at, 0) }
                if self.is_kw(s::kw_yield) { let e = self.yield_expr()?; self.need(")")?; return Ok(e) }
                let e = self.star_or_named()?;
                if self.is_kw(s::kw_for) || self.is_kw(s::kw_async) {
                    let g = self.comp(CompKind::Gen, e, None, at)?;
                    self.need(")")?;
                    return Ok(g);
                }
                if self.is(",") {
                    let mut xs = vec![e];
                    while self.eat(",") { if self.is(")") { break } xs.push(self.star_or_named()?) }
                    self.need(")")?;
                    let hh = hs(&xs);
                    return self.mk(Ek::Tuple(xs), at, hh);
                }
                if matches!(e.k, Ek::Star(_)) { return self.fail_at(at.0, at.1, "cannot use starred expression here") }
                self.need(")")?;
                Ok(e)
            }
            Tok::Op("[") => {
                self.i += 1;
                if self.eat("]") { return self.mk(Ek::List(vec![]), at, 0) }
                let e = self.star_or_named()?;
                if self.is_kw(s::kw_for) || self.is_kw(s::kw_async) {
                    let g = self.comp(CompKind::List, e, None, at)?;
                    self.need("]")?;
                    return Ok(g);
                }
                let mut xs = vec![e];
                while self.eat(",") { if self.is("]") { break } xs.push(self.star_or_named()?) }
                self.need("]")?;
                let hh = hs(&xs);
                self.mk(Ek::List(xs), at, hh)
            }
            Tok::Op("{") => {
                self.i += 1;
                if self.eat("}") { return self.mk(Ek::Dict(vec![]), at, 0) }
                if self.is("**") || !self.is("*") {
                    // dict or set
                    let first = if self.eat("**") { (None, self.bitor()?) } else {
                        let k = self.named()?;
                        if !self.is(":") { return self.set_rest(k, at) }
                        self.i += 1;
                        (Some(k), self.test()?)
                    };
                    if self.is_kw(s::kw_for) || self.is_kw(s::kw_async) {
                        let (Some(k), v) = first else { return self.fail("dict unpacking cannot be used in dict comprehension") };
                        let g = self.comp(CompKind::Dict, k, Some(v), at)?;
                        self.need("}")?;
                        return Ok(g);
                    }
                    let mut xs = vec![first];
                    while self.eat(",") {
                        if self.is("}") { break }
                        if self.eat("**") { xs.push((None, self.bitor()?)); continue }
                        let k = self.test()?;
                        self.need(":")?;
                        xs.push((Some(k), self.test()?));
                    }
                    self.need("}")?;
                    let hh = xs.iter().map(|(k, v)| v.h.max(k.as_ref().map_or(0, |k| k.h))).max().unwrap_or(0);
                    return self.mk(Ek::Dict(xs), at, hh);
                }
                let e = self.star_or_named()?;
                self.set_rest(e, at)
            }
            Tok::Newline | Tok::End => self.fail("invalid syntax"),
            Tok::Indent => self.fail_kind("IndentationError", "unexpected indent"),
            _ => self.fail("invalid syntax"),
        }
    }
    fn set_rest(&mut self, e: E, at: (u32, u32)) -> P<E> {
        if self.is_kw(s::kw_for) || self.is_kw(s::kw_async) {
            let g = self.comp(CompKind::Set, e, None, at)?;
            self.need("}")?;
            return Ok(g);
        }
        let mut xs = vec![e];
        while self.eat(",") { if self.is("}") { break } xs.push(self.star_or_named()?) }
        self.need("}")?;
        let hh = hs(&xs);
        self.mk(Ek::Set(xs), at, hh)
    }

    fn strings(&mut self, at: (u32, u32)) -> P<E> {
        let mut parts: Vec<FPart> = vec![];
        let mut is_f = false;
        fn lit(parts: &mut Vec<FPart>, s: &str) {
            if let Some(FPart::Lit(l)) = parts.last_mut() { l.push_str(s) } else { parts.push(FPart::Lit(s.into())) }
        }
        loop {
            match self.cur().clone() {
                Tok::Str(x) => lit(&mut parts, &x),
                Tok::FStr(fs) => {
                    is_f = true;
                    for p in self.fparts(fs)? {
                        match p { FPart::Lit(l) => lit(&mut parts, &l), p => parts.push(p) }
                    }
                }
                Tok::Bytes(_) => return self.fail_at(at.0, at.1, "cannot mix bytes and nonbytes literals"),
                _ => break,
            }
            self.i += 1;
        }
        if !is_f {
            let s = match parts.pop() { Some(FPart::Lit(l)) => l, _ => String::new() };
            return self.mk(Ek::Const(K::Str(s.into())), at, 0);
        }
        let hh = fh(&parts);
        self.mk(Ek::FStr(parts), at, hh)
    }

    fn fparts(&mut self, fs: Vec<FTok>) -> P<Vec<FPart>> {
        let mut out = vec![];
        for f in fs {
            match f {
                FTok::Lit(l) => out.push(FPart::Lit(l)),
                FTok::Expr { toks, conv, spec, debug } => {
                    // parse the sub-tokens with this parser (shared ids and depth)
                    let saved = (std::mem::replace(&mut self.t, toks), std::mem::replace(&mut self.i, 0));
                    let r = (|| {
                        self.depth += 1;
                        if self.depth > 90 { return self.fail("too many nested f-strings") }
                        let e = self.testlist_star()?;
                        if !matches!(self.cur(), Tok::Newline) { return self.fail("f-string: invalid syntax. Perhaps you forgot a comma?") }
                        self.depth -= 1;
                        Ok(e)
                    })();
                    (self.t, self.i) = saved;
                    let e = r?;
                    let spec = self.fparts(spec)?;
                    if let Some(d) = &debug { out.push(FPart::Lit(d.clone())) }
                    out.push(FPart::Expr { e: Box::new(e), conv, spec, debug });
                }
            }
        }
        Ok(out)
    }
}

fn fh(parts: &[FPart]) -> u16 {
    parts.iter().map(|p| match p { FPart::Lit(_) => 0, FPart::Expr { e, spec, .. } => e.h.max(fh(spec)) }).max().unwrap_or(0)
}

fn kind_name(e: &E) -> &'static str {
    match &e.k {
        Ek::Const(K::None) => "None",
        Ek::Const(K::Bool(true)) => "True",
        Ek::Const(K::Bool(false)) => "False",
        Ek::Const(K::Ellipsis) => "ellipsis",
        Ek::Const(_) => "literal",
        Ek::Call(..) => "function call",
        Ek::Bin(..) | Ek::Un(..) | Ek::Bool(..) => "expression",
        Ek::Cmp(..) => "comparison",
        Ek::Dict(_) => "dict literal",
        Ek::Set(_) => "set display",
        Ek::FStr(_) => "f-string expression",
        Ek::Lambda(_) => "lambda",
        Ek::IfExp(_) => "conditional expression",
        Ek::Comp(c) => match c.kind { CompKind::List => "list comprehension", CompKind::Set => "set comprehension", CompKind::Dict => "dict comprehension", CompKind::Gen => "generator expression" },
        Ek::Yield(_) | Ek::YieldFrom(_) => "yield expression",
        Ek::Await(_) => "await expression",
        Ek::Walrus(..) => "named expression",
        Ek::Star(_) => "starred",
        Ek::Tuple(_) => "tuple",
        Ek::List(_) => "list",
        _ => "expression",
    }
}
