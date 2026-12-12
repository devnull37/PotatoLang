//! Fixed-length adaptive superinstruction peephole pass.
//!
//! Writes fused instructions at head PCs of `Adaptive.code` while leaving `Proto.code` and all
//! tail PCs intact. Every fusion verifies:
//! 1. No jump/branch/try-handler target lands inside the fused tail `(site + 1 .. site + skip)`.
//! 2. No elided temporary register is a named local or read after `site + skip`.
//! 3. Any runtime guard failure / fault leaves VM state untouched and deopts to `Proto.code[site]`,
//!    executing the original instructions with exact spans, locals, and fault codes.
//! 4. Fuel ticks on backward transfers remain identical (fused sequences are straight-line).

use crate::bytecode::{Binary, Callee, Compare, Op, Proto, Reg, Segment};
use ptl_rt::builtins::resolve_scalar_builtin;
use ptl_rt::Value;

#[derive(Clone, Copy, Debug)]
pub(crate) enum RhsSource {
    Global(u32),
    Local(Reg),
    Const(u32),
}

/// Side-table plan for `Op::DictAccum(idx)` (`d[k] = d.get(k, default) op rhs`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct DictAccumPlan {
    pub dict_slot: u32,
    pub dict_global: bool,
    pub key_slot: u32,
    pub key_global: bool,
    pub default_k: u32,
    pub rhs: RhsSource,
    pub bin_op: Binary,
    pub skip: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingSrc {
    Global(u32),
    Local(Reg),
}

/// Compute which PCs are targets of any control-flow transfer.
fn jump_targets(code: &[Op]) -> Vec<bool> {
    let mut targets = vec![false; code.len() + 1];
    for &op in code {
        let t = match op {
            Op::Jump(t)
            | Op::Branch(_, _, t)
            | Op::Provided(_, t)
            | Op::Next(_, _, t)
            | Op::TryBegin(t, _, _) => t as usize,
            _ => continue,
        };
        if t < targets.len() {
            targets[t] = true;
        }
    }
    targets
}

#[inline]
fn no_internal_jumps(targets: &[bool], start: usize, len: usize) -> bool {
    if start + len > targets.len() - 1 {
        return false;
    }
    !targets[start + 1..start + len].iter().any(|&b| b)
}

#[inline]
fn is_named_local(proto: &Proto, reg: Reg) -> bool {
    proto.locals.iter().any(|(_, r)| *r == reg)
}

fn segment_reads(seg: &Segment, reg: Reg) -> bool {
    match seg {
        Segment::Item(r) => *r == reg,
        Segment::Slice(a, b, c) => *a == reg || *b == reg || *c == reg,
        Segment::Tensor(ps) => ps.iter().any(|s| segment_reads(s, reg)),
        Segment::Ellipsis | Segment::Field(_) => false,
    }
}

fn op_reads_reg(proto: &Proto, op: Op, reg: Reg) -> bool {
    use Op::*;
    match op {
        Native | Clear(..) | Const(..) | GlobalGet(..) | GlobalCached(..) | Jump(..)
        | List(..) | Set(..) | Dict(..) | Provided(..) | TryBegin(..) | TryEnd => false,
        Move(_, s)
        | GlobalSet(_, s)
        | Check(s)
        | Guard(s, _, _)
        | Unary(_, _, s)
        | Branch(s, _, _)
        | Bool(_, s)
        | Return(s)
        | Tuple(s)
        | SetLiteral(s, _)
        | Attr(_, s, _)
        | AttrCached(_, s, _)
        | Iter(_, s)
        | Unpack(s, _)
        | Fail(s) => s == reg,
        Binary(_, _, a, b)
        | IntAdd(_, a, b)
        | IntSub(_, a, b)
        | IntMul(_, a, b)
        | IntFloorDiv(_, a, b)
        | IntMod(_, a, b)
        | IntBitAnd(_, a, b)
        | IntBitOr(_, a, b)
        | IntBitXor(_, a, b)
        | FloatAdd(_, a, b)
        | FloatSub(_, a, b)
        | FloatMul(_, a, b)
        | FloatDiv(_, a, b)
        | FloatFloorDiv(_, a, b)
        | FloatMod(_, a, b)
        | FloatPow(_, a, b)
        | TextAdd(_, a, b)
        | Compare(_, _, a, b)
        | CompareInt(_, _, a, b)
        | CompareFloat(_, _, a, b)
        | CompareText(_, _, a, b)
        | Append(a, b)
        | Extend(a, b)
        | DictUpdate(a, b)
        | Index(_, a, b)
        | SetAttr(a, _, b)
        | SetAttrCached(a, _, b)
        | DelIndex(a, b)
        | Concat(a, b)
        | Format(_, a, b, _) => a == reg || b == reg,
        DictInsert(a, b, c) | SetIndex(a, b, c) => a == reg || b == reg || c == reg,
        Slice(_, s, a, b, c) | SetSlice(s, a, b, c, _) => {
            if let SetSlice(_, _, _, _, v) = op {
                if v == reg {
                    return true;
                }
            }
            s == reg || a == reg || b == reg || c == reg
        }
        DelSlice(s, a, b, c) => s == reg || a == reg || b == reg || c == reg,
        Next(_, it, _) => it == reg,
        Record(_, start, n) => reg >= start && reg < start + n,
        Closure(_, i) => proto.closures[i as usize].captures.contains(&reg),
        Assert(r, i) => {
            let a = &proto.assertions[i as usize];
            r == reg
                || a.message == Some(reg)
                || a.sides.is_some_and(|(l, r)| l == reg || r == reg)
        }
        TensorIndex(_, s, i) => {
            s == reg || proto.indices[i as usize].iter().any(|seg| segment_reads(seg, reg))
        }
        PlaceGet(_, i) => {
            let p = &proto.places[i as usize];
            (!p.global && p.root == reg) || p.parts.iter().any(|seg| segment_reads(seg, reg))
        }
        PlaceSet(i, r) => {
            let p = &proto.places[i as usize];
            r == reg
                || (!p.global && p.root == reg)
                || p.parts.iter().any(|seg| segment_reads(seg, reg))
        }
        PlaceDel(i) => {
            let p = &proto.places[i as usize];
            (!p.global && p.root == reg) || p.parts.iter().any(|seg| segment_reads(seg, reg))
        }
        Call(i) | CallDirect(i, _) | CallUser(i, _) => {
            let c = &proto.calls[i as usize];
            let callee_reads = match &c.callee {
                Callee::Value(r) | Callee::Method { receiver: r, .. } | Callee::MutBuiltin { receiver: r, .. } => {
                    *r == reg
                }
                Callee::Direct(_) | Callee::Builtin(_) => false,
            };
            callee_reads
                || c.args.iter().any(|(r, _)| *r == reg)
                || c.kwargs.iter().any(|(_, r)| *r == reg)
        }
        _ => true,
    }
}

fn op_writes_reg(proto: &Proto, op: Op) -> Option<Reg> {
    use Op::*;
    match op {
        Const(d, _)
        | Move(d, _)
        | GlobalGet(d, _)
        | GlobalCached(d, _)
        | Binary(_, d, ..)
        | IntAdd(d, ..)
        | IntSub(d, ..)
        | IntMul(d, ..)
        | IntFloorDiv(d, ..)
        | IntMod(d, ..)
        | IntBitAnd(d, ..)
        | IntBitOr(d, ..)
        | IntBitXor(d, ..)
        | FloatAdd(d, ..)
        | FloatSub(d, ..)
        | FloatMul(d, ..)
        | FloatDiv(d, ..)
        | FloatFloorDiv(d, ..)
        | FloatMod(d, ..)
        | FloatPow(d, ..)
        | TextAdd(d, ..)
        | Unary(_, d, _)
        | Compare(_, d, ..)
        | CompareInt(_, d, ..)
        | CompareFloat(_, d, ..)
        | CompareText(_, d, ..)
        | Bool(d, _)
        | List(d)
        | Set(d)
        | Dict(d)
        | PlaceGet(d, _)
        | TensorIndex(d, ..)
        | Attr(d, ..)
        | AttrCached(d, ..)
        | Index(d, ..)
        | Slice(d, ..)
        | Next(d, ..)
        | Record(d, ..)
        | Closure(d, _)
        | Format(d, ..) => Some(d),
        Call(i) | CallDirect(i, _) | CallUser(i, _) => Some(proto.calls[i as usize].dst),
        _ => None,
    }
}

/// Exact forward reachability liveness check: returns `true` iff no path from `start_pc` can
/// read `reg` before overwriting/clearing it or returning.
fn reg_dead_dfs(proto: &Proto, start_pc: usize, reg: Reg, visited: &mut [bool]) -> bool {
    let code = &proto.code;
    let mut pc = start_pc;
    while pc < code.len() {
        if visited[pc] {
            return true;
        }
        visited[pc] = true;
        let op = code[pc];
        if op_reads_reg(proto, op, reg) {
            return false;
        }
        match op {
            Op::Clear(s, e) if reg >= s && reg < e => return true,
            Op::Return(_) => return true,
            Op::Jump(t) => {
                pc = t as usize;
                continue;
            }
            Op::Branch(_, _, t) | Op::Provided(_, t) | Op::TryBegin(t, _, _) => {
                return reg_dead_dfs(proto, pc + 1, reg, visited)
                    && reg_dead_dfs(proto, t as usize, reg, visited);
            }
            Op::Next(d, _, exit) => {
                let exit_ok = reg_dead_dfs(proto, exit as usize, reg, visited);
                let body_ok = d == reg || reg_dead_dfs(proto, pc + 1, reg, visited);
                return exit_ok && body_ok;
            }
            Op::Fail(_) => return false,
            _ => {
                if op_writes_reg(proto, op) == Some(reg) {
                    return true;
                }
            }
        }
        pc += 1;
    }
    true
}

#[inline]
fn is_dead(proto: &Proto, _targets: &[bool], after_pc: usize, reg: Reg) -> bool {
    if is_named_local(proto, reg) {
        return false;
    }
    let mut visited = vec![false; proto.code.len()];
    if !reg_dead_dfs(proto, after_pc, reg, &mut visited) {
        return false;
    }
    // Conservative under Python `try`: any fault inside a `try` body can jump to a handler.
    for &op in &proto.code {
        if let Op::TryBegin(h, _, _) = op {
            if !reg_dead_dfs(proto, h as usize, reg, &mut visited) {
                return false;
            }
        }
    }
    true
}

/// Parse a binding load at `pc`: returns `(source, dst_reg, consumed_len, temp_regs_to_check)`.
fn match_binding_load(code: &[Op], pc: usize) -> Option<(BindingSrc, Reg, usize, Option<Reg>)> {
    match *code.get(pc)? {
        Op::GlobalGet(d, g) => Some((BindingSrc::Global(g), d, 1, Some(d))),
        Op::Check(s) => match code.get(pc + 1).copied() {
            Some(Op::Move(d, s2)) if s2 == s => Some((BindingSrc::Local(s), d, 2, Some(d))),
            _ => Some((BindingSrc::Local(s), s, 1, None)),
        },
        _ => None,
    }
}

/// Match `d[k] = d.get(k, default) op rhs` starting at `pc`.
fn try_dict_accum(proto: &Proto, targets: &[bool], pc: usize) -> Option<DictAccumPlan> {
    let code = &proto.code;
    // 1. PlaceGet(recv, p_dict) where p_dict has empty parts & no guard.
    let Op::PlaceGet(recv, p_dict_idx) = *code.get(pc)? else {
        return None;
    };
    let p_dict = &proto.places[p_dict_idx as usize];
    if !p_dict.parts.is_empty() || p_dict.guard.is_some() {
        return None;
    }
    let mut cur = pc + 1;
    // 2. Load key into k1.
    let (key_src, k1, k1_len, k1_tmp) = match_binding_load(code, cur)?;
    cur += k1_len;
    // 3. Const(def_r, default_k) with Int or Float default.
    let Op::Const(def_r, default_k) = *code.get(cur)? else {
        return None;
    };
    if !matches!(proto.constants.get(default_k as usize), Some(Value::Int(_) | Value::Float(_))) {
        return None;
    }
    cur += 1;
    // 4. Call(call_idx) -> Method { receiver: recv, name: "get" }, args: [(k1, false), (def_r, false)].
    let Op::Call(call_idx) = *code.get(cur)? else {
        return None;
    };
    let c = &proto.calls[call_idx as usize];
    let Callee::Method { receiver, name } = &c.callee else {
        return None;
    };
    if *receiver != recv || name != "get" || !c.kwargs.is_empty() {
        return None;
    }
    let [(a0, false), (a1, false)] = c.args[..] else {
        return None;
    };
    if a0 != k1 || a1 != def_r {
        return None;
    }
    let g_dst = c.dst;
    cur += 1;
    // 5. PlaceSet(p_dict_idx, recv)
    if !matches!(code.get(cur), Some(Op::PlaceSet(p2, r2)) if *p2 == p_dict_idx && *r2 == recv) {
        return None;
    }
    cur += 1;
    // 6. Optional Clear(recv, recv+1) and Clear(k1, k1+1).
    while let Some(Op::Clear(s, e)) = code.get(cur).copied() {
        if e == s + 1 && (s == recv || s == k1) {
            cur += 1;
        } else {
            break;
        }
    }
    // 7. Load rhs: Const, GlobalGet, or Check [+ Move].
    let (rhs_src, rhs_r, rhs_tmp) = match *code.get(cur)? {
        Op::Const(r, k) if matches!(proto.constants.get(k as usize), Some(Value::Int(_) | Value::Float(_))) => {
            cur += 1;
            (RhsSource::Const(k), r, Some(r))
        }
        Op::GlobalGet(r, g) => {
            cur += 1;
            (RhsSource::Global(g), r, Some(r))
        }
        Op::Check(s) => match code.get(cur + 1).copied() {
            Some(Op::Move(r, s2)) if s2 == s => {
                cur += 2;
                (RhsSource::Local(s), r, Some(r))
            }
            _ => {
                cur += 1;
                (RhsSource::Local(s), s, None)
            }
        },
        _ => return None,
    };
    // 8. Binary(Add | Sub | Mul, sum_r, g_dst, rhs_r).
    let Op::Binary(bin_op, sum_r, lhs, rhs) = *code.get(cur)? else {
        return None;
    };
    if !matches!(bin_op, Binary::Add | Binary::Sub | Binary::Mul) || lhs != g_dst || rhs != rhs_r {
        return None;
    }
    cur += 1;
    // 9. Load SAME key into k2.
    let (key_src2, k2, k2_len, k2_tmp) = match_binding_load(code, cur)?;
    if key_src2 != key_src {
        return None;
    }
    cur += k2_len;
    // 10. PlaceSet(p_item_idx, sum_r) where p_item writes d[k2] on the same unguarded dict binding.
    let Op::PlaceSet(p_item_idx, sr) = *code.get(cur)? else {
        return None;
    };
    if sr != sum_r {
        return None;
    }
    let p_item = &proto.places[p_item_idx as usize];
    if p_item.global != p_dict.global
        || p_item.root != p_dict.root
        || p_item.guard.is_some()
        || !matches!(p_item.parts[..], [Segment::Item(kr)] if kr == k2)
    {
        return None;
    }
    cur += 1;
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    // Verify every skipped temporary register is dead after `cur`.
    for r in [Some(recv), k1_tmp, Some(def_r), Some(g_dst), rhs_tmp, Some(sum_r), k2_tmp]
        .into_iter()
        .flatten()
    {
        if !is_dead(proto, targets, cur, r) {
            return None;
        }
    }
    let (key_slot, key_global) = match key_src {
        BindingSrc::Global(g) => (g, true),
        BindingSrc::Local(l) => (l, false),
    };
    Some(DictAccumPlan {
        dict_slot: p_dict.root,
        dict_global: p_dict.global,
        key_slot,
        key_global,
        default_k,
        rhs: rhs_src,
        bin_op,
        skip: skip as u8,
    })
}

/// Match `x += const_int` / `x -= const_int` (unguarded binding with empty parts).
fn try_inc_const(proto: &Proto, targets: &[bool], pc: usize) -> Option<(Op, usize)> {
    let code = &proto.code;
    let (Op::PlaceGet(a, p1), Op::Const(b, k), Op::Binary(bin_op, r, lhs, rhs), Op::PlaceSet(p2, r2)) = (
        *code.get(pc)?,
        *code.get(pc + 1)?,
        *code.get(pc + 2)?,
        *code.get(pc + 3)?,
    ) else {
        return None;
    };
    if p1 != p2 || lhs != a || rhs != b || r2 != r {
        return None;
    }
    let place = &proto.places[p1 as usize];
    if !place.parts.is_empty() || place.guard.is_some() {
        return None;
    }
    let Value::Int(n) = proto.constants.get(k as usize)? else {
        return None;
    };
    let delta: i32 = match bin_op {
        Binary::Add => i32::try_from(*n).ok()?,
        Binary::Sub => i32::try_from(n.checked_neg()?).ok()?,
        _ => return None,
    };
    let skip = 4usize;
    if !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    let after = pc + skip;
    if !is_dead(proto, targets, after, a)
        || !is_dead(proto, targets, after, b)
        || !is_dead(proto, targets, after, r)
    {
        return None;
    }
    let op = if place.global {
        Op::IncGlobalConst(place.root, delta, skip as u8)
    } else {
        Op::IncLocalConst(place.root, delta, skip as u8)
    };
    Some((op, skip))
}

/// Match `int(row["qty"])`, `float(row["price"])`, `row["status"]`, etc.
fn try_index_global_const(proto: &Proto, targets: &[bool], pc: usize) -> Option<(Op, usize)> {
    let code = &proto.code;
    let (Op::GlobalGet(a, g), Op::Const(i, k), Op::Index(d, a2, i2)) =
        (*code.get(pc)?, *code.get(pc + 1)?, *code.get(pc + 2)?)
    else {
        return None;
    };
    if a2 != a || i2 != i || !matches!(proto.constants.get(k as usize), Some(Value::Str(_))) {
        return None;
    }
    let mut cur = pc + 3;
    if matches!(code.get(cur), Some(Op::Clear(s, e)) if *s == a && *e == a + 1) {
        cur += 1;
    }
    // Check if immediately followed by a 1-arg pure scalar builtin call on `d` (e.g. int(row["qty"])).
    if let Some(Op::Call(call_idx)) = code.get(cur).copied() {
        let c = &proto.calls[call_idx as usize];
        if c.kwargs.is_empty() {
            if let (Callee::Builtin(name), [(arg_r, false)]) = (&c.callee, &c.args[..]) {
                if *arg_r == d {
                    if let Some(builtin) = resolve_scalar_builtin(name) {
                        let mut end = cur + 1;
                        if matches!(code.get(end), Some(Op::Clear(s, e)) if *s == d && *e == d + 1) {
                            end += 1;
                        }
                        let skip = end - pc;
                        if skip <= u8::MAX as usize
                            && no_internal_jumps(targets, pc, skip)
                            && is_dead(proto, targets, end, a)
                            && is_dead(proto, targets, end, i)
                            && (d == c.dst || is_dead(proto, targets, end, d))
                        {
                            return Some((
                                Op::IndexGlobalConstScalar(c.dst, g, k, builtin, skip as u8),
                                skip,
                            ));
                        }
                    }
                }
            }
        }
    }
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, targets, cur, a) || !is_dead(proto, targets, cur, i) {
        return None;
    }
    Some((Op::IndexGlobalConst(d, g, k, skip as u8), skip))
}

/// Match `row["qty"]` when `row` is a local variable.
fn try_index_local_const(proto: &Proto, targets: &[bool], pc: usize) -> Option<(Op, usize)> {
    let code = &proto.code;
    // Case 1: Check(s); Move(a, s); Const(i, k); Index(d, a, i); [Clear(a, a+1)]
    // Case 2: Check(s); Const(i, k); Index(d, s, i)
    let Op::Check(s) = *code.get(pc)? else {
        return None;
    };
    let (obj_r, moved_tmp, mut cur) = match code.get(pc + 1).copied() {
        Some(Op::Move(a, s2)) if s2 == s => (a, Some(a), pc + 2),
        _ => (s, None, pc + 1),
    };
    let (Op::Const(i, k), Op::Index(d, o2, i2)) = (*code.get(cur)?, *code.get(cur + 1)?) else {
        return None;
    };
    if o2 != obj_r || i2 != i || !matches!(proto.constants.get(k as usize), Some(Value::Str(_))) {
        return None;
    }
    cur += 2;
    if let Some(a) = moved_tmp {
        if matches!(code.get(cur), Some(Op::Clear(cs, ce)) if *cs == a && *ce == a + 1) {
            cur += 1;
        }
    }
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, targets, cur, i) {
        return None;
    }
    if let Some(a) = moved_tmp {
        if !is_dead(proto, targets, cur, a) {
            return None;
        }
    }
    Some((Op::IndexLocalConst(d, s, k, skip as u8), skip))
}

/// Resolve a `Branch(r, want, target)` (possibly threading through `BoolOp`'s join `Branch`).
/// Returns `(final_target, bool_reg_is_dead)` only when threading keeps jump direction forward.
fn resolve_branch_target(
    proto: &Proto,
    targets: &[bool],
    pc: usize,
    after: usize,
    r: Reg,
    want: bool,
    target: u32,
) -> Option<u32> {
    // Direct branch where `r` is dead at both fallthrough and target.
    if is_dead(proto, targets, after, r) && is_dead(proto, targets, target as usize, r) {
        return Some(target);
    }
    // Thread through BoolOp's join: `Branch(r, want, join)` where `code[join] == Branch(r, w2, t2)`.
    let join = target as usize;
    if join > pc {
        if let Some(Op::Branch(r2, w2, t2)) = proto.code.get(join).copied() {
            if r2 == r {
                let threaded = if w2 == want { t2 as usize } else { join + 1 };
                // Never turn a forward jump into a backward jump (keeps fuel ticks identical).
                if threaded > pc
                    && is_dead(proto, targets, after, r)
                    && is_dead(proto, targets, threaded, r)
                {
                    return Some(threaded as u32);
                }
            }
        }
    }
    None
}

/// Match `[GlobalGet(a, g)]; Const(c, k); Compare(cmp, d, a, c); [Bool(r, d)]; Branch(r/d, want, target)`.
fn try_compare_const_branch(proto: &Proto, targets: &[bool], pc: usize) -> Option<(Op, usize)> {
    let code = &proto.code;
    let (global_slot, mut cur, lhs_expected) = match *code.get(pc)? {
        Op::GlobalGet(a, g) => (Some((a, g)), pc + 1, Some(a)),
        Op::Const(..) => (None, pc, None),
        _ => return None,
    };
    let Op::Const(c, k) = *code.get(cur)? else {
        return None;
    };
    if !matches!(
        proto.constants.get(k as usize),
        Some(Value::Int(_) | Value::Float(_) | Value::Str(_))
    ) {
        return None;
    }
    let Op::Compare(cmp, d, a, b) = *code.get(cur + 1)? else {
        return None;
    };
    if !matches!(
        cmp,
        Compare::Eq | Compare::Ne | Compare::Lt | Compare::Le | Compare::Gt | Compare::Ge
    ) {
        return None;
    }
    let (reg, norm_cmp) = if b == c {
        (a, cmp)
    } else if a == c {
        (b, cmp.flip()?)
    } else {
        return None;
    };
    if let Some(expected) = lhs_expected {
        if reg != expected {
            return None;
        }
    }
    cur += 2;
    let (cond_r, bool_tmp) = match code.get(cur).copied() {
        Some(Op::Bool(r, d2)) if d2 == d => {
            cur += 1;
            (r, Some(d))
        }
        _ => (d, None),
    };
    let Op::Branch(br_r, want, target) = *code.get(cur)? else {
        return None;
    };
    if br_r != cond_r {
        return None;
    }
    let after = cur + 1;
    let skip = after - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, targets, after, c) {
        return None;
    }
    if let Some((a_tmp, _)) = global_slot {
        if !is_dead(proto, targets, after, a_tmp) {
            return None;
        }
    }
    if let Some(d_tmp) = bool_tmp {
        if d_tmp != cond_r && !is_dead(proto, targets, after, d_tmp) {
            return None;
        }
    }
    let final_target = resolve_branch_target(proto, targets, pc, after, cond_r, want, target)?;
    let op = if let Some((_, g)) = global_slot {
        Op::CompareGlobalConstBranch(norm_cmp, g, k, final_target, want, skip as u8)
    } else {
        Op::CompareConstBranch(norm_cmp, reg, k, final_target, want, skip as u8)
    };
    Some((op, skip))
}

/// Match `Next(tmp, it, exit); GlobalSet(g, tmp)` or `Next(tmp, it, exit); Move(local, tmp)`.
fn try_next_store(proto: &Proto, targets: &[bool], pc: usize) -> Option<(Op, usize)> {
    let code = &proto.code;
    let Op::Next(tmp, it, exit) = *code.get(pc)? else {
        return None;
    };
    if !no_internal_jumps(targets, pc, 2) {
        return None;
    }
    let after = pc + 2;
    if !is_dead(proto, targets, after, tmp) || !is_dead(proto, targets, exit as usize, tmp) {
        return None;
    }
    match *code.get(pc + 1)? {
        Op::GlobalSet(g, s) if s == tmp => Some((Op::NextGlobal(g, it, exit), 2)),
        Op::Move(d, s) if s == tmp && d != tmp => Some((Op::NextLocal(d, it, exit), 2)),
        _ => None,
    }
}

/// Match a standalone 1-arg pure scalar builtin `Call(i)`.
fn try_call_scalar1(proto: &Proto, pc: usize) -> Option<Op> {
    let Op::Call(i) = *proto.code.get(pc)? else {
        return None;
    };
    let c = &proto.calls[i as usize];
    if !c.kwargs.is_empty() {
        return None;
    }
    let (Callee::Builtin(name), [(arg_r, false)]) = (&c.callee, &c.args[..]) else {
        return None;
    };
    let id = resolve_scalar_builtin(name)?;
    Some(Op::CallScalar1(c.dst, *arg_r, id))
}

/// Run the fixed-length superinstruction peephole pass over `proto`, installing fused ops into
/// `code` and side-table plans into `accums`.
pub(crate) fn optimize(proto: &Proto, code: &mut [std::cell::Cell<Op>], accums: &mut Vec<DictAccumPlan>) {
    if proto.code.is_empty() {
        return;
    }
    let targets = jump_targets(&proto.code);
    let mut pc = 0usize;
    let len = proto.code.len();
    while pc < len {
        if let Some(plan) = try_dict_accum(proto, &targets, pc) {
            let idx = accums.len() as u32;
            let skip = plan.skip as usize;
            accums.push(plan);
            code[pc].set(Op::DictAccum(idx));
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_inc_const(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_index_global_const(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_index_local_const(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_compare_const_branch(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_next_store(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some(op) = try_call_scalar1(proto, pc) {
            code[pc].set(op);
            pc += 1;
            continue;
        }
        pc += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::{Call, Function, Place, Program, Span};
    use crate::{Outcome, Vm};
    use ptl_rt::builtins::{host::MemoryHost, Runtime};
    use ptl_rt::dict::DictShape;
    use ptl_rt::{Dict, Str};
    use std::cell::OnceCell;
    use std::rc::Rc;

    fn make_prog(mut proto: Proto, globals: Vec<String>) -> Program {
        proto.spans = vec![
            Span {
                line: 1,
                col: 1,
                end_line: 1,
                end_col: 10,
            };
            proto.code.len()
        ];
        let name = proto.name.clone();
        let code = OnceCell::new();
        code.set(Rc::new(proto)).unwrap();
        Program {
            functions: vec![Function {
                name,
                file: "fuse_test.ptl".into(),
                code,
                compile: Box::new(|| unreachable!()),
            }],
            globals,
            entry: 0,
            tests: vec![],
        }
    }

    fn run_both(p: &Program) -> (Result<Value, crate::VmFault>, Result<Value, crate::VmFault>) {
        let mut fast = Vm::new(p);
        let mut slow = Vm::new(p);
        slow.quickening = false;
        let a = fast
            .call_entry(0, &[], &mut Runtime::new(MemoryHost::default(), 0))
            .map(|o| match o {
                Outcome::Value(v) => v,
                Outcome::Exit(_) => panic!("unexpected exit"),
            });
        let b = slow
            .call_entry(0, &[], &mut Runtime::new(MemoryHost::default(), 0))
            .map(|o| match o {
                Outcome::Value(v) => v,
                Outcome::Exit(_) => panic!("unexpected exit"),
            });
        (a, b)
    }

    #[test]
    fn superinstructions_match_unquickened_vm() {
        // Build a program exercising: NextGlobal, IndexGlobalConst, IndexGlobalConstScalar,
        // CompareConstBranch, IncGlobalConst, DictAccum.
        let shape = DictShape::from_distinct_strs(vec![
            Str::new("region"),
            Str::new("status"),
            Str::new("qty"),
        ]);
        let mut rows = Vec::new();
        for i in 0..20 {
            let region = if i % 2 == 0 { "north" } else { "south" };
            let status = if i % 3 == 0 { "pending" } else { "paid" };
            let qty = ((i % 5) + 1).to_string();
            rows.push(Value::Dict(Dict::from_shape_vec(
                shape.clone(),
                vec![Value::str(region), Value::str(status), Value::str(&qty)],
            )));
        }
        // Globals: 0=rows, 1=row, 2=totals, 3=hits, 4=region
        let constants = vec![
            Value::list(rows),          // 0
            Value::Int(0),              // 1
            Value::str("status"),       // 2
            Value::str("paid"),         // 3
            Value::str("qty"),          // 4
            Value::str("region"),       // 5
            Value::Int(1),              // 6
        ];
        let places = vec![
            Place { guard: None, root: 2, global: true, parts: vec![], name: "totals".into() },
            Place { guard: None, root: 2, global: true, parts: vec![Segment::Item(13)], name: "totals[region]".into() },
            Place { guard: None, root: 3, global: true, parts: vec![], name: "hits".into() },
        ];
        let calls = vec![
            Call {
                callee: Callee::Builtin("int".into()),
                args: vec![(8, false)],
                kwargs: vec![],
                dst: 9,
            },
            Call {
                callee: Callee::Method { receiver: 10, name: "get".into() },
                args: vec![(11, false), (12, false)],
                kwargs: vec![],
                dst: 14,
            },
        ];
        // Loop body:
        //   0: Const(0, 0); GlobalSet(0, 0)
        //   2: Dict(0); GlobalSet(2, 0)
        //   4: Const(0, 1); GlobalSet(3, 0)
        //   6: GlobalGet(0, 0); Iter(1, 0)
        //   8: Next(2, 1, 35); GlobalSet(1, 2)               -> NextGlobal
        //  10: GlobalGet(3, 1); Const(4, 2); Index(5, 3, 4); Clear(3, 4) -> IndexGlobalConst
        //  14: Const(6, 3); Compare(Ne, 7, 5, 6); Branch(7, true, 8)     -> CompareConstBranch
        //  17: GlobalGet(3, 1); Const(4, 4); Index(8, 3, 4); Clear(3, 4); Call(0) -> IndexGlobalConstScalar(int)
        //  22: GlobalGet(3, 1); Const(4, 5); Index(5, 3, 4); Clear(3, 4); GlobalSet(4, 5) -> IndexGlobalConst + GlobalSet
        //  27: PlaceGet(10, 0); GlobalGet(11, 4); Const(12, 1); Call(1); PlaceSet(0, 10); Clear(10, 11); Clear(11, 12);
        //      Check? no, use rhs = Const(15, 6) -> Wait: let's add 1 using Const(15, 6) + Binary(Add, 16, 14, 15) + GlobalGet(13, 4) + PlaceSet(1, 16)
        //  38: PlaceGet(3, 2); Const(4, 6); Binary(Add, 5, 3, 4); PlaceSet(2, 5) -> IncGlobalConst
        //  42: Clear(3, 17); Jump(8)
        //  44: Clear(0, 17); GlobalGet(0, 3); Return(0)
        let code = vec![
            Op::Const(0, 0),
            Op::GlobalSet(0, 0),
            Op::Dict(0),
            Op::GlobalSet(2, 0),
            Op::Const(0, 1),
            Op::GlobalSet(3, 0),
            Op::GlobalGet(0, 0),
            Op::Iter(1, 0),
            // pc = 8: loop head
            Op::Next(2, 1, 43),
            Op::GlobalSet(1, 2),
            // pc = 10: row["status"]
            Op::GlobalGet(3, 1),
            Op::Const(4, 2),
            Op::Index(5, 3, 4),
            Op::Clear(3, 4),
            // pc = 14: status != "paid" -> continue (jump 8)
            Op::Const(6, 3),
            Op::Compare(Compare::Ne, 7, 5, 6),
            Op::Branch(7, true, 8),
            // pc = 17: int(row["qty"])
            Op::GlobalGet(3, 1),
            Op::Const(4, 4),
            Op::Index(8, 3, 4),
            Op::Clear(3, 4),
            Op::Call(0),
            // pc = 22: region = row["region"]
            Op::GlobalGet(3, 1),
            Op::Const(4, 5),
            Op::Index(5, 3, 4),
            Op::Clear(3, 4),
            Op::GlobalSet(4, 5),
            // pc = 27: totals[region] = totals.get(region, 0) + 1
            Op::PlaceGet(10, 0),
            Op::GlobalGet(11, 4),
            Op::Const(12, 1),
            Op::Call(1),
            Op::PlaceSet(0, 10),
            Op::Clear(10, 11),
            Op::Clear(11, 12),
            Op::Const(15, 6),
            Op::Binary(Binary::Add, 16, 14, 15),
            Op::GlobalGet(13, 4),
            Op::PlaceSet(1, 16),
            // pc = 38: hits += 1
            Op::PlaceGet(3, 2),
            Op::Const(4, 6),
            Op::Binary(Binary::Add, 5, 3, 4),
            Op::PlaceSet(2, 5),
            // pc = 42: loop latch
            Op::Clear(3, 17),
            // pc = 43 (Wait: jump must be BEFORE exit!)
            Op::Jump(8),
            // pc = 44: exit
            Op::Clear(0, 17),
            Op::GlobalGet(0, 2),
            Op::Return(0),
        ];
        // Fix exit target on Next to 44.
        let mut code = code;
        code[8] = Op::Next(2, 1, 44);
        let p = make_prog(
            Proto {
                name: "fuse_loop".into(),
                nregs: 18,
                code,
                constants,
                places,
                calls,
                ..Proto::default()
            },
            vec![
                "rows".into(),
                "row".into(),
                "totals".into(),
                "hits".into(),
                "region".into(),
            ],
        );
        let (fast, slow) = run_both(&p);
        let fast = fast.unwrap();
        let slow = slow.unwrap();
        assert_eq!(fast, slow);
        let adaptive = p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
        assert!(matches!(adaptive.instruction(8), Op::NextGlobal(..)));
        assert!(matches!(adaptive.instruction(10), Op::IndexGlobalConst(..)));
        assert!(matches!(adaptive.instruction(14), Op::CompareConstBranch(..)));
        assert!(matches!(adaptive.instruction(17), Op::IndexGlobalConstScalar(..)));
        assert!(matches!(adaptive.instruction(27), Op::DictAccum(..)));
        assert!(matches!(adaptive.instruction(38), Op::IncGlobalConst(..)));
    }
}
