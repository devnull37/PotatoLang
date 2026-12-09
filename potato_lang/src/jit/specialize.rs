//! Representation specialization: float annotations permit stored integers.
//! Choose an integer native signature only when all closed-world direct calls
//! supply integers. Other boundary values still fail native preparation and use
//! bytecode, so annotations retain their public meaning.
use crate::yukon::{self, ast as a, hir::{Hir, Ty as H}};
use std::collections::HashSet;

fn expressions(body: &[a::Stmt], f: &mut impl FnMut(&a::Expr)) {
    use a::StmtKind as S;
    for s in body {
        match &s.kind {
            S::Bind { value, .. } | S::Assign { value, .. } | S::AugAssign { value, .. } => expr(value, f),
            S::Expr(e) | S::Fail(e) | S::Del(e) | S::Return(Some(e)) => expr(e, f),
            S::Fn { body, .. } | S::Test { body, .. } => expressions(body, f),
            S::While { cond, body } => { expr(cond, f); expressions(body, f); }
            S::For { iter, body, .. } => { expr(iter, f); expressions(body, f); }
            S::If { arms, otherwise } => {
                for arm in arms { expr(&arm.cond, f); expressions(&arm.body, f); }
                if let Some(body) = otherwise { expressions(body, f); }
            }
            _ => {}
        }
    }
}
fn expr(e: &a::Expr, f: &mut impl FnMut(&a::Expr)) {
    use a::ExprKind as E;
    f(e);
    match &e.kind {
        E::Call { func, args, kwargs } => { expr(func, f); for e in args { expr(e, f); } for kw in kwargs { expr(&kw.value, f); } }
        E::Unary { operand, .. } | E::Starred(operand) | E::Attr { obj: operand, .. } => expr(operand, f),
        E::Binary { left, right, .. } | E::Index { obj: left, index: right } => { expr(left, f); expr(right, f); }
        E::Compare { first, rest, .. } => { expr(first, f); for e in rest { expr(e, f); } }
        E::Tuple(es) | E::List(es) | E::Set(es) | E::BoolOp { values: es, .. } => for e in es { expr(e, f); },
        E::IfExp { cond, then, other } => for e in [cond, then, other] { expr(e, f); },
        E::FStr { parts, .. } => for p in parts { if let a::FPart::Field(field) = p { expr(&field.expr, f); } },
        E::Comp { elt, gens, .. } => { expr(elt, f); for gen in gens { expr(&gen.iter, f); for e in &gen.conds { expr(e, f); } } }
        _ => {}
    }
}
fn float(t: &Option<a::Type>) -> bool { matches!(t, Some(a::Type { kind: a::TypeKind::Name(n), .. }) if n == "float") }
fn stops(body: &[a::Stmt]) -> bool {
    body.last().is_some_and(|s| match &s.kind {
        a::StmtKind::Return(Some(_)) => true,
        a::StmtKind::If { arms, otherwise: Some(no) } => arms.iter().all(|a| stops(&a.body)) && stops(no),
        _ => false,
    })
}
pub(super) fn narrow(h: &Hir) -> Option<Hir> {
    let mut program = h.program.clone();
    let mut changed = false;
    for statement in &mut program.body {
        let a::StmtKind::Fn { name_pos, params, returns, body, .. } = &mut statement.kind else { continue; };
        let id = *h.resolution.references.get(name_pos)?;
        let mut calls = vec![];
        let mut callees = HashSet::new();
        expressions(&h.program.body, &mut |e| {
            if let a::ExprKind::Call { func, args, kwargs } = &e.kind {
                if h.resolution.references.get(&func.pos) == Some(&id) {
                    calls.push((args.clone(), kwargs.clone()));
                    callees.insert(func.pos);
                }
            }
        });
        // Function values can be invoked at sites outside this observation set.
        let direct = h.resolution.references.iter().all(|(p, target)| *target != id || *p == *name_pos || callees.contains(p));
        for (index, param) in params.iter_mut().enumerate() {
            if !float(&param.annotation) || !direct || calls.is_empty() { continue; }
            let all_int = calls.iter().all(|(args, kwargs)| {
                let actual = args.get(index).or_else(|| kwargs.iter().find(|kw| kw.name.as_deref() == Some(&param.name)).map(|kw| &kw.value)).or(param.default.as_ref());
                actual.is_some_and(|e| matches!(e.kind, a::ExprKind::Int(_)) || h.expression_type(e.pos) == Some(&H::Int))
            });
            if all_int {
                if let Some(t) = &mut param.annotation { t.kind = a::TypeKind::Name("int".into()); }
                changed = true;
            }
        }
        // Re-infer actual return storage, rather than coercing its annotation.
        if float(returns) && stops(body) { *returns = None; changed = true; }
    }
    if !changed { return None; }
    // The resolver owns parameter annotation metadata as well as name IDs.
    // Re-resolve the private candidate so inference sees the narrowed metadata.
    let mut resolution = yukon::resolve_program(&program, "", "");
    resolution.modules = h.resolution.modules.clone();
    if resolution.diags.iter().any(|d| d.is_error()) { return None; }
    let (hir, diagnostics) = yukon::infer_program(&program, &resolution, "", "");
    if diagnostics.iter().any(|d| d.is_error()) { None } else { Some(hir) }
}
