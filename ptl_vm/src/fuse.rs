//! Fixed-length adaptive superinstruction peephole pass.
//!
//! Writes fused 16-byte `ExecOp` instructions at head PCs of `Adaptive.code` while leaving
//! `Proto.code` and all tail PCs intact. Every fusion verifies:
//! 1. No jump/branch/try-handler target lands inside the fused tail `(site + 1 .. site + skip)`.
//! 2. No elided temporary register is a named local or read after `site + skip`.
//! 3. Any runtime guard failure / fault leaves VM state untouched and deopts to `Proto.code[site]`,
//!    executing the original instructions with exact spans, locals, and fault codes.
//! 4. Fuel ticks on backward transfers remain identical (fused sequences are straight-line).

use crate::bytecode::{Binary, Callee, Compare, ExecOp, Op, Proto, Reg, Reg16, Segment, TypeSpec};
use ptl_rt::builtins::resolve_scalar_builtin;
use ptl_rt::Value;

#[derive(Clone, Copy, Debug)]
pub(crate) enum RhsSource {
    Global(u32),
    Local(Reg16),
    Const(u32),
}

/// Side-table plan for `ExecOp::DictAccum(idx)` (`d[k] = d.get(k, default) op rhs`).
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

/// Side-table plan for `ExecOp::IndexConstCmpBranch(idx)` (`obj["key"] op const -> branch`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct IndexCmpPlan {
    pub obj_slot: u32,
    pub obj_global: bool,
    pub key_k: u32,
    pub cmp: Compare,
    pub cmp_k: u32,
    pub target: u32,
    pub want: bool,
    pub skip: u8,
}

/// Side-table plan for `ExecOp::ForRangeInit(idx)` (`Call(range(...)); [Clear*]; Iter(it, x)`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ForRangePlan {
    pub args: [Reg16; 3],
    pub nargs: u8,
    pub iter_reg: Reg16,
    pub skip: u8,
}

/// Side-table plan for `ExecOp::DictGet(idx)` (`d.get(k)` / `d.get(k, default)`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct DictGetPlan {
    pub dst: Reg16,
    pub dict_slot: u32,
    pub dict_global: bool,
    pub key_slot: u32,
    pub key_global: bool,
    pub default: Option<RhsSource>,
    pub skip: u8,
}

/// Per-PC dead-operand flags stored in `Adaptive.dead_bits`.
pub(crate) const DEAD_A: u8 = 1;
pub(crate) const DEAD_B: u8 = 2;

/// Element guard kind packed into `AppendGlobal` / `AppendLocal`.
pub(crate) const GUARD_NONE: u8 = 0;
pub(crate) const GUARD_INT: u8 = 1;
pub(crate) const GUARD_FLOAT: u8 = 2;

#[inline]
fn r16(r: Reg) -> Option<Reg16> {
    u16::try_from(r).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingSrc {
    Global(u32),
    Local(Reg16),
}

/// Count how many control-flow transfers target each PC.
fn jump_target_counts(code: &[Op]) -> Vec<u32> {
    let mut counts = vec![0u32; code.len() + 1];
    for &op in code {
        let t = match op {
            Op::Jump(t)
            | Op::Branch(_, _, t)
            | Op::Provided(_, t)
            | Op::Next(_, _, t)
            | Op::TryBegin(t, _, _) => t as usize,
            _ => continue,
        };
        if t < counts.len() {
            counts[t] = counts[t].saturating_add(1);
        }
    }
    counts
}

#[inline]
fn no_internal_jumps(targets: &[u32], start: usize, len: usize) -> bool {
    if start + len > targets.len() - 1 {
        return false;
    }
    !targets[start + 1..start + len].iter().any(|&c| c != 0)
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
        | FloatMixedAdd(_, a, b)
        | FloatMixedSub(_, a, b)
        | FloatMixedMul(_, a, b)
        | FloatMixedDiv(_, a, b)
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
        | FloatMixedAdd(d, ..)
        | FloatMixedSub(d, ..)
        | FloatMixedMul(d, ..)
        | FloatMixedDiv(d, ..)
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
fn is_dead(proto: &Proto, after_pc: usize, reg: Reg) -> bool {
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

/// Parse a binding load at `pc`: returns `(source, dst_reg, consumed_len, temp_reg_to_check)`.
fn match_binding_load(code: &[Op], pc: usize) -> Option<(BindingSrc, Reg, usize, Option<Reg>)> {
    match *code.get(pc)? {
        Op::GlobalGet(d, g) => Some((BindingSrc::Global(g), d, 1, Some(d))),
        Op::Check(s) => {
            let s16 = r16(s)?;
            match code.get(pc + 1).copied() {
                Some(Op::Move(d, s2)) if s2 == s => Some((BindingSrc::Local(s16), d, 2, Some(d))),
                _ => Some((BindingSrc::Local(s16), s, 1, None)),
            }
        }
        _ => None,
    }
}

/// Classify a `list` place guard for fast `AppendGlobal`/`AppendLocal`.
fn list_append_guard(proto: &Proto, guard: Option<u32>) -> Option<u8> {
    let Some(g) = guard else {
        return Some(GUARD_NONE);
    };
    match &proto.guards[g as usize].0 {
        TypeSpec::Name(n) if matches!(n.as_str(), "Any" | "list") => Some(GUARD_NONE),
        TypeSpec::Apply(n, ts) if n == "list" && ts.len() == 1 => match &ts[0] {
            TypeSpec::Name(el) if el == "Any" => Some(GUARD_NONE),
            TypeSpec::Name(el) if el == "int" => Some(GUARD_INT),
            TypeSpec::Name(el) if el == "float" => Some(GUARD_FLOAT),
            _ => None,
        },
        _ => None,
    }
}

/// Match `d.get(k)` / `d.get(k, default)` starting at `pc` (zero Dict/Str key clones).
fn try_dict_get(proto: &Proto, targets: &[u32], pc: usize) -> Option<DictGetPlan> {
    let code = &proto.code;
    let Op::PlaceGet(recv, p_dict_idx) = *code.get(pc)? else {
        return None;
    };
    let p_dict = &proto.places[p_dict_idx as usize];
    if !p_dict.parts.is_empty() || p_dict.guard.is_some() {
        return None;
    }
    if !p_dict.global && r16(p_dict.root).is_none() {
        return None;
    }
    let mut cur = pc + 1;
    let (key_src, k1, k1_len, k1_tmp) = match_binding_load(code, cur)?;
    cur += k1_len;
    let (default_src, def_r, def_tmp) = match code.get(cur).copied() {
        Some(Op::Call(_)) => (None, None, None),
        Some(Op::Const(r, k))
            if matches!(
                proto.constants.get(k as usize),
                Some(Value::None | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_))
            ) =>
        {
            cur += 1;
            (Some(RhsSource::Const(k)), Some(r), Some(r))
        }
        Some(Op::GlobalGet(r, g)) => {
            cur += 1;
            (Some(RhsSource::Global(g)), Some(r), Some(r))
        }
        Some(Op::Check(s)) => {
            let s16 = r16(s)?;
            match code.get(cur + 1).copied() {
                Some(Op::Move(r, s2)) if s2 == s => {
                    cur += 2;
                    (Some(RhsSource::Local(s16)), Some(r), Some(r))
                }
                _ => {
                    cur += 1;
                    (Some(RhsSource::Local(s16)), Some(s), None)
                }
            }
        }
        _ => return None,
    };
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
    match (def_r, &c.args[..]) {
        (None, [(a0, false)]) if *a0 == k1 => {}
        (Some(dr), [(a0, false), (a1, false)]) if *a0 == k1 && *a1 == dr => {}
        _ => return None,
    }
    let dst16 = r16(c.dst)?;
    cur += 1;
    if !matches!(code.get(cur), Some(Op::PlaceSet(p2, r2)) if *p2 == p_dict_idx && *r2 == recv) {
        return None;
    }
    cur += 1;
    while let Some(Op::Clear(s, e)) = code.get(cur).copied() {
        if e == s + 1 && (s == recv || s == k1 || def_r == Some(s)) {
            cur += 1;
        } else {
            break;
        }
    }
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    for r in [Some(recv), k1_tmp, def_tmp].into_iter().flatten() {
        if r != c.dst && !is_dead(proto, cur, r) {
            return None;
        }
    }
    let (key_slot, key_global) = match key_src {
        BindingSrc::Global(g) => (g, true),
        BindingSrc::Local(l) => (l as u32, false),
    };
    Some(DictGetPlan {
        dst: dst16,
        dict_slot: p_dict.root,
        dict_global: p_dict.global,
        key_slot,
        key_global,
        default: default_src,
        skip: skip as u8,
    })
}

/// Match `d[k] = d.get(k, default) op rhs` starting at `pc`.
fn try_dict_accum(proto: &Proto, targets: &[u32], pc: usize) -> Option<DictAccumPlan> {
    let code = &proto.code;
    let Op::PlaceGet(recv, p_dict_idx) = *code.get(pc)? else {
        return None;
    };
    let p_dict = &proto.places[p_dict_idx as usize];
    if !p_dict.parts.is_empty() || p_dict.guard.is_some() {
        return None;
    }
    if !p_dict.global && r16(p_dict.root).is_none() {
        return None;
    }
    let mut cur = pc + 1;
    let (key_src, k1, k1_len, k1_tmp) = match_binding_load(code, cur)?;
    cur += k1_len;
    let Op::Const(def_r, default_k) = *code.get(cur)? else {
        return None;
    };
    if !matches!(proto.constants.get(default_k as usize), Some(Value::Int(_) | Value::Float(_))) {
        return None;
    }
    cur += 1;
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
    if !matches!(code.get(cur), Some(Op::PlaceSet(p2, r2)) if *p2 == p_dict_idx && *r2 == recv) {
        return None;
    }
    cur += 1;
    while let Some(Op::Clear(s, e)) = code.get(cur).copied() {
        if e == s + 1 && (s == recv || s == k1) {
            cur += 1;
        } else {
            break;
        }
    }
    let (rhs_src, rhs_r, rhs_tmp) = match *code.get(cur)? {
        Op::Const(r, k) if matches!(proto.constants.get(k as usize), Some(Value::Int(_) | Value::Float(_))) => {
            cur += 1;
            (RhsSource::Const(k), r, Some(r))
        }
        Op::GlobalGet(r, g) => {
            cur += 1;
            (RhsSource::Global(g), r, Some(r))
        }
        Op::Check(s) => {
            let s16 = r16(s)?;
            match code.get(cur + 1).copied() {
                Some(Op::Move(r, s2)) if s2 == s => {
                    cur += 2;
                    (RhsSource::Local(s16), r, Some(r))
                }
                _ => {
                    cur += 1;
                    (RhsSource::Local(s16), s, None)
                }
            }
        }
        _ => return None,
    };
    let Op::Binary(bin_op, sum_r, lhs, rhs) = *code.get(cur)? else {
        return None;
    };
    if !matches!(bin_op, Binary::Add | Binary::Sub | Binary::Mul) || lhs != g_dst || rhs != rhs_r {
        return None;
    }
    cur += 1;
    let (key_src2, k2, k2_len, k2_tmp) = match_binding_load(code, cur)?;
    if key_src2 != key_src {
        return None;
    }
    cur += k2_len;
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
    for r in [Some(recv), k1_tmp, Some(def_r), Some(g_dst), rhs_tmp, Some(sum_r), k2_tmp]
        .into_iter()
        .flatten()
    {
        if !is_dead(proto, cur, r) {
            return None;
        }
    }
    let (key_slot, key_global) = match key_src {
        BindingSrc::Global(g) => (g, true),
        BindingSrc::Local(l) => (l as u32, false),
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

/// Match `Call(range(...)); [Clear*]; Iter(it, x)` and optionally the immediately following
/// `Next(item, it, exit); GlobalSet(g, item) | Move(l, item)`.
fn try_for_range(
    proto: &Proto,
    targets: &[u32],
    pc: usize,
) -> Option<(ForRangePlan, Option<(usize, ExecOp)>)> {
    let code = &proto.code;
    let Op::Call(call_idx) = *code.get(pc)? else {
        return None;
    };
    let c = &proto.calls[call_idx as usize];
    if !c.kwargs.is_empty() || c.args.is_empty() || c.args.len() > 3 {
        return None;
    }
    let Callee::Builtin(name) = &c.callee else {
        return None;
    };
    if name != "range" {
        return None;
    }
    let mut args = [0u16; 3];
    for (i, &(r, spread)) in c.args.iter().enumerate() {
        if spread {
            return None;
        }
        args[i] = r16(r)?;
    }
    let x = c.dst;
    let mut cur = pc + 1;
    // Allow compiler-emitted `Clear(arg, arg+1)` for range arguments between `Call` and `Iter`.
    while let Some(Op::Clear(s, e)) = code.get(cur).copied() {
        if e == s + 1 && c.args.iter().any(|(r, _)| *r == s) {
            cur += 1;
        } else {
            break;
        }
    }
    let Op::Iter(it, x2) = *code.get(cur)? else {
        return None;
    };
    if x2 != x {
        return None;
    }
    let iter_reg = r16(it)?;
    cur += 1;
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, cur, x) {
        return None;
    }
    // Check if immediately followed by `Next(item, it, exit); GlobalSet/Move`.
    let next_fused = if let Some(Op::Next(tmp, it2, exit)) = code.get(cur).copied() {
        if it2 == it
            && no_internal_jumps(targets, cur, 2)
            && is_dead(proto, cur + 2, tmp)
            && is_dead(proto, exit as usize, tmp)
        {
            match code.get(cur + 1).copied() {
                Some(Op::GlobalSet(g, s)) if s == tmp => {
                    Some((cur, ExecOp::ForRangeNextGlobal(g, iter_reg, exit)))
                }
                Some(Op::Move(d, s)) if s == tmp && d != tmp => {
                    r16(d).map(|d16| (cur, ExecOp::ForRangeNextLocal(d16, iter_reg, exit)))
                }
                _ => None,
            }
        } else {
            None
        }
    } else {
        None
    };
    Some((
        ForRangePlan {
            args,
            nargs: c.args.len() as u8,
            iter_reg,
            skip: skip as u8,
        },
        next_fused,
    ))
}

/// Match `PlaceGet(recv, p); Call(append(arg)); PlaceSet(p, recv); [Clear(recv)]` (zero Rc clone!).
fn try_append_from_place(proto: &Proto, targets: &[u32], pc: usize) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    let Op::PlaceGet(recv, p_idx) = *code.get(pc)? else {
        return None;
    };
    let Op::Call(call_idx) = *code.get(pc + 1)? else {
        return None;
    };
    let c = &proto.calls[call_idx as usize];
    let Callee::Method { receiver, name } = &c.callee else {
        return None;
    };
    if *receiver != recv || name != "append" || !c.kwargs.is_empty() {
        return None;
    }
    let [(arg_r, false)] = c.args[..] else {
        return None;
    };
    let Op::PlaceSet(p2, r2) = *code.get(pc + 2)? else {
        return None;
    };
    if p2 != p_idx || r2 != recv {
        return None;
    }
    let p = &proto.places[p_idx as usize];
    if !p.parts.is_empty() {
        return None;
    }
    let guard_kind = list_append_guard(proto, p.guard)?;
    let mut cur = pc + 3;
    if matches!(code.get(cur), Some(Op::Clear(s, e)) if *s == recv && *e == recv + 1) {
        cur += 1;
    }
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, cur, recv) {
        return None;
    }
    let arg16 = r16(arg_r)?;
    let dst16 = r16(c.dst)?;
    let op = if p.global {
        ExecOp::AppendGlobal(p.root, u16::MAX, arg16, dst16, guard_kind, skip as u8)
    } else {
        ExecOp::AppendLocal(r16(p.root)?, u16::MAX, arg16, dst16, guard_kind, skip as u8)
    };
    Some((op, skip))
}

/// Match `Call(append(arg)); PlaceSet(p, recv); [Clear(recv)]` when `arg` was computed after `PlaceGet`.
fn try_append_call(proto: &Proto, targets: &[u32], pc: usize) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    let Op::Call(call_idx) = *code.get(pc)? else {
        return None;
    };
    let c = &proto.calls[call_idx as usize];
    let Callee::Method { receiver, name } = &c.callee else {
        return None;
    };
    if name != "append" || !c.kwargs.is_empty() {
        return None;
    }
    let [(arg_r, false)] = c.args[..] else {
        return None;
    };
    let Op::PlaceSet(p_idx, r2) = *code.get(pc + 1)? else {
        return None;
    };
    if r2 != *receiver {
        return None;
    }
    let p = &proto.places[p_idx as usize];
    if !p.parts.is_empty() {
        return None;
    }
    let guard_kind = list_append_guard(proto, p.guard)?;
    let mut cur = pc + 2;
    if matches!(code.get(cur), Some(Op::Clear(s, e)) if *s == *receiver && *e == *receiver + 1) {
        cur += 1;
    }
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, cur, *receiver) {
        return None;
    }
    let recv16 = r16(*receiver)?;
    if recv16 == u16::MAX {
        return None;
    }
    let arg16 = r16(arg_r)?;
    let dst16 = r16(c.dst)?;
    let op = if p.global {
        ExecOp::AppendGlobal(p.root, recv16, arg16, dst16, guard_kind, skip as u8)
    } else {
        ExecOp::AppendLocal(r16(p.root)?, recv16, arg16, dst16, guard_kind, skip as u8)
    };
    Some((op, skip))
}

/// Match `x += const_int` / `x -= const_int` (unguarded binding with empty parts).
fn try_inc_const(proto: &Proto, targets: &[u32], pc: usize) -> Option<(ExecOp, usize)> {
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
    if !is_dead(proto, after, a) || !is_dead(proto, after, b) || !is_dead(proto, after, r) {
        return None;
    }
    let op = if place.global {
        ExecOp::IncGlobalConst(place.root, delta, skip as u8)
    } else {
        ExecOp::IncLocalConst(r16(place.root)?, delta, skip as u8)
    };
    Some((op, skip))
}

/// Resolve a `Branch(r, want, target)` (possibly threading through `BoolOp`'s join `Branch`).
/// Returns `(final_target, threaded_join_opt)`.
fn resolve_branch_target(
    proto: &Proto,
    pc: usize,
    after: usize,
    r: Reg,
    want: bool,
    target: u32,
) -> Option<(u32, Option<usize>)> {
    if is_dead(proto, after, r) && is_dead(proto, target as usize, r) {
        return Some((target, None));
    }
    // Thread through BoolOp's join: `Branch(r, want, join)` where `code[join] == Branch(r, w2, t2)`.
    let join = target as usize;
    if join > pc {
        if let Some(Op::Branch(r2, w2, t2)) = proto.code.get(join).copied() {
            if r2 == r {
                let threaded = if w2 == want { t2 as usize } else { join + 1 };
                // Never turn a forward jump into a backward jump (keeps fuel ticks identical).
                if threaded > pc && is_dead(proto, after, r) && is_dead(proto, threaded, r) {
                    return Some((threaded as u32, Some(join)));
                }
            }
        }
    }
    None
}

/// Apply target count adjustment after threading a branch away from `join` to `final_target`.
#[inline]
fn record_threaded_branch(targets: &mut [u32], threaded_join: Option<usize>, final_target: u32) {
    if let Some(join) = threaded_join {
        if join < targets.len() {
            targets[join] = targets[join].saturating_sub(1);
        }
        let ft = final_target as usize;
        if ft < targets.len() {
            targets[ft] = targets[ft].saturating_add(1);
        }
    }
}

/// Try extending a dict-const index `d = obj["key"]` (ending at `cur`) into
/// `ExecOp::IndexConstCmpBranch` (`obj["key"] op const -> branch`).
fn try_extend_index_cmp_branch(
    proto: &Proto,
    targets: &mut [u32],
    pc: usize,
    cur: usize,
    obj_slot: u32,
    obj_global: bool,
    key_k: u32,
    idx_dst: Reg,
    extra_temps: &[Reg],
) -> Option<(IndexCmpPlan, usize)> {
    let code = &proto.code;
    let Op::Const(c, cmp_k) = *code.get(cur)? else {
        return None;
    };
    if !matches!(
        proto.constants.get(cmp_k as usize),
        Some(Value::Int(_) | Value::Float(_) | Value::Str(_))
    ) {
        return None;
    }
    let Op::Compare(cmp, cd, a, b) = *code.get(cur + 1)? else {
        return None;
    };
    if !matches!(
        cmp,
        Compare::Eq | Compare::Ne | Compare::Lt | Compare::Le | Compare::Gt | Compare::Ge
    ) {
        return None;
    }
    let norm_cmp = if a == idx_dst && b == c {
        cmp
    } else if b == idx_dst && a == c {
        cmp.flip()?
    } else {
        return None;
    };
    let mut end = cur + 2;
    let (cond_r, bool_tmp) = match code.get(end).copied() {
        Some(Op::Bool(r, d2)) if d2 == cd => {
            end += 1;
            (r, Some(cd))
        }
        _ => (cd, None),
    };
    let Op::Branch(br_r, want, target) = *code.get(end)? else {
        return None;
    };
    if br_r != cond_r {
        return None;
    }
    let after = end + 1;
    let skip = after - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    for &t in extra_temps {
        if !is_dead(proto, after, t) {
            return None;
        }
    }
    if !is_dead(proto, after, idx_dst) || !is_dead(proto, after, c) {
        return None;
    }
    if let Some(d_tmp) = bool_tmp {
        if d_tmp != cond_r && !is_dead(proto, after, d_tmp) {
            return None;
        }
    }
    let (final_target, threaded_join) =
        resolve_branch_target(proto, pc, after, cond_r, want, target)?;
    // Verify temps are also dead on the taken branch edge.
    for &t in extra_temps {
        if !is_dead(proto, final_target as usize, t) {
            return None;
        }
    }
    if !is_dead(proto, final_target as usize, idx_dst) || !is_dead(proto, final_target as usize, c) {
        return None;
    }
    record_threaded_branch(targets, threaded_join, final_target);
    Some((
        IndexCmpPlan {
            obj_slot,
            obj_global,
            key_k,
            cmp: norm_cmp,
            cmp_k,
            target: final_target,
            want,
            skip: skip as u8,
        },
        skip,
    ))
}

/// Match `row["status"] != "paid"`, `int(row["qty"])`, `float(row["price"])`, `row["region"]`.
fn try_index_global_const(
    proto: &Proto,
    targets: &mut [u32],
    index_cmps: &mut Vec<IndexCmpPlan>,
    pc: usize,
) -> Option<(ExecOp, usize)> {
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
    // 1. Try fusing directly with `op const -> branch` (zero clone!).
    if let Some((plan, skip)) =
        try_extend_index_cmp_branch(proto, targets, pc, cur, g, true, k, d, &[a, i])
    {
        let idx = index_cmps.len() as u32;
        index_cmps.push(plan);
        return Some((ExecOp::IndexConstCmpBranch(idx), skip));
    }
    // 2. Try fusing with a 1-arg pure scalar builtin call (`int(row["qty"])`).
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
                            && is_dead(proto, end, a)
                            && is_dead(proto, end, i)
                            && (d == c.dst || is_dead(proto, end, d))
                        {
                            if let Some(dst16) = r16(c.dst) {
                                return Some((
                                    ExecOp::IndexGlobalConstScalar(dst16, g, k, builtin, skip as u8),
                                    skip,
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    // 3. Plain shape-cached global dict index.
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, cur, a) || !is_dead(proto, cur, i) {
        return None;
    }
    Some((ExecOp::IndexGlobalConst(r16(d)?, g, k, skip as u8), skip))
}

/// Match `row["status"] != "paid"`, `int(row["qty"])`, `row["region"]` when `row` is a local.
fn try_index_local_const(
    proto: &Proto,
    targets: &mut [u32],
    index_cmps: &mut Vec<IndexCmpPlan>,
    pc: usize,
) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    // Case 1: Check(s); Move(a, s); Const(i, k); Index(d, a, i); [Clear(a, a+1)]
    // Case 2: Check(s); Const(i, k); Index(d, s, i)
    let Op::Check(s) = *code.get(pc)? else {
        return None;
    };
    let s16 = r16(s)?;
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
    let extra: &[Reg] = match moved_tmp {
        Some(a) => &[a, i],
        None => &[i],
    };
    // 1. Try fusing directly with `op const -> branch` (zero clone!).
    if let Some((plan, skip)) =
        try_extend_index_cmp_branch(proto, targets, pc, cur, s, false, k, d, extra)
    {
        let idx = index_cmps.len() as u32;
        index_cmps.push(plan);
        return Some((ExecOp::IndexConstCmpBranch(idx), skip));
    }
    // 2. Try fusing with a 1-arg pure scalar builtin call (`int(row["qty"])`).
    if let Some(Op::Call(call_idx)) = code.get(cur).copied() {
        let c = &proto.calls[call_idx as usize];
        if c.kwargs.is_empty() {
            if let (Callee::Builtin(name), [(arg_r, false)]) = (&c.callee, &c.args[..]) {
                if *arg_r == d {
                    if let Some(builtin) = resolve_scalar_builtin(name) {
                        let mut end = cur + 1;
                        if matches!(code.get(end), Some(Op::Clear(cs, ce)) if *cs == d && *ce == d + 1) {
                            end += 1;
                        }
                        let skip = end - pc;
                        if skip <= u8::MAX as usize
                            && no_internal_jumps(targets, pc, skip)
                            && is_dead(proto, end, i)
                            && moved_tmp.is_none_or(|a| is_dead(proto, end, a))
                            && (d == c.dst || is_dead(proto, end, d))
                        {
                            if let Some(dst16) = r16(c.dst) {
                                return Some((
                                    ExecOp::IndexLocalConstScalar(dst16, s16, k, builtin, skip as u8),
                                    skip,
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    // 3. Plain shape-cached local dict index.
    let skip = cur - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if !is_dead(proto, cur, i) {
        return None;
    }
    if let Some(a) = moved_tmp {
        if !is_dead(proto, cur, a) {
            return None;
        }
    }
    Some((ExecOp::IndexLocalConst(r16(d)?, s16, k, skip as u8), skip))
}

/// Match borrowing list integer indexing (`xs[i]` without cloning `Rc<List>`):
/// - Global list + global index: `GlobalGet(a, g); GlobalGet(i, ig); Index(d, a, i); [Clear(a)]`
/// - Global list + local index:  `GlobalGet(a, g); Check(li); [Move(i, li)]; Index(d, a, i/li); [Clear(a)]`
/// - Local list  + local index:  `Check(l); [Move(a, l)]; Check(li); [Move(i, li)]; Index(d, a/l, i/li); [Clear(a)]`
/// - Local list  + param index:  `Check(l); [Move(a, l)]; Index(d, a/l, i); [Clear(a)]`
fn try_index_int(proto: &Proto, targets: &[u32], pc: usize) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    let (obj_src, obj_reg, obj_len, obj_tmp) = match_binding_load(code, pc)?;
    let mut cur = pc + obj_len;

    // Case 1: index is loaded via GlobalGet or Check [+ Move].
    if let Some((idx_src, idx_reg, idx_len, idx_tmp)) = match_binding_load(code, cur) {
        let after_idx = cur + idx_len;
        if let Some(Op::Index(d, o2, i2)) = code.get(after_idx).copied() {
            if o2 == obj_reg && i2 == idx_reg {
                let mut end = after_idx + 1;
                if let Some(a) = obj_tmp {
                    if matches!(code.get(end), Some(Op::Clear(s, e)) if *s == a && *e == a + 1) {
                        end += 1;
                    }
                }
                let skip = end - pc;
                if skip <= u8::MAX as usize
                    && no_internal_jumps(targets, pc, skip)
                    && obj_tmp.is_none_or(|t| is_dead(proto, end, t))
                    && idx_tmp.is_none_or(|t| is_dead(proto, end, t))
                {
                    let d16 = r16(d)?;
                    match (obj_src, idx_src) {
                        (BindingSrc::Global(g), BindingSrc::Global(ig)) => {
                            return Some((ExecOp::IndexGlobalIntGlobal(d16, g, ig, skip as u8), skip));
                        }
                        (BindingSrc::Global(g), BindingSrc::Local(li)) => {
                            return Some((ExecOp::IndexGlobalInt(d16, g, li, skip as u8), skip));
                        }
                        (BindingSrc::Local(l), BindingSrc::Local(li)) => {
                            return Some((ExecOp::IndexLocalInt(d16, l, li, skip as u8), skip));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // Case 2: index is already in a live register (e.g., param `i` in `x[i]`).
    if let Some(Op::Index(d, o2, idx_reg)) = code.get(cur).copied() {
        if o2 == obj_reg && idx_reg != obj_reg {
            cur += 1;
            if let Some(a) = obj_tmp {
                if matches!(code.get(cur), Some(Op::Clear(s, e)) if *s == a && *e == a + 1) {
                    cur += 1;
                }
            }
            let skip = cur - pc;
            if skip <= u8::MAX as usize
                && no_internal_jumps(targets, pc, skip)
                && obj_tmp.is_none_or(|t| is_dead(proto, cur, t))
            {
                let d16 = r16(d)?;
                let i16 = r16(idx_reg)?;
                return match obj_src {
                    BindingSrc::Global(g) => Some((ExecOp::IndexGlobalInt(d16, g, i16, skip as u8), skip)),
                    BindingSrc::Local(l) => Some((ExecOp::IndexLocalInt(d16, l, i16, skip as u8), skip)),
                };
            }
        }
    }
    None
}

/// Match `Check(li); [Move(i, li)]; PlaceSet(p, val_r)` OR `GlobalGet(i, ig); PlaceSet(p, val_r)`
/// where `p` is an unguarded `obj[i] = val` (list or dict).
fn try_store_index_int(proto: &Proto, targets: &[u32], pc: usize) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    if let Op::GlobalGet(i, ig) = *code.get(pc)? {
        let Op::PlaceSet(p_idx, val_r) = *code.get(pc + 1)? else {
            return None;
        };
        let p = &proto.places[p_idx as usize];
        if !p.global
            || p.guard.is_some()
            || !matches!(p.parts[..], [Segment::Item(kr)] if kr == i)
        {
            return None;
        }
        let after = pc + 2;
        if !no_internal_jumps(targets, pc, 2) || !is_dead(proto, after, i) {
            return None;
        }
        return Some((
            ExecOp::StoreIndexGlobalGlobal(p.root, ig, r16(val_r)?, 2),
            2,
        ));
    }
    let Op::Check(li) = *code.get(pc)? else {
        return None;
    };
    let li16 = r16(li)?;
    let (idx_r, moved_tmp, cur) = match code.get(pc + 1).copied() {
        Some(Op::Move(i, li2)) if li2 == li => (i, Some(i), pc + 2),
        _ => (li, None, pc + 1),
    };
    let Op::PlaceSet(p_idx, val_r) = *code.get(cur)? else {
        return None;
    };
    let p = &proto.places[p_idx as usize];
    if p.guard.is_some() || !matches!(p.parts[..], [Segment::Item(kr)] if kr == idx_r) {
        return None;
    }
    let after = cur + 1;
    let skip = after - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    if let Some(m) = moved_tmp {
        if !is_dead(proto, after, m) {
            return None;
        }
    }
    let v16 = r16(val_r)?;
    let op = if p.global {
        ExecOp::StoreIndexGlobalInt(p.root, li16, v16, skip as u8)
    } else {
        ExecOp::StoreIndexLocalInt(r16(p.root)?, li16, v16, skip as u8)
    };
    Some((op, skip))
}

/// Match `[GlobalGet(a, g) | Check(l) [+ Move(a, l)]]; Const(c, k); Compare(cmp, d, a, c); [Bool(r, d)]; Branch(r/d, want, target)`.
fn try_compare_const_branch(
    proto: &Proto,
    targets: &mut [u32],
    pc: usize,
) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    let (binding_src, mut cur, lhs_expected, binding_tmp) = match *code.get(pc)? {
        Op::GlobalGet(a, g) => (Some(BindingSrc::Global(g)), pc + 1, Some(a), Some(a)),
        Op::Check(l) => {
            let l16 = r16(l)?;
            match code.get(pc + 1).copied() {
                Some(Op::Move(a, l2)) if l2 == l => {
                    (Some(BindingSrc::Local(l16)), pc + 2, Some(a), Some(a))
                }
                _ => (Some(BindingSrc::Local(l16)), pc + 1, Some(l), None),
            }
        }
        Op::Const(..) => (None, pc, None, None),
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
    if !is_dead(proto, after, c) {
        return None;
    }
    if let Some(a_tmp) = binding_tmp {
        if !is_dead(proto, after, a_tmp) {
            return None;
        }
    }
    if let Some(d_tmp) = bool_tmp {
        if d_tmp != cond_r && !is_dead(proto, after, d_tmp) {
            return None;
        }
    }
    let (final_target, threaded_join) =
        resolve_branch_target(proto, pc, after, cond_r, want, target)?;
    if !is_dead(proto, final_target as usize, c) {
        return None;
    }
    if let Some(a_tmp) = binding_tmp {
        if !is_dead(proto, final_target as usize, a_tmp) {
            return None;
        }
    }
    record_threaded_branch(targets, threaded_join, final_target);
    let op = match binding_src {
        Some(BindingSrc::Global(g)) => {
            ExecOp::CompareGlobalConstBranch(norm_cmp, g, k, final_target, want, skip as u8)
        }
        Some(BindingSrc::Local(l)) => {
            ExecOp::CompareLocalConstBranch(norm_cmp, l, k, final_target, want, skip as u8)
        }
        None => ExecOp::CompareConstBranch(norm_cmp, r16(reg)?, k, final_target, want, skip as u8),
    };
    Some((op, skip))
}

/// Match `Next(tmp, it, exit); GlobalSet(g, tmp)` or `Next(tmp, it, exit); Move(local, tmp)`.
fn try_next_store(proto: &Proto, targets: &[u32], pc: usize) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    let Op::Next(tmp, it, exit) = *code.get(pc)? else {
        return None;
    };
    if !no_internal_jumps(targets, pc, 2) {
        return None;
    }
    let after = pc + 2;
    if !is_dead(proto, after, tmp) || !is_dead(proto, exit as usize, tmp) {
        return None;
    }
    let it16 = r16(it)?;
    match *code.get(pc + 1)? {
        Op::GlobalSet(g, s) if s == tmp => Some((ExecOp::NextGlobal(g, it16, exit), 2)),
        Op::Move(d, s) if s == tmp && d != tmp => {
            Some((ExecOp::NextLocal(r16(d)?, it16, exit), 2))
        }
        _ => None,
    }
}

/// Match `Binary(Add, d, a, b)` followed directly by storing `d` back into a plain global/local
/// when both `a` and `d` are dead after the store and no jump targets `pc + 1`.
/// Called dynamically from `Adaptive::binary` once `(Str, Str)` is observed.
pub(crate) fn try_str_append_at(
    proto: &Proto,
    pc: usize,
    d: Reg16,
    a: Reg16,
    b: Reg16,
) -> Option<ExecOp> {
    if a == b {
        return None;
    }
    let next = *proto.code.get(pc + 1)?;
    let targets = jump_target_counts(&proto.code);
    if !no_internal_jumps(&targets, pc, 2) {
        return None;
    }
    let after = pc + 2;
    if !is_dead(proto, after, d as Reg) || !is_dead(proto, after, a as Reg) {
        return None;
    }
    match next {
        Op::GlobalSet(g, s) if s == d as Reg => Some(ExecOp::StrAddStoreGlobal(g, a, b)),
        Op::Move(loc, s) if s == d as Reg && loc != a as Reg => {
            Some(ExecOp::StrAddStoreLocal(r16(loc)?, a, b))
        }
        Op::PlaceSet(pi, s) if s == d as Reg => {
            let p = &proto.places[pi as usize];
            if !p.parts.is_empty() || p.guard.is_some() {
                return None;
            }
            if p.global {
                Some(ExecOp::StrAddStoreGlobal(p.root, a, b))
            } else if p.root != a as Reg {
                Some(ExecOp::StrAddStoreLocal(r16(p.root)?, a, b))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Match `Call(abs, [x]) -> tmp; [Clear*]; Call(max, [tmp]) -> dst` when `tmp` is dead after
/// `max`, enabling zero-allocation single-pass `Tensor::abs_max_scalar` on tensor inputs.
fn try_tensor_abs_max(proto: &Proto, targets: &[u32], pc: usize) -> Option<(ExecOp, usize)> {
    let Op::Call(c1_idx) = *proto.code.get(pc)? else {
        return None;
    };
    let c1 = &proto.calls[c1_idx as usize];
    if !c1.kwargs.is_empty() {
        return None;
    }
    let (Callee::Builtin(n1), [(x_reg, false)]) = (&c1.callee, &c1.args[..]) else {
        return None;
    };
    if n1 != "abs" {
        return None;
    }
    let tmp = c1.dst;
    let mut cur = pc + 1;
    while matches!(proto.code.get(cur), Some(Op::Clear(..))) {
        cur += 1;
    }
    let Op::Call(c2_idx) = *proto.code.get(cur)? else {
        return None;
    };
    let c2 = &proto.calls[c2_idx as usize];
    if !c2.kwargs.is_empty() {
        return None;
    }
    let (Callee::Builtin(n2), [(arg2, false)]) = (&c2.callee, &c2.args[..]) else {
        return None;
    };
    if n2 != "max" || *arg2 != tmp {
        return None;
    }
    let skip = (cur + 1) - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    let after = pc + skip;
    if tmp != c2.dst && !is_dead(proto, after, tmp) {
        return None;
    }
    let clear_x = *x_reg != c2.dst && is_dead(proto, after, *x_reg);
    Some((
        ExecOp::TensorAbsMax(r16(c2.dst)?, r16(*x_reg)?, skip as u8, clear_x),
        skip,
    ))
}

/// Match constant small tuple literal `List(r); (Const(t_i, k_i); Append(r, t_i)){1..=8}; Tuple(r)`
/// (e.g. `.reshape((64, 64))`) and cache the immutable `Value::Tuple` in `Adaptive`.
fn try_const_tuple(
    proto: &Proto,
    targets: &[u32],
    const_tuples: &mut Vec<Value>,
    pc: usize,
) -> Option<(ExecOp, usize)> {
    let code = &proto.code;
    let Op::List(r) = *code.get(pc)? else {
        return None;
    };
    let r16_dst = r16(r)?;
    let mut cur = pc + 1;
    let mut elems = Vec::new();
    let mut temps = Vec::new();
    while elems.len() < 8 {
        match (code.get(cur).copied(), code.get(cur + 1).copied()) {
            (Some(Op::Const(t, k)), Some(Op::Append(list_r, t2))) if list_r == r && t2 == t && t != r => {
                let v = proto.constants.get(k as usize)?;
                if !matches!(
                    v,
                    Value::None | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_)
                ) {
                    return None;
                }
                elems.push(v.clone());
                temps.push(t);
                cur += 2;
            }
            _ => break,
        }
    }
    if elems.is_empty() || !matches!(code.get(cur), Some(Op::Tuple(r2)) if *r2 == r) {
        return None;
    }
    let after = cur + 1;
    let skip = after - pc;
    if skip > u8::MAX as usize || !no_internal_jumps(targets, pc, skip) {
        return None;
    }
    for &t in &temps {
        if !is_dead(proto, after, t) {
            return None;
        }
    }
    let idx = const_tuples.len() as u32;
    const_tuples.push(Value::tuple(elems));
    Some((ExecOp::ConstTuple(r16_dst, idx, skip as u8), skip))
}

/// Match a standalone 1-arg pure scalar builtin `Call(i)`.
fn try_call_scalar1(proto: &Proto, pc: usize) -> Option<ExecOp> {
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
    Some(ExecOp::CallScalar1(r16(c.dst)?, r16(*arg_r)?, id))
}

/// Run the fixed-length superinstruction peephole pass over `proto`, installing fused 16-byte
/// `ExecOp`s into `code`, side-table plans, and per-PC dead-operand bits.
#[allow(clippy::too_many_arguments)]
pub(crate) fn optimize(
    proto: &Proto,
    code: &mut [std::cell::Cell<ExecOp>],
    accums: &mut Vec<DictAccumPlan>,
    dict_gets: &mut Vec<DictGetPlan>,
    index_cmps: &mut Vec<IndexCmpPlan>,
    ranges: &mut Vec<ForRangePlan>,
    const_tuples: &mut Vec<Value>,
    dead_bits: &mut [u8],
) {
    if proto.code.is_empty() {
        return;
    }
    let mut targets = jump_target_counts(&proto.code);
    let mut pc = 0usize;
    let len = proto.code.len();
    while pc < len {
        if let Some(plan) = try_dict_accum(proto, &targets, pc) {
            let idx = accums.len() as u32;
            let skip = plan.skip as usize;
            accums.push(plan);
            code[pc].set(ExecOp::DictAccum(idx));
            pc += skip;
            continue;
        }
        if let Some(plan) = try_dict_get(proto, &targets, pc) {
            let idx = dict_gets.len() as u32;
            let skip = plan.skip as usize;
            dict_gets.push(plan);
            code[pc].set(ExecOp::DictGet(idx));
            pc += skip;
            continue;
        }
        if let Some((plan, next_fused)) = try_for_range(proto, &targets, pc) {
            let idx = ranges.len() as u32;
            let skip = plan.skip as usize;
            ranges.push(plan);
            code[pc].set(ExecOp::ForRangeInit(idx));
            if let Some((next_pc, next_op)) = next_fused {
                code[next_pc].set(next_op);
                pc = next_pc + 2;
            } else {
                pc += skip;
            }
            continue;
        }
        if let Some((op, skip)) = try_append_from_place(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_append_call(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_inc_const(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_index_global_const(proto, &mut targets, index_cmps, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_index_local_const(proto, &mut targets, index_cmps, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_index_int(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_store_index_int(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_compare_const_branch(proto, &mut targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_next_store(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_tensor_abs_max(proto, &targets, pc) {
            code[pc].set(op);
            pc += skip;
            continue;
        }
        if let Some((op, skip)) = try_const_tuple(proto, &targets, const_tuples, pc) {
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
    // Compute exact dead-operand bits for Binary and Method Call sites so the VM can move
    // consumed unnamed temporaries in-place (e.g. `.astype(f64).reshape(...)*0.001`).
    for (site, &op) in proto.code.iter().enumerate() {
        let mut bits = 0u8;
        match op {
            Op::Binary(_, _, a, b) if a != b => {
                if is_dead(proto, site + 1, a) {
                    bits |= DEAD_A;
                }
                if is_dead(proto, site + 1, b) {
                    bits |= DEAD_B;
                }
            }
            Op::Call(ci) => {
                let c = &proto.calls[ci as usize];
                if let Callee::Method { receiver, .. } = &c.callee {
                    let in_args = c.args.iter().any(|(r, _)| r == receiver)
                        || c.kwargs.iter().any(|(_, r)| r == receiver);
                    if !in_args && is_dead(proto, site + 1, *receiver) {
                        bits |= DEAD_A;
                    }
                }
            }
            _ => {}
        }
        dead_bits[site] = bits;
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
    fn exec_op_is_16_bytes() {
        assert_eq!(std::mem::size_of::<ExecOp>(), 16);
    }

    #[test]
    fn superinstructions_match_unquickened_vm() {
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
        let mut code = vec![
            Op::Const(0, 0),
            Op::GlobalSet(0, 0),
            Op::Dict(0),
            Op::GlobalSet(2, 0),
            Op::Const(0, 1),
            Op::GlobalSet(3, 0),
            Op::GlobalGet(0, 0),
            Op::Iter(1, 0),
            // pc = 8: loop head
            Op::Next(2, 1, 44),
            Op::GlobalSet(1, 2),
            // pc = 10: row["status"] != "paid" -> continue (IndexConstCmpBranch!)
            Op::GlobalGet(3, 1),
            Op::Const(4, 2),
            Op::Index(5, 3, 4),
            Op::Clear(3, 4),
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
            Op::Jump(8),
            // pc = 44: exit
            Op::Clear(0, 17),
            Op::GlobalGet(0, 2),
            Op::Return(0),
        ];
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
        assert_eq!(fast.unwrap(), slow.unwrap());
        let adaptive = p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
        assert!(matches!(adaptive.instruction(8), Op::NextGlobal(..)));
        assert!(matches!(adaptive.instruction(10), Op::IndexConstCmpBranch(..)));
        assert!(matches!(adaptive.instruction(17), Op::IndexGlobalConstScalar(..)));
        assert!(matches!(adaptive.instruction(22), Op::IndexGlobalConst(..)));
        assert!(matches!(adaptive.instruction(27), Op::DictAccum(..)));
        assert!(matches!(adaptive.instruction(38), Op::IncGlobalConst(..)));
    }

    #[test]
    fn boolop_and_fuses_both_branches_and_matches_slow() {
        let shape = DictShape::from_distinct_strs(vec![Str::new("kind"), Str::new("ms")]);
        let mut events = Vec::new();
        for i in 0..30 {
            let kind = if i % 3 == 0 { "click" } else { "view" };
            events.push(Value::Dict(Dict::from_shape_vec(
                shape.clone(),
                vec![Value::str(kind), Value::Int((i * 73) % 1000)],
            )));
        }
        // Globals: 0=events, 1=e, 2=clicks
        let constants = vec![
            Value::list(events),   // 0
            Value::Int(0),         // 1
            Value::str("kind"),    // 2
            Value::str("click"),   // 3
            Value::str("ms"),      // 4
            Value::Int(500),       // 5
            Value::Int(1),         // 6
        ];
        let places = vec![Place {
            guard: None,
            root: 2,
            global: true,
            parts: vec![],
            name: "clicks".into(),
        }];
        let code = vec![
            Op::Const(0, 0),
            Op::GlobalSet(0, 0),
            Op::Const(0, 1),
            Op::GlobalSet(2, 0),
            Op::GlobalGet(0, 0),
            Op::Iter(1, 0),
            // pc = 6: for e in events:
            Op::Next(2, 1, 31),
            Op::GlobalSet(1, 2),
            // pc = 8: e["kind"] == "click" (BoolOp And -> join at pc 24)
            Op::GlobalGet(3, 1),
            Op::Const(4, 2),
            Op::Index(5, 3, 4),
            Op::Clear(3, 4),
            Op::Const(6, 3),
            Op::Compare(Compare::Eq, 7, 5, 6),
            Op::Bool(8, 7),
            Op::Branch(8, false, 24),
            // pc = 16: e["ms"] < 500
            Op::GlobalGet(9, 1),
            Op::Const(10, 4),
            Op::Index(11, 9, 10),
            Op::Clear(9, 10),
            Op::Const(12, 5),
            Op::Compare(Compare::Lt, 13, 11, 12),
            Op::Bool(8, 13),
            // pc = 23 -> wait, join is at 23!
            Op::Branch(8, false, 29),
            // pc = 24: clicks += 1
            Op::PlaceGet(3, 0),
            Op::Const(4, 6),
            Op::Binary(Binary::Add, 5, 3, 4),
            Op::PlaceSet(0, 5),
            // pc = 28: loop latch
            Op::Clear(3, 14),
            Op::Jump(6),
            // pc = 30: exit
            Op::Clear(0, 14),
            Op::GlobalGet(0, 2),
            Op::Return(0),
        ];
        // Fix exact jump targets:
        // 0..=5 (6 ops), 6:Next(exit=30), 7:GlobalSet,
        // 8..=15: 8:GlobalGet, 9:Const, 10:Index, 11:Clear, 12:Const, 13:Compare, 14:Bool, 15:Branch(false, 23)
        // 16..=22: 16:GlobalGet, 17:Const, 18:Index, 19:Clear, 20:Const, 21:Compare, 22:Bool
        // 23: Branch(false, 28)
        // 24..=27: clicks += 1
        // 28: Clear, 29: Jump(6)
        // 30: Clear, 31: GlobalGet, 32: Return
        let mut code = code;
        code[6] = Op::Next(2, 1, 30);
        code[15] = Op::Branch(8, false, 23);
        code[23] = Op::Branch(8, false, 28);
        let p = make_prog(
            Proto {
                name: "boolop_and".into(),
                nregs: 15,
                code,
                constants,
                places,
                ..Proto::default()
            },
            vec!["events".into(), "e".into(), "clicks".into()],
        );
        let (fast, slow) = run_both(&p);
        assert_eq!(fast.unwrap(), slow.unwrap());
        let adaptive = p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
        assert!(matches!(adaptive.instruction(8), Op::IndexConstCmpBranch(..)));
        assert!(matches!(adaptive.instruction(16), Op::IndexConstCmpBranch(..)));
    }

    #[test]
    fn range_list_append_index_store_fuse_and_match_slow() {
        // Build: xs = []; for i in range(50): xs.append(i); total = 0; for i in range(50): total += xs[i]
        // Globals: 0=xs, 1=i, 2=total
        let constants = vec![Value::Int(50), Value::Int(0)];
        let places = vec![
            Place { guard: Some(0), root: 0, global: true, parts: vec![], name: "xs".into() },
            Place { guard: None, root: 2, global: true, parts: vec![], name: "total".into() },
        ];
        let guards = vec![(
            TypeSpec::Apply("list".into(), vec![TypeSpec::Name("int".into())]),
            "list[int]".into(),
        )];
        let calls = vec![
            Call {
                callee: Callee::Builtin("range".into()),
                args: vec![(0, false)],
                kwargs: vec![],
                dst: 1,
            },
            Call {
                callee: Callee::Method { receiver: 4, name: "append".into() },
                args: vec![(5, false)],
                kwargs: vec![],
                dst: 6,
            },
            Call {
                callee: Callee::Builtin("range".into()),
                args: vec![(0, false)],
                kwargs: vec![],
                dst: 1,
            },
        ];
        let code = vec![
            Op::List(0),
            Op::GlobalSet(0, 0),
            Op::Const(0, 0),        // 2: 50
            Op::Call(0),            // 3: range(50) -> ForRangeInit
            Op::Iter(2, 1),         // 4
            Op::Next(3, 2, 13),     // 5: ForRangeNextGlobal
            Op::GlobalSet(1, 3),    // 6
            Op::PlaceGet(4, 0),     // 7
            Op::GlobalGet(5, 1),    // 8
            Op::Call(1),            // 9: AppendGlobal (with list[int] guard!)
            Op::PlaceSet(0, 4),     // 10
            Op::Clear(4, 5),        // 11
            Op::Jump(5),            // 12
            // 13: second loop
            Op::Const(0, 1),        // 13: 0
            Op::GlobalSet(2, 0),    // 14
            Op::Const(0, 0),        // 15: 50
            Op::Call(2),            // 16: ForRangeInit
            Op::Iter(2, 1),         // 17
            Op::Next(3, 2, 28),     // 18: ForRangeNextGlobal
            Op::GlobalSet(1, 3),    // 19
            Op::PlaceGet(4, 1),     // 20: total
            Op::GlobalGet(5, 0),    // 21: xs -> IndexGlobalIntGlobal
            Op::GlobalGet(6, 1),    // 22: i
            Op::Index(7, 5, 6),     // 23
            Op::Clear(5, 6),        // 24
            Op::Binary(Binary::Add, 8, 4, 7), // 25
            Op::PlaceSet(1, 8),     // 26
            Op::Jump(18),           // 27
            Op::GlobalGet(0, 2),    // 28
            Op::Return(0),          // 29
        ];
        let p = make_prog(
            Proto {
                name: "range_list_test".into(),
                nregs: 10,
                code,
                constants,
                places,
                guards,
                calls,
                ..Proto::default()
            },
            vec!["xs".into(), "i".into(), "total".into()],
        );
        let (fast, slow) = run_both(&p);
        assert_eq!(fast.unwrap(), Value::Int(1225));
        assert_eq!(slow.unwrap(), Value::Int(1225));
        let adaptive = p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
        assert!(matches!(adaptive.instruction(3), Op::ForRangeInit(..)));
        assert!(matches!(adaptive.instruction(5), Op::ForRangeNextGlobal(..)));
        assert!(matches!(adaptive.instruction(9), Op::AppendGlobal(..)));
        assert!(matches!(adaptive.instruction(16), Op::ForRangeInit(..)));
        assert!(matches!(adaptive.instruction(18), Op::ForRangeNextGlobal(..)));
        assert!(matches!(adaptive.instruction(21), Op::IndexGlobalIntGlobal(..)));
    }

    #[test]
    fn local_superinstructions_and_mixed_float_match_slow() {
        // Local parity: ForRangeNextLocal, AppendLocal, IndexLocalInt, StoreIndexLocalInt,
        // IndexLocalConstScalar, CompareLocalConstBranch, and FloatMixedMul quickening.
        let shape = DictShape::from_distinct_strs(vec![Str::new("qty"), Str::new("price")]);
        let mut rows = Vec::new();
        for i in 1..=20 {
            rows.push(Value::Dict(Dict::from_shape_vec(
                shape.clone(),
                vec![Value::str(&i.to_string()), Value::str("1.5")],
            )));
        }
        // Locals: 0=rows, 1=row, 2=acc, 3=xs, 4=i
        let constants = vec![
            Value::list(rows),     // 0
            Value::Float(0.0),     // 1
            Value::str("qty"),     // 2
            Value::str("price"),   // 3
            Value::Int(5),         // 4
            Value::Int(20),        // 5
        ];
        let places = vec![
            Place { guard: None, root: 3, global: false, parts: vec![], name: "xs".into() },
            Place { guard: None, root: 3, global: false, parts: vec![Segment::Item(10)], name: "xs[i]".into() },
        ];
        let calls = vec![
            Call { callee: Callee::Builtin("int".into()), args: vec![(8, false)], kwargs: vec![], dst: 9 },
            Call { callee: Callee::Builtin("float".into()), args: vec![(11, false)], kwargs: vec![], dst: 12 },
            Call { callee: Callee::Builtin("range".into()), args: vec![(6, false)], kwargs: vec![], dst: 7 },
            Call { callee: Callee::Method { receiver: 13, name: "append".into() }, args: vec![(4, false)], kwargs: vec![], dst: 14 },
        ];
        let code = vec![
            Op::Const(0, 0),            // 0: rows = [...]
            Op::Const(2, 1),            // 1: acc = 0.0
            Op::List(3),                // 2: xs = []
            // Loop 1: for i in range(20): xs.append(i); xs[i] = xs[i]
            Op::Const(6, 5),            // 3: 20
            Op::Call(2),                // 4: range(20) -> ForRangeInit
            Op::Iter(5, 7),             // 5
            Op::Next(15, 5, 19),        // 6: ForRangeNextLocal(4, 5, 19)
            Op::Move(4, 15),            // 7
            Op::PlaceGet(13, 0),        // 8: AppendLocal (from PlaceGet!)
            Op::Call(3),                // 9
            Op::PlaceSet(0, 13),        // 10
            Op::Clear(13, 14),          // 11
            Op::Check(3),               // 12: xs[i] -> IndexLocalInt
            Op::Move(8, 3),             // 13
            Op::Check(4),               // 14
            Op::Index(9, 8, 4),         // 15
            Op::Clear(8, 9),            // 16
            Op::Check(4),               // 17: StoreIndexLocalInt? (segment uses reg 10)
            Op::Jump(6),                // 18
            // Loop 2: for row in rows: q = int(row["qty"]); if q < 5: continue; acc = acc + q * float(row["price"])
            Op::Iter(5, 0),             // 19
            Op::Next(15, 5, 38),        // 20: NextLocal(1, 5, 38)
            Op::Move(1, 15),            // 21
            Op::Check(1),               // 22: int(row["qty"]) -> IndexLocalConstScalar
            Op::Move(6, 1),             // 23
            Op::Const(7, 2),            // 24
            Op::Index(8, 6, 7),         // 25
            Op::Clear(6, 7),            // 26
            Op::Call(0),                // 27: dst=9 (q)
            Op::Check(9),               // 28: q < 5 -> CompareLocalConstBranch
            Op::Const(10, 4),           // 29
            Op::Compare(Compare::Lt, 11, 9, 10), // 30
            Op::Branch(11, true, 20),   // 31
            Op::Check(1),               // 32: float(row["price"]) -> IndexLocalConstScalar
            Op::Const(10, 3),           // 33
            Op::Index(11, 1, 10),       // 34
            Op::Call(1),                // 35: dst=12 (price)
            Op::Binary(Binary::Mul, 13, 9, 12), // 36: Int * Float -> FloatMixedMul!
            Op::Binary(Binary::Add, 2, 2, 13),  // 37: Float + Float -> FloatAdd
            Op::Jump(20),               // 38 -> fix loop exit!
            Op::Return(2),              // 39
        ];
        let mut code = code;
        code[20] = Op::Next(15, 5, 39);
        // Also test StoreIndexLocalInt on pc 17: replace Check(4) with Check(4)+Move(10,4)+PlaceSet(1,9)
        code.splice(17..18, [Op::Check(4), Op::Move(10, 4), Op::PlaceSet(1, 9)]);
        // Adjust jump targets after +2 shift:
        code[6] = Op::Next(15, 5, 21);
        code[22] = Op::Next(15, 5, 41);
        code[33] = Op::Branch(11, true, 22);
        code[40] = Op::Jump(22);
        let p = make_prog(
            Proto {
                name: "local_fuse_test".into(),
                nregs: 16,
                locals: vec![
                    ("rows".into(), 0),
                    ("row".into(), 1),
                    ("acc".into(), 2),
                    ("xs".into(), 3),
                    ("i".into(), 4),
                    ("q".into(), 9),
                ],
                code,
                constants,
                places,
                calls,
                ..Proto::default()
            },
            vec![],
        );
        let (fast, slow) = run_both(&p);
        assert_eq!(fast.unwrap(), slow.unwrap());
        let adaptive = p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
        assert!(matches!(adaptive.instruction(4), Op::ForRangeInit(..)));
        assert!(matches!(adaptive.instruction(6), Op::ForRangeNextLocal(..)));
        assert!(matches!(adaptive.instruction(8), Op::AppendLocal(..)));
        assert!(matches!(adaptive.instruction(12), Op::IndexLocalInt(..)));
        assert!(matches!(adaptive.instruction(17), Op::StoreIndexLocalInt(..)));
        assert!(matches!(adaptive.instruction(24), Op::IndexLocalConstScalar(..)));
        assert!(matches!(adaptive.instruction(30), Op::CompareLocalConstBranch(..)));
        assert!(matches!(adaptive.instruction(34), Op::IndexLocalConstScalar(..)));
        assert!(matches!(adaptive.instruction(38), Op::FloatMixedMul(..)));
    }

    #[test]
    fn dict_fast_ops_fstring_and_str_join_match_slow() {
        // Globals: 0=d, 1=di, 2=i, 3=k, 4=acc, 5=parts
        let constants = vec![
            Value::Int(40),    // 0: N
            Value::Int(0),     // 1: 0
            Value::str(""),    // 2: ""
            Value::str("k"),   // 3: "k"
            Value::Int(999),   // 4: missing key
            Value::Int(7),     // 5: default
            Value::str(","),   // 6: sep
        ];
        let places = vec![
            Place { guard: None, root: 0, global: true, parts: vec![Segment::Item(7)], name: "d[k]".into() },
            Place { guard: None, root: 1, global: true, parts: vec![Segment::Item(7)], name: "di[i]".into() },
            Place { guard: None, root: 0, global: true, parts: vec![], name: "d".into() },
            Place { guard: None, root: 1, global: true, parts: vec![], name: "di".into() },
            Place { guard: None, root: 5, global: true, parts: vec![], name: "parts".into() },
        ];
        let calls = vec![
            Call { callee: Callee::Builtin("range".into()), args: vec![(0, false)], kwargs: vec![], dst: 1 },
            Call { callee: Callee::Method { receiver: 10, name: "append".into() }, args: vec![(11, false)], kwargs: vec![], dst: 12 },
            Call { callee: Callee::Builtin("range".into()), args: vec![(0, false)], kwargs: vec![], dst: 1 },
            Call { callee: Callee::Method { receiver: 8, name: "get".into() }, args: vec![(9, false), (10, false)], kwargs: vec![], dst: 11 },
            Call { callee: Callee::Method { receiver: 8, name: "get".into() }, args: vec![(9, false), (10, false)], kwargs: vec![], dst: 12 },
            Call { callee: Callee::Method { receiver: 13, name: "join".into() }, args: vec![(14, false)], kwargs: vec![], dst: 15 },
        ];
        let code = vec![
            Op::Dict(0),                  // 0
            Op::GlobalSet(0, 0),          // 1: d = {}
            Op::Dict(0),                  // 2
            Op::GlobalSet(1, 0),          // 3: di = {}
            Op::Const(0, 1),              // 4
            Op::GlobalSet(4, 0),          // 5: acc = 0
            Op::List(0),                  // 6
            Op::GlobalSet(5, 0),          // 7: parts = []
            // Loop 1: for i in range(40): k = f"k{i}"; d[k] = i; di[i] = i; parts.append(k)
            Op::Const(0, 0),              // 8: 40
            Op::Call(0),                  // 9: range(40)
            Op::Iter(2, 1),               // 10
            Op::Next(3, 2, 31),           // 11: loop1 head
            Op::GlobalSet(2, 3),          // 12: i = ...
            Op::Const(4, 2),              // 13: ""
            Op::Const(5, 3),              // 14: "k"
            Op::Concat(4, 5),             // 15: "k"
            Op::GlobalGet(5, 2),          // 16: i
            Op::Const(6, 2),              // 17: ""
            Op::Format(7, 5, 6, 0),       // 18: format(i)
            Op::Concat(4, 7),             // 19: f"k{i}"
            Op::GlobalSet(3, 4),          // 20: k = f"k{i}"
            Op::GlobalGet(6, 2),          // 21: val = i
            Op::GlobalGet(7, 3),          // 22: StoreIndexGlobalGlobal (d[k] = i)
            Op::PlaceSet(0, 6),           // 23
            Op::GlobalGet(7, 2),          // 24: StoreIndexGlobalGlobal (di[i] = i)
            Op::PlaceSet(1, 6),           // 25
            Op::PlaceGet(10, 4),          // 26: parts.append(k)
            Op::GlobalGet(11, 3),         // 27
            Op::Call(1),                  // 28
            Op::PlaceSet(4, 10),          // 29
            Op::Jump(11),                 // 30
            // Loop 2: for i in range(40): acc += d.get(f"k{i}", 7) + di.get(i, 7) + di[i]
            Op::Const(0, 0),              // 31
            Op::Call(2),                  // 32
            Op::Iter(2, 1),               // 33
            Op::Next(3, 2, 62),           // 34: loop2 head
            Op::GlobalSet(2, 3),          // 35: i
            Op::Const(4, 2),              // 36
            Op::Const(5, 3),              // 37
            Op::Concat(4, 5),             // 38
            Op::GlobalGet(5, 2),          // 39
            Op::Const(6, 2),              // 40
            Op::Format(7, 5, 6, 0),       // 41
            Op::Concat(4, 7),             // 42
            Op::GlobalSet(3, 4),          // 43: k = f"k{i}"
            // pc = 44: DictGet d.get(k, 7)
            Op::PlaceGet(8, 2),           // 44
            Op::GlobalGet(9, 3),          // 45
            Op::Const(10, 5),             // 46
            Op::Call(3),                  // 47
            Op::PlaceSet(2, 8),           // 48
            Op::Clear(8, 9),              // 49
            // pc = 50: DictGet di.get(i, 7)
            Op::PlaceGet(8, 3),           // 50
            Op::GlobalGet(9, 2),          // 51
            Op::Const(10, 5),             // 52
            Op::Call(4),                  // 53
            Op::PlaceSet(3, 8),           // 54
            Op::Clear(8, 9),              // 55
            // acc = acc + r11 + r12
            Op::GlobalGet(5, 4),          // 56
            Op::Binary(Binary::Add, 6, 5, 11), // 57
            Op::Binary(Binary::Add, 7, 6, 12), // 58
            Op::GlobalSet(4, 7),          // 59
            Op::Clear(4, 13),             // 60
            Op::Jump(34),                 // 61
            // Check `999 in di` (false) and `"k0"` / `str.join`
            Op::Const(5, 4),              // 62: 999
            Op::GlobalGet(6, 1),          // 63: di
            Op::Compare(Compare::In, 7, 5, 6), // 64: 999 in di
            Op::Const(13, 6),             // 65: ","
            Op::GlobalGet(14, 5),         // 66: parts
            Op::Call(5),                  // 67: ",".join(parts)
            Op::List(0),                  // 68
            Op::GlobalGet(5, 4),          // 69: acc
            Op::Append(0, 5),             // 70
            Op::Append(0, 7),             // 71: bool
            Op::Append(0, 15),            // 72: joined str
            Op::Tuple(0),                 // 73
            Op::Return(0),                // 74
        ];
        let p = make_prog(
            Proto {
                name: "dict_fast_join_test".into(),
                nregs: 16,
                code,
                constants,
                places,
                calls,
                ..Proto::default()
            },
            vec!["d".into(), "di".into(), "i".into(), "k".into(), "acc".into(), "parts".into()],
        );
        let (fast, slow) = run_both(&p);
        let fast_v = fast.unwrap();
        let slow_v = slow.unwrap();
        assert_eq!(fast_v, slow_v);
        let adaptive = p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
        assert!(matches!(adaptive.exec_op(22), ExecOp::StoreIndexGlobalGlobal(..)));
        assert!(matches!(adaptive.exec_op(24), ExecOp::StoreIndexGlobalGlobal(..)));
        assert!(matches!(adaptive.exec_op(44), ExecOp::DictGet(..)));
        assert!(matches!(adaptive.exec_op(50), ExecOp::DictGet(..)));
    }

    #[test]
    fn owned_tensor_method_chain_and_abs_max_inplace_match_slow() {
        // Mirrors bench/sandbox/workloads/tensor.py (at 8x8 = 64 elements) plus COW alias check:
        // a = arange(64).astype("f64").reshape((8, 8)) * 0.001
        // b = arange(64).astype("f64").reshape((8, 8)) * 0.002
        // c = a @ b
        // snap = c
        // c = c / max(abs(c))     # COW: snap must stay unchanged!
        // d = a @ b
        // d = d / max(abs(d))     # Unique owner: in-place div after TensorAbsMax clears arg!
        // return (round(float(mean(d)), 6), round(float(mean(snap)), 6), round(float(mean(c)), 6))
        // Globals: 0=a, 1=b, 2=c, 3=snap, 4=d
        let constants = vec![
            Value::Int(64),       // 0
            Value::str("f64"),    // 1
            Value::Int(8),        // 2
            Value::Float(0.001),  // 3
            Value::Float(0.002),  // 4
            Value::Int(6),        // 5
        ];
        let calls = vec![
            // a chain:
            Call { callee: Callee::Builtin("arange".into()), args: vec![(0, false)], kwargs: vec![], dst: 1 },
            Call { callee: Callee::Method { receiver: 1, name: "astype".into() }, args: vec![(2, false)], kwargs: vec![], dst: 3 },
            Call { callee: Callee::Method { receiver: 3, name: "reshape".into() }, args: vec![(4, false)], kwargs: vec![], dst: 7 },
            // b chain:
            Call { callee: Callee::Builtin("arange".into()), args: vec![(0, false)], kwargs: vec![], dst: 1 },
            Call { callee: Callee::Method { receiver: 1, name: "astype".into() }, args: vec![(2, false)], kwargs: vec![], dst: 3 },
            Call { callee: Callee::Method { receiver: 3, name: "reshape".into() }, args: vec![(4, false)], kwargs: vec![], dst: 7 },
            // c = c / max(abs(c)):
            Call { callee: Callee::Builtin("abs".into()), args: vec![(1, false)], kwargs: vec![], dst: 2 },
            Call { callee: Callee::Builtin("max".into()), args: vec![(2, false)], kwargs: vec![], dst: 3 },
            // d = d / max(abs(d)):
            Call { callee: Callee::Builtin("abs".into()), args: vec![(1, false)], kwargs: vec![], dst: 2 },
            Call { callee: Callee::Builtin("max".into()), args: vec![(2, false)], kwargs: vec![], dst: 3 },
            // round(float(mean(d)), 6), round(float(mean(snap)), 6), round(float(mean(c)), 6):
            Call { callee: Callee::Builtin("mean".into()), args: vec![(0, false)], kwargs: vec![], dst: 1 },
            Call { callee: Callee::Builtin("float".into()), args: vec![(1, false)], kwargs: vec![], dst: 2 },
            Call { callee: Callee::Builtin("round".into()), args: vec![(2, false), (3, false)], kwargs: vec![], dst: 4 },
            Call { callee: Callee::Builtin("mean".into()), args: vec![(0, false)], kwargs: vec![], dst: 1 },
            Call { callee: Callee::Builtin("float".into()), args: vec![(1, false)], kwargs: vec![], dst: 2 },
            Call { callee: Callee::Builtin("round".into()), args: vec![(2, false), (3, false)], kwargs: vec![], dst: 5 },
            Call { callee: Callee::Builtin("mean".into()), args: vec![(0, false)], kwargs: vec![], dst: 1 },
            Call { callee: Callee::Builtin("float".into()), args: vec![(1, false)], kwargs: vec![], dst: 2 },
            Call { callee: Callee::Builtin("round".into()), args: vec![(2, false), (3, false)], kwargs: vec![], dst: 6 },
        ];
        let code = vec![
            // a = arange(64).astype("f64").reshape((8, 8)) * 0.001
            Op::Const(0, 0),                   // 0: 64
            Op::Call(0),                       // 1: arange -> r1
            Op::Const(2, 1),                   // 2: "f64"
            Op::Call(1),                       // 3: r1.astype("f64") -> r3 (DEAD_A!)
            Op::Clear(2, 3),                   // 4: clear arg only (matches yukon.rs!)
            Op::List(4),                       // 5: ConstTuple (8, 8)
            Op::Const(5, 2),                   // 6
            Op::Append(4, 5),                  // 7
            Op::Const(6, 2),                   // 8
            Op::Append(4, 6),                  // 9
            Op::Tuple(4),                      // 10
            Op::Call(2),                       // 11: r3.reshape((8, 8)) -> r7 (DEAD_A!)
            Op::Clear(4, 5),                   // 12: clear arg only
            Op::Const(8, 3),                   // 13: 0.001
            Op::Binary(Binary::Mul, 9, 7, 8),  // 14: r7 * 0.001 -> r9 (DEAD_A!)
            Op::GlobalSet(0, 9),               // 15: a = r9
            Op::Clear(0, 10),                  // 16
            // b = arange(64).astype("f64").reshape((8, 8)) * 0.002
            Op::Const(0, 0),                   // 17
            Op::Call(3),                       // 18
            Op::Const(2, 1),                   // 19
            Op::Call(4),                       // 20
            Op::Clear(2, 3),                   // 21
            Op::List(4),                       // 22
            Op::Const(5, 2),                   // 23
            Op::Append(4, 5),                  // 24
            Op::Const(6, 2),                   // 25
            Op::Append(4, 6),                  // 26
            Op::Tuple(4),                      // 27
            Op::Call(5),                       // 28
            Op::Clear(4, 5),                   // 29
            Op::Const(8, 4),                   // 30: 0.002
            Op::Binary(Binary::Mul, 9, 7, 8),  // 31
            Op::GlobalSet(1, 9),               // 32: b = r9
            Op::Clear(0, 10),                  // 33
            // c = a @ b; snap = c
            Op::GlobalGet(0, 0),               // 34
            Op::GlobalGet(1, 1),               // 35
            Op::Binary(Binary::MatMul, 2, 0, 1), // 36
            Op::GlobalSet(2, 2),               // 37: c
            Op::GlobalSet(3, 2),               // 38: snap = c (aliased!)
            Op::Clear(0, 3),                   // 39
            // c = c / max(abs(c)) (must NOT mutate snap!)
            Op::GlobalGet(0, 2),               // 40
            Op::GlobalGet(1, 2),               // 41
            Op::Call(6),                       // 42: abs(r1) -> r2 (TensorAbsMax with clear_x=true!)
            Op::Clear(1, 2),                   // 43
            Op::Call(7),                       // 44: max(r2) -> r3
            Op::Clear(2, 3),                   // 45
            Op::Binary(Binary::Div, 4, 0, 3),  // 46: c / m
            Op::GlobalSet(2, 4),               // 47: c = r4
            Op::Clear(0, 5),                   // 48
            // d = a @ b; d = d / max(abs(d)) (unique owner -> in-place!)
            Op::GlobalGet(0, 0),               // 49
            Op::GlobalGet(1, 1),               // 50
            Op::Binary(Binary::MatMul, 2, 0, 1), // 51
            Op::GlobalSet(4, 2),               // 52: d
            Op::Clear(0, 3),                   // 53
            Op::GlobalGet(0, 4),               // 54
            Op::GlobalGet(1, 4),               // 55
            Op::Call(8),                       // 56: TensorAbsMax(clear_x=true)
            Op::Clear(1, 2),                   // 57
            Op::Call(9),                       // 58
            Op::Clear(2, 3),                   // 59
            Op::Binary(Binary::Div, 4, 0, 3),  // 60: d / m (in-place!)
            Op::GlobalSet(4, 4),               // 61: d = r4
            Op::Clear(0, 5),                   // 62
            // Compute (round(float(mean(d)), 6), round(float(mean(snap)), 6), round(float(mean(c)), 6))
            Op::GlobalGet(0, 4),               // 63: d
            Op::Call(10),                      // 64: mean
            Op::Call(11),                      // 65: float
            Op::Const(3, 5),                   // 66: 6
            Op::Call(12),                      // 67: round -> r4
            Op::GlobalGet(0, 3),               // 68: snap
            Op::Call(13),                      // 69
            Op::Call(14),                      // 70
            Op::Const(3, 5),                   // 71
            Op::Call(15),                      // 72: round -> r5
            Op::GlobalGet(0, 2),               // 73: c
            Op::Call(16),                      // 74
            Op::Call(17),                      // 75
            Op::Const(3, 5),                   // 76
            Op::Call(18),                      // 77: round -> r6
            Op::List(7),                       // 78
            Op::Append(7, 4),                  // 79
            Op::Append(7, 5),                  // 80
            Op::Append(7, 6),                  // 81
            Op::Tuple(7),                      // 82
            Op::Return(7),                     // 83
        ];
        let p = make_prog(
            Proto {
                name: "tensor_chain_test".into(),
                nregs: 12,
                code,
                constants,
                calls,
                ..Proto::default()
            },
            vec!["a".into(), "b".into(), "c".into(), "snap".into(), "d".into()],
        );
        let (fast, slow) = run_both(&p);
        let fast_v = fast.unwrap();
        let slow_v = slow.unwrap();
        assert_eq!(fast_v, slow_v);
        // Verify snap was NOT mutated (mean(snap) != mean(c) and mean(c) == mean(d)).
        let Value::Tuple(res) = &fast_v else { panic!() };
        assert_eq!(res.as_slice()[0], res.as_slice()[2], "in-place d and COW c must match");
        assert_ne!(res.as_slice()[0], res.as_slice()[1], "snap must remain unscaled (COW)");

        let adaptive = p.functions[0].get_ref().unwrap().adaptive.get().unwrap();
        assert!(matches!(adaptive.exec_op(5), ExecOp::ConstTuple(..)));
        assert!(matches!(adaptive.exec_op(42), ExecOp::TensorAbsMax(_, _, _, true)));
        assert!(matches!(adaptive.exec_op(56), ExecOp::TensorAbsMax(_, _, _, true)));
        assert_ne!(adaptive.dead_bits(3) & DEAD_A, 0, "astype receiver must be dead");
        assert_ne!(adaptive.dead_bits(11) & DEAD_A, 0, "reshape receiver must be dead");
        assert_ne!(adaptive.dead_bits(14) & DEAD_A, 0, "mul lhs tensor must be dead");
        assert_ne!(adaptive.dead_bits(60) & DEAD_A, 0, "div lhs temp must be dead");
    }
}
