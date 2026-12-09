//! F5 position visitor used to keep AST spans in the original, foreign-form source.
use crate::yukon::ast::*;
pub fn program(p: &mut Program, f: &mut impl FnMut(&mut Pos)) { block(&mut p.body, f); }
fn target(t: &mut Target, f: &mut impl FnMut(&mut Pos)) {
    match t { Target::Name(_, p) => f(p), Target::Tuple(ts, p) => { f(p); for t in ts { target(t, f); } } }
}
fn parts(ps: &mut [FPart], f: &mut impl FnMut(&mut Pos)) {
    for p in ps { if let FPart::Field(field) = p { f(&mut field.pos); expr(&mut field.expr, f); if let Some(FSpec::Dynamic(ps)) = &mut field.spec { parts(ps, f); } } }
}
fn gens(gs: &mut [CompFor], f: &mut impl FnMut(&mut Pos)) { for g in gs { target(&mut g.target, f); expr(&mut g.iter, f); for c in &mut g.conds { expr(c, f); } } }
fn optional(e: &mut Option<Box<Expr>>, f: &mut impl FnMut(&mut Pos)) { if let Some(e) = e { expr(e, f); } }
fn expr(e: &mut Expr, f: &mut impl FnMut(&mut Pos)) {
    f(&mut e.pos);
    match &mut e.kind {
        ExprKind::FStr { parts: ps, .. } => parts(ps, f),
        ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => expr(operand, f),
        ExprKind::Binary { left, right, .. } => { expr(left, f); expr(right, f); },
        ExprKind::BoolOp { values, .. } | ExprKind::Tuple(values) | ExprKind::List(values) | ExprKind::Set(values) => for v in values { expr(v, f); },
        ExprKind::Compare { first, rest, .. } => { expr(first, f); for e in rest { expr(e, f); } },
        ExprKind::IfExp { cond, then, other } => { expr(cond, f); expr(then, f); expr(other, f); },
        ExprKind::Lambda { params, body } => { for p in params { f(&mut p.pos); if let Some(d) = &mut p.default { expr(d, f); } } expr(body, f); },
        ExprKind::Call { func, args, kwargs } => { expr(func, f); for a in args { expr(a, f); } for k in kwargs { f(&mut k.pos); expr(&mut k.value, f); } },
        ExprKind::Attr { obj, name_pos, .. } => { expr(obj, f); f(name_pos); },
        ExprKind::Index { obj, index } => { expr(obj, f); expr(index, f); },
        ExprKind::Slice { lo, hi, step } => { optional(lo, f); optional(hi, f); optional(step, f); },
        ExprKind::Dict(items) => for item in items { match item { DictItem::Pair(k, v) => { expr(k, f); expr(v, f); }, DictItem::Spread(e) => expr(e, f) } },
        ExprKind::Comp { elt, gens: gs, .. } => { expr(elt, f); gens(gs, f); },
        ExprKind::DictComp { key, value, gens: gs } => { expr(key, f); expr(value, f); gens(gs, f); },
        _ => {},
    }
}
fn ty(t: &mut Type, f: &mut impl FnMut(&mut Pos)) {
    f(&mut t.pos);
    match &mut t.kind {
        TypeKind::Apply { args, .. } | TypeKind::Union(args) => for a in args { ty(a, f); },
        TypeKind::Fn { params, returns } => { for p in params { ty(p, f); } ty(returns, f); },
        TypeKind::Tensor { dtype, shape } => { if let Some(d) = dtype { ty(d, f); } if let Some(ds) = shape { for d in ds { f(&mut d.pos); } } }, _ => {},
    }
}
fn annotation(t: &mut Option<Type>, f: &mut impl FnMut(&mut Pos)) { if let Some(t) = t { ty(t, f); } }
fn params(ps: &mut [Param], f: &mut impl FnMut(&mut Pos)) { for p in ps { f(&mut p.pos); f(&mut p.name_pos); annotation(&mut p.annotation, f); if let Some(d) = &mut p.default { expr(d, f); } } }
fn block(body: &mut [Stmt], f: &mut impl FnMut(&mut Pos)) {
    for s in body {
        f(&mut s.pos);
        match &mut s.kind {
            StmtKind::Bind { target: t, annotation: a, value, .. } => { target(t, f); annotation(a, f); expr(value, f); },
            StmtKind::Assign { target, value } | StmtKind::AugAssign { target, value, .. } => { expr(target, f); expr(value, f); },
            StmtKind::Del(e) | StmtKind::Fail(e) | StmtKind::Expr(e) => expr(e, f),
            StmtKind::Assert { cond, message } => { expr(cond, f); if let Some(m) = message { expr(m, f); } },
            StmtKind::Return(Some(e)) => expr(e, f), StmtKind::Import { name_pos, .. } => f(name_pos),
            StmtKind::If { arms, otherwise } => { for a in arms { f(&mut a.pos); expr(&mut a.cond, f); block(&mut a.body, f); } if let Some(b) = otherwise { block(b, f); } },
            StmtKind::While { cond, body } => { expr(cond, f); block(body, f); },
            StmtKind::For { target: t, iter, body } => { target(t, f); expr(iter, f); block(body, f); },
            StmtKind::Fn { name_pos, params: ps, returns, body, .. } => { f(name_pos); params(ps, f); annotation(returns, f); block(body, f); },
            StmtKind::Test { name_pos, body, .. } => { f(name_pos); block(body, f); },
            StmtKind::Record { name_pos, fields, .. } => { f(name_pos); params(fields, f); }, _ => {},
        }
    }
}
