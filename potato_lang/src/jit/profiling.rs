//! P10 inserts host safe points only in profile compilations. The changed IR has
//! a distinct cache identity; profile execution disables persistent caching.
use ptl_jit::{ir as i, RtCtx};
use ptl_tensor::profile::{self, Site};
pub(super) const HOST: &str = "$p10_sample";
pub(super) unsafe extern "C" fn sample(_: *mut RtCtx, _: u32, args: *const u64) -> u64 {
    let id = unsafe { *args } as usize;
    match unsafe { *args.add(1) } {
        1 => profile::native_enter(id),
        2 => { profile::native_leave(); return 0; },
        _ => {}
    }
    profile::at(id); 0
}
fn point(id: usize, action: i64, host: i::HostId, line: u32) -> i::Stmt {
    i::Stmt { line, kind: i::StmtKind::Expr(i::Expr { line,
        kind: i::ExprKind::CallHost(host, vec![i::build::int(id as i64), i::build::int(action)]) }) }
}
fn block(body: &mut Vec<i::Stmt>, sym: &str, file: &str, host: i::HostId, ret: Option<i::Ty>, locals: &mut Vec<i::Local>) {
    let mut out = Vec::with_capacity(body.len() * 2);
    for mut s in std::mem::take(body) {
        let id = profile::register(Site { sym: sym.into(), file: file.into(), line: s.line.max(1) as usize, col: 1 });
        out.push(point(id, 0, host, s.line));
        match &mut s.kind {
            i::StmtKind::If(_, yes, no) => { block(yes, sym, file, host, ret, locals); block(no, sym, file, host, ret, locals); }
            i::StmtKind::While(_, b) | i::StmtKind::ForRange { body: b, .. } => {
                block(b, sym, file, host, ret, locals);
                b.insert(0, point(id, 0, host, s.line));
            }
            i::StmtKind::Return(e) => {
                // Evaluate before leaving: nested calls retain their parent source frame.
                if let Some(value) = e.take() {
                    let local = i::LocalId(locals.len() as u32);
                    locals.push(i::Local { name: "$p10_return".into(), ty: ret.expect("verified return type") });
                    out.push(i::Stmt { line: s.line, kind: i::StmtKind::Set(local, value) });
                    *e = Some(i::build::var(local).at(s.line));
                }
                out.push(point(id, 2, host, s.line));
            }
            _ => {}
        }
        out.push(s);
    }
    *body = out;
}
pub(super) fn instrument(module: &mut i::Module, file: &str) {
    let host = i::HostId(module.hosts.len() as u32);
    module.hosts.push(i::HostImport { name: HOST.into(), params: vec![i::Ty::I64, i::Ty::I64], ret: None });
    for f in &mut module.funcs {
        let sym = format!("fn {}", f.name);
        block(&mut f.body, &sym, file, host, f.ret, &mut f.locals);
        let line = f.line.max(1);
        let id = profile::register(Site { sym, file: file.into(), line: line as usize, col: 1 });
        f.body.insert(0, point(id, 1, host, line));
        f.body.push(point(id, 2, host, line));
    }
}
