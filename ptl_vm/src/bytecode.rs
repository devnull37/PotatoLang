//! Register bytecode. Operands and jump targets are frame-relative; metadata is cold.
use ptl_rt::{Fault, Value};
use std::{cell::OnceCell, rc::Rc};
pub type Reg = u32;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    MatMul,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}
impl Binary {
    pub fn text(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::FloorDiv => "//",
            Self::Mod => "%",
            Self::Pow => "**",
            Self::MatMul => "@",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
            Self::Shl => "<<",
            Self::Shr => ">>",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    Neg,
    Pos,
    Invert,
    Not,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
    Is,
    IsNot,
}
impl Compare {
    #[inline]
    pub fn flip(self) -> Option<Self> {
        Some(match self {
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Op {
    /// P5 native entry after the bytecode call binder/default prologue.
    Native,
    Clear(Reg, Reg),
    Const(Reg, u32),
    Move(Reg, Reg),
    GlobalGet(Reg, u32),
    GlobalSet(u32, Reg),
    /// Cached resolved slot; always reads the current value and checks liveness.
    GlobalCached(Reg, u32),
    Check(Reg),
    Guard(Reg, u32, bool),
    Provided(Reg, u32),
    Binary(Binary, Reg, Reg, Reg),
    IntAdd(Reg, Reg, Reg),
    IntSub(Reg, Reg, Reg),
    IntMul(Reg, Reg, Reg),
    IntFloorDiv(Reg, Reg, Reg),
    IntMod(Reg, Reg, Reg),
    IntBitAnd(Reg, Reg, Reg),
    IntBitOr(Reg, Reg, Reg),
    IntBitXor(Reg, Reg, Reg),
    FloatAdd(Reg, Reg, Reg),
    FloatSub(Reg, Reg, Reg),
    FloatMul(Reg, Reg, Reg),
    FloatDiv(Reg, Reg, Reg),
    FloatFloorDiv(Reg, Reg, Reg),
    FloatMod(Reg, Reg, Reg),
    FloatPow(Reg, Reg, Reg),
    FloatMixedAdd(Reg, Reg, Reg),
    FloatMixedSub(Reg, Reg, Reg),
    FloatMixedMul(Reg, Reg, Reg),
    FloatMixedDiv(Reg, Reg, Reg),
    TextAdd(Reg, Reg, Reg),
    Unary(Unary, Reg, Reg),
    Compare(Compare, Reg, Reg, Reg),
    CompareInt(Compare, Reg, Reg, Reg),
    CompareFloat(Compare, Reg, Reg, Reg),
    CompareText(Compare, Reg, Reg, Reg),
    Jump(u32),
    Branch(Reg, bool, u32),
    Bool(Reg, Reg),
    Call(u32),
    /// Positional call plan: call descriptor and guarded user function index.
    CallDirect(u32, u32),
    CallUser(u32, u32),
    Return(Reg),
    List(Reg),
    Tuple(Reg),
    Set(Reg),
    Dict(Reg),
    Append(Reg, Reg),
    DictInsert(Reg, Reg, Reg),
    Extend(Reg, Reg),
    DictUpdate(Reg, Reg),
    PlaceGet(Reg, u32),
    PlaceSet(u32, Reg),
    PlaceDel(u32),
    TensorIndex(Reg, Reg, u32),
    SetLiteral(Reg, bool),
    Attr(Reg, Reg, u32),
    AttrCached(Reg, Reg, u32),
    SetAttrCached(Reg, u32, Reg),
    Index(Reg, Reg, Reg),
    Slice(Reg, Reg, Reg, Reg, Reg),
    SetIndex(Reg, Reg, Reg),
    SetAttr(Reg, u32, Reg),
    SetSlice(Reg, Reg, Reg, Reg, Reg),
    DelIndex(Reg, Reg),
    DelSlice(Reg, Reg, Reg, Reg),
    Iter(Reg, Reg),
    Next(Reg, Reg, u32),
    Unpack(Reg, u32),
    Record(Reg, Reg, u32),
    Closure(Reg, u32),
    Format(Reg, Reg, Reg, u8),
    Concat(Reg, Reg),
    Assert(Reg, u32),
    Fail(Reg),
    /// Python dialect `try`: push a handler (handler pc, filter constant, global slot that
    /// receives the caught fault as `(code, message, class, text)`). Sandbox faults R222-R226
    /// are never caught.
    TryBegin(u32, u32, u32),
    /// Leave the innermost `try` body normally.
    TryEnd,
    // --- Fused adaptive superinstructions (installed only in `Adaptive.code`, never in `Proto.code`) ---
    /// Resolved 1-arg pure scalar builtin (`int`, `float`, `len`, `str`, `abs`, `bool`, `ord`, `chr`).
    CallScalar1(Reg, Reg, ptl_rt::builtins::ScalarBuiltin),
    /// Fused `Next(tmp, it, exit); GlobalSet(g, tmp)`.
    NextGlobal(u32, Reg, u32),
    /// Fused `Next(tmp, it, exit); Move(d, tmp)`.
    NextLocal(Reg, Reg, u32),
    /// Fused `Call(range(...)); Iter(it, x)` initializing a direct integer range counter.
    ForRangeInit(u32),
    /// Fused integer-range `Next` storing into global `g`.
    ForRangeNextGlobal(u32, Reg, u32),
    /// Fused integer-range `Next` storing into local `d`.
    ForRangeNextLocal(Reg, Reg, u32),
    /// Fused `GlobalGet(a, g); Const(i, k); Index(d, a, i); [Clear]` with shape inline cache.
    IndexGlobalConst(Reg, u32, u32, u8),
    /// Fused `[Check(s)]; [Move(a, s)]; Const(i, k); Index(d, a/s, i); [Clear]` with shape inline cache.
    IndexLocalConst(Reg, Reg, u32, u8),
    /// Fused `GlobalGet + Const + Index + [Clear] + CallScalar1` borrowing `&Value` from shape cache.
    IndexGlobalConstScalar(Reg, u32, u32, ptl_rt::builtins::ScalarBuiltin, u8),
    /// Fused `Check + [Move] + Const + Index + [Clear] + CallScalar1` borrowing `&Value` from shape cache.
    IndexLocalConstScalar(Reg, Reg, u32, ptl_rt::builtins::ScalarBuiltin, u8),
    /// Fused `obj["key"] op const -> branch` borrowing `&Value` from shape cache (plan in `Adaptive.index_cmps`).
    IndexConstCmpBranch(u32),
    /// Fused `GlobalGet(a, g); Index(d, a, idx); [Clear(a)]` borrowing `&List` without cloning `Rc`.
    IndexGlobalInt(Reg, u32, Reg, u8),
    /// Fused `GlobalGet(a, g); GlobalGet(i, ig); Index(d, a, i); [Clear(a)]` borrowing `&List`.
    IndexGlobalIntGlobal(Reg, u32, u32, u8),
    /// Fused `Check(l); [Move(a, l)]; Index(d, a/l, idx); [Clear(a)]` borrowing `&List`.
    IndexLocalInt(Reg, Reg, Reg, u8),
    /// Fused `globals[g][regs[idx]] = regs[val]` in place on a `List`.
    StoreIndexGlobalInt(u32, Reg, Reg, u8),
    /// Fused `locals[l][regs[idx]] = regs[val]` in place on a `List`.
    StoreIndexLocalInt(Reg, Reg, Reg, u8),
    /// Fused `PlaceGet(recv, g); Call(append(arg)); PlaceSet(g, recv); [Clear]` in place on a `List`.
    AppendGlobal(u32, Reg, Reg, u8),
    /// Fused `PlaceGet(recv, l); Call(append(arg)); PlaceSet(l, recv); [Clear]` in place on a `List`.
    AppendLocal(Reg, Reg, Reg, u8),
    /// Fused `Const(c, k); Compare(cmp, d, reg, c); Branch(d, want, target)`.
    CompareConstBranch(Compare, Reg, u32, u32, bool, u8),
    /// Fused `GlobalGet(a, g); Const(c, k); Compare(cmp, d, a, c); Branch(d, want, target)`.
    CompareGlobalConstBranch(Compare, u32, u32, u32, bool, u8),
    /// Fused `Check(l); [Move(a, l)]; Const(c, k); Compare(cmp, d, a/l, c); Branch(d, want, target)`.
    CompareLocalConstBranch(Compare, Reg, u32, u32, bool, u8),
    /// Fused `PlaceGet(global); Const(int); Binary(Add|Sub); PlaceSet(global)`.
    IncGlobalConst(u32, i32, u8),
    /// Fused `PlaceGet(local); Const(int); Binary(Add|Sub); PlaceSet(local)`.
    IncLocalConst(Reg, i32, u8),
    /// Fused `d[k] = d.get(k, default) op rhs` in a single dict probe (plan stored in `Adaptive.accums`).
    DictAccum(u32),
}
const _: () = assert!(std::mem::size_of::<Op>() <= 24);
impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "Native",
            Self::Clear(..) => "Clear",
            Self::Const(..) => "Const",
            Self::Move(..) => "Move",
            Self::GlobalGet(..) => "GlobalGet",
            Self::GlobalSet(..) => "GlobalSet",
            Self::GlobalCached(..) => "GlobalCached",
            Self::Check(..) => "Check",
            Self::Guard(..) => "Guard",
            Self::Provided(..) => "Provided",
            Self::Binary(..) => "Binary",
            Self::IntAdd(..) => "IntAdd",
            Self::IntSub(..) => "IntSub",
            Self::IntMul(..) => "IntMul",
            Self::IntFloorDiv(..) => "IntFloorDiv",
            Self::IntMod(..) => "IntMod",
            Self::IntBitAnd(..) => "IntBitAnd",
            Self::IntBitOr(..) => "IntBitOr",
            Self::IntBitXor(..) => "IntBitXor",
            Self::FloatAdd(..) => "FloatAdd",
            Self::FloatSub(..) => "FloatSub",
            Self::FloatMul(..) => "FloatMul",
            Self::FloatDiv(..) => "FloatDiv",
            Self::FloatFloorDiv(..) => "FloatFloorDiv",
            Self::FloatMod(..) => "FloatMod",
            Self::FloatPow(..) => "FloatPow",
            Self::FloatMixedAdd(..) => "FloatMixedAdd",
            Self::FloatMixedSub(..) => "FloatMixedSub",
            Self::FloatMixedMul(..) => "FloatMixedMul",
            Self::FloatMixedDiv(..) => "FloatMixedDiv",
            Self::TextAdd(..) => "TextAdd",
            Self::Unary(..) => "Unary",
            Self::Compare(..) => "Compare",
            Self::CompareInt(..) => "CompareInt",
            Self::CompareFloat(..) => "CompareFloat",
            Self::CompareText(..) => "CompareText",
            Self::Jump(..) => "Jump",
            Self::Branch(..) => "Branch",
            Self::Bool(..) => "Bool",
            Self::Call(..) => "Call",
            Self::CallDirect(..) => "CallDirect",
            Self::CallUser(..) => "CallUser",
            Self::Return(..) => "Return",
            Self::List(..) => "List",
            Self::Tuple(..) => "Tuple",
            Self::Set(..) => "Set",
            Self::Dict(..) => "Dict",
            Self::Append(..) => "Append",
            Self::DictInsert(..) => "DictInsert",
            Self::Extend(..) => "Extend",
            Self::DictUpdate(..) => "DictUpdate",
            Self::PlaceGet(..) => "PlaceGet",
            Self::PlaceSet(..) => "PlaceSet",
            Self::PlaceDel(..) => "PlaceDel",
            Self::TensorIndex(..) => "TensorIndex",
            Self::SetLiteral(..) => "SetLiteral",
            Self::Attr(..) => "Attr",
            Self::AttrCached(..) => "AttrCached",
            Self::SetAttrCached(..) => "SetAttrCached",
            Self::Index(..) => "Index",
            Self::Slice(..) => "Slice",
            Self::SetIndex(..) => "SetIndex",
            Self::SetAttr(..) => "SetAttr",
            Self::SetSlice(..) => "SetSlice",
            Self::DelIndex(..) => "DelIndex",
            Self::DelSlice(..) => "DelSlice",
            Self::Iter(..) => "Iter",
            Self::Next(..) => "Next",
            Self::Unpack(..) => "Unpack",
            Self::Record(..) => "Record",
            Self::Closure(..) => "Closure",
            Self::Format(..) => "Format",
            Self::Concat(..) => "Concat",
            Self::Assert(..) => "Assert",
            Self::Fail(..) => "Fail",
            Self::TryBegin(..) => "TryBegin",
            Self::TryEnd => "TryEnd",
            Self::CallScalar1(..) => "CallScalar1",
            Self::NextGlobal(..) => "NextGlobal",
            Self::NextLocal(..) => "NextLocal",
            Self::ForRangeInit(..) => "ForRangeInit",
            Self::ForRangeNextGlobal(..) => "ForRangeNextGlobal",
            Self::ForRangeNextLocal(..) => "ForRangeNextLocal",
            Self::IndexGlobalConst(..) => "IndexGlobalConst",
            Self::IndexLocalConst(..) => "IndexLocalConst",
            Self::IndexGlobalConstScalar(..) => "IndexGlobalConstScalar",
            Self::IndexLocalConstScalar(..) => "IndexLocalConstScalar",
            Self::IndexConstCmpBranch(..) => "IndexConstCmpBranch",
            Self::IndexGlobalInt(..) => "IndexGlobalInt",
            Self::IndexGlobalIntGlobal(..) => "IndexGlobalIntGlobal",
            Self::IndexLocalInt(..) => "IndexLocalInt",
            Self::StoreIndexGlobalInt(..) => "StoreIndexGlobalInt",
            Self::StoreIndexLocalInt(..) => "StoreIndexLocalInt",
            Self::AppendGlobal(..) => "AppendGlobal",
            Self::AppendLocal(..) => "AppendLocal",
            Self::CompareConstBranch(..) => "CompareConstBranch",
            Self::CompareGlobalConstBranch(..) => "CompareGlobalConstBranch",
            Self::CompareLocalConstBranch(..) => "CompareLocalConstBranch",
            Self::IncGlobalConst(..) => "IncGlobalConst",
            Self::IncLocalConst(..) => "IncLocalConst",
            Self::DictAccum(..) => "DictAccum",
        }
    }

    pub fn patch(&mut self, target: u32) {
        match self {
            Self::Jump(t) | Self::Branch(_, _, t) | Self::Provided(_, t) | Self::Next(_, _, t) | Self::TryBegin(t, _, _) => {
                *t = target
            }
            _ => panic!("not a jump"),
        }
    }
}

/// Compact 16-byte register index for hot adaptive bytecode (`ExecOp`).
pub type Reg16 = u16;

/// Compact 16-byte executable instruction stored in `Adaptive`.
/// Fits 4 ops per 64-byte cache line and returns in two 64-bit registers (`rax:rdx`) on x86-64
/// without a hidden stack sret spill. Cold or wide-register ops use `ExecOp::Cold` and dispatch
/// from `Proto.code[site]`.
#[derive(Clone, Copy, Debug)]
pub enum ExecOp {
    Cold,
    Native,
    Clear(Reg16, Reg16),
    Const(Reg16, u32),
    Move(Reg16, Reg16),
    GlobalGet(Reg16, u32),
    GlobalCached(Reg16, u32),
    GlobalSet(u32, Reg16),
    Check(Reg16),
    Binary(Binary, Reg16, Reg16, Reg16),
    IntAdd(Reg16, Reg16, Reg16),
    IntSub(Reg16, Reg16, Reg16),
    IntMul(Reg16, Reg16, Reg16),
    IntFloorDiv(Reg16, Reg16, Reg16),
    IntMod(Reg16, Reg16, Reg16),
    IntBitAnd(Reg16, Reg16, Reg16),
    IntBitOr(Reg16, Reg16, Reg16),
    IntBitXor(Reg16, Reg16, Reg16),
    FloatAdd(Reg16, Reg16, Reg16),
    FloatSub(Reg16, Reg16, Reg16),
    FloatMul(Reg16, Reg16, Reg16),
    FloatDiv(Reg16, Reg16, Reg16),
    FloatFloorDiv(Reg16, Reg16, Reg16),
    FloatMod(Reg16, Reg16, Reg16),
    FloatPow(Reg16, Reg16, Reg16),
    FloatMixedAdd(Reg16, Reg16, Reg16),
    FloatMixedSub(Reg16, Reg16, Reg16),
    FloatMixedMul(Reg16, Reg16, Reg16),
    FloatMixedDiv(Reg16, Reg16, Reg16),
    TextAdd(Reg16, Reg16, Reg16),
    Compare(Compare, Reg16, Reg16, Reg16),
    CompareInt(Compare, Reg16, Reg16, Reg16),
    CompareFloat(Compare, Reg16, Reg16, Reg16),
    CompareText(Compare, Reg16, Reg16, Reg16),
    Jump(u32),
    Branch(Reg16, bool, u32),
    Bool(Reg16, Reg16),
    Call(u32),
    CallDirect(u32, u32),
    CallUser(u32, u32),
    Return(Reg16),
    PlaceGet(Reg16, u32),
    PlaceSet(u32, Reg16),
    Attr(Reg16, Reg16, u32),
    AttrCached(Reg16, Reg16, u32),
    SetAttr(Reg16, u32, Reg16),
    SetAttrCached(Reg16, u32, Reg16),
    Index(Reg16, Reg16, Reg16),
    SetIndex(Reg16, Reg16, Reg16),
    Next(Reg16, Reg16, u32),
    Format(Reg16, Reg16, Reg16, u8),
    Concat(Reg16, Reg16),
    CallScalar1(Reg16, Reg16, ptl_rt::builtins::ScalarBuiltin),
    NextGlobal(u32, Reg16, u32),
    NextLocal(Reg16, Reg16, u32),
    ForRangeInit(u32),
    ForRangeNextGlobal(u32, Reg16, u32),
    ForRangeNextLocal(Reg16, Reg16, u32),
    IndexGlobalConst(Reg16, u32, u32, u8),
    IndexLocalConst(Reg16, Reg16, u32, u8),
    IndexGlobalConstScalar(Reg16, u32, u32, ptl_rt::builtins::ScalarBuiltin, u8),
    IndexLocalConstScalar(Reg16, Reg16, u32, ptl_rt::builtins::ScalarBuiltin, u8),
    IndexConstCmpBranch(u32),
    IndexGlobalInt(Reg16, u32, Reg16, u8),
    IndexGlobalIntGlobal(Reg16, u32, u32, u8),
    IndexLocalInt(Reg16, Reg16, Reg16, u8),
    StoreIndexGlobalInt(u32, Reg16, Reg16, u8),
    StoreIndexGlobalGlobal(u32, u32, Reg16, u8),
    StoreIndexLocalInt(Reg16, Reg16, Reg16, u8),
    AppendGlobal(u32, Reg16, Reg16, Reg16, u8, u8),
    AppendLocal(Reg16, Reg16, Reg16, Reg16, u8, u8),
    CompareConstBranch(Compare, Reg16, u32, u32, bool, u8),
    CompareGlobalConstBranch(Compare, u32, u32, u32, bool, u8),
    CompareLocalConstBranch(Compare, Reg16, u32, u32, bool, u8),
    IncGlobalConst(u32, i32, u8),
    IncLocalConst(Reg16, i32, u8),
    DictAccum(u32),
    DictGet(u32),
    ConstTuple(Reg16, u32, u8),
    StrAddStoreGlobal(u32, Reg16, Reg16),
    StrAddStoreLocal(Reg16, Reg16, Reg16),
    TensorAbsMax(Reg16, Reg16, u8, bool),
}

const _: () = assert!(std::mem::size_of::<ExecOp>() == 16);

#[inline(always)]
fn r16(r: Reg) -> Option<Reg16> {
    u16::try_from(r).ok()
}

impl ExecOp {
    #[inline]
    pub fn from_op(op: Op) -> Self {
        match op {
            Op::Native => Self::Native,
            Op::Clear(a, b) => match (r16(a), r16(b)) {
                (Some(a), Some(b)) => Self::Clear(a, b),
                _ => Self::Cold,
            },
            Op::Const(d, k) => r16(d).map_or(Self::Cold, |d| Self::Const(d, k)),
            Op::Move(d, s) => match (r16(d), r16(s)) {
                (Some(d), Some(s)) => Self::Move(d, s),
                _ => Self::Cold,
            },
            Op::GlobalGet(d, g) => r16(d).map_or(Self::Cold, |d| Self::GlobalGet(d, g)),
            Op::GlobalCached(d, g) => r16(d).map_or(Self::Cold, |d| Self::GlobalCached(d, g)),
            Op::GlobalSet(g, s) => r16(s).map_or(Self::Cold, |s| Self::GlobalSet(g, s)),
            Op::Check(r) => r16(r).map_or(Self::Cold, Self::Check),
            Op::Binary(o, d, a, b) => match (r16(d), r16(a), r16(b)) {
                (Some(d), Some(a), Some(b)) => Self::Binary(o, d, a, b),
                _ => Self::Cold,
            },
            Op::Compare(o, d, a, b) => match (r16(d), r16(a), r16(b)) {
                (Some(d), Some(a), Some(b)) => Self::Compare(o, d, a, b),
                _ => Self::Cold,
            },
            Op::Jump(t) => Self::Jump(t),
            Op::Branch(r, w, t) => r16(r).map_or(Self::Cold, |r| Self::Branch(r, w, t)),
            Op::Bool(d, s) => match (r16(d), r16(s)) {
                (Some(d), Some(s)) => Self::Bool(d, s),
                _ => Self::Cold,
            },
            Op::Call(i) => Self::Call(i),
            Op::CallDirect(i, id) => Self::CallDirect(i, id),
            Op::CallUser(i, id) => Self::CallUser(i, id),
            Op::Return(r) => r16(r).map_or(Self::Cold, Self::Return),
            Op::PlaceGet(d, i) => r16(d).map_or(Self::Cold, |d| Self::PlaceGet(d, i)),
            Op::PlaceSet(i, r) => r16(r).map_or(Self::Cold, |r| Self::PlaceSet(i, r)),
            Op::Attr(d, s, n) => match (r16(d), r16(s)) {
                (Some(d), Some(s)) => Self::Attr(d, s, n),
                _ => Self::Cold,
            },
            Op::AttrCached(d, s, n) => match (r16(d), r16(s)) {
                (Some(d), Some(s)) => Self::AttrCached(d, s, n),
                _ => Self::Cold,
            },
            Op::SetAttr(s, n, v) => match (r16(s), r16(v)) {
                (Some(s), Some(v)) => Self::SetAttr(s, n, v),
                _ => Self::Cold,
            },
            Op::SetAttrCached(s, n, v) => match (r16(s), r16(v)) {
                (Some(s), Some(v)) => Self::SetAttrCached(s, n, v),
                _ => Self::Cold,
            },
            Op::Index(d, s, i) => match (r16(d), r16(s), r16(i)) {
                (Some(d), Some(s), Some(i)) => Self::Index(d, s, i),
                _ => Self::Cold,
            },
            Op::SetIndex(s, i, v) => match (r16(s), r16(i), r16(v)) {
                (Some(s), Some(i), Some(v)) => Self::SetIndex(s, i, v),
                _ => Self::Cold,
            },
            Op::Next(d, i, t) => match (r16(d), r16(i)) {
                (Some(d), Some(i)) => Self::Next(d, i, t),
                _ => Self::Cold,
            },
            Op::Format(d, s, sp, c) => match (r16(d), r16(s), r16(sp)) {
                (Some(d), Some(s), Some(sp)) => Self::Format(d, s, sp, c),
                _ => Self::Cold,
            },
            Op::Concat(d, s) => match (r16(d), r16(s)) {
                (Some(d), Some(s)) => Self::Concat(d, s),
                _ => Self::Cold,
            },
            _ => Self::Cold,
        }
    }

    pub fn to_op(self, fallback: Op) -> Op {
        match self {
            Self::Cold => fallback,
            Self::Native => Op::Native,
            Self::Clear(a, b) => Op::Clear(a as u32, b as u32),
            Self::Const(d, k) => Op::Const(d as u32, k),
            Self::Move(d, s) => Op::Move(d as u32, s as u32),
            Self::GlobalGet(d, g) => Op::GlobalGet(d as u32, g),
            Self::GlobalCached(d, g) => Op::GlobalCached(d as u32, g),
            Self::GlobalSet(g, s) => Op::GlobalSet(g, s as u32),
            Self::Check(r) => Op::Check(r as u32),
            Self::Binary(o, d, a, b) => Op::Binary(o, d as u32, a as u32, b as u32),
            Self::IntAdd(d, a, b) => Op::IntAdd(d as u32, a as u32, b as u32),
            Self::IntSub(d, a, b) => Op::IntSub(d as u32, a as u32, b as u32),
            Self::IntMul(d, a, b) => Op::IntMul(d as u32, a as u32, b as u32),
            Self::IntFloorDiv(d, a, b) => Op::IntFloorDiv(d as u32, a as u32, b as u32),
            Self::IntMod(d, a, b) => Op::IntMod(d as u32, a as u32, b as u32),
            Self::IntBitAnd(d, a, b) => Op::IntBitAnd(d as u32, a as u32, b as u32),
            Self::IntBitOr(d, a, b) => Op::IntBitOr(d as u32, a as u32, b as u32),
            Self::IntBitXor(d, a, b) => Op::IntBitXor(d as u32, a as u32, b as u32),
            Self::FloatAdd(d, a, b) => Op::FloatAdd(d as u32, a as u32, b as u32),
            Self::FloatSub(d, a, b) => Op::FloatSub(d as u32, a as u32, b as u32),
            Self::FloatMul(d, a, b) => Op::FloatMul(d as u32, a as u32, b as u32),
            Self::FloatDiv(d, a, b) => Op::FloatDiv(d as u32, a as u32, b as u32),
            Self::FloatFloorDiv(d, a, b) => Op::FloatFloorDiv(d as u32, a as u32, b as u32),
            Self::FloatMod(d, a, b) => Op::FloatMod(d as u32, a as u32, b as u32),
            Self::FloatPow(d, a, b) => Op::FloatPow(d as u32, a as u32, b as u32),
            Self::FloatMixedAdd(d, a, b) => Op::FloatMixedAdd(d as u32, a as u32, b as u32),
            Self::FloatMixedSub(d, a, b) => Op::FloatMixedSub(d as u32, a as u32, b as u32),
            Self::FloatMixedMul(d, a, b) => Op::FloatMixedMul(d as u32, a as u32, b as u32),
            Self::FloatMixedDiv(d, a, b) => Op::FloatMixedDiv(d as u32, a as u32, b as u32),
            Self::TextAdd(d, a, b) => Op::TextAdd(d as u32, a as u32, b as u32),
            Self::Compare(o, d, a, b) => Op::Compare(o, d as u32, a as u32, b as u32),
            Self::CompareInt(o, d, a, b) => Op::CompareInt(o, d as u32, a as u32, b as u32),
            Self::CompareFloat(o, d, a, b) => Op::CompareFloat(o, d as u32, a as u32, b as u32),
            Self::CompareText(o, d, a, b) => Op::CompareText(o, d as u32, a as u32, b as u32),
            Self::Jump(t) => Op::Jump(t),
            Self::Branch(r, w, t) => Op::Branch(r as u32, w, t),
            Self::Bool(d, s) => Op::Bool(d as u32, s as u32),
            Self::Call(i) => Op::Call(i),
            Self::CallDirect(i, id) => Op::CallDirect(i, id),
            Self::CallUser(i, id) => Op::CallUser(i, id),
            Self::Return(r) => Op::Return(r as u32),
            Self::PlaceGet(d, i) => Op::PlaceGet(d as u32, i),
            Self::PlaceSet(i, r) => Op::PlaceSet(i, r as u32),
            Self::Attr(d, s, n) => Op::Attr(d as u32, s as u32, n),
            Self::AttrCached(d, s, n) => Op::AttrCached(d as u32, s as u32, n),
            Self::SetAttr(s, n, v) => Op::SetAttr(s as u32, n, v as u32),
            Self::SetAttrCached(s, n, v) => Op::SetAttrCached(s as u32, n, v as u32),
            Self::Index(d, s, i) => Op::Index(d as u32, s as u32, i as u32),
            Self::SetIndex(s, i, v) => Op::SetIndex(s as u32, i as u32, v as u32),
            Self::Next(d, i, t) => Op::Next(d as u32, i as u32, t),
            Self::Format(d, s, sp, c) => Op::Format(d as u32, s as u32, sp as u32, c),
            Self::Concat(d, s) => Op::Concat(d as u32, s as u32),
            Self::CallScalar1(d, a, b) => Op::CallScalar1(d as u32, a as u32, b),
            Self::NextGlobal(g, it, t) => Op::NextGlobal(g, it as u32, t),
            Self::NextLocal(d, it, t) => Op::NextLocal(d as u32, it as u32, t),
            Self::ForRangeInit(idx) => Op::ForRangeInit(idx),
            Self::ForRangeNextGlobal(g, it, t) => Op::ForRangeNextGlobal(g, it as u32, t),
            Self::ForRangeNextLocal(d, it, t) => Op::ForRangeNextLocal(d as u32, it as u32, t),
            Self::IndexGlobalConst(d, g, k, s) => Op::IndexGlobalConst(d as u32, g, k, s),
            Self::IndexLocalConst(d, l, k, s) => Op::IndexLocalConst(d as u32, l as u32, k, s),
            Self::IndexGlobalConstScalar(d, g, k, b, s) => Op::IndexGlobalConstScalar(d as u32, g, k, b, s),
            Self::IndexLocalConstScalar(d, l, k, b, s) => Op::IndexLocalConstScalar(d as u32, l as u32, k, b, s),
            Self::IndexConstCmpBranch(idx) => Op::IndexConstCmpBranch(idx),
            Self::IndexGlobalInt(d, g, i, s) => Op::IndexGlobalInt(d as u32, g, i as u32, s),
            Self::IndexGlobalIntGlobal(d, g, ig, s) => Op::IndexGlobalIntGlobal(d as u32, g, ig, s),
            Self::IndexLocalInt(d, l, i, s) => Op::IndexLocalInt(d as u32, l as u32, i as u32, s),
            Self::StoreIndexGlobalInt(g, i, v, s) => Op::StoreIndexGlobalInt(g, i as u32, v as u32, s),
            Self::StoreIndexLocalInt(l, i, v, s) => Op::StoreIndexLocalInt(l as u32, i as u32, v as u32, s),
            Self::AppendGlobal(g, _, a, d, _, s) => Op::AppendGlobal(g, a as u32, d as u32, s),
            Self::AppendLocal(l, _, a, d, _, s) => Op::AppendLocal(l as u32, a as u32, d as u32, s),
            Self::CompareConstBranch(o, r, k, t, w, s) => Op::CompareConstBranch(o, r as u32, k, t, w, s),
            Self::CompareGlobalConstBranch(o, g, k, t, w, s) => Op::CompareGlobalConstBranch(o, g, k, t, w, s),
            Self::CompareLocalConstBranch(o, l, k, t, w, s) => Op::CompareLocalConstBranch(o, l as u32, k, t, w, s),
            Self::IncGlobalConst(g, d, s) => Op::IncGlobalConst(g, d, s),
            Self::IncLocalConst(l, d, s) => Op::IncLocalConst(l as u32, d, s),
            Self::DictAccum(idx) => Op::DictAccum(idx),
            Self::StoreIndexGlobalGlobal(..)
            | Self::DictGet(..)
            | Self::ConstTuple(..)
            | Self::StrAddStoreGlobal(..)
            | Self::StrAddStoreLocal(..)
            | Self::TensorAbsMax(..) => fallback,
        }
    }

    #[inline(always)]
    pub(crate) fn is_specialized(self) -> bool {
        matches!(
            self,
            Self::GlobalCached(..)
                | Self::IntAdd(..)
                | Self::IntSub(..)
                | Self::IntMul(..)
                | Self::IntFloorDiv(..)
                | Self::IntMod(..)
                | Self::IntBitAnd(..)
                | Self::IntBitOr(..)
                | Self::IntBitXor(..)
                | Self::FloatAdd(..)
                | Self::FloatSub(..)
                | Self::FloatMul(..)
                | Self::FloatDiv(..)
                | Self::FloatFloorDiv(..)
                | Self::FloatMod(..)
                | Self::FloatPow(..)
                | Self::FloatMixedAdd(..)
                | Self::FloatMixedSub(..)
                | Self::FloatMixedMul(..)
                | Self::FloatMixedDiv(..)
                | Self::TextAdd(..)
                | Self::CompareInt(..)
                | Self::CompareFloat(..)
                | Self::CompareText(..)
                | Self::CallDirect(..)
                | Self::CallUser(..)
                | Self::AttrCached(..)
                | Self::SetAttrCached(..)
                | Self::CallScalar1(..)
                | Self::NextGlobal(..)
                | Self::NextLocal(..)
                | Self::ForRangeInit(..)
                | Self::ForRangeNextGlobal(..)
                | Self::ForRangeNextLocal(..)
                | Self::IndexGlobalConst(..)
                | Self::IndexLocalConst(..)
                | Self::IndexGlobalConstScalar(..)
                | Self::IndexLocalConstScalar(..)
                | Self::IndexConstCmpBranch(..)
                | Self::IndexGlobalInt(..)
                | Self::IndexGlobalIntGlobal(..)
                | Self::IndexLocalInt(..)
                | Self::StoreIndexGlobalInt(..)
                | Self::StoreIndexGlobalGlobal(..)
                | Self::StoreIndexLocalInt(..)
                | Self::AppendGlobal(..)
                | Self::AppendLocal(..)
                | Self::StrAddStoreGlobal(..)
                | Self::StrAddStoreLocal(..)
                | Self::TensorAbsMax(..)
                | Self::CompareConstBranch(..)
                | Self::CompareGlobalConstBranch(..)
                | Self::CompareLocalConstBranch(..)
                | Self::IncGlobalConst(..)
                | Self::IncLocalConst(..)
                | Self::DictAccum(..)
                | Self::DictGet(..)
                | Self::ConstTuple(..)
        )
    }
}
#[derive(Clone, Debug)]
pub enum Callee {
    Direct(u32),
    Value(Reg),
    Builtin(String),
    Method { receiver: Reg, name: String },
    MutBuiltin { receiver: Reg, name: String },
}
#[derive(Clone, Debug)]
pub struct Call {
    pub callee: Callee,
    pub args: Vec<(Reg, bool)>,
    pub kwargs: Vec<(Option<String>, Reg)>,
    pub dst: Reg,
}
#[derive(Clone, Debug)]
pub struct Closure {
    pub function: u32,
    pub captures: Vec<Reg>,
}
#[derive(Clone, Debug)]
pub struct Assertion {
    pub text: String,
    pub message: Option<Reg>,
    pub sides: Option<(Reg, Reg)>,
}
#[derive(Clone, Debug)]
pub enum Segment {
    Item(Reg),
    Slice(Reg, Reg, Reg),
    Tensor(Vec<Segment>),
    Ellipsis,
    Field(String),
}
#[derive(Clone, Debug)]
pub struct Place {
    pub guard: Option<u32>,
    pub root: Reg,
    pub global: bool,
    pub parts: Vec<Segment>,
    pub name: String,
}
#[derive(Debug, Default)]
pub struct Proto {
    pub name: String,
    pub file: String,
    pub nregs: usize,
    pub definition: Span,
    pub source: String,
    pub params: Vec<String>,
    pub required: usize,
    pub capture_slots: Vec<Reg>,
    pub code: Vec<Op>,
    /// Lazy, same-length executable copy. Original bytecode and span indexes never change.
    pub adaptive: OnceCell<crate::quicken::Adaptive>,
    pub spans: Vec<Span>,
    pub constants: Vec<Value>,
    pub names: Vec<String>,
    pub locals: Vec<(String, Reg)>,
    pub calls: Vec<Call>,
    pub closures: Vec<Closure>,
    pub unpacks: Vec<Vec<Reg>>,
    pub assertions: Vec<Assertion>,
    pub places: Vec<Place>,
    pub indices: Vec<Vec<Segment>>,
    pub statement_spans: Vec<Span>,
    pub globals: Vec<(String, u32)>,
    pub guards: Vec<(TypeSpec, String)>,
    pub record: Option<Rc<ptl_rt::RecordType>>,
}
/// Translation is deferred until first entry. The compiler owns its captured AST/HIR.
pub struct Function {
    pub name: String,
    pub file: String,
    pub code: OnceCell<Rc<Proto>>,
    pub compile: Box<dyn Fn() -> Result<Proto, Fault>>,
}
impl Function {
    #[inline]
    fn translated(&self) -> Result<&Rc<Proto>, Fault> {
        if self.code.get().is_none() {
            // The program keeps the code, so no single run pays for its memory.
            ptl_rt::sandbox::outside(|| (self.compile)().map(|p| self.code.set(Rc::new(p)).ok()))?;
        }
        Ok(self.code.get().unwrap())
    }
    #[inline]
    pub fn get(&self) -> Result<Rc<Proto>, Fault> {
        Ok(self.translated()?.clone())
    }
    /// Cached code belongs to the immutable Program. Frames borrow it without RC traffic.
    #[inline]
    pub fn get_ref(&self) -> Result<&Proto, Fault> {
        Ok(self.translated()?.as_ref())
    }
}

pub struct Program {
    pub functions: Vec<Function>,
    pub globals: Vec<String>,
    pub entry: u32,
    pub tests: Vec<(String, u32)>,
}

#[derive(Clone, Debug)]
pub enum TypeSpec {
    Name(String),
    Union(Vec<TypeSpec>),
    Apply(String, Vec<TypeSpec>),
    Function,
    Tensor,
}
impl TypeSpec {
    pub fn matches(&self, v: &Value) -> bool {
        match self {
            Self::Name(n) => match n.as_str() {
                "Any" => true,
                "int" => matches!(v, Value::Int(_)),
                "float" => {
                    matches!(v, Value::Int(_) | Value::Float(_))
                        || matches!(v,Value::Tensor(t) if t.raw().ndim()==0&&t.raw().dtype().is_float()&&t.raw().is_tracked())
                }
                "bool" => matches!(v, Value::Bool(_)),
                "str" => matches!(v, Value::Str(_)),
                "None" => v.is_none(),
                "list" => matches!(v, Value::List(_)),
                "dict" => matches!(v, Value::Dict(_)),
                "set" => matches!(v, Value::Set(_)),
                "tuple" => matches!(v, Value::Tuple(_)),
                "tensor" => matches!(v, Value::Tensor(_)),
                "range" => matches!(v, Value::Range(_)),
                name => matches!(v,Value::Record(r) if r.type_name()==name),
            },
            Self::Union(ts) => ts.iter().any(|t| t.matches(v)),
            Self::Function => matches!(v, Value::Func(_)),
            Self::Tensor => matches!(v, Value::Tensor(_)),
            Self::Apply(n, ts) => match (n.as_str(), v, ts.as_slice()) {
                ("list", Value::List(xs), [t]) => xs.iter().all(|v| t.matches(v)),
                ("set", Value::Set(xs), [t]) => xs.iter().all(|v| t.matches(v)),
                ("dict", Value::Dict(xs), [k, t]) => {
                    xs.iter().all(|(key, v)| k.matches(key) && t.matches(v))
                }
                ("tuple", Value::Tuple(xs), ts) => {
                    xs.len() == ts.len() && xs.iter().zip(ts).all(|(v, t)| t.matches(v))
                }
                _ => false,
            },
        }
    }
}
