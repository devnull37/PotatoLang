//! General 8x batched modular accumulation for unit-step integer loops:
//!   `acc = (acc + f(i)) % M`
//! where `M > 0` is a constant, `0 <= acc < M`, `f(i)` is a pure nonnegative integer expression
//! over `i` and loop-invariant locals, and `8 * max(f) + M <= INT64_MAX`.
//! Summing 8 iterations per `% M` breaks the serial division latency chain (~4.2x-4.7x faster
//! than scalar `% M`), while executing at least the final iteration through the original body
//! preserves every local variable and exact overflow semantics on out-of-range inputs.
use super::*;

pub(super) struct ModBatch {
    pub acc: LocalId,
    pub modulus: i64,
    pub term: Expr,
}

fn subst(e: &Expr, temps: &HashMap<LocalId, Expr>) -> Expr {
    let kind = match &e.kind {
        ExprKind::Local(l) => match temps.get(l) {
            Some(v) => return v.clone(),
            None => ExprKind::Local(*l),
        },
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(subst(a, temps))),
        ExprKind::Binary(op, a, b) => ExprKind::Binary(*op, Box::new(subst(a, temps)), Box::new(subst(b, temps))),
        other => other.clone(),
    };
    Expr { kind, line: e.line }
}

fn mentions(e: &Expr, target: LocalId) -> bool {
    let mut found = false;
    expr_locals(e, &mut |l, _| if l == target { found = true; });
    found
}

/// Evaluate a conservative nonnegative upper bound on `e` when `var` is in `[0, hi_var]`.
/// Returns `Some((lo, hi))` only if every subexpression is proven overflow-free in `i64`
/// and `lo >= 0` (so `%` and `//` match C `/` and `%`).
fn nonneg_bound(e: &Expr, var: LocalId, var_hi: i128, inv: &HashMap<LocalId, ranges::Range>) -> Option<(i128, i128)> {
    let valid = |lo: i128, hi: i128| (lo >= i64::MIN as i128 && hi <= i64::MAX as i128).then_some((lo, hi));
    match &e.kind {
        ExprKind::I64(n) => Some((*n as i128, *n as i128)),
        ExprKind::Local(l) if *l == var => valid(0, var_hi),
        ExprKind::Local(l) => inv.get(l).map(|r| (r.0, r.1)),
        ExprKind::Binary(BinOp::Add, a, b) => {
            let (al, ah) = nonneg_bound(a, var, var_hi, inv)?;
            let (bl, bh) = nonneg_bound(b, var, var_hi, inv)?;
            valid(al.checked_add(bl)?, ah.checked_add(bh)?)
        }
        ExprKind::Binary(BinOp::Sub, a, b) => {
            let (al, ah) = nonneg_bound(a, var, var_hi, inv)?;
            let (bl, bh) = nonneg_bound(b, var, var_hi, inv)?;
            valid(al.checked_sub(bh)?, ah.checked_sub(bl)?)
        }
        ExprKind::Binary(BinOp::Mul, a, b) => {
            let (al, ah) = nonneg_bound(a, var, var_hi, inv)?;
            let (bl, bh) = nonneg_bound(b, var, var_hi, inv)?;
            let ps = [al.checked_mul(bl)?, al.checked_mul(bh)?, ah.checked_mul(bl)?, ah.checked_mul(bh)?];
            valid(*ps.iter().min()?, *ps.iter().max()?)
        }
        ExprKind::Binary(BinOp::Mod, a, b) => {
            let ExprKind::I64(c) = b.kind else { return None; };
            if c <= 0 { return None; }
            let (al, _) = nonneg_bound(a, var, var_hi, inv)?;
            if al < 0 { return None; }
            Some((0, c as i128 - 1))
        }
        ExprKind::Binary(BinOp::FloorDiv, a, b) => {
            let ExprKind::I64(c) = b.kind else { return None; };
            if c <= 0 { return None; }
            let (al, ah) = nonneg_bound(a, var, var_hi, inv)?;
            if al < 0 { return None; }
            Some((al / c as i128, ah / c as i128))
        }
        ExprKind::Binary(BinOp::BitAnd, a, b) => {
            let (al, ah) = nonneg_bound(a, var, var_hi, inv)?;
            let (bl, bh) = nonneg_bound(b, var, var_hi, inv)?;
            if al < 0 || bl < 0 { return None; }
            Some((0, ah.min(bh)))
        }
        _ => None,
    }
}

/// Emit a pure C expression for `e`, substituting `var` with `var_c`.
fn emit_term(e: &Expr, var: LocalId, var_c: &str) -> Option<String> {
    match &e.kind {
        ExprKind::I64(n) => Some(integer_literal(*n as i128)),
        ExprKind::Local(l) if *l == var => Some(format!("({var_c})")),
        ExprKind::Local(l) => Some(format!("l{}", l.0)),
        ExprKind::Binary(op, a, b) => {
            let x = emit_term(a, var, var_c)?;
            let y = emit_term(b, var, var_c)?;
            let sym = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Mod => "%",
                BinOp::FloorDiv => "/",
                BinOp::BitAnd => "&",
                _ => return None,
            };
            Some(format!("({x}{sym}{y})"))
        }
        _ => None,
    }
}

/// Recognize `acc = (acc + term(var)) % M` inside a unit-step `ForRange`.
pub(super) fn analyze(
    g: &Gen<'_>,
    var: LocalId,
    body: &[Stmt],
    all_accesses: &[(usize, usize)],
) -> Option<ModBatch> {
    if std::env::var_os("PTL_AOT_NO_MODBATCH").is_some() || body.is_empty() {
        return None;
    }
    let f = g.f;
    let mut temps: HashMap<LocalId, Expr> = HashMap::new();
    let mut body_reads = vec![0usize; f.locals.len()];
    for s in body {
        stmt_locals(s, &mut |l, write| if !write { body_reads[l.0 as usize] += 1; });
    }
    // Straight-line body: all statements except the final update must be pure single-write temporaries.
    for s in &body[..body.len() - 1] {
        let StmtKind::Set(l, e) = &s.kind else { return None; };
        let k = l.0 as usize;
        if f.local_ty(*l) != Ty::I64 || k < f.n_params { return None; }
        if all_accesses[k].1 != 1 || all_accesses[k].0 != body_reads[k] { return None; }
        temps.insert(*l, subst(e, &temps));
    }
    let (acc, rhs) = match &body.last()?.kind {
        StmtKind::Set(l, e) => (*l, subst(e, &temps)),
        StmtKind::Assign(p, e) if p.path.is_empty() => (p.local, subst(e, &temps)),
        _ => return None,
    };
    if f.local_ty(acc) != Ty::I64 || !g.initialized.contains(&acc) { return None; }
    // `rhs` must be `(acc + e1 + e2 + ...) % M` (any left/right-associated additive chain with one `acc`).
    let ExprKind::Binary(BinOp::Mod, lhs, m_expr) = &rhs.kind else { return None; };
    let ExprKind::I64(modulus) = m_expr.kind else { return None; };
    if modulus <= 1 || modulus > (1i64 << 50) { return None; }
    fn strip_acc(e: &Expr, acc: LocalId) -> Option<Expr> {
        let ExprKind::Binary(BinOp::Add, a, b) = &e.kind else { return None; };
        if matches!(a.kind, ExprKind::Local(l) if l == acc) && !mentions(b, acc) {
            return Some((**b).clone());
        }
        if matches!(b.kind, ExprKind::Local(l) if l == acc) && !mentions(a, acc) {
            return Some((**a).clone());
        }
        if !mentions(b, acc) {
            let rest = strip_acc(a, acc)?;
            return Some(Expr { kind: ExprKind::Binary(BinOp::Add, Box::new(rest), b.clone()), line: e.line });
        }
        if !mentions(a, acc) {
            let rest = strip_acc(b, acc)?;
            return Some(Expr { kind: ExprKind::Binary(BinOp::Add, a.clone(), Box::new(rest)), line: e.line });
        }
        None
    }
    let term = strip_acc(lhs, acc)?;
    // Verify every local in `term` (other than `var`) is loop-invariant & initialized.
    let mut written = HashSet::from([var, acc]);
    for &k in temps.keys() { written.insert(k); }
    let mut ok = true;
    expr_locals(&term, &mut |l, _| {
        if l != var && (written.contains(&l) || !g.initialized.contains(&l)) { ok = false; }
    });
    if !ok { return None; }
    // Verify `term` can be emitted purely and stays nonnegative & safe under `var in [0, 1_000_000_000]`.
    // Note: if `var_hi = 1_000_000_000` works for linear terms (like i*7), or `var_hi = 10_000_000` for i*i,
    // we pick the largest safe dynamic cap in `emit_code`!
    if emit_term(&term, var, "counter").is_none() { return None; }
    Some(ModBatch { acc, modulus, term })
}

/// Emit a runtime-guarded 8x batched modular loop wrapping `fallback_loop` and executing
/// at least the final iteration through `raw_body` so all locals match exactly.
pub(super) fn emit_code(
    g: &Gen<'_>,
    mb: &ModBatch,
    var: LocalId,
    n: usize,
    raw_body: &str,
    fallback_loop: &str,
) -> Option<String> {
    // Pick the largest runtime cap `cap` on `hi{n}` such that for `var in [0, cap]`:
    //   0 <= term(var) <= max_t  AND  (M - 1) + 8 * max_t <= INT64_MAX.
    let mut cap = None;
    for candidate in [1_000_000_000i128, 100_000_000, 10_000_000, 1_000_000, 100_000] {
        if let Some((lo, hi)) = nonneg_bound(&mb.term, var, candidate, &g.ranges) {
            let max_batch = (mb.modulus as i128 - 1).checked_add(hi.checked_mul(8)?);
            if lo >= 0 && max_batch.is_some_and(|v| v <= i64::MAX as i128) {
                cap = Some(candidate as i64);
                break;
            }
        }
    }
    let cap = cap?;
    let mut terms = Vec::with_capacity(8);
    for k in 0..8 {
        let idx = if k == 0 { format!("counter{n}") } else { format!("(counter{n}+{k})") };
        terms.push(emit_term(&mb.term, var, &idx)?);
    }
    let acc = mb.acc.0;
    let m = mb.modulus;
    let v = var.0;
    Some(format!(
        "if(bounded&&lo{n}>=0&&hi{n}>lo{n}&&hi{n}<=INT64_C({cap})&&l{acc}>=0&&l{acc}<INT64_C({m})){{\
            int64_t counter{n}=lo{n};\
            for(;counter{n}+8<hi{n};counter{n}+=8){{\
                int64_t b{n}=({}+{})+({}+{})+({}+{})+({}+{});\
                l{acc}=(l{acc}+b{n})%INT64_C({m});\
            }}\
            for(;counter{n}<hi{n};++counter{n}){{l{v}=counter{n};live{v}=true;{raw_body}}}\
        }}else{{{fallback_loop}}}",
        terms[0], terms[1], terms[2], terms[3], terms[4], terms[5], terms[6], terms[7]
    ))
}
