//! P2: a lazy 16-byte executable copy (`ExecOp`), guarded monomorphic sites, lock-free
//! record/dict shape inline caches, fused superinstructions, and opt-in pair profiles.
//! No Value is cached: globals and closure captures are always read afresh. Record and dict
//! shapes are retained with Rc so a freed declaration/shape cannot cause an ABA cache hit.
use crate::bytecode::{Binary, Compare, ExecOp, Op, Proto, Reg16};
use crate::fuse::{DictAccumPlan, DictGetPlan, ForRangePlan, IndexCmpPlan};
use ptl_rt::{dict::DictShape, RecordType, Value};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ptr,
    rc::Rc,
};

const WARMUP: u16 = 8;

/// Compute the exclusive upper bound of local register slots whose `live` flags can ever be
/// observed (`proto.locals` in traces, `Check`, `Provided`, or local `Place` roots).
/// When this equals `proto.params.len()` and all params are passed, `enter_direct` skips
/// clearing `self.live` entirely.
fn compute_live_clear_end(proto: &Proto) -> usize {
    let mut end = proto.params.len();
    for &(_, r) in &proto.locals {
        end = end.max(r as usize + 1);
    }
    for &r in &proto.capture_slots {
        end = end.max(r as usize + 1);
    }
    for p in &proto.places {
        if !p.global {
            end = end.max(p.root as usize + 1);
        }
    }
    for &op in &proto.code {
        match op {
            Op::Check(r) | Op::Provided(r, _) => {
                end = end.max(r as usize + 1);
            }
            _ => {}
        }
    }
    end.min(proto.nregs)
}

#[derive(Debug)]
pub struct Adaptive {
    code: Vec<Cell<ExecOp>>,
    warm: Vec<Cell<u16>>,
    misses: Vec<Cell<u8>>,
    /// Lock-free per-site `RecordType` inline cache (hot path reads `field_ptrs` + `field_slots`
    /// via `Cell::get`; `field_pins` retains `Rc<RecordType>` to prevent ABA).
    field_ptrs: Vec<Cell<*const RecordType>>,
    field_slots: Vec<Cell<u32>>,
    field_pins: RefCell<Vec<Option<Rc<RecordType>>>>,
    /// Lock-free per-site `DictShape` inline cache (hot path reads `shape_ptrs` + `shape_slots`
    /// via `Cell::get`; `shape_pins` retains `Rc<DictShape>` to prevent ABA).
    shape_ptrs: Vec<Cell<*const DictShape>>,
    shape_slots: Vec<Cell<u32>>,
    shape_pins: RefCell<Vec<Option<Rc<DictShape>>>>,
    /// Side tables built by `fuse::optimize`.
    accums: Vec<DictAccumPlan>,
    dict_gets: Vec<DictGetPlan>,
    index_cmps: Vec<IndexCmpPlan>,
    ranges: Vec<ForRangePlan>,
    const_tuples: Vec<Value>,
    /// Per-PC dead-operand bitmask (`DEAD_A` / `DEAD_B`) computed once by `fuse::optimize`.
    dead_bits: Vec<u8>,
    /// True if `proto.code[0]` is `Op::Native` (skipped directly when `Vm::native` is `None`).
    starts_with_native: bool,
    /// Exclusive upper bound of local `live` slots to clear on `enter_direct`.
    live_clear_end: usize,
    specializations: Cell<u64>,
    deopts: Cell<u64>,
}

impl Adaptive {
    pub fn new(proto: &Proto) -> Self {
        let len = proto.code.len();
        let mut code: Vec<Cell<ExecOp>> = proto
            .code
            .iter()
            .copied()
            .map(|op| Cell::new(ExecOp::from_op(op)))
            .collect();
        let mut accums = Vec::new();
        let mut dict_gets = Vec::new();
        let mut index_cmps = Vec::new();
        let mut ranges = Vec::new();
        let mut const_tuples = Vec::new();
        let mut dead_bits = vec![0u8; len];
        crate::fuse::optimize(
            proto,
            &mut code,
            &mut accums,
            &mut dict_gets,
            &mut index_cmps,
            &mut ranges,
            &mut const_tuples,
            &mut dead_bits,
        );
        let starts_with_native = matches!(proto.code.first(), Some(Op::Native));
        let live_clear_end = compute_live_clear_end(proto);
        Self {
            code,
            warm: vec![Cell::new(WARMUP); len],
            misses: vec![Cell::new(0); len],
            field_ptrs: vec![Cell::new(ptr::null()); len],
            field_slots: vec![Cell::new(0); len],
            field_pins: RefCell::new(vec![None; len]),
            shape_ptrs: vec![Cell::new(ptr::null()); len],
            shape_slots: vec![Cell::new(0); len],
            shape_pins: RefCell::new(vec![None; len]),
            accums,
            dict_gets,
            index_cmps,
            ranges,
            const_tuples,
            dead_bits,
            starts_with_native,
            live_clear_end,
            specializations: Cell::new(0),
            deopts: Cell::new(0),
        }
    }

    /// Public view of the adaptive instruction at `pc` (for tests and inspection).
    #[inline]
    pub fn instruction(&self, pc: usize) -> Op {
        self.code[pc].get().to_op(Op::Native)
    }

    /// Hot 16-byte executable instruction fetch.
    #[inline(always)]
    pub(crate) fn exec_op(&self, pc: usize) -> ExecOp {
        self.code[pc].get()
    }

    #[inline(always)]
    pub(crate) fn starts_with_native(&self) -> bool {
        self.starts_with_native
    }

    #[inline(always)]
    pub(crate) fn live_clear_end(&self) -> usize {
        self.live_clear_end
    }

    #[inline(always)]
    pub(crate) fn shape_ptr(&self, pc: usize) -> *const DictShape {
        self.shape_ptrs[pc].get()
    }

    #[inline(always)]
    pub(crate) fn shape_slot(&self, pc: usize) -> usize {
        self.shape_slots[pc].get() as usize
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn set_shape(&self, pc: usize, shape: &Rc<DictShape>, slot: usize) {
        let raw = Rc::as_ptr(shape);
        self.shape_pins.borrow_mut()[pc] = Some(shape.clone());
        self.shape_slots[pc].set(slot as u32);
        self.shape_ptrs[pc].set(raw);
    }

    #[inline(always)]
    pub(crate) fn accum(&self, idx: u32) -> &DictAccumPlan {
        &self.accums[idx as usize]
    }

    #[inline(always)]
    pub(crate) fn dict_get(&self, idx: u32) -> &DictGetPlan {
        &self.dict_gets[idx as usize]
    }

    #[inline(always)]
    pub(crate) fn const_tuple(&self, idx: u32) -> &Value {
        &self.const_tuples[idx as usize]
    }

    #[inline(always)]
    pub(crate) fn dead_bits(&self, pc: usize) -> u8 {
        self.dead_bits[pc]
    }

    #[inline(always)]
    pub(crate) fn index_cmp(&self, idx: u32) -> &IndexCmpPlan {
        &self.index_cmps[idx as usize]
    }

    #[inline(always)]
    pub(crate) fn range_plan(&self, idx: u32) -> &ForRangePlan {
        &self.ranges[idx as usize]
    }

    #[inline]
    pub(crate) fn ready(&self, pc: usize) -> bool {
        let n = self.warm[pc].get();
        if n > 0 {
            self.warm[pc].set(n - 1);
            false
        } else {
            true
        }
    }

    pub(crate) fn install(&self, pc: usize, op: ExecOp) {
        self.code[pc].set(op);
        self.specializations.set(self.specializations.get() + 1);
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn deopt(&self, proto: &Proto, pc: usize) -> Op {
        let misses = self.misses[pc].get().saturating_add(1).min(7);
        self.misses[pc].set(misses);
        self.warm[pc].set(WARMUP << misses);
        let orig = proto.code[pc];
        self.code[pc].set(ExecOp::from_op(orig));
        if !self.field_ptrs[pc].get().is_null() {
            self.field_ptrs[pc].set(ptr::null());
            self.field_pins.borrow_mut()[pc] = None;
        }
        if !self.shape_ptrs[pc].get().is_null() {
            self.shape_ptrs[pc].set(ptr::null());
            self.shape_pins.borrow_mut()[pc] = None;
        }
        self.deopts.set(self.deopts.get() + 1);
        orig
    }

    pub fn stats(&self) -> (u64, u64) {
        (self.specializations.get(), self.deopts.get())
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn cache_field(&self, pc: usize, ty: &Rc<RecordType>, field: &str) -> bool {
        if let Some(index) = ty.field_index(field) {
            let raw = Rc::as_ptr(ty);
            self.field_pins.borrow_mut()[pc] = Some(ty.clone());
            self.field_slots[pc].set(index as u32);
            self.field_ptrs[pc].set(raw);
            true
        } else {
            false
        }
    }

    #[inline(always)]
    pub(crate) fn field(&self, pc: usize, ty: &Rc<RecordType>) -> Option<usize> {
        let cached = self.field_ptrs[pc].get();
        if !cached.is_null() && Rc::as_ptr(ty) == cached {
            Some(self.field_slots[pc].get() as usize)
        } else {
            None
        }
    }

    pub(crate) fn binary(
        &self,
        proto: &Proto,
        pc: usize,
        op: Binary,
        d: Reg16,
        a: Reg16,
        b: Reg16,
        x: &Value,
        y: &Value,
    ) {
        if !self.ready(pc) {
            return;
        }
        use Binary::*;
        let specialized = match (x, y) {
            (Value::Int(_), Value::Int(_)) => match op {
                Add => ExecOp::IntAdd(d, a, b),
                Sub => ExecOp::IntSub(d, a, b),
                Mul => ExecOp::IntMul(d, a, b),
                FloorDiv => ExecOp::IntFloorDiv(d, a, b),
                Mod => ExecOp::IntMod(d, a, b),
                BitAnd => ExecOp::IntBitAnd(d, a, b),
                BitOr => ExecOp::IntBitOr(d, a, b),
                BitXor => ExecOp::IntBitXor(d, a, b),
                _ => return,
            },
            (Value::Float(_), Value::Float(_)) => match op {
                Add => ExecOp::FloatAdd(d, a, b),
                Sub => ExecOp::FloatSub(d, a, b),
                Mul => ExecOp::FloatMul(d, a, b),
                Div => ExecOp::FloatDiv(d, a, b),
                FloorDiv => ExecOp::FloatFloorDiv(d, a, b),
                Mod => ExecOp::FloatMod(d, a, b),
                Pow => ExecOp::FloatPow(d, a, b),
                _ => return,
            },
            (Value::Int(_), Value::Float(_)) | (Value::Float(_), Value::Int(_)) => match op {
                Add => ExecOp::FloatMixedAdd(d, a, b),
                Sub => ExecOp::FloatMixedSub(d, a, b),
                Mul => ExecOp::FloatMixedMul(d, a, b),
                Div => ExecOp::FloatMixedDiv(d, a, b),
                _ => return,
            },
            (Value::Str(_), Value::Str(_)) if op == Add => {
                crate::fuse::try_str_append_at(proto, pc, d, a, b)
                    .unwrap_or(ExecOp::TextAdd(d, a, b))
            }
            _ => return,
        };
        self.install(pc, specialized);
    }

    pub(crate) fn compare(
        &self,
        pc: usize,
        op: Compare,
        d: Reg16,
        a: Reg16,
        b: Reg16,
        x: &Value,
        y: &Value,
    ) {
        if !matches!(
            op,
            Compare::Eq | Compare::Ne | Compare::Lt | Compare::Le | Compare::Gt | Compare::Ge
        ) || !self.ready(pc)
        {
            return;
        }
        let specialized = match (x, y) {
            (Value::Int(_), Value::Int(_)) => ExecOp::CompareInt(op, d, a, b),
            (Value::Float(_), Value::Float(_)) => ExecOp::CompareFloat(op, d, a, b),
            (Value::Str(_), Value::Str(_)) => ExecOp::CompareText(op, d, a, b),
            _ => return,
        };
        self.install(pc, specialized);
    }
}

/// Collected only when explicitly enabled. Candidates are observed adjacent bytecode
/// sites, not guessed peepholes. A later fusion pass can use these counts and retain
/// original PCs/spans for each component and reject jumps into the second component.
#[derive(Debug, Default)]
pub struct Profile {
    previous: Option<(usize, usize, &'static str)>,
    pub instructions: HashMap<&'static str, u64>,
    pairs: HashMap<(&'static str, &'static str), u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuperinstructionCandidate {
    pub first: &'static str,
    pub second: &'static str,
    pub count: u64,
}

impl Profile {
    pub(crate) fn record(&mut self, proto: &Proto, pc: usize, op: Op) {
        let function = proto as *const Proto as usize;
        let name = op.name();
        *self.instructions.entry(name).or_default() += 1;
        if let Some((previous, at, first)) = self.previous {
            if previous == function && at + 1 == pc {
                *self.pairs.entry((first, name)).or_default() += 1;
            }
        }
        self.previous = Some((function, pc, name));
    }
    pub(crate) fn boundary(&mut self) {
        self.previous = None;
    }
    pub fn candidates(&self, minimum: u64) -> Vec<SuperinstructionCandidate> {
        let mut out: Vec<_> = self
            .pairs
            .iter()
            .filter(|(_, n)| **n >= minimum)
            .map(|((first, second), count)| SuperinstructionCandidate {
                first,
                second,
                count: *count,
            })
            .collect();
        out.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| (a.first, a.second).cmp(&(b.first, b.second)))
        });
        out
    }
}
