//! How IR types map to machine slots and to element memory (see [`crate::abi`]).

use crate::abi::{SlotKind, LIST_DATA, MAX_LIST_BYTES};
use crate::ir::*;

/// One machine slot of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    I64,
    F64,
    Bool,
    /// Tag of `T | None` (1 = present).
    Tag,
    List(TyRef),
    Handle(HandleTy),
    Tensor,
}

impl Slot {
    pub fn is_rc(self) -> bool {
        matches!(self, Slot::List(_) | Slot::Handle(_) | Slot::Tensor)
    }
    /// Bytes in element memory (also the alignment).
    pub fn size(self) -> usize {
        match self {
            Slot::Bool | Slot::Tag => 1,
            _ => 8,
        }
    }
}

/// The slots of a value of type `t`, in order.
pub fn slots(m: &Module, t: Ty) -> Vec<Slot> {
    let mut v = Vec::new();
    push_slots(m, t, &mut v);
    v
}

fn push_slots(m: &Module, t: Ty, out: &mut Vec<Slot>) {
    match t {
        Ty::I64 => out.push(Slot::I64),
        Ty::F64 => out.push(Slot::F64),
        Ty::Bool => out.push(Slot::Bool),
        Ty::Rec(r) => {
            for (_, ft) in &m.record(r).fields {
                push_slots(m, *ft, out);
            }
        }
        Ty::List(e) => out.push(Slot::List(e)),
        Ty::Opt(e) => {
            out.push(Slot::Tag);
            push_slots(m, m.ty(e), out);
        }
        Ty::Handle(h) => out.push(Slot::Handle(h)),
        Ty::Tensor(..) => out.push(Slot::Tensor),
    }
}

/// Byte offsets of the slots inside an element, and the element size.
pub fn mem_layout(slots: &[Slot]) -> (Vec<usize>, usize) {
    let mut off = 0usize;
    let mut align = 1usize;
    let mut offs = Vec::with_capacity(slots.len());
    for s in slots {
        let n = s.size();
        off = off.next_multiple_of(n);
        offs.push(off);
        off += n;
        align = align.max(n);
    }
    (offs, off.next_multiple_of(align).max(1))
}

/// Element size of `list[t]`.
pub fn elem_size(m: &Module, t: Ty) -> usize {
    mem_layout(&slots(m, t)).1
}

/// Would a list of `n` elements of type `t` exceed the allocation limit (`Memory` error)?
pub fn list_too_big(m: &Module, t: Ty, n: usize) -> bool {
    match n.checked_mul(elem_size(m, t)).and_then(|b| b.checked_add(LIST_DATA as usize)) {
        Some(b) => b > MAX_LIST_BYTES,
        None => true,
    }
}

/// Runtime slot kinds of a slot list (handle retain/release functions supplied by `handle`).
pub fn slot_kinds(slots: &[Slot], handle: &dyn Fn(HandleTy) -> SlotKind) -> Vec<SlotKind> {
    slots
        .iter()
        .map(|s| match s {
            Slot::I64 => SlotKind::I64,
            Slot::F64 => SlotKind::F64,
            Slot::Bool => SlotKind::Bool,
            Slot::Tag => SlotKind::Tag,
            Slot::List(_) => SlotKind::List,
            Slot::Handle(h) => handle(*h),
            Slot::Tensor => SlotKind::Tensor,
        })
        .collect()
}
