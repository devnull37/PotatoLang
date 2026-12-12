//! Cranelift 128-bit `F64X2` SIMD vectorization recognizers for pure numeric loops.
//!
//! All three patterns preserve bit-exact IEEE-754 rounding (no FMA contraction, exact
//! left-to-right horizontal accumulation) and exact finite-float / sandbox-fuel semantics:
//! 1. [`FloatReduce2x`]: 2-wide counted-loop float sum/diff reduction (`vmovupd`, `vdivpd`, `vmulpd`).
//! 2. [`LockstepWhile2x`]: 2-lane lockstep outer-loop vectorization of bounded pure-float `while` loops.
//! 3. [`PairwiseBody2x`]: 2-pair `F64X2` vectorization of read-only-coordinate pair loops (`vsqrtpd`, `vdivpd`).

use std::collections::{HashMap, HashSet};

use crate::ir::*;
use crate::range::{Facts, Range};
use crate::verify::type_of;

fn subst_temps(e: &Expr, temps: &HashMap<LocalId, Expr>) -> Expr {
    let kind = match &e.kind {
        ExprKind::Local(l) => match temps.get(l) {
            Some(v) => return v.clone(),
            None => ExprKind::Local(*l),
        },
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(subst_temps(a, temps))),
        ExprKind::Binary(op, a, b) => ExprKind::Binary(
            *op,
            Box::new(subst_temps(a, temps)),
            Box::new(subst_temps(b, temps)),
        ),
        ExprKind::Cond(c, a, b) => ExprKind::Cond(
            Box::new(subst_temps(c, temps)),
            Box::new(subst_temps(a, temps)),
            Box::new(subst_temps(b, temps)),
        ),
        ExprKind::Index(a, b) => ExprKind::Index(
            Box::new(subst_temps(a, temps)),
            Box::new(subst_temps(b, temps)),
        ),
        other => other.clone(),
    };
    Expr { kind, line: e.line }
}

fn stmt_locals_visit(s: &Stmt, visit: &mut impl FnMut(LocalId, bool)) {
    fn ve(e: &Expr, visit: &mut impl FnMut(LocalId, bool)) {
        use ExprKind::*;
        match &e.kind {
            Local(l) => visit(*l, false),
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) | Len(a) => ve(a, visit),
            Binary(_, a, b) | Index(a, b) | ListRepeat(_, a, b) | TensorDim(a, b) => {
                ve(a, visit);
                ve(b, visit);
            }
            Cond(c, a, b) => { ve(c, visit); ve(a, visit); ve(b, visit); }
            Call(_, xs) | CallHost(_, xs) | Record(_, xs) | List(_, xs) => {
                for x in xs { ve(x, visit); }
            }
            TensorGet(a, xs) => { ve(a, visit); for x in xs { ve(x, visit); } }
            I64(_) | F64(_) | Bool(_) | NoneOf(_) | Static(..) => {}
        }
    }
    match &s.kind {
        StmtKind::Set(l, e) => { ve(e, visit); visit(*l, true); }
        StmtKind::Assign(p, e) => {
            ve(e, visit);
            for el in &p.path {
                if let PlaceElem::Index(i) = el { ve(i, visit); }
            }
            visit(p.local, true);
        }
        StmtKind::Push(p, e) => {
            ve(e, visit);
            for el in &p.path {
                if let PlaceElem::Index(i) = el { ve(i, visit); }
            }
            visit(p.local, true);
        }
        StmtKind::Pop(p, d) => {
            for el in &p.path {
                if let PlaceElem::Index(i) = el { ve(i, visit); }
            }
            visit(p.local, true);
            if let Some(l) = d { visit(*l, true); }
        }
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) => ve(e, visit),
        StmtKind::If(c, y, n) => {
            ve(c, visit);
            for s in y { stmt_locals_visit(s, visit); }
            for s in n { stmt_locals_visit(s, visit); }
        }
        StmtKind::While(c, b) => {
            ve(c, visit);
            for s in b { stmt_locals_visit(s, visit); }
        }
        StmtKind::ForRange { var, start, end, step, body } => {
            ve(start, visit);
            ve(end, visit);
            if let Some(st) = step { ve(st, visit); }
            visit(*var, true);
            for s in body { stmt_locals_visit(s, visit); }
        }
        StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => {}
    }
}

fn eval_int_range(e: &Expr, var: LocalId, vr: Range, env: &HashMap<LocalId, Range>) -> Option<(Range, bool)> {
    match &e.kind {
        ExprKind::I64(n) => Some((Range::point(*n), true)),
        ExprKind::Local(l) if *l == var => Some((vr, true)),
        ExprKind::Local(l) => env.get(l).map(|r| (*r, true)),
        ExprKind::Unary(UnOp::Neg, a) => {
            let (r, ok) = eval_int_range(a, var, vr, env)?;
            let safe = ok && r.lo > i64::MIN;
            let lo = (-r.hi as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            let hi = (-r.lo as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            Some((Range { lo, hi }, safe))
        }
        ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), a, b) => {
            let (ra, oka) = eval_int_range(a, var, vr, env)?;
            let (rb, okb) = eval_int_range(b, var, vr, env)?;
            let safe = oka && okb && ra.safe(*op, rb);
            let (lo, hi) = ra.arithmetic(*op, rb);
            let lo = lo.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            let hi = hi.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            Some((Range { lo, hi }, safe))
        }
        ExprKind::Binary(BinOp::FloorDiv, a, b) => {
            let ExprKind::I64(c) = b.kind else { return None };
            if c <= 0 { return None; }
            let (ra, oka) = eval_int_range(a, var, vr, env)?;
            Some((Range::floordiv(ra, Range::point(c)), oka))
        }
        ExprKind::Binary(BinOp::Mod, a, b) => {
            let ExprKind::I64(c) = b.kind else { return None };
            if c <= 0 { return None; }
            let (ra, oka) = eval_int_range(a, var, vr, env)?;
            Some((Range::modulo(ra, Range::point(c)), oka))
        }
        _ => None,
    }
}

// ---- 1. 2-wide counted-loop float reduction (`FloatReduce2x`) ----

pub(crate) struct FloatReduce2x {
    pub acc: LocalId,
    pub is_sub: bool,
    pub term: Expr,
    /// Hoisted `list[f64]` locals read contiguously via `xs[var]`.
    pub lists: Vec<LocalId>,
}

fn check_vec_float_expr(
    m: &Module,
    f: &Function,
    e: &Expr,
    var: LocalId,
    acc: LocalId,
    vr: Range,
    int_env: &HashMap<LocalId, Range>,
    proven_lists: &HashSet<LocalId>,
    used_lists: &mut Vec<LocalId>,
    all_ops_finite: &mut bool,
    has_simd_benefit: &mut bool,
) -> bool {
    match &e.kind {
        ExprKind::F64(k) => k.is_finite(),
        ExprKind::Local(l) => *l != acc && *l != var && f.local_ty(*l) == Ty::F64,
        ExprKind::Index(obj, idx) => {
            let ExprKind::Local(l) = obj.kind else { return false };
            let ExprKind::Local(iv) = idx.kind else { return false };
            if iv != var || !proven_lists.contains(&l) || m.elem_of(f.local_ty(l)) != Some(Ty::F64) {
                return false;
            }
            if !used_lists.contains(&l) { used_lists.push(l); }
            *has_simd_benefit = true;
            true
        }
        ExprKind::Unary(UnOp::IntToFloat, a) => {
            eval_int_range(a, var, vr, int_env).is_some_and(|(_, safe)| safe)
        }
        ExprKind::Unary(UnOp::Neg | UnOp::Abs | UnOp::Floor | UnOp::Ceil | UnOp::Sqrt, a) => {
            if matches!(e.kind, ExprKind::Unary(UnOp::Sqrt, _)) {
                *all_ops_finite = false;
                *has_simd_benefit = true;
            }
            check_vec_float_expr(m, f, a, var, acc, vr, int_env, proven_lists, used_lists, all_ops_finite, has_simd_benefit)
        }
        ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div), a, b) => {
            if type_of(m, f, a) != Some(Ty::F64) || type_of(m, f, b) != Some(Ty::F64) {
                return false;
            }
            if *op == BinOp::Div {
                *has_simd_benefit = true;
                // Require divisor proven non-zero so 2-wide `vdivpd` needs no per-lane zero check.
                let nonzero_int = match &b.kind {
                    ExprKind::Unary(UnOp::IntToFloat, inner) => {
                        eval_int_range(inner, var, vr, int_env)
                            .is_some_and(|(r, safe)| safe && (r.lo >= 1 || r.hi <= -1))
                    }
                    _ => false,
                };
                let nonzero_const = matches!(b.kind, ExprKind::F64(k) if k.is_finite() && k != 0.0);
                if !nonzero_int && !nonzero_const {
                    return false;
                }
                let finite_num = matches!(a.kind, ExprKind::F64(k) if k.is_finite() && k.abs() <= 1e150);
                if !(nonzero_int && finite_num) {
                    *all_ops_finite = false;
                }
            } else {
                *all_ops_finite = false;
            }
            check_vec_float_expr(m, f, a, var, acc, vr, int_env, proven_lists, used_lists, all_ops_finite, has_simd_benefit)
                && check_vec_float_expr(m, f, b, var, acc, vr, int_env, proven_lists, used_lists, all_ops_finite, has_simd_benefit)
        }
        _ => false,
    }
}

/// Verify that a single-write `$tmp` local `target` is never read outside the original
/// `ForRange { var, .. }` loop body in `f.body` (immune to pure-callee inlining multiplying
/// reads of `target` inside the loop).
fn temp_contained_in_orig_loop(f: &Function, var: LocalId, target: LocalId, total_reads: usize) -> bool {
    fn find_loop<'a>(ss: &'a [Stmt], var: LocalId, target: LocalId) -> Option<&'a [Stmt]> {
        for s in ss {
            match &s.kind {
                StmtKind::ForRange { var: v, body, .. } => {
                    if let Some(inner) = find_loop(body, var, target) {
                        return Some(inner);
                    }
                    if *v == var {
                        let mut has_write = false;
                        for bs in body {
                            stmt_locals_visit(bs, &mut |l, w| if w && l == target { has_write = true; });
                        }
                        if has_write {
                            return Some(body);
                        }
                    }
                }
                StmtKind::While(_, body) => {
                    if let Some(inner) = find_loop(body, var, target) {
                        return Some(inner);
                    }
                }
                StmtKind::If(_, y, n) => {
                    if let Some(inner) = find_loop(y, var, target).or_else(|| find_loop(n, var, target)) {
                        return Some(inner);
                    }
                }
                _ => {}
            }
        }
        None
    }
    let Some(orig_body) = find_loop(&f.body, var, target) else { return false };
    let mut reads = 0usize;
    for s in orig_body {
        stmt_locals_visit(s, &mut |l, w| if !w && l == target { reads += 1; });
    }
    reads == total_reads
}

pub(crate) fn match_float_reduce_2x(
    m: &Module,
    f: &Function,
    var: LocalId,
    vr: Range,
    body: &[Stmt],
    facts: &Facts,
    accesses: &[(usize, usize)],
    proven_lists: &HashSet<LocalId>,
) -> Option<FloatReduce2x> {
    if body.is_empty() || vr.lo < 0 {
        return None;
    }
    let mut temps: HashMap<LocalId, Expr> = HashMap::new();
    let mut body_reads = vec![0usize; f.locals.len()];
    for s in body {
        stmt_locals_visit(s, &mut |l, write| if !write { body_reads[l.0 as usize] += 1; });
    }
    for s in &body[..body.len() - 1] {
        let StmtKind::Set(l, e) = &s.kind else { return None };
        let k = l.0 as usize;
        if !f.locals[k].name.starts_with("$tmp")
            || accesses[k].1 != 1
            || (accesses[k].0 != body_reads[k]
                && !temp_contained_in_orig_loop(f, var, *l, accesses[k].0))
        {
            return None;
        }
        let expanded = subst_temps(e, &temps);
        temps.insert(*l, expanded);
    }
    let (acc, final_rhs) = match &body.last()?.kind {
        StmtKind::Set(l, e) => (*l, e),
        StmtKind::Assign(p, e) if p.path.is_empty() => (p.local, e),
        _ => return None,
    };
    if acc == var || f.local_ty(acc) != Ty::F64 {
        return None;
    }
    let expanded = subst_temps(final_rhs, &temps);
    let (is_sub, term) = match &expanded.kind {
        ExprKind::Binary(BinOp::Add, a, b) => match (&a.kind, &b.kind) {
            (ExprKind::Local(l), _) if *l == acc => (false, (**b).clone()),
            (_, ExprKind::Local(l)) if *l == acc => (false, (**a).clone()),
            _ => return None,
        },
        ExprKind::Binary(BinOp::Sub, a, b) => match &a.kind {
            ExprKind::Local(l) if *l == acc => (true, (**b).clone()),
            _ => return None,
        },
        _ => return None,
    };
    // Build loop-invariant integer range environment for `IntToFloat` subexpressions.
    let mut int_env = HashMap::new();
    for (k, loc) in f.locals.iter().enumerate() {
        let id = LocalId(k as u32);
        if id != var && loc.ty == Ty::I64 && !temps.contains_key(&id) {
            if let Some(r) = facts.local_at_loop_entry(body, id) {
                int_env.insert(id, r);
            }
        }
    }
    let mut lists = Vec::new();
    let mut term_ops_finite = true;
    let mut has_simd_benefit = false;
    if !check_vec_float_expr(
        m, f, &term, var, acc, vr, &int_env, proven_lists, &mut lists,
        &mut term_ops_finite, &mut has_simd_benefit,
    ) {
        return None;
    }
    if !has_simd_benefit {
        return None;
    }
    Some(FloatReduce2x { acc, is_sub, term, lists })
}

// ---- 2. 2-lane lockstep outer-loop vectorization for bounded float `while` loops ----

pub(crate) struct LockstepWhile2x {
    /// Per-lane float setup assignments before the `while` (e.g. `cr = 2.0*x/n - 1.5`, `zr = 0.0`, `zi = 0.0`).
    pub pre_floats: Vec<(LocalId, Expr)>,
    /// Integer counter local initialized to 0 before `while`, incremented by 1 inside `while`.
    pub k_local: LocalId,
    /// Upper bound `MAX_K` from `k < MAX_K`.
    pub max_k: i64,
    /// Float escape predicate from `while k < MAX_K and <pred>` (e.g. `zr*zr + zi*zi <= 4.0`).
    pub pred_cc: BinOp,
    pub pred_lhs: Expr,
    pub pred_rhs: Expr,
    /// Float state updates inside the `while` body, in execution order (after `$tmp` expansion).
    pub body_floats: Vec<(LocalId, Expr)>,
    /// Optional post-while `if k == MAX_K: counter += 1`.
    pub post_inc: Option<LocalId>,
    /// All outer loop-invariant float locals read inside the pattern (must be finite on entry).
    pub inv_floats: Vec<LocalId>,
}

fn is_pure_f64_poly(m: &Module, f: &Function, e: &Expr, allowed: &HashSet<LocalId>, inv_floats: &mut Vec<LocalId>) -> bool {
    match &e.kind {
        ExprKind::F64(k) => k.is_finite(),
        ExprKind::Local(l) if f.local_ty(*l) == Ty::F64 => {
            if !allowed.contains(l) && !inv_floats.contains(l) {
                inv_floats.push(*l);
            }
            true
        }
        ExprKind::Unary(UnOp::Neg | UnOp::Abs, a) => is_pure_f64_poly(m, f, a, allowed, inv_floats),
        ExprKind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul, a, b)
            if type_of(m, f, a) == Some(Ty::F64) && type_of(m, f, b) == Some(Ty::F64) =>
        {
            is_pure_f64_poly(m, f, a, allowed, inv_floats) && is_pure_f64_poly(m, f, b, allowed, inv_floats)
        }
        _ => false,
    }
}

fn is_pure_setup_f64(m: &Module, f: &Function, e: &Expr, var: LocalId, allowed: &HashSet<LocalId>, inv_floats: &mut Vec<LocalId>) -> bool {
    match &e.kind {
        ExprKind::F64(k) => k.is_finite(),
        ExprKind::Local(l) if f.local_ty(*l) == Ty::F64 => {
            if !allowed.contains(l) && !inv_floats.contains(l) {
                inv_floats.push(*l);
            }
            true
        }
        ExprKind::Unary(UnOp::IntToFloat, a) => match &a.kind {
            ExprKind::Local(l) if *l == var || f.local_ty(*l) == Ty::I64 => true,
            ExprKind::I64(_) => true,
            _ => false,
        },
        ExprKind::Unary(UnOp::Neg | UnOp::Abs, a) => is_pure_setup_f64(m, f, a, var, allowed, inv_floats),
        ExprKind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div, a, b)
            if type_of(m, f, a) == Some(Ty::F64) && type_of(m, f, b) == Some(Ty::F64) =>
        {
            is_pure_setup_f64(m, f, a, var, allowed, inv_floats)
                && is_pure_setup_f64(m, f, b, var, allowed, inv_floats)
        }
        _ => false,
    }
}

pub(crate) fn match_lockstep_while_2x(
    m: &Module,
    f: &Function,
    var: LocalId,
    body: &[Stmt],
) -> Option<LockstepWhile2x> {
    // Locate the single `While` statement in `body`.
    let while_idx = body.iter().position(|s| matches!(s.kind, StmtKind::While(..)))?;
    let StmtKind::While(wcond, wbody) = &body[while_idx].kind else { return None };

    // 1. Parse pre-while statements: scalar `F64` setup + `k = 0`.
    let mut pre_temps: HashMap<LocalId, Expr> = HashMap::new();
    let mut pre_floats: Vec<(LocalId, Expr)> = Vec::new();
    let mut lane_locals: HashSet<LocalId> = HashSet::new();
    let mut inv_floats: Vec<LocalId> = Vec::new();
    let mut k_local: Option<LocalId> = None;

    for s in &body[..while_idx] {
        let (l, e) = match &s.kind {
            StmtKind::Set(l, e) => (*l, e),
            StmtKind::Assign(p, e) if p.path.is_empty() => (p.local, e),
            _ => return None,
        };
        let exp = subst_temps(e, &pre_temps);
        if f.locals[l.0 as usize].name.starts_with("$tmp") {
            pre_temps.insert(l, exp);
            continue;
        }
        match f.local_ty(l) {
            Ty::F64 => {
                if !is_pure_setup_f64(m, f, &exp, var, &lane_locals, &mut inv_floats) {
                    return None;
                }
                lane_locals.insert(l);
                pre_floats.push((l, exp));
            }
            Ty::I64 => {
                if matches!(exp.kind, ExprKind::I64(0)) && k_local.is_none() {
                    k_local = Some(l);
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let k_local = k_local?;
    if pre_floats.is_empty() {
        return None;
    }

    // 2. Parse while condition: `(k < MAX_K) and (<float_lhs> <cc> <float_rhs>)` (via `And` or `Cond`).
    let (lhs_cond, rhs_cond) = match &wcond.kind {
        ExprKind::Binary(BinOp::And, a, b) => (a.as_ref(), b.as_ref()),
        ExprKind::Cond(a, b, c) if matches!(c.kind, ExprKind::Bool(false)) => (a.as_ref(), b.as_ref()),
        _ => return None,
    };
    let max_k = match &lhs_cond.kind {
        ExprKind::Binary(BinOp::Lt, a, b) => match (&a.kind, &b.kind) {
            (ExprKind::Local(l), ExprKind::I64(mk)) if *l == k_local && *mk > 0 && *mk <= 10_000 => *mk,
            _ => return None,
        },
        _ => return None,
    };
    let ExprKind::Binary(pred_cc, pl, pr) = &rhs_cond.kind else { return None };
    if !matches!(pred_cc, BinOp::Le | BinOp::Lt | BinOp::Ge | BinOp::Gt) {
        return None;
    }
    if type_of(m, f, pl) != Some(Ty::F64) || type_of(m, f, pr) != Some(Ty::F64) {
        return None;
    }
    if !is_pure_f64_poly(m, f, pl, &lane_locals, &mut inv_floats)
        || !is_pure_f64_poly(m, f, pr, &lane_locals, &mut inv_floats)
    {
        return None;
    }

    // 3. Parse while body: pure float updates + `k = k + 1`.
    let mut w_temps: HashMap<LocalId, Expr> = HashMap::new();
    let mut body_floats: Vec<(LocalId, Expr)> = Vec::new();
    let mut saw_k_inc = false;
    for s in wbody {
        let (l, e) = match &s.kind {
            StmtKind::Set(l, e) => (*l, e),
            StmtKind::Assign(p, e) if p.path.is_empty() => (p.local, e),
            _ => return None,
        };
        let exp = subst_temps(e, &w_temps);
        if f.locals[l.0 as usize].name.starts_with("$tmp") {
            w_temps.insert(l, exp);
            continue;
        }
        if l == k_local {
            match &exp.kind {
                ExprKind::Binary(BinOp::Add, a, b)
                    if (matches!((&a.kind, &b.kind), (ExprKind::Local(x), ExprKind::I64(1)) if *x == k_local)
                        || matches!((&a.kind, &b.kind), (ExprKind::I64(1), ExprKind::Local(x)) if *x == k_local)) =>
                {
                    if saw_k_inc { return None; }
                    saw_k_inc = true;
                }
                _ => return None,
            }
        } else if f.local_ty(l) == Ty::F64 {
            if !is_pure_f64_poly(m, f, &exp, &lane_locals, &mut inv_floats) {
                return None;
            }
            lane_locals.insert(l);
            body_floats.push((l, exp));
        } else {
            return None;
        }
    }
    if !saw_k_inc || body_floats.is_empty() {
        return None;
    }

    // 4. Parse post-while statements: empty or `if k == MAX_K: acc = acc + 1` (allowing `$tmp` lets).
    let post = &body[while_idx + 1..];
    let post_inc = if post.is_empty() {
        None
    } else if post.len() == 1 {
        let StmtKind::If(ic, then_b, else_b) = &post[0].kind else { return None };
        if !else_b.is_empty() || then_b.is_empty() {
            return None;
        }
        let cond_ok = match &ic.kind {
            ExprKind::Binary(BinOp::Eq, a, b) => {
                matches!((&a.kind, &b.kind), (ExprKind::Local(l), ExprKind::I64(mk)) if *l == k_local && *mk == max_k)
                    || matches!((&a.kind, &b.kind), (ExprKind::I64(mk), ExprKind::Local(l)) if *l == k_local && *mk == max_k)
            }
            _ => false,
        };
        if !cond_ok {
            return None;
        }
        let mut p_temps: HashMap<LocalId, Expr> = HashMap::new();
        for s in &then_b[..then_b.len() - 1] {
            let StmtKind::Set(l, e) = &s.kind else { return None };
            if !f.locals[l.0 as usize].name.starts_with("$tmp") {
                return None;
            }
            p_temps.insert(*l, subst_temps(e, &p_temps));
        }
        let (acc_l, rhs) = match &then_b.last()?.kind {
            StmtKind::Set(l, e) => (*l, subst_temps(e, &p_temps)),
            StmtKind::Assign(p, e) if p.path.is_empty() => (p.local, subst_temps(e, &p_temps)),
            _ => return None,
        };
        if f.local_ty(acc_l) != Ty::I64 || acc_l == k_local || acc_l == var {
            return None;
        }
        let inc_ok = match &rhs.kind {
            ExprKind::Binary(BinOp::Add, a, b) => {
                matches!((&a.kind, &b.kind), (ExprKind::Local(l), ExprKind::I64(1)) if *l == acc_l)
                    || matches!((&a.kind, &b.kind), (ExprKind::I64(1), ExprKind::Local(l)) if *l == acc_l)
            }
            _ => false,
        };
        if !inc_ok {
            return None;
        }
        Some(acc_l)
    } else {
        return None;
    };

    // Ensure `var` is only referenced in `pre_floats`, not inside `while`.
    Some(LockstepWhile2x {
        pre_floats,
        k_local,
        max_k,
        pred_cc: *pred_cc,
        pred_lhs: (**pl).clone(),
        pred_rhs: (**pr).clone(),
        body_floats,
        post_inc,
        inv_floats,
    })
}

// ---- 3. Pairwise `F64X2` vectorization of small constant-bound pair loops (e.g. nbody) ----

pub(crate) struct PairwiseBody2x {
    pub i_var: LocalId,
    pub j_var: LocalId,
    pub pairs: Vec<(i64, i64)>,
    /// Read-only coordinate compute statements (`dx = x[i]-x[j]`, ..., `mag = 0.001 / (d2 * sqrt(d2))`),
    /// each writing a scalar `F64` local.
    pub compute_stmts: Vec<(LocalId, Expr)>,
    /// Post-compute write statements (`vx[i] -= dx * mag`, etc.), executed in exact pair order.
    pub update_stmts: Vec<Stmt>,
}

fn is_vec_pair_compute_expr(
    m: &Module,
    f: &Function,
    e: &Expr,
    i_var: LocalId,
    j_var: LocalId,
    promoted_f64: &HashSet<LocalId>,
    written_lists: &HashSet<LocalId>,
    has_heavy_op: &mut bool,
) -> bool {
    match &e.kind {
        ExprKind::F64(k) => k.is_finite(),
        ExprKind::Local(l) => f.local_ty(*l) == Ty::F64,
        ExprKind::Index(obj, idx) => {
            let ExprKind::Local(l) = obj.kind else { return false };
            let ExprKind::Local(iv) = idx.kind else { return false };
            promoted_f64.contains(&l) && !written_lists.contains(&l) && (iv == i_var || iv == j_var)
        }
        ExprKind::Unary(UnOp::Neg | UnOp::Abs | UnOp::Sqrt, a) => {
            if matches!(e.kind, ExprKind::Unary(UnOp::Sqrt, _)) {
                *has_heavy_op = true;
            }
            is_vec_pair_compute_expr(m, f, a, i_var, j_var, promoted_f64, written_lists, has_heavy_op)
        }
        ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div), a, b)
            if type_of(m, f, a) == Some(Ty::F64) && type_of(m, f, b) == Some(Ty::F64) =>
        {
            if *op == BinOp::Div {
                *has_heavy_op = true;
            }
            is_vec_pair_compute_expr(m, f, a, i_var, j_var, promoted_f64, written_lists, has_heavy_op)
                && is_vec_pair_compute_expr(m, f, b, i_var, j_var, promoted_f64, written_lists, has_heavy_op)
        }
        _ => false,
    }
}

/// Match `for i in range(0, N): for j in range(i + 1, N): <compute pure F64 from read-only promoted lists>; <update other promoted lists>`
/// where `2 <= N <= 8` and `compute` contains `Sqrt` or `Div`.
pub(crate) fn match_pairwise_2x(
    m: &Module,
    f: &Function,
    i_var: LocalId,
    i_start: i64,
    i_end: i64,
    outer_body: &[Stmt],
    promoted_f64: &HashSet<LocalId>,
) -> Option<PairwiseBody2x> {
    if i_start != 0 || !(3..=8).contains(&i_end) || outer_body.is_empty() {
        return None;
    }
    let mut outer_temps: HashMap<LocalId, Expr> = HashMap::new();
    for s in &outer_body[..outer_body.len() - 1] {
        let StmtKind::Set(l, e) = &s.kind else { return None };
        if !f.locals[l.0 as usize].name.starts_with("$tmp") {
            return None;
        }
        let expanded = subst_temps(e, &outer_temps);
        outer_temps.insert(*l, expanded);
    }
    let StmtKind::ForRange { var: j_var, start: j_start, end: j_end, step: j_step, body: inner } = &outer_body.last()?.kind else {
        return None;
    };
    let j_start_exp = subst_temps(j_start, &outer_temps);
    let j_end_exp = subst_temps(j_end, &outer_temps);
    let j_step_exp = j_step.as_ref().map(|e| subst_temps(e, &outer_temps));
    if j_step_exp.as_ref().is_some_and(|e| !matches!(e.kind, ExprKind::I64(1))) {
        return None;
    }
    if !matches!(j_end_exp.kind, ExprKind::I64(k) if k == i_end) {
        return None;
    }
    // Check `j_start` is `i + 1`.
    let start_ok = match &j_start_exp.kind {
        ExprKind::Binary(BinOp::Add, a, b) => {
            matches!((&a.kind, &b.kind), (ExprKind::Local(l), ExprKind::I64(1)) if *l == i_var)
                || matches!((&a.kind, &b.kind), (ExprKind::I64(1), ExprKind::Local(l)) if *l == i_var)
        }
        _ => false,
    };
    if !start_ok || inner.is_empty() {
        return None;
    }

    // Collect lists written anywhere inside `inner`.
    let mut written_lists = HashSet::new();
    for s in inner {
        match &s.kind {
            StmtKind::Assign(p, _) if !p.path.is_empty() => { written_lists.insert(p.local); }
            StmtKind::Set(..) => {}
            StmtKind::Assign(p, _) if p.path.is_empty() => {}
            _ => return None,
        }
    }
    if written_lists.is_empty() || !written_lists.iter().all(|l| promoted_f64.contains(l)) {
        return None;
    }

    // Split `inner` into the longest prefix of pure `F64` scalar compute statements and
    // the suffix of list-update statements (which may include `$tmp` `I64` index preps).
    let mut compute_stmts = Vec::new();
    let mut compute_locals = HashSet::new();
    let mut has_heavy_op = false;
    let mut split = 0;
    while split < inner.len() {
        let Some((l, e)) = (match &inner[split].kind {
            StmtKind::Set(l, e) => Some((*l, e)),
            StmtKind::Assign(p, e) if p.path.is_empty() => Some((p.local, e)),
            _ => None,
        }) else {
            break;
        };
        if f.local_ty(l) != Ty::F64 {
            break;
        }
        let mut heavy = has_heavy_op;
        if !is_vec_pair_compute_expr(m, f, e, i_var, *j_var, promoted_f64, &written_lists, &mut heavy) {
            break;
        }
        has_heavy_op = heavy;
        compute_locals.insert(l);
        compute_stmts.push((l, e.clone()));
        split += 1;
    }
    if split == 0 || split >= inner.len() || !has_heavy_op {
        return None;
    }
    // Verify update suffix does not overwrite any compute local or loop index.
    for s in &inner[split..] {
        match &s.kind {
            StmtKind::Set(l, _) if *l != i_var && *l != *j_var && !compute_locals.contains(l) => {}
            StmtKind::Assign(p, _) if !p.path.is_empty() => {}
            StmtKind::Assign(p, _) if p.path.is_empty() && p.local != i_var && p.local != *j_var && !compute_locals.contains(&p.local) => {}
            _ => return None,
        }
    }
    let mut pairs = Vec::new();
    for i in i_start..i_end {
        for j in (i + 1)..i_end {
            pairs.push((i, j));
        }
    }
    if pairs.len() < 2 {
        return None;
    }
    Some(PairwiseBody2x {
        i_var,
        j_var: *j_var,
        pairs,
        compute_stmts,
        update_stmts: inner[split..].to_vec(),
    })
}
