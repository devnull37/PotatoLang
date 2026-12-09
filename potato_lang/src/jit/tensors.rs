//! M6 descriptor hosts and bounded fusion over the verified P3 IR.
use super::{boundary, walk, HostBinding, Lowered};
use ptl_jit::{abi::TensorDesc, ir as i};
use ptl_tensor::{fused::{TileBinary as B, TileUnary as U, TileOp, TileValue as V,
    TileProgram, TileReduction}, Tensor};

#[derive(Clone, Debug)]
pub enum TensorPlan {
    Unary(U, bool),
    Binary(B),
    ScalarBinary(B, usize),
    Matmul,
    Reduce { name: String, axis: Option<usize>, keep: Option<usize> },
    Softmax { log: bool, axis: Option<usize> },
    CrossEntropy,
    Mse,
    Transpose,
    Reshape,
    Slice(Vec<SlicePart>),
    Tile(TileProgram),
}
#[derive(Clone, Debug)]
pub enum SlicePart {
    At(usize),
    Range(Option<usize>, Option<usize>, Option<usize>),
    NewAxis,
    Ellipsis,
}
fn unary(n: &str) -> Option<U> {
    Some(match n { "unary.-" => U::Neg, "relu" => U::Relu, "tanh" => U::Tanh, "sigmoid" => U::Sigmoid,
        "exp" => U::Exp, "log" => U::Log, "sqrt" => U::Sqrt, "abs" => U::Abs,
        "gelu" => U::Gelu, _ => return None })
}
fn binary(n: &str) -> Option<B> {
    Some(match n { "binary.+" => B::Add, "binary.-" => B::Sub, "binary.*" => B::Mul,
        "binary./" => B::Div, "binary.//" => B::FloorDiv, "binary.%" => B::Rem,
        "binary.**" => B::Pow, "maximum" => B::Maximum, "minimum" => B::Minimum,
        _ => return None })
}
pub(super) fn plan(op: &str, h: &i::HostImport) -> Option<TensorPlan> {
    if op == "ptl_m6::reshape" { return Some(TensorPlan::Reshape); }
    if let Some(parts) = op.strip_prefix("ptl_m6::slice:") {
        if parts.is_empty() { return Some(TensorPlan::Slice(Vec::new())); }
        let mut k = 1;
        let mut next = || { let n = k; k += 1; n };
        let parts = parts.split(';').map(|p| match p {
            "a" => SlicePart::At(next()), "n" => SlicePart::NewAxis, "e" => SlicePart::Ellipsis,
            p => { let flags = p.as_bytes(); SlicePart::Range(
                (flags[1] == b'1').then(&mut next), (flags[2] == b'1').then(&mut next),
                (flags[3] == b'1').then(&mut next)) },
        }).collect();
        return Some(TensorPlan::Slice(parts));
    }
    if h.params.len() == 2 {
        if let Some(b) = binary(op) {
            for tensor in 0..2 {
                if matches!(h.params[tensor], i::Ty::Tensor(i::DType::F32 | i::DType::F64, _))
                    && matches!(h.params[1-tensor], i::Ty::F64 | i::Ty::I64 | i::Ty::Bool) {
                    return Some(TensorPlan::ScalarBinary(b, tensor));
                }
            }
        }
    }
    if !h.params.first().is_some_and(|t| matches!(t, i::Ty::Tensor(..))) { return None; }
    let (name, keys) = op.split_once('[').map_or((op, vec![]), |(n, k)|
        (n, k.trim_end_matches(']').split(',').collect::<Vec<_>>()));
    let name = name.strip_prefix("tensor.").unwrap_or(name);
    let positional = h.params.len() - keys.len();
    let index = |key, pos| if pos < positional { Some(pos) } else {
        keys.iter().position(|&k| k == key).map(|k| positional + k)
    };
    if let Some(u) = unary(name).filter(|_| h.params.len() == 1 && matches!(h.ret, Some(i::Ty::Tensor(..)))) {
        return Some(TensorPlan::Unary(u, false));
    }
    if h.params.len() == 2 && matches!(h.params[1], i::Ty::Tensor(..)) {
        if let Some(b) = binary(name) { return Some(TensorPlan::Binary(b)); }
        match name { "binary.@" | "matmul" => return Some(TensorPlan::Matmul),
            "cross_entropy" => return Some(TensorPlan::CrossEntropy),
            "mse" => return Some(TensorPlan::Mse), _ => {} }
    }
    if matches!(name, "sum" | "mean" | "max" | "min" | "prod" | "argmax" | "argmin" | "logsumexp")
        && keys.iter().all(|k| matches!(*k, "axis" | "keepdims"))
        && h.params.iter().skip(1).all(|t| matches!(t, i::Ty::I64 | i::Ty::Bool)) {
        return Some(TensorPlan::Reduce { name: name.into(), axis: index("axis", 1), keep: index("keepdims", 2) });
    }
    if matches!(name, "softmax" | "log_softmax") && keys.iter().all(|&k| k == "axis")
        && h.params.iter().skip(1).all(|t| *t == i::Ty::I64) {
        return Some(TensorPlan::Softmax { log: name == "log_softmax", axis: index("axis", 1) });
    }
    if name == "transpose" && h.params.len() == 1 { return Some(TensorPlan::Transpose); }
    None
}
fn run_unary(u: U, a: &Tensor) -> ptl_tensor::Result<Tensor> {
    match u { U::Neg => a.neg(), U::Abs => a.abs(), U::Relu => a.relu(), U::Tanh => a.tanh(),
        U::Sigmoid => a.sigmoid(), U::Exp => a.exp(), U::Log => a.log(), U::Sqrt => a.sqrt(), U::Gelu => a.gelu() }
}
fn run_binary(b: B, a: &Tensor, c: &Tensor) -> ptl_tensor::Result<Tensor> {
    match b { B::Add => a.add(c), B::Sub => a.sub(c), B::Mul => a.mul(c), B::Div => a.div(c),
        B::FloorDiv => a.floor_div(c), B::Rem => a.rem(c), B::Pow => a.pow(c),
        B::Maximum => a.maximum(c), B::Minimum => a.minimum(c) }
}
/// Borrowed inputs, owned result. This path never constructs a boxed argument vector.
pub(super) unsafe fn invoke(plan: &TensorPlan, h: &i::HostImport, slots: *const u64)
    -> ptl_rt::RtResult<u64> {
    let tensor = |k| boundary::tensor_ref(*slots.add(k) as *const TensorDesc);
    if let TensorPlan::Unary(u, true) = plan {
        let desc = *slots as *mut TensorDesc;
        if boundary::reuse_tensor(desc, *u)? {
            (*desc).rc += 1;
            return Ok(desc as u64);
        }
    }
    let a = tensor(match plan { TensorPlan::ScalarBinary(_, k) => *k, _ => 0 });
    let out = match plan {
        TensorPlan::Unary(u, _) => run_unary(*u, a)?,
        TensorPlan::Binary(b) => run_binary(*b, a, tensor(1))?,
        TensorPlan::ScalarBinary(b, k) => {
            let bits = *slots.add(1-k);
            let value = match h.params[1-k] {
                i::Ty::F64 => f64::from_bits(bits), i::Ty::I64 => (bits as i64) as f64,
                _ => (bits != 0) as u8 as f64,
            };
            let scalar = Tensor::scalar_dtype(value, a.dtype());
            if *k == 0 { run_binary(*b, a, &scalar)? } else { run_binary(*b, &scalar, a)? }
        }
        TensorPlan::Matmul => a.matmul(tensor(1))?,
        TensorPlan::CrossEntropy => a.cross_entropy(tensor(1))?,
        TensorPlan::Mse => ptl_tensor::mse(a, tensor(1))?,
        TensorPlan::Transpose => a.transpose_all()?,
        TensorPlan::Reshape => {
            let shape = (1..h.params.len()).map(|k| *slots.add(k) as isize).collect::<Vec<_>>();
            a.reshape(&shape)?
        }
        TensorPlan::Slice(parts) => {
            let value = |k| *slots.add(k) as isize;
            let indices = parts.iter().map(|part| match *part {
                SlicePart::At(k) => ptl_tensor::Idx::At(value(k)),
                SlicePart::Range(lo, hi, step) => ptl_tensor::Idx::Range {
                    start: lo.map(value), end: hi.map(value), step: step.map(value).unwrap_or(1),
                },
                SlicePart::NewAxis => ptl_tensor::Idx::NewAxis,
                SlicePart::Ellipsis => ptl_tensor::Idx::Ellipsis,
            }).collect::<Vec<_>>();
            a.slice(&indices)?
        }
        TensorPlan::Softmax { log, axis } => {
            let axis = axis.map(|k| *slots.add(k) as isize).unwrap_or(-1);
            if *log { a.log_softmax(axis)? } else { a.softmax(axis)? }
        }
        TensorPlan::Reduce { name, axis, keep } => {
            let axis = axis.map(|k| *slots.add(k) as isize);
            let keep = keep.is_some_and(|k| *slots.add(k) != 0);
            match name.as_str() { "sum" => a.sum_opt(axis, keep)?, "mean" => a.mean_opt(axis, keep)?,
                "max" => a.max_opt(axis, keep)?, "min" => a.min_opt(axis, keep)?,
                "prod" => a.prod_opt(axis, keep)?, "argmax" => a.argmax_opt(axis, keep)?,
                "argmin" => a.argmin_opt(axis, keep)?, _ => a.logsumexp_opt(axis, keep)? }
        }
        TensorPlan::Tile(program) => {
            let mut inputs = [a; 32];
            for (k, input) in inputs.iter_mut().take(h.params.len()).enumerate() { *input = tensor(k); }
            program.evaluate(&inputs[..h.params.len()])?
        }
    };
    Ok(match h.ret {
        Some(i::Ty::Tensor(..)) => boundary::make_tensor(ptl_rt::Tensor::new(out)) as u64,
        Some(i::Ty::F64) => out.item()?.to_bits(),
        Some(i::Ty::I64) => match out.dtype() {
            ptl_tensor::DType::I64 => out.as_slice::<i64>()?[0] as u64,
            ptl_tensor::DType::I32 => out.as_slice::<i32>()?[0] as i64 as u64,
            _ => return Err(ptl_rt::Fault::wrong_type("integer tensor reduction result")),
        },
        Some(i::Ty::Bool) => out.as_slice::<bool>()?[0] as u64,
        _ => return Err(ptl_rt::Fault::wrong_type("tensor host result signature")),
    })
}

fn load(e: &i::Expr) -> bool {
    match &e.kind { i::ExprKind::Local(_) | i::ExprKind::Static(..) => true,
        i::ExprKind::Field(a, _) => load(a), _ => false }
}
// P4 stages builtin operands in compiler locals. Recover expression trees only
// for adjacent single-use temporaries, preserving the original fault/effect order.
fn unstaged(body: &mut Vec<i::Stmt>, f: &i::Function) {
    for s in body.iter_mut() {
        match &mut s.kind {
            i::StmtKind::If(_, a, b) => { unstaged(a, f); unstaged(b, f); }
            i::StmtKind::While(_, b) | i::StmtKind::ForRange { body: b, .. } => unstaged(b, f),
            _ => {}
        }
    }
    let mut k = 0;
    while k + 1 < body.len() {
        let i::StmtKind::Set(id, value) = &body[k].kind else { k += 1; continue; };
        if !f.locals[id.0 as usize].name.starts_with("$tmp")
            || !matches!(f.local_ty(*id), i::Ty::Tensor(..)) { k += 1; continue; }
        let (id, value) = (*id, value.clone());
        let mut whole = f.body.clone();
        let mut uses = 0;
        walk::visit_block(&mut whole, &mut |e| {
            if matches!(e.kind, i::ExprKind::Local(l) if l == id) { uses += 1; }
        });
        if uses != 1 { k += 1; continue; }
        let expression = match &mut body[k+1].kind {
            i::StmtKind::Set(_, e) | i::StmtKind::Expr(e) | i::StmtKind::Return(Some(e)) => e,
            _ => { k += 1; continue; }
        };
        let mut scan = vec![i::Stmt { kind: i::StmtKind::Expr(expression.clone()), line: expression.line }];
        let (mut found, mut blocked, mut conditional) = (false, false, false);
        walk::visit_block(&mut scan, &mut |e| {
            if matches!(e.kind, i::ExprKind::Cond(..)) { conditional = true; }
            if !found {
                if matches!(e.kind, i::ExprKind::Local(l) if l == id) { found = true; }
                else if !load(e) && !matches!(e.kind, i::ExprKind::I64(_) | i::ExprKind::F64(_) | i::ExprKind::Bool(_)) { blocked = true; }
            }
        });
        if !found || conditional || blocked { k += 1; continue; }
        walk::visit_block(&mut scan, &mut |e| {
            if matches!(e.kind, i::ExprKind::Local(l) if l == id) { *e = value.clone(); }
        });
        let i::StmtKind::Expr(replacement) = scan.remove(0).kind else { unreachable!() };
        *expression = replacement;
        body.remove(k);
        k = k.saturating_sub(1);
    }
}
fn collect(e: &i::Expr, m: &i::Module, f: &i::Function, hosts: &[HostBinding],
    args: &mut Vec<i::Expr>, ops: &mut Vec<TileOp>) -> Option<V> {
    if ops.len() >= 32 || args.len() >= 32 { return None; }
    if let i::ExprKind::CallHost(id, xs) = &e.kind {
        let op = hosts[id.0 as usize].tensor.as_ref();
        match op {
            Some(TensorPlan::Unary(u, _)) => {
                let v = collect(&xs[0], m, f, hosts, args, ops)?;
                let n = ops.len(); ops.push(TileOp::Unary(*u, v)); return Some(V::Temp(n));
            }
            Some(TensorPlan::Binary(b) | TensorPlan::ScalarBinary(b, _)) => {
                let a = collect(&xs[0], m, f, hosts, args, ops)?;
                let c = collect(&xs[1], m, f, hosts, args, ops)?;
                let n = ops.len(); ops.push(TileOp::Binary(*b, a, c)); return Some(V::Temp(n));
            }
            Some(TensorPlan::Tile(p)) if p.reduction().is_none() => {
                let mut values = Vec::new();
                for x in xs { values.push(collect(x, m, f, hosts, args, ops)?); }
                let base = ops.len();
                let map = |v| match v { V::Input(k) => values[k], V::Temp(k) => V::Temp(base+k), v => v };
                for op in p.ops() { ops.push(match *op { TileOp::Unary(u,a) => TileOp::Unary(u,map(a)),
                    TileOp::Binary(b,a,c) => TileOp::Binary(b,map(a),map(c)) }); }
                return Some(map(p.output()));
            }
            _ => {}
        }
    }
    if let i::ExprKind::F64(v) = e.kind {
        // Keep overflow during conversion in its original host call.
        if v.is_finite() && (v as f32).is_finite() { return Some(V::Scalar(v)); }
    }
    if let i::ExprKind::I64(v) = e.kind { return Some(V::Scalar(v as f64)); }
    // Leaves after the first must be total loads: moving their evaluation before
    // arithmetic must not move effects or a potential fault ahead of a source op.
    if !load(e) && !args.is_empty() { return None; }
    if !matches!(ptl_jit::verify::type_of(m, f, e), Some(i::Ty::Tensor(i::DType::F32 | i::DType::F64, _))) { return None; }
    let k = args.len(); args.push(e.clone()); Some(V::Input(k))
}
pub(super) fn optimize(lower: &mut Lowered) {
    for (h, binding) in lower.module.hosts.iter().zip(&mut lower.hosts) {
        binding.tensor = plan(&binding.operation, h);
    }
    for k in 0..lower.module.funcs.len() {
        let f = lower.module.funcs[k].clone();
        let mut body = f.body.clone();
        unstaged(&mut body, &f);
        walk::visit_block(&mut body, &mut |e| {
            let i::ExprKind::CallHost(id, xs) = &e.kind else { return; };
            let Some(ret) = lower.module.hosts[id.0 as usize].ret else { return; };
            let mut args = vec![]; let mut ops = vec![];
            let mut reduction = None;
            let root = if let Some(TensorPlan::Reduce { name, axis: None, keep: None }) = &lower.hosts[id.0 as usize].tensor {
                reduction = match name.as_str() { "sum" => Some(TileReduction::Sum), "prod" => Some(TileReduction::Prod),
                    "max" => Some(TileReduction::Max), "min" => Some(TileReduction::Min), _ => None };
                if reduction.is_none() { return; } &xs[0]
            } else { &*e };
            let Some(output) = collect(root, &lower.module, &f, &lower.hosts, &mut args, &mut ops) else { return; };
            if ops.len() >= 2 && ops.len() <= 32 && !args.is_empty() {
                let params = args.iter().map(|x| ptl_jit::verify::type_of(&lower.module, &f, x).unwrap()).collect::<Vec<_>>();
                // No mixed dtype fusion, including runtime X403 fault order.
                let Some(i::Ty::Tensor(dt, _)) = params.first() else { return; };
                if !params.iter().all(|t| matches!(t, i::Ty::Tensor(d, _) if d == dt)) { return; }
                let Ok(mut program) = TileProgram::new(args.len(), ops, output) else { return; };
                if let Some(r) = reduction { program = program.with_reduction(r); }
                let name = format!("ptl_m6::tile{}", lower.hosts.len());
                let id = lower.module.import_host(&name, &params, Some(ret));
                lower.hosts.push(HostBinding { id, operation: name, tensor: Some(TensorPlan::Tile(program)) });
                e.kind = i::ExprKind::CallHost(id, args);
            } else if reduction.is_none() {
                // Reuse only a consumed expression temporary, never a borrowed local.
                let i::ExprKind::CallHost(id, xs) = &e.kind else { return; };
                if let Some(TensorPlan::Unary(u, false)) = lower.hosts[id.0 as usize].tensor.clone() {
                    if matches!(xs[0].kind, i::ExprKind::CallHost(..) | i::ExprKind::Call(..)) {
                        let h = lower.module.hosts[id.0 as usize].clone();
                        let name = format!("ptl_m6::reuse{}", lower.hosts.len());
                        let id = lower.module.import_host(&name, &h.params, h.ret);
                        lower.hosts.push(HostBinding { id, operation: name, tensor: Some(TensorPlan::Unary(u, true)) });
                        e.kind = i::ExprKind::CallHost(id, xs.clone());
                    }
                }
            }
        });
        lower.module.funcs[k].body = body;
    }
}
/// The scalar native ABI cannot carry an AD node. Tensor hosts can; reject
/// tensor element loads and scalar reductions anywhere in the reachable group.
pub(super) fn ad_safe(m: &i::Module, hosts: &[HostBinding], root: i::FuncId) -> bool {
    let mut safe = true;
    let mut seen = std::collections::HashSet::new();
    let mut todo = vec![root];
    while let Some(id) = todo.pop() {
        if !seen.insert(id) { continue; }
        let f = m.func(id);
        let mut body = f.body.clone();
        walk::visit_block(&mut body, &mut |e| match &e.kind {
            i::ExprKind::TensorGet(..) => safe = false,
            i::ExprKind::Call(id, _) => todo.push(*id),
            i::ExprKind::CallHost(id, _) if m.hosts[id.0 as usize].params.iter().any(|t| matches!(t, i::Ty::Tensor(..))) => {
                safe &= hosts[id.0 as usize].tensor.is_some() && matches!(m.hosts[id.0 as usize].ret, Some(i::Ty::Tensor(..)));
            }
            _ => {}
        });
    }
    safe
}
