//! P5 dependency-closure traversal over the fixed P3 IR.
use ptl_jit::ir as i;
pub(super) fn remap_block(body: &mut [i::Stmt], map: &[Option<i::FuncId>]) {
    visit_block(body,
        &mut |e|
                {
                    if let i::ExprKind::Call(ref mut id, _) = e.kind {
                        *id = map[id.0 as usize].expect("retained callee");
                    }
                });
}
pub(crate) fn visit_block(body: &mut [i::Stmt],
    f: &mut impl FnMut(&mut i::Expr)) {
    for s in body {
        match &mut s.kind {
            i::StmtKind::Set(_, e) | i::StmtKind::Expr(e) => visit_expr(e, f),
            i::StmtKind::Assign(p, e) | i::StmtKind::Push(p, e) => {
                for path in &mut p.path {
                    if let i::PlaceElem::Index(e) = path { visit_expr(e, f); }
                }
                visit_expr(e, f);
            }
            i::StmtKind::Pop(p, _) => {
                for path in &mut p.path {
                    if let i::PlaceElem::Index(e) = path { visit_expr(e, f); }
                }
            }
            i::StmtKind::If(e, yes, no) => {
                visit_expr(e, f);
                visit_block(yes, f);
                visit_block(no, f);
            }
            i::StmtKind::While(e, body) => {
                visit_expr(e, f);
                visit_block(body, f);
            }
            i::StmtKind::ForRange { start, end, step, body, .. } => {
                visit_expr(start, f);
                visit_expr(end, f);
                if let Some(e) = step { visit_expr(e, f); }
                visit_block(body, f);
            }
            i::StmtKind::Return(Some(e)) => visit_expr(e, f),
            _ => {}
        }
    }
}
fn visit_expr(e: &mut i::Expr, f: &mut impl FnMut(&mut i::Expr)) {
    match &mut e.kind {
        i::ExprKind::Unary(_, a) | i::ExprKind::IsNone(a) |
            i::ExprKind::Unwrap(a) | i::ExprKind::Some(_, a) |
            i::ExprKind::Field(a, _) | i::ExprKind::Len(a) =>
            visit_expr(a, f),
        i::ExprKind::Binary(_, a, b) | i::ExprKind::Index(a, b) |
            i::ExprKind::TensorDim(a, b) | i::ExprKind::ListRepeat(_, a, b) =>
            {
            visit_expr(a, f);
            visit_expr(b, f);
        }
        i::ExprKind::Cond(c, a, b) => {
            visit_expr(c, f);
            visit_expr(a, f);
            visit_expr(b, f);
        }
        i::ExprKind::Call(_, args) | i::ExprKind::CallHost(_, args) |
            i::ExprKind::Record(_, args) | i::ExprKind::List(_, args) => {
            for a in args { visit_expr(a, f); }
        }
        i::ExprKind::TensorGet(a, ix) => {
            visit_expr(a, f);
            for k in ix { visit_expr(k, f); }
        }
        _ => {}
    }
    f(e);
}
