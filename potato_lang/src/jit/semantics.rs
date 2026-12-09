//! Eligibility checks for observable numeric representation. Float annotations
//! accept integers in the reference runtime; they do not convert stored values.
use crate::yukon::{ast as a, hir::{Hir, Ty as H}};
use ptl_jit::ir as i;
use ptl_rt::Value;

fn promotes(expected: &H, actual: &H) -> bool {
    match (expected, actual) {
        (H::Float, H::Int) => true,
        (H::Optional(_), H::None) => false,
        (H::Optional(e), H::Optional(a)) | (H::List(e), H::List(a))
        | (H::Set(e), H::Set(a)) | (H::TupleOf(e), H::TupleOf(a)) => promotes(e, a),
        (H::Optional(e), a) => promotes(e, a),
        (H::Tuple(es), H::Tuple(as_)) => es.iter().zip(as_).any(|(e, a)| promotes(e, a)),
        (H::Dict(ek, ev), H::Dict(ak, av)) => promotes(ek, ak) || promotes(ev, av),
        _ => false,
    }
}
fn coercion(h: &Hir, expected: Option<&H>, e: &a::Expr) -> bool {
    expected.zip(h.expression_type(e.pos)).is_some_and(|(want, found)| promotes(want, found))
}
fn binding(h: &Hir, p: a::Pos) -> Option<&H> {
    h.resolution.references.get(&p).map(|id| h.binding_type(*id))
}
fn target(h: &Hir, t: &a::Target, actual: Option<&H>) -> bool {
    match t {
        a::Target::Name(_, p) => binding(h, *p).zip(actual).is_some_and(|(e, a)| promotes(e, a)),
        a::Target::Tuple(ts, _) => match actual {
            Some(H::Tuple(vs)) => ts.iter().zip(vs).any(|(t, v)| target(h, t, Some(v))),
            _ => false,
        },
    }
}
fn expression(h: &Hir, e: &a::Expr) -> bool {
    use a::ExprKind as E;
    if coercion(h, h.expected.get(&e.pos), e) { return true; }
    match &e.kind {
        E::List(xs) | E::Set(xs) => {
            let el = match h.expression_type(e.pos) { Some(H::List(t) | H::Set(t)) => Some(t.as_ref()), _ => None };
            xs.iter().any(|x| coercion(h, el, x) || expression(h, x))
        }
        E::Tuple(xs) => xs.iter().any(|x| expression(h, x)),
        E::IfExp { cond, then, other } => coercion(h, h.expression_type(e.pos), then)
            || coercion(h, h.expression_type(e.pos), other)
            || [cond.as_ref(), then.as_ref(), other.as_ref()].iter().any(|x| expression(h, x)),
        E::Compare { first, rest, .. } => {
            // P3 lowers mixed comparisons exactly, without rounding i64 to f64.
            expression(h, first) || rest.iter().any(|x| expression(h, x))
        }
        E::Call { func, args, kwargs } => {
            if let Some(H::Function(sig)) = h.expression_type(func.pos) {
                for (x, expected) in args.iter().zip(&sig.params) {
                    if coercion(h, Some(expected), x) { return true; }
                }
                for kw in kwargs {
                    if let Some(k) = kw.name.as_ref().and_then(|n| sig.names.iter().position(|p| p == n)) {
                        if coercion(h, sig.params.get(k), &kw.value) { return true; }
                    }
                }
            }
            if h.resolution.builtins.get(&func.pos).is_some_and(|n| matches!(*n, "min" | "max"))
                && args.iter().any(|x| coercion(h, h.expression_type(e.pos), x)) { return true; }
            // Record defaults are evaluated by the native call binder as well.
            if let Some(id) = h.resolution.references.get(&func.pos) {
                let b = &h.resolution.bindings[*id];
                if b.kind == crate::yukon::resolver::BindingKind::Record {
                    for s in &h.program.body {
                        if let a::StmtKind::Record { name, fields, .. } = &s.kind {
                            if *name == b.name && fields.iter().filter_map(|p| p.default.as_ref()).any(|v| expression(h, v)) {
                                return true;
                            }
                        }
                    }
                }
            }
            expression(h, func) || args.iter().any(|x| expression(h, x))
                || kwargs.iter().any(|x| expression(h, &x.value))
        }
        E::Unary { operand, .. } | E::Starred(operand) => expression(h, operand),
        E::Binary { left, right, .. } => expression(h, left) || expression(h, right),
        E::BoolOp { values, .. } => values.iter().any(|x| expression(h, x)),
        E::Attr { obj, .. } => expression(h, obj),
        E::Index { obj, index } => expression(h, obj) || expression(h, index),
        E::Slice { lo, hi, step } => [lo, hi, step].iter().filter_map(|x| x.as_deref()).any(|x| expression(h, x)),
        E::FStr { parts, .. } => format_parts(h, parts),
        E::Comp { elt, gens, .. } => {
            let el = h.expression_type(e.pos).and_then(H::element);
            coercion(h, el.as_ref(), elt) || expression(h, elt) || gens.iter().any(|g| {
                let el = h.expression_type(g.iter.pos).and_then(H::element);
                target(h, &g.target, el.as_ref()) || expression(h, &g.iter)
                    || g.conds.iter().any(|c| expression(h, c))
            })
        }
        // Remaining composite forms still use the VM.
        _ => false,
    }
}
fn format_parts(h: &Hir, parts: &[a::FPart]) -> bool {
    parts.iter().any(|p| match p {
        a::FPart::Lit(_) => false,
        a::FPart::Field(f) => expression(h, &f.expr)
            || matches!(&f.spec, Some(a::FSpec::Dynamic(parts)) if format_parts(h, parts)),
    })
}
fn block(h: &Hir, body: &[a::Stmt], ret: Option<&H>) -> Option<a::Pos> {
    use a::StmtKind as S;
    for s in body {
        let bad = match &s.kind {
            S::Bind { target: t, value, .. } => target(h, t, h.expression_type(value.pos)) || expression(h, value),
            S::Assign { target, value } => coercion(h, binding(h, target.pos).or_else(|| h.expression_type(target.pos)), value)
                || expression(h, target) || expression(h, value),
            S::AugAssign { target, value, .. } => expression(h, target) || expression(h, value),
            S::Return(Some(e)) => coercion(h, ret, e) || expression(h, e),
            S::Expr(e) | S::Fail(e) | S::Del(e) => expression(h, e),
            S::Assert { cond, message } => expression(h, cond)
                || message.as_ref().is_some_and(|m| expression(h, m)),
            S::For { target: t, iter, body } => {
                let el = h.expression_type(iter.pos).and_then(H::element);
                target(h, t, el.as_ref()) || expression(h, iter) || block(h, body, ret).is_some()
            }
            S::While { cond, body } => expression(h, cond) || block(h, body, ret).is_some(),
            S::If { arms, otherwise } => arms.iter().any(|arm| expression(h, &arm.cond) || block(h, &arm.body, ret).is_some())
                || otherwise.as_deref().is_some_and(|b| block(h, b, ret).is_some()),
            _ => false,
        };
        if bad { return Some(s.pos); }
    }
    None
}
pub(super) fn function(h: &Hir, s: &a::Stmt) -> Option<a::Pos> {
    let a::StmtKind::Fn { name_pos, params, body, .. } = &s.kind else { return None; };
    let ret = match binding(h, *name_pos) { Some(H::Function(f)) => Some(&f.returns), _ => None };
    for p in params {
        if p.default.as_ref().is_some_and(|v| expression(h, v)) { return Some(p.pos); }
    }
    block(h, body, ret)
}
/// True if P4's boundary encoding would change an integer's observable type.
pub(super) fn argument(m: &i::Module, ty: i::Ty, v: &Value) -> bool {
    match (ty, v) {
        (i::Ty::F64, Value::Int(_)) => true,
        (i::Ty::List(el), Value::List(vs)) => vs.iter().any(|v| argument(m, m.ty(el), v)),
        (i::Ty::Opt(_), Value::None) => false,
        (i::Ty::Opt(el), v) => argument(m, m.ty(el), v),
        (i::Ty::Rec(r), v) => {
            let values = match v { Value::Record(r) => r.values(), Value::Tuple(v) => v.as_slice(), _ => return false };
            m.record(r).fields.iter().zip(values).any(|((_, t), v)| argument(m, *t, v))
        }
        _ => false,
    }
}
