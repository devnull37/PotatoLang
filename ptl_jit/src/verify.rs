//! Type checking and structural checks for IR modules.

use crate::error::JitError;
use crate::ir::*;

/// The result type of an expression in a verified function (`None` = unit host call).
pub fn type_of(m: &Module, f: &Function, e: &Expr) -> Option<Ty> {
    Some(match &e.kind {
        ExprKind::I64(_) => Ty::I64,
        ExprKind::F64(_) => Ty::F64,
        ExprKind::Bool(_) => Ty::Bool,
        ExprKind::Local(l) => f.locals[l.0 as usize].ty,
        ExprKind::Unary(op, a) => match op {
            UnOp::Not => Ty::Bool,
            UnOp::FloatToInt | UnOp::Round | UnOp::BitNot => Ty::I64,
            UnOp::Neg | UnOp::Abs => type_of(m, f, a)?,
            _ => Ty::F64,
        },
        ExprKind::Binary(op, a, _) => match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::And | BinOp::Or => Ty::Bool,
            BinOp::Div | BinOp::Atan2 | BinOp::Hypot => Ty::F64,
            _ => type_of(m, f, a)?,
        },
        ExprKind::Cond(_, a, _) => type_of(m, f, a)?,
        ExprKind::Call(id, _) => return m.funcs[id.0 as usize].ret,
        ExprKind::CallHost(id, _) => return m.hosts[id.0 as usize].ret,
        ExprKind::NoneOf(t) | ExprKind::Some(t, _) => *t,
        ExprKind::IsNone(_) => Ty::Bool,
        ExprKind::Unwrap(v) => m.inner_of(type_of(m, f, v)?)?,
        ExprKind::Record(r, _) => Ty::Rec(*r),
        ExprKind::Field(v, i) => m.fields(type_of(m, f, v)?)[*i as usize],
        ExprKind::List(t, _) | ExprKind::ListRepeat(t, _, _) => *t,
        ExprKind::Len(_) | ExprKind::TensorDim(..) => Ty::I64,
        ExprKind::Index(v, _) => m.elem_of(type_of(m, f, v)?)?,
        ExprKind::TensorGet(t, _) => match type_of(m, f, t)? {
            Ty::Tensor(d, _) => d.scalar(),
            _ => return None,
        },
        ExprKind::Static(t, _) => *t,
    })
}

/// The type a place denotes in a verified function.
pub fn place_type(m: &Module, f: &Function, p: &Place) -> Ty {
    let mut t = f.locals[p.local.0 as usize].ty;
    for el in &p.path {
        t = match el {
            PlaceElem::Field(i) => m.fields(t)[*i as usize],
            PlaceElem::Index(_) => m.elem_of(t).expect("verified place"),
        };
    }
    t
}

/// Which `has_rc` locals are definitely assigned (`None` = unreachable code).
type Assigned = Option<Vec<bool>>;

struct Checker<'a> {
    m: &'a Module,
    f: &'a Function,
    loop_depth: usize,
    /// Locals that need definite assignment (their type holds reference-counted storage).
    tracked: Vec<bool>,
}

fn join(a: Assigned, b: Assigned) -> Assigned {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(x), Some(y)) => Some(x.iter().zip(&y).map(|(p, q)| *p && *q).collect()),
    }
}

impl<'a> Checker<'a> {
    fn err<T>(&self, line: Line, msg: impl Into<String>) -> Result<T, JitError> {
        Err(JitError::Verify { func: self.f.name.clone(), line, msg: msg.into() })
    }

    fn name(&self, t: Ty) -> String {
        self.m.ty_name(t)
    }

    fn local(&self, l: LocalId, line: Line) -> Result<Ty, JitError> {
        match self.f.locals.get(l.0 as usize) {
            Some(loc) => Ok(loc.ty),
            None => self.err(line, format!("unknown local #{}", l.0)),
        }
    }

    /// Reading local `l`: it must be definitely assigned if tracked.
    fn read(&self, l: LocalId, line: Line, st: &Assigned) -> Result<Ty, JitError> {
        let t = self.local(l, line)?;
        if let Some(a) = st {
            if self.tracked[l.0 as usize] && !a[l.0 as usize] {
                return self.err(line, format!("'{}' may be read before it is assigned", self.f.locals[l.0 as usize].name));
            }
        }
        Ok(t)
    }

    fn value(&self, e: &Expr, st: &Assigned) -> Result<Ty, JitError> {
        match self.expr(e, st)? {
            Some(t) => Ok(t),
            None => self.err(e.line, "a call that returns nothing used as a value"),
        }
    }

    fn want(&self, e: &Expr, want: Ty, what: &str, st: &Assigned) -> Result<(), JitError> {
        let t = self.value(e, st)?;
        if t != want {
            return self.err(e.line, format!("{what} must be {}, got {}", self.name(want), self.name(t)));
        }
        Ok(())
    }

    fn args(&self, line: Line, name: &str, params: &[Ty], args: &[Expr], st: &Assigned) -> Result<(), JitError> {
        if params.len() != args.len() {
            return self.err(line, format!("'{name}' takes {} arguments, got {}", params.len(), args.len()));
        }
        for (i, (p, a)) in params.iter().zip(args).enumerate() {
            self.want(a, *p, &format!("argument {} of '{name}'", i + 1), st)?;
        }
        Ok(())
    }

    fn ty_ok(&self, t: Ty, line: Line) -> Result<(), JitError> {
        if ty_valid(self.m, t) {
            Ok(())
        } else {
            self.err(line, format!("invalid type {t}"))
        }
    }

    fn expr(&self, e: &Expr, st: &Assigned) -> Result<Option<Ty>, JitError> {
        let line = e.line;
        let m = self.m;
        Ok(Some(match &e.kind {
            ExprKind::I64(_) => Ty::I64,
            ExprKind::F64(v) => {
                if v.is_nan() {
                    return self.err(line, "float constants must not be NaN");
                }
                Ty::F64
            }
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Local(l) => self.read(*l, line, st)?,
            ExprKind::Unary(op, a) => {
                let t = self.value(a, st)?;
                let ok = match op {
                    UnOp::Neg | UnOp::Abs => t == Ty::I64 || t == Ty::F64,
                    UnOp::Not => t == Ty::Bool,
                    UnOp::IntToFloat | UnOp::BitNot => t == Ty::I64,
                    _ => t == Ty::F64,
                };
                if !ok {
                    return self.err(line, format!("{op:?} does not take {}", self.name(t)));
                }
                match op {
                    UnOp::Neg | UnOp::Abs | UnOp::Not => t,
                    UnOp::FloatToInt | UnOp::Round | UnOp::BitNot => Ty::I64,
                    _ => Ty::F64,
                }
            }
            ExprKind::Binary(op, a, b) => {
                let ta = self.value(a, st)?;
                let tb = self.value(b, st)?;
                let num = |t: Ty| t == Ty::I64 || t == Ty::F64;
                let mixed = num(ta) && num(tb);
                let ok = match op {
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => mixed,
                    BinOp::Eq | BinOp::Ne => mixed || (ta == tb && !m.has_opaque(ta)),
                    _ if ta != tb => {
                        return self.err(line, format!("{op:?} on {} and {} (no implicit conversion)", self.name(ta), self.name(tb)))
                    }
                    BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::FloorDiv
                    | BinOp::Mod
                    | BinOp::Pow
                    | BinOp::Min
                    | BinOp::Max => num(ta),
                    BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => ta == Ty::I64,
                    BinOp::Atan2 | BinOp::Hypot => ta == Ty::F64,
                    BinOp::And | BinOp::Or => ta == Ty::Bool,
                };
                if !ok {
                    return self.err(line, format!("{op:?} does not take {} and {}", self.name(ta), self.name(tb)));
                }
                match op {
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::And | BinOp::Or => Ty::Bool,
                    BinOp::Div | BinOp::Atan2 | BinOp::Hypot => Ty::F64,
                    _ => ta,
                }
            }
            ExprKind::Cond(c, a, b) => {
                self.want(c, Ty::Bool, "condition", st)?;
                let ta = self.value(a, st)?;
                self.want(b, ta, "else value", st)?;
                ta
            }
            ExprKind::Call(id, args) => {
                let Some(callee) = m.funcs.get(id.0 as usize) else {
                    return self.err(line, format!("unknown function #{}", id.0));
                };
                self.args(line, &callee.name, &callee.param_types(), args, st)?;
                return Ok(callee.ret);
            }
            ExprKind::CallHost(id, args) => {
                let Some(h) = m.hosts.get(id.0 as usize) else {
                    return self.err(line, format!("unknown host function #{}", id.0));
                };
                self.args(line, &h.name, &h.params, args, st)?;
                return Ok(h.ret);
            }
            ExprKind::NoneOf(t) => {
                self.ty_ok(*t, line)?;
                if !matches!(t, Ty::Opt(_)) {
                    return self.err(line, format!("None of non-optional type {}", self.name(*t)));
                }
                *t
            }
            ExprKind::Some(t, v) => {
                self.ty_ok(*t, line)?;
                let Some(inner) = m.inner_of(*t) else {
                    return self.err(line, format!("Some of non-optional type {}", self.name(*t)));
                };
                self.want(v, inner, "optional value", st)?;
                *t
            }
            ExprKind::IsNone(v) => {
                let t = self.value(v, st)?;
                if m.inner_of(t).is_none() {
                    return self.err(line, format!("'is None' on {}", self.name(t)));
                }
                Ty::Bool
            }
            ExprKind::Unwrap(v) => {
                let t = self.value(v, st)?;
                match m.inner_of(t) {
                    Some(i) => i,
                    None => return self.err(line, format!("unwrap of {}", self.name(t))),
                }
            }
            ExprKind::Record(r, xs) => {
                let Some(def) = m.records.get(r.0 as usize) else {
                    return self.err(line, format!("unknown record #{}", r.0));
                };
                let params: Vec<Ty> = def.fields.iter().map(|f| f.1).collect();
                self.args(line, &def.name, &params, xs, st)?;
                Ty::Rec(*r)
            }
            ExprKind::Field(v, i) => {
                let t = self.value(v, st)?;
                let Ty::Rec(r) = t else {
                    return self.err(line, format!("field of {}", self.name(t)));
                };
                match m.record(r).fields.get(*i as usize) {
                    Some(f) => f.1,
                    None => return self.err(line, format!("{} has no field {i}", m.record(r).name)),
                }
            }
            ExprKind::List(t, xs) => {
                self.ty_ok(*t, line)?;
                let Some(el) = m.elem_of(*t) else {
                    return self.err(line, format!("list literal of type {}", self.name(*t)));
                };
                for x in xs {
                    self.want(x, el, "list item", st)?;
                }
                *t
            }
            ExprKind::ListRepeat(t, v, n) => {
                self.ty_ok(*t, line)?;
                let Some(el) = m.elem_of(*t) else {
                    return self.err(line, format!("list repeat of type {}", self.name(*t)));
                };
                self.want(v, el, "list item", st)?;
                self.want(n, Ty::I64, "repeat count", st)?;
                *t
            }
            ExprKind::Len(v) => {
                let t = self.value(v, st)?;
                if m.elem_of(t).is_none() {
                    return self.err(line, format!("len of {}", self.name(t)));
                }
                Ty::I64
            }
            ExprKind::Index(v, i) => {
                let t = self.value(v, st)?;
                let Some(el) = m.elem_of(t) else {
                    return self.err(line, format!("index into {}", self.name(t)));
                };
                self.want(i, Ty::I64, "index", st)?;
                el
            }
            ExprKind::TensorDim(v, k) => {
                let t = self.value(v, st)?;
                if !matches!(t, Ty::Tensor(..)) {
                    return self.err(line, format!("shape of {}", self.name(t)));
                }
                self.want(k, Ty::I64, "axis", st)?;
                Ty::I64
            }
            ExprKind::TensorGet(v, ix) => {
                let t = self.value(v, st)?;
                let Ty::Tensor(d, r) = t else {
                    return self.err(line, format!("element of {}", self.name(t)));
                };
                if ix.len() != r as usize {
                    return self.err(line, format!("tensor of rank {r} indexed with {} indexes", ix.len()));
                }
                for i in ix {
                    self.want(i, Ty::I64, "index", st)?;
                }
                d.scalar()
            }
            ExprKind::Static(t, p) => {
                self.ty_ok(*t, line)?;
                if !matches!(t, Ty::Handle(_) | Ty::Tensor(..)) || *p == 0 {
                    return self.err(line, "a static value must be a non-null handle or tensor");
                }
                *t
            }
        }))
    }

    /// Check a place (reading its local and evaluating its indexes); returns its type.
    fn place(&self, p: &Place, line: Line, st: &Assigned) -> Result<Ty, JitError> {
        let mut t = self.read(p.local, line, st)?;
        for el in &p.path {
            t = match el {
                PlaceElem::Field(i) => match t {
                    Ty::Rec(r) => match self.m.record(r).fields.get(*i as usize) {
                        Some(f) => f.1,
                        None => return self.err(line, format!("{} has no field {i}", self.m.record(r).name)),
                    },
                    _ => return self.err(line, format!("field of {}", self.name(t))),
                },
                PlaceElem::Index(e) => {
                    let Some(el) = self.m.elem_of(t) else {
                        return self.err(line, format!("index into {}", self.name(t)));
                    };
                    self.want(e, Ty::I64, "index", st)?;
                    el
                }
            };
        }
        Ok(t)
    }

    fn assign(&self, l: LocalId, st: &mut Assigned) {
        if let Some(a) = st {
            a[l.0 as usize] = true;
        }
    }

    /// Checks a block; returns true if it always returns.
    fn block(&mut self, b: &[Stmt], st: &mut Assigned) -> Result<bool, JitError> {
        let mut returns = false;
        for s in b {
            if self.stmt(s, st)? {
                returns = true;
            }
        }
        Ok(returns)
    }

    fn stmt(&mut self, s: &Stmt, st: &mut Assigned) -> Result<bool, JitError> {
        let line = s.line;
        match &s.kind {
            StmtKind::Set(l, v) => {
                let t = self.local(*l, line)?;
                self.want(v, t, &format!("value for '{}'", self.f.locals[l.0 as usize].name), st)?;
                self.assign(*l, st);
                Ok(false)
            }
            StmtKind::Assign(p, v) => {
                let vt = self.value(v, st)?;
                // An empty path assigns the whole local (no read).
                let pt = if p.path.is_empty() { self.local(p.local, line)? } else { self.place(p, line, st)? };
                if vt != pt {
                    return self.err(line, format!("assigning {} to a place of type {}", self.name(vt), self.name(pt)));
                }
                self.assign(p.local, st);
                Ok(false)
            }
            StmtKind::Push(p, v) => {
                let vt = self.value(v, st)?;
                let pt = self.place(p, line, st)?;
                if self.m.elem_of(pt) != Some(vt) {
                    return self.err(line, format!("appending {} to {}", self.name(vt), self.name(pt)));
                }
                Ok(false)
            }
            StmtKind::Pop(p, dest) => {
                let pt = self.place(p, line, st)?;
                let Some(el) = self.m.elem_of(pt) else {
                    return self.err(line, format!("pop from {}", self.name(pt)));
                };
                if let Some(d) = dest {
                    let dt = self.local(*d, line)?;
                    if dt != el {
                        return self.err(line, format!("pop gives {}, not {}", self.name(el), self.name(dt)));
                    }
                    self.assign(*d, st);
                }
                Ok(false)
            }
            StmtKind::Expr(e) => {
                self.expr(e, st)?;
                Ok(false)
            }
            StmtKind::If(c, t, e) => {
                self.want(c, Ty::Bool, "if condition", st)?;
                let mut s1 = st.clone();
                let mut s2 = st.clone();
                let a = self.block(t, &mut s1)?;
                let b = self.block(e, &mut s2)?;
                *st = join(s1, s2);
                Ok(a && b)
            }
            StmtKind::While(c, body) => {
                self.want(c, Ty::Bool, "while condition", st)?;
                self.loop_depth += 1;
                let mut sb = st.clone();
                self.block(body, &mut sb)?;
                self.loop_depth -= 1;
                Ok(false)
            }
            StmtKind::ForRange { var, start, end, step, body } => {
                if self.local(*var, line)? != Ty::I64 {
                    return self.err(line, "for-range variable must be i64");
                }
                self.want(start, Ty::I64, "range start", st)?;
                self.want(end, Ty::I64, "range end", st)?;
                if let Some(sp) = step {
                    self.want(sp, Ty::I64, "range step", st)?;
                }
                self.loop_depth += 1;
                let mut sb = st.clone();
                self.block(body, &mut sb)?;
                self.loop_depth -= 1;
                Ok(false)
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    return self.err(line, "break/continue outside a loop");
                }
                *st = None;
                Ok(false)
            }
            StmtKind::Return(v) => {
                match (v, self.f.ret) {
                    (None, None) => {}
                    (Some(e), Some(t)) => self.want(e, t, "return value", st)?,
                    (None, Some(t)) => {
                        return self.err(line, format!("return without a value in a function returning {}", self.name(t)))
                    }
                    (Some(e), None) => return self.err(e.line, "return with a value in a function returning nothing"),
                }
                *st = None;
                Ok(true)
            }
        }
    }
}

/// All ids inside `t` exist.
fn ty_valid(m: &Module, t: Ty) -> bool {
    match t {
        Ty::I64 | Ty::F64 | Ty::Bool => true,
        Ty::Rec(r) => (r.0 as usize) < m.records.len(),
        Ty::List(e) | Ty::Opt(e) => (e.0 as usize) < m.types.len(),
        Ty::Handle(h) => (h.0 as usize) < m.handles.len(),
        Ty::Tensor(_, r) => r <= 8,
    }
}

/// Records may hold earlier records inline (directly or in an optional), any record through a
/// list. Returns the first violation.
pub(crate) fn check_types(m: &Module) -> Result<(), JitError> {
    let bad = |msg: String| JitError::Verify { func: String::new(), line: 0, msg };
    for (i, t) in m.types.iter().enumerate() {
        if !ty_valid(m, *t) {
            return Err(bad(format!("type #{i} is invalid")));
        }
        if m.types[..i].contains(t) {
            return Err(bad(format!("type #{i} is interned twice")));
        }
    }
    fn inline_ok(m: &Module, t: Ty, limit: u32) -> bool {
        match t {
            Ty::Rec(r) => r.0 < limit,
            Ty::Opt(e) => inline_ok(m, m.ty(e), limit),
            _ => true,
        }
    }
    for (i, r) in m.records.iter().enumerate() {
        for (n, t) in &r.fields {
            if !ty_valid(m, *t) {
                return Err(bad(format!("field {}.{n} has an invalid type", r.name)));
            }
            if !inline_ok(m, *t, i as u32) {
                return Err(bad(format!("field {}.{n}: a record can only hold earlier records inline (use a list)", r.name)));
            }
        }
    }
    for (i, t) in m.types.iter().enumerate() {
        if let Ty::Opt(_) = t {
            // Nested optionals have no Python meaning (`int | None | None` is `int | None`).
            if matches!(m.inner_of(*t), Some(Ty::Opt(_))) {
                return Err(bad(format!("type #{i}: optional of an optional")));
            }
        }
    }
    for h in &m.hosts {
        let single = |t: &Ty| matches!(t, Ty::I64 | Ty::F64 | Ty::Bool | Ty::List(_) | Ty::Handle(_) | Ty::Tensor(..));
        if !h.params.iter().chain(h.ret.iter()).all(|t| ty_valid(m, *t) && single(t)) {
            return Err(bad(format!("host '{}': only scalars, lists, handles and tensors cross the host ABI", h.name)));
        }
    }
    Ok(())
}

/// Verify a module. On success the JIT and the reference interpreter can run it.
pub fn verify(m: &Module) -> Result<(), JitError> {
    check_types(m)?;
    let mut names = std::collections::HashSet::new();
    for f in &m.funcs {
        let fail = |msg: &str| Err(JitError::Verify { func: f.name.clone(), line: f.line, msg: msg.into() });
        if !names.insert(f.name.as_str()) {
            return fail("duplicate function name");
        }
        if f.n_params > f.locals.len() {
            return fail("n_params > locals");
        }
        if !f.locals.iter().map(|l| l.ty).chain(f.ret).all(|t| ty_valid(m, t)) {
            return fail("invalid local, parameter or return type");
        }
        let tracked: Vec<bool> = f.locals.iter().map(|l| m.has_rc(l.ty)).collect();
        let mut st: Assigned = Some((0..f.locals.len()).map(|i| i < f.n_params).collect());
        let mut c = Checker { m, f, loop_depth: 0, tracked };
        let returns = c.block(&f.body, &mut st)?;
        if f.ret.is_some() && !returns {
            return c.err(f.line, "function may end without returning a value");
        }
    }
    Ok(())
}
