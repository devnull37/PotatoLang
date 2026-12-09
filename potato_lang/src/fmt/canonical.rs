//! F5 method/function choice. Only proven tensor receivers are changed; list `sum` stays a function.
use crate::yukon::ast::*;
use super::foreign::TENSOR_METHODS;
use std::collections::BTreeSet;
fn tensor_type(t: &Type) -> bool { matches!(&t.kind, TypeKind::Tensor { .. }) || matches!(&t.kind, TypeKind::Name(n) if n == "tensor") }
fn known(e: &Expr, names: &BTreeSet<String>) -> bool {
    match &e.kind {
        ExprKind::Name(n) => names.contains(n),
        ExprKind::Binary { left, right, .. } => known(left, names) || known(right, names),
        ExprKind::Unary { operand, .. } => known(operand, names),
        ExprKind::Attr { obj, name, .. } => name == "T" && known(obj, names),
        ExprKind::Index { obj, index } => known(obj, names) && matches!(index.kind, ExprKind::Slice { .. }),
        ExprKind::Call { func, args, .. } => match &func.kind {
            ExprKind::Name(n) => matches!(n.as_str(), "tensor" | "zeros" | "ones" | "full" | "randn" | "rand" | "randint" | "arange" | "linspace" | "eye" | "load_npy" | "load_csv") || names.contains(&format!("fn {}", n)) || (!args.is_empty() && known(&args[0], names) && tensor_result(n)),
            ExprKind::Attr { obj, name, .. } => known(obj, names) && tensor_result(name), _ => false,
        },
        _ => false,
    }
}
fn tensor_result(n: &str) -> bool {
    tensor_op(n) && !matches!(n, "sum" | "mean" | "max" | "min" | "argmax" | "argmin" | "prod" | "std" | "var" | "logsumexp")
}
fn tensor_op(n: &str) -> bool {
    TENSOR_METHODS.contains(&n) || matches!(n, "exp" | "log" | "sqrt" | "tanh" | "sigmoid" | "relu" | "gelu" | "abs" | "maximum" | "minimum" | "where" | "clip" | "softmax" | "log_softmax" | "logsumexp" | "concatenate" | "stack" | "expand_dims" | "rearrange" | "matmul")
}
fn parts(ps: &mut [FPart], names: &BTreeSet<String>) {
    for p in ps { if let FPart::Field(f) = p {
        // A debug field embeds source text in its output; do not change its spelling.
        if f.debug.is_none() { expr(&mut f.expr, names); }
        if let Some(FSpec::Dynamic(ps)) = &mut f.spec { parts(ps, names); }
    } }
}
fn gens(gs: &mut [CompFor], names: &BTreeSet<String>) { for g in gs { expr(&mut g.iter, names); for c in &mut g.conds { expr(c, names); } } }
fn expr(e: &mut Expr, names: &BTreeSet<String>) {
    match &mut e.kind {
        ExprKind::FStr { parts: ps, .. } => parts(ps, names),
        ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => expr(operand, names),
        ExprKind::Binary { left, right, .. } => { expr(left, names); expr(right, names); },
        ExprKind::BoolOp { values, .. } | ExprKind::Tuple(values) | ExprKind::List(values) | ExprKind::Set(values) => for v in values { expr(v, names); },
        ExprKind::Compare { first, rest, .. } => { expr(first, names); for r in rest { expr(r, names); } },
        ExprKind::IfExp { cond, then, other } => { expr(cond, names); expr(then, names); expr(other, names); },
        ExprKind::Lambda { params, body } => { let mut scope = names.clone(); for p in params { scope.remove(&p.name); if let Some(d) = &mut p.default { expr(d, names); } } expr(body, &scope); },
        ExprKind::Call { func, args, kwargs } => { expr(func, names); for a in args { expr(a, names); } for k in kwargs { expr(&mut k.value, names); } },
        ExprKind::Attr { obj, .. } => expr(obj, names), ExprKind::Index { obj, index } => { expr(obj, names); expr(index, names); },
        ExprKind::Slice { lo, hi, step } => for p in [lo, hi, step].into_iter().flatten() { expr(p, names); },
        ExprKind::Dict(items) => for item in items { match item { DictItem::Pair(k, v) => { expr(k, names); expr(v, names); }, DictItem::Spread(e) => expr(e, names) } },
        ExprKind::Comp { elt, gens: gs, .. } => { expr(elt, names); gens(gs, names); },
        ExprKind::DictComp { key, value, gens: gs } => { expr(key, names); expr(value, names); gens(gs, names); }, _ => {},
    }
    if let ExprKind::Call { func, args, .. } = &mut e.kind {
        let to_method = if let ExprKind::Name(n) = &func.kind { TENSOR_METHODS.contains(&n.as_str()) && !args.is_empty() && known(&args[0], names) && !names.contains(&format!("user {}", n)) && n != "astype" } else { false };
        if to_method {
            let ExprKind::Name(name) = &func.kind else { unreachable!() };
            let name = name.clone(); let obj = args.remove(0);
            func.kind = ExprKind::Attr { obj: Box::new(obj), name, name_pos: func.pos };
        } else if let ExprKind::Attr { obj, name, .. } = &func.kind {
            if known(obj, names) && tensor_op(name) && !TENSOR_METHODS.contains(&name.as_str()) {
                let obj = (**obj).clone(); let name = name.clone(); args.insert(0, obj); func.kind = ExprKind::Name(name);
            }
        }
    }
}
fn update(t: &Target, value: bool, names: &mut BTreeSet<String>) { match t { Target::Name(n, _) => { if value { names.insert(n.clone()); } else { names.remove(n); } }, Target::Tuple(ts, _) => for t in ts { update(t, false, names); } } }
fn block(body: &mut [Stmt], names: &mut BTreeSet<String>) {
    for s in body {
        match &mut s.kind {
            StmtKind::Bind { target, annotation, value, .. } => { expr(value, names); update(target, annotation.as_ref().is_some_and(tensor_type) || known(value, names), names); },
            StmtKind::Assign { target, value } | StmtKind::AugAssign { target, value, .. } => { expr(target, names); expr(value, names); if let ExprKind::Name(n) = &target.kind { if known(value, names) { names.insert(n.clone()); } else { names.remove(n); } } },
            StmtKind::Del(e) | StmtKind::Fail(e) | StmtKind::Expr(e) | StmtKind::Return(Some(e)) => expr(e, names),
            StmtKind::Assert { cond, message } => { expr(cond, names); if let Some(m) = message { expr(m, names); } },
            StmtKind::If { arms, otherwise } => {
                let mut scopes = Vec::new(); for a in arms { expr(&mut a.cond, names); let mut scope = names.clone(); block(&mut a.body, &mut scope); scopes.push(scope); }
                let mut scope = names.clone(); if let Some(b) = otherwise { block(b, &mut scope); } scopes.push(scope);
                *names = scopes.into_iter().reduce(|a, b| a.intersection(&b).cloned().collect()).unwrap_or_default();
            },
            StmtKind::While { cond, body } => { expr(cond, names); let mut scope = names.clone(); block(body, &mut scope); *names = names.intersection(&scope).cloned().collect(); },
            StmtKind::For { target, iter, body } => { expr(iter, names); let mut scope = names.clone(); update(target, false, &mut scope); block(body, &mut scope); *names = names.intersection(&scope).cloned().collect(); },
            StmtKind::Fn { params, body, .. } => { let mut scope = names.clone(); for p in params { update(&Target::Name(p.name.clone(), p.pos), p.annotation.as_ref().is_some_and(tensor_type), &mut scope); if let Some(d) = &mut p.default { expr(d, names); } } block(body, &mut scope); },
            StmtKind::Test { body, .. } => block(body, &mut names.clone()),
            StmtKind::Record { fields, .. } => for f in fields { if let Some(d) = &mut f.default { expr(d, names); } }, _ => {},
        }
    }
}
pub fn program(p: &mut Program) {
    let mut names = BTreeSet::new();
    for s in &p.body { if let StmtKind::Fn { name, returns, .. } = &s.kind { names.insert(format!("user {}", name)); if returns.as_ref().is_some_and(tensor_type) { names.insert(format!("fn {}", name)); } } }
    block(&mut p.body, &mut names);
}
