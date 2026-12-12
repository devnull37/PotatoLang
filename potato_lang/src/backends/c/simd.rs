//! General AVX2 SIMD codegen passes for C AOT (guarded by `#ifdef __AVX2__` with automatic
//! scalar fallback). Every transform preserves exact IEEE-754 left-to-right operation order,
//! Yukon finite-float checks (`dfinite`), checked integer semantics, and loop-exit locals.
//!
//! Three general loop patterns are recognized purely from the typed IR:
//!   1. `try_lockstep_while`: unit-step `ForRange` wrapping a `loops::short`-proven bounded
//!      pure-scalar `While` + scalar accumulation -> 4-wide lockstep AVX2 with active lane mask.
//!   2. `try_float_reduction`: inner unit-step `ForRange` accumulating `s += f(j, u[j])` with
//!      pure integer index math and inlined pure scalar calls -> 4-wide AVX2 (`vpmulld` +
//!      `vcvtdq2pd` + `vdivpd` + `vmulpd`) with exact left-to-right IEEE-754 scalar summation.
//!   3. `try_pair_loop`: small constant-trip nested loop (`<= 32` iterations) over promoted
//!      stack arrays where a read-only array subset feeds pure float expressions and a disjoint
//!      subset receives `+=`/`-=` updates -> fissioned 4-wide AVX2 + 2-wide SSE2 computation
//!      followed by updates in exact original iteration order.
use super::*;

fn subst_expr(e: &Expr, defs: &HashMap<LocalId, Expr>) -> Expr {
    let kind = match &e.kind {
        ExprKind::Local(l) => match defs.get(l) {
            Some(v) => return v.clone(),
            None => ExprKind::Local(*l),
        },
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(subst_expr(a, defs))),
        ExprKind::Binary(op, a, b) => ExprKind::Binary(
            *op,
            Box::new(subst_expr(a, defs)),
            Box::new(subst_expr(b, defs)),
        ),
        ExprKind::Index(a, b) => ExprKind::Index(
            Box::new(subst_expr(a, defs)),
            Box::new(subst_expr(b, defs)),
        ),
        ExprKind::Call(id, args) => ExprKind::Call(
            *id,
            args.iter().map(|a| subst_expr(a, defs)).collect(),
        ),
        other => other.clone(),
    };
    Expr { kind, line: e.line }
}

/// Inline a pure single-return scalar function `fn(p0, p1, ...) -> f64` into an `Expr`.
fn inline_pure_call(m: &Module, id: FuncId, args: &[Expr], depth: usize) -> Option<Expr> {
    if depth > 4 { return None; }
    let f = m.func(id);
    if f.ret != Some(Ty::F64) || args.len() != f.n_params { return None; }
    // Must be straight-line `Set`s followed by `Return(Some(e))`, no calls/effects/loops.
    let mut env: HashMap<LocalId, Expr> = HashMap::new();
    for (k, a) in args.iter().enumerate() {
        env.insert(LocalId(k as u32), a.clone());
    }
    for s in &f.body {
        match &s.kind {
            StmtKind::Set(l, e) => {
                let expanded = subst_expr(e, &env);
                env.insert(*l, expanded);
            }
            StmtKind::Return(Some(e)) => {
                return Some(subst_expr(e, &env));
            }
            _ => return None,
        }
    }
    None
}

// ============================================================================================
// 1. Lockstep 4-wide AVX2 vectorization of bounded `While` inside unit-step `ForRange`
// ============================================================================================

/// Emit a 4-wide AVX2 double expression (`__m256d`) for `e`.
/// `vec_f` maps float locals that already hold a `__m256d` value to their C name.
/// `x_var` is the outer loop induction variable (`LocalId`) whose `__m256d` float vector is `vx_name`.
fn emit_v4d_lockstep(
    e: &Expr,
    f: &Function,
    x_var: LocalId,
    vx_name: &str,
    vec_f: &HashMap<LocalId, String>,
    inv_ok: &dyn Fn(LocalId) -> bool,
    div_denoms: &mut Vec<String>,
) -> Option<String> {
    match &e.kind {
        ExprKind::F64(v) if v.is_finite() => Some(format!("_mm256_set1_pd({v:.17e})")),
        ExprKind::Local(l) if f.local_ty(*l) == Ty::F64 => {
            if let Some(name) = vec_f.get(l) {
                Some(name.clone())
            } else if inv_ok(*l) {
                Some(format!("_mm256_set1_pd(l{})", l.0))
            } else {
                None
            }
        }
        ExprKind::Unary(UnOp::IntToFloat, a) => match &a.kind {
            ExprKind::Local(l) if *l == x_var => Some(vx_name.to_string()),
            ExprKind::Local(l) if f.local_ty(*l) == Ty::I64 && inv_ok(*l) => {
                Some(format!("_mm256_set1_pd((double)l{})", l.0))
            }
            ExprKind::I64(n) => Some(format!("_mm256_set1_pd((double)INT64_C({n}))")),
            _ => None,
        },
        ExprKind::Unary(UnOp::Neg, a) => {
            let x = emit_v4d_lockstep(a, f, x_var, vx_name, vec_f, inv_ok, div_denoms)?;
            Some(format!("_mm256_sub_pd(_mm256_setzero_pd(),{x})"))
        }
        ExprKind::Unary(UnOp::Abs, a) => {
            let x = emit_v4d_lockstep(a, f, x_var, vx_name, vec_f, inv_ok, div_denoms)?;
            Some(format!("_mm256_and_pd({x},sv_abs)"))
        }
        ExprKind::Unary(UnOp::Sqrt, a) => {
            let x = emit_v4d_lockstep(a, f, x_var, vx_name, vec_f, inv_ok, div_denoms)?;
            Some(format!("_mm256_sqrt_pd({x})"))
        }
        ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div), a, b) => {
            let x = emit_v4d_lockstep(a, f, x_var, vx_name, vec_f, inv_ok, div_denoms)?;
            let y = emit_v4d_lockstep(b, f, x_var, vx_name, vec_f, inv_ok, div_denoms)?;
            let intr = match op {
                BinOp::Add => "_mm256_add_pd",
                BinOp::Sub => "_mm256_sub_pd",
                BinOp::Mul => "_mm256_mul_pd",
                BinOp::Div => {
                    // Track denominator finiteness if it is not a simple broadcast/constant.
                    if !matches!(b.kind, ExprKind::F64(_) | ExprKind::Unary(UnOp::IntToFloat, _)) {
                        div_denoms.push(y.clone());
                    }
                    "_mm256_div_pd"
                }
                _ => unreachable!(),
            };
            Some(format!("{intr}({x},{y})"))
        }
        _ => None,
    }
}

/// Try to emit a 4-wide AVX2 lockstep loop for a unit-step `ForRange` wrapping a bounded `While`.
pub(super) fn try_lockstep_while(
    g: &Gen<'_>,
    var: LocalId,
    n: usize,
    body: &[Stmt],
    raw_body: &str,
    fallback_loop: &str,
) -> Option<String> {
    if std::env::var_os("PTL_AOT_NO_SIMD").is_some() || !g.float_deferred || !g.float_local {
        return None;
    }
    let f = g.f;
    // Locate the single `While(true, wbody)` statement in `body`.
    let mut while_idx = None;
    for (idx, s) in body.iter().enumerate() {
        match &s.kind {
            StmtKind::While(Expr { kind: ExprKind::Bool(true), .. }, _) => {
                if while_idx.is_some() { return None; }
                while_idx = Some(idx);
            }
            StmtKind::ForRange { .. } | StmtKind::While(..) | StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue => {
                return None;
            }
            _ => {}
        }
    }
    let wi = while_idx?;
    let StmtKind::While(_, wbody) = &body[wi].kind else { unreachable!() };
    let prelude = &body[..wi];
    let epilogue = &body[wi + 1..];

    // Prelude must be straight-line scalar Sets initializing float/int locals.
    let mut pre_sets: Vec<(LocalId, Expr)> = vec![];
    let mut pre_written: HashSet<LocalId> = HashSet::from([var]);
    let mut init_ints: HashMap<LocalId, i64> = HashMap::new();
    for s in prelude {
        let StmtKind::Set(l, e) = &s.kind else { return None; };
        if !matches!(f.local_ty(*l), Ty::F64 | Ty::I64) { return None; }
        if let ExprKind::I64(c) = e.kind { init_ints.insert(*l, c); }
        pre_sets.push((*l, e.clone()));
        pre_written.insert(*l);
    }

    // Parse `wbody`:
    //   1. counter increment at end: `Assign(k, k + 1)`
    //   2. guard prefix ending in `If(!flag, [Break], [])` where `flag = (k < limit) && (f_expr <= bound)`
    //   3. pure float state updates between Break and counter increment.
    let Some(Stmt { kind: StmtKind::Assign(kp, Expr { kind: ExprKind::Binary(BinOp::Add, ka, kb), .. }), .. }) = wbody.last() else {
        return None;
    };
    if !kp.path.is_empty() || !matches!(ka.kind, ExprKind::Local(l) if l == kp.local) || !matches!(kb.kind, ExprKind::I64(1)) {
        return None;
    }
    let k_var = kp.local;
    let k_init = *init_ints.get(&k_var)?;

    // Find the `If(!flag, [Break], [])` statement inside `wbody`.
    let mut break_idx = None;
    let mut break_flag = None;
    for (idx, s) in wbody[..wbody.len() - 1].iter().enumerate() {
        if let StmtKind::If(Expr { kind: ExprKind::Unary(UnOp::Not, inner), .. }, yes, no) = &s.kind {
            if no.is_empty() && yes.len() == 1 && matches!(yes[0].kind, StmtKind::Break) {
                if let ExprKind::Local(fl) = inner.kind {
                    if break_idx.is_some() { return None; }
                    break_idx = Some(idx);
                    break_flag = Some(fl);
                }
            }
        }
    }
    let (bi, flag_var) = (break_idx?, break_flag?);
    let cond_stmts = &wbody[..bi];
    let update_stmts = &wbody[bi + 1..wbody.len() - 1];

    // Extract `(k < limit)` and `(f_expr <= bound | f_expr < bound)` from `cond_stmts`.
    let mut cdefs: HashMap<LocalId, Expr> = HashMap::new();
    let mut k_limit: Option<i64> = None;
    let mut f_cond: Option<(Expr, BinOp, f64)> = None;
    for s in cond_stmts {
        match &s.kind {
            StmtKind::Set(l, e) => {
                let se = subst_expr(e, &cdefs);
                if *l == flag_var {
                    if let ExprKind::Binary(BinOp::Lt, a, b) = &se.kind {
                        if matches!(a.kind, ExprKind::Local(kl) if kl == k_var) {
                            if let ExprKind::I64(lim) = b.kind { k_limit = Some(lim); }
                        }
                    }
                }
                cdefs.insert(*l, se);
            }
            StmtKind::If(Expr { kind: ExprKind::Local(fl), .. }, yes, no) if *fl == flag_var && no.is_empty() => {
                let mut inner_defs = cdefs.clone();
                for ys in yes {
                    let StmtKind::Set(l, e) = &ys.kind else { return None; };
                    let se = subst_expr(e, &inner_defs);
                    if *l == flag_var {
                        if let ExprKind::Binary(op @ (BinOp::Le | BinOp::Lt), a, b) = &se.kind {
                            if let ExprKind::F64(bv) = b.kind {
                                if bv.is_finite() {
                                    f_cond = Some(((**a).clone(), *op, bv));
                                }
                            }
                        }
                    }
                    inner_defs.insert(*l, se);
                }
            }
            _ => return None,
        }
    }
    let k_limit = k_limit?;
    if k_limit <= k_init || k_limit - k_init > 1024 { return None; }
    let (f_cond_expr, f_cond_op, f_cond_bound) = f_cond?;

    // Check `update_stmts`: must be pure straight-line float Sets/Assigns (no control flow, no calls, no write to k_var).
    let mut float_states: Vec<LocalId> = vec![];
    let mut state_set: HashSet<LocalId> = HashSet::new();
    let mut step_ops: Vec<(LocalId, Expr, bool)> = vec![]; // (target, rhs, is_state_assign)
    for s in update_stmts {
        match &s.kind {
            StmtKind::Set(l, e) => {
                if f.local_ty(*l) != Ty::F64 || *l == k_var { return None; }
                step_ops.push((*l, e.clone(), false));
            }
            StmtKind::Assign(p, e) if p.path.is_empty() => {
                if f.local_ty(p.local) != Ty::F64 || p.local == k_var { return None; }
                if state_set.insert(p.local) { float_states.push(p.local); }
                step_ops.push((p.local, e.clone(), true));
            }
            _ => return None,
        }
    }
    if float_states.is_empty() { return None; }

    // Check `epilogue`: must update a single integer accumulator `acc` conditionally on `k == C`:
    //   Set(t0, Local(k)); Set(t1, I64(C)); If(t0 == t1, [Assign(acc, acc + 1)], [])
    let mut edefs: HashMap<LocalId, Expr> = HashMap::new();
    let mut acc_info: Option<(LocalId, i64, i64)> = None; // (acc_local, target_k, delta)
    for s in epilogue {
        match &s.kind {
            StmtKind::Set(l, e) => {
                edefs.insert(*l, subst_expr(e, &edefs));
            }
            StmtKind::If(cond, yes, no) if no.is_empty() && yes.len() == 1 && acc_info.is_none() => {
                let c = subst_expr(cond, &edefs);
                let ExprKind::Binary(BinOp::Eq, a, b) = &c.kind else { return None; };
                let target_k = match (&a.kind, &b.kind) {
                    (ExprKind::Local(kl), ExprKind::I64(tk)) if *kl == k_var => *tk,
                    (ExprKind::I64(tk), ExprKind::Local(kl)) if *kl == k_var => *tk,
                    _ => return None,
                };
                let StmtKind::Assign(p, rhs) = &yes[0].kind else { return None; };
                if !p.path.is_empty() || f.local_ty(p.local) != Ty::I64 || !g.initialized.contains(&p.local) {
                    return None;
                }
                let ExprKind::Binary(BinOp::Add, ra, rb) = &rhs.kind else { return None; };
                let delta = match (&ra.kind, &rb.kind) {
                    (ExprKind::Local(al), ExprKind::I64(d)) if *al == p.local => *d,
                    (ExprKind::I64(d), ExprKind::Local(al)) if *al == p.local => *d,
                    _ => return None,
                };
                if delta != 1 { return None; }
                acc_info = Some((p.local, target_k, delta));
            }
            _ => return None,
        }
    }
    let (acc_local, target_k, _delta) = acc_info?;

    // Determine all locals written in `body` so we know what is loop-invariant.
    let mut body_written: HashSet<LocalId> = HashSet::from([var]);
    for s in body {
        stmt_locals(s, &mut |l, w| if w { body_written.insert(l); });
    }
    let inv_ok = |l: LocalId| !body_written.contains(&l) && g.initialized.contains(&l);

    // Emit vectorized prelude.
    let mut vec_f: HashMap<LocalId, String> = HashMap::new();
    let mut pre_code = String::new();
    let mut pre_checks = String::new();
    let mut pre_denoms = vec![];
    let vx_name = format!("sv_x{n}");
    for (l, e) in &pre_sets {
        if f.local_ty(*l) == Ty::F64 {
            let vname = format!("sv_l{}_{n}", l.0);
            let expr_c = emit_v4d_lockstep(e, f, var, &vx_name, &vec_f, &inv_ok, &mut pre_denoms)?;
            writeln!(pre_code, "__m256d {vname}={expr_c};").unwrap();
            if !matches!(e.kind, ExprKind::F64(_)) {
                writeln!(pre_checks, "sv_bad=_mm256_or_pd(sv_bad,_mm256_cmp_pd(_mm256_and_pd({vname},sv_abs),sv_max,_CMP_NLE_UQ));").unwrap();
            }
            vec_f.insert(*l, vname);
        } else if *l != k_var {
            return None;
        }
    }
    for d in &pre_denoms {
        writeln!(pre_checks, "sv_bad=_mm256_or_pd(sv_bad,_mm256_cmp_pd(_mm256_and_pd({d},sv_abs),sv_max,_CMP_NLE_UQ));").unwrap();
    }
    for &st in &float_states {
        if !vec_f.contains_key(&st) { return None; }
    }

    // Emit vectorized while condition & body.
    let mut div_denoms = vec![];
    let cond_c = emit_v4d_lockstep(&f_cond_expr, f, var, &vx_name, &vec_f, &inv_ok, &mut div_denoms)?;
    let cmp_imm = if f_cond_op == BinOp::Le { "_CMP_LE_OQ" } else { "_CMP_LT_OQ" };

    // Inside the while body, evaluate step_ops sequentially into `__m256d` temporaries,
    // then blend state variables under `sv_active`.
    let mut step_vec_f = vec_f.clone();
    let mut step_code = String::new();
    let mut blend_code = String::new();
    let mut new_state_names: HashMap<LocalId, String> = HashMap::new();
    for (idx, (l, e, is_assign)) in step_ops.iter().enumerate() {
        let expr_c = emit_v4d_lockstep(e, f, var, &vx_name, &step_vec_f, &inv_ok, &mut div_denoms)?;
        let tname = format!("sv_t{idx}_{n}");
        writeln!(step_code, "__m256d {tname}={expr_c};").unwrap();
        if *is_assign {
            new_state_names.insert(*l, tname.clone());
            // Update `step_vec_f` so subsequent statements in the same iteration see the updated value!
            step_vec_f.insert(*l, tname);
        } else {
            step_vec_f.insert(*l, tname);
        }
    }
    for &st in &float_states {
        let orig = &vec_f[&st];
        let next = new_state_names.get(&st)?;
        writeln!(blend_code, "{orig}=_mm256_blendv_pd({orig},{next},sv_active);").unwrap();
    }
    let mut denom_checks = String::new();
    for d in &div_denoms {
        writeln!(denom_checks, "sv_bad=_mm256_or_pd(sv_bad,_mm256_cmp_pd(_mm256_and_pd({d},sv_abs),sv_max,_CMP_NLE_UQ));").unwrap();
    }
    let mut exit_state_checks = String::new();
    for &st in &float_states {
        let vname = &vec_f[&st];
        writeln!(exit_state_checks, "sv_bad=_mm256_or_pd(sv_bad,_mm256_cmp_pd(_mm256_and_pd({vname},sv_abs),sv_max,_CMP_NLE_UQ));").unwrap();
    }

    let acc_id = acc_local.0;
    let v_id = var.0;
    let acc_update = format!("l{acc_id}=dadd(&overflow,l{acc_id},(int64_t)__builtin_popcount(_mm256_movemask_pd(_mm256_castsi256_pd(_mm256_cmpeq_epi64(sv_k,sv_target)))));");
    // Use `#ifdef __AVX2__` so non-AVX2 builds fall back cleanly to the exact scalar loop.
    Some(format!(
        "\n#ifdef __AVX2__\n{{\
            const __m256d sv_abs=_mm256_castsi256_pd(_mm256_set1_epi64x(INT64_C(0x7fffffffffffffff)));\
            const __m256d sv_max=_mm256_set1_pd(DBL_MAX);\
            const __m256d sv_bound=_mm256_set1_pd({f_cond_bound:.17e});\
            const __m256i sv_lim=_mm256_set1_epi64x(INT64_C({k_limit}));\
            const __m256i sv_one=_mm256_set1_epi64x(1);\
            const __m256i sv_target=_mm256_set1_epi64x(INT64_C({target_k}));\
            __m256d sv_bad=_mm256_setzero_pd();\
            int64_t counter{n}=lo{n};\
            for(;counter{n}+4<hi{n};counter{n}+=4){{\
                __m256d {vx_name}=_mm256_set_pd((double)(counter{n}+3),(double)(counter{n}+2),(double)(counter{n}+1),(double)counter{n});\
                {pre_code}{pre_checks}\
                __m256i sv_k=_mm256_set1_epi64x(INT64_C({k_init}));\
                __m256d sv_active=_mm256_castsi256_pd(_mm256_set1_epi64x(-1));\
                for(;;){{\
                    __m256d sv_cond={cond_c};\
                    __m256d sv_ck=_mm256_castsi256_pd(_mm256_cmpgt_epi64(sv_lim,sv_k));\
                    __m256d sv_cf=_mm256_cmp_pd(sv_cond,sv_bound,{cmp_imm});\
                    __m256d sv_sk=_mm256_and_pd(sv_active,sv_ck);\
                    __m256d sv_next=_mm256_and_pd(sv_sk,sv_cf);\
                    __m256d sv_esc=_mm256_andnot_pd(sv_cf,sv_sk);\
                    if(__builtin_expect(_mm256_movemask_pd(sv_esc)!=0,0)){{\
                        sv_bad=_mm256_or_pd(sv_bad,_mm256_and_pd(sv_esc,_mm256_cmp_pd(_mm256_and_pd(sv_cond,sv_abs),sv_max,_CMP_NLE_UQ)));\
                    }}\
                    sv_active=sv_next;\
                    if(_mm256_movemask_pd(sv_active)==0)break;\
                    {step_code}{denom_checks}{blend_code}\
                    sv_k=_mm256_add_epi64(sv_k,_mm256_and_si256(_mm256_castpd_si256(sv_active),sv_one));\
                }}\
                {exit_state_checks}\
                {acc_update}\
            }}\
            float_overflow|=(_mm256_movemask_pd(sv_bad)!=0);\
            for(;counter{n}<hi{n};++counter{n}){{l{v_id}=counter{n};live{v_id}=true;{raw_body}}}\
        }}\n#else\n{fallback_loop}\n#endif\n"
    ))
}

// ============================================================================================
// 2. 4-wide AVX2 inner-loop float reduction with int32 narrowing & exact left-to-right sum
// ============================================================================================

/// Conservative interval bound `[lo, hi]` for an integer expression when `j` and every
/// referenced loop-invariant int local lie in `[0, cap]`.
fn int32_bound(
    e: &Expr,
    j_var: LocalId,
    cap: i128,
    inv_ints: &mut Vec<LocalId>,
    f: &Function,
    inv_ok: &dyn Fn(LocalId) -> bool,
) -> Option<(i128, i128)> {
    let ok32 = |lo: i128, hi: i128| (lo >= 0 && hi <= i32::MAX as i128).then_some((lo, hi));
    match &e.kind {
        ExprKind::I64(n) => ok32(*n as i128, *n as i128),
        ExprKind::Local(l) if *l == j_var => ok32(0, cap),
        ExprKind::Local(l) if f.local_ty(*l) == Ty::I64 && inv_ok(*l) => {
            if !inv_ints.contains(l) { inv_ints.push(*l); }
            ok32(0, cap)
        }
        ExprKind::Binary(BinOp::Add, a, b) => {
            let (al, ah) = int32_bound(a, j_var, cap, inv_ints, f, inv_ok)?;
            let (bl, bh) = int32_bound(b, j_var, cap, inv_ints, f, inv_ok)?;
            ok32(al + bl, ah + bh)
        }
        ExprKind::Binary(BinOp::Sub, a, b) => {
            let (al, ah) = int32_bound(a, j_var, cap, inv_ints, f, inv_ok)?;
            let (bl, bh) = int32_bound(b, j_var, cap, inv_ints, f, inv_ok)?;
            ok32(al - bh, ah - bl)
        }
        ExprKind::Binary(BinOp::Mul, a, b) => {
            let (al, ah) = int32_bound(a, j_var, cap, inv_ints, f, inv_ok)?;
            let (bl, bh) = int32_bound(b, j_var, cap, inv_ints, f, inv_ok)?;
            ok32(al * bl, ah * bh)
        }
        ExprKind::Binary(BinOp::FloorDiv, a, b) => {
            let ExprKind::I64(d) = b.kind else { return None; };
            if d <= 0 || !(d as u64).is_power_of_two() { return None; }
            let (al, ah) = int32_bound(a, j_var, cap, inv_ints, f, inv_ok)?;
            ok32(al / d as i128, ah / d as i128)
        }
        _ => None,
    }
}

fn emit_v4i32(e: &Expr, j_var: LocalId, vj_name: &str) -> Option<String> {
    match &e.kind {
        ExprKind::I64(n) => Some(format!("_mm_set1_epi32((int32_t){n})")),
        ExprKind::Local(l) if *l == j_var => Some(vj_name.to_string()),
        ExprKind::Local(l) => Some(format!("_mm_set1_epi32((int32_t)l{})", l.0)),
        ExprKind::Binary(BinOp::Add, a, b) => {
            Some(format!("_mm_add_epi32({},{})", emit_v4i32(a, j_var, vj_name)?, emit_v4i32(b, j_var, vj_name)?))
        }
        ExprKind::Binary(BinOp::Sub, a, b) => {
            Some(format!("_mm_sub_epi32({},{})", emit_v4i32(a, j_var, vj_name)?, emit_v4i32(b, j_var, vj_name)?))
        }
        ExprKind::Binary(BinOp::Mul, a, b) => {
            Some(format!("_mm_mullo_epi32({},{})", emit_v4i32(a, j_var, vj_name)?, emit_v4i32(b, j_var, vj_name)?))
        }
        ExprKind::Binary(BinOp::FloorDiv, a, b) => {
            let ExprKind::I64(d) = b.kind else { return None; };
            if d <= 0 || !(d as u64).is_power_of_two() { return None; }
            let sh = d.trailing_zeros();
            Some(format!("_mm_srai_epi32({},{sh})", emit_v4i32(a, j_var, vj_name)?))
        }
        _ => None,
    }
}

fn emit_v4d_red(
    e: &Expr,
    g: &Gen<'_>,
    j_var: LocalId,
    vj_name: &str,
    cnt_name: &str,
    cap: i128,
    inv_ints: &mut Vec<LocalId>,
    read_lists: &mut Vec<LocalId>,
    inv_ok: &dyn Fn(LocalId) -> bool,
) -> Option<String> {
    let f = g.f;
    match &e.kind {
        ExprKind::F64(v) if v.is_finite() => Some(format!("_mm256_set1_pd({v:.17e})")),
        ExprKind::Local(l) if f.local_ty(*l) == Ty::F64 && inv_ok(*l) => {
            Some(format!("_mm256_set1_pd(l{})", l.0))
        }
        ExprKind::Index(a, b) => {
            let ExprKind::Local(al) = a.kind else { return None; };
            let ExprKind::Local(bl) = b.kind else { return None; };
            if bl != j_var || !inv_ok(al) { return None; }
            let Ty::List(el) = f.local_ty(al) else { return None; };
            if g.m().ty(el) != Ty::F64 || g.arrays.contains_key(&al) { return None; }
            if !read_lists.contains(&al) { read_lists.push(al); }
            Some(format!("_mm256_loadu_pd(&((const double*)(l{}+1))[{cnt_name}])", al.0))
        }
        ExprKind::Unary(UnOp::IntToFloat, a) => {
            int32_bound(a, j_var, cap, inv_ints, f, inv_ok)?;
            let iv = emit_v4i32(a, j_var, vj_name)?;
            Some(format!("_mm256_cvtepi32_pd({iv})"))
        }
        ExprKind::Unary(UnOp::Neg, a) => {
            let x = emit_v4d_red(a, g, j_var, vj_name, cnt_name, cap, inv_ints, read_lists, inv_ok)?;
            Some(format!("_mm256_sub_pd(_mm256_setzero_pd(),{x})"))
        }
        ExprKind::Unary(UnOp::Sqrt, a) => {
            let x = emit_v4d_red(a, g, j_var, vj_name, cnt_name, cap, inv_ints, read_lists, inv_ok)?;
            Some(format!("_mm256_sqrt_pd({x})"))
        }
        ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div), a, b) => {
            let x = emit_v4d_red(a, g, j_var, vj_name, cnt_name, cap, inv_ints, read_lists, inv_ok)?;
            // For Div, require denominator to be IntToFloat of a strictly positive (>= 1) int32 expression
            // so division by zero or Inf denominator is provably impossible!
            if *op == BinOp::Div {
                let ExprKind::Unary(UnOp::IntToFloat, da) = &b.kind else { return None; };
                let (lo, _) = int32_bound(da, j_var, cap, inv_ints, f, inv_ok)?;
                if lo < 1 { return None; }
            }
            let y = emit_v4d_red(b, g, j_var, vj_name, cnt_name, cap, inv_ints, read_lists, inv_ok)?;
            let intr = match op {
                BinOp::Add => "_mm256_add_pd",
                BinOp::Sub => "_mm256_sub_pd",
                BinOp::Mul => "_mm256_mul_pd",
                BinOp::Div => "_mm256_div_pd",
                _ => unreachable!(),
            };
            Some(format!("{intr}({x},{y})"))
        }
        _ => None,
    }
}

struct RedBranch {
    acc: LocalId,
    op: BinOp, // Add or Sub
    term: Expr,
    uses_call: bool,
}

fn match_red_branch(g: &Gen<'_>, ss: &[Stmt], j_var: LocalId) -> Option<RedBranch> {
    let f = g.f;
    let m = g.m();
    if ss.is_empty() { return None; }
    let mut defs: HashMap<LocalId, Expr> = HashMap::new();
    let mut uses_call = false;
    fn expand_calls(m: &Module, e: &Expr, uses_call: &mut bool) -> Option<Expr> {
        let kind = match &e.kind {
            ExprKind::Call(id, args) => {
                *uses_call = true;
                let mut eargs = Vec::with_capacity(args.len());
                for a in args { eargs.push(expand_calls(m, a, uses_call)?); }
                return inline_pure_call(m, *id, &eargs, 0);
            }
            ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(expand_calls(m, a, uses_call)?)),
            ExprKind::Binary(op, a, b) => ExprKind::Binary(
                *op,
                Box::new(expand_calls(m, a, uses_call)?),
                Box::new(expand_calls(m, b, uses_call)?),
            ),
            ExprKind::Index(a, b) => ExprKind::Index(
                Box::new(expand_calls(m, a, uses_call)?),
                Box::new(expand_calls(m, b, uses_call)?),
            ),
            ExprKind::I64(_) | ExprKind::F64(_) | ExprKind::Bool(_) | ExprKind::Local(_) => e.kind.clone(),
            _ => return None,
        };
        Some(Expr { kind, line: e.line })
    }

    for s in &ss[..ss.len() - 1] {
        let StmtKind::Set(l, e) = &s.kind else { return None; };
        if *l == j_var { return None; }
        let se = subst_expr(e, &defs);
        defs.insert(*l, se);
    }
    let (acc, rhs) = match &ss.last()?.kind {
        StmtKind::Assign(p, e) if p.path.is_empty() => (p.local, subst_expr(e, &defs)),
        StmtKind::Set(l, e) => (*l, subst_expr(e, &defs)),
        _ => return None,
    };
    if f.local_ty(acc) != Ty::F64 || !g.initialized.contains(&acc) { return None; }
    let rhs = expand_calls(m, &rhs, &mut uses_call)?;
    let ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub), a, b) = &rhs.kind else { return None; };
    let term = if matches!(a.kind, ExprKind::Local(l) if l == acc) {
        (**b).clone()
    } else if *op == BinOp::Add && matches!(b.kind, ExprKind::Local(l) if l == acc) {
        (**a).clone()
    } else {
        return None;
    };
    // Make sure `term` does not read `acc`!
    let mut reads_acc = false;
    expr_locals(&term, &mut |l, _| if l == acc { reads_acc = true; });
    if reads_acc { return None; }
    Some(RedBranch { acc, op: *op, term, uses_call })
}

/// Try to emit a 4-wide AVX2 float reduction for a unit-step `ForRange` (including unswitching
/// a top-level loop-invariant `if flag: s += ... else: s += ...`).
pub(super) fn try_float_reduction(
    g: &Gen<'_>,
    var: LocalId,
    n: usize,
    zero_start: bool,
    body: &[Stmt],
    raw_body: &str,
    fallback_loop: &str,
) -> Option<String> {
    if std::env::var_os("PTL_AOT_NO_SIMD").is_some() || !g.float_deferred || !g.float_local || !zero_start {
        return None;
    }
    let f = g.f;
    let mut body_written: HashSet<LocalId> = HashSet::from([var]);
    for s in body {
        stmt_locals(s, &mut |l, w| if w { body_written.insert(l); });
    }
    let inv_ok = |l: LocalId| !body_written.contains(&l) && g.initialized.contains(&l);

    // Build `(cond_local_opt, yes_branch, no_branch_opt)`.
    let (cond_var, b_yes, b_no) = if body.len() == 1 {
        if let StmtKind::If(Expr { kind: ExprKind::Local(cl), .. }, yes, no) = &body[0].kind {
            if f.local_ty(*cl) == Ty::Bool && inv_ok(*cl) && !yes.is_empty() && !no.is_empty() {
                (Some(*cl), match_red_branch(g, yes, var)?, Some(match_red_branch(g, no, var)?))
            } else {
                return None;
            }
        } else {
            (None, match_red_branch(g, body, var)?, None)
        }
    } else {
        (None, match_red_branch(g, body, var)?, None)
    };
    if let Some(ref bn) = b_no {
        if bn.acc != b_yes.acc { return None; }
    }

    let vj_name = format!("sv_j{n}");
    let cnt_name = format!("counter{n}");
    let mut chosen = None;
    for cap in [23_000i128, 10_000, 4_000, 1_000] {
        let mut inv_ints = vec![];
        let mut read_lists = vec![];
        if let Some(yv) = emit_v4d_red(&b_yes.term, g, var, &vj_name, &cnt_name, cap, &mut inv_ints, &mut read_lists, &inv_ok) {
            let nv = if let Some(ref bn) = b_no {
                match emit_v4d_red(&bn.term, g, var, &vj_name, &cnt_name, cap, &mut inv_ints, &mut read_lists, &inv_ok) {
                    Some(v) => Some(v),
                    None => continue,
                }
            } else {
                None
            };
            chosen = Some((cap, yv, nv, inv_ints, read_lists));
            break;
        }
    }
    let (cap, yes_vexpr, no_vexpr, inv_ints, read_lists) = chosen?;

    // Only emit AVX2 when `term` actually benefits (contains a Div or Sqrt or pure call), so
    // tiny simple loops like `uv += u[i] * v[i]` stay compact and fast.
    fn worth_avx(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Binary(BinOp::Div, ..) | ExprKind::Unary(UnOp::Sqrt, _) => true,
            ExprKind::Binary(_, a, b) => worth_avx(a) || worth_avx(b),
            ExprKind::Unary(_, a) => worth_avx(a),
            _ => false,
        }
    }
    if !worth_avx(&b_yes.term) && !b_no.as_ref().is_some_and(|b| worth_avx(&b.term)) {
        return None;
    }

    let acc_id = b_yes.acc.0;
    let v_id = var.0;
    let any_call = b_yes.uses_call || b_no.as_ref().is_some_and(|b| b.uses_call);

    let mut guards = vec![format!("hi{n}>=0&&hi{n}<=INT64_C({cap})")];
    if any_call { guards.push("depth<=1000".into()); }
    for l in &inv_ints {
        guards.push(format!("(l{0}>=0&&l{0}<=INT64_C({cap}))", l.0));
    }
    for l in &read_lists {
        guards.push(format!("(l{0}&&hi{n}<=l{0}->len)", l.0));
    }

    let make_loop = |vexpr: &str, op: BinOp| -> String {
        let sign = if op == BinOp::Add { "+" } else { "-" };
        format!(
            "int64_t {cnt_name}=0;\
            __m128i {vj_name}=_mm_set_epi32(3,2,1,0);\
            const __m128i sv_four=_mm_set1_epi32(4);\
            for(;{cnt_name}+4<hi{n};{cnt_name}+=4){{\
                __m256d sv_term={vexpr};\
                __m128d sv_lo=_mm256_castpd256_pd128(sv_term);\
                __m128d sv_hi=_mm256_extractf128_pd(sv_term,1);\
                l{acc_id}{sign}=_mm_cvtsd_f64(sv_lo);\
                l{acc_id}{sign}=_mm_cvtsd_f64(_mm_unpackhi_pd(sv_lo,sv_lo));\
                l{acc_id}{sign}=_mm_cvtsd_f64(sv_hi);\
                l{acc_id}{sign}=_mm_cvtsd_f64(_mm_unpackhi_pd(sv_hi,sv_hi));\
                {vj_name}=_mm_add_epi32({vj_name},sv_four);\
            }}\
            for(;{cnt_name}<hi{n};++{cnt_name}){{l{v_id}={cnt_name};live{v_id}=true;{raw_body}}}"
        )
    };

    let fast = if let (Some(cl), Some(nv), Some(bn)) = (cond_var, no_vexpr.as_deref(), b_no.as_ref()) {
        format!(
            "if(l{}){{{}}}else{{{}}}",
            cl.0,
            make_loop(&yes_vexpr, b_yes.op),
            make_loop(nv, bn.op)
        )
    } else {
        make_loop(&yes_vexpr, b_yes.op)
    };

    Some(format!(
        "\n#ifdef __AVX2__\nif({}){{{fast}}}else{{{fallback_loop}}}\n#else\n{fallback_loop}\n#endif\n",
        guards.join("&&")
    ))
}

// ============================================================================================
// 3. Fissioned 4-wide AVX2 + 2-wide SSE2 vectorization for small constant-trip array pair loops
// ============================================================================================

fn emit_vec_pair_expr(
    e: &Expr,
    wide: bool, // true = __m256d (4 lanes), false = __m128d (2 lanes)
    i_var: LocalId,
    j_var: LocalId,
    pairs: &[(usize, usize)],
    temps: &HashMap<LocalId, String>,
    read_arrays: &HashSet<LocalId>,
    denoms: &mut Vec<String>,
) -> Option<String> {
    let pfx = if wide { "_mm256" } else { "_mm" };
    match &e.kind {
        ExprKind::F64(v) if v.is_finite() => Some(format!("{pfx}_set1_pd({v:.17e})")),
        ExprKind::Local(l) => temps.get(l).cloned(),
        ExprKind::Index(a, b) => {
            let ExprKind::Local(al) = a.kind else { return None; };
            let ExprKind::Local(bl) = b.kind else { return None; };
            if !read_arrays.contains(&al) { return None; }
            let is_i = if bl == i_var { true } else if bl == j_var { false } else { return None; };
            let elems: Vec<String> = pairs.iter().rev().map(|&(ii, jj)| {
                format!("a{}[{}]", al.0, if is_i { ii } else { jj })
            }).collect();
            Some(format!("{pfx}_set_pd({})", elems.join(",")))
        }
        ExprKind::Unary(UnOp::Neg, a) => {
            let x = emit_vec_pair_expr(a, wide, i_var, j_var, pairs, temps, read_arrays, denoms)?;
            Some(format!("{pfx}_sub_pd({pfx}_setzero_pd(),{x})"))
        }
        ExprKind::Unary(UnOp::Sqrt, a) => {
            let x = emit_vec_pair_expr(a, wide, i_var, j_var, pairs, temps, read_arrays, denoms)?;
            Some(format!("{pfx}_sqrt_pd({x})"))
        }
        ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div), a, b) => {
            let x = emit_vec_pair_expr(a, wide, i_var, j_var, pairs, temps, read_arrays, denoms)?;
            let y = emit_vec_pair_expr(b, wide, i_var, j_var, pairs, temps, read_arrays, denoms)?;
            let name = match op {
                BinOp::Add => "add_pd",
                BinOp::Sub => "sub_pd",
                BinOp::Mul => "mul_pd",
                BinOp::Div => {
                    denoms.push(y.clone());
                    "div_pd"
                }
                _ => unreachable!(),
            };
            Some(format!("{pfx}_{name}({x},{y})"))
        }
        _ => None,
    }
}

/// Try to emit a fissioned AVX2 (4-wide) + SSE2 (2-wide) vectorized implementation for a small
/// constant-trip nested loop over promoted `double` stack arrays (such as N-body pairwise forces).
pub(super) fn try_pair_loop(
    g: &Gen<'_>,
    i_var: LocalId,
    i_lo: i64,
    i_hi: i64,
    n: usize,
    body: &[Stmt],
    fallback_loop: &str,
) -> Option<String> {
    if std::env::var_os("PTL_AOT_NO_SIMD").is_some()
        || !g.float_deferred
        || !g.float_local
        || g.arrays.is_empty()
        || i_lo < 0
        || i_hi <= i_lo
        || i_hi - i_lo > 16
    {
        return None;
    }
    let f = g.f;
    // Expect outer body = optional simple int Sets defining inner bounds + one inner ForRange.
    let mut inner_for = None;
    let mut idefs: HashMap<LocalId, Expr> = HashMap::new();
    for s in body {
        match &s.kind {
            StmtKind::Set(l, e) if f.local_ty(*l) == Ty::I64 => {
                idefs.insert(*l, subst_expr(e, &idefs));
            }
            StmtKind::ForRange { var, start, end, step, body: ibody } => {
                if inner_for.is_some() { return None; }
                let unit = step.as_ref().map_or(true, |e| matches!(e.kind, ExprKind::I64(1)));
                if !unit { return None; }
                let s_sub = subst_expr(start, &idefs);
                let e_sub = subst_expr(end, &idefs);
                let j_hi = match e_sub.kind { ExprKind::I64(v) => v, _ => return None };
                if j_hi <= 0 || j_hi > 16 { return None; }
                inner_for = Some((*var, s_sub, j_hi, ibody.as_slice()));
            }
            _ => return None,
        }
    }
    let (j_var, j_start_expr, j_hi, ibody) = inner_for?;

    // Compute exact static `(i, j)` pair list.
    let mut pairs: Vec<(usize, usize)> = vec![];
    for ii in i_lo..i_hi {
        let j_lo = match &j_start_expr.kind {
            ExprKind::I64(c) => *c,
            ExprKind::Local(l) if *l == i_var => ii,
            ExprKind::Binary(BinOp::Add, a, b) => match (&a.kind, &b.kind) {
                (ExprKind::Local(l), ExprKind::I64(c)) | (ExprKind::I64(c), ExprKind::Local(l)) if *l == i_var => ii + c,
                _ => return None,
            },
            _ => return None,
        };
        if j_lo < 0 { return None; }
        for jj in j_lo..j_hi {
            pairs.push((ii as usize, jj as usize));
        }
    }
    if pairs.len() < 4 || pairs.len() > 32 { return None; }

    // Analyze `ibody`:
    //   - `Set(l, e)` of `Ty::F64` (pure float computations) or `Ty::I64` (index alias `l_idx = i` / `l_idx = j`)
    //   - `Assign(arr[idx], arr[idx] +/- rhs)` on promoted lazy float arrays
    let mut idx_alias: HashMap<LocalId, LocalId> = HashMap::new();
    let mut float_sets: Vec<(LocalId, Expr)> = vec![];
    let mut updates: Vec<(LocalId, LocalId, BinOp, Expr)> = vec![]; // (arr, i_or_j, Add|Sub, rhs)
    let mut read_arrays: HashSet<LocalId> = HashSet::new();
    let mut write_arrays: HashSet<LocalId> = HashSet::new();
    let mut has_sqrt_or_div = false;

    fn collect_reads(e: &Expr, g: &Gen<'_>, reads: &mut HashSet<LocalId>, heavy: &mut bool) -> bool {
        match &e.kind {
            ExprKind::F64(v) => v.is_finite(),
            ExprKind::Local(_) => true,
            ExprKind::Index(a, b) => {
                let ExprKind::Local(al) = a.kind else { return false; };
                if !g.arrays.contains_key(&al) || g.array_elem(al) != Ty::F64 { return false; }
                reads.insert(al);
                matches!(b.kind, ExprKind::Local(_))
            }
            ExprKind::Unary(UnOp::Sqrt, a) => { *heavy = true; collect_reads(a, g, reads, heavy) }
            ExprKind::Unary(UnOp::Neg, a) => collect_reads(a, g, reads, heavy),
            ExprKind::Binary(BinOp::Div, a, b) => { *heavy = true; collect_reads(a, g, reads, heavy) && collect_reads(b, g, reads, heavy) }
            ExprKind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul, a, b) => {
                collect_reads(a, g, reads, heavy) && collect_reads(b, g, reads, heavy)
            }
            _ => false,
        }
    }

    for s in ibody {
        match &s.kind {
            StmtKind::Set(l, e) if f.local_ty(*l) == Ty::I64 => {
                let ExprKind::Local(src) = e.kind else { return None; };
                let resolved = idx_alias.get(&src).copied().unwrap_or(src);
                if resolved != i_var && resolved != j_var { return None; }
                idx_alias.insert(*l, resolved);
            }
            StmtKind::Set(l, e) if f.local_ty(*l) == Ty::F64 => {
                if !updates.is_empty() { return None; } // pure sets must precede array updates
                if !collect_reads(e, g, &mut read_arrays, &mut has_sqrt_or_div) { return None; }
                float_sets.push((*l, e.clone()));
            }
            StmtKind::Assign(p, e) if g.arrays.contains_key(&p.local) && p.path.len() == 1 => {
                if !g.lazy_arrays.contains(&p.local) { return None; }
                let PlaceElem::Index(Expr { kind: ExprKind::Local(idx_l), .. }) = &p.path[0] else { return None; };
                let idx = idx_alias.get(idx_l).copied().unwrap_or(*idx_l);
                if idx != i_var && idx != j_var { return None; }
                // Must be `arr[idx_l] +/- rhs`.
                let ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub), lhs, rhs) = &e.kind else { return None; };
                let ExprKind::Index(la_e, lb_e) = &lhs.kind else { return None; };
                let (ExprKind::Local(la), ExprKind::Local(lb)) = (&la_e.kind, &lb_e.kind) else { return None; };
                let lb_res = idx_alias.get(lb).copied().unwrap_or(*lb);
                if *la != p.local || lb_res != idx { return None; }
                let mut rhs_reads = HashSet::new();
                if !collect_reads(rhs, g, &mut rhs_reads, &mut has_sqrt_or_div) { return None; }
                read_arrays.extend(rhs_reads);
                write_arrays.insert(p.local);
                updates.push((p.local, idx, *op, (**rhs).clone()));
            }
            _ => return None,
        }
    }
    if !has_sqrt_or_div || updates.is_empty() || !read_arrays.is_disjoint(&write_arrays) {
        return None;
    }
    // Check that all indices are in bounds of every accessed array, and all arrays are initialized.
    let max_idx = pairs.iter().flat_map(|&(a, b)| [a, b]).max().unwrap_or(0);
    for &al in read_arrays.iter().chain(write_arrays.iter()) {
        if !g.initialized.contains(&al) || g.arrays[&al] <= max_idx { return None; }
    }
    // Ensure no local written inside the pair loop is read outside it (conservative check).
    let mut inner_reads = vec![0usize; f.locals.len()];
    for s in body {
        stmt_locals(s, &mut |l, w| if !w { inner_reads[l.0 as usize] += 1; });
    }
    for (l, _) in &float_sets {
        if g.access[l.0 as usize].0 != inner_reads[l.0 as usize] { return None; }
    }
    if g.access[i_var.0 as usize].0 != inner_reads[i_var.0 as usize]
        || g.access[j_var.0 as usize].0 != inner_reads[j_var.0 as usize]
    {
        return None;
    }

    fn expr_eq(a: &Expr, b: &Expr) -> bool {
        match (&a.kind, &b.kind) {
            (ExprKind::I64(x), ExprKind::I64(y)) => x == y,
            (ExprKind::F64(x), ExprKind::F64(y)) => x.to_bits() == y.to_bits(),
            (ExprKind::Local(x), ExprKind::Local(y)) => x == y,
            (ExprKind::Unary(o1, x), ExprKind::Unary(o2, y)) => o1 == o2 && expr_eq(x, y),
            (ExprKind::Binary(o1, x1, y1), ExprKind::Binary(o2, x2, y2)) => o1 == o2 && expr_eq(x1, x2) && expr_eq(y1, y2),
            (ExprKind::Index(x1, y1), ExprKind::Index(x2, y2)) => expr_eq(x1, x2) && expr_eq(y1, y2),
            _ => false,
        }
    }
    // Deduplicate identical update RHS expressions (e.g. `dx * mag` used for both `vx[i] -=` and `vx[j] +=`).
    let mut uniq_rhs: Vec<Expr> = vec![];
    let mut upd_rhs_idx: Vec<usize> = vec![];
    for (_, _, _, rhs) in &updates {
        if let Some(pos) = uniq_rhs.iter().position(|u| expr_eq(u, rhs)) {
            upd_rhs_idx.push(pos);
        } else {
            upd_rhs_idx.push(uniq_rhs.len());
            uniq_rhs.push(rhs.clone());
        }
    }

    let pcount = pairs.len();
    let mut code = String::new();
    writeln!(code, "\n#ifdef __AVX2__\n{{").unwrap();
    writeln!(code, "const __m256d pv_abs=_mm256_castsi256_pd(_mm256_set1_epi64x(INT64_C(0x7fffffffffffffff)));").unwrap();
    writeln!(code, "const __m256d pv_max=_mm256_set1_pd(DBL_MAX);").unwrap();
    writeln!(code, "__m256d pv_bad=_mm256_setzero_pd();").unwrap();
    let has_sse = (pcount % 4) >= 2;
    if has_sse {
        writeln!(code, "const __m128d ps_abs=_mm_castsi128_pd(_mm_set1_epi64x(INT64_C(0x7fffffffffffffff)));").unwrap();
        writeln!(code, "const __m128d ps_max=_mm_set1_pd(DBL_MAX);").unwrap();
        writeln!(code, "__m128d ps_bad=_mm_setzero_pd();").unwrap();
    }
    for u in 0..uniq_rhs.len() {
        writeln!(code, "double pd{u}_{n}[{pcount}];").unwrap();
    }

    // Emit chunks: 4-wide AVX2, then 2-wide SSE2, then 1-wide scalar if odd.
    let mut pos = 0usize;
    let mut chunk_id = 0usize;
    while pos + 4 <= pcount {
        let slice = &pairs[pos..pos + 4];
        let mut temps: HashMap<LocalId, String> = HashMap::new();
        let mut denoms = vec![];
        for (si, (l, e)) in float_sets.iter().enumerate() {
            let vname = format!("pv_{chunk_id}_{si}_{n}");
            let ex = emit_vec_pair_expr(e, true, i_var, j_var, slice, &temps, &read_arrays, &mut denoms)?;
            writeln!(code, "__m256d {vname}={ex};").unwrap();
            temps.insert(*l, vname);
        }
        for d in &denoms {
            writeln!(code, "pv_bad=_mm256_or_pd(pv_bad,_mm256_cmp_pd(_mm256_and_pd({d},pv_abs),pv_max,_CMP_NLE_UQ));").unwrap();
        }
        for (u, rhs) in uniq_rhs.iter().enumerate() {
            let mut rden = vec![];
            let ex = emit_vec_pair_expr(rhs, true, i_var, j_var, slice, &temps, &read_arrays, &mut rden)?;
            for d in &rden {
                writeln!(code, "pv_bad=_mm256_or_pd(pv_bad,_mm256_cmp_pd(_mm256_and_pd({d},pv_abs),pv_max,_CMP_NLE_UQ));").unwrap();
            }
            writeln!(code, "_mm256_storeu_pd(&pd{u}_{n}[{pos}],{ex});").unwrap();
        }
        pos += 4;
        chunk_id += 1;
    }
    while pos + 2 <= pcount {
        let slice = &pairs[pos..pos + 2];
        let mut temps: HashMap<LocalId, String> = HashMap::new();
        let mut denoms = vec![];
        for (si, (l, e)) in float_sets.iter().enumerate() {
            let vname = format!("ps_{chunk_id}_{si}_{n}");
            let ex = emit_vec_pair_expr(e, false, i_var, j_var, slice, &temps, &read_arrays, &mut denoms)?;
            writeln!(code, "__m128d {vname}={ex};").unwrap();
            temps.insert(*l, vname);
        }
        for d in &denoms {
            writeln!(code, "ps_bad=_mm_or_pd(ps_bad,_mm_cmp_pd(_mm_and_pd({d},ps_abs),ps_max,_CMP_NLE_UQ));").unwrap();
        }
        for (u, rhs) in uniq_rhs.iter().enumerate() {
            let mut rden = vec![];
            let ex = emit_vec_pair_expr(rhs, false, i_var, j_var, slice, &temps, &read_arrays, &mut rden)?;
            for d in &rden {
                writeln!(code, "ps_bad=_mm_or_pd(ps_bad,_mm_cmp_pd(_mm_and_pd({d},ps_abs),ps_max,_CMP_NLE_UQ));").unwrap();
            }
            writeln!(code, "_mm_storeu_pd(&pd{u}_{n}[{pos}],{ex});").unwrap();
        }
        pos += 2;
        chunk_id += 1;
    }
    if pos < pcount {
        // Odd final pair (rare; e.g. 5 or 7 pairs): emit clean scalar!
        let (ii, jj) = pairs[pos];
        fn emit_scalar(e: &Expr, i_var: LocalId, j_var: LocalId, ii: usize, jj: usize, temps: &HashMap<LocalId, String>, denoms: &mut Vec<String>) -> Option<String> {
            match &e.kind {
                ExprKind::F64(v) => Some(format!("{v:.17e}")),
                ExprKind::Local(l) => temps.get(l).cloned(),
                ExprKind::Index(a, b) => {
                    let ExprKind::Local(al) = a.kind else { return None; };
                    let ExprKind::Local(bl) = b.kind else { return None; };
                    let idx = if bl == i_var { ii } else if bl == j_var { jj } else { return None; };
                    Some(format!("a{}[{idx}]", al.0))
                }
                ExprKind::Unary(UnOp::Neg, a) => Some(format!("(-{})", emit_scalar(a, i_var, j_var, ii, jj, temps, denoms)?)),
                ExprKind::Unary(UnOp::Sqrt, a) => Some(format!("sqrt({})", emit_scalar(a, i_var, j_var, ii, jj, temps, denoms)?)),
                ExprKind::Binary(op, a, b) => {
                    let x = emit_scalar(a, i_var, j_var, ii, jj, temps, denoms)?;
                    let y = emit_scalar(b, i_var, j_var, ii, jj, temps, denoms)?;
                    let sym = match op {
                        BinOp::Add => "+",
                        BinOp::Sub => "-",
                        BinOp::Mul => "*",
                        BinOp::Div => { denoms.push(y.clone()); "/" }
                        _ => return None,
                    };
                    Some(format!("({x}{sym}{y})"))
                }
                _ => None,
            }
        }
        let mut temps: HashMap<LocalId, String> = HashMap::new();
        let mut denoms = vec![];
        for (si, (l, e)) in float_sets.iter().enumerate() {
            let vname = format!("p1_{si}_{n}");
            let ex = emit_scalar(e, i_var, j_var, ii, jj, &temps, &mut denoms)?;
            writeln!(code, "double {vname}={ex};").unwrap();
            temps.insert(*l, vname);
        }
        for d in &denoms {
            writeln!(code, "dfinite(&float_overflow,{d},{d},{d});").unwrap();
        }
        for (u, rhs) in uniq_rhs.iter().enumerate() {
            let mut rden = vec![];
            let ex = emit_scalar(rhs, i_var, j_var, ii, jj, &temps, &mut rden)?;
            for d in &rden {
                writeln!(code, "dfinite(&float_overflow,{d},{d},{d});").unwrap();
            }
            writeln!(code, "pd{u}_{n}[{pos}]={ex};").unwrap();
        }
    }

    // Apply all updates in EXACT original `(i, j)` pair order for bit-for-bit IEEE-754 parity!
    for (p, &(ii, jj)) in pairs.iter().enumerate() {
        for (ui, &(arr, idx, op, _)) in updates.iter().enumerate() {
            let slot = if idx == i_var { ii } else { jj };
            let sign = if op == BinOp::Add { "+" } else { "-" };
            let u = upd_rhs_idx[ui];
            writeln!(code, "a{}[{slot}]{sign}=pd{u}_{n}[{p}];", arr.0).unwrap();
        }
    }
    if has_sse {
        writeln!(code, "float_overflow|=(_mm256_movemask_pd(pv_bad)!=0)|(_mm_movemask_pd(ps_bad)!=0);").unwrap();
    } else {
        writeln!(code, "float_overflow|=(_mm256_movemask_pd(pv_bad)!=0);").unwrap();
    }
    writeln!(code, "}}\n#else\n{fallback_loop}\n#endif\n").unwrap();
    Some(code)
}
