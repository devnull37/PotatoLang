//! P2: a lazy executable copy, guarded monomorphic sites, and opt-in pair profiles.
//! No Value is cached: globals and closure captures are always read afresh. Record
//! shapes are retained with Rc so a freed declaration cannot cause an ABA cache hit.
use crate::bytecode::{Binary, Compare, Op, Proto};
use ptl_rt::{RecordType, Value};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc};

const WARMUP: u16 = 8;
#[derive(Debug)]
pub struct Adaptive {
    code: Vec<Cell<Op>>,
    warm: Vec<Cell<u16>>,
    misses: Vec<Cell<u8>>,
    fields: Vec<RefCell<Option<(Rc<RecordType>, usize)>>>,
    specializations: Cell<u64>,
    deopts: Cell<u64>,
}
impl Adaptive {
    pub fn new(proto: &Proto) -> Self {
        Self { code: proto.code.iter().copied().map(Cell::new).collect(),
            warm: vec![Cell::new(WARMUP); proto.code.len()],
            misses: vec![Cell::new(0); proto.code.len()],
            fields: (0..proto.code.len()).map(|_| RefCell::new(None)).collect(),
            specializations: Cell::new(0), deopts: Cell::new(0) }
    }
    #[inline] pub fn instruction(&self, pc: usize) -> Op { self.code[pc].get() }
    #[inline] pub(crate) fn ready(&self, pc: usize) -> bool {
        let n = self.warm[pc].get();
        if n > 0 { self.warm[pc].set(n - 1); false } else { true }
    }
    pub(crate) fn install(&self, pc: usize, op: Op) {
        self.code[pc].set(op);
        self.specializations.set(self.specializations.get() + 1);
    }
    pub(crate) fn deopt(&self, proto: &Proto, pc: usize) -> Op {
        let misses = self.misses[pc].get().saturating_add(1).min(7);
        self.misses[pc].set(misses);
        self.warm[pc].set(WARMUP << misses);
        self.code[pc].set(proto.code[pc]);
        *self.fields[pc].borrow_mut() = None;
        self.deopts.set(self.deopts.get() + 1);
        proto.code[pc]
    }
    pub fn stats(&self) -> (u64, u64) { (self.specializations.get(), self.deopts.get()) }
    pub(crate) fn cache_field(&self, pc: usize, ty: &Rc<RecordType>, field: &str) -> bool {
        if let Some(index) = ty.field_index(field) {
            *self.fields[pc].borrow_mut() = Some((ty.clone(), index)); true
        } else { false }
    }
    #[inline] pub(crate) fn field(&self, pc: usize, ty: &Rc<RecordType>) -> Option<usize> {
        self.fields[pc].borrow().as_ref().and_then(|(shape, index)| Rc::ptr_eq(shape, ty).then_some(*index))
    }
    pub(crate) fn binary(&self, pc: usize, op: Binary, d: u32, a: u32, b: u32, x: &Value, y: &Value) {
        if !self.ready(pc) { return; }
        use Binary::*;
        let specialized = match (x, y) {
            (Value::Int(_), Value::Int(_)) => match op {
                Add => Op::IntAdd(d,a,b), Sub => Op::IntSub(d,a,b), Mul => Op::IntMul(d,a,b),
                FloorDiv => Op::IntFloorDiv(d,a,b), Mod => Op::IntMod(d,a,b),
                BitAnd => Op::IntBitAnd(d,a,b), BitOr => Op::IntBitOr(d,a,b), BitXor => Op::IntBitXor(d,a,b),
                _ => return,
            },
            (Value::Float(_), Value::Float(_)) => match op {
                Add => Op::FloatAdd(d,a,b), Sub => Op::FloatSub(d,a,b), Mul => Op::FloatMul(d,a,b),
                Div => Op::FloatDiv(d,a,b), FloorDiv => Op::FloatFloorDiv(d,a,b),
                Mod => Op::FloatMod(d,a,b), Pow => Op::FloatPow(d,a,b), _ => return,
            },
            (Value::Str(_), Value::Str(_)) if op == Add => Op::TextAdd(d,a,b),
            _ => return,
        };
        self.install(pc, specialized);
    }
    pub(crate) fn compare(&self, pc: usize, op: Compare, d: u32, a: u32, b: u32, x: &Value, y: &Value) {
        if !matches!(op, Compare::Eq | Compare::Ne | Compare::Lt | Compare::Le | Compare::Gt | Compare::Ge) || !self.ready(pc) { return; }
        let specialized = match (x,y) {
            (Value::Int(_),Value::Int(_)) => Op::CompareInt(op,d,a,b),
            (Value::Float(_),Value::Float(_)) => Op::CompareFloat(op,d,a,b),
            (Value::Str(_),Value::Str(_)) => Op::CompareText(op,d,a,b),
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
                *self.pairs.entry((first,name)).or_default() += 1;
            }
        }
        self.previous = Some((function,pc,name));
    }
    pub(crate) fn boundary(&mut self) { self.previous = None; }
    pub fn candidates(&self, minimum: u64) -> Vec<SuperinstructionCandidate> {
        let mut out: Vec<_> = self.pairs.iter().filter(|(_,n)| **n >= minimum)
            .map(|((first,second),count)| SuperinstructionCandidate { first,second,count:*count }).collect();
        out.sort_by(|a,b| b.count.cmp(&a.count).then_with(|| (a.first,a.second).cmp(&(b.first,b.second))));
        out
    }
}
