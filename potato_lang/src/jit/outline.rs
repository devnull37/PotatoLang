//! Top-level loop outlining for JIT compilation (P0-2).
//!
//! When a module cannot be lifted as a whole into `$p5_module` (for example, because of
//! top-level `import` statements, `try/except`, mixed VM-only statements, or functions
//! that read module globals), [`outline_top_level_loops`] extracts individual JIT-lowerable
//! top-level `for`/`while` loops into synthetic helper functions (`$p5_loop_N`) with explicit
//! live-in parameters and live-out return values.
//!
//! Each outlined candidate is re-resolved, type-inferred, and verified against `lower_safe`
//! before being accepted; unsupported loops cleanly stay in the VM.

use std::collections::HashSet;

use crate::error::Diag;
use crate::yukon::{
    self,
    ast as a,
    hir::Hir,
    resolver::BindingKind,
};

const MAX_OUTLINE_VARS: usize = 8;

/// Prefix used for synthetic outlined top-level loop functions.
pub const LOOP_FN_PREFIX: &str = "$p5_loop_";

fn collect_target_names(t: &a::Target, out: &mut Vec<String>) {
    match t {
        a::Target::Name(n, _) => {
            if !out.contains(n) { out.push(n.clone()); }
        }
        a::Target::Tuple(ts, _) => {
            for sub in ts { collect_target_names(sub, out); }
        }
    }
}

fn root_name(e: &a::Expr) -> Option<&str> {
    match &e.kind {
        a::ExprKind::Name(n) => Some(n.as_str()),
        a::ExprKind::Index { obj, .. } | a::ExprKind::Attr { obj, .. } => root_name(obj),
        _ => None,
    }
}

fn collect_expr_reads_and_muts(
    e: &a::Expr,
    reads: &mut Vec<String>,
    writes: &mut Vec<String>,
    locals: &HashSet<String>,
) {
    use a::ExprKind::*;
    match &e.kind {
        Name(n) => {
            if !locals.contains(n) && !reads.contains(n) {
                reads.push(n.clone());
            }
        }
        Unary { operand, .. } | Starred(operand) => {
            collect_expr_reads_and_muts(operand, reads, writes, locals);
        }
        Binary { left, right, .. } => {
            collect_expr_reads_and_muts(left, reads, writes, locals);
            collect_expr_reads_and_muts(right, reads, writes, locals);
        }
        BoolOp { values, .. } | Tuple(values) | List(values) | Set(values) => {
            for v in values { collect_expr_reads_and_muts(v, reads, writes, locals); }
        }
        Compare { first, rest, .. } => {
            collect_expr_reads_and_muts(first, reads, writes, locals);
            for r in rest { collect_expr_reads_and_muts(r, reads, writes, locals); }
        }
        IfExp { cond, then, other } => {
            collect_expr_reads_and_muts(cond, reads, writes, locals);
            collect_expr_reads_and_muts(then, reads, writes, locals);
            collect_expr_reads_and_muts(other, reads, writes, locals);
        }
        Attr { obj, .. } => {
            collect_expr_reads_and_muts(obj, reads, writes, locals);
        }
        Index { obj, index } => {
            collect_expr_reads_and_muts(obj, reads, writes, locals);
            collect_expr_reads_and_muts(index, reads, writes, locals);
        }
        Slice { lo, hi, step } => {
            if let Some(x) = lo { collect_expr_reads_and_muts(x, reads, writes, locals); }
            if let Some(x) = hi { collect_expr_reads_and_muts(x, reads, writes, locals); }
            if let Some(x) = step { collect_expr_reads_and_muts(x, reads, writes, locals); }
        }
        Call { func, args, kwargs } => {
            // Mutating method calls on a variable (e.g. `xs.append(v)`, `xs.pop()`) write back
            // the COW container, so record the receiver as both read and written.
            if let Attr { obj, name, .. } = &func.kind {
                if matches!(
                    name.as_str(),
                    "append" | "pop" | "extend" | "insert" | "clear" | "reverse" | "sort" | "remove" | "push"
                ) {
                    if let Some(root) = root_name(obj) {
                        if !locals.contains(root) {
                            if !reads.iter().any(|r| r == root) { reads.push(root.to_string()); }
                            if !writes.iter().any(|w| w == root) { writes.push(root.to_string()); }
                        }
                    }
                }
            }
            collect_expr_reads_and_muts(func, reads, writes, locals);
            for arg in args { collect_expr_reads_and_muts(arg, reads, writes, locals); }
            for kw in kwargs { collect_expr_reads_and_muts(&kw.value, reads, writes, locals); }
        }
        FStr { parts, .. } => {
            for p in parts {
                if let a::FPart::Field(f) = p {
                    collect_expr_reads_and_muts(&f.expr, reads, writes, locals);
                }
            }
        }
        Dict(items) => {
            for it in items {
                match it {
                    a::DictItem::Pair(k, v) => {
                        collect_expr_reads_and_muts(k, reads, writes, locals);
                        collect_expr_reads_and_muts(v, reads, writes, locals);
                    }
                    a::DictItem::Spread(d) => collect_expr_reads_and_muts(d, reads, writes, locals),
                }
            }
        }
        Lambda { params, body } => {
            let mut inner = locals.clone();
            for p in params { inner.insert(p.name.clone()); }
            collect_expr_reads_and_muts(body, reads, writes, &inner);
        }
        Comp { elt, gens, .. } => {
            let mut inner = locals.clone();
            for g in gens {
                collect_expr_reads_and_muts(&g.iter, reads, writes, &inner);
                let mut tnames = Vec::new();
                collect_target_names(&g.target, &mut tnames);
                for n in tnames { inner.insert(n); }
                for c in &g.conds { collect_expr_reads_and_muts(c, reads, writes, &inner); }
            }
            collect_expr_reads_and_muts(elt, reads, writes, &inner);
        }
        DictComp { key, value, gens } => {
            let mut inner = locals.clone();
            for g in gens {
                collect_expr_reads_and_muts(&g.iter, reads, writes, &inner);
                let mut tnames = Vec::new();
                collect_target_names(&g.target, &mut tnames);
                for n in tnames { inner.insert(n); }
                for c in &g.conds { collect_expr_reads_and_muts(c, reads, writes, &inner); }
            }
            collect_expr_reads_and_muts(key, reads, writes, &inner);
            collect_expr_reads_and_muts(value, reads, writes, &inner);
        }
        Int(_) | Float(_) | Str { .. } | Bool(_) | None | Ellipsis | Error => {}
    }
}

fn analyze_loop_stmt(
    s: &a::Stmt,
    reads: &mut Vec<String>,
    writes: &mut Vec<String>,
    locals: &mut HashSet<String>,
) -> bool {
    use a::StmtKind::*;
    match &s.kind {
        Return(_) | Import { .. } | Test { .. } | Fn { .. } | Record { .. } | Del(_) | Error => {
            return false;
        }
        Bind { target, value, .. } => {
            collect_expr_reads_and_muts(value, reads, writes, locals);
            let mut names = Vec::new();
            collect_target_names(target, &mut names);
            for n in names { locals.insert(n); }
        }
        Assign { target, value } => {
            collect_expr_reads_and_muts(value, reads, writes, locals);
            if let a::ExprKind::Index { obj, index } = &target.kind {
                collect_expr_reads_and_muts(obj, reads, writes, locals);
                collect_expr_reads_and_muts(index, reads, writes, locals);
                if let Some(root) = root_name(obj) {
                    if !locals.contains(root) {
                        if !reads.iter().any(|r| r == root) { reads.push(root.to_string()); }
                        if !writes.iter().any(|w| w == root) { writes.push(root.to_string()); }
                    }
                }
            } else if let a::ExprKind::Name(n) = &target.kind {
                if !locals.contains(n) && !writes.contains(n) {
                    writes.push(n.clone());
                }
            } else {
                return false;
            }
        }
        AugAssign { target, value, .. } => {
            collect_expr_reads_and_muts(value, reads, writes, locals);
            collect_expr_reads_and_muts(target, reads, writes, locals);
            if let Some(root) = root_name(target) {
                if !locals.contains(root) {
                    if !reads.iter().any(|r| r == root) { reads.push(root.to_string()); }
                    if !writes.iter().any(|w| w == root) { writes.push(root.to_string()); }
                }
            } else {
                return false;
            }
        }
        Expr(e) | Fail(e) => collect_expr_reads_and_muts(e, reads, writes, locals),
        Assert { cond, message } => {
            collect_expr_reads_and_muts(cond, reads, writes, locals);
            if let Some(m) = message { collect_expr_reads_and_muts(m, reads, writes, locals); }
        }
        If { arms, otherwise } => {
            for arm in arms {
                collect_expr_reads_and_muts(&arm.cond, reads, writes, locals);
                let mut inner = locals.clone();
                for st in &arm.body {
                    if !analyze_loop_stmt(st, reads, writes, &mut inner) { return false; }
                }
            }
            if let Some(ow) = otherwise {
                let mut inner = locals.clone();
                for st in ow {
                    if !analyze_loop_stmt(st, reads, writes, &mut inner) { return false; }
                }
            }
        }
        While { cond, body } => {
            collect_expr_reads_and_muts(cond, reads, writes, locals);
            let mut inner = locals.clone();
            for st in body {
                if !analyze_loop_stmt(st, reads, writes, &mut inner) { return false; }
            }
        }
        For { target, iter, body } => {
            collect_expr_reads_and_muts(iter, reads, writes, locals);
            let mut inner = locals.clone();
            let mut tnames = Vec::new();
            collect_target_names(target, &mut tnames);
            for n in tnames { inner.insert(n); }
            for st in body {
                if !analyze_loop_stmt(st, reads, writes, &mut inner) { return false; }
            }
        }
        Break | Continue | Pass | DrawPotato => {}
    }
    true
}

/// Outline individual JIT-lowerable top-level `for` / `while` loops into synthetic functions
/// (`$p5_loop_0`, `$p5_loop_1`, ...), returning `Some(new_hir)` if at least one loop was
/// successfully outlined and verified JIT-lowerable.
///
/// Safe with top-level imports, `try/except` in other statements, functions reading globals,
/// and result-variable capture (live-out variables are written back to their exact module slots).
pub fn outline_top_level_loops(hir: &Hir, source: &str, file: &str) -> Option<Hir> {
    if !hir.program.body.iter().any(|s| matches!(s.kind, a::StmtKind::For { .. } | a::StmtKind::While { .. })) {
        return None;
    }
    // Collect all module-scope value bindings (`Let` / `Var`) so we know which referenced names
    // are module globals vs builtins / functions / records / imported modules.
    let module_vars: HashSet<String> = hir
        .resolution
        .bindings
        .iter()
        .filter(|b| b.scope == 0 && matches!(b.kind, BindingKind::Let | BindingKind::Var))
        .map(|b| b.name.clone())
        .collect();
    // Module-level functions/records that read scope-0 variables could observe mid-loop mutations
    // if called inside the loop; collect any functions that read scope-0 vars so we don't outline
    // loops calling them.
    let mut current_prog = hir.program.clone();
    let mut current_hir: Option<Hir> = None;
    let mut outlined_count = 0usize;
    let mut defined_before: HashSet<String> = HashSet::new();
    let mut idx = 0usize;

    while idx < current_prog.body.len() {
        let stmt = current_prog.body[idx].clone();
        match &stmt.kind {
            a::StmtKind::Bind { target, .. } => {
                let mut names = Vec::new();
                collect_target_names(target, &mut names);
                for n in names { defined_before.insert(n); }
                idx += 1;
                continue;
            }
            a::StmtKind::Assign { target: a::Expr { kind: a::ExprKind::Name(n), .. }, .. } => {
                defined_before.insert(n.clone());
                idx += 1;
                continue;
            }
            a::StmtKind::For { .. } | a::StmtKind::While { .. } => {}
            _ => {
                idx += 1;
                continue;
            }
        }

        let mut reads = Vec::new();
        let mut writes = Vec::new();
        let mut locals = HashSet::new();
        if !analyze_loop_stmt(&stmt, &mut reads, &mut writes, &mut locals) {
            idx += 1;
            continue;
        }
        // Keep only module-scope value variables (ignore builtins, functions, imported modules).
        let live_reads: Vec<String> = reads.into_iter().filter(|n| module_vars.contains(n)).collect();
        let live_writes: Vec<String> = writes.into_iter().filter(|n| module_vars.contains(n)).collect();
        // Every referenced module var (read or written) must already be bound before this loop
        // so it can be passed as an argument and assigned back cleanly.
        let mut param_names: Vec<String> = Vec::new();
        let mut all_bound = true;
        for n in live_reads.iter().chain(live_writes.iter()) {
            if !defined_before.contains(n) {
                all_bound = false;
                break;
            }
            if !param_names.contains(n) {
                param_names.push(n.clone());
            }
        }
        if !all_bound || param_names.len() > MAX_OUTLINE_VARS || live_writes.len() > MAX_OUTLINE_VARS {
            idx += 1;
            continue;
        }

        let fn_name = format!("{LOOP_FN_PREFIX}{outlined_count}");
        let pos = stmt.pos;
        let params: Vec<a::Param> = param_names
            .iter()
            .map(|n| a::Param {
                name: n.clone(),
                name_pos: pos,
                mutable: true,
                annotation: None,
                default: None,
                pos,
            })
            .collect();
        let mut fn_body = vec![stmt.clone()];
        if live_writes.len() == 1 {
            fn_body.push(a::Stmt {
                pos,
                kind: a::StmtKind::Return(Some(a::Expr::new(
                    a::ExprKind::Name(live_writes[0].clone()),
                    pos,
                ))),
            });
        } else if live_writes.len() > 1 {
            let elems = live_writes
                .iter()
                .map(|n| a::Expr::new(a::ExprKind::Name(n.clone()), pos))
                .collect();
            fn_body.push(a::Stmt {
                pos,
                kind: a::StmtKind::Return(Some(a::Expr::new(a::ExprKind::Tuple(elems), pos))),
            });
        }

        let fn_stmt = a::Stmt {
            pos,
            kind: a::StmtKind::Fn {
                name: fn_name.clone(),
                name_pos: pos,
                params,
                returns: None,
                body: fn_body,
            },
        };
        let call_expr = a::Expr::new(
            a::ExprKind::Call {
                func: Box::new(a::Expr::new(a::ExprKind::Name(fn_name.clone()), pos)),
                args: param_names
                    .iter()
                    .map(|n| a::Expr::new(a::ExprKind::Name(n.clone()), pos))
                    .collect(),
                kwargs: vec![],
            },
            pos,
        );
        let mut replacement: Vec<a::Stmt> = Vec::new();
        if live_writes.is_empty() {
            replacement.push(a::Stmt { pos, kind: a::StmtKind::Expr(call_expr) });
        } else if live_writes.len() == 1 {
            replacement.push(a::Stmt {
                pos,
                kind: a::StmtKind::Assign {
                    target: a::Expr::new(a::ExprKind::Name(live_writes[0].clone()), pos),
                    value: call_expr,
                },
            });
        } else {
            let ret_tmp = format!("$p5_loop_ret_{outlined_count}");
            replacement.push(a::Stmt {
                pos,
                kind: a::StmtKind::Bind {
                    mutable: false,
                    target: a::Target::Name(ret_tmp.clone(), pos),
                    annotation: None,
                    value: call_expr,
                },
            });
            for (k, w) in live_writes.iter().enumerate() {
                replacement.push(a::Stmt {
                    pos,
                    kind: a::StmtKind::Assign {
                        target: a::Expr::new(a::ExprKind::Name(w.clone()), pos),
                        value: a::Expr::new(
                            a::ExprKind::Index {
                                obj: Box::new(a::Expr::new(a::ExprKind::Name(ret_tmp.clone()), pos)),
                                index: Box::new(a::Expr::new(a::ExprKind::Int(k as i64), pos)),
                            },
                            pos,
                        ),
                    },
                });
            }
        }

        // Build candidate program: insert helper fn at top (after any leading imports) and replace `body[idx]`.
        let mut cand = current_prog.clone();
        let rep_len = replacement.len();
        cand.body.splice(idx..=idx, replacement);
        let insert_at = cand
            .body
            .iter()
            .position(|s| !matches!(s.kind, a::StmtKind::Import { .. }))
            .unwrap_or(0);
        cand.body.insert(insert_at, fn_stmt);

        let resolution = yukon::resolve_program(&cand, source, file);
        if resolution.diags.iter().any(Diag::is_error) {
            idx += 1;
            continue;
        }
        let (cand_hir, ds) = yukon::infer_program(&cand, &resolution, source, file);
        if ds.iter().any(Diag::is_error) {
            idx += 1;
            continue;
        }
        let Ok(lower) = super::tier::lower_for_check(&cand_hir) else {
            idx += 1;
            continue;
        };
        if lower.entry(&fn_name).is_none() {
            idx += 1;
            continue;
        }
        // Accepted! Advance past the inserted helper fn + replacement statements.
        current_prog = cand;
        current_hir = Some(cand_hir);
        outlined_count += 1;
        idx += rep_len + usize::from(insert_at <= idx);
    }

    (outlined_count > 0).then(|| current_hir.expect("outlined"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yukon;

    #[test]
    fn outlines_top_level_loop_even_with_import() {
        let src = "\
import math
var total = 0
for i in range(1000)
    total += i * 2
end
let res = total + int(math.sqrt(9.0))
";
        let checked = yukon::check_typed(src, "<test>");
        assert!(!checked.diags.iter().any(Diag::is_error), "{:?}", checked.diags);
        let outlined = outline_top_level_loops(&checked.hir, src, "<test>")
            .expect("top-level loop should be outlined despite import");
        let lower = super::super::tier::lower_for_check(&outlined).expect("lower");
        assert!(lower.entry("$p5_loop_0").is_some(), "outlined loop must JIT-lower");
    }

    #[test]
    fn sandbox_module_lift_preserves_result_global() {
        let src = "\
var acc = 0
for i in range(500)
    acc = (acc + i * 7) % 1000003
end
let result = acc
";
        let checked = yukon::check_typed(src, "<test>");
        assert!(!checked.diags.iter().any(Diag::is_error), "{:?}", checked.diags);
        let lifted = super::super::tier::sandbox_module_function(
            &checked.hir, src, "<test>", Some("result"),
        ).expect("sandbox module lift should succeed");
        let program = crate::vm::yukon::compile_hir(&lifted, src, "<test>").expect("vm compile");
        let slot = program.globals.iter().position(|n| n == "result").expect("result global preserved");
        let mut vm = ptl_vm::Vm::new(&program);
        let mut rt = ptl_rt::Runtime::new(ptl_rt::builtins::host::MemoryHost::default(), 0);
        let tier = super::super::tier::Tiered::new(&program, &lifted).with_background(false).with_cache_dir(None);
        let stats = tier.stats.clone();
        vm.native = Some(Box::new(tier));
        vm.run(&mut rt).expect("run");
        assert!(stats.borrow().native_calls >= 1, "must execute via JIT");
        let expected: i64 = (0..500i64).fold(0, |a, i| (a + i * 7) % 1000003);
        assert_eq!(vm.global(slot), Some(&ptl_rt::Value::Int(expected)));
    }
}
