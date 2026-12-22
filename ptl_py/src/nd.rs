//! `numpy` arrays (placeholder until the array engine is wired in).
use crate::ast::{BinOp, CmpOp, UnOp};
use crate::sym::{s, Sym};
use crate::val::*;
use crate::vm::*;
pub struct Nd;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Dt;
pub const METHODS: &[&[Sym]] = &[];
fn no<T>(vm: &mut Vm) -> R<T> { vm.err(s::NotImplementedError, "arrays are not available") }
pub fn compare(vm: &mut Vm, _: CmpOp, _: &Val, _: &Val) -> R<Val> { no(vm) }
pub fn truth(vm: &mut Vm, _: &Val) -> R<bool> { no(vm) }
pub fn binop(vm: &mut Vm, _: BinOp, _: &Val, _: &Val, _: bool) -> R<Option<Val>> { no(vm) }
pub fn unary(vm: &mut Vm, _: UnOp, _: &Val) -> R<Val> { no(vm) }
pub fn getattr(vm: &mut Vm, _: &Val, _: Sym) -> R<Option<Val>> { no(vm) }
pub fn setattr(vm: &mut Vm, _: &Val, _: Sym, _: Val) -> R<()> { no(vm) }
pub fn getitem(vm: &mut Vm, _: &Val, _: &Val) -> R<Val> { no(vm) }
pub fn setitem(vm: &mut Vm, _: &Val, _: &Val, _: Val) -> R<()> { no(vm) }
pub fn iter(vm: &mut Vm, _: &Val) -> R<Val> { no(vm) }
pub fn iterable(_: &mut Vm, _: &Val) -> bool { false }
pub fn len(vm: &mut Vm, _: &Val) -> R<usize> { no(vm) }
pub fn text(vm: &mut Vm, _: &Val, _: bool) -> R<String> { no(vm) }
pub fn item(vm: &mut Vm, _: &Val) -> R<Val> { no(vm) }
pub fn contains(vm: &mut Vm, _: &Val, _: &Val) -> R<bool> { no(vm) }
pub fn dtype_eq(vm: &mut Vm, _: &Val, _: &Val) -> R<Val> { no(vm) }
pub fn abs(vm: &mut Vm, _: &Val) -> R<Val> { no(vm) }
pub fn round(vm: &mut Vm, _: &Val, _: Option<&Val>) -> R<Val> { no(vm) }
pub fn construct(vm: &mut Vm, _: Bt, _: &[Val], _: Kw) -> R<Val> { no(vm) }
pub fn method(vm: &mut Vm, _: &Val, _: Sym, _: &[Val], _: Kw) -> R<Option<Val>> { no(vm) }
pub fn copy(_: &Nd) -> Nd { Nd }
