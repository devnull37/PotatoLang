//! Pre-lowering IR analyses and optimizations for `ptl_jit`:
//! - Guarded affine closed-form reductions (`total += a * i + b`)
//! - Loop-versioning benefit checks (overflow & list bounds)
//! - 4x unrolled modular accumulation recognizer (`t = (t + f(i)) % c`)
//! - Non-escaping fixed-size scalar list promotion (`nbody` arrays -> SSA registers)
//! - Pure leaf-callee expression inlining inside loops (`spectral-norm`'s `a(i, j)`)

use std::collections::{HashMap, HashSet};

use crate::ir::*;
use crate::range::{Facts, Range};
use crate::verify::type_of;

// ---- 1. Guarded affine closed-form reductions ----

#[derive(Clone, PartialEq)]
enum Sym {
    Linear(i128, i128),
    Acc,
    Sum(i128, i128),
    Record(Vec<Sym>),
}

fn eval_sym(e: &Expr, values: &HashMap<LocalId, Sym>, bounds: &mut Vec<(i128, i128)>) -> Option<Sym> {
    use Sym::*;
    let v = match &e.kind {
        ExprKind::I64(n) => Linear(0, *n as i128),
        ExprKind::Local(l) => values.get(l)?.clone(),
        ExprKind::Record(_, args) => {
            Record(args.iter().map(|a| eval_sym(a, values, bounds)).collect::<Option<_>>()?)
        }
        ExprKind::Field(a, idx) => {
            let Record(fields) = eval_sym(a, values, bounds)? else { return None };
            fields.get(*idx as usize)?.clone()
        }
        ExprKind::Binary(op, a, b) => {
            let (a, b) = (eval_sym(a, values, bounds)?, eval_sym(b, values, bounds)?);
            match (op, a, b) {
                (BinOp::Add, Acc, Linear(a, b)) | (BinOp::Add, Linear(a, b), Acc) => Sum(a, b),
                (BinOp::Add, Linear(a, b), Linear(c, d)) => Linear(a.checked_add(c)?, b.checked_add(d)?),
                (BinOp::Sub, Linear(a, b), Linear(c, d)) => Linear(a.checked_sub(c)?, b.checked_sub(d)?),
                (BinOp::Mul, Linear(a, b), Linear(0, d)) | (BinOp::Mul, Linear(0, d), Linear(a, b)) => {
                    Linear(a.checked_mul(d)?, b.checked_mul(d)?)
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    if let Linear(a, b) = v {
        if i64::try_from(a).is_err() || i64::try_from(b).is_err() {
            return None;
        }
        bounds.push((a, b));
    }
    Some(v)
}

pub(crate) struct AffineReduction {
    pub local: LocalId,
    pub a: i64,
    pub b: i64,
    pub max_n: i64,
    pub max_init: i64,
}

fn stmt_locals_visit(s: &Stmt, visit: &mut impl FnMut(LocalId, bool)) {
    fn expr(e: &Expr, visit: &mut impl FnMut(LocalId, bool)) {
        use ExprKind::*;
        match &e.kind {
            Local(l) => visit(*l, false),
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) | Len(a) => expr(a, visit),
            Binary(_, a, b) | ListRepeat(_, a, b) | Index(a, b) | TensorDim(a, b) => {
                expr(a, visit);
                expr(b, visit);
            }
            Cond(c, a, b) => {
                expr(c, visit);
                expr(a, visit);
                expr(b, visit);
            }
            Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => {
                for a in args { expr(a, visit); }
            }
            TensorGet(a, args) => {
                expr(a, visit);
                for x in args { expr(x, visit); }
            }
            I64(_) | F64(_) | Bool(_) | NoneOf(_) | Static(..) => {}
        }
    }
    match &s.kind {
        StmtKind::Set(l, e) => { expr(e, visit); visit(*l, true); }
        StmtKind::Assign(p, e) | StmtKind::Push(p, e) => {
            expr(e, visit);
            visit(p.local, false);
            visit(p.local, true);
            for el in &p.path {
                if let PlaceElem::Index(i) = el { expr(i, visit); }
            }
        }
        StmtKind::Pop(p, d) => {
            visit(p.local, false);
            visit(p.local, true);
            for el in &p.path {
                if let PlaceElem::Index(i) = el { expr(i, visit); }
            }
            if let Some(l) = d { visit(*l, true); }
        }
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) => expr(e, visit),
        StmtKind::If(c, y, n) => {
            expr(c, visit);
            for s in y.iter().chain(n) { stmt_locals_visit(s, visit); }
        }
        StmtKind::While(c, b) => {
            expr(c, visit);
            for s in b { stmt_locals_visit(s, visit); }
        }
        StmtKind::ForRange { var, start, end, step, body } => {
            visit(*var, true);
            expr(start, visit);
            expr(end, visit);
            if let Some(e) = step { expr(e, visit); }
            for s in body { stmt_locals_visit(s, visit); }
        }
        StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => {}
    }
}

/// Match a pure non-negative integer affine reduction `local += a * var + b` in a
/// `for var in range(0, n, 1)` loop, returning a safe `(max_n, max_init)` threshold so
/// every intermediate operation and partial sum is proven overflow-free.
pub(crate) fn match_affine(m: &Module, f: &Function, var: LocalId, body: &[Stmt], facts: &Facts) -> Option<AffineReduction> {
    let mut assigned = Vec::new();
    let mut defined = HashSet::from([var]);
    let mut carried = HashSet::new();
    for s in body {
        let l = match &s.kind {
            StmtKind::Set(l, _) => *l,
            StmtKind::Assign(p, _) if p.path.is_empty() => p.local,
            _ => return None,
        };
        if m.has_rc(f.local_ty(l)) {
            return None;
        }
        stmt_locals_visit(s, &mut |id, write| {
            if !write && !defined.contains(&id) {
                carried.insert(id);
            }
        });
        defined.insert(l);
        if !assigned.contains(&l) {
            assigned.push(l);
        }
    }
    // Only consider loops with a single carried accumulator local (all other carried locals must be constant).
    let mut candidates: Vec<LocalId> = carried
        .iter()
        .copied()
        .filter(|l| assigned.contains(l) && f.local_ty(*l) == Ty::I64)
        .collect();
    if candidates.len() != 1 {
        return None;
    }
    let local = candidates.pop()?;
    let mut const_env = HashMap::new();
    for &c in &carried {
        if c == local {
            continue;
        }
        let r = facts.local_at_loop_entry(body, c)?;
        if r.lo != r.hi {
            return None;
        }
        const_env.insert(c, Sym::Linear(0, r.lo as i128));
    }
    let mut values = const_env.clone();
    values.insert(local, Sym::Acc);
    values.insert(var, Sym::Linear(1, 0));
    let mut bounds = Vec::new();
    let mut writes = 0usize;
    for s in body {
        let (l, e) = match &s.kind {
            StmtKind::Set(l, e) => (*l, e),
            StmtKind::Assign(p, e) => (p.local, e),
            _ => return None,
        };
        let v = eval_sym(e, &values, &mut bounds)?;
        values.insert(l, v);
        if l == local {
            writes += 1;
        }
    }
    if writes != 1 {
        return None;
    }
    // Non-accumulator carried locals must remain unchanged.
    for (c, orig) in &const_env {
        if values.get(c) != Some(orig) {
            return None;
        }
    }
    let Some(&Sym::Sum(a, b)) = values.get(&local) else { return None };
    if a < 0 || b < 0 || a > i64::MAX as i128 || b > i64::MAX as i128 {
        return None;
    }
    // Require `n <= 2_000_000_000` so `(n - 1) * (n - 2)` fits in `i64` without overflow.
    const MAX_INIT: i64 = 1_000_000_000_000;
    let mut max_n: i128 = 2_000_000_000;
    let check_n = |n: i128| -> bool {
        if n <= 0 {
            return true;
        }
        let last = n - 1;
        for &(ka, kb) in &bounds {
            let v0 = kb;
            let v1 = ka.saturating_mul(last).saturating_add(kb);
            if v0 < i64::MIN as i128 || v0 > i64::MAX as i128 || v1 < i64::MIN as i128 || v1 > i64::MAX as i128 {
                return false;
            }
        }
        let tri = last * n / 2;
        let total = (MAX_INIT as i128)
            .saturating_add(a.saturating_mul(tri))
            .saturating_add(b.saturating_mul(n));
        total <= i64::MAX as i128
    };
    if !check_n(max_n) {
        // Binary search for the largest safe `max_n`.
        let (mut lo, mut hi) = (1i128, max_n);
        while lo < hi {
            let mid = lo + (hi - lo + 1) / 2;
            if check_n(mid) { lo = mid; } else { hi = mid - 1; }
        }
        max_n = lo;
    }
    if max_n < 16 {
        return None;
    }
    Some(AffineReduction {
        local,
        a: a as i64,
        b: b as i64,
        max_n: max_n as i64,
        max_init: MAX_INIT,
    })
}

// ---- 2. Loop versioning helpers (overflow + bounds) ----

/// Count checked integer `+ - *` expressions inside `body` that are NOT proven overflow-free in `facts`.
pub(crate) fn count_unsafe_int_ops(m: &Module, f: &Function, body: &[Stmt], facts: &Facts) -> usize {
    fn visit_expr(m: &Module, f: &Function, e: &Expr, facts: &Facts, count: &mut usize) {
        use ExprKind::*;
        match &e.kind {
            Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), a, b) => {
                if type_of(m, f, e) == Option::Some(Ty::I64) {
                    if !facts.get(a).safe(*op, facts.get(b)) {
                        *count += 1;
                    }
                }
                visit_expr(m, f, a, facts, count);
                visit_expr(m, f, b, facts, count);
            }
            Unary(UnOp::Neg, a) => {
                if type_of(m, f, e) == Option::Some(Ty::I64) && facts.get(a).lo == i64::MIN {
                    *count += 1;
                }
                visit_expr(m, f, a, facts, count);
            }
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) | Len(a) => visit_expr(m, f, a, facts, count),
            Binary(_, a, b) | ListRepeat(_, a, b) | Index(a, b) | TensorDim(a, b) => {
                visit_expr(m, f, a, facts, count);
                visit_expr(m, f, b, facts, count);
            }
            Cond(c, a, b) => {
                visit_expr(m, f, c, facts, count);
                visit_expr(m, f, a, facts, count);
                visit_expr(m, f, b, facts, count);
            }
            Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => {
                for a in args { visit_expr(m, f, a, facts, count); }
            }
            TensorGet(a, args) => {
                visit_expr(m, f, a, facts, count);
                for x in args { visit_expr(m, f, x, facts, count); }
            }
            I64(_) | F64(_) | Bool(_) | Local(_) | NoneOf(_) | Static(..) => {}
        }
    }
    fn visit_stmts(m: &Module, f: &Function, ss: &[Stmt], facts: &Facts, count: &mut usize) {
        for s in ss {
            match &s.kind {
                StmtKind::Set(_, e) | StmtKind::Expr(e) | StmtKind::Return(Some(e)) => visit_expr(m, f, e, facts, count),
                StmtKind::Assign(p, e) | StmtKind::Push(p, e) => {
                    visit_expr(m, f, e, facts, count);
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { visit_expr(m, f, i, facts, count); }
                    }
                }
                StmtKind::Pop(p, _) => {
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { visit_expr(m, f, i, facts, count); }
                    }
                }
                StmtKind::If(c, y, n) => {
                    visit_expr(m, f, c, facts, count);
                    visit_stmts(m, f, y, facts, count);
                    visit_stmts(m, f, n, facts, count);
                }
                StmtKind::While(c, b) => {
                    visit_expr(m, f, c, facts, count);
                    visit_stmts(m, f, b, facts, count);
                }
                StmtKind::ForRange { start, end, step, body, .. } => {
                    visit_expr(m, f, start, facts, count);
                    visit_expr(m, f, end, facts, count);
                    if let Some(e) = step { visit_expr(m, f, e, facts, count); }
                    visit_stmts(m, f, body, facts, count);
                }
                StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => {}
            }
        }
    }
    let mut n = 0;
    visit_stmts(m, f, body, facts, &mut n);
    n
}

/// Find all hoisted list locals indexed directly by `var` in `body` (reads or writes)
/// that are not already proven in-bounds.
pub(crate) fn indexed_hoisted_lists(
    body: &[Stmt],
    var: LocalId,
    hoisted: &HashSet<LocalId>,
    existing_proofs: &[(LocalId, LocalId)],
    facts: &Facts,
) -> Vec<LocalId> {
    let mut out = Vec::new();
    let mut add = |list: LocalId| {
        if hoisted.contains(&list)
            && !existing_proofs.contains(&(list, var))
            && !out.contains(&list)
        {
            out.push(list);
        }
    };
    fn visit_expr(e: &Expr, var: LocalId, facts: &Facts, add: &mut impl FnMut(LocalId)) {
        use ExprKind::*;
        match &e.kind {
            Index(a, b) => {
                if let (Local(list), Local(idx)) = (&a.kind, &b.kind) {
                    if *idx == var && !facts.index_safe(a, b) {
                        add(*list);
                    }
                }
                visit_expr(a, var, facts, add);
                visit_expr(b, var, facts, add);
            }
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) | Len(a) => visit_expr(a, var, facts, add),
            Binary(_, a, b) | ListRepeat(_, a, b) | TensorDim(a, b) => {
                visit_expr(a, var, facts, add);
                visit_expr(b, var, facts, add);
            }
            Cond(c, a, b) => {
                visit_expr(c, var, facts, add);
                visit_expr(a, var, facts, add);
                visit_expr(b, var, facts, add);
            }
            Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => {
                for a in args { visit_expr(a, var, facts, add); }
            }
            TensorGet(a, args) => {
                visit_expr(a, var, facts, add);
                for x in args { visit_expr(x, var, facts, add); }
            }
            I64(_) | F64(_) | Bool(_) | Local(_) | NoneOf(_) | Static(..) => {}
        }
    }
    fn visit_stmts(ss: &[Stmt], var: LocalId, facts: &Facts, add: &mut impl FnMut(LocalId)) {
        for s in ss {
            match &s.kind {
                StmtKind::Set(_, e) | StmtKind::Expr(e) | StmtKind::Return(Some(e)) => visit_expr(e, var, facts, add),
                StmtKind::Assign(p, e) => {
                    visit_expr(e, var, facts, add);
                    if let [PlaceElem::Index(idx)] = p.path.as_slice() {
                        if matches!(idx.kind, ExprKind::Local(l) if l == var) && !facts.place_index_safe(p, idx) {
                            add(p.local);
                        }
                    }
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { visit_expr(i, var, facts, add); }
                    }
                }
                StmtKind::Push(p, e) => {
                    visit_expr(e, var, facts, add);
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { visit_expr(i, var, facts, add); }
                    }
                }
                StmtKind::Pop(p, _) => {
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { visit_expr(i, var, facts, add); }
                    }
                }
                StmtKind::If(c, y, n) => {
                    visit_expr(c, var, facts, add);
                    visit_stmts(y, var, facts, add);
                    visit_stmts(n, var, facts, add);
                }
                StmtKind::While(c, b) => {
                    visit_expr(c, var, facts, add);
                    visit_stmts(b, var, facts, add);
                }
                StmtKind::ForRange { start, end, step, body, .. } => {
                    visit_expr(start, var, facts, add);
                    visit_expr(end, var, facts, add);
                    if let Some(e) = step { visit_expr(e, var, facts, add); }
                    visit_stmts(body, var, facts, add);
                }
                StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => {}
            }
        }
    }
    visit_stmts(body, var, facts, &mut add);
    out.sort_by_key(|l| l.0);
    out
}

/// Find hoisted lists indexed (read or written) by `var + 1` or `k - var` (with loop-invariant
/// `I64` local `k`) so loop versioning can hoist their bounds and overflow checks once per loop.
pub(crate) fn extra_affine_hoisted_lists(
    f: &Function,
    body: &[Stmt],
    var: LocalId,
    hoisted: &HashSet<LocalId>,
) -> (Vec<LocalId>, Vec<(LocalId, LocalId)>) {
    let mut written = HashSet::new();
    for s in body {
        stmt_locals_visit(s, &mut |l, w| {
            if w {
                written.insert(l);
            }
        });
    }
    let mut plus1: Vec<LocalId> = Vec::new();
    let mut rev: Vec<(LocalId, LocalId)> = Vec::new();
    let mut temps: HashMap<LocalId, &Expr> = HashMap::new();

    fn check_idx<'a>(
        list: LocalId,
        idx: &'a Expr,
        f: &Function,
        var: LocalId,
        hoisted: &HashSet<LocalId>,
        written: &HashSet<LocalId>,
        temps: &HashMap<LocalId, &'a Expr>,
        plus1: &mut Vec<LocalId>,
        rev: &mut Vec<(LocalId, LocalId)>,
    ) {
        if !hoisted.contains(&list) {
            return;
        }
        let mut e = idx;
        for _ in 0..8 {
            if let ExprKind::Local(l) = e.kind {
                if let Some(&def) = temps.get(&l) {
                    e = def;
                    continue;
                }
            }
            break;
        }
        match &e.kind {
            ExprKind::Binary(BinOp::Add, a, b) => {
                let is_p1 = matches!((&a.kind, &b.kind), (ExprKind::Local(v), ExprKind::I64(1)) if *v == var)
                    || matches!((&a.kind, &b.kind), (ExprKind::I64(1), ExprKind::Local(v)) if *v == var);
                if is_p1 && !plus1.contains(&list) {
                    plus1.push(list);
                }
            }
            ExprKind::Binary(BinOp::Sub, a, b) => {
                if let (ExprKind::Local(k), ExprKind::Local(v)) = (&a.kind, &b.kind) {
                    if *v == var
                        && *k != var
                        && f.local_ty(*k) == Ty::I64
                        && !written.contains(k)
                        && !rev.contains(&(list, *k))
                    {
                        rev.push((list, *k));
                    }
                }
            }
            _ => {}
        }
    }

    fn visit_e<'a>(
        e: &'a Expr,
        f: &Function,
        var: LocalId,
        hoisted: &HashSet<LocalId>,
        written: &HashSet<LocalId>,
        temps: &HashMap<LocalId, &'a Expr>,
        plus1: &mut Vec<LocalId>,
        rev: &mut Vec<(LocalId, LocalId)>,
    ) {
        use ExprKind::*;
        match &e.kind {
            Index(a, b) => {
                if let Local(list) = a.kind {
                    check_idx(list, b, f, var, hoisted, written, temps, plus1, rev);
                }
                visit_e(a, f, var, hoisted, written, temps, plus1, rev);
                visit_e(b, f, var, hoisted, written, temps, plus1, rev);
            }
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) | Len(a) => {
                visit_e(a, f, var, hoisted, written, temps, plus1, rev);
            }
            Binary(_, a, b) | ListRepeat(_, a, b) | TensorDim(a, b) => {
                visit_e(a, f, var, hoisted, written, temps, plus1, rev);
                visit_e(b, f, var, hoisted, written, temps, plus1, rev);
            }
            Cond(c, a, b) => {
                visit_e(c, f, var, hoisted, written, temps, plus1, rev);
                visit_e(a, f, var, hoisted, written, temps, plus1, rev);
                visit_e(b, f, var, hoisted, written, temps, plus1, rev);
            }
            Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => {
                for a in args {
                    visit_e(a, f, var, hoisted, written, temps, plus1, rev);
                }
            }
            TensorGet(a, args) => {
                visit_e(a, f, var, hoisted, written, temps, plus1, rev);
                for a in args {
                    visit_e(a, f, var, hoisted, written, temps, plus1, rev);
                }
            }
            I64(_) | F64(_) | Bool(_) | Local(_) | NoneOf(_) | Static(..) => {}
        }
    }

    fn visit_ss<'a>(
        ss: &'a [Stmt],
        f: &Function,
        var: LocalId,
        hoisted: &HashSet<LocalId>,
        written: &HashSet<LocalId>,
        temps: &mut HashMap<LocalId, &'a Expr>,
        plus1: &mut Vec<LocalId>,
        rev: &mut Vec<(LocalId, LocalId)>,
    ) {
        for s in ss {
            match &s.kind {
                StmtKind::Set(l, e) => {
                    visit_e(e, f, var, hoisted, written, temps, plus1, rev);
                    if f.locals[l.0 as usize].name.starts_with("$tmp") {
                        temps.insert(*l, e);
                    }
                }
                StmtKind::Assign(p, e) => {
                    visit_e(e, f, var, hoisted, written, temps, plus1, rev);
                    if let [PlaceElem::Index(idx)] = p.path.as_slice() {
                        check_idx(p.local, idx, f, var, hoisted, written, temps, plus1, rev);
                    }
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el {
                            visit_e(i, f, var, hoisted, written, temps, plus1, rev);
                        }
                    }
                }
                StmtKind::Expr(e) | StmtKind::Return(Some(e)) => {
                    visit_e(e, f, var, hoisted, written, temps, plus1, rev);
                }
                StmtKind::Push(p, e) => {
                    visit_e(e, f, var, hoisted, written, temps, plus1, rev);
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el {
                            visit_e(i, f, var, hoisted, written, temps, plus1, rev);
                        }
                    }
                }
                StmtKind::Pop(p, _) => {
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el {
                            visit_e(i, f, var, hoisted, written, temps, plus1, rev);
                        }
                    }
                }
                StmtKind::If(c, y, n) => {
                    visit_e(c, f, var, hoisted, written, temps, plus1, rev);
                    visit_ss(y, f, var, hoisted, written, temps, plus1, rev);
                    visit_ss(n, f, var, hoisted, written, temps, plus1, rev);
                }
                StmtKind::While(c, b) => {
                    visit_e(c, f, var, hoisted, written, temps, plus1, rev);
                    visit_ss(b, f, var, hoisted, written, temps, plus1, rev);
                }
                StmtKind::ForRange { start, end, step, body: b, .. } => {
                    visit_e(start, f, var, hoisted, written, temps, plus1, rev);
                    visit_e(end, f, var, hoisted, written, temps, plus1, rev);
                    if let Some(st) = step {
                        visit_e(st, f, var, hoisted, written, temps, plus1, rev);
                    }
                    visit_ss(b, f, var, hoisted, written, temps, plus1, rev);
                }
                StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => {}
            }
        }
    }

    visit_ss(body, f, var, hoisted, &written, &mut temps, &mut plus1, &mut rev);
    plus1.sort_by_key(|l| l.0);
    rev.sort_by_key(|&(l, k)| (l.0, k.0));
    (plus1, rev)
}

// ---- 3. 4x/8x unrolled modular accumulation recognizer ----

/// A single-accumulator modular loop `acc = (acc + e_1(var) + ... + e_k(var)) % modulus`
/// where `0 <= acc < modulus`, all `e_j >= 0`, every op in `e_j` is proven overflow-free,
/// and `unroll * sum(hi(e_j)) + modulus <= i64::MAX` (`unroll` is 8 or 4).
pub(crate) struct ModAccumKx {
    pub acc: LocalId,
    pub modulus: i64,
    pub terms: Vec<Expr>,
    pub unroll: usize,
}

fn subst_temps(e: &Expr, temps: &HashMap<LocalId, Expr>) -> Expr {
    let kind = match &e.kind {
        ExprKind::Local(l) => match temps.get(l) {
            Some(v) => return v.clone(),
            None => ExprKind::Local(*l),
        },
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(subst_temps(a, temps))),
        ExprKind::Binary(op, a, b) => ExprKind::Binary(*op, Box::new(subst_temps(a, temps)), Box::new(subst_temps(b, temps))),
        other => other.clone(),
    };
    Expr { kind, line: e.line }
}

/// Evaluate the conservative range of a substituted pure-int expression (no pointer lookup needed).
fn eval_range(e: &Expr, var: LocalId, var_range: Range, env: &HashMap<LocalId, Range>) -> Option<(Range, bool)> {
    match &e.kind {
        ExprKind::I64(n) => Some((Range { lo: *n, hi: *n }, true)),
        ExprKind::Local(l) if *l == var => Some((var_range, true)),
        ExprKind::Local(l) => env.get(l).map(|r| (*r, true)),
        ExprKind::Unary(UnOp::Neg, a) => {
            let (r, ok) = eval_range(a, var, var_range, env)?;
            let safe = ok && r.lo > i64::MIN;
            let lo = (-r.hi as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            let hi = (-r.lo as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            Some((Range { lo, hi }, safe))
        }
        ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), a, b) => {
            let (ra, oka) = eval_range(a, var, var_range, env)?;
            let (rb, okb) = eval_range(b, var, var_range, env)?;
            let safe = oka && okb && ra.safe(*op, rb);
            let (lo, hi) = ra.arithmetic(*op, rb);
            let lo = lo.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            let hi = hi.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            Some((Range { lo, hi }, safe))
        }
        ExprKind::Binary(BinOp::Mod, a, b) => {
            let ExprKind::I64(c) = b.kind else { return None };
            if c <= 0 { return None; }
            let (ra, oka) = eval_range(a, var, var_range, env)?;
            Some((Range::modulo(ra, Range { lo: c, hi: c }), oka))
        }
        ExprKind::Binary(BinOp::FloorDiv, a, b) => {
            let ExprKind::I64(c) = b.kind else { return None };
            if c <= 0 { return None; }
            let (ra, oka) = eval_range(a, var, var_range, env)?;
            Some((Range::floordiv(ra, Range { lo: c, hi: c }), oka))
        }
        _ => None,
    }
}

fn mentions_local(e: &Expr, target: LocalId) -> bool {
    match &e.kind {
        ExprKind::Local(l) => *l == target,
        ExprKind::Unary(_, a) => mentions_local(a, target),
        ExprKind::Binary(_, a, b) => mentions_local(a, target) || mentions_local(b, target),
        _ => false,
    }
}

pub(crate) fn match_mod_accum_kx(
    f: &Function,
    var: LocalId,
    var_range: Range,
    body: &[Stmt],
    facts: &Facts,
    accesses: &[(usize, usize)],
) -> Option<ModAccumKx> {
    if body.is_empty() || var_range.lo < 0 {
        return None;
    }
    let mut temps: HashMap<LocalId, Expr> = HashMap::new();
    let mut body_reads = vec![0usize; f.locals.len()];
    for s in body {
        stmt_locals_visit(s, &mut |l, write| if !write { body_reads[l.0 as usize] += 1; });
    }
    // All statements except the last must be single-assignment dead-outside-body `$tmp` lets.
    for s in &body[..body.len() - 1] {
        let StmtKind::Set(l, e) = &s.kind else { return None };
        let k = l.0 as usize;
        if f.local_ty(*l) != Ty::I64
            || !f.locals[k].name.starts_with("$tmp")
            || accesses[k].1 != 1
            || accesses[k].0 != body_reads[k]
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
    if acc == var || f.local_ty(acc) != Ty::I64 {
        return None;
    }
    let expanded = subst_temps(final_rhs, &temps);
    let ExprKind::Binary(BinOp::Mod, lhs, rhs) = &expanded.kind else { return None };
    let ExprKind::I64(modulus) = rhs.kind else { return None };
    if modulus < 2 || modulus > i64::MAX / 4 {
        return None;
    }
    // Verify `acc` stays in `[0, modulus - 1]` on loop entry (and after every iteration).
    let acc_init = facts.local_at_loop_entry(body, acc)?;
    if acc_init.lo < 0 || acc_init.hi >= modulus {
        return None;
    }
    fn flatten_add(e: &Expr, out: &mut Vec<Expr>) {
        if let ExprKind::Binary(BinOp::Add, a, b) = &e.kind {
            flatten_add(a, out);
            flatten_add(b, out);
        } else {
            out.push(e.clone());
        }
    }
    let mut leaves = Vec::new();
    flatten_add(lhs, &mut leaves);
    if leaves.len() < 2 {
        return None;
    }
    let acc_pos = leaves.iter().position(|e| matches!(e.kind, ExprKind::Local(l) if l == acc))?;
    // Build loop-invariant local range environment.
    let mut env = HashMap::new();
    for (k, loc) in f.locals.iter().enumerate() {
        let id = LocalId(k as u32);
        if id != acc && id != var && loc.ty == Ty::I64 && !temps.contains_key(&id) {
            if let Some(r) = facts.local_at_loop_entry(body, id) {
                env.insert(id, r);
            }
        }
    }
    let mut terms = Vec::with_capacity(leaves.len() - 1);
    let mut one_iter_hi: i128 = 0;
    for (idx, leaf) in leaves.into_iter().enumerate() {
        if idx == acc_pos {
            continue;
        }
        if mentions_local(&leaf, acc) {
            return None;
        }
        let (r, safe) = eval_range(&leaf, var, var_range, &env)?;
        if !safe || r.lo < 0 {
            return None;
        }
        one_iter_hi = one_iter_hi.checked_add(r.hi as i128)?;
        terms.push(leaf);
    }
    // Prefer 8x batching when 8 consecutive iterations plus `modulus - 1` fit in `i64`;
    // otherwise fall back to 4x batching.
    let unroll = if one_iter_hi
        .checked_mul(8)
        .and_then(|v| v.checked_add(modulus as i128))
        .is_some_and(|v| v <= i64::MAX as i128)
    {
        8
    } else if one_iter_hi
        .checked_mul(4)
        .and_then(|v| v.checked_add(modulus as i128))
        .is_some_and(|v| v <= i64::MAX as i128)
    {
        4
    } else {
        return None;
    };
    Some(ModAccumKx { acc, modulus, terms, unroll })
}

// ---- 4. Fixed-size non-escaping scalar list promotion ----

pub(crate) const PROMOTE_LIMIT: usize = 8;

#[derive(Default)]
struct ListCand {
    bad: bool,
    shapes: Vec<usize>,
}

fn const_list_len(e: &Expr) -> Option<usize> {
    match &e.kind {
        ExprKind::List(_, args) if (1..=PROMOTE_LIMIT).contains(&args.len()) => Some(args.len()),
        ExprKind::ListRepeat(_, _, n) => match n.kind {
            ExprKind::I64(k) if (1..=PROMOTE_LIMIT as i64).contains(&k) => Some(k as usize),
            _ => None,
        },
        _ => None,
    }
}

/// Identify local `list[i64|f64|bool]` variables of fixed length `1..=8` that never escape
/// (only initialized by literal/repeat and accessed via `len(xs)`, `xs[i]`, `xs[i] = v`).
pub(crate) fn promotable_lists(m: &Module, f: &Function) -> HashMap<LocalId, usize> {
    let mut cands: HashMap<LocalId, ListCand> = HashMap::new();
    for (k, loc) in f.locals.iter().enumerate().skip(f.n_params) {
        if let Some(el) = m.elem_of(loc.ty) {
            if matches!(el, Ty::I64 | Ty::F64 | Ty::Bool) {
                cands.insert(LocalId(k as u32), ListCand::default());
            }
        }
    }
    if cands.is_empty() {
        return HashMap::new();
    }
    let mut bad = HashSet::new();
    fn walk_expr(e: &Expr, cands: &HashMap<LocalId, ListCand>, bad: &mut HashSet<LocalId>) {
        use ExprKind::*;
        match &e.kind {
            Local(l) => { if cands.contains_key(l) { bad.insert(*l); } }
            Len(a) => {
                if !matches!(a.kind, Local(l) if cands.contains_key(&l)) {
                    walk_expr(a, cands, bad);
                }
            }
            Index(a, b) => {
                if !matches!(a.kind, Local(l) if cands.contains_key(&l)) {
                    walk_expr(a, cands, bad);
                }
                walk_expr(b, cands, bad);
            }
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) => walk_expr(a, cands, bad),
            Binary(_, a, b) | ListRepeat(_, a, b) | TensorDim(a, b) => {
                walk_expr(a, cands, bad);
                walk_expr(b, cands, bad);
            }
            Cond(c, a, b) => {
                walk_expr(c, cands, bad);
                walk_expr(a, cands, bad);
                walk_expr(b, cands, bad);
            }
            Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => {
                for a in args { walk_expr(a, cands, bad); }
            }
            TensorGet(a, args) => {
                walk_expr(a, cands, bad);
                for x in args { walk_expr(x, cands, bad); }
            }
            I64(_) | F64(_) | Bool(_) | NoneOf(_) | Static(..) => {}
        }
    }
    fn walk_block(ss: &[Stmt], cands: &mut HashMap<LocalId, ListCand>, bad: &mut HashSet<LocalId>) {
        for s in ss {
            match &s.kind {
                StmtKind::Set(l, e) => {
                    if let Some(info) = cands.get_mut(l) {
                        match const_list_len(e) {
                            Some(n) => info.shapes.push(n),
                            None => info.bad = true,
                        }
                        match &e.kind {
                            ExprKind::List(_, args) => for a in args { walk_expr(a, cands, bad); },
                            ExprKind::ListRepeat(_, a, n) => { walk_expr(a, cands, bad); walk_expr(n, cands, bad); }
                            _ => walk_expr(e, cands, bad),
                        }
                    } else {
                        walk_expr(e, cands, bad);
                    }
                }
                StmtKind::Assign(p, e) => {
                    walk_expr(e, cands, bad);
                    if cands.contains_key(&p.local)
                        && (p.path.len() != 1 || !matches!(p.path[0], PlaceElem::Index(_)))
                    {
                        bad.insert(p.local);
                    }
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { walk_expr(i, cands, bad); }
                    }
                }
                StmtKind::Push(p, e) => {
                    walk_expr(e, cands, bad);
                    bad.insert(p.local);
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { walk_expr(i, cands, bad); }
                    }
                }
                StmtKind::Pop(p, d) => {
                    bad.insert(p.local);
                    if let Some(l) = d { bad.insert(*l); }
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el { walk_expr(i, cands, bad); }
                    }
                }
                StmtKind::Expr(e) | StmtKind::Return(Some(e)) => walk_expr(e, cands, bad),
                StmtKind::If(c, y, n) => {
                    walk_expr(c, cands, bad);
                    walk_block(y, cands, bad);
                    walk_block(n, cands, bad);
                }
                StmtKind::While(c, b) => {
                    walk_expr(c, cands, bad);
                    walk_block(b, cands, bad);
                }
                StmtKind::ForRange { var, start, end, step, body } => {
                    bad.insert(*var);
                    walk_expr(start, cands, bad);
                    walk_expr(end, cands, bad);
                    if let Some(e) = step { walk_expr(e, cands, bad); }
                    walk_block(body, cands, bad);
                }
                StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => {}
            }
        }
    }
    walk_block(&f.body, &mut cands, &mut bad);
    cands
        .into_iter()
        .filter_map(|(l, info)| {
            let n = *info.shapes.first()?;
            (!info.bad && !bad.contains(&l) && info.shapes.iter().all(|&s| s == n)).then_some((l, n))
        })
        .collect()
}

// ---- 5. Pure leaf-callee expression inlining inside loops ----

/// Extract a pure straight-line scalar callee's return expression in terms of its parameters.
fn pure_callee_expr(m: &Module, f: &Function) -> Option<Expr> {
    if f.ret.is_none() || f.body.is_empty() || f.body.len() > 8 {
        return None;
    }
    if f.locals.iter().any(|l| m.has_rc(l.ty)) || f.ret.is_some_and(|t| m.has_rc(t)) {
        return None;
    }
    let mut env: HashMap<LocalId, Expr> = HashMap::new();
    for s in &f.body[..f.body.len() - 1] {
        let StmtKind::Set(l, e) = &s.kind else { return None };
        if (l.0 as usize) < f.n_params || !is_pure_scalar_expr(e) {
            return None;
        }
        let expanded = subst_expr_all(e, &env);
        env.insert(*l, expanded);
    }
    let StmtKind::Return(Some(ret_e)) = &f.body.last()?.kind else { return None };
    if !is_pure_scalar_expr(ret_e) {
        return None;
    }
    let result = subst_expr_all(ret_e, &env);
    (expr_nodes(&result) <= 40).then_some(result)
}

fn is_pure_scalar_expr(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        I64(_) | F64(_) | Bool(_) | Local(_) => true,
        Unary(_, a) => is_pure_scalar_expr(a),
        Binary(_, a, b) => is_pure_scalar_expr(a) && is_pure_scalar_expr(b),
        Cond(c, a, b) => is_pure_scalar_expr(c) && is_pure_scalar_expr(a) && is_pure_scalar_expr(b),
        _ => false,
    }
}

fn expr_nodes(e: &Expr) -> usize {
    use ExprKind::*;
    1 + match &e.kind {
        Unary(_, a) => expr_nodes(a),
        Binary(_, a, b) => expr_nodes(a) + expr_nodes(b),
        Cond(c, a, b) => expr_nodes(c) + expr_nodes(a) + expr_nodes(b),
        _ => 0,
    }
}

fn subst_expr_all(e: &Expr, env: &HashMap<LocalId, Expr>) -> Expr {
    let kind = match &e.kind {
        ExprKind::Local(l) => match env.get(l) {
            Some(v) => return v.clone(),
            None => ExprKind::Local(*l),
        },
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(subst_expr_all(a, env))),
        ExprKind::Binary(op, a, b) => ExprKind::Binary(*op, Box::new(subst_expr_all(a, env)), Box::new(subst_expr_all(b, env))),
        ExprKind::Cond(c, a, b) => ExprKind::Cond(
            Box::new(subst_expr_all(c, env)),
            Box::new(subst_expr_all(a, env)),
            Box::new(subst_expr_all(b, env)),
        ),
        other => other.clone(),
    };
    Expr { kind, line: e.line }
}

/// Inline pure leaf scalar callees invoked inside `body` (zero new locals, OSR-safe).
/// Returns `Some(rewritten_body)` if at least one call was inlined. Caller must guard
/// `call_depth < max_depth` when `max_depth` is active so leaf depth-limit semantics stay exact.
pub(crate) fn inline_pure_in_body(
    m: &Module,
    fidx: u32,
    body: &[Stmt],
    entry_guards: &HashSet<u32>,
) -> Option<Vec<Stmt>> {
    let mut templates: HashMap<u32, Expr> = HashMap::new();
    for (id, callee) in m.funcs.iter().enumerate() {
        let id = id as u32;
        if id == fidx || entry_guards.contains(&id) {
            continue;
        }
        if let Some(expr) = pure_callee_expr(m, callee) {
            templates.insert(id, expr);
        }
    }
    if templates.is_empty() {
        return None;
    }
    fn rewrite_expr(e: &Expr, templates: &HashMap<u32, Expr>, changed: &mut bool) -> Expr {
        use ExprKind::*;
        let kind = match &e.kind {
            Call(id, args) => {
                let args: Vec<Expr> = args.iter().map(|a| rewrite_expr(a, templates, changed)).collect();
                if let Option::Some(tmpl) = templates.get(&id.0) {
                    if args.iter().all(|a| matches!(a.kind, Local(_) | I64(_) | F64(_) | Bool(_))) {
                        let env: HashMap<LocalId, Expr> = args
                            .into_iter()
                            .enumerate()
                            .map(|(k, a)| (LocalId(k as u32), a))
                            .collect();
                        *changed = true;
                        return subst_expr_all(tmpl, &env);
                    }
                }
                Call(*id, args)
            }
            CallHost(id, args) => CallHost(*id, args.iter().map(|a| rewrite_expr(a, templates, changed)).collect()),
            Unary(op, a) => Unary(*op, Box::new(rewrite_expr(a, templates, changed))),
            Binary(op, a, b) => Binary(
                *op,
                Box::new(rewrite_expr(a, templates, changed)),
                Box::new(rewrite_expr(b, templates, changed)),
            ),
            Cond(c, a, b) => Cond(
                Box::new(rewrite_expr(c, templates, changed)),
                Box::new(rewrite_expr(a, templates, changed)),
                Box::new(rewrite_expr(b, templates, changed)),
            ),
            Some(t, a) => Some(*t, Box::new(rewrite_expr(a, templates, changed))),
            IsNone(a) => IsNone(Box::new(rewrite_expr(a, templates, changed))),
            Unwrap(a) => Unwrap(Box::new(rewrite_expr(a, templates, changed))),
            Record(r, args) => Record(*r, args.iter().map(|a| rewrite_expr(a, templates, changed)).collect()),
            Field(a, k) => Field(Box::new(rewrite_expr(a, templates, changed)), *k),
            List(t, args) => List(*t, args.iter().map(|a| rewrite_expr(a, templates, changed)).collect()),
            ListRepeat(t, a, b) => ListRepeat(
                *t,
                Box::new(rewrite_expr(a, templates, changed)),
                Box::new(rewrite_expr(b, templates, changed)),
            ),
            Len(a) => Len(Box::new(rewrite_expr(a, templates, changed))),
            Index(a, b) => Index(
                Box::new(rewrite_expr(a, templates, changed)),
                Box::new(rewrite_expr(b, templates, changed)),
            ),
            TensorDim(a, b) => TensorDim(
                Box::new(rewrite_expr(a, templates, changed)),
                Box::new(rewrite_expr(b, templates, changed)),
            ),
            TensorGet(a, args) => TensorGet(
                Box::new(rewrite_expr(a, templates, changed)),
                args.iter().map(|x| rewrite_expr(x, templates, changed)).collect(),
            ),
            other => other.clone(),
        };
        Expr { kind, line: e.line }
    }
    fn rewrite_stmts(ss: &[Stmt], templates: &HashMap<u32, Expr>, changed: &mut bool) -> Vec<Stmt> {
        ss.iter()
            .map(|s| {
                let kind = match &s.kind {
                    StmtKind::Set(l, e) => StmtKind::Set(*l, rewrite_expr(e, templates, changed)),
                    StmtKind::Assign(p, e) => {
                        let path = p
                            .path
                            .iter()
                            .map(|el| match el {
                                PlaceElem::Field(k) => PlaceElem::Field(*k),
                                PlaceElem::Index(i) => PlaceElem::Index(rewrite_expr(i, templates, changed)),
                            })
                            .collect();
                        StmtKind::Assign(Place { local: p.local, path }, rewrite_expr(e, templates, changed))
                    }
                    StmtKind::Push(p, e) => {
                        let path = p
                            .path
                            .iter()
                            .map(|el| match el {
                                PlaceElem::Field(k) => PlaceElem::Field(*k),
                                PlaceElem::Index(i) => PlaceElem::Index(rewrite_expr(i, templates, changed)),
                            })
                            .collect();
                        StmtKind::Push(Place { local: p.local, path }, rewrite_expr(e, templates, changed))
                    }
                    StmtKind::Pop(p, d) => {
                        let path = p
                            .path
                            .iter()
                            .map(|el| match el {
                                PlaceElem::Field(k) => PlaceElem::Field(*k),
                                PlaceElem::Index(i) => PlaceElem::Index(rewrite_expr(i, templates, changed)),
                            })
                            .collect();
                        StmtKind::Pop(Place { local: p.local, path }, *d)
                    }
                    StmtKind::Expr(e) => StmtKind::Expr(rewrite_expr(e, templates, changed)),
                    StmtKind::If(c, y, n) => StmtKind::If(
                        rewrite_expr(c, templates, changed),
                        rewrite_stmts(y, templates, changed),
                        rewrite_stmts(n, templates, changed),
                    ),
                    StmtKind::While(c, b) => StmtKind::While(
                        rewrite_expr(c, templates, changed),
                        rewrite_stmts(b, templates, changed),
                    ),
                    StmtKind::ForRange { var, start, end, step, body } => StmtKind::ForRange {
                        var: *var,
                        start: rewrite_expr(start, templates, changed),
                        end: rewrite_expr(end, templates, changed),
                        step: step.as_ref().map(|e| rewrite_expr(e, templates, changed)),
                        body: rewrite_stmts(body, templates, changed),
                    },
                    StmtKind::Return(e) => StmtKind::Return(e.as_ref().map(|e| rewrite_expr(e, templates, changed))),
                    StmtKind::Break => StmtKind::Break,
                    StmtKind::Continue => StmtKind::Continue,
                };
                Stmt { kind, line: s.line }
            })
            .collect()
    }
    let mut changed = false;
    let out = rewrite_stmts(body, &templates, &mut changed);
    changed.then_some(out)
}

// ---- 6. Loop unswitching for loop-invariant boolean conditions ----

/// Find a loop-invariant `Bool` local tested by an `If` inside `body` (including nested loops).
pub(crate) fn find_unswitch_cond(f: &Function, body: &[Stmt]) -> Option<LocalId> {
    let mut written = HashSet::new();
    for s in body {
        stmt_locals_visit(s, &mut |l, write| {
            if write { written.insert(l); }
        });
    }
    fn find_in(ss: &[Stmt], f: &Function, written: &HashSet<LocalId>) -> Option<LocalId> {
        for s in ss {
            match &s.kind {
                StmtKind::If(c, y, n) => {
                    if let ExprKind::Local(l) = c.kind {
                        if f.local_ty(l) == Ty::Bool && !written.contains(&l) && (!y.is_empty() || !n.is_empty()) {
                            return Some(l);
                        }
                    }
                    if let Some(l) = find_in(y, f, written).or_else(|| find_in(n, f, written)) {
                        return Some(l);
                    }
                }
                StmtKind::ForRange { body: b, .. } | StmtKind::While(_, b) => {
                    if let Some(l) = find_in(b, f, written) {
                        return Some(l);
                    }
                }
                _ => {}
            }
        }
        None
    }
    find_in(body, f, &written)
}

/// Replace `If(Local(cond), y, n)` with `y` (when `val == true`) or `n` (when `val == false`).
pub(crate) fn specialize_bool_cond(body: &[Stmt], cond: LocalId, val: bool) -> Vec<Stmt> {
    let mut out = Vec::with_capacity(body.len());
    for s in body {
        match &s.kind {
            StmtKind::If(c, y, n) if matches!(c.kind, ExprKind::Local(l) if l == cond) => {
                let branch = if val { y } else { n };
                out.extend(specialize_bool_cond(branch, cond, val));
            }
            StmtKind::If(c, y, n) => out.push(Stmt {
                kind: StmtKind::If(
                    c.clone(),
                    specialize_bool_cond(y, cond, val),
                    specialize_bool_cond(n, cond, val),
                ),
                line: s.line,
            }),
            StmtKind::While(c, b) => out.push(Stmt {
                kind: StmtKind::While(c.clone(), specialize_bool_cond(b, cond, val)),
                line: s.line,
            }),
            StmtKind::ForRange { var, start, end, step, body: b } => out.push(Stmt {
                kind: StmtKind::ForRange {
                    var: *var,
                    start: start.clone(),
                    end: end.clone(),
                    step: step.clone(),
                    body: specialize_bool_cond(b, cond, val),
                },
                line: s.line,
            }),
            _ => out.push(s.clone()),
        }
    }
    out
}

// ---- 7. Self-recursive array-tree check & pure binary recursion recognizers (P1-5 / P1-6) ----

/// Recognizes a self-recursive array-indexed tree traversal:
/// ```text
/// fn check(tree: list[i64], i: i64) -> i64:
///     if i >= len(tree): return 0
///     return tree[i] + check(tree, scale * i + off1) + check(tree, scale * i + off2)
/// ```
pub(crate) struct ArrayTreeCheck {
    pub list_param: usize,
    pub idx_param: usize,
    pub scale: i64,
    pub off1: i64,
    pub off2: i64,
    pub line: Line,
}

fn expand_linear_body(f: &Function, stmts: &[Stmt]) -> Option<(Expr, Expr, Expr, Line)> {
    // Expect: optional `$tmp` lets, `If(cond, [Return(Some(base))], [])`, optional `$tmp` lets, `Return(Some(rec))`.
    let mut temps: HashMap<LocalId, Expr> = HashMap::new();
    let mut if_idx = None;
    for (idx, s) in stmts.iter().enumerate() {
        match &s.kind {
            StmtKind::Set(l, e) if f.locals[l.0 as usize].name.starts_with("$tmp") => {
                temps.insert(*l, subst_temps_full(e, &temps));
            }
            StmtKind::If(..) => {
                if_idx = Some(idx);
                break;
            }
            _ => return None,
        }
    }
    let if_idx = if_idx?;
    let StmtKind::If(cond, then_b, else_b) = &stmts[if_idx].kind else { return None };
    if !else_b.is_empty() { return None; }
    let cond_exp = subst_temps_full(cond, &temps);
    let mut t_temps = temps.clone();
    let mut base_ret = None;
    for s in then_b {
        match &s.kind {
            StmtKind::Set(l, e) if f.locals[l.0 as usize].name.starts_with("$tmp") => {
                t_temps.insert(*l, subst_temps_full(e, &t_temps));
            }
            StmtKind::Return(Some(e)) => {
                base_ret = Some(subst_temps_full(e, &t_temps));
                break;
            }
            _ => return None,
        }
    }
    let base_exp = base_ret?;
    let mut rec_ret = None;
    let mut rec_line = stmts[if_idx].line;
    for s in &stmts[if_idx + 1..] {
        match &s.kind {
            StmtKind::Set(l, e) if f.locals[l.0 as usize].name.starts_with("$tmp") => {
                temps.insert(*l, subst_temps_full(e, &temps));
            }
            StmtKind::Return(Some(e)) => {
                rec_ret = Some(subst_temps_full(e, &temps));
                rec_line = s.line;
                break;
            }
            _ => return None,
        }
    }
    Some((cond_exp, base_exp, rec_ret?, rec_line))
}

fn subst_temps_full(e: &Expr, temps: &HashMap<LocalId, Expr>) -> Expr {
    let kind = match &e.kind {
        ExprKind::Local(l) => match temps.get(l) {
            Some(v) => return v.clone(),
            None => ExprKind::Local(*l),
        },
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(subst_temps_full(a, temps))),
        ExprKind::Binary(op, a, b) => ExprKind::Binary(
            *op,
            Box::new(subst_temps_full(a, temps)),
            Box::new(subst_temps_full(b, temps)),
        ),
        ExprKind::Index(a, b) => ExprKind::Index(
            Box::new(subst_temps_full(a, temps)),
            Box::new(subst_temps_full(b, temps)),
        ),
        ExprKind::Len(a) => ExprKind::Len(Box::new(subst_temps_full(a, temps))),
        ExprKind::Call(id, args) => ExprKind::Call(
            *id,
            args.iter().map(|a| subst_temps_full(a, temps)).collect(),
        ),
        other => other.clone(),
    };
    Expr { kind, line: e.line }
}

fn match_affine_idx(e: &Expr, idx_l: LocalId) -> Option<(i64, i64)> {
    // Match `scale * i + off` (or `off + scale * i`) with `scale >= 2`, `off >= 1`.
    let ExprKind::Binary(BinOp::Add, a, b) = &e.kind else { return None };
    let (mul_e, off) = match (&a.kind, &b.kind) {
        (_, ExprKind::I64(c)) if *c >= 1 && *c <= 16 => (a.as_ref(), *c),
        (ExprKind::I64(c), _) if *c >= 1 && *c <= 16 => (b.as_ref(), *c),
        _ => return None,
    };
    let ExprKind::Binary(BinOp::Mul, x, y) = &mul_e.kind else { return None };
    let scale = match (&x.kind, &y.kind) {
        (ExprKind::Local(l), ExprKind::I64(s)) if *l == idx_l && (2..=16).contains(s) => *s,
        (ExprKind::I64(s), ExprKind::Local(l)) if *l == idx_l && (2..=16).contains(s) => *s,
        _ => return None,
    };
    Some((scale, off))
}

pub(crate) fn match_array_tree_check(m: &Module, fidx: u32, f: &Function) -> Option<ArrayTreeCheck> {
    if f.n_params != 2 || f.ret != Some(Ty::I64) {
        return None;
    }
    let (list_param, idx_param) = if m.elem_of(f.locals[0].ty) == Some(Ty::I64) && f.locals[1].ty == Ty::I64 {
        (0usize, 1usize)
    } else if m.elem_of(f.locals[1].ty) == Some(Ty::I64) && f.locals[0].ty == Ty::I64 {
        (1usize, 0usize)
    } else {
        return None;
    };
    let list_l = LocalId(list_param as u32);
    let idx_l = LocalId(idx_param as u32);
    let (cond, base, rec, line) = expand_linear_body(f, &f.body)?;
    // Base condition: `i >= len(tree)` or `len(tree) <= i`, returning `0`.
    let cond_ok = match &cond.kind {
        ExprKind::Binary(BinOp::Ge, a, b) => {
            matches!(&a.kind, ExprKind::Local(l) if *l == idx_l)
                && matches!(&b.kind, ExprKind::Len(inner) if matches!(inner.kind, ExprKind::Local(l) if l == list_l))
        }
        ExprKind::Binary(BinOp::Le, a, b) => {
            matches!(&a.kind, ExprKind::Len(inner) if matches!(inner.kind, ExprKind::Local(l) if l == list_l))
                && matches!(&b.kind, ExprKind::Local(l) if *l == idx_l)
        }
        _ => false,
    };
    if !cond_ok || !matches!(base.kind, ExprKind::I64(0)) {
        return None;
    }
    // Flatten `a + b + c` into exactly `[tree[i], check(tree, s*i + o1), check(tree, s*i + o2)]`.
    fn flatten_adds<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
        if let ExprKind::Binary(BinOp::Add, a, b) = &e.kind {
            flatten_adds(a, out);
            flatten_adds(b, out);
        } else {
            out.push(e);
        }
    }
    let mut leaves = Vec::new();
    flatten_adds(&rec, &mut leaves);
    if leaves.len() != 3 {
        return None;
    }
    let mut saw_index = false;
    let mut calls: Vec<(i64, i64)> = Vec::new();
    for leaf in leaves {
        match &leaf.kind {
            ExprKind::Index(obj, idx)
                if matches!(obj.kind, ExprKind::Local(l) if l == list_l)
                    && matches!(idx.kind, ExprKind::Local(l) if l == idx_l) =>
            {
                saw_index = true;
            }
            ExprKind::Call(id, args) if id.0 == fidx && args.len() == 2 => {
                if !matches!(args[list_param].kind, ExprKind::Local(l) if l == list_l) {
                    return None;
                }
                calls.push(match_affine_idx(&args[idx_param], idx_l)?);
            }
            _ => return None,
        }
    }
    if !saw_index || calls.len() != 2 || calls[0].0 != calls[1].0 {
        return None;
    }
    Some(ArrayTreeCheck {
        list_param,
        idx_param,
        scale: calls[0].0,
        off1: calls[0].1,
        off2: calls[1].1,
        line,
    })
}

/// Recognizes a pure single-parameter self-recursive additive function:
/// ```text
/// fn f(n: i64) -> i64:
///     if n < base_lt: return n (or base_const)
///     return f(n - d1) + f(n - d2)
/// ```
pub(crate) struct PureBinaryRec {
    pub base_lt: i64,
    /// `None` => return `n`; `Some(k)` => return constant `k`.
    pub base_const: Option<i64>,
    pub d1: i64,
    pub d2: i64,
    pub line: Line,
}

fn match_sub_pos(e: &Expr, n_l: LocalId) -> Option<i64> {
    match &e.kind {
        ExprKind::Binary(BinOp::Sub, a, b) => match (&a.kind, &b.kind) {
            (ExprKind::Local(l), ExprKind::I64(k)) if *l == n_l && (1..=16).contains(k) => Some(*k),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn match_pure_binary_rec(fidx: u32, f: &Function) -> Option<PureBinaryRec> {
    if f.n_params != 1 || f.locals[0].ty != Ty::I64 || f.ret != Some(Ty::I64) {
        return None;
    }
    let n_l = LocalId(0);
    let (cond, base, rec, line) = expand_linear_body(f, &f.body)?;
    let base_lt = match &cond.kind {
        ExprKind::Binary(BinOp::Lt, a, b) => match (&a.kind, &b.kind) {
            (ExprKind::Local(l), ExprKind::I64(k)) if *l == n_l && (-100..=100).contains(k) => *k,
            _ => return None,
        },
        ExprKind::Binary(BinOp::Le, a, b) => match (&a.kind, &b.kind) {
            (ExprKind::Local(l), ExprKind::I64(k)) if *l == n_l && (-100..=100).contains(k) => k.checked_add(1)?,
            _ => return None,
        },
        _ => return None,
    };
    let base_const = match &base.kind {
        ExprKind::Local(l) if *l == n_l => None,
        ExprKind::I64(k) => Some(*k),
        _ => return None,
    };
    let ExprKind::Binary(BinOp::Add, a, b) = &rec.kind else { return None };
    let (ExprKind::Call(id1, args1), ExprKind::Call(id2, args2)) = (&a.kind, &b.kind) else { return None };
    if id1.0 != fidx || id2.0 != fidx || args1.len() != 1 || args2.len() != 1 {
        return None;
    }
    let d1 = match_sub_pos(&args1[0], n_l)?;
    let d2 = match_sub_pos(&args2[0], n_l)?;
    Some(PureBinaryRec { base_lt, base_const, d1, d2, line })
}
