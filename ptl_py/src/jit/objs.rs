//! Attributes, methods, new instances, closures, dicts, sets, strings: what typed bytecode does
//! with objects.
use super::gen::{heap, mf, nests, Bail, Gen, Rs, State, DEAD, G, T, V};
use super::host::{leaf, nat, BINOPS, CMPS};
use super::{tag, Known, Why, W_BADINIT, W_TRUTH};
use crate::ast::{BinOp, CmpOp};
use crate::comp::{Op, Reg, CONST, SCRATCH};
use crate::sym::{s, Sym};
use crate::val::*;
use ptl_pyjit::condcodes::IntCC;
use ptl_pyjit::ir::{Block, MemFlagsData, StackSlotData, StackSlotKind, Value};
use ptl_pyjit::{off, types, InstBuilder};
use std::rc::Rc;

/// What follows a call.
#[derive(Clone, Copy, PartialEq)]
pub enum Post { Plain, /// `__init__`: None, which nobody gets.
    Init, /// The method of an operator with these operands: it may answer NotImplemented (then `nat::REST`).
    Rest(u64, V, V), /// Nobody gets the result.
    Drop }
/// A compiled function and what a call of it needs.
#[derive(Clone, Copy)]
pub struct Callee { pub id: ptl_pyjit::FuncId, pub regs: u16, /// The function object, when it has cells.
    pub func: Option<Value>, /// The registers for `*args` and `**kwargs` hold something.
    pub extra: bool }

/// The shape of an instance, or the first shape of a class, that a parameter is known to have.
fn root_of(k: Known) -> u32 { match k { Known::Shape(k) | Known::User(k) => k, _ => 0 } }

impl Gen<'_, '_, '_> {
    // ------------------------------------------------------------------------------- slow twins

    /// Leave after this instruction unless `ok`.
    pub fn need_after(&mut self, ok: Value) {
        let x = self.exit(self.pc + 1, Why::Guard, self.rest, None);
        let c = self.b.create_block();
        self.b.ins().brif(ok, c, &[], x, &[]);
        self.go(c);
    }
    /// Fill block `cold`: from state `before` the interpreter does `op`, then control joins the
    /// fast path at `end`, whose state is the current one. `d`: the result and its tag there.
    /// `code`: the instruction may run Python code.
    pub fn twin(&mut self, op: Op, cold: Block, end: Block, before: State, d: Option<(Reg, u8)>, code: bool) -> G<()> {
        self.b.ins().jump(end, &[]);
        let after = std::mem::replace(&mut self.st, before);
        self.go(cold);
        self.slow(op, None)?;
        if let Some((d, t)) = d { if t < tag::POLY { let l = self.loc(d); self.refetch(l, t); } }
        if code { for l in self.n..self.st.len() { if let T::Tag(t) = after[l].t { self.refetch(l, t); if after[l].known != Known::No { self.recheck(l, t, after[l].known) } } } }
        for l in 0..self.st.len() { if self.st[l].dirty && !after[l].dirty && matches!(after[l].t, T::Tag(_)) { self.send_home(l)? } }
        self.b.ins().jump(end, &[]);
        let slow = std::mem::replace(&mut self.st, after);
        for (a, b) in self.st.iter_mut().zip(slow) { a.heapy |= b.heapy; if code && matches!(a.known, Known::Shape(_)) { a.known = Known::No } }
        if code { self.fresh = false }
        self.go(end);
        Ok(())
    }
    /// The value of `l` is at home: take it from there again, as a `t`.
    fn refetch(&mut self, l: usize, t: u8) {
        let (h, o) = self.home(l);
        let x = self.load(types::I64, h, o);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, x, t as i64);
        self.need_after(ok);
        if t > tag::NONE { let v = self.load(if t == tag::FLOAT { types::F64 } else { types::I64 }, h, o + 8); self.put(l, t, v) }
    }
    fn recheck(&mut self, l: usize, t: u8, k: Known) {
        if t <= tag::NONE { return }
        let v = self.get(l, t);
        let ok = match k {
            Known::Code(k) => { let at = self.c.ext_code(k); let have = self.load(types::I64, v, self.at.rc + self.at.func_code); let want = self.load(types::I64, self.ext, at as i32 * 8); self.b.ins().icmp(IntCC::Equal, have, want) }
            Known::User(k) => { let w = self.class_ptr(k); self.b.ins().icmp(IntCC::Equal, v, w) }
            Known::Bound(k) => { let w = self.bound_ptr(k); self.b.ins().icmp(IntCC::Equal, v, w) }
            Known::Class(c) => { let w = self.builtin_ptr(c); self.b.ins().icmp(IntCC::Equal, v, w) }
            Known::Native(n) | Known::Module(n) => self.b.ins().icmp_imm_u(IntCC::Equal, v, n as i64),
            _ => return,
        };
        self.need_after(ok);
    }

    // ---------------------------------------------------------------------------------- helpers

    fn word(&mut self, v: V) -> Value { if v.t == tag::FLOAT { self.b.ins().bitcast(types::I64, MemFlagsData::new(), v.v) } else { v.v } }
    /// Tag and bits of a value; also of one whose type is not known here (it is at home).
    pub fn open(&mut self, v: V) -> (Value, Value) {
        if v.t != tag::POLY { return (self.k(v.t as i64), self.word(v)) }
        let (h, o) = self.home(v.loc);
        let t = self.load(types::I64, h, o);
        self.need(t);
        (t, self.load(types::I64, h, o + 8))
    }
    /// Call small helper `i` on up to three values.
    pub fn leaf(&mut self, i: usize, w: u64, a: &[V]) -> Value {
        let f = match self.leafs[i] { Some(f) => f, None => { let id = self.c.eng.imports.leaf[i]; let Some(f) = self.c.eng.import(id, self.b.func) else { return self.ctx }; self.leafs[i] = Some(f); f } };
        let mut tags = w << 24;
        let mut open = None;
        let mut ps = vec![self.ctx, self.ctx];
        for (k, v) in a.iter().enumerate() {
            let (t, w) = self.open(*v);
            ps.push(w);
            if v.t != tag::POLY { tags |= u64::from(v.t) << (8 * k); continue }
            let t = self.b.ins().ishl_imm_u(t, 8 * k as i64);
            open = Some(match open { Some(o) => self.b.ins().bor(o, t), None => t });
        }
        ps[1] = self.k(tags as i64);
        if let Some(o) = open { ps[1] = self.b.ins().bor(ps[1], o) }
        while ps.len() < 5 { let z = self.k(0); ps.push(z) }
        let c = self.b.ins().call(f, &ps);
        self.b.inst_results(c)[0]
    }
    /// The engine sees the exact count: a block is paid for when it starts, and `rest` of it is
    /// still to come.
    pub fn fuel_out(&mut self) { let f = self.b.use_var(self.fuel); let f = if self.rest > 0 { self.b.ins().iadd_imm_s(f, self.rest) } else { f }; self.store(f, self.ctx, off::FUEL) }
    pub fn fuel_in(&mut self) { let f = self.load(types::I64, self.ctx, off::FUEL); let f = if self.rest > 0 { self.b.ins().iadd_imm_s(f, -self.rest) } else { f }; self.b.def_var(self.fuel, f) }
    /// Call the engine with borrowed values; its answer is the status.
    pub fn send(&mut self, what: u64, a: &[V]) -> G<Value> {
        let f = match self.nativef { Some(f) => f, None => { let id = self.c.eng.imports.native; let f = self.c.eng.import(id, self.b.func).ok_or(Bail("import"))?; self.nativef = Some(f); f } };
        // (one place for all calls of the function: it is in use only while one of them runs)
        let size = a.len().max(1) as u32 * 16;
        let slot = match self.argv {
            Some((s, have)) => { if have < size { self.b.func.sized_stack_slots[s].size = size; self.argv = Some((s, size)) } s }
            None => { let s = self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, size, 3)); self.argv = Some((s, size)); s }
        };
        for (i, v) in a.iter().enumerate() {
            let (t, w) = self.open(*v);
            self.b.ins().stack_store(types::I64, t, slot, i as i32 * 16);
            self.b.ins().stack_store(types::I64, w, slot, i as i32 * 16 + 8);
        }
        let p = self.b.ins().stack_addr(types::I64, slot, 0);
        self.fuel_out();
        let (w, n) = (self.k(what as i64), self.k(a.len() as i64));
        let c = self.b.ins().call(f, &[self.ctx, w, p, n]);
        Ok(self.b.inst_results(c)[0])
    }
    /// A native call on borrowed values. The result goes to `d`; `false`: not here.
    /// `own`: something may be released (or Python code run) meanwhile.
    pub fn native(&mut self, op: Op, d: Option<Reg>, what: u64, a: &[V], own: bool, temps: (Reg, usize)) -> G<()> {
        if own { self.own_all() }
        let r = self.send(what, a)?;
        // declined: the interpreter does it. An error: leave with it.
        let before = self.st.clone();
        let (odd, cold, fine, end) = (self.cold(), self.cold(), self.b.create_block(), self.b.create_block());
        self.b.ins().brif(r, odd, &[], fine, &[]);
        self.go(odd);
        let f = self.load(types::I64, self.ctx, off::FUEL);
        let x = self.exit(self.pc + 1, Why::Other, 0, Some(f));
        let e = self.b.ins().icmp_imm_u(IntCC::Equal, r, 1);
        let bad = self.b.create_block();
        self.b.ins().brif(e, cold, &[], bad, &[]);
        self.go(bad);
        self.failed(r, x, Some(f))?;
        self.go(fine);
        self.fuel_in();
        self.used(temps.0, temps.1);
        let want = self.p.fb[self.pc][1];
        let Some(d) = d else { return self.twin(op, cold, end, before, None, true) };
        let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
        self.result(d, t, v, want);
        let l = self.loc(d);
        let got = match self.st[l].t { T::Tag(t) => t, _ => tag::POLY };
        self.twin(op, cold, end, before, Some((d, got)), true)
    }
    /// Give `d` a value that comes with its reference, and expect tag `want`.
    pub fn result(&mut self, d: Reg, t: Value, v: Value, want: u8) {
        if want >= tag::POLY || want == tag::UNB { return self.def_any(d, t, v, true, tag::POLY) }
        if want >= tag::STR {
            self.def_any(d, t, v, true, want);
            let ok = self.b.ins().icmp_imm_u(IntCC::Equal, t, want as i64);
            self.need_after(ok);
            let l = self.loc(d);
            self.put(l, want, v);
            self.st[l] = Rs { t: T::Tag(want), dirty: false, heapy: true, pinned: false, pred: want, known: Known::No };
            return;
        }
        let (yes, no) = (self.b.create_block(), self.cold());
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, t, want as i64);
        self.b.ins().brif(ok, yes, &[], no, &[]);
        self.go(no);
        let keep = self.st.clone();
        self.def_any(d, t, v, true, tag::POLY);
        let x = self.exit(self.pc + 1, Why::Guard, self.rest, None);
        self.b.ins().jump(x, &[]);
        self.st = keep;
        self.go(yes);
        let v = if want == tag::FLOAT { self.b.ins().bitcast(types::F64, MemFlagsData::new(), v) } else { v };
        self.def(d, want, v, Known::No);
    }
    /// `d` = the borrowed value at address `p`, or, when `p` is 0, what the interpreter finds.
    fn found(&mut self, op: Op, d: Reg, p: Value, want: u8, code: bool, paid: bool) -> G<()> {
        let before = self.st.clone();
        let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
        self.b.ins().brif(p, yes, &[], cold, &[]);
        self.go(yes);
        self.element(d, p, want);
        // (an exit in `element` does it all again, so the charge counts only now)
        if paid { self.fuel_in() }
        let l = self.loc(d);
        let got = match self.st[l].t { T::Tag(t) => t, _ => tag::POLY };
        self.twin(op, cold, end, before, Some((d, got)), code)
    }
    /// Do `op` in the interpreter when `odd`, else go on.
    pub fn or_slow(&mut self, op: Op, odd: Value, code: bool, paid: bool) -> G<()> {
        let before = self.st.clone();
        let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
        self.b.ins().brif(odd, cold, &[], yes, &[]);
        self.go(yes);
        if paid { self.fuel_in() }
        self.twin(op, cold, end, before, None, code)
    }
    /// Put `v` at address `p` of object `of`, and release what was there. `reg`: address of the
    /// word that says that the object is known to the cycle registry.
    pub fn replace(&mut self, op: Op, p: Value, of: V, v: V, reg: Value) -> G<()> {
        let before = self.st.clone();
        let (cold, end) = (self.cold(), self.b.create_block());
        if nests(v.t) {
            let r = self.b.ins().load(types::I32, mf(), reg, 0);
            self.noted(r, of, v);
        }
        let (t, w) = (self.k(v.t as i64), self.word(v));
        let old = self.load(types::I64, p, 0);
        let (counted, store) = (self.b.create_block(), self.b.create_block());
        let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, old, tag::STR as i64);
        self.b.ins().brif(c, counted, &[], store, &[]);
        self.go(counted);
        let q = self.load(types::I64, p, 8);
        let n = self.load(types::I64, q, 0);
        // the last reference: what borrows it must get its own first
        let one = self.b.ins().icmp_imm_u(IntCC::Equal, n, 1);
        let more = self.b.create_block();
        self.b.ins().brif(one, cold, &[], more, &[]);
        self.go(more);
        let n = self.b.ins().iadd_imm_s(n, -1);
        if heap(v.t) { self.inc(v.v) }
        let n = if heap(v.t) { let m = self.load(types::I64, q, 0); self.b.ins().iadd_imm_s(m, -1) } else { n };
        self.store(n, q, 0);
        self.store(t, p, 0);
        self.store(w, p, 8);
        self.b.ins().jump(end, &[]);
        self.go(store);
        if heap(v.t) { self.inc(v.v) }
        self.store(t, p, 0);
        self.store(w, p, 8);
        self.twin(op, cold, end, before, None, false)
    }

    /// `d = type(x)`; `false`: not here.
    pub fn type_of(&mut self, d: Reg, sr: Reg, x: V) -> G<bool> {
        let Some(k) = self.shape(x) else { return Ok(false) };
        let Some(class) = self.vm.st.shapes.get(k).map(|s| s.class.clone()).filter(|c| c.root.get() != 0) else { return Ok(false) };
        let v = self.c.ext_val(&Val::Class(class.clone()));
        let v = self.load(types::I64, self.ext, v as i32 * 8);
        self.used(sr, 2);
        self.def(d, tag::CLASS, v, Known::User(class.root.get()));
        Ok(true)
    }
    /// `r` is 0: the cycle registry does not know object `of` yet, which gets `v` now.
    fn noted(&mut self, r: Value, of: V, v: V) {
        let (odd, next) = (self.cold(), self.b.create_block());
        self.b.ins().brif(r, next, &[], odd, &[]);
        self.go(odd);
        self.leaf(leaf::NOTE, 0, &[of, v]);
        self.b.ins().jump(next, &[]);
        self.go(next);
    }

    // ------------------------------------------------------------------------------- attributes

    /// The shape of instance `x`, checked: from what is known, or what was seen here.
    fn shape(&mut self, x: V) -> Option<u32> {
        if let Known::Shape(k) = x.known { return Some(k) }
        let k = match self.p.sites.get(&(self.pc as u32)) { Some(s) if s.shapes.len() == 1 && !s.many => s.shapes[0], _ => return None };
        self.is_shape(x, k);
        Some(k)
    }
    /// The same for the second operand.
    fn shape_right(&mut self, x: V) -> Option<u32> {
        if let Known::Shape(k) = x.known { return Some(k) }
        let k = match self.p.sites.get(&(self.pc as u32)) { Some(s) if s.right.len() == 1 && s.right[0] != 0 => s.right[0], _ => return None };
        self.is_shape(x, k);
        Some(k)
    }
    fn is_shape(&mut self, x: V, k: u32) {
        let have = self.b.ins().load(types::I32, mf(), x.v, self.at.rc + self.at.shape);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, have, k as i64);
        // (an instance from before anybody asked has no number yet)
        let (odd, end) = (self.cold(), self.b.create_block());
        self.b.ins().brif(ok, end, &[], odd, &[]);
        self.go(odd);
        let r = self.leaf(leaf::SHAPE, 0, &[V { t: tag::INST, ..x }]);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, r, k as i64);
        self.need(ok);
        self.b.ins().jump(end, &[]);
        self.go(end);
        if x.loc < self.st.len() && self.st[x.loc].t == T::Tag(tag::INST) { self.st[x.loc].known = Known::Shape(k) }
    }
    /// No class changed since the code was made (once after each call).
    fn trust(&mut self) {
        if self.fresh { return }
        let v = self.load(types::I64, self.ctx, off::STALE);
        let x = self.exit(self.pc, Why::Stale, self.rest + 1, None);
        let c = self.b.create_block();
        self.b.ins().brif(v, x, &[], c, &[]);
        self.go(c);
        self.fresh = true;
    }
    fn attrs(&mut self, i: Value) -> Value { self.load(types::I64, i, self.at.rc + self.at.attrs + self.at.vec_ptr) }
    fn attr_reg(&mut self, i: Value) -> Value { self.b.ins().iadd_imm_u(i, (self.at.rc + self.at.inst_reg) as i64) }
    pub fn get_attr(&mut self, op: Op, d: Reg, a: Reg, n: Sym, fb: [u8; 4]) -> G<()> {
        let x = self.read(a, fb[2])?;
        if x.t == tag::MODULE { return self.module_attr(op, d, x, n) }
        if x.t == tag::CLASS {
            let r = self.leaf(leaf::CLASS_GET, n as u64, &[x]);
            let before = self.st.clone();
            let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
            self.b.ins().brif(r, yes, &[], cold, &[]);
            self.go(yes);
            let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
            self.result(d, t, v, fb[1]);
            let l = self.loc(d);
            let got = match self.st[l].t { T::Tag(t) => t, _ => tag::POLY };
            return self.twin(op, cold, end, before, Some((d, got)), true);
        }
        if x.t != tag::INST { return self.slow(op, None) }
        let Some(k) = self.shape(x) else { return self.slow(op, None) };
        let Some(class) = self.vm.st.shapes.get(k).map(|s| s.class.clone()) else { return self.slow(op, None) };
        let f = self.c.fact(self.vm, &class, n);
        if f.getattribute { return self.slow(op, None) }
        if n == s::__class__ && f.val.is_none() && self.vm.st.shapes.find(k, n).is_none() && class.root.get() != 0 {
            self.trust();
            let v = self.c.ext_val(&Val::Class(class.clone()));
            let v = self.load(types::I64, self.ext, v as i32 * 8);
            self.def(d, tag::CLASS, v, Known::User(class.root.get()));
            return Ok(());
        }
        if let Some(i) = self.vm.st.shapes.find(k, n) {
            if f.desc { return self.slow(op, None) }
            self.trust();
            let p = self.attrs(x.v);
            let p = self.b.ins().iadd_imm_u(p, (i as i32 * self.at.attr_size + self.at.attr_val) as i64);
            let mut want = fb[1];
            if want == tag::UNB { want = tag::POLY }
            self.element(d, p, want);
            return Ok(());
        }
        match &f.val {
            // a property: its getter is a call
            Some(Val::Other(o)) => {
                let Other::Property { get: Val::Func(g), .. } = &o.o else { return self.slow(op, None) };
                // (an AttributeError of the getter is a question for `__getattr__`)
                if self.c.fact(self.vm, &class, s::__getattr__).val.is_some() { return self.slow(op, None) }
                // (register `a` keeps the instance alive; a global could get another value meanwhile)
                if g.closure.is_empty() && g.code.code().nfree > 0 { return self.slow(op, None) }
                let Some(mut c) = self.c.callee_of(&g.code, &[(tag::INST, k)]) else { return self.slow(op, None) };
                self.trust();
                if g.code.code().nfree > 0 { let gv = self.c.ext_val(&Val::Func(g.clone())); c.func = Some(self.load(types::I64, self.ext, gv as i32 * 8)) }
                let (_, temps) = self.hold(&[x]);
                self.call_native(d, temps, &[V { known: Known::Shape(k), ..x }], c, Post::Plain)
            }
            Some(v) if !matches!(v, Val::Func(_) | Val::NMethod(_) | Val::Inst(_)) => {
                self.trust();
                let r = self.leaf(leaf::CLASS_ATTR, n as u64, &[x]);
                self.need(r);
                let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
                self.result(d, t, v, fb[1]);
                Ok(())
            }
            _ => self.slow(op, None),
        }
    }
    /// A name of a module, when it is a native function or a number now: checked each time.
    fn module_attr(&mut self, op: Op, d: Reg, x: V, n: Sym) -> G<()> {
        let Some((t, v)) = self.module_item(x, n)? else { return self.slow(op, None) };
        let known = match self.module_value(x, n) { Some(Val::NFunc(i)) => Known::Native(i), _ => Known::No };
        self.def(d, t, v, known);
        Ok(())
    }
    fn module_value(&mut self, x: V, n: Sym) -> Option<Val> {
        let Known::Module(m) = x.known else { return None };
        let md = &self.vm.st.mods[m as usize];
        md.get(n).cloned()
    }
    fn module_item(&mut self, x: V, n: Sym) -> G<Option<(u8, Value)>> {
        let Known::Module(m) = x.known else { return Ok(None) };
        let Some(v) = self.module_value(x, n) else { return Ok(None) };
        if !matches!(v, Val::NFunc(_) | Val::Float(_) | Val::Int(_)) { return Ok(None) }
        let slot = self.vm.st.mods[m as usize].slot(n);
        self.c.use_module(m as u32);
        let t = self.load(types::I64, self.ctx, off::GLOBALS);
        let g = self.load(types::I64, t, m as i32 * 8);
        let have = self.load(types::I64, g, slot as i32 * 16);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, have, v.tag() as i64);
        self.need(ok);
        let r = self.load(if v.tag() == tag::FLOAT { types::F64 } else { types::I64 }, g, slot as i32 * 16 + 8);
        if let Val::NFunc(i) = v { let ok = self.b.ins().icmp_imm_u(IntCC::Equal, r, i as i64); self.need(ok) }
        Ok(Some((v.tag(), r)))
    }
    pub fn set_attr(&mut self, op: Op, a: Reg, v: Reg, n: Sym, fb: [u8; 4]) -> G<()> {
        let x = self.read(a, fb[2])?;
        if x.t != tag::INST { return self.slow(op, None) }
        let v = self.read(v, fb[1])?;
        if v.t >= tag::POLY || v.t == tag::UNB { return self.slow(op, None) }
        let Some(k) = self.shape(x) else { return self.slow(op, None) };
        let Some((class, len)) = self.vm.st.shapes.get(k).map(|s| (s.class.clone(), s.keys.len())) else { return self.slow(op, None) };
        let f = self.c.fact(self.vm, &class, n);
        if let (false, true, Some(Val::Other(o))) = (f.setattr, f.desc, &f.val) { if let Other::Property { set: Val::Func(g), .. } = &o.o {
            let x = V { known: Known::Shape(k), ..x };
            // (where the result of a setter goes that leaves its machine code)
            let d = self.n - SCRATCH as usize + 2 - (x.loc < self.n || v.loc < self.n || v.loc == usize::MAX) as usize;
            if d < self.n - 1 && self.operator(d as Reg, g, &[x, v], Post::Drop)? { return Ok(()) }
        } }
        if f.desc || f.setattr { return self.slow(op, None) }
        if let Some(i) = self.vm.st.shapes.find(k, n) {
            self.trust();
            let p = self.attrs(x.v);
            let p = self.b.ins().iadd_imm_u(p, (i as i32 * self.at.attr_size + self.at.attr_val) as i64);
            let reg = self.attr_reg(x.v);
            return self.replace(op, p, x, v, reg);
        }
        // a new attribute that an instance of this shape got before
        let Some(k2) = self.vm.st.shapes.known_step(k, n) else { return self.slow(op, None) };
        if len >= 24 || k2 == 0 { return self.slow(op, None) }
        self.trust();
        let before = self.st.clone();
        let (cold, end) = (self.cold(), self.b.create_block());
        if nests(v.t) {
            let r = self.b.ins().load(types::I32, mf(), x.v, self.at.rc + self.at.inst_reg);
            self.noted(r, x, v);
        }
        let o = self.at.rc + self.at.attrs;
        let cap = self.load(types::I64, x.v, o + self.at.vec_cap);
        let room = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, cap, len as i64);
        let next = self.b.create_block();
        self.b.ins().brif(room, next, &[], cold, &[]);
        self.go(next);
        if heap(v.t) { self.inc(v.v) }
        let p = self.attrs(x.v);
        let e = len as i32 * self.at.attr_size;
        let key = self.b.ins().iconst(types::I32, n as i64);
        self.store(key, p, e + self.at.attr_key);
        let (t, w) = (self.k(v.t as i64), self.word(v));
        self.store(t, p, e + self.at.attr_val);
        self.store(w, p, e + self.at.attr_val + 8);
        let m = self.k(len as i64 + 1);
        self.store(m, x.v, o + self.at.vec_len);
        let sh = self.b.ins().iconst(types::I32, k2 as i64);
        self.store(sh, x.v, self.at.rc + self.at.shape);
        // other names of the same instance have the new shape too
        for r in &mut self.st { if matches!(r.known, Known::Shape(_)) { r.known = Known::No } }
        if x.loc < self.st.len() && self.st[x.loc].t == T::Tag(tag::INST) { self.st[x.loc].known = Known::Shape(k2) }
        self.twin(op, cold, end, before, None, false)
    }

    // ------------------------------------------------------------------------------------ calls

    /// The arguments of a call laid out as the parameters of `code`: positions, names, defaults.
    fn arrange(&mut self, code: &Rc<CodeRt>, func: Option<(&Rc<FuncObj>, Value)>, mut pos: Vec<V>, kws: &[(Sym, V)]) -> G<Option<Vec<V>>> {
        let c = code.code();
        let (np, nk) = (c.npos as usize, c.nkwonly as usize);
        let odd = c.vararg || c.kwarg;
        if c.is_gen || c.is_async || pos.len() > np && !c.vararg { return Ok(None) }
        if pos.len() == np && nk == 0 && kws.is_empty() && !odd { return Ok(Some(pos)) }
        let more = if pos.len() > np { pos.split_off(np) } else { vec![] };
        let mut named = vec![];
        let given = pos.len();
        let mut all: Vec<Option<V>> = pos.drain(..).map(Some).collect();
        all.resize(np + nk, None);
        for (n, v) in kws {
            let Some(i) = c.params[c.npos_only as usize..np + nk].iter().position(|p| p == n) else {
                if !c.kwarg || named.iter().any(|x: &(Sym, V)| x.0 == *n) { return Ok(None) }
                named.push((*n, *v));
                continue;
            };
            let i = i + c.npos_only as usize;
            if i < given || all[i].is_some() { return Ok(None) }
            all[i] = Some(*v);
        }
        if all[np..].iter().any(Option::is_none) { return Ok(None) }
        if all[..np].iter().any(Option::is_none) {
            let Some((f, p)) = func else { return Ok(None) };
            let defs = f.defaults.borrow();
            if defs.len() > np { return Ok(None) }
            let first = np - defs.len();
            if all[..first].iter().any(Option::is_none) { return Ok(None) }
            let (items, n) = self.vec(p, self.at.func_defs);
            let ok = self.b.ins().icmp_imm_u(IntCC::Equal, n, defs.len() as i64);
            self.need(ok);
            for i in first..np {
                if all[i].is_some() { continue }
                let t = defs[i - first].tag();
                let o = (i - first) as i32 * 16;
                let have = self.load(types::I64, items, o);
                let ok = self.b.ins().icmp_imm_u(IntCC::Equal, have, t as i64);
                self.need(ok);
                let mut v = if t <= tag::NONE { self.k(0) } else { self.load(if t == tag::FLOAT { types::F64 } else { types::I64 }, items, o + 8) };
                if matches!(t, tag::INST | tag::OTHER) { return Ok(None) }
                if heap(t) {
                    // the compiler keeps this very object, whatever becomes of the function
                    let at = self.c.ext_val(&defs[i - first]);
                    let kept = self.load(types::I64, self.ext, at as i32 * 8);
                    let ok = self.b.ins().icmp(IntCC::Equal, v, kept);
                    self.need(ok);
                    v = kept;
                }
                all[i] = Some(V { t, v, known: Known::No, loc: usize::MAX, lit: None });
            }
        }
        let Some(mut all) = all.into_iter().collect::<Option<Vec<V>>>() else { return Ok(None) };
        let first = self.n - SCRATCH as usize;
        if c.vararg {
            let v = if more.is_empty() {
                let at = self.c.empty();
                V { t: tag::TUPLE, v: self.load(types::I64, self.ext, at as i32 * 8), known: Known::No, loc: usize::MAX, lit: None }
            } else { self.gather(nat::TUPLE, &more, first, tag::TUPLE)? };
            all.push(v);
        }
        if c.kwarg {
            let mut a = vec![];
            for (n, v) in named {
                let n = Val::Str(self.vm.name_str(n));
                let at = self.c.ext_val(&n);
                a.push(V { t: tag::STR, v: self.load(types::I64, self.ext, at as i32 * 8), known: Known::No, loc: usize::MAX, lit: None });
                a.push(v);
            }
            let v = self.gather(nat::KWARGS, &a, first + 1, tag::DICT)?;
            all.push(v);
        }
        Ok(Some(all))
    }
    /// A new container of values, in register `l` of ours.
    fn gather(&mut self, what: u64, a: &[V], l: usize, t: u8) -> G<V> {
        let r = self.send(what, a)?;
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, r, 0);
        self.need(ok);
        let (h, v) = (self.k(t as i64), self.load(types::I64, self.ctx, off::TMP + 8));
        self.def_any(l as Reg, h, v, true, t);
        self.put(l, t, v);
        self.st[l] = Rs { t: T::Tag(t), dirty: false, heapy: true, pinned: false, pred: t, known: Known::No };
        Ok(V { t, v, known: Known::No, loc: l, lit: None })
    }
    fn arg(&mut self, r: Reg) -> G<V> {
        let l = self.loc(r);
        let h = match self.st[l].t { T::Any => self.st[l].pred, _ => tag::POLY };
        self.read(r, h)
    }
    pub fn args(&mut self, first: Reg, n: usize) -> G<Option<Vec<V>>> {
        let mut a = vec![];
        for i in 0..n { let v = self.arg(first + i as Reg)?; if v.t == tag::VIRT || v.t == tag::UNB { return Ok(None) } a.push(v) }
        // (one of unknown type is at home; it must have a value)
        for v in &a { if v.t == tag::POLY { let (h, o) = self.home(v.loc); let t = self.load(types::I64, h, o); self.need(t) } }
        Ok(Some(a))
    }
    /// The same for native code, which looks at the types itself.
    pub fn args_any(&mut self, first: Reg, n: usize) -> G<Option<Vec<V>>> {
        let mut a = vec![];
        for i in 0..n { let v = self.arg(first + i as Reg)?; if v.t == tag::UNB || v.t == tag::VIRT { return Ok(None) } a.push(v) }
        Ok(Some(a))
    }
    /// Call Python function `f` (its code is known) with arguments; `false`: not here.
    fn python(&mut self, d: Reg, code: &Rc<CodeRt>, f: Option<(&Rc<FuncObj>, Value)>, a: Vec<V>, kws: &[(Sym, V)], temps: (Reg, usize), post: Post) -> G<bool> {
        let Some(a) = self.arrange(code, f, a, kws)? else { return Ok(false) };
        let tags: Vec<(u8, u32)> = a.iter().map(|v| (v.t, root_of(v.known))).collect();
        let Some(mut c) = self.c.callee_of(code, &tags) else { return Ok(false) };
        if code.code().nfree > 0 { let Some(f) = f else { return Ok(false) }; c.func = Some(f.1) }
        c.extra = code.code().vararg || code.code().kwarg;
        self.call_native(d, temps, &a, c, post)?;
        Ok(true)
    }
    /// A call whose callee is not one of the builtins `gen` knows. `kws`: names of the last arguments.
    pub fn call_object(&mut self, op: Op, d: Reg, sr: Reg, n: usize, kws: &[Sym]) -> G<()> {
        let mut f = self.read(sr, self.p.fb[self.pc][2])?;
        let site = self.p.sites.get(&(self.pc as u32)).cloned().unwrap_or_default();
        if f.t == tag::FUNC {
            if !matches!(f.known, Known::Code(_)) { let Some(k) = site.code else { return self.slow(op, None) }; self.is_code(f.v, k); f.known = Known::Code(k) }
            let Known::Code(k) = f.known else { return self.slow(op, None) };
            let Some(a) = self.args(sr + 1, n)? else { return self.slow(op, None) };
            let (pos, named) = a.split_at(n - kws.len());
            let named: Vec<(Sym, V)> = kws.iter().copied().zip(named.iter().copied()).collect();
            let code = self.c.keep[k as usize].clone();
            let sample = site.func.or_else(|| self.c.func_of(k));
            let fv = sample.as_ref().map(|s| (s, f.v));
            if self.python(d, &code, fv, pos.to_vec(), &named, (sr, n + 1), Post::Plain)? { return Ok(()) }
            return self.slow(op, None);
        }
        if let (tag::BOUND, Known::Bound(k), true) = (f.t, f.known, kws.is_empty()) { return self.call_bound(op, d, sr, n, k) }
        if f.t == tag::BOUND && kws.is_empty() {
            let Some(mut a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
            a.insert(0, f);
            return self.native(op, Some(d), nat::BOUND, &a, true, (sr, n + 1));
        }
        if f.t == tag::CLASS {
            let k = match f.known { Known::User(k) => k, Known::No => match site.class { Some(k) => { self.is_class(f.v, k); k } None => return self.slow(op, None) }, _ => return self.slow(op, None) };
            return self.instance(op, d, sr, n, kws, k);
        }
        self.slow(op, None)
    }
    /// `C(...)` for a class of the program.
    fn instance(&mut self, op: Op, d: Reg, sr: Reg, n: usize, kws: &[Sym], root: u32) -> G<()> {
        let Some(class) = self.vm.st.shapes.get(root).map(|s| s.class.clone()) else { return self.slow(op, None) };
        let f = self.c.fact(self.vm, &class, s::__init__);
        if class.native == Bt::Exc && !(f.new || f.abstract_ || f.meta) && kws.is_empty() && f.val.is_none() {
            let Some(mut a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
            let c = self.read(sr, tag::CLASS)?;
            a.insert(0, c);
            // (with an `__init__` of its own the call could run Python code)
            self.trust();
            return self.native(op, Some(d), nat::BOUND, &a, true, (sr, n + 1));
        }
        if class.native != Bt::Object || f.new || f.abstract_ || f.meta || class.del.get() { return self.slow(op, None) }
        let Some(a) = self.args(sr + 1, n)? else { return self.slow(op, None) };
        let me = V { t: tag::INST, v: self.ctx, known: Known::Shape(root), loc: self.loc(sr), lit: None };
        let init = match &f.val { Some(Val::Func(g)) => Some(g.clone()), None if n == 0 => None, _ => return self.slow(op, None) };
        let mut plan = None;
        if let Some(g) = &init {
            if g.closure.is_empty() && g.code.code().nfree > 0 { return self.slow(op, None) }
            // (the instance needs a parameter of its own: `*args` would hold it before it is made)
            if g.code.code().npos == 0 { return self.slow(op, None) }
            let gv = self.c.ext_val(&Val::Func(g.clone()));
            let gv = self.load(types::I64, self.ext, gv as i32 * 8);
            let (pos, named) = a.split_at(n - kws.len());
            let named: Vec<(Sym, V)> = kws.iter().copied().zip(named.iter().copied()).collect();
            let mut pos = pos.to_vec();
            pos.insert(0, me);
            self.trust();
            let Some(args) = self.arrange(&g.code, Some((g, gv)), pos, &named)? else { return self.slow(op, None) };
            let tags: Vec<(u8, u32)> = args.iter().map(|v| (v.t, root_of(v.known))).collect();
            let Some(mut c) = self.c.callee_of(&g.code, &tags) else { return self.slow(op, None) };
            c.extra = g.code.code().vararg || g.code.code().kwarg;
            if g.code.code().nfree > 0 { c.func = Some(gv) }
            // the instance must not be made twice: what can leave comes first
            self.publish()?;
            self.room(c.regs);
            plan = Some((args, c));
        }
        self.trust();
        let p = self.leaf(leaf::NEW, root as u64, &[]);
        let l = self.loc(sr);
        let heapy = self.st[l].heapy;
        self.st[l] = Rs { heapy, ..DEAD };
        if heapy { self.own_all() }
        let t = self.k(tag::INST as i64);
        self.put_home(l, t, p, heapy);
        self.put(l, tag::INST, p);
        self.st[l] = Rs { t: T::Tag(tag::INST), dirty: false, heapy: true, pinned: false, pred: tag::INST, known: Known::Shape(root) };
        if let Some((mut args, c)) = plan {
            args[0].v = p;
            self.call_native(d, (sr, n + 1), &args, c, Post::Init)?;
        } else { self.used(sr, n + 1) }
        // the register of the callee still owns the instance
        self.def(d, tag::INST, p, Known::No);
        Ok(())
    }
    /// Check that there is room for one more activation with `regs` registers.
    fn room(&mut self, regs: u16) -> Value {
        let depth = self.load(types::I64, self.ctx, off::DEPTH);
        let limit = self.load(types::I64, self.ctx, off::LIMIT);
        let ok = self.b.ins().icmp(IntCC::SignedLessThan, depth, limit);
        self.need(ok);
        let sp = self.load(types::I64, self.ctx, off::SP);
        let top = self.b.ins().iadd_imm_u(sp, regs as i64 * 16);
        let end = self.load(types::I64, self.ctx, off::SP_END);
        let ok = self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, top, end);
        self.need(ok);
        let here = self.b.ins().get_stack_pointer(types::I64);
        let low = self.load(types::I64, self.ctx, off::LOW);
        let ok = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, here, low);
        let (x, c) = (self.exit(self.pc, Why::Other, self.rest + 1, None), self.b.create_block());
        self.b.ins().brif(ok, c, &[], x, &[]);
        self.go(c);
        // a recursion has no loop that asks for more fuel (and looks at the clock and the memory)
        let f = self.b.use_var(self.fuel);
        let dry = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, f, 0);
        let (more, cont) = (self.cold(), self.b.create_block());
        self.b.ins().brif(dry, more, &[], cont, &[]);
        self.go(more);
        self.fuel_out();
        let r = self.call_host(super::W_REFILL, 0);
        let f = self.load(types::I64, self.ctx, off::FUEL);
        let x = self.exit(self.pc, Why::Other, 1, Some(f));
        let ok = self.b.create_block();
        self.b.ins().brif(r, x, &[], ok, &[]);
        self.go(ok);
        self.fuel_in();
        self.b.ins().jump(cont, &[]);
        self.go(cont);
        depth
    }
    /// Call compiled code. `temps`: registers the call uses up (the callee, then arguments).
    /// `init`: the result must be None and is not kept.
    pub fn call_native(&mut self, d: Reg, temps: (Reg, usize), a: &[V], c: Callee, post: Post) -> G<()> {
        let init = post == Post::Init;
        // (the function itself is needed only when the checks below fail)
        let l = self.loc(temps.0);
        let lazy = !init && temps.1 > 0 && c.func.is_none() && self.st[l].t == T::Tag(tag::FUNC) && self.borrowed(l) && !(self.n..self.st.len()).any(|g| self.st[g].dirty);
        if lazy { self.st[l].pinned = true }
        // (an exception handler may look at what `d` was)
        let dl = self.loc(d);
        if dl < self.n && self.p.live.at(self.pc, dl) { self.send_home(dl)? }
        self.publish()?;
        let depth = if init { self.load(types::I64, self.ctx, off::DEPTH) } else { self.room(c.regs) };
        let dp = self.b.ins().iadd_imm_u(depth, 1);
        self.store(dp, self.ctx, off::DEPTH);
        self.fuel_out();
        let fr = self.c.eng.import(c.id, self.b.func).ok_or(Bail("import"))?;
        let mut args: Vec<Value> = std::iter::once(self.ctx).chain(c.func).collect();
        for v in a {
            if v.t != tag::POLY { args.push(v.v); continue }
            let (h, o) = self.home(v.loc);
            args.extend([self.load(types::I64, h, o), self.load(types::I64, h, o + 8)]);
        }
        let call = self.b.ins().call(fr, &args);
        let (t, v) = (self.b.inst_results(call)[0], self.b.inst_results(call)[1]);
        self.fuel_in();
        self.used(temps.0, temps.1);
        if c.extra { self.used(self.n as Reg - SCRATCH, 2) }
        self.forget_globals();
        // the callee left: this frame waits for its result
        let dl = self.loc(d);
        let mine = self.st[dl];
        if !init { self.st[dl] = Rs { heapy: mine.heapy, ..DEAD } }
        let x = self.exit(self.pc + 1, Why::Wait, self.rest, None);
        if init { let id = self.pending_id(x); self.exits[id].init = true }
        let cont = self.b.create_block();
        let odd = self.cold();
        let gone = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::EXIT as i64);
        self.b.ins().brif(gone, odd, &[], cont, &[]);
        self.go(odd);
        // (or an exception left it)
        let threw = self.b.create_block();
        let gone = self.b.ins().icmp_imm_u(IntCC::Equal, t, tag::EXIT as i64);
        self.b.ins().brif(gone, x, &[], threw, &[]);
        self.go(threw);
        self.store(depth, self.ctx, off::DEPTH);
        let y = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let two = self.k(2);
        self.failed(two, y, None)?;
        self.go(cont);
        self.store(depth, self.ctx, off::DEPTH);
        let (t, v) = if let Post::Rest(w, x, y) = post { self.rest(t, v, w, x, y)? } else { (t, v) };
        let test = d as usize == self.n - 1 && post != Post::Drop;
        let (t, v) = if test { self.as_bool(t, v) } else { (t, v) };
        self.reload_globals();
        let scratch = temps.0 as usize >= self.n - SCRATCH as usize && temps.0 < CONST;
        for i in !scratch as usize..temps.1 {
            // the temporaries that owned arguments
            let l = self.loc(temps.0 + i as Reg);
            if self.st[l].heapy { let z = self.k(0); self.put_home(l, z, z, true); self.st[l].heapy = false }
        }
        if c.extra { for l in self.n - SCRATCH as usize..self.n - 1 { if self.st[l].heapy { let z = self.k(0); self.put_home(l, z, z, true); self.st[l].heapy = false } } }
        if post == Post::Drop { self.dec(t, v); return Ok(()) }
        if init {
            let ok = self.b.ins().icmp_imm_u(IntCC::Equal, t, tag::NONE as i64);
            let (yes, no) = (self.b.create_block(), self.cold());
            self.b.ins().brif(ok, yes, &[], no, &[]);
            self.go(no);
            self.store(t, self.ctx, off::TMP);
            self.store(v, self.ctx, off::TMP + 8);
            self.call_host(W_BADINIT, 0);
            let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
            self.b.ins().jump(x, &[]);
            self.go(yes);
            return Ok(());
        }
        // (a comparison that only jumps has a register of ours for its answer)
        let want = if test { tag::BOOL } else { self.p.fb[self.pc][1] };
        self.result(d, t, v, want);
        Ok(())
    }
    /// Values that a call borrows stay alive when a register of this activation holds them. A
    /// global may get another value meanwhile: such a value goes to a register of ours.
    fn hold(&mut self, a: &[V]) -> (Vec<V>, (Reg, usize)) {
        let first = self.n - SCRATCH as usize;
        let mut n = 0;
        let a = a.iter().map(|v| {
            if v.loc < self.n || v.loc == usize::MAX { return *v }
            let l = first + n;
            n += 1;
            if v.t == tag::POLY { let (h, o) = self.home(v.loc); let (t, w) = (self.load(types::I64, h, o), self.load(types::I64, h, o + 8)); self.def_any(l as Reg, t, w, false, tag::POLY) } else { self.def(l as Reg, v.t, v.v, v.known) }
            V { loc: l, ..*v }
        }).collect();
        (a, (first as Reg, n))
    }
    /// The method of an operator answered `t, v`: when that is NotImplemented, the engine goes on.
    fn rest(&mut self, t: Value, v: Value, w: u64, x: V, y: V) -> G<(Value, Value)> {
        let (no, end) = (self.cold(), self.b.create_block());
        for _ in 0..2 { self.b.append_block_param(end, types::I64); }
        let odd = self.b.ins().icmp_imm_u(IntCC::Equal, t, 2);
        self.b.ins().brif(odd, no, &[], end, &[t.into(), v.into()]);
        self.go(no);
        let (t, v) = self.ask(nat::REST | w, &[x, y])?;
        self.b.ins().jump(end, &[t.into(), v.into()]);
        self.go(end);
        Ok((self.b.block_params(end)[0], self.b.block_params(end)[1]))
    }
    /// The truth of a value that comes with its reference.
    fn as_bool(&mut self, t: Value, v: Value) -> (Value, Value) {
        let (odd, end) = (self.cold(), self.b.create_block());
        for _ in 0..2 { self.b.append_block_param(end, types::I64); }
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, t, tag::BOOL as i64);
        self.b.ins().brif(ok, end, &[t.into(), v.into()], odd, &[]);
        self.go(odd);
        self.store(t, self.ctx, off::TMP);
        self.store(v, self.ctx, off::TMP + 8);
        self.fuel_out();
        let r = self.call_host(W_TRUTH, 0);
        self.fuel_in();
        self.reload_globals();
        let bad = self.b.ins().icmp_imm_u(IntCC::Equal, r, 2);
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let c = self.b.create_block();
        self.b.ins().brif(bad, x, &[], c, &[]);
        self.go(c);
        let k = self.k(tag::BOOL as i64);
        self.b.ins().jump(end, &[k.into(), r.into()]);
        self.go(end);
        (self.b.block_params(end)[0], self.b.block_params(end)[1])
    }
    /// `d = x op y` for an instance `x`; `false`: not here.
    pub fn inst_order(&mut self, o: CmpOp, d: Reg, x: V, y: V) -> G<bool> {
        let (dn, rn, _) = crate::ops::cmp_dunder(o);
        let Some(i) = CMPS.iter().position(|c| *c == o) else { return Ok(false) };
        let Some(k) = self.shape(x) else { return Ok(false) };
        let Some(Some(Val::Func(g))) = self.method_of(k, dn) else { return Ok(false) };
        let x = V { known: Known::Shape(k), ..x };
        Ok(self.left_first(k, y, rn) && self.operator(d, &g, &[x, y], Post::Rest(i as u64 | 1 << 16, x, y))?)
    }
    /// A native call that is never declined; it may run Python code.
    fn ask(&mut self, what: u64, a: &[V]) -> G<(Value, Value)> {
        let r = self.send(what, a)?;
        self.fuel_in();
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let c = self.b.create_block();
        self.b.ins().brif(r, x, &[], c, &[]);
        self.go(c);
        Ok((self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8)))
    }
    /// Call method `g` of instance `x`, for an operator. `false`: not here.
    fn operator(&mut self, d: Reg, g: &Rc<FuncObj>, a: &[V], post: Post) -> G<bool> {
        if g.code.code().nfree > 0 && g.closure.is_empty() { return Ok(false) }
        // (the registers that `hold` uses are those for `*args`)
        if (g.code.code().vararg || g.code.code().kwarg) && (a.iter().any(|v| v.loc >= self.n && v.loc != usize::MAX) || matches!(self.p.code.ops()[self.pc], Op::SetAttr { .. })) { return Ok(false) }
        self.trust();
        let gv = self.c.ext_val(&Val::Func(g.clone()));
        let gv = self.load(types::I64, self.ext, gv as i32 * 8);
        let (a, temps) = self.hold(a);
        // (after an exit the engine looks at the operands again)
        for v in &a { if v.loc < self.n && self.st[v.loc].dirty { self.send_home(v.loc)? } }
        self.python(d, &g.code, Some((g, gv)), a, &[], temps, post)
    }
    /// The class of an instance operand that Python code defines, without an odd base.
    fn class_of(&mut self, k: u32) -> Option<Rc<ClassObj>> { self.vm.st.shapes.get(k).map(|s| s.class.clone()).filter(|c| c.native == Bt::Object) }
    fn method_of(&mut self, k: u32, n: Sym) -> Option<Option<Val>> { let c = self.class_of(k)?; Some(self.c.fact(self.vm, &c, n).val) }
    /// No method of `y` goes before those of an instance of `class`.
    fn left_first(&mut self, k: u32, y: V, reflected: Sym) -> bool {
        if y.t == tag::OTHER || y.t == tag::CLASS || y.t >= tag::POLY || y.t == tag::UNB { return false }
        if y.t != tag::INST { return true }
        let Some(j) = self.shape_right(y) else { return false };
        let (Some(a), Some(b)) = (self.class_of(k), self.class_of(j)) else { return false };
        Rc::ptr_eq(&a, &b) || self.c.fact(self.vm, &b, reflected).val.is_none()
    }
    /// `x op y` where `x` is an instance.
    fn inst_binary(&mut self, op: Op, o: BinOp, d: Reg, x: V, y: V) -> G<()> {
        let inplace = matches!(op, Op::IAdd { .. } | Op::IBin { .. });
        let (dn, rn, xn) = crate::ops::dunders(o);
        let Some(k) = self.shape(x) else { return self.slow(op, None) };
        if !self.left_first(k, y, rn) { return self.slow(op, None) }
        let mut w = BINOPS.iter().position(|b| *b == o).unwrap_or(0) as u64 | (inplace as u64) << 8;
        let mut f = if inplace { self.method_of(k, xn) } else { None };
        if let Some(Some(_)) = f { w |= 1 << 9 } else { f = self.method_of(k, dn) }
        let Some(Some(Val::Func(g))) = f else { return self.slow(op, None) };
        let x = V { known: Known::Shape(k), ..x };
        if self.operator(d, &g, &[x, y], Post::Rest(w, x, y))? { return Ok(()) }
        self.slow(op, None)
    }
    /// `x op y` for an instance `x`, as a condition.
    pub fn inst_compare(&mut self, o: CmpOp, x: V, y: V) -> G<Option<Value>> {
        let not = o == CmpOp::Ne;
        let o = if not { CmpOp::Eq } else { o };
        let (dn, rn, _) = crate::ops::cmp_dunder(o);
        let Some(k) = self.shape(x) else { return Ok(None) };
        if not && (!matches!(self.method_of(k, s::__ne__), Some(None)) || y.t == tag::INST && !self.shape_right(y).is_some_and(|j| matches!(self.method_of(j, s::__ne__), Some(None)))) || !self.left_first(k, y, rn) { return Ok(None) }
        let Some(i) = CMPS.iter().position(|c| *c == o) else { return Ok(None) };
        let r = match self.method_of(k, dn) {
            Some(Some(Val::Func(g))) => {
                let x = V { known: Known::Shape(k), ..x };
                let d = self.n as Reg - 1;
                if !self.operator(d, &g, &[x, y], Post::Rest(i as u64 | 1 << 16, x, y))? { return Ok(None) }
                let l = self.loc(d);
                let v = self.get(l, tag::BOOL);
                self.used(d, 1);
                self.b.ins().icmp_imm_u(IntCC::NotEqual, v, 0)
            }
            // nobody defines it: the same object, or not
            Some(None) if o == CmpOp::Eq && y.t == tag::INST => { self.trust(); self.b.ins().icmp(IntCC::Equal, x.v, y.v) }
            Some(None) if o == CmpOp::Eq && matches!(y.t, tag::NONE | tag::BOOL | tag::INT | tag::FLOAT | tag::STR | tag::TUPLE | tag::LIST) => { self.trust(); self.b.ins().iconst(types::I8, 0) }
            _ => return Ok(None),
        };
        Ok(Some(if not { self.b.ins().bxor_imm_u(r, 1) } else { r }))
    }
    /// Whether an instance counts as true, when its class has no say.
    pub fn inst_truth(&mut self, x: V) -> Option<Value> {
        let k = self.shape(x)?;
        if self.method_of(k, s::__bool__)?.is_some() || self.method_of(k, s::__len__)?.is_some() { return None }
        self.trust();
        Some(self.b.ins().iconst(types::I8, 1))
    }
    pub fn call_method(&mut self, op: Op, d: Reg, sr: Reg, n: usize, name: Sym, fb: [u8; 4]) -> G<()> {
        let x = self.read(sr, fb[2])?;
        match x.t {
            tag::INST => {
                let Some(k) = self.shape(x) else { return self.slow(op, None) };
                let Some(class) = self.vm.st.shapes.get(k).map(|s| s.class.clone()) else { return self.slow(op, None) };
                if name == s::random && n == 0 && matches!(self.c.fact(self.vm, &class, name).val, Some(Val::NMethod(_))) && self.vm.st.shapes.find(k, name).is_none() { self.trust(); return self.random(op, d, x, (sr, 1)) }
                if self.vm.st.shapes.find(k, name).is_some() { return self.slow(op, None) }
                let f = self.c.fact(self.vm, &class, name);
                if f.getattribute { return self.slow(op, None) }
                let g = match &f.val {
                    Some(Val::Func(g)) => g.clone(),
                    Some(Val::Other(o)) if matches!(&o.o, Other::Static(Val::Func(_))) => return self.class_call(op, d, sr, n, &f.val, None),
                    Some(Val::NMethod(m)) if matches!(m.name(), s::random | s::getrandbits) => {
                        let Some(mut a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
                        a.insert(0, x);
                        self.trust();
                        return self.native(op, Some(d), nat::METHOD | name as u64, &a, true, (sr, n + 1));
                    }
                    _ => return self.slow(op, None),
                };
                let Some(mut a) = self.args(sr + 1, n)? else { return self.slow(op, None) };
                a.insert(0, V { known: Known::Shape(k), ..x });
                self.trust();
                let gv = self.c.ext_val(&Val::Func(g.clone()));
                let gv = self.load(types::I64, self.ext, gv as i32 * 8);
                if self.python(d, &g.code, Some((&g, gv)), a, &[], (sr, n + 1), Post::Plain)? { return Ok(()) }
                self.slow(op, None)
            }
            tag::CLASS => {
                let k = match x.known { Known::User(k) => k, Known::No => match self.p.sites.get(&(self.pc as u32)).and_then(|s| s.class) { Some(k) => { self.is_class(x.v, k); k } None => return self.slow(op, None) }, _ => return self.slow(op, None) };
                let Some(class) = self.vm.st.shapes.get(k).map(|s| s.class.clone()) else { return self.slow(op, None) };
                if class.meta.is_some() || class.native != Bt::Object { return self.slow(op, None) }
                let f = self.c.fact(self.vm, &class, name);
                self.class_call(op, d, sr, n, &f.val, Some(V { known: Known::User(k), ..x }))
            }
            tag::VIRT => {
                let l = self.loc(sr);
                let T::Super(i) = self.st[l].t else { return self.slow(op, None) };
                let Known::Shape(k) = self.st[l].known else { return self.slow(op, None) };
                let (cls, ty) = self.c.supers[i as usize].clone();
                let Some(Val::Func(g)) = self.c.above(self.vm, &ty, &cls, name) else {
                    // (`object.__init__` does nothing)
                    if name != s::__init__ || n != 0 || !self.c.plain_init(self.vm, &ty, &cls) { return self.slow(op, None) }
                    self.trust();
                    self.spend(2);
                    self.used(sr, 1);
                    let z = self.k(0);
                    self.def(d, tag::NONE, z, Known::No);
                    return Ok(());
                };
                let Some(mut a) = self.args(sr + 1, n)? else { return self.slow(op, None) };
                self.trust();
                // the instance takes the place of the object
                let v = self.get(l, tag::INST);
                a.insert(0, V { t: tag::INST, v, known: Known::Shape(k), loc: l, lit: None });
                let before = self.st[l];
                self.st[l] = Rs { t: T::Tag(tag::INST), dirty: true, heapy: before.heapy, pinned: false, pred: tag::INST, known: Known::Shape(k) };
                let gv = self.c.ext_val(&Val::Func(g.clone()));
                let gv = self.load(types::I64, self.ext, gv as i32 * 8);
                if self.python(d, &g.code, Some((&g, gv)), a, &[], (sr, n + 1), Post::Plain)? { return Ok(()) }
                self.st[l] = before;
                self.slow(op, None)
            }
            tag::MODULE => {
                let i = match self.module_value(x, name) {
                    Some(Val::NFunc(i)) => i,
                    Some(v @ Val::Bound(_)) => {
                        let Known::Module(m) = x.known else { return self.slow(op, None) };
                        let slot = self.vm.st.mods[m as usize].slot(name);
                        self.c.use_module(m as u32);
                        let g = self.load(types::I64, self.ctx, off::GLOBALS);
                        let g = self.load(types::I64, g, m as i32 * 8);
                        let have = self.load(types::I64, g, slot as i32 * 16 + 8);
                        let k = self.c.bound_of(&v);
                        let want = self.bound_ptr(k);
                        let ok = self.b.ins().icmp(IntCC::Equal, have, want);
                        self.need(ok);
                        return self.call_bound(op, d, sr, n, k);
                    }
                    _ => return self.slow(op, None),
                };
                if self.module_item(x, name)?.is_none() { return self.slow(op, None) }
                self.call_builtin(op, d, sr, n, i)
            }
            tag::LIST if name == s::append && n == 1 => {
                let v = self.read(sr + 1, fb[3])?;
                if !self.append(op, x, v)? { return self.slow(op, None) }
                self.used(sr, 2);
                let z = self.k(0);
                self.def(d, tag::NONE, z, Known::No);
                Ok(())
            }
            tag::LIST if name == s::pop && n == 0 => {
                let before = self.st.clone();
                let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
                let r = self.leaf(leaf::POP, 0, &[x]);
                self.b.ins().brif(r, yes, &[], cold, &[]);
                self.go(yes);
                self.spend(2);
                self.used(sr, 1);
                let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
                self.result(d, t, v, fb[1]);
                let l = self.loc(d);
                let got = match self.st[l].t { T::Tag(t) => t, _ => tag::POLY };
                self.twin(op, cold, end, before, Some((d, got)), false)
            }
            tag::SET if matches!(name, s::add | s::discard | s::remove) && n == 1 => {
                let v = self.read(sr + 1, fb[3])?;
                if !matches!(v.t, tag::STR | tag::INT | tag::BOOL | tag::NONE) { return self.slow(op, None) }
                let r = self.leaf(if name == s::add { leaf::SET_ADD } else { leaf::SET_DEL }, (name == s::remove) as u64, &[x, v]);
                let before = self.st.clone();
                let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
                self.b.ins().brif(r, cold, &[], yes, &[]);
                self.go(yes);
                self.spend(2);
                self.used(sr, 2);
                let z = self.k(0);
                self.def(d, tag::NONE, z, Known::No);
                self.twin(op, cold, end, before, Some((d, tag::NONE)), false)
            }
            tag::OTHER if matches!((name, n), (s::append | s::appendleft, 1)) => {
                let v = self.read(sr + 1, fb[3])?;
                if v.t >= tag::POLY || v.t == tag::UNB { return self.slow(op, None) }
                let before = self.st.clone();
                let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
                let r = self.leaf(leaf::DEQUE, (name == s::appendleft) as u64, &[x, v]);
                self.b.ins().brif(r, yes, &[], cold, &[]);
                self.go(yes);
                self.spend(2);
                self.used(sr, 2);
                let z = self.k(0);
                self.def(d, tag::NONE, z, Known::No);
                self.twin(op, cold, end, before, Some((d, tag::NONE)), true)
            }
            tag::OTHER if matches!((name, n), (s::pop | s::popleft, 0)) => {
                let before = self.st.clone();
                let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
                let r = self.leaf(leaf::DEQUE, 2 + (name == s::popleft) as u64, &[x]);
                self.b.ins().brif(r, yes, &[], cold, &[]);
                self.go(yes);
                self.spend(2);
                self.used(sr, 1);
                let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
                self.result(d, t, v, fb[1]);
                let l = self.loc(d);
                let got = match self.st[l].t { T::Tag(t) => t, _ => tag::POLY };
                self.twin(op, cold, end, before, Some((d, got)), true)
            }
            tag::STR if n == 0 && matches!(name, s::isspace | s::isdigit | s::isdecimal | s::isnumeric | s::isalpha | s::isalnum | s::isupper | s::islower) || n == 1 && matches!(name, s::startswith | s::endswith) && self.is_text(sr + 1) => {
                let mut a = vec![x];
                if n == 1 { a.push(self.read(sr + 1, tag::STR)?) }
                self.answer(op, d, leaf::TEXT, name as u64, &a, 2 + n as i64, (sr, n + 1))
            }
            t if super::host::method_ok(t, name) => {
                let Some(mut a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
                a.insert(0, x);
                self.native(op, Some(d), nat::METHOD | name as u64, &a, matches!(t, tag::LIST | tag::OTHER | tag::DICT), (sr, n + 1))
            }
            _ => self.slow(op, None),
        }
    }
    /// Call what a class has under a name; `cls`: the class that a class method gets.
    fn class_call(&mut self, op: Op, d: Reg, sr: Reg, n: usize, f: &Option<Val>, cls: Option<V>) -> G<()> {
        let (g, me) = match f {
            Some(Val::Func(g)) => (g.clone(), None),
            Some(Val::Other(o)) => match &o.o { Other::Static(Val::Func(g)) => (g.clone(), None), Other::ClassM(Val::Func(g)) if cls.is_some() => (g.clone(), cls), _ => return self.slow(op, None) },
            _ => return self.slow(op, None),
        };
        let Some(mut a) = self.args(sr + 1, n)? else { return self.slow(op, None) };
        if let Some(c) = me { a.insert(0, c) }
        self.trust();
        let gv = self.c.ext_val(&Val::Func(g.clone()));
        let gv = self.load(types::I64, self.ext, gv as i32 * 8);
        if self.python(d, &g.code, Some((&g, gv)), a, &[], (sr, n + 1), Post::Plain)? { return Ok(()) }
        self.slow(op, None)
    }
    /// `super(cls, me)`: no object as long as nobody looks at it.
    pub fn super_(&mut self, op: Op, d: Reg, sr: Reg) -> G<()> {
        let site = self.p.sites.get(&(self.pc as u32)).cloned().unwrap_or_default();
        let (c, me) = (self.read(sr + 1, tag::CLASS)?, self.read(sr + 2, tag::INST)?);
        let Some(root) = site.class else { return self.slow(op, None) };
        if c.t != tag::CLASS || me.t != tag::INST { return self.slow(op, None) }
        let Some(k) = self.shape_right(me) else { return self.slow(op, None) };
        let (Some(ty), Some(cls)) = (self.class_of(k), self.vm.st.shapes.get(root).map(|s| s.class.clone())) else { return self.slow(op, None) };
        if !ty.is_sub(&cls) || self.st[me.loc.min(self.st.len() - 1)].t != T::Tag(tag::INST) { return self.slow(op, None) }
        self.is_class(c.v, root);
        // (a register of its own that holds the last reference will not do)
        let l = self.loc(sr + 2);
        if !self.st[l].dirty || self.loc(d) >= self.n { return self.slow(op, None) }
        let i = self.c.super_of(&cls, &ty);
        self.used(sr, 3);
        let l = self.loc(d);
        self.put(l, tag::INST, me.v);
        let heapy = self.st[l].heapy;
        self.st[l] = Rs { t: T::Super(i), dirty: false, heapy, pinned: false, pred: tag::OTHER, known: Known::Shape(k) };
        Ok(())
    }
    /// `with m as d:` starts: `__enter__` of an instance.
    pub fn with_enter(&mut self, op: Op, d: Reg, m: Reg) -> G<()> {
        let x = self.read(m, tag::INST)?;
        if x.t != tag::INST || x.loc >= self.n { return self.slow(op, None) }
        let Some(k) = self.shape(x) else { return self.slow(op, None) };
        let (Some(Some(Val::Func(g))), Some(Some(_))) = (self.method_of(k, s::__enter__), self.method_of(k, s::__exit__)) else { return self.slow(op, None) };
        if self.operator(d, &g, &[V { known: Known::Shape(k), ..x }], Post::Plain)? { return Ok(()) }
        self.slow(op, None)
    }
    /// The block of a `with` ended without an exception.
    pub fn with_exit(&mut self, op: Op, d: Reg, m: Reg, e: Reg) -> G<()> {
        if !(CONST..crate::comp::GLOBAL).contains(&e) { return self.slow(op, None) }
        let (x, e) = (self.read(m, tag::INST)?, self.read(e, tag::NONE)?);
        if x.t != tag::INST || x.loc >= self.n || e.t != tag::NONE { return self.slow(op, None) }
        let Some(k) = self.shape(x) else { return self.slow(op, None) };
        let Some(Some(Val::Func(g))) = self.method_of(k, s::__exit__) else { return self.slow(op, None) };
        if !self.operator(d, &g, &[V { known: Known::Shape(k), ..x }, e, e, e], Post::Drop)? { return self.slow(op, None) }
        let z = self.k(0);
        self.def(d, tag::BOOL, z, Known::No);
        Ok(())
    }
    /// `d` is the next number of the generator `x`.
    fn random(&mut self, op: Op, d: Reg, x: V, temps: (Reg, usize)) -> G<()> {
        let r = self.leaf(leaf::RANDOM, 0, &[x]);
        let before = self.st.clone();
        let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
        let no = self.b.ins().icmp_imm_s(IntCC::Equal, r, -1);
        self.b.ins().brif(no, cold, &[], yes, &[]);
        self.go(yes);
        self.spend(2);
        self.used(temps.0, temps.1);
        let r = self.b.ins().bitcast(types::F64, MemFlagsData::new(), r);
        self.def(d, tag::FLOAT, r, Known::No);
        self.twin(op, cold, end, before, Some((d, tag::FLOAT)), true)
    }
    /// Whether register `r` holds (or held, so far) a text.
    fn is_text(&self, r: Reg) -> bool { let r = self.st[self.loc(r)]; match r.t { T::Tag(t) => t == tag::STR, T::Any => r.pred == tag::STR, _ => false } }
    /// `d` is the answer of small helper `i`, 0 or 1; for any other answer the interpreter does `op`.
    fn answer(&mut self, op: Op, d: Reg, i: usize, w: u64, a: &[V], fuel: i64, temps: (Reg, usize)) -> G<()> {
        let r = self.leaf(i, w, a);
        let before = self.st.clone();
        let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
        let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, r, 2);
        self.b.ins().brif(ok, yes, &[], cold, &[]);
        self.go(yes);
        self.spend(fuel);
        self.used(temps.0, temps.1);
        self.def(d, tag::BOOL, r, Known::No);
        self.twin(op, cold, end, before, Some((d, tag::BOOL)), true)
    }
    /// A method that already has its object, known by its number in the compiler's list.
    pub fn call_bound(&mut self, op: Op, d: Reg, sr: Reg, n: usize, k: u32) -> G<()> {
        let Val::Bound(b) = self.c.bound[k as usize].clone() else { return self.slow(op, None) };
        let native = matches!(b.f, Val::NMethod(_));
        let Some(mut a) = (if native { self.args_any(sr + 1, n)? } else { self.args(sr + 1, n)? }) else { return self.slow(op, None) };
        if !heap(b.me.tag()) { return self.slow(op, None) }
        let at = self.c.ext_val(&b.me);
        let me = V { t: b.me.tag(), v: self.load(types::I64, self.ext, at as i32 * 8), known: Known::No, loc: usize::MAX, lit: None };
        match (&b.f, &b.me) {
            (Val::Func(g), Val::Inst(i)) => {
                let k = self.vm.st.shapes.of(i);
                if k == 0 { return self.slow(op, None) }
                self.is_shape(me, k);
                a.insert(0, V { known: Known::Shape(k), ..me });
                self.trust();
                let gv = self.c.ext_val(&b.f);
                let gv = self.load(types::I64, self.ext, gv as i32 * 8);
                if self.python(d, &g.code, Some((g, gv)), a, &[], (sr, n + 1), Post::Plain)? { return Ok(()) }
                self.slow(op, None)
            }
            (Val::NMethod(m), Val::Inst(_)) if m.name() == s::random && n == 0 => self.random(op, d, me, (sr, 1)),
            (Val::NMethod(m), _) if super::host::method_ok(me.t, m.name()) => {
                a.insert(0, me);
                self.native(op, Some(d), nat::METHOD | m.name() as u64, &a, true, (sr, n + 1))
            }
            _ => self.slow(op, None),
        }
    }
    /// A native function of the table, callee in `sr`, arguments after it.
    pub fn call_builtin(&mut self, op: Op, d: Reg, sr: Reg, n: usize, i: u64) -> G<()> {
        let (module, name) = { let f = &crate::builtins::FUNCS[i as usize]; (f.0, f.1) };
        if i < crate::builtins::FRAME_FUNCS as u64 || !super::host::func_ok(module, name) { return self.slow(op, None) }
        let Some(a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
        if let ("math", [x]) = (module, &a[..]) {
            if x.t == tag::FLOAT || x.t == tag::INT {
                if let Some(v) = self.math(name, *x)? { self.spend(4); self.used(sr, 2); self.def(d, v.0, v.1, Known::No); return Ok(()) }
            }
        }
        if let ("builtins", "ord" | "chr", [x]) = (module, name, &a[..]) {
            if x.t == if name == "ord" { tag::STR } else { tag::INT } {
                let (i, t) = if name == "ord" { (leaf::ORD, tag::INT) } else { (leaf::CHR, tag::STR) };
                let r = self.leaf(i, 0, &[*x]);
                let before = self.st.clone();
                let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
                let no = if t == tag::INT { self.b.ins().icmp_imm_s(IntCC::Equal, r, -1) } else { self.b.ins().icmp_imm_u(IntCC::Equal, r, 0) };
                self.b.ins().brif(no, cold, &[], yes, &[]);
                self.go(yes);
                self.spend(4);
                self.used(sr, 2);
                self.def(d, t, r, Known::No);
                return self.twin(op, cold, end, before, Some((d, t)), true);
            }
        }
        if a.is_empty() && matches!(name, "min" | "max" | "sum" | "sorted" | "any" | "all" | "len" | "callable" | "isinstance") || name == "isinstance" && n != 2 { return self.slow(op, None) }
        let own = !matches!(name, "abs" | "round" | "divmod" | "pow" | "len" | "chr" | "ord" | "bin" | "oct" | "hex" | "isinstance") && module != "math";
        self.native(op, Some(d), nat::FUNC | i, &a, own, (sr, n + 1))
    }
    /// A function of `math` on one number, when its result is plain.
    fn math(&mut self, name: &str, x: V) -> G<Option<(u8, Value)>> {
        if x.t == tag::INT { let s = self.b.ins().iadd_imm_s(x.v, 1 << 53); let bad = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, s, 1 << 54); self.refuse(bad) }
        let v = self.float(x);
        use ptl_pyjit::condcodes::FloatCC;
        let finite = |g: &mut Self, v: Value| { let a = g.b.ins().fabs(v); let m = g.b.ins().f64const(f64::MAX); g.b.ins().fcmp(FloatCC::LessThanOrEqual, a, m) };
        let r = match name {
            "sqrt" => { let z = self.b.ins().f64const(0.0); let ok = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, v, z); self.need(ok); self.b.ins().sqrt(v) }
            "fabs" => self.b.ins().fabs(v),
            "floor" | "ceil" | "trunc" => {
                if x.t == tag::INT { return Ok(Some((tag::INT, x.v))) }
                let r = match name { "floor" => self.b.ins().floor(v), "ceil" => self.b.ins().ceil(v), _ => self.b.ins().trunc(v) };
                let a = self.b.ins().fabs(r);
                let m = self.b.ins().f64const(9.2e18);
                let ok = self.b.ins().fcmp(FloatCC::LessThan, a, m);
                self.need(ok);
                return Ok(Some((tag::INT, self.b.ins().fcvt_to_sint_sat(types::I64, r))));
            }
            "sin" | "cos" | "tan" | "exp" | "log" => {
                if name == "log" { let z = self.b.ins().f64const(0.0); let ok = self.b.ins().fcmp(FloatCC::GreaterThan, v, z); self.need(ok) }
                let i = match name { "sin" => 0, "cos" => 1, "tan" => 2, "exp" => 3, _ => 4 };
                let id = self.c.eng.imports.math1[i];
                let f = self.c.eng.import(id, self.b.func).ok_or(Bail("import"))?;
                let c = self.b.ins().call(f, &[v]);
                self.b.inst_results(c)[0]
            }
            _ => return Ok(None),
        };
        let ok = finite(self, r);
        self.need(ok);
        Ok(Some((tag::FLOAT, r)))
    }
    pub fn call_kw(&mut self, op: Op, d: Reg, sr: Reg, n: usize, kw: u32) -> G<()> {
        let names = self.p.code.code().kwnames[kw as usize].clone();
        if names.len() > n { return self.slow(op, None) }
        self.call_object(op, d, sr, n, &names)
    }

    // ------------------------------------------------------------------------------- containers

    pub fn get_object(&mut self, op: Op, d: Reg, x: V, k: V, want: u8) -> G<()> {
        if x.t == tag::INST && k.t < tag::POLY && !matches!(k.t, tag::INST | tag::SLICE | tag::UNB) {
            let Some(j) = self.shape(x) else { return self.slow(op, None) };
            if let Some(Some(Val::Func(g))) = self.method_of(j, s::__getitem__) { if self.operator(d, &g, &[V { known: Known::Shape(j), ..x }, k], Post::Plain)? { return Ok(()) } }
            return self.slow(op, None);
        }
        match (x.t, k.t) {
            (tag::DICT, tag::STR | tag::INT | tag::BOOL | tag::NONE | tag::TUPLE | tag::POLY) => {
                let deep = matches!(k.t, tag::TUPLE | tag::POLY);
                if deep { self.fuel_out() }
                let p = self.leaf(leaf::DICT_AT, 0, &[x, k]);
                self.found(op, d, p, want, true, deep)
            }
            (tag::STR, tag::INT) => {
                let c = self.leaf(leaf::CHAR, 0, &[x, k]);
                let before = self.st.clone();
                let (cold, yes, end) = (self.cold(), self.b.create_block(), self.b.create_block());
                self.b.ins().brif(c, yes, &[], cold, &[]);
                self.go(yes);
                self.def(d, tag::STR, c, Known::No);
                self.twin(op, cold, end, before, Some((d, tag::STR)), false)
            }
            (tag::LIST | tag::STR | tag::TUPLE | tag::BYTES | tag::RANGE, tag::INT | tag::SLICE | tag::BOOL) => self.native(op, Some(d), nat::ITEM, &[x, k], false, (0, 0)),
            _ => self.slow(op, None),
        }
    }
    pub fn set_object(&mut self, op: Op, x: V, k: V, v: V) -> G<()> {
        if x.t == tag::DICT && matches!(k.t, tag::STR | tag::INT | tag::BOOL | tag::NONE | tag::TUPLE | tag::POLY) && v.t <= tag::POLY && v.t != tag::UNB {
            let deep = matches!(k.t, tag::TUPLE | tag::POLY);
            if deep { self.fuel_out() }
            let r = self.leaf(leaf::DICT_SET, 0, &[x, k, v]);
            return self.or_slow(op, r, true, deep);
        }
        if x.t == tag::LIST && k.t == tag::SLICE && matches!(v.t, tag::LIST | tag::TUPLE | tag::STR | tag::RANGE) { return self.native(op, None, nat::SET_SPAN, &[x, k, v], true, (0, 0)) }
        self.slow(op, None)
    }
    /// `a[b:c:d]`, or a store to it, that comes right after its slice is made: without the slice
    /// object. `false`: not here.
    pub fn span(&mut self, d: Reg, s: Reg) -> G<bool> {
        let next = self.p.code.ops()[self.pc + 1];
        let (a, i, v) = match next { Op::GetItem { a, i, .. } => (a, i, None), Op::SetItem { a, i, v } => (a, i, Some(v)), _ => return Ok(false) };
        let fb = self.p.fb[self.pc + 1];
        if i != d || d >= CONST || a == d || v == Some(d) || fb[0] == 0 || self.p.live.at(self.pc + 2, d as usize) && !matches!(next, Op::GetItem { d: e, .. } if e == d) { return Ok(false) }
        let Some(parts) = self.args(s, 3)? else { return Ok(false) };
        if parts.iter().any(|p| !matches!(p.t, tag::NONE | tag::INT)) { return Ok(false) }
        let x = self.read(a, fb[2])?;
        let mut all = vec![x];
        all.extend(parts);
        let (what, out) = match (next, v) {
            (Op::GetItem { d, .. }, _) if matches!(x.t, tag::LIST | tag::TUPLE | tag::STR | tag::BYTES) => (nat::SPAN, Some(d)),
            (_, Some(v)) if x.t == tag::LIST => { let y = self.read(v, fb[1])?; if !matches!(y.t, tag::LIST | tag::TUPLE) { return Ok(false) } all.push(y); (nat::SET_SPAN, None) }
            _ => return Ok(false),
        };
        // declined: the interpreter makes the slice
        let no = self.exit(self.pc, Why::Guard, self.rest + 1, None);
        self.pc += 1;
        self.rest -= 1;
        if out.is_none() { self.own_all() }
        let r = self.send(what, &all)?;
        let (odd, fine) = (self.cold(), self.b.create_block());
        self.b.ins().brif(r, odd, &[], fine, &[]);
        self.go(odd);
        let f = self.load(types::I64, self.ctx, off::FUEL);
        let x = self.exit(self.pc + 1, Why::Other, 0, Some(f));
        let e = self.b.ins().icmp_imm_u(IntCC::Equal, r, 1);
        self.b.ins().brif(e, no, &[], x, &[]);
        self.go(fine);
        self.fuel_in();
        self.used(s, 3);
        if let Some(d) = out {
            let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
            self.result(d, t, v, fb[1]);
        }
        Ok(true)
    }
    /// `for a, b in` a list that only the loop walks.
    pub fn walk_pairs(&mut self, op: Op, a: Reg, b: Reg, it: Reg, t: usize) -> G<()> {
        let l = self.loc(it);
        let outs = self.p.sites.get(&(self.pc as u32)).map(|s| s.outs.clone()).unwrap_or_default();
        let w = |i: usize| match outs.get(i).copied() { Some(t) if t != tag::UNB => t, _ => tag::POLY };
        let wants = [w(0), w(1)];
        let T::Walk(k) = self.st[l].t else { return self.slow(op, Some(t)) };
        let e = self.walk(l, k, t)?;
        let k = self.load(types::I64, e, 0);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, k, tag::TUPLE as i64);
        self.need(ok);
        let v = self.load(types::I64, e, 8);
        let (p, n) = self.vec(v, self.at.tuple);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, n, 2);
        self.need(ok);
        // the types first: when one differs, no register has changed yet
        let mut vals = vec![];
        for (i, want) in wants.into_iter().enumerate() {
            let e = i as i32 * 16;
            let t = self.load(types::I64, p, e);
            if want < tag::POLY { let ok = self.b.ins().icmp_imm_u(IntCC::Equal, t, want as i64); self.need(ok) }
            let v = if want <= tag::NONE { self.k(0) } else { self.load(if want == tag::FLOAT { types::F64 } else { types::I64 }, p, e + 8) };
            vals.push((t, v));
        }
        self.walked(l);
        // (what comes with a reference goes home before a register that may let the pair go)
        for i in [0, 1] {
            let (t, v) = vals[i];
            if wants[i] < tag::POLY { if heap(wants[i]) { self.inc(v) } continue }
            let (c, end) = (self.b.create_block(), self.b.create_block());
            let h = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::STR as i64);
            self.b.ins().brif(h, c, &[], end, &[]);
            self.go(c);
            self.inc(v);
            self.b.ins().jump(end, &[]);
            self.go(end);
        }
        for (i, d) in [a, b].into_iter().enumerate() {
            let (want, (t, v)) = (wants[i], vals[i]);
            if want < tag::STR { self.def(d, want, v, Known::No); continue }
            self.def_any(d, t, v, true, want);
            if want < tag::POLY { let l = self.loc(d); self.put(l, want, v); self.st[l] = Rs { t: T::Tag(want), dirty: false, heapy: true, pinned: false, pred: want, known: Known::No } }
        }
        Ok(())
    }
    /// `a in b`: the answer, or `None`: not here. The interpreter answers what the helper cannot.
    pub fn contains(&mut self, a: V, b: V) -> Option<Value> {
        let simple = matches!(a.t, tag::STR | tag::INT | tag::BOOL | tag::NONE);
        if a.t == tag::POLY && !matches!(b.t, tag::DICT | tag::SET) { return None }
        let i = match b.t { tag::DICT => leaf::DICT_HAS, tag::SET => leaf::SET_HAS, tag::STR if a.t == tag::STR => leaf::SEQ_HAS, tag::LIST | tag::TUPLE if simple => leaf::SEQ_HAS, _ => return None };
        if !simple && !matches!(a.t, tag::TUPLE | tag::FLOAT | tag::POLY) { return None }
        let sync = !simple || matches!(b.t, tag::TUPLE | tag::STR);
        if sync { self.fuel_out() }
        let r = self.leaf(i, 0, &[b, a]);
        if sync { self.fuel_in() }
        let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, r, 2);
        self.need(ok);
        Some(self.b.ins().icmp_imm_u(IntCC::NotEqual, r, 0))
    }
    /// The items of a tuple or list of `n` go to registers from `sr` on.
    pub fn unpack(&mut self, op: Op, sr: Reg, n: usize, a: Reg, fb: [u8; 4]) -> G<()> {
        let x = self.read(a, fb[2])?;
        let o = match x.t { tag::TUPLE => self.at.tuple, tag::LIST => self.at.list, _ => return self.slow(op, None) };
        let (p, len) = self.vec(x.v, o);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, len, n as i64);
        self.need(ok);
        let outs = self.p.sites.get(&(self.pc as u32)).map(|s| s.outs.clone()).unwrap_or_default();
        // every type first: when one differs, no register has changed yet
        let mut vals = vec![];
        for i in 0..n {
            let want = outs.get(i).copied().unwrap_or(tag::POLY);
            let e = i as i32 * 16;
            let t = self.load(types::I64, p, e);
            if want < tag::POLY && want != tag::UNB { let ok = self.b.ins().icmp_imm_u(IntCC::Equal, t, want as i64); self.need(ok) }
            let v = if want <= tag::NONE { self.k(0) } else { self.load(if want == tag::FLOAT { types::F64 } else { types::I64 }, p, e + 8) };
            vals.push((want, t, v));
        }
        for (i, (want, t, v)) in vals.into_iter().enumerate() {
            let d = sr + i as Reg;
            if want < tag::POLY && want != tag::UNB { self.def(d, want, v, Known::No) } else { let v = if want == tag::UNB { self.load(types::I64, p, i as i32 * 16 + 8) } else { v }; self.def_any(d, t, v, false, tag::POLY) }
        }
        Ok(())
    }
    /// The next item (or pair) of a native iterator.
    pub fn next(&mut self, op: Op, it: V, ds: &[Reg], t: usize, wants: &[u8]) -> G<()> {
        let pair = ds.len() == 2;
        // (an iterator that ends lets go of what it went through)
        self.own_all();
        self.fuel_out();
        let r = self.leaf(if pair { leaf::PAIR } else { leaf::NEXT }, 0, &[it]);
        self.fuel_in();
        let (yes, no, odd, ask, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block(), self.cold(), self.b.create_block());
        let one = self.b.ins().icmp_imm_u(IntCC::Equal, r, 1);
        self.b.ins().brif(one, yes, &[], no, &[]);
        self.go(no);
        self.b.ins().brif(r, odd, &[], ask, &[]);
        // the end, or an error
        self.go(odd);
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let e = self.b.ins().icmp_imm_u(IntCC::Equal, r, 3);
        let bad = self.b.create_block();
        self.b.ins().brif(e, end, &[], bad, &[]);
        self.go(bad);
        self.failed(r, x, None)?;
        self.go(end);
        let keep = self.st.clone();
        self.goto(t)?;
        self.st = keep;
        // an iterator that may run code
        self.go(ask);
        let keep = self.st.clone();
        self.slow(op, Some(t))?;
        let mut slow = std::mem::replace(&mut self.st, keep);
        let back = self.b.create_block();
        self.b.ins().jump(back, &[]);
        self.go(yes);
        let vals: Vec<(Value, Value)> = (0..ds.len()).map(|i| (self.load(types::I64, self.ctx, off::TMP + 16 * i as i32), self.load(types::I64, self.ctx, off::TMP + 16 * i as i32 + 8))).collect();
        // (all values are owned: they go home before anything can leave)
        for (d, (t, v)) in ds.iter().zip(&vals) { self.def_any(*d, *t, *v, true, tag::POLY) }
        for ((d, (t, v)), want) in ds.iter().zip(&vals).zip(wants) {
            if *want >= tag::POLY || *want == tag::UNB { continue }
            let ok = self.b.ins().icmp_imm_u(IntCC::Equal, *t, *want as i64);
            self.need_after(ok);
            let l = self.loc(*d);
            if *want > tag::NONE { let v = if *want == tag::FLOAT { self.b.ins().bitcast(types::F64, MemFlagsData::new(), *v) } else { *v }; self.put(l, *want, v) }
            self.st[l] = Rs { t: T::Tag(*want), dirty: false, heapy: heap(*want), pinned: false, pred: *want, known: Known::No };
        }
        let end = self.b.create_block();
        self.b.ins().jump(end, &[]);
        // the slow way joins with the types of the fast one
        let after = std::mem::take(&mut self.st);
        self.go(back);
        std::mem::swap(&mut self.st, &mut slow);
        for l in 0..self.st.len() {
            if let T::Tag(t) = after[l].t { if !after[l].dirty && matches!(self.st[l].t, T::Any) || l >= self.n { self.refetch(l, t); if after[l].known != Known::No { self.recheck(l, t, after[l].known) } } }
        }
        self.b.ins().jump(end, &[]);
        let slow = std::mem::replace(&mut self.st, after);
        for (a, b) in self.st.iter_mut().zip(slow) { a.heapy |= b.heapy; if matches!(a.known, Known::Shape(_)) { a.known = Known::No } }
        self.fresh = false;
        self.go(end);
        Ok(())
    }
    /// The next value of a generator.
    pub fn next_yield(&mut self, _op: Op, d: Reg, x: V, t: usize, want: u8) -> G<()> {
        self.publish()?;
        let r = self.send(nat::GEN, &[x])?;
        self.reload_globals();
        self.forget_globals();
        self.fuel_in();
        let (odd, fine, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.b.ins().brif(r, odd, &[], fine, &[]);
        self.go(odd);
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let e = self.b.ins().icmp_imm_u(IntCC::Equal, r, 3);
        let bad = self.b.create_block();
        self.b.ins().brif(e, end, &[], bad, &[]);
        self.go(bad);
        self.failed(r, x, None)?;
        self.go(end);
        self.goto(t)?;
        self.go(fine);
        let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
        self.result(d, t, v, want);
        Ok(())
    }
    /// A new list, tuple, dict or set of registers.
    pub fn build(&mut self, op: Op, d: Reg, sr: Reg, n: usize) -> G<()> {
        let kind = match op { Op::List { .. } => nat::LIST, Op::Tuple { .. } => nat::TUPLE, Op::Dict { .. } => nat::DICT, Op::Set { .. } => nat::SET, _ => return self.slow(op, None) };
        if n > 64 { return self.slow(op, None) }
        let Some(a) = self.args_any(sr, n)? else { return self.slow(op, None) };
        self.native(op, Some(d), kind, &a, false, (sr, n))
    }
    pub fn binary(&mut self, op: Op, o: BinOp, d: Reg, x: V, y: V) -> G<()> {
        if x.t == tag::INST { return self.inst_binary(op, o, d, x, y) }
        let plain = |t: u8| matches!(t, tag::NONE | tag::BOOL | tag::INT | tag::FLOAT | tag::STR | tag::BIG | tag::BYTES | tag::LIST | tag::TUPLE | tag::OTHER);
        let inplace = matches!(op, Op::IAdd { .. } | Op::IBin { .. });
        // `list += x` and `text += x` work in place
        if let (Op::IAdd { d, a, .. }, tag::STR, tag::STR) = (op, x.t, y.t) { if x.loc != usize::MAX { return self.grow(op, d, a, y) } }
        let any = |t: u8| plain(t) || t == tag::POLY;
        if !any(x.t) || !any(y.t) || inplace && x.t == tag::POLY || inplace && matches!(x.t, tag::LIST | tag::STR | tag::OTHER) { return self.slow(op, None) }
        let Some(i) = BINOPS.iter().position(|b| *b == o) else { return self.slow(op, None) };
        self.native(op, Some(d), nat::BIN | i as u64 | (inplace as u64) << 8, &[x, y], false, (0, 0))
    }
    /// A cell of a closure.
    pub fn load_cell(&mut self, op: Op, d: Reg, c: Reg, want: u8) -> G<()> {
        let x = self.read(c, tag::CELL)?;
        if x.t != tag::CELL { return self.slow(op, None) }
        if want == tag::UNB || want >= tag::POLY {
            let t = self.load(types::I64, x.v, self.at.rc + self.at.cell);
            self.need(t);
        }
        let p = self.b.ins().iadd_imm_u(x.v, (self.at.rc + self.at.cell) as i64);
        self.element(d, p, if want == tag::UNB { tag::POLY } else { want });
        Ok(())
    }
    pub fn store_cell(&mut self, op: Op, c: Reg, a: Reg, hint: u8) -> G<()> {
        let x = self.read(c, tag::CELL)?;
        let v = self.read(a, hint)?;
        if x.t != tag::CELL || v.t >= tag::POLY || v.t == tag::UNB { return self.slow(op, None) }
        let p = self.b.ins().iadd_imm_u(x.v, (self.at.rc + self.at.cell) as i64);
        let reg = self.b.ins().iadd_imm_u(x.v, (self.at.rc + self.at.cell_reg) as i64);
        self.replace(op, p, x, v, reg)
    }
    pub fn format(&mut self, op: Op, d: Reg, a: Reg, spec: Reg, conv: u8, hint: u8) -> G<()> {
        let (x, y) = (self.read(a, hint)?, self.read(spec, tag::STR)?);
        if y.t != tag::STR || !matches!(x.t, tag::NONE | tag::BOOL | tag::INT | tag::FLOAT | tag::STR | tag::BIG | tag::TUPLE | tag::LIST | tag::POLY) { return self.slow(op, None) }
        self.native(op, Some(d), nat::FORMAT | conv as u64, &[x, y], false, (0, 0))
    }
    pub fn concat(&mut self, op: Op, d: Reg, sr: Reg, n: usize) -> G<()> {
        let Some(a) = self.args_any(sr, n)? else { return self.slow(op, None) };
        if a.iter().any(|v| v.t != tag::STR && v.t != tag::POLY) || n > 64 { return self.slow(op, None) }
        self.native(op, Some(d), nat::CONCAT, &a, false, (0, 0))
    }
    /// Texts of `m` and `n` bytes: the engine compares very long ones, for it looks at the clock.
    fn not_long(&mut self, m: Value, n: Value) {
        let less = self.b.ins().umin(m, n);
        let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, less, crate::val::LONG as i64);
        self.need(ok);
    }
    /// Equality and order of texts and other plain values.
    pub fn compare_texts(&mut self, eq: bool, x: V, y: V) -> Value {
        if !eq {
            let ((_, m), (_, n)) = (self.vec(x.v, self.at.text), self.vec(y.v, self.at.text));
            self.not_long(m, n);
            return self.leaf(leaf::STR_CMP, 0, &[x, y]);
        }
        // the same object, or another length: no call
        let (ask, end) = (self.b.create_block(), self.b.create_block());
        self.b.append_block_param(end, types::I64);
        let same = self.b.ins().icmp(IntCC::Equal, x.v, y.v);
        let same = self.b.ins().uextend(types::I64, same);
        let next = self.b.create_block();
        self.b.ins().brif(same, end, &[same.into()], next, &[]);
        self.go(next);
        let ((_, m), (_, n)) = (self.vec(x.v, self.at.text), self.vec(y.v, self.at.text));
        let c = self.b.ins().icmp(IntCC::Equal, m, n);
        let z = self.k(0);
        self.b.ins().brif(c, ask, &[], end, &[z.into()]);
        self.go(ask);
        self.not_long(m, n);
        let r = self.leaf(leaf::STR_EQ, 0, &[x, y]);
        self.b.ins().jump(end, &[r.into()]);
        self.go(end);
        self.b.block_params(end)[0]
    }
    pub fn iterator(&mut self, op: Op, d: Reg, x: V) -> G<bool> {
        if !matches!(x.t, tag::TUPLE | tag::STR | tag::DICT | tag::SET | tag::RANGE | tag::BYTES | tag::ITER | tag::OTHER | tag::LIST) { return Ok(false) }
        self.native(op, Some(d), nat::ITER, &[x], false, (0, 0))?;
        Ok(true)
    }
}
