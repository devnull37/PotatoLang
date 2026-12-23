//! The syntax tree as nested tuples `(class name, line, column, fields...)`, from which the
//! `ast` module builds its node objects. The parser's depth limits bound the recursion here.
use crate::ast::*;
use crate::sym::{s, Interner};
use crate::val::{const_val, Val};

pub struct Tree<'a> { pub names: &'a Interner, pub nodes: u64 }

fn opt(v: Option<Val>) -> Val { v.unwrap_or(Val::None) }

/// The value of a function that only gives a value.
fn given(b: &[S]) -> Option<&E> { match b { [S { k: Sk::Return(v), .. }] => v.as_ref(), _ => None } }

impl Tree<'_> {
    fn node(&mut self, kind: &str, line: u32, col: u32, fields: Vec<Val>) -> Val {
        self.nodes += 1;
        let mut v = vec![Val::str(kind), Val::Int(line as i64), Val::Int(col.saturating_sub(1) as i64)];
        v.extend(fields);
        Val::tuple(v)
    }
    fn name(&self, n: crate::sym::Sym) -> Val { Val::str(self.names.name(n)) }
    fn names_list(&self, ns: &[crate::sym::Sym]) -> Val { Val::list(ns.iter().map(|n| self.name(*n)).collect()) }
    fn types(&mut self, ts: &[TParam], line: u32, col: u32) -> Val { Val::list(ts.iter().map(|t| self.type_param(t.name, t.make.as_ref(), line, col)).collect()) }
    /// `make` is the call of `__type_param__` (see `TParam`), or `None` for a plain `T`.
    fn type_param(&mut self, n: crate::sym::Sym, make: Option<&E>, line: u32, col: u32) -> Val {
        let name = self.name(n);
        let (mut shape, mut bound, mut default) = (4, None, None);
        if let Some(E { k: Ek::Call(_, a), .. }) = make {
            if let Some(Arg::Pos(E { k: Ek::Const(K::Int(n)), .. })) = a.first() { shape = *n }
            let get = |i: usize| match a.get(i) { Some(Arg::Pos(E { k: Ek::Lambda(f), .. })) => given(&f.body), _ => None };
            (bound, default) = (if matches!(shape, 0 | 3) { get(1) } else { None }, get(2));
        }
        let default = self.oexpr(default);
        match shape {
            1 => self.node("TypeVarTuple", line, col, vec![name, default]),
            2 => self.node("ParamSpec", line, col, vec![name, default]),
            _ => { let bound = self.oexpr(bound); self.node("TypeVar", line, col, vec![name, bound, default]) }
        }
    }
    fn exprs(&mut self, xs: &[E]) -> Val { Val::list(xs.iter().map(|x| self.expr(x)).collect()) }
    fn oexpr(&mut self, x: Option<&E>) -> Val { opt(x.map(|x| self.expr(x))) }
    pub fn body(&mut self, b: &[S]) -> Val { Val::list(b.iter().map(|x| self.stmt(x)).collect()) }

    fn args(&mut self, args: &[Arg]) -> (Val, Val) {
        let (mut pos, mut kw) = (vec![], vec![]);
        for a in args {
            match a {
                Arg::Pos(e) => pos.push(self.expr(e)),
                Arg::Star(e) => { let v = self.expr(e); pos.push(self.node("Starred", e.line, e.col, vec![v])) }
                Arg::Kw(n, e) => { let (n, v) = (self.name(*n), self.expr(e)); kw.push(self.node("keyword", e.line, e.col, vec![n, v])) }
                Arg::DStar(e) => { let v = self.expr(e); kw.push(self.node("keyword", e.line, e.col, vec![Val::None, v])) }
            }
        }
        (Val::list(pos), Val::list(kw))
    }

    fn param(&mut self, p: &Param, line: u32, col: u32) -> Val {
        let (n, a) = (self.name(p.name), self.oexpr(p.ann.as_ref()));
        let (line, col) = p.ann.as_ref().map_or((line, col), |a| (a.line, col));
        self.node("arg", line, col, vec![n, a])
    }

    fn params(&mut self, p: &Params, line: u32, col: u32) -> Val {
        let at = p.pos_only.min(p.pos.len());
        let posonly = Val::list(p.pos[..at].iter().map(|x| self.param(x, line, col)).collect());
        let pos = Val::list(p.pos[at..].iter().map(|x| self.param(x, line, col)).collect());
        let vararg = opt(p.vararg.as_ref().map(|x| self.param(x, line, col)));
        let kwonly = Val::list(p.kwonly.iter().map(|x| self.param(x, line, col)).collect());
        let kwdefaults = Val::list(p.kwonly.iter().map(|x| self.oexpr(x.default.as_ref())).collect());
        let kwarg = opt(p.kwarg.as_ref().map(|x| self.param(x, line, col)));
        let defaults = Val::list(p.pos.iter().filter_map(|x| x.default.as_ref()).map(|d| self.expr(d)).collect());
        self.node("arguments", line, col, vec![posonly, pos, vararg, kwonly, kwdefaults, kwarg, defaults])
    }

    fn comps(&mut self, gens: &[CompFor]) -> Val {
        Val::list(gens.iter().map(|g| { let f = vec![self.expr(&g.target), self.expr(&g.iter), self.exprs(&g.ifs), Val::Int(g.is_async as i64)]; self.node("comprehension", g.target.line, g.target.col, f) }).collect())
    }

    fn joined(&mut self, parts: &[FPart], line: u32, col: u32) -> Val {
        let (mut out, mut text) = (vec![], String::new());
        for p in parts {
            match p {
                FPart::Lit(l) => text.push_str(l),
                FPart::Expr { e, conv, spec, debug } => {
                    if !text.is_empty() { let t = Val::str(std::mem::take(&mut text).as_str()); out.push(self.node("Constant", line, col, vec![t])) }
                    let v = self.expr(e);
                    let conv = match conv { Some(c) => *c as i64, None if debug.is_some() && spec.is_empty() => 'r' as i64, None => -1 };
                    let spec = if spec.is_empty() { Val::None } else { self.joined(spec, e.line, e.col) };
                    out.push(self.node("FormattedValue", e.line, e.col, vec![v, Val::Int(conv), spec]));
                }
            }
        }
        if !text.is_empty() { let t = Val::str(text.as_str()); out.push(self.node("Constant", line, col, vec![t])) }
        let out = Val::list(out);
        self.node("JoinedStr", line, col, vec![out])
    }

    pub fn expr(&mut self, e: &E) -> Val {
        let (l, c) = (e.line, e.col);
        let (kind, f) = match &e.k {
            // (the parser joins a minus sign and its number)
            Ek::Const(K::Int(n)) if *n < 0 => { let v = self.node("Constant", l, c + 1, vec![Val::Int(-n)]); ("UnaryOp", vec![Val::str("USub"), v]) }
            Ek::Const(K::Float(x)) if x.is_sign_negative() => { let v = self.node("Constant", l, c + 1, vec![const_val(&K::Float(-x))]); ("UnaryOp", vec![Val::str("USub"), v]) }
            Ek::Const(k) => ("Constant", vec![const_val(k)]),
            Ek::Name(n) => ("Name", vec![self.name(*n)]),
            Ek::FStr(parts) => return self.joined(parts, l, c),
            Ek::Bin(op, a, b) => ("BinOp", vec![self.expr(a), Val::str(bin_name(*op)), self.expr(b)]),
            Ek::Un(op, a) => ("UnaryOp", vec![Val::str(match op { UnOp::Neg => "USub", UnOp::Pos => "UAdd", UnOp::Inv => "Invert", UnOp::Not => "Not" }), self.expr(a)]),
            Ek::Bool(and, xs) => ("BoolOp", vec![Val::str(if *and { "And" } else { "Or" }), self.exprs(xs)]),
            Ek::Cmp(a, rest) => {
                let ops = Val::list(rest.iter().map(|(op, _)| Val::str(cmp_name(*op))).collect());
                let right = Val::list(rest.iter().map(|(_, x)| self.expr(x)).collect());
                ("Compare", vec![self.expr(a), ops, right])
            }
            Ek::Call(f, args) => { let f = self.expr(f); let (a, k) = self.args(args); ("Call", vec![f, a, k]) }
            Ek::Attr(a, n) => ("Attribute", vec![self.expr(a), self.name(*n)]),
            Ek::Index(a, i) => {
                let a = self.expr(a);
                let index = self.expr(i);
                // `x[*a]` takes a tuple.
                let index = if matches!(i.k, Ek::Star(_)) { let v = Val::list(vec![index]); self.node("Tuple", i.line, i.col, vec![v]) } else { index };
                ("Subscript", vec![a, index])
            }
            Ek::Slice(a, b, s) => ("Slice", vec![self.oexpr(a.as_deref()), self.oexpr(b.as_deref()), self.oexpr(s.as_deref())]),
            Ek::List(xs) => ("List", vec![self.exprs(xs)]),
            Ek::Tuple(xs) => ("Tuple", vec![self.exprs(xs)]),
            Ek::Set(xs) => ("Set", vec![self.exprs(xs)]),
            Ek::Dict(ps) => { let k = Val::list(ps.iter().map(|(k, _)| self.oexpr(k.as_ref())).collect()); let v = Val::list(ps.iter().map(|(_, v)| self.expr(v)).collect()); ("Dict", vec![k, v]) }
            Ek::Star(x) => ("Starred", vec![self.expr(x)]),
            Ek::Lambda(f) => {
                let a = self.params(&f.params, l, c);
                let body = match f.body.first().map(|s| &s.k) { Some(Sk::Return(Some(x))) => self.expr(x), _ => Val::None };
                ("Lambda", vec![a, body])
            }
            Ek::IfExp(t) => ("IfExp", vec![self.expr(&t.0), self.expr(&t.1), self.expr(&t.2)]),
            Ek::Comp(k) => {
                let elt = self.expr(&k.elt);
                match k.kind {
                    CompKind::Dict => { let v = self.oexpr(k.val.as_ref()); ("DictComp", vec![elt, v, self.comps(&k.gens)]) }
                    kind => (match kind { CompKind::List => "ListComp", CompKind::Set => "SetComp", _ => "GeneratorExp" }, vec![elt, self.comps(&k.gens)]),
                }
            }
            Ek::Yield(x) => ("Yield", vec![self.oexpr(x.as_deref())]),
            Ek::YieldFrom(x) => ("YieldFrom", vec![self.expr(x)]),
            Ek::Await(x) => ("Await", vec![self.expr(x)]),
            Ek::Walrus(n, x) => { let n = self.name(*n); let t = self.node("Name", l, c, vec![n]); ("NamedExpr", vec![t, self.expr(x)]) }
        };
        self.node(kind, l, c, f)
    }

    fn pattern(&mut self, p: &Pat, l: u32, c: u32) -> Val {
        let (kind, f) = match p {
            Pat::Wild => ("MatchAs", vec![Val::None, Val::None]),
            Pat::Capture(n) => ("MatchAs", vec![Val::None, self.name(*n)]),
            Pat::Value(e) => match &e.k {
                Ek::Const(k @ (K::None | K::Bool(_))) => ("MatchSingleton", vec![const_val(k)]),
                _ => ("MatchValue", vec![self.expr(e)]),
            },
            Pat::Seq(ps) => ("MatchSequence", vec![self.patterns(ps, l, c)]),
            Pat::Star(n) => ("MatchStar", vec![opt(n.map(|n| self.name(n)))]),
            Pat::Map(ps, rest) => {
                let k = Val::list(ps.iter().map(|(k, _)| self.expr(k)).collect());
                let v = Val::list(ps.iter().map(|(_, v)| self.pattern(v, l, c)).collect());
                ("MatchMapping", vec![k, v, opt(rest.map(|n| self.name(n)))])
            }
            Pat::Class(cls, pos, kw) => {
                let cls = self.expr(cls);
                let pos = self.patterns(pos, l, c);
                let names = Val::list(kw.iter().map(|(n, _)| self.name(*n)).collect());
                let pats = Val::list(kw.iter().map(|(_, p)| self.pattern(p, l, c)).collect());
                ("MatchClass", vec![cls, pos, names, pats])
            }
            Pat::Or(ps) => ("MatchOr", vec![self.patterns(ps, l, c)]),
            Pat::As(p, n) => ("MatchAs", vec![self.pattern(p, l, c), self.name(*n)]),
        };
        self.node(kind, l, c, f)
    }
    fn patterns(&mut self, ps: &[Pat], l: u32, c: u32) -> Val { Val::list(ps.iter().map(|p| self.pattern(p, l, c)).collect()) }

    pub fn stmt(&mut self, st: &S) -> Val {
        let (l, c) = (st.line, st.col);
        let (kind, f) = match &st.k {
            Sk::Expr(e) => ("Expr", vec![self.expr(e)]),
            // (how the parser writes `type N[T] = v`)
            Sk::Assign(t, E { k: Ek::Call(f, a), .. }) if matches!(f.k, Ek::Name(s::__type_alias__)) => {
                let (Some(Ek::Name(n)), Some(Arg::Pos(E { k: Ek::Lambda(f), .. }))) = (t.first().map(|t| &t.k), a.first()) else { return Val::None };
                let made = match a.get(1) { Some(Arg::Pos(E { k: Ek::Tuple(xs), .. })) => &xs[..], _ => &[] };
                let types = f.params.pos.iter().enumerate().map(|(i, p)| self.type_param(p.name, made.get(i), l, c)).collect();
                ("TypeAlias", vec![self.name(*n), Val::list(types), self.oexpr(given(&f.body))])
            }
            Sk::Assign(t, v) => ("Assign", vec![self.exprs(t), self.expr(v)]),
            Sk::Aug(t, op, v) => ("AugAssign", vec![self.expr(t), Val::str(bin_name(*op)), self.expr(v)]),
            Sk::Ann(t, a, v) => ("AnnAssign", vec![self.expr(t), self.expr(a), self.oexpr(v.as_ref()), Val::Int(matches!(t.k, Ek::Name(_)) as i64)]),
            Sk::If(arms, orelse) => {
                let mut tail = self.body(orelse);
                for (i, (test, body)) in arms.iter().enumerate().rev() {
                    let f = vec![self.expr(test), self.body(body), tail];
                    let (l, c) = if i == 0 { (l, c) } else { (test.line, test.col.saturating_sub(5).max(1)) };
                    let n = self.node("If", l, c, f);
                    if i == 0 { return n }
                    tail = Val::list(vec![n]);
                }
                ("Pass", vec![])
            }
            Sk::While(t, b, o) => ("While", vec![self.expr(t), self.body(b), self.body(o)]),
            Sk::For { target, iter, body, orelse, is_async } => (if *is_async { "AsyncFor" } else { "For" }, vec![self.expr(target), self.expr(iter), self.body(body), self.body(orelse)]),
            Sk::Def(f) => {
                let (name, args, body) = (self.name(f.name), self.params(&f.params, l, c), self.body(&f.body));
                let (decs, ret, tp) = (self.exprs(&f.decorators), self.oexpr(f.returns.as_ref()), self.types(&f.tparams, l, c));
                (if f.is_async { "AsyncFunctionDef" } else { "FunctionDef" }, vec![name, args, body, decs, ret, Val::None, tp])
            }
            Sk::Class(k) => {
                let name = self.name(k.name);
                let (bases, kws) = self.args(&k.args);
                ("ClassDef", vec![name, bases, kws, self.body(&k.body), self.exprs(&k.decorators), self.types(&k.tparams, l, c)])
            }
            Sk::Return(v) => ("Return", vec![self.oexpr(v.as_ref())]),
            Sk::Raise(e, cause) => ("Raise", vec![self.oexpr(e.as_ref()), self.oexpr(cause.as_ref())]),
            Sk::Try { body, handlers, orelse, fin, star } => {
                let b = self.body(body);
                let hs = Val::list(handlers.iter().map(|h| { let f = vec![self.oexpr(h.ty.as_ref()), opt(h.name.map(|n| self.name(n))), self.body(&h.body)]; self.node("ExceptHandler", h.line, h.col, f) }).collect());
                (if *star { "TryStar" } else { "Try" }, vec![b, hs, self.body(orelse), self.body(fin)])
            }
            Sk::With(items, body, is_async) => {
                let items = Val::list(items.iter().map(|(e, v)| { let f = vec![self.expr(e), self.oexpr(v.as_ref())]; self.node("withitem", e.line, e.col, f) }).collect());
                (if *is_async { "AsyncWith" } else { "With" }, vec![items, self.body(body)])
            }
            Sk::Import(xs) => {
                let v = xs.iter().map(|(path, alias)| {
                    let dotted = path.iter().map(|n| self.names.name(*n)).collect::<Vec<_>>().join(".");
                    let f = vec![Val::str(dotted.as_str()), opt(alias.map(|n| self.name(n)))];
                    self.node("alias", l, c, f)
                }).collect();
                ("Import", vec![Val::list(v)])
            }
            Sk::From(path, level, names) => {
                let dotted = path.iter().map(|n| self.names.name(*n)).collect::<Vec<_>>().join(".");
                let module = if dotted.is_empty() { Val::None } else { Val::str(dotted.as_str()) };
                let v = match names {
                    None => vec![self.node("alias", l, c, vec![Val::str("*"), Val::None])],
                    Some(ns) => ns.iter().map(|(n, a)| { let f = vec![self.name(*n), opt(a.map(|a| self.name(a)))]; self.node("alias", l, c, f) }).collect(),
                };
                ("ImportFrom", vec![module, Val::list(v), Val::Int(*level as i64)])
            }
            Sk::Global(ns) => ("Global", vec![self.names_list(ns)]),
            Sk::Nonlocal(ns) => ("Nonlocal", vec![self.names_list(ns)]),
            Sk::Del(xs) => ("Delete", vec![self.exprs(xs)]),
            Sk::Assert(t, m) => ("Assert", vec![self.expr(t), self.oexpr(m.as_ref())]),
            Sk::Match(subject, cases) => {
                let subject = self.expr(subject);
                let cs = Val::list(cases.iter().map(|k| { let f = vec![self.pattern(&k.pat, k.line, k.col), self.oexpr(k.guard.as_ref()), self.body(&k.body)]; self.node("match_case", k.line, k.col, f) }).collect());
                ("Match", vec![subject, cs])
            }
            Sk::Pass => ("Pass", vec![]),
            Sk::Break => ("Break", vec![]),
            Sk::Continue => ("Continue", vec![]),
        };
        self.node(kind, l, c, f)
    }
}

fn bin_name(op: BinOp) -> &'static str {
    match op { BinOp::Add => "Add", BinOp::Sub => "Sub", BinOp::Mul => "Mult", BinOp::Div => "Div", BinOp::FloorDiv => "FloorDiv", BinOp::Mod => "Mod", BinOp::Pow => "Pow", BinOp::MatMul => "MatMult", BinOp::And => "BitAnd", BinOp::Or => "BitOr", BinOp::Xor => "BitXor", BinOp::Shl => "LShift", BinOp::Shr => "RShift" }
}

fn cmp_name(op: CmpOp) -> &'static str {
    match op { CmpOp::Lt => "Lt", CmpOp::Le => "LtE", CmpOp::Gt => "Gt", CmpOp::Ge => "GtE", CmpOp::Eq => "Eq", CmpOp::Ne => "NotEq", CmpOp::Is => "Is", CmpOp::IsNot => "IsNot", CmpOp::In => "In", CmpOp::NotIn => "NotIn" }
}
