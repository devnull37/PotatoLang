//! From typed bytecode to Cranelift IR: one loop or one function at a time.
//!
//! Every register has a home (its slot in the frame, or in the native stack of a compiled call)
//! and a state that says where its value is now. Scalars live in machine registers and go home
//! only when somebody else may look. Counted values are borrowed as long as nothing can release
//! them. When a check fails, the code leaves through an exit that names the instruction to do
//! again and carries the values that are not at home: the interpreter goes on from there.
use super::flow::{self, Live, Use};
use super::host::{leaf, nat};
use super::{tag, At, Compiler, Exit, Item, Known, Site, Why, W_CATCH, W_MAT, W_RAISE, W_REFILL, W_THROW};
use crate::vm::Vm;
use crate::ast::{BinOp, CmpOp, UnOp};
use crate::comp::{Op, Reg, CONST, GLOBAL};
use crate::sym::s;
use crate::val::*;
use ptl_pyjit::condcodes::{FloatCC, IntCC};
use ptl_pyjit::ir::{Block, MemFlagsData, Type, Value};
use ptl_pyjit::{off, types, FunctionBuilder, InstBuilder, Variable, MATH1};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

/// What is known about a register.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum T {
    /// Nobody reads it again.
    Dead,
    /// At home, type unknown.
    Any,
    Tag(u8),
    /// `range(a, b, c)`, not made yet.
    Range,
    /// A range iterator that is not an object now: next value, items left, step.
    Count,
    /// An iterator over a list or tuple (this tag) that is not an object now: the register holds
    /// the sequence itself, at home. Its address, and the position.
    Walk(u8),
    /// `super()`, not made yet: its number in the compiler's list. The register holds the instance,
    /// borrowed.
    Super(u32),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rs {
    pub t: T,
    /// The value may not be at home.
    pub dirty: bool,
    /// Home may hold a counted value (perhaps an old one).
    pub heapy: bool,
    /// A borrowed value that outlives this activation.
    pub pinned: bool,
    /// The likely tag of an `Any`.
    pub pred: u8,
    pub known: Known,
}
pub type State = Vec<Rs>;
pub const DEAD: Rs = Rs { t: T::Dead, dirty: false, heapy: false, pinned: false, pred: tag::POLY, known: Known::No };

/// Give up on this unit.
pub struct Bail(pub &'static str);
pub type G<X> = Result<X, Bail>;

/// An operand in machine registers.
#[derive(Clone, Copy, PartialEq)]
pub struct V { pub t: u8, pub v: Value, pub known: Known, /// Its register, if it is one.
    pub loc: usize, pub lit: Option<i64> }

/// What stays the same while one unit is generated again and again until its types settle.
pub struct Plan {
    pub code: Rc<CodeRt>,
    pub live: Live,
    pub func: bool,
    /// A generator: the places where it goes on, each with the state there, and whether that is
    /// only a guess.
    pub yields: Vec<(usize, State, bool)>,
    /// A guess became a fact: the versions of the blocks start afresh.
    pub afresh: bool,
    /// The instructions of the unit: `lo..hi`.
    pub lo: usize,
    pub hi: usize,
    /// Global slots it uses.
    pub gl: Vec<u16>,
    /// Current tag of each of them, and what it is.
    pub gnow: Vec<(u8, Known)>,
    /// Payload of the builtin behind each of them.
    pub gword: Vec<u64>,
    /// (seen, result, first operand, second operand) of each instruction.
    pub fb: Vec<[u8; 4]>,
    pub bad: Vec<bool>,
    pub start: State,
    /// The states each block is made for (a few versions of it).
    pub assume: BTreeMap<usize, Vec<State>>,
    pub sites: HashMap<u32, Site>,
    /// Registers that hold arguments at the start.
    pub params: usize,
    /// Register of the closure cells, when the function has some.
    pub free: Option<(u16, u16)>,
    pub unit: u32,
    pub leaders: Vec<bool>,
}
/// Values that are not at home: register and kind.
type Away = Vec<(u16, T)>;
type Place = (usize, Why, i64, Option<Value>, Away);
struct Pending { blk: Block, id: u32, away: Away, refund: i64, fuel: Option<Value> }

pub struct Gen<'a, 'c, 'h> {
    pub b: FunctionBuilder<'a>,
    pub c: &'c mut Compiler,
    pub vm: &'c mut Vm<'h>,
    pub p: &'c mut Plan,
    pub at: At,
    pub st: State,
    /// What the code assumes about classes was checked since the last call.
    pub fresh: bool,
    vi: Vec<Option<Variable>>,
    vf: Vec<Option<Variable>>,
    va: Vec<Option<[Variable; 3]>>,
    pub ctx: Value,
    base: Value,
    gp: Variable,
    pub ext: Value,
    pub fuel: Variable,
    blocks: BTreeMap<(usize, usize), Block>,
    todo: BTreeSet<(usize, usize)>,
    done: BTreeSet<(usize, usize)>,
    pub exits: Vec<Exit>,
    pending: Vec<Pending>,
    /// Exits with the same place and state are one.
    places: HashMap<Place, Block>,
    /// Where the entry goes when the types are others.
    no: Option<Block>,
    changed: bool,
    pub pc: usize,
    /// Instructions of this block after the current one.
    pub rest: i64,
    /// The next instruction is done already.
    skip: bool,
    pub n: usize,
    host: ptl_pyjit::ir::FuncRef,
    dropf: ptl_pyjit::ir::FuncRef,
    pub leafs: [Option<ptl_pyjit::ir::FuncRef>; ptl_pyjit::LEAFS],
    pub nativef: Option<ptl_pyjit::ir::FuncRef>, /// Where the arguments of native calls go, and its size.
    pub argv: Option<(ptl_pyjit::ir::StackSlot, u32)>, /// An exit has more to save than there is room for.
    crowded: bool,
    /// Where a function ends with an exception.
    thrown: Option<Block>,
}

pub fn mf() -> MemFlagsData { MemFlagsData::trusted() }
pub fn heap(t: u8) -> bool { t >= tag::STR }
/// Counted values that can hold references to others (`Val::nests`).
pub fn nests(t: u8) -> bool { t >= tag::LIST && t != tag::RANGE }

impl<'a, 'c, 'h> Gen<'a, 'c, 'h> {
    pub fn new(mut b: FunctionBuilder<'a>, c: &'c mut Compiler, vm: &'c mut Vm<'h>, p: &'c mut Plan) -> G<Self> {
        let at = c.at;
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let ctx = b.block_params(entry)[0];
        let (im, bad) = (c.eng.imports, Bail("import"));
        let host = c.eng.import(im.host, b.func).ok_or(bad)?;
        let dropf = c.eng.import(im.drop, b.func).ok_or(Bail("import"))?;
        let base = if p.func { b.ins().load(types::I64, mf(), ctx, off::SP) } else { b.block_params(entry)[1] };
        let ext = b.ins().load(types::I64, mf(), ctx, off::EXT);
        let (gp, fuel) = (b.declare_var(types::I64), b.declare_var(types::I64));
        let n = p.code.code().nregs as usize;
        let total = n + p.gl.len();
        let v = b.ins().load(types::I64, mf(), ctx, off::FUEL);
        b.def_var(fuel, v);
        Ok(Gen { b, c, vm, at, fresh: false, leafs: [None; ptl_pyjit::LEAFS], nativef: None, argv: None, crowded: false, thrown: None, todo: BTreeSet::new(), done: BTreeSet::new(), st: vec![DEAD; total], vi: vec![None; total], vf: vec![None; total], va: vec![None; total], ctx, base, gp, ext, fuel, blocks: BTreeMap::new(), exits: vec![], pending: vec![], places: HashMap::new(), no: None, changed: false, pc: 0, rest: 0, skip: false, n, host, dropf, p })
    }

    // ---------------------------------------------------------------------------------- small parts

    pub fn k(&mut self, n: i64) -> Value { self.b.ins().iconst(types::I64, n) }
    pub fn load(&mut self, t: Type, p: Value, o: i32) -> Value { self.b.ins().load(t, mf(), p, o) }
    pub fn store(&mut self, v: Value, p: Value, o: i32) { self.b.ins().store(mf(), v, p, o); }
    pub fn cold(&mut self) -> Block { let x = self.b.create_block(); self.b.set_cold_block(x); x }
    pub fn go(&mut self, x: Block) { self.b.switch_to_block(x) }
    /// The register (or global) number behind an operand that is not a constant.
    pub fn loc(&self, r: Reg) -> usize { if r < CONST { r as usize } else { self.n + self.p.gl.iter().position(|g| *g == r - GLOBAL).unwrap_or(0) } }
    pub fn home(&mut self, l: usize) -> (Value, i32) { if l < self.n { (self.base, l as i32 * 16) } else { (self.b.use_var(self.gp), self.p.gl[l - self.n] as i32 * 16) } }
    pub fn reload_globals(&mut self) {
        if self.p.gl.is_empty() { return }
        let t = self.load(types::I64, self.ctx, off::GLOBALS);
        let g = self.load(types::I64, t, self.p.code.module as i32 * 8);
        self.b.def_var(self.gp, g);
    }
    pub fn iv(&mut self, l: usize) -> Variable { *self.vi[l].get_or_insert_with(|| self.b.declare_var(types::I64)) }
    pub fn fv(&mut self, l: usize) -> Variable { *self.vf[l].get_or_insert_with(|| self.b.declare_var(types::F64)) }
    fn av(&mut self, l: usize) -> [Variable; 3] { *self.va[l].get_or_insert_with(|| [self.b.declare_var(types::I64), self.b.declare_var(types::I64), self.b.declare_var(types::I64)]) }
    pub fn get(&mut self, l: usize, t: u8) -> Value { if t == tag::FLOAT { let v = self.fv(l); self.b.use_var(v) } else { let v = self.iv(l); self.b.use_var(v) } }
    pub fn put(&mut self, l: usize, t: u8, v: Value) { if t == tag::FLOAT { let x = self.fv(l); self.b.def_var(x, v) } else { let x = self.iv(l); self.b.def_var(x, v) } }
    pub fn aux(&mut self, l: usize) -> [Value; 3] { self.av(l).map(|v| self.b.use_var(v)) }
    pub fn set_aux(&mut self, l: usize, v: [Value; 3]) { for (x, v) in self.av(l).into_iter().zip(v) { self.b.def_var(x, v) } }

    pub fn inc(&mut self, p: Value) { let n = self.load(types::I64, p, 0); let n = self.b.ins().iadd_imm_u(n, 1); self.store(n, p, 0) }
    /// Release a value whose tag is only known at run time.
    pub fn dec(&mut self, t: Value, p: Value) {
        let (a, z, m, end) = (self.b.create_block(), self.cold(), self.b.create_block(), self.b.create_block());
        let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::STR as i64);
        self.b.ins().brif(c, a, &[], end, &[]);
        self.go(a);
        let n = self.load(types::I64, p, 0);
        let n = self.b.ins().iadd_imm_s(n, -1);
        self.b.ins().brif(n, m, &[], z, &[]);
        self.go(z);
        self.store(t, self.ctx, off::TMP);
        self.store(p, self.ctx, off::TMP + 8);
        self.b.ins().call(self.dropf, &[self.ctx]);
        self.b.ins().jump(end, &[]);
        self.go(m);
        self.store(n, p, 0);
        self.b.ins().jump(end, &[]);
        self.go(end);
    }
    /// Move a value (its reference included) home, and release what was there.
    pub fn put_home(&mut self, l: usize, t: Value, v: Value, heapy: bool) {
        let (h, o) = self.home(l);
        let old = heapy.then(|| (self.load(types::I64, h, o), self.load(types::I64, h, o + 8)));
        self.store(t, h, o);
        self.store(v, h, o + 8);
        if let Some((t, p)) = old { self.dec(t, p) }
    }
    pub fn bits(&mut self, t: u8, v: Value) -> Value { if t == tag::FLOAT { self.b.ins().bitcast(types::I64, MemFlagsData::new(), v) } else { v } }
    pub fn borrowed(&self, l: usize) -> bool { let r = &self.st[l]; r.dirty && !r.pinned && matches!(r.t, T::Tag(t) if heap(t)) }

    /// After this no register borrows: things may be released.
    pub fn own_all(&mut self) {
        let supers: Vec<(usize, u32)> = (0..self.n).filter_map(|l| if let T::Super(i) = self.st[l].t { Some((l, i)) } else { None }).collect();
        for (l, _) in &supers { let v = self.get(*l, tag::INST); self.inc(v) }
        let ls: Vec<usize> = (0..self.st.len()).filter(|l| self.borrowed(*l)).collect();
        for l in &ls { let T::Tag(t) = self.st[*l].t else { continue }; let v = self.get(*l, t); self.inc(v) }
        for l in ls {
            let T::Tag(t) = self.st[l].t else { continue };
            let (v, tv) = (self.get(l, t), self.k(t as i64));
            self.put_home(l, tv, v, self.st[l].heapy);
            self.st[l].dirty = false;
            self.st[l].heapy = true;
        }
        for (l, i) in supers { self.make_super(l, i) }
    }
    /// The object goes home; it takes over a reference to the instance.
    fn make_super(&mut self, l: usize, i: u32) {
        let v = self.get(l, tag::INST);
        self.st[l] = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: tag::OTHER, known: Known::No };
        let t = self.k(tag::INST as i64);
        self.store(t, self.ctx, off::TMP);
        self.store(v, self.ctx, off::TMP + 8);
        self.call_host(W_MAT | l as u64, self.p.unit as u64 | (3 | (i as u64) << 8) << 32);
    }
    /// Bring one register home.
    pub fn send_home(&mut self, l: usize) -> G<()> {
        let r = self.st[l];
        match r.t {
            T::Range | T::Count | T::Walk(_) => {
                self.own_all();
                let mut v = self.aux(l);
                if let T::Walk(_) = r.t { v[0] = v[1] }
                for (i, v) in v.into_iter().enumerate() { self.store(v, self.ctx, off::TMP + 8 * i as i32) }
                self.call_host(W_MAT | l as u64, self.p.unit as u64 | match r.t { T::Range => 0, T::Count => 1 << 32, _ => 2 << 32 });
                self.st[l] = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: if r.t == T::Range { tag::RANGE } else { tag::ITER }, known: Known::No };
            }
            T::Super(_) => self.own_all(),
            T::Tag(t) if r.dirty => {
                if heap(t) {
                    if r.pinned { let v = self.get(l, t); self.inc(v); if r.heapy { self.st[l].dirty = false; self.own_all(); self.st[l].dirty = true } let k = self.k(t as i64); self.put_home(l, k, v, r.heapy); self.st[l].dirty = false; self.st[l].pinned = false; self.st[l].heapy = true } else { self.own_all() }
                    return Ok(());
                }
                if r.heapy { self.own_all() }
                let v = if t <= tag::NONE { self.k(0) } else { let v = self.get(l, t); self.bits(t, v) };
                let k = self.k(t as i64);
                self.put_home(l, k, v, r.heapy);
                self.st[l].dirty = false;
                self.st[l].heapy = false;
            }
            _ => {}
        }
        Ok(())
    }

    // --------------------------------------------------------------------------------------- exits

    /// A block that leaves the unit before instruction `pc` (or after, with `refund` of the rest).
    pub fn exit(&mut self, pc: usize, why: Why, refund: i64, fuel: Option<Value>) -> Block {
        let away: Away = self.st.iter().enumerate().filter(|(_, r)| matches!(r.t, T::Range | T::Count | T::Walk(_) | T::Super(_)) || r.dirty && matches!(r.t, T::Tag(_))).map(|(l, r)| (l as u16, r.t)).collect();
        let place = (pc, why, refund, fuel, away);
        if let Some(b) = self.places.get(&place) { return *b }
        let blk = self.cold();
        let id = self.note_exit(pc, why, &place.4);
        self.pending.push(Pending { blk, id, away: place.4.clone(), refund, fuel });
        self.places.insert(place, blk);
        blk
    }
    /// The number of the exit at block `x`.
    pub fn pending_id(&self, x: Block) -> usize { self.pending.iter().rev().find(|p| p.blk == x).map_or(0, |p| p.id as usize) }
    fn note_exit(&mut self, pc: usize, why: Why, away: &Away) -> u32 {
        let items: Vec<(u16, Item)> = away.iter().map(|(l, t)| (*l, match t { T::Tag(t) => Item::Tag(*t), T::Range => Item::Range, T::Count => Item::Count, T::Super(i) => Item::Super(*i), _ => Item::Walk })).collect();
        // (the dump area has only this much for it)
        let most = if self.p.func { self.n + super::PAD } else { ptl_pyjit::SPARE };
        if items.iter().map(|x| x.1.words()).sum::<usize>() > most { self.crowded = true }
        self.exits.push(Exit { pc: pc as u32, why, items, count: Default::default(), init: false });
        self.exits.len() as u32 - 1
    }
    /// Store the values that are away from `dump` on, for the engine to put them in their places.
    fn spill(&mut self, dump: Value, away: &Away) -> i32 {
        let mut n = 0;
        for (l, t) in away {
            let l = *l as usize;
            match t {
                T::Tag(t) => if *t > tag::NONE { let v = self.get(l, *t); let v = self.bits(*t, v); self.store(v, dump, n * 8); n += 1 },
                T::Walk(_) => { let a = self.aux(l); self.store(a[1], dump, n * 8); n += 1 }
                T::Super(_) => { let v = self.get(l, tag::INST); self.store(v, dump, n * 8); n += 1 }
                _ => for v in self.aux(l) { self.store(v, dump, n * 8); n += 1 },
            }
        }
        n
    }
    /// Leave before this instruction unless `ok`.
    pub fn need(&mut self, ok: Value) {
        let x = self.exit(self.pc, Why::Guard, self.rest + 1, None);
        let c = self.b.create_block();
        self.b.ins().brif(ok, c, &[], x, &[]);
        self.go(c);
    }
    pub fn refuse(&mut self, bad: Value) {
        let x = self.exit(self.pc, Why::Guard, self.rest + 1, None);
        let c = self.b.create_block();
        self.b.ins().brif(bad, x, &[], c, &[]);
        self.go(c);
    }
    fn flush_exits(&mut self) {
        if let Some(no) = self.no { self.go(no); let e = self.k(tag::REFUSED as i64); self.b.ins().return_(&[e]); }
        if let Some(b) = self.thrown {
            self.go(b);
            self.store(self.base, self.ctx, off::SP);
            let (t, z) = (self.k(tag::THREW as i64), self.k(0));
            self.b.ins().return_(&[t, z]);
        }
        if self.pending.is_empty() { return }
        let tail = self.cold();
        for _ in 0..3 { self.b.append_block_param(tail, types::I64); }
        for p in std::mem::take(&mut self.pending) {
            self.go(p.blk);
            let f = match p.fuel { Some(f) => f, None => self.b.use_var(self.fuel) };
            let f = if p.refund != 0 { self.b.ins().iadd_imm_s(f, p.refund) } else { f };
            let dump = self.load(types::I64, self.ctx, off::DUMP);
            let n = self.spill(dump, &p.away);
            let id = self.k(self.p.unit as i64 | (p.id as i64) << 32);
            let end = if n > 0 { self.b.ins().iadd_imm_u(dump, n as i64 * 8) } else { dump };
            self.b.ins().jump(tail, &[f.into(), id.into(), end.into()]);
        }
        self.go(tail);
        let ps: Vec<Value> = self.b.block_params(tail).to_vec();
        self.store(ps[0], self.ctx, off::FUEL);
        let rec = self.load(types::I64, self.ctx, off::REC);
        self.store(ps[1], rec, off::REC_UNIT);
        self.store(self.base, rec, off::REC_BASE);
        self.store(ps[2], rec, off::REC_DUMP);
        let rec = self.b.ins().iadd_imm_u(rec, off::REC_SIZE);
        self.store(rec, self.ctx, off::REC);
        self.store(ps[2], self.ctx, off::DUMP);
        let e = self.k(tag::EXIT as i64);
        if self.p.func { let z = self.k(0); self.b.ins().return_(&[e, z]); } else { self.b.ins().return_(&[e]); }
    }

    // ------------------------------------------------------------------------------------- operands

    pub fn fix(&mut self, l: usize, t: u8) -> V {
        let (h, o) = self.home(l);
        let x = self.load(types::I64, h, o);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, x, t as i64);
        self.need(ok);
        let v = self.load(if t == tag::FLOAT { types::F64 } else { types::I64 }, h, o + 8);
        self.put(l, t, v);
        let mut known = Known::No;
        if l >= self.n {
            let (now, k) = self.p.gnow[l - self.n];
            if now == t { known = k }
            match (known, t) {
                (Known::Code(k), tag::FUNC) => self.is_code(v, k),
                (Known::User(k), tag::CLASS) => self.is_class(v, k),
                (Known::Module(i), tag::MODULE) => { let ok = self.b.ins().icmp_imm_u(IntCC::Equal, v, i as i64); self.need(ok) }
                (Known::Native(i), tag::NFUNC) => { let ok = self.b.ins().icmp_imm_u(IntCC::Equal, v, i as i64); self.need(ok) }
                (Known::Bound(k), tag::BOUND) => { let w = self.bound_ptr(k); let ok = self.b.ins().icmp(IntCC::Equal, v, w); self.need(ok) }
                (_, tag::UNB) => {}
                _ => known = Known::No,
            }
        }
        let r = &mut self.st[l];
        *r = Rs { t: T::Tag(t), dirty: false, heapy: heap(t), pinned: false, pred: t, known };
        V { t, v, known, loc: l, lit: None }
    }
    /// Check that function `p` runs code `k` of the compiler's list.
    pub fn is_code(&mut self, p: Value, k: u32) {
        let at = self.c.ext_code(k);
        let have = self.load(types::I64, p, self.at.rc + self.at.func_code);
        let want = self.load(types::I64, self.ext, at as i32 * 8);
        let ok = self.b.ins().icmp(IntCC::Equal, have, want);
        self.need(ok);
    }
    /// Check that `p` is the class with root shape `k`.
    pub fn is_class(&mut self, p: Value, k: u32) {
        let want = self.class_ptr(k);
        let ok = self.b.ins().icmp(IntCC::Equal, p, want);
        self.need(ok);
    }
    pub fn bound_ptr(&mut self, k: u32) -> Value { let v = self.c.bound[k as usize].clone(); let at = self.c.ext_val(&v); self.load(types::I64, self.ext, at as i32 * 8) }
    pub fn class_ptr(&mut self, k: u32) -> Value { let at = self.c.ext_class(self.vm, k); self.load(types::I64, self.ext, at as i32 * 8) }
    pub fn builtin_ptr(&mut self, c: crate::sym::Sym) -> Value { let at = self.c.ext_val(&Val::Class(crate::obj::builtin_class(c))); self.load(types::I64, self.ext, at as i32 * 8) }
    fn builtin(&mut self, l: usize, known: Known) -> V {
        let i = l - self.n;
        let v = match known { Known::Native(n) => self.k(n as i64), _ => { let at = self.c.ext_builtin(self.p.code.module, self.p.gl[i], self.p.gword[i]); self.load(types::I64, self.ext, at as i32 * 8) } };
        V { t: known.tag(), v, known, loc: l, lit: None }
    }
    /// Operand `x`; `hint`: the tag seen here before.
    pub fn read(&mut self, x: Reg, hint: u8) -> G<V> {
        if (CONST..GLOBAL).contains(&x) {
            let k = (x - CONST) as usize;
            let c = self.p.code.consts[k].clone();
            let t = c.tag();
            let v = match &c {
                Val::Int(n) => { let v = self.k(*n); return Ok(V { t, v, known: Known::No, loc: usize::MAX, lit: Some(*n) }) }
                Val::Bool(b) => self.k(b.get() as i64),
                Val::Float(f) => self.b.ins().f64const(f.get()),
                _ if heap(t) => { let at = self.c.ext_const(&self.p.code, k as u32); self.load(types::I64, self.ext, at as i32 * 8) }
                _ => self.k(0),
            };
            return Ok(V { t, v, known: Known::No, loc: usize::MAX, lit: None });
        }
        let l = self.loc(x);
        let r = self.st[l];
        Ok(match r.t {
            T::Tag(t) => {
                let v = if t <= tag::NONE { self.k(0) } else { self.get(l, t) };
                // a global without a value is the builtin of that name
                if t == tag::UNB && l >= self.n && r.known != Known::No { return Ok(self.builtin(l, r.known)) }
                V { t, v, known: r.known, loc: l, lit: None }
            }
            T::Any => {
                let mut t = if r.pred < tag::POLY { r.pred } else { hint };
                if l >= self.n && t >= tag::POLY { t = self.p.gnow[l - self.n].0 }
                if t >= tag::POLY { return Ok(V { t: tag::POLY, v: self.base, known: Known::No, loc: l, lit: None }) }
                let v = self.fix(l, t);
                if t == tag::UNB && l >= self.n && v.known != Known::No { return Ok(self.builtin(l, v.known)) }
                v
            }
            T::Range | T::Count | T::Walk(_) | T::Super(_) => V { t: tag::VIRT, v: self.base, known: Known::No, loc: l, lit: None },
            T::Dead => return Err(Bail("dead operand")),
        })
    }
    /// Give `d` a value: a scalar, or a counted value that something else keeps alive.
    pub fn def(&mut self, d: Reg, t: u8, v: Value, known: Known) {
        let l = self.loc(d);
        if t > tag::NONE { self.put(l, t, v) }
        let h = self.st[l].heapy;
        self.st[l] = Rs { t: T::Tag(t), dirty: true, heapy: h, pinned: false, pred: t, known };
    }
    /// Give `d` a value of any kind; `owned`: its reference comes with it.
    pub fn def_any(&mut self, d: Reg, t: Value, v: Value, owned: bool, pred: u8) {
        let l = self.loc(d);
        if !owned {
            let (a, end) = (self.b.create_block(), self.b.create_block());
            let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::STR as i64);
            self.b.ins().brif(c, a, &[], end, &[]);
            self.go(a);
            self.inc(v);
            self.b.ins().jump(end, &[]);
            self.go(end);
        }
        let heapy = self.st[l].heapy;
        if heapy { self.st[l].dirty = false; self.st[l].t = T::Dead; self.own_all() }
        self.put_home(l, t, v, heapy);
        self.st[l] = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred, known: Known::No };
    }
    pub fn float(&mut self, x: V) -> Value { if x.t == tag::FLOAT { x.v } else { self.b.ins().fcvt_from_sint(types::F64, x.v) } }

    // --------------------------------------------------------------------------------------- calls

    pub fn call_host(&mut self, what: u64, arg: u64) -> Value {
        let (w, a) = (self.k(what as i64), self.k(arg as i64));
        let c = self.b.ins().call(self.host, &[self.ctx, w, self.base, a]);
        self.b.inst_results(c)[0]
    }
    pub fn forget_globals(&mut self) {
        self.fresh = false;
        for r in &mut self.st { if matches!(r.known, Known::Shape(_)) { r.known = Known::No } }
        for l in self.n..self.st.len() {
            let r = self.st[l];
            let pred = match r.t { T::Tag(t) => t, _ => r.pred };
            self.st[l] = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred, known: Known::No };
        }
    }
    /// Everything another function could look at goes home.
    pub fn publish(&mut self) -> G<()> {
        self.own_all();
        for l in self.n..self.st.len() { if self.st[l].dirty { self.send_home(l)? } }
        Ok(())
    }
    /// Let the interpreter do this one instruction. `jump`: where it may go besides on.
    pub fn slow(&mut self, op: Op, jump: Option<usize>) -> G<()> {
        if !flow::single(&op) && (self.p.func || !flow::framed(&op)) { return self.leave(Why::Cold) }
        if self.surely(op, jump)? { return Ok(()) }
        let (mut reads, mut writes, mut takes) = (vec![], vec![], vec![]);
        let _ = flow::operands(&op, &mut |r, u| if !(CONST..GLOBAL).contains(&r) { match u { Use::Read => reads.push(r), Use::Write => writes.push(r), Use::Take => { reads.push(r); takes.push(r) } } });
        // what the instruction reads, what something borrows, and globals: the engine puts them home.
        // (And what it writes, where an exception handler may look at the old value.)
        let mut ls: Vec<usize> = reads.iter().chain(writes.iter().filter(|r| **r >= GLOBAL || self.p.live.at(self.pc, **r as usize))).map(|r| self.loc(*r)).collect();
        ls.extend((0..self.st.len()).filter(|l| self.borrowed(*l) || *l >= self.n || matches!(self.st[*l].t, T::Super(_))));
        ls.sort_unstable();
        ls.dedup();
        if super::trace() { let t = reads.iter().map(|r| format!("{r}:{:?}/{}/{:?}", self.st[self.loc(*r)].t, self.st[self.loc(*r)].pred, self.st[self.loc(*r)].known)).collect::<Vec<_>>().join(" "); self.c.why.insert((self.p.unit, self.pc as u32), format!("{t} fb {:?}", self.p.fb[self.pc])); }
        ls.retain(|l| { let r = &self.st[*l]; matches!(r.t, T::Range | T::Count | T::Walk(_) | T::Super(_)) || r.dirty && matches!(r.t, T::Tag(_)) });
        let away: Away = ls.iter().map(|l| (*l as u16, self.st[*l].t)).collect();
        let mut home = 0;
        if !away.is_empty() {
            home = self.note_exit(self.pc, Why::Other, &away) as u64 + 1;
            let dump = self.load(types::I64, self.ctx, off::DUMP);
            self.spill(dump, &away);
        }
        for l in ls {
            let x = &mut self.st[l];
            match x.t {
                T::Super(_) => *x = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: tag::OTHER, known: Known::No },
                T::Range | T::Count | T::Walk(_) => *x = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: if x.t == T::Range { tag::RANGE } else { tag::ITER }, known: Known::No },
                T::Tag(t) => { x.dirty = false; x.pinned = false; x.heapy = heap(t) }
                _ => x.dirty = false,
            }
        }
        // (the interpreter charges for the instruction itself)
        self.spend(-1);
        self.fuel_out();
        let r = self.call_host(self.pc as u64 | (self.p.unit as u64) << 32, home);
        self.fuel_in();
        self.reload_globals();
        self.forget_globals();
        for t in takes { let l = self.loc(t); self.st[l] = Rs { heapy: true, ..DEAD } }
        let res = self.p.fb[self.pc][1];
        for d in &writes { let l = self.loc(*d); self.st[l] = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: if writes.len() == 1 { res } else { tag::POLY }, known: Known::No } }
        // 0: go on, 1: jump, 2: an error, 3: go on elsewhere
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let (cont, more) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(r, more, &[], cont, &[]);
        self.go(more);
        if let Some(t) = jump {
            let taken = self.b.create_block();
            let odd = self.b.create_block();
            let c = self.b.ins().icmp_imm_u(IntCC::Equal, r, 1);
            self.b.ins().brif(c, taken, &[], odd, &[]);
            self.go(odd);
            self.failed(r, x, None)?;
            self.go(taken);
            self.goto(t)?;
        } else { self.failed(r, x, None)? }
        self.go(cont);
        Ok(())
    }
    /// Let the engine do this one instruction on its operands: no frame is needed. `false`: not here.
    fn surely(&mut self, op: Op, jump: Option<usize>) -> G<bool> {
        // (operands, those that are used up, results)
        let (regs, temps, outs): (Vec<Reg>, (Reg, usize), Vec<Reg>) = match op {
            Op::Call { d, s, n } | Op::CallMethod { d, s, n, .. } | Op::CallKw { d, s, n, .. } => ((s..=s + n as Reg).collect(), (s, n as usize + 1), vec![d]),
            Op::CallEx { d, f, a, k } => (vec![f, a, k], (k, 1), vec![d]),
            Op::GetAttr { d, a, .. } | Op::Un { d, a, .. } | Op::Not { d, a } | Op::GetIter { d, a } | Op::ForIter { d, it: a, .. } => (vec![a], (0, 0), vec![d]),
            Op::SetAttr { a, v, .. } => (vec![a, v], (0, 0), vec![]),
            Op::DelAttr { a, .. } | Op::JT { a, .. } | Op::JF { a, .. } => (vec![a], (0, 0), vec![]),
            Op::GetItem { d, a, i: b } | Op::Add { d, a, b } | Op::Sub { d, a, b } | Op::Mul { d, a, b } | Op::Bin { d, a, b, .. } | Op::Cmp { d, a, b, .. } | Op::IAdd { d, a, b } | Op::IBin { d, a, b, .. } | Op::Format { d, a, spec: b, .. } => (vec![a, b], (0, 0), vec![d]),
            Op::SetItem { a, i, v } | Op::DictPut { d: a, k: i, v } => (vec![a, i, v], (0, 0), vec![]),
            Op::DelItem { a, i } | Op::JCmp { a, b: i, .. } | Op::SetAdd { l: a, a: i } | Op::ListExtend { l: a, a: i } | Op::DictMerge { d: a, a: i, .. } => (vec![a, i], (0, 0), vec![]),
            Op::ForPair { a, b, it, .. } => (vec![it], (0, 0), vec![a, b]),
            Op::Unpack { s, n: 2, a } => (vec![a], (0, 0), vec![s, s + 1]),
            _ => return Ok(false),
        };
        if regs.len() > 40 { return Ok(false) }
        let mut a = vec![];
        for r in regs {
            let v = if r < CONST {
                let l = self.loc(r);
                match self.st[l].t {
                    T::Any => V { t: tag::POLY, v: self.base, known: Known::No, loc: l, lit: None },
                    T::Range | T::Count | T::Walk(_) => { self.send_home(l)?; V { t: tag::POLY, v: self.base, known: Known::No, loc: l, lit: None } }
                    T::Tag(t) if t != tag::UNB => self.read(r, t)?,
                    _ => return Ok(false),
                }
            } else { self.read(r, tag::POLY)? };
            if v.t == tag::UNB || v.t == tag::VIRT { return Ok(false) }
            a.push(v);
        }
        let held = if a.iter().any(|v| v.loc >= self.n && v.loc != usize::MAX) { nat::HELD } else { 0 };
        self.publish()?;
        let r = self.send(nat::OP | held | (self.p.unit as u64) << 32 | self.pc as u64, &a)?;
        self.fuel_in();
        self.reload_globals();
        self.forget_globals();
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let (cont, more) = (self.b.create_block(), self.cold());
        self.b.ins().brif(r, more, &[], cont, &[]);
        self.go(more);
        if let Some(t) = jump {
            let (taken, odd) = (self.b.create_block(), self.b.create_block());
            let c = self.b.ins().icmp_imm_u(IntCC::Equal, r, 1);
            self.b.ins().brif(c, taken, &[], odd, &[]);
            self.go(odd);
            self.failed(r, x, None)?;
            self.go(taken);
            self.goto(t)?;
        } else { self.failed(r, x, None)? }
        self.go(cont);
        // (first the results: what is let go below may run code that uses the same place)
        let got: Vec<(Value, Value)> = (0..outs.len()).map(|i| (self.load(types::I64, self.ctx, off::TMP + 16 * i as i32), self.load(types::I64, self.ctx, off::TMP + 16 * i as i32 + 8))).collect();
        self.used(temps.0, temps.1);
        let want = if outs.len() == 1 { self.p.fb[self.pc][1] } else { tag::POLY };
        for (d, (t, v)) in outs.iter().zip(got) { self.def_any(*d, t, v, true, if want == tag::UNB { tag::POLY } else { want }) }
        Ok(true)
    }
    /// `x += y` for two texts: `d` gives its reference away, so that the text can grow in place.
    pub fn grow(&mut self, op: Op, d: Reg, a: Reg, y: V) -> G<()> {
        let (ld, la) = (self.loc(d), self.loc(a));
        if matches!(self.st[ld].t, T::Range | T::Count | T::Walk(_) | T::Super(_) | T::Dead | T::Tag(tag::UNB)) || y.loc == ld && ld != la || ld != la && a >= CONST { return self.slow(op, None) }
        self.publish()?;
        for l in [ld, la] { if self.st[l].dirty { self.send_home(l)? } }
        let (h, o) = self.home(ld);
        let (t, w) = (self.load(types::I64, h, o), self.load(types::I64, h, o + 8));
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, t, tag::STR as i64);
        self.need(ok);
        let z = self.k(0);
        if la != ld {
            let v = self.get(la, tag::STR);
            let same = self.b.ins().icmp(IntCC::Equal, v, w);
            self.need(same);
            self.dec(t, w);
            self.put_home(la, z, z, false);
            self.st[la] = Rs { heapy: false, ..DEAD };
        }
        self.put_home(ld, z, z, false);
        self.store(t, self.ctx, off::TMP);
        self.store(w, self.ctx, off::TMP + 8);
        let r = self.send(nat::GROW, &[y])?;
        self.fuel_in();
        let (t, v) = (self.load(types::I64, self.ctx, off::TMP), self.load(types::I64, self.ctx, off::TMP + 8));
        self.put_home(ld, t, v, false);
        self.st[ld] = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: tag::STR, known: Known::No };
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        let (bad, fine) = (self.cold(), self.b.create_block());
        self.b.ins().brif(r, bad, &[], fine, &[]);
        self.go(bad);
        self.failed(r, x, None)?;
        self.go(fine);
        self.put(ld, tag::STR, v);
        self.st[ld].t = T::Tag(tag::STR);
        Ok(())
    }
    /// The engine answered `r`, not 0: go to the `except` part of this unit when that is an error
    /// it catches; else leave at `x`. `fuel`: the count before the rest of the block is paid for.
    pub fn failed(&mut self, r: Value, x: Block, fuel: Option<Value>) -> G<()> {
        let c = self.p.code.clone();
        let h = c.code().handlers.iter().filter(|h| (h.start as usize) <= self.pc && self.pc < h.end as usize).max_by_key(|h| h.depth).copied();
        if h.is_none() && self.p.func { return self.throw(r, x, fuel) }
        let Some(h) = h.filter(|h| { let t = h.target as usize; !self.p.func && t >= self.p.lo && t < self.p.hi && self.p.fb[t][0] != 0 }) else { self.b.ins().jump(x, &[]); return Ok(()) };
        let keep = self.st.clone();
        let mine = self.cold();
        let e = self.b.ins().icmp_imm_u(IntCC::Equal, r, 2);
        self.b.ins().brif(e, mine, &[], x, &[]);
        self.go(mine);
        let was = self.b.use_var(self.fuel);
        match fuel { Some(f) => self.b.def_var(self.fuel, f), None => self.spend(-self.rest) }
        for l in 0..self.st.len() { self.send_home(l)? }
        let rest = std::mem::take(&mut self.rest);
        self.fuel_out();
        let r = self.call_host(W_CATCH, self.pc as u64 + 1);
        let (no, ok) = (self.cold(), self.b.create_block());
        self.b.ins().brif(r, no, &[], ok, &[]);
        // (nothing catches it: the exit gives the rest of the block back itself)
        self.go(no);
        self.b.def_var(self.fuel, was);
        self.b.ins().jump(x, &[]);
        self.go(ok);
        self.forget_globals();
        let l = self.loc(h.reg);
        self.st[l] = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: tag::INST, known: Known::No };
        self.goto(h.target as usize)?;
        self.rest = rest;
        self.st = keep;
        Ok(())
    }
    /// The engine answered `r`, not 0, in a function without a handler for it: an exception leaves the
    /// function.
    fn throw(&mut self, r: Value, x: Block, fuel: Option<Value>) -> G<()> {
        let keep = self.st.clone();
        let mine = self.cold();
        let e = self.b.ins().icmp_imm_u(IntCC::Equal, r, 2);
        self.b.ins().brif(e, mine, &[], x, &[]);
        self.go(mine);
        let was = self.b.use_var(self.fuel);
        match fuel { Some(f) => self.b.def_var(self.fuel, f), None => self.spend(-self.rest) }
        // (what is still to come is not charged)
        let rest = std::mem::take(&mut self.rest);
        self.fuel_out();
        self.rest = rest;
        // (the engine empties the registers of this activation too)
        for l in self.n..self.st.len() { if self.st[l].dirty { self.send_home(l)? } }
        let r = self.call_host(W_THROW, self.p.unit as u64 | (self.pc as u64 + 1) << 32);
        self.b.def_var(self.fuel, was);
        let end = match self.thrown { Some(b) => b, None => { let b = self.cold(); self.thrown = Some(b); b } };
        self.b.ins().brif(r, x, &[], end, &[]);
        self.st = keep;
        Ok(())
    }
    /// The activation ends: borrowed values just end; globals go home; the homes let go.
    fn empty(&mut self) -> G<()> {
        for l in 0..self.n { let h = self.st[l].heapy; self.st[l] = Rs { heapy: h, ..DEAD } }
        self.publish()?;
        for l in 0..self.n { if self.st[l].heapy { let z = self.k(0); self.put_home(l, z, z, true) } }
        self.store(self.base, self.ctx, off::SP);
        Ok(())
    }
    /// Raise the value in register `a`.
    fn raise(&mut self, a: Reg) -> G<()> {
        let x = self.read(a, self.p.fb[self.pc][1])?;
        // (a name that is not bound: the interpreter says so)
        if x.t == tag::VIRT || x.t == tag::UNB && a >= GLOBAL { return self.leave(Why::Cold) }
        // (`raise C` runs the `__init__` of the class, which can read and change globals)
        self.publish()?;
        let (t, v) = self.open(x);
        let (own, end) = (self.b.create_block(), self.b.create_block());
        let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::STR as i64);
        self.b.ins().brif(c, own, &[], end, &[]);
        self.go(own);
        self.inc(v);
        self.b.ins().jump(end, &[]);
        self.go(end);
        self.store(t, self.ctx, off::TMP);
        self.store(v, self.ctx, off::TMP + 8);
        self.fuel_out();
        let r = self.call_host(W_RAISE, 0);
        self.fuel_in();
        self.reload_globals();
        self.forget_globals();
        let x = self.exit(self.pc + 1, Why::Other, self.rest, None);
        self.failed(r, x, None)?;
        self.pc = usize::MAX;
        Ok(())
    }
    /// Leave before this instruction, always.
    pub fn leave(&mut self, why: Why) -> G<()> {
        let x = self.exit(self.pc, why, self.rest + 1, None);
        self.b.ins().jump(x, &[]);
        let b = self.b.create_block();
        self.go(b);
        self.pc = usize::MAX;
        Ok(())
    }
    /// Go to instruction `t`, with the state that place expects.
    pub fn goto(&mut self, t: usize) -> G<()> {
        let inside = t >= self.p.lo && t < self.p.hi;
        if !inside || self.p.fb[t][0] == 0 {
            let x = self.exit(t, if inside { Why::Cold } else { Why::Done }, 0, None);
            self.b.ins().jump(x, &[]);
            return Ok(());
        }
        let keep = self.st.clone();
        for l in 0..self.n { if !self.p.live.at(t, l) { self.st[l] = Rs { heapy: self.st[l].heapy, ..DEAD } } }
        let ver = self.version(t);
        let want = self.p.assume[&t][ver].clone();
        for l in 0..self.st.len() {
            if want[l].t == T::Any && self.st[l].t != T::Any {
                self.send_home(l)?;
            }
        }
        let b = self.block((t, ver));
        if !self.done.contains(&(t, ver)) { self.todo.insert((t, ver)); }
        self.b.ins().jump(b, &[]);
        self.st = keep;
        Ok(())
    }
    fn block(&mut self, k: (usize, usize)) -> Block { if let Some(b) = self.blocks.get(&k) { return *b } let b = self.b.create_block(); self.blocks.insert(k, b); b }
    /// The version of block `t` that the current state goes to: one it fits without losing a
    /// type, a new one while there are few, or the nearest.
    fn version(&mut self, t: usize) -> usize {
        let most = if self.p.hi - self.p.lo > 600 { 2 } else { 4 };
        let vs = self.p.assume.entry(t).or_default();
        let mut best = (usize::MAX, 0);
        for (i, w) in vs.iter_mut().enumerate() {
            let mut lost = 0;
            let mut same = true;
            let j: State = w.iter().zip(&self.st).map(|(a, b)| { let j = join(*a, *b); lost += (j.t != a.t) as usize + (j.t != b.t) as usize; same &= j == *a; j }).collect();
            if same { return i }
            if lost == 0 { *w = j; self.changed = true; return i }
            if lost < best.0 { best = (lost, i) }
        }
        self.changed = true;
        if vs.len() < most { vs.push(self.st.clone()); return vs.len() - 1 }
        let w = &mut vs[best.1];
        *w = w.iter().zip(&self.st).map(|(a, b)| join(*a, *b)).collect();
        best.1
    }
    /// An instruction on an instance of one of several shapes seen here: one way for each, and each goes
    /// on by itself. `false`: not that case.
    fn fork(&mut self, op: Op, a: Reg) -> G<bool> {
        let shapes = match self.p.sites.get(&(self.pc as u32)) { Some(s) if (2..=4).contains(&s.shapes.len()) => s.shapes.clone(), _ => return Ok(false) };
        if self.b.func.dfg.num_insts() > 25_000 || matches!(self.st[self.loc(a)].t, T::Range | T::Count | T::Walk(_) | T::Super(_) | T::Dead) { return Ok(false) }
        let x = self.read(a, self.p.fb[self.pc][2])?;
        if x.t != tag::INST || matches!(x.known, Known::Shape(_)) || x.loc == usize::MAX || self.st[x.loc].t != T::Tag(tag::INST) { return Ok(false) }
        let have = self.b.ins().load(types::I32, mf(), x.v, self.at.rc + self.at.shape);
        // (an instance from before anybody asked has no number yet)
        let (odd, ready) = (self.cold(), self.b.create_block());
        self.b.append_block_param(ready, types::I32);
        self.b.ins().brif(have, ready, &[have.into()], odd, &[]);
        self.go(odd);
        let r = self.leaf(leaf::SHAPE, 0, &[x]);
        let r = self.b.ins().ireduce(types::I32, r);
        self.b.ins().jump(ready, &[r.into()]);
        self.go(ready);
        let have = self.b.block_params(ready)[0];
        let (keep, fresh, pc, rest) = (self.st.clone(), self.fresh, self.pc, self.rest);
        for k in shapes.into_iter().map(Some).chain([None]) {
            let next = self.b.create_block();
            let last = k.is_none();
            if let Some(k) = k {
                let mine = self.b.create_block();
                let c = self.b.ins().icmp_imm_u(IntCC::Equal, have, k as i64);
                self.b.ins().brif(c, mine, &[], next, &[]);
                self.go(mine);
                self.st[x.loc].known = Known::Shape(k);
                self.op(op)?;
            } else { self.slow(op, None)? }
            if self.pc != usize::MAX {
                let skip = std::mem::take(&mut self.skip) as usize;
                let left = self.rest - skip as i64;
                if left != 0 { self.spend(-left) }
                self.rest = 0;
                self.goto(pc + 1 + skip)?;
            }
            self.skip = false;
            (self.st, self.fresh, self.pc, self.rest) = (keep.clone(), fresh, pc, rest);
            // (after the last one nobody comes here)
            self.go(next);
            if last { break }
        }
        self.pc = usize::MAX;
        Ok(true)
    }
    /// Jump to `t` when `c`, else go on.
    pub fn branch(&mut self, c: Value, t: usize) -> G<()> {
        let (yes, no) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(c, yes, &[], no, &[]);
        self.go(yes);
        self.goto(t)?;
        self.go(no);
        Ok(())
    }

    // ------------------------------------------------------------------------------------- the unit

    /// Generate the unit once. `false`: some assumption about types changed; generate it again.
    pub fn unit(mut self) -> G<Option<Vec<Exit>>> {
        self.reload_globals();
        if self.p.yields.is_empty() { self.enter()?; let first = self.p.lo; self.goto(first)? } else { self.enter_generator()? }
        while let Some((pc, ver)) = self.todo.pop_first() {
            self.done.insert((pc, ver));
            let mut end = pc + 1;
            while end < self.p.hi && !self.p.leaders[end] && !flow::ends(&self.p.code.ops()[end - 1]) { end += 1 }
            self.st = self.p.assume[&pc][ver].clone();
            self.fresh = false;
            let b = self.block((pc, ver));
            self.go(b);
            let f = self.b.use_var(self.fuel);
            let f = self.b.ins().iadd_imm_s(f, -((end - pc) as i64));
            self.b.def_var(self.fuel, f);
            let mut open = true;
            for i in pc..end {
                if std::mem::take(&mut self.skip) { continue }
                self.pc = i;
                self.rest = (end - i - 1) as i64;
                let op = self.p.code.ops()[i];
                let size = self.b.func.dfg.num_insts();
                if self.p.bad[i] && !matches!(op, Op::Loop { .. } | Op::Jmp { .. } | Op::Ret { .. } | Op::ForIter { .. } | Op::ForPair { .. }) { self.slow(op, flow::target(&op).map(|t| t as usize))? } else { self.op(op)? }
                if super::trace() { let n = self.b.func.dfg.num_insts() - size; let e = self.c.sizes.entry(format!("{op:?}").split(' ').next().unwrap_or("").to_string()).or_default(); e.0 += 1; e.1 += n }
                if self.pc == usize::MAX || flow::ends(&op) { open = false; break }
                // what nobody reads again needs no home
                let i = i + self.skip as usize;
                if i + 1 < end { for l in 0..self.n { let r = self.st[l]; if r.t != T::Dead && !matches!(r.t, T::Any) && !self.p.live.at(i + 1, l) { self.st[l] = Rs { heapy: r.heapy, ..DEAD } } } }
            }
            if open { self.goto(end)? }
            if self.b.func.dfg.num_insts() > 60_000 { return Err(Bail("too large")) }
        }
        if self.changed { return Ok(None) }
        self.flush_exits();
        if self.crowded { return Err(Bail("too much to save")) }
        self.b.seal_all_blocks();
        self.c.eng.seal(self.b);
        Ok(Some(self.exits))
    }
    /// A generator goes on after one of its `yield`s; `ctx.tmp` says at which. Everything is at
    /// home then, with the types it had when it stopped.
    fn enter_generator(&mut self) -> G<()> {
        let at = self.load(types::I64, self.ctx, off::TMP);
        let no = self.cold();
        for i in 0..self.p.yields.len() {
            let (pc, mut st, _) = self.p.yields[i].clone();
            let (mine, next) = (self.b.create_block(), self.b.create_block());
            let c = self.b.ins().icmp_imm_u(IntCC::Equal, at, pc as i64 + 1);
            self.b.ins().brif(c, mine, &[], next, &[]);
            self.go(mine);
            for (l, r) in st.iter().enumerate() {
                let T::Tag(t) = r.t else { continue };
                let (h, o) = self.home(l);
                let x = self.load(types::I64, h, o);
                let ok = self.b.ins().icmp_imm_u(IntCC::Equal, x, t as i64);
                let c = self.b.create_block();
                self.b.ins().brif(ok, c, &[], no, &[]);
                self.go(c);
                if t > tag::NONE { let v = self.load(if t == tag::FLOAT { types::F64 } else { types::I64 }, h, o + 8); self.put(l, t, v) }
            }
            // (another run of the same generator may have other functions and classes here)
            for r in &mut st { if !matches!(r.known, Known::Iter(_)) { r.known = Known::No } }
            self.st = st;
            self.pc = pc;
            // (the value of the expression, when nobody sent one)
            if let Op::Yield { d, .. } = self.p.code.ops()[pc] { let z = self.k(0); self.def(d, tag::NONE, z, Known::No) }
            self.goto(pc + 1)?;
            self.go(next);
        }
        self.b.ins().jump(no, &[]);
        self.no = Some(no);
        Ok(())
    }
    /// `yield a`.
    fn give(&mut self, a: Reg) -> G<()> {
        let mut x = self.read(a, self.p.fb[self.pc][2])?;
        if x.t == tag::UNB && a >= GLOBAL { return self.leave(Why::Cold) }
        if x.t == tag::VIRT { self.send_home(x.loc)?; x = self.read(a, tag::POLY)? }
        let pc = self.pc;
        let (t, v) = if x.t == tag::POLY {
            let (h, o) = self.home(x.loc);
            let (t, v) = (self.load(types::I64, h, o), self.load(types::I64, h, o + 8));
            let (a, end) = (self.b.create_block(), self.b.create_block());
            let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::STR as i64);
            self.b.ins().brif(c, a, &[], end, &[]);
            self.go(a);
            self.inc(v);
            self.b.ins().jump(end, &[]);
            self.go(end);
            (t, v)
        } else {
            if heap(x.t) { self.inc(x.v) }
            let v = self.bits(x.t, x.v);
            (self.k(x.t as i64), v)
        };
        for l in 0..self.n { if !self.p.live.at(pc + 1, l) { self.st[l] = Rs { heapy: self.st[l].heapy, ..DEAD } } }
        self.publish()?;
        for l in 0..self.n { self.send_home(l)?; }
        self.store(t, self.ctx, off::TMP);
        self.store(v, self.ctx, off::TMP + 8);
        let k = self.k(pc as i64 + 1);
        self.store(k, self.ctx, off::TMP + 16);
        self.fuel_out();
        let e = self.k(tag::YIELDED as i64);
        self.b.ins().return_(&[e]);
        // the next time round the types are known where it goes on
        let mut st = self.st.clone();
        for r in st.iter_mut().skip(self.n) { let pred = match r.t { T::Tag(t) => t, _ => r.pred }; *r = Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred, known: Known::No } }
        for r in &mut st { if matches!(r.known, Known::Shape(_) | Known::Iter(_)) && r.t == T::Any { r.known = Known::No } if let Known::Shape(_) = r.known { r.known = Known::No } }
        if let Some(y) = self.p.yields.iter_mut().find(|y| y.0 == pc) {
            let j: State = if std::mem::take(&mut y.2) { self.p.afresh = true; st } else { y.1.iter().zip(&st).map(|(a, b)| join(*a, *b)).collect() };
            if j != y.1 { y.1 = j; self.changed = true }
        }
        let b = self.b.create_block();
        self.go(b);
        self.pc = usize::MAX;
        Ok(())
    }
    /// Take over the values the unit starts with.
    fn enter(&mut self) -> G<()> {
        let start = self.p.start.clone();
        if self.p.func {
            let entry = self.b.current_block().ok_or(Bail("entry"))?;
            let mut ps: Vec<Value> = self.b.block_params(entry)[1..].to_vec();
            let me = self.p.free.map(|_| ps.remove(0));
            let sp = self.b.ins().iadd_imm_u(self.base, (self.n + super::PAD) as i64 * 16);
            self.store(sp, self.ctx, off::SP);
            self.st = start;
            let mut ps = ps.into_iter();
            for l in 0..self.p.params {
                let Some(v) = ps.next() else { break };
                if let T::Tag(t) = self.st[l].t { if t > tag::NONE { self.put(l, t, v) } continue }
                // a value of unknown type: this activation has its own reference, at home
                let Some(w) = ps.next() else { break };
                self.def_any(l as Reg, v, w, false, tag::POLY);
            }
            // the function object owns the cells, and the caller holds it as long as this runs
            if let (Some(f), Some((base, n))) = (me, self.p.free) {
                let cells = self.load(types::I64, f, self.at.rc + self.at.func_free + self.at.vec_ptr);
                for i in 0..n as usize {
                    let l = base as usize + i;
                    let v = self.load(types::I64, cells, i as i32 * 8);
                    self.put(l, tag::CELL, v);
                    self.st[l] = Rs { t: T::Tag(tag::CELL), dirty: true, heapy: false, pinned: true, pred: tag::CELL, known: Known::No };
                }
            }
            return Ok(());
        }
        let no = self.cold();
        let mut walks = 0;
        for (l, r) in start.iter().enumerate() {
            let want = match r.t { T::Tag(t) | T::Walk(t) => t, T::Count => tag::ITER, _ => continue };
            let (h, o) = self.home(l);
            let x = self.load(types::I64, h, o);
            let mut ok = self.b.ins().icmp_imm_u(IntCC::Equal, x, want as i64);
            let next = self.b.create_block();
            self.b.ins().brif(ok, next, &[], no, &[]);
            self.go(next);
            if want <= tag::NONE { continue }
            let v = self.load(if want == tag::FLOAT { types::F64 } else { types::I64 }, h, o + 8);
            match r.t {
                T::Walk(_) => {
                    // (the engine took the iterator apart: the position is in the dump area)
                    let d = self.load(types::I64, self.ctx, off::DUMP);
                    let y = self.load(types::I64, d, walks * 8);
                    walks += 1;
                    self.set_aux(l, [v, y, y]);
                }
                T::Count => {
                    let a = self.b.ins().iadd_imm_u(v, (self.at.rc + self.at.iter) as i64);
                    // nobody else may hold the iterator, for its state moves into registers
                    let n = self.load(types::I64, v, 0);
                    let one = self.b.ins().icmp_imm_u(IntCC::Equal, n, 1);
                    let kind = self.load(types::I64, a, 0);
                    let k = self.b.ins().icmp_imm_u(IntCC::Equal, kind, It::RANGE as i64);
                    ok = self.b.ins().band(one, k);
                    let next = self.b.create_block();
                    self.b.ins().brif(ok, next, &[], no, &[]);
                    self.go(next);
                    let (x, y) = (self.load(types::I64, a, 8), self.load(types::I64, a, 16));
                    let z = self.load(types::I64, a, 24);
                    self.set_aux(l, [x, z, y]);
                }
                T::Tag(t) => {
                    self.put(l, t, v);
                    if let (Known::Code(k), true) = (r.known, t == tag::FUNC) {
                        let at = self.c.ext_code(k);
                        let have = self.load(types::I64, v, self.at.rc + self.at.func_code);
                        let want = self.load(types::I64, self.ext, at as i32 * 8);
                        let ok = self.b.ins().icmp(IntCC::Equal, have, want);
                        let next = self.b.create_block();
                        self.b.ins().brif(ok, next, &[], no, &[]);
                        self.go(next);
                    }
                    let want = match (r.known, t) { (Known::User(k), tag::CLASS) => Some(self.class_ptr(k)), (Known::Bound(k), tag::BOUND) => Some(self.bound_ptr(k)), (Known::Module(i), tag::MODULE) | (Known::Native(i), tag::NFUNC) => Some(self.k(i as i64)), (Known::Class(c), tag::CLASS) => Some(self.builtin_ptr(c)), _ => None };
                    if let Some(w) = want {
                        let ok = self.b.ins().icmp(IntCC::Equal, v, w);
                        let next = self.b.create_block();
                        self.b.ins().brif(ok, next, &[], no, &[]);
                        self.go(next);
                    }
                }
                _ => {}
            }
        }
        self.no = Some(no);
        self.st = start;
        Ok(())
    }

    // -------------------------------------------------------------------------------- instructions

    fn op(&mut self, op: Op) -> G<()> {
        let fb = self.p.fb[self.pc];
        let (hr, ha, hb) = (fb[1], fb[2], fb[3]);
        match op {
            Op::Mov { d, a } => {
                let x = self.read(a, ha)?;
                // (a name that is not bound yet: the interpreter looks it up)
                if x.t == tag::UNB && a >= GLOBAL { return self.leave(Why::Cold) }
                if x.t == tag::VIRT {
                    let (l, m) = (x.loc, self.loc(d));
                    if self.st[l].t != T::Range { return self.slow(op, None) }
                    // two names for it: from here on it is one object
                    if l >= self.n || d >= GLOBAL || self.p.live.at(self.pc + 1, l) {
                        self.send_home(l)?;
                        let x = self.read(a, tag::RANGE)?;
                        self.def(d, x.t, x.v, Known::No);
                        return Ok(());
                    }
                    let v = self.aux(l);
                    self.set_aux(m, v);
                    self.st[m] = Rs { heapy: self.st[m].heapy, ..self.st[l] };
                } else if x.t == tag::POLY {
                    let (h, o) = self.home(x.loc);
                    let (t, v) = (self.load(types::I64, h, o), self.load(types::I64, h, o + 8));
                    self.def_any(d, t, v, false, tag::POLY);
                } else { self.def(d, x.t, x.v, x.known) }
            }
            Op::LoadK { d, k } => { let x = self.read(CONST + k as Reg, 0)?; if k >= (GLOBAL - CONST) as u32 { return self.slow(op, None) } self.def(d, x.t, x.v, Known::No) }
            Op::Check { r, .. } => {
                let l = self.loc(r);
                match self.st[l].t {
                    T::Tag(tag::UNB) => return self.leave(Why::Cold),
                    T::Any => {
                        let p = self.st[l].pred;
                        if p < tag::POLY && p != tag::UNB { self.read(r, p)?; return Ok(()) }
                        let (h, o) = self.home(l);
                        let t = self.load(types::I64, h, o);
                        self.need(t);
                    }
                    _ => {}
                }
            }
            Op::Unset { r } => { if (CONST..GLOBAL).contains(&r) { return Ok(()) } let z = self.k(0); self.def(r, tag::UNB, z, Known::No); if r >= GLOBAL { let l = self.loc(r); // (what is known is about the value it had when this code was made)
                let (now, k) = self.p.gnow[l - self.n]; self.st[l].known = if now == tag::UNB { k } else { Known::No } } }
            Op::Eats { a, w, t } => {
                let x = self.read(a, ha)?;
                let same = match x.known { Known::Native(i) => i == w as u64, Known::Class(c) => w != crate::comp::STR && w == crate::comp::CLASS | c as u32, _ => x.t == tag::STR && w == crate::comp::STR };
                if !same { return self.slow(op, Some(t as usize)) }
            }
            Op::Sum { s, a } => {
                let (x, y) = (self.read(s, ha)?, self.read(a, hb)?);
                let int = |t: u8| matches!(t, tag::INT | tag::BOOL);
                if int(x.t) && int(y.t) {
                    let (v, bad) = self.b.ins().sadd_overflow(x.v, y.v);
                    self.refuse(bad);
                    self.def(s, tag::INT, v, Known::No);
                } else if x.t == tag::FLOAT && y.t == tag::FLOAT {
                    let lost = self.read(s + 1, tag::FLOAT)?.v;
                    let t = self.b.ins().fadd(x.v, y.v);
                    // (the larger one first)
                    let (p, q) = (self.b.ins().fabs(x.v), self.b.ins().fabs(y.v));
                    let c = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, p, q);
                    let (p, q) = (self.b.ins().select(c, x.v, y.v), self.b.ins().select(c, y.v, x.v));
                    let e = self.b.ins().fsub(p, t);
                    let e = self.b.ins().fadd(e, q);
                    let lost = self.b.ins().fadd(lost, e);
                    self.def(s, tag::FLOAT, t, Known::No);
                    self.def(s + 1, tag::FLOAT, lost, Known::No);
                } else if (int(x.t) || x.t == tag::FLOAT) && (int(y.t) || y.t == tag::FLOAT) {
                    let (p, q) = (self.float(x), self.float(y));
                    let v = self.b.ins().fadd(p, q);
                    self.def(s, tag::FLOAT, v, Known::No);
                } else { return self.slow(op, None) }
            }
            Op::SumEnd { d, s } => {
                let x = self.read(s, ha)?;
                if x.t >= tag::POLY || x.t == tag::UNB { return self.slow(op, None) }
                if x.t != tag::FLOAT { self.def(d, x.t, x.v, x.known); return Ok(()) }
                let lost = self.read(s + 1, tag::FLOAT)?.v;
                let z = self.b.ins().f64const(0.0);
                let n = self.b.ins().fsub(lost, lost);
                let (some, finite) = (self.b.ins().fcmp(FloatCC::NotEqual, lost, z), self.b.ins().fcmp(FloatCC::Equal, n, z));
                let c = self.b.ins().band(some, finite);
                let v = self.b.ins().fadd(x.v, lost);
                let v = self.b.ins().select(c, v, x.v);
                self.def(d, tag::FLOAT, v, Known::No);
            }
            Op::Best { s, a, max } => {
                let (x, y) = (self.read(s, ha)?, self.read(a, hb)?);
                match (x.t, y.t) {
                    (tag::UNB, t) if t < tag::POLY && t != tag::UNB => self.def(s, y.t, y.v, y.known),
                    (tag::INT, tag::INT) => { let v = if max { self.b.ins().smax(x.v, y.v) } else { self.b.ins().smin(x.v, y.v) }; self.def(s, tag::INT, v, Known::No) }
                    (tag::FLOAT, tag::FLOAT) => {
                        let c = self.b.ins().fcmp(if max { FloatCC::GreaterThan } else { FloatCC::LessThan }, y.v, x.v);
                        let v = self.b.ins().select(c, y.v, x.v);
                        self.def(s, tag::FLOAT, v, Known::No);
                    }
                    _ => return self.slow(op, None),
                }
            }
            Op::BestEnd { d, s, .. } => {
                let x = self.read(s, ha)?;
                if x.t >= tag::POLY || x.t == tag::UNB { return self.slow(op, None) }
                self.def(d, x.t, x.v, x.known);
            }
            Op::Add { d, a, b } | Op::IAdd { d, a, b } => return self.arith(op, BinOp::Add, d, a, b, fb),
            Op::Sub { d, a, b } => return self.arith(op, BinOp::Sub, d, a, b, fb),
            Op::Mul { d, a, b } => return self.arith(op, BinOp::Mul, d, a, b, fb),
            Op::Bin { op: o, d, a, b } | Op::IBin { op: o, d, a, b } => return self.arith(op, o, d, a, b, fb),
            Op::Cmp { op: o, d, a, b } => {
                let (x, y) = (self.read(a, ha)?, self.read(b, hb)?);
                if x.t == tag::INST && self.inst_order(o, d, x, y)? { return Ok(()) }
                match self.compare(o, a, b, fb)? { Some(c) => { let c = self.b.ins().uextend(types::I64, c); self.def(d, tag::BOOL, c, Known::No) } None => return self.slow(op, None) }
            }
            Op::JCmp { op: o, want, a, b, t } => match self.compare(o, a, b, fb)? {
                Some(c) => { let c = if want { c } else { self.b.ins().bxor_imm_u(c, 1) }; return self.branch(c, t as usize) }
                None => return self.slow(op, Some(t as usize)),
            },
            Op::Not { d, a } => { let x = self.read(a, ha)?; match self.truth(x) { Some(c) => { let c = self.b.ins().bxor_imm_u(c, 1); let c = self.b.ins().uextend(types::I64, c); self.def(d, tag::BOOL, c, Known::No) } None => return self.slow(op, None) } }
            Op::JT { a, t } => { let x = self.read(a, ha)?; match self.truth(x) { Some(c) => return self.branch(c, t as usize), None => return self.slow(op, Some(t as usize)) } }
            Op::JF { a, t } => { let x = self.read(a, ha)?; match self.truth(x) { Some(c) => { let c = self.b.ins().bxor_imm_u(c, 1); return self.branch(c, t as usize) } None => return self.slow(op, Some(t as usize)) } }
            Op::Un { op: o, d, a } => {
                let x = self.read(a, ha)?;
                match (o, x.t) {
                    (UnOp::Neg, tag::INT) => { let bad = self.b.ins().icmp_imm_s(IntCC::Equal, x.v, i64::MIN); self.refuse(bad); let v = self.b.ins().ineg(x.v); self.def(d, tag::INT, v, Known::No) }
                    (UnOp::Neg, tag::FLOAT) => { let v = self.b.ins().fneg(x.v); self.def(d, tag::FLOAT, v, Known::No) }
                    (UnOp::Inv, tag::INT) => { let v = self.b.ins().bnot(x.v); self.def(d, tag::INT, v, Known::No) }
                    (UnOp::Pos, tag::INT | tag::FLOAT) => self.def(d, x.t, x.v, Known::No),
                    _ => return self.slow(op, None),
                }
            }
            Op::Jmp { t } => return self.goto(t as usize),
            Op::Loop { t } => {
                let f = self.b.use_var(self.fuel);
                let low = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, f, 0);
                let (more, cont) = (self.cold(), self.b.create_block());
                self.b.ins().brif(low, more, &[], cont, &[]);
                self.go(more);
                self.store(f, self.ctx, off::FUEL);
                let r = self.call_host(W_REFILL, 0);
                let f = self.load(types::I64, self.ctx, off::FUEL);
                let x = self.exit(t as usize, Why::Other, 0, Some(f));
                let ok = self.b.create_block();
                self.b.ins().brif(r, x, &[], ok, &[]);
                self.go(ok);
                self.b.def_var(self.fuel, f);
                self.b.ins().jump(cont, &[]);
                self.go(cont);
                return self.goto(t as usize);
            }
            Op::MkSlice { d, s } => {
                if self.rest > 0 && !self.p.bad[self.pc + 1] && self.span(d, s)? { self.skip = true; return Ok(()) }
                let Some(a) = self.args(s, 3)? else { return self.slow(op, None) };
                return self.native(op, Some(d), nat::SLICE, &a, false, (s, 3));
            }
            Op::GetItem { d, a, i } => return self.get_item(op, d, a, i, fb),
            Op::SetItem { a, i, v } => return self.set_item(op, a, i, v, fb),
            Op::GetAttr { d, a, n } => { if self.fork(op, a)? { return Ok(()) } return self.get_attr(op, d, a, n, fb) }
            Op::SetAttr { a, v, n } => { if self.fork(op, a)? { return Ok(()) } return self.set_attr(op, a, v, n, fb) }
            Op::CallKw { d, s, n, kw } => return self.call_kw(op, d, s, n as usize, kw),
            Op::CallMethod { d, s, n, name } => { if self.fork(op, s)? { return Ok(()) } return self.call_method(op, d, s, n as usize, name, fb) }
            Op::Unpack { s, n, a } => return self.unpack(op, s, n as usize, a, fb),
            Op::List { d, s, n } | Op::Tuple { d, s, n } | Op::Set { d, s, n } => return self.build(op, d, s, n as usize),
            Op::Dict { d, s, n } => return self.build(op, d, s, n as usize * 2),
            Op::LoadDeref { d, c } => return self.load_cell(op, d, c, hr),
            Op::StoreDeref { c, a } => return self.store_cell(op, c, a, ha),
            Op::Format { d, a, spec, conv } => return self.format(op, d, a, spec, conv, ha),
            Op::Concat { d, s, n } => return self.concat(op, d, s, n as usize),
            Op::ForPair { a, b, it, t } => {
                if let T::Walk(_) = self.st[self.loc(it)].t { return self.walk_pairs(op, a, b, it, t as usize) }
                let x = self.read(it, tag::ITER)?;
                if x.t != tag::ITER { return self.slow(op, Some(t as usize)) }
                let outs = self.p.sites.get(&(self.pc as u32)).map(|s| s.outs.clone()).unwrap_or_default();
                let w = |i: usize| outs.get(i).copied().unwrap_or(tag::POLY);
                return self.next(op, x, &[a, b], t as usize, &[w(0), w(1)]);
            }
            Op::SetAdd { l, a } => {
                let (x, v) = (self.read(l, tag::SET)?, self.read(a, ha)?);
                if x.t != tag::SET || !matches!(v.t, tag::STR | tag::INT | tag::BOOL | tag::NONE | tag::TUPLE) { return self.slow(op, None) }
                let deep = v.t == tag::TUPLE;
                if deep { self.fuel_out() }
                let r = self.leaf(leaf::SET_ADD, 0, &[x, v]);
                return self.or_slow(op, r, true, deep);
            }
            Op::DictPut { d, k, v } => {
                let (x, k, v) = (self.read(d, tag::DICT)?, self.read(k, ha)?, self.read(v, hb)?);
                return self.set_object(op, x, k, v);
            }
            Op::ListAppend { l, a } => { let (l, v) = (self.read(l, tag::LIST)?, self.read(a, ha)?); if !self.append(op, l, v)? { return self.slow(op, None) } }
            Op::GetIter { d, a } => {
                let x = self.read(a, ha)?;
                let mut x = x;
                if x.t == tag::VIRT && self.st[x.loc].t == T::Range && !self.p.yields.is_empty() { self.send_home(x.loc)?; x = self.read(a, tag::RANGE)? }
                if x.t == tag::VIRT && self.st[x.loc].t == T::Range {
                    let [a, b, s] = self.aux(x.loc);
                    let n = self.range_len(a, b, s);
                    let m = self.loc(d);
                    self.set_aux(m, [a, n, s]);
                    self.st[m] = Rs { t: T::Count, dirty: true, heapy: self.st[m].heapy, pinned: false, pred: tag::ITER, known: Known::No };
                    return Ok(());
                }
                if !matches!(x.t, tag::LIST | tag::TUPLE) || !self.walkable(d) {
                    if !self.iterator(op, d, x)? { return self.slow(op, None) }
                    let l = self.loc(d);
                    if let (T::Tag(tag::ITER), tag::LIST | tag::TUPLE | tag::RANGE) = (self.st[l].t, x.t) { self.st[l].known = Known::Iter(x.t) }
                    return Ok(());
                }
                self.inc(x.v);
                let (l, t, z) = (self.loc(d), self.k(x.t as i64), self.k(0));
                if self.st[l].heapy { self.st[l].t = T::Dead; self.st[l].dirty = false; self.own_all() }
                self.put_home(l, t, x.v, self.st[l].heapy);
                self.set_aux(l, [x.v, z, z]);
                self.st[l] = Rs { t: T::Walk(x.t), dirty: true, heapy: true, pinned: false, pred: tag::ITER, known: Known::No };
            }
            Op::ForIter { d, it, t } => {
                let l = self.loc(it);
                match self.st[l].t {
                    T::Count => {
                        let [cur, left, step] = self.aux(l);
                        let more = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, left, 0);
                        let (yes, no) = (self.b.create_block(), self.b.create_block());
                        self.b.ins().brif(more, yes, &[], no, &[]);
                        self.go(no);
                        self.goto(t as usize)?;
                        self.go(yes);
                        let (n, m) = (self.b.ins().iadd(cur, step), self.b.ins().iadd_imm_s(left, -1));
                        self.set_aux(l, [n, m, step]);
                        self.def(d, tag::INT, cur, Known::No);
                    }
                    T::Walk(k) => {
                        let e = self.walk(l, k, t as usize)?;
                        self.element(d, e, if hr == tag::UNB { tag::POLY } else { hr });
                        self.walked(l);
                    }
                    _ => {
                        let x = self.read(it, ha)?;
                        if x.t == tag::GEN { return self.next_yield(op, d, x, t as usize, hr) }
                        if x.t != tag::ITER { return self.slow(op, Some(t as usize)) }
                        if let Known::Iter(k) = x.known { return self.step_iter(d, x, k, t as usize, hr) }
                        return self.next(op, x, &[d], t as usize, &[hr]);
                    }
                }
            }
            Op::Raise { .. } | Op::RaiseFrom { .. } | Op::RaiseBare | Op::Reraise { .. } | Op::AssertFail { .. } => {
                if let (Op::Raise { a, .. }, true) = (op, self.p.func) { return self.raise(a) }
                if !self.p.func { self.slow(op, None)? }
                return self.leave(Why::Cold);
            }
            Op::PushExc { a } if !self.p.func => {
                let x = self.read(a, tag::INST)?;
                self.leaf(leaf::EXC, 0, &[x]);
            }
            Op::PopExc if !self.p.func => { self.own_all(); self.leaf(leaf::EXC, 1, &[]); }
            Op::ExcMatch { d, e, t } => {
                let (x, y) = (self.read(e, tag::INST)?, self.read(t, tag::CLASS)?);
                self.fuel_out();
                let r = self.leaf(leaf::EXC, 2, &[x, y]);
                self.fuel_in();
                let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, r, 2);
                self.need(ok);
                self.def(d, tag::BOOL, r, Known::No);
            }
            Op::WithEnter { d, m } => return self.with_enter(op, d, m),
            Op::WithExit { d, m, e } => return self.with_exit(op, d, m, e),
            Op::Yield { a, .. } if !self.p.yields.is_empty() => return self.give(a),
            Op::Call { d, s, n } => return self.call(op, d, s, n as usize),
            Op::Ret { a } => {
                if !self.p.func { return self.leave(Why::Done) }
                return self.ret(a);
            }
            _ => return self.slow(op, flow::target(&op).map(|t| t as usize)),
        }
        Ok(())
    }
    /// Whether the iterator in `d` may stay apart: no loop has to ask the interpreter about it.
    fn walkable(&self, d: Reg) -> bool { self.p.yields.is_empty() && !(self.p.lo..self.p.hi).any(|i| self.p.bad[i] && matches!(self.p.code.ops()[i], Op::ForPair { it, .. } if it == d)) }
    /// Address of the next item of the sequence that `l` walks; at its end control goes to `t`.
    pub fn walk(&mut self, l: usize, k: u8, t: usize) -> G<Value> {
        let [list, pos, _] = self.aux(l);
        let (p, n) = self.vec(list, if k == tag::LIST { self.at.list } else { self.at.tuple });
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, pos, n);
        let (yes, no) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(more, yes, &[], no, &[]);
        self.go(no);
        // the end: the sequence goes
        let keep = self.st.clone();
        self.st[l] = Rs { heapy: true, ..DEAD };
        self.own_all();
        let z = self.k(0);
        self.put_home(l, z, z, true);
        self.st[l].heapy = false;
        self.goto(t)?;
        self.st = keep;
        self.go(yes);
        let o = self.b.ins().ishl_imm_u(pos, 4);
        Ok(self.b.ins().iadd(p, o))
    }
    /// One item further.
    pub fn walked(&mut self, l: usize) { let [list, pos, _] = self.aux(l); let q = self.b.ins().iadd_imm_u(pos, 1); self.set_aux(l, [list, q, q]) }
    /// The next item of an iterator that is an object, over a list, tuple or range (`k`).
    fn step_iter(&mut self, d: Reg, x: V, k: u8, t: usize, hr: u8) -> G<()> {
        let a = self.b.ins().iadd_imm_u(x.v, (self.at.rc + self.at.iter) as i64);
        let kind = self.load(types::I64, a, 0);
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, kind, match k { tag::LIST => It::LIST, tag::TUPLE => It::TUPLE, _ => It::RANGE } as i64);
        self.need(ok);
        let (yes, no) = (self.b.create_block(), self.b.create_block());
        if k == tag::RANGE {
            let (cur, step, left) = (self.load(types::I64, a, 8), self.load(types::I64, a, 16), self.load(types::I64, a, 24));
            let more = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, left, 0);
            self.b.ins().brif(more, yes, &[], no, &[]);
            self.go(no);
            self.goto(t)?;
            self.go(yes);
            let (n, m) = (self.b.ins().iadd(cur, step), self.b.ins().iadd_imm_s(left, -1));
            self.store(n, a, 8);
            self.store(m, a, 24);
            self.def(d, tag::INT, cur, Known::No);
            return Ok(());
        }
        let (list, pos) = (self.load(types::I64, a, 8), self.load(types::I64, a, 16));
        let (p, n) = self.vec(list, if k == tag::LIST { self.at.list } else { self.at.tuple });
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, pos, n);
        self.b.ins().brif(more, yes, &[], no, &[]);
        self.go(no);
        // the end: the iterator lets go of the sequence (it has to: it may live on)
        let keep = self.st.clone();
        self.own_all();
        let z = self.k(0);
        self.store(z, a, 0);
        let q = self.k(k as i64);
        self.dec(q, list);
        self.goto(t)?;
        self.st = keep;
        self.go(yes);
        let o = self.b.ins().ishl_imm_u(pos, 4);
        let e = self.b.ins().iadd(p, o);
        self.element(d, e, if hr == tag::UNB { tag::POLY } else { hr });
        let q = self.b.ins().iadd_imm_u(pos, 1);
        self.store(q, a, 16);
        Ok(())
    }
    pub fn spend(&mut self, n: i64) { let f = self.b.use_var(self.fuel); let f = self.b.ins().iadd_imm_s(f, -n); self.b.def_var(self.fuel, f) }
    /// Registers a call used up.
    pub fn used(&mut self, s: Reg, n: usize) { for i in 0..n { let l = self.loc(s + i as Reg); self.st[l] = Rs { heapy: self.st[l].heapy, ..DEAD } } }
    /// Pointer to the items and length of a `Vec` at `o` in a counted object.
    pub fn vec(&mut self, p: Value, o: i32) -> (Value, Value) { let o = o + self.at.rc; (self.load(types::I64, p, o + self.at.vec_ptr), self.load(types::I64, p, o + self.at.vec_len)) }
    /// `d` = the value at address `e` inside a container.
    pub fn element(&mut self, d: Reg, e: Value, t: u8) {
        let have = self.load(types::I64, e, 0);
        if t >= tag::POLY { let v = self.load(types::I64, e, 8); return self.def_any(d, have, v, false, tag::POLY) }
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, have, t as i64);
        self.need(ok);
        let v = if t <= tag::NONE { self.k(0) } else { self.load(if t == tag::FLOAT { types::F64 } else { types::I64 }, e, 8) };
        self.def(d, t, v, Known::No)
    }
    pub fn index(&mut self, i: V, n: Value) -> Value {
        let k = match i.lit {
            Some(x) if x >= 0 => i.v,
            Some(_) => self.b.ins().iadd(i.v, n),
            None => { let m = self.b.ins().sshr_imm_u(i.v, 63); let m = self.b.ins().band(m, n); self.b.ins().iadd(i.v, m) }
        };
        let ok = self.b.ins().icmp(IntCC::UnsignedLessThan, k, n);
        self.need(ok);
        self.b.ins().ishl_imm_u(k, 4)
    }
    fn get_item(&mut self, op: Op, d: Reg, a: Reg, i: Reg, fb: [u8; 4]) -> G<()> {
        let (x, k) = (self.read(a, fb[2])?, self.read(i, fb[3])?);
        let o = match x.t { tag::LIST => self.at.list, tag::TUPLE => self.at.tuple, _ => return self.get_object(op, d, x, k, fb[1]) };
        if k.t != tag::INT { return self.get_object(op, d, x, k, fb[1]) }
        let (p, n) = self.vec(x.v, o);
        let k = self.index(k, n);
        let e = self.b.ins().iadd(p, k);
        self.element(d, e, fb[1]);
        Ok(())
    }
    pub fn unlocked(&mut self, l: Value) { let f = self.load(types::I64, l, self.at.rc + self.at.list_flag); self.refuse(f) }
    fn set_item(&mut self, op: Op, a: Reg, i: Reg, v: Reg, fb: [u8; 4]) -> G<()> {
        let (x, k, v) = (self.read(a, fb[2])?, self.read(i, fb[3])?, self.read(v, fb[1])?);
        if x.t != tag::LIST || k.t != tag::INT || v.t >= tag::POLY || v.t == tag::UNB { return self.set_object(op, x, k, v) }
        self.unlocked(x.v);
        let (p, n) = self.vec(x.v, self.at.list);
        let k = self.index(k, n);
        let e = self.b.ins().iadd(p, k);
        let reg = self.b.ins().iadd_imm_u(x.v, (self.at.rc + self.at.list_reg) as i64);
        self.replace(op, e, x, v, reg)
    }
    /// `l.append(v)` for the instruction `op`; `false`: not here.
    pub fn append(&mut self, op: Op, l: V, v: V) -> G<bool> {
        if l.t != tag::LIST || v.t == tag::UNB || v.t > tag::POLY { return Ok(false) }
        // (its type is not known: tag and bits)
        let open = if v.t == tag::POLY { Some(self.open(v)) } else { None };
        self.unlocked(l.v);
        let (p, n) = self.vec(l.v, self.at.list);
        let o = self.at.list + self.at.rc;
        let cap = self.load(types::I64, l.v, o + self.at.vec_cap);
        let (fast, grow, end) = (self.b.create_block(), self.cold(), self.b.create_block());
        // (a list that a comprehension fills has no name yet: no cycle can start here)
        if (nests(v.t) || open.is_some()) && !matches!(op, Op::ListAppend { .. }) {
            let r = self.b.ins().load(types::I32, mf(), l.v, self.at.rc + self.at.list_reg);
            let r = match open { Some((t, _)) => { let r = self.b.ins().uextend(types::I64, r); let flat = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, t, tag::LIST as i64); let flat = self.b.ins().uextend(types::I64, flat); self.b.ins().bor(r, flat) } None => r };
            let next = self.b.create_block();
            self.b.ins().brif(r, next, &[], grow, &[]);
            self.go(next);
        }
        let room = self.b.ins().icmp(IntCC::UnsignedLessThan, n, cap);
        self.b.ins().brif(room, fast, &[], grow, &[]);
        // no room: the interpreter appends. Values are at home then too, so the state of the
        // fast path still holds.
        self.go(grow);
        let r = self.leaf(leaf::PUSH, !matches!(op, Op::ListAppend { .. }) as u64, &[l, v]);
        let (done, ask) = (self.b.create_block(), self.cold());
        self.b.ins().brif(r, done, &[], ask, &[]);
        self.go(done);
        if matches!(op, Op::CallMethod { .. }) { self.spend(2) }
        self.b.ins().jump(end, &[]);
        self.go(ask);
        let keep = self.st.clone();
        self.slow(op, None)?;
        self.b.ins().jump(end, &[]);
        let after = std::mem::replace(&mut self.st, keep);
        for (a, b) in self.st.iter_mut().zip(after) { a.heapy |= b.heapy }
        self.go(fast);
        let e = self.b.ins().ishl_imm_u(n, 4);
        let e = self.b.ins().iadd(p, e);
        let (t, w) = match open {
            Some((t, w)) => {
                let (up, on) = (self.b.create_block(), self.b.create_block());
                let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::STR as i64);
                self.b.ins().brif(c, up, &[], on, &[]);
                self.go(up);
                self.inc(w);
                self.b.ins().jump(on, &[]);
                self.go(on);
                (t, w)
            }
            None => { if heap(v.t) { self.inc(v.v) } (self.k(v.t as i64), v.v) }
        };
        self.store(t, e, 0);
        self.store(w, e, 8);
        let m = self.b.ins().iadd_imm_u(n, 1);
        self.store(m, l.v, o + self.at.vec_len);
        if matches!(op, Op::CallMethod { .. }) { self.spend(2) }
        self.b.ins().jump(end, &[]);
        self.go(end);
        Ok(true)
    }
    fn range_len(&mut self, a: Value, b: Value, s: Value) -> Value {
        // `s` is never 0 here; a length beyond 63 bits leaves
        let up = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, s, 0);
        let (hi, lo) = (self.b.ins().select(up, b, a), self.b.ins().select(up, a, b));
        let neg = self.b.ins().ineg(s);
        let s = self.b.ins().select(up, s, neg);
        let (d, o) = self.b.ins().ssub_overflow(hi, lo);
        self.refuse(o);
        let some = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, d, 0);
        let (div, end) = (self.b.create_block(), self.b.create_block());
        self.b.append_block_param(end, types::I64);
        let z = self.k(0);
        let one = self.b.ins().icmp_imm_u(IntCC::Equal, s, 1);
        let quick = self.b.ins().select(some, d, z);
        let none = self.b.ins().bxor_imm_u(some, 1);
        let easy = self.b.ins().bor(one, none);
        self.b.ins().brif(easy, end, &[quick.into()], div, &[]);
        self.go(div);
        let e = self.b.ins().iadd_imm_s(d, -1);
        let q = self.b.ins().udiv(e, s);
        let q = self.b.ins().iadd_imm_u(q, 1);
        self.b.ins().jump(end, &[q.into()]);
        self.go(end);
        self.b.block_params(end)[0]
    }
    pub fn truth(&mut self, x: V) -> Option<Value> {
        Some(match x.t {
            tag::BOOL | tag::INT => self.b.ins().icmp_imm_u(IntCC::NotEqual, x.v, 0),
            tag::NONE => self.b.ins().iconst(types::I8, 0),
            tag::FLOAT => { let z = self.b.ins().f64const(0.0); self.b.ins().fcmp(FloatCC::NotEqual, x.v, z) }
            tag::FUNC | tag::NFUNC | tag::CLASS => self.b.ins().iconst(types::I8, 1),
            tag::LIST | tag::TUPLE | tag::STR => { let o = match x.t { tag::LIST => self.at.list, tag::TUPLE => self.at.tuple, _ => self.at.text }; let (_, n) = self.vec(x.v, o); self.b.ins().icmp_imm_u(IntCC::NotEqual, n, 0) }
            tag::INST => return self.inst_truth(x),
            tag::DICT | tag::SET | tag::OTHER | tag::POLY => {
                let r = self.leaf(leaf::TRUTH, 0, &[x]);
                let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, r, 2);
                self.need(ok);
                self.b.ins().icmp_imm_u(IntCC::NotEqual, r, 0)
            }
            _ => return None,
        })
    }
    fn compare(&mut self, op: CmpOp, a: Reg, b: Reg, fb: [u8; 4]) -> G<Option<Value>> {
        let by_word = |t: u8| matches!(t, tag::NONE | tag::BOOL | tag::INT | tag::NFUNC | tag::MODULE | tag::INST | tag::LIST | tag::DICT | tag::SET | tag::CLASS | tag::FUNC);
        let (x, y) = (self.read(a, fb[2])?, self.read(b, fb[3])?);
        let num = |t: u8| matches!(t, tag::INT | tag::BOOL);
        let is = matches!(op, CmpOp::Is | CmpOp::IsNot);
        if x.t > tag::POLY || y.t > tag::POLY || x.t == tag::UNB || y.t == tag::UNB { return Ok(None) }
        if matches!(op, CmpOp::In | CmpOp::NotIn) { let r = self.contains(x, y); return Ok(r.map(|r| if op == CmpOp::In { r } else { self.b.ins().bxor_imm_u(r, 1) })) }
        if x.t == tag::POLY || y.t == tag::POLY {
            if is {
                // one of unknown type and one that is compared by its word
                let (v, k) = if x.t == tag::POLY { (x, y) } else { (y, x) };
                if !by_word(k.t) { return Ok(None) }
                let (h, o) = self.home(v.loc);
                let t = self.load(types::I64, h, o);
                self.need(t);
                let mut c = self.b.ins().icmp_imm_u(IntCC::Equal, t, k.t as i64);
                if k.t != tag::NONE { let w = self.load(types::I64, h, o + 8); let e = self.b.ins().icmp(IntCC::Equal, w, k.v); c = self.b.ins().band(c, e) }
                return Ok(Some(if op == CmpOp::Is { c } else { self.b.ins().bxor_imm_u(c, 1) }));
            }
            return self.order(op, x, y);
        }
        if is && (x.t == tag::NONE || y.t == tag::NONE) { return Ok(Some(self.b.ins().iconst(types::I8, ((x.t == y.t) == (op == CmpOp::Is)) as i64))) }
        if num(x.t) && num(y.t) && (!is || x.t == y.t) {
            let cc = match op { CmpOp::Lt => IntCC::SignedLessThan, CmpOp::Le => IntCC::SignedLessThanOrEqual, CmpOp::Gt => IntCC::SignedGreaterThan, CmpOp::Ge => IntCC::SignedGreaterThanOrEqual, CmpOp::Eq | CmpOp::Is => IntCC::Equal, _ => IntCC::NotEqual };
            return Ok(Some(self.b.ins().icmp(cc, x.v, y.v)));
        }
        if !is && (num(x.t) || x.t == tag::FLOAT) && (num(y.t) || y.t == tag::FLOAT) {
            // exact as long as the integer has at most 53 bits
            for i in [x, y] { if i.t == tag::INT && i.lit.is_none_or(|n| n.unsigned_abs() > 1 << 53) { let s = self.b.ins().iadd_imm_s(i.v, 1 << 53); let bad = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, s, 1 << 54); self.refuse(bad) } }
            let (p, q) = (self.float(x), self.float(y));
            let cc = match op { CmpOp::Lt => FloatCC::LessThan, CmpOp::Le => FloatCC::LessThanOrEqual, CmpOp::Gt => FloatCC::GreaterThan, CmpOp::Ge => FloatCC::GreaterThanOrEqual, CmpOp::Eq => FloatCC::Equal, _ => FloatCC::NotEqual };
            return Ok(Some(self.b.ins().fcmp(cc, p, q)));
        }
        let eq = matches!(op, CmpOp::Eq | CmpOp::Ne);
        if x.t == tag::INST && !is { return self.inst_compare(op, x, y) }
        if is {
            // the same object: what the engine compares by value stays with it
            if x.t != y.t { return Ok(Some(self.b.ins().iconst(types::I8, (op == CmpOp::IsNot) as i64))) }
            if !by_word(x.t) { return Ok(None) }
            return Ok(Some(self.b.ins().icmp(if op == CmpOp::Is { IntCC::Equal } else { IntCC::NotEqual }, x.v, y.v)));
        }
        if x.t == tag::STR && y.t == tag::STR {
            let r = self.compare_texts(eq, x, y);
            let cc = match op { CmpOp::Eq => IntCC::NotEqual, CmpOp::Ne => IntCC::Equal, CmpOp::Lt => IntCC::SignedLessThan, CmpOp::Le => IntCC::SignedLessThanOrEqual, CmpOp::Gt => IntCC::SignedGreaterThan, _ => IntCC::SignedGreaterThanOrEqual };
            return Ok(Some(self.b.ins().icmp_imm_s(cc, r, 0)));
        }
        let simple = |t: u8| matches!(t, tag::NONE | tag::BOOL | tag::INT | tag::FLOAT | tag::STR);
        if eq && simple(x.t) && simple(y.t) {
            // two types that are never equal
            return Ok(Some(self.b.ins().iconst(types::I8, ((x.t == y.t) == (op == CmpOp::Eq)) as i64)));
        }
        self.order(op, x, y)
    }
    /// A comparison that the engine does.
    fn order(&mut self, op: CmpOp, x: V, y: V) -> G<Option<Value>> {
        let fine = |t: u8| matches!(t, tag::NONE | tag::BOOL | tag::INT | tag::FLOAT | tag::STR | tag::BIG | tag::POLY | tag::BYTES | tag::TUPLE | tag::LIST);
        if !fine(x.t) || !fine(y.t) || op as u64 > 5 { return Ok(None) }
        self.fuel_out();
        let r = self.leaf(leaf::ORDER, op as u64, &[x, y]);
        self.fuel_in();
        let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, r, 2);
        self.need(ok);
        Ok(Some(self.b.ins().icmp_imm_u(IntCC::NotEqual, r, 0)))
    }
    fn arith(&mut self, op: Op, o: BinOp, d: Reg, a: Reg, b: Reg, fb: [u8; 4]) -> G<()> {
        let (x, y) = (self.read(a, fb[2])?, self.read(b, fb[3])?);
        let int = |t: u8| matches!(t, tag::INT | tag::BOOL);
        let both = int(x.t) && int(y.t);
        let bits = x.t == tag::INT && y.t == tag::INT;
        let (t, v) = match o {
            BinOp::Add | BinOp::Sub | BinOp::Mul if both => {
                let (v, bad) = match o { BinOp::Add => self.b.ins().sadd_overflow(x.v, y.v), BinOp::Sub => self.b.ins().ssub_overflow(x.v, y.v), _ => self.b.ins().smul_overflow(x.v, y.v) };
                self.refuse(bad);
                (tag::INT, v)
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div if (int(x.t) || x.t == tag::FLOAT) && (int(y.t) || y.t == tag::FLOAT) => {
                if both { for i in [x, y] { if i.lit.is_none_or(|n| n.unsigned_abs() >= 1 << 53) { let s = self.b.ins().iadd_imm_s(i.v, (1 << 53) - 1); let bad = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, s, (1 << 54) - 2); self.refuse(bad) } } }
                let (p, q) = (self.float(x), self.float(y));
                if o == BinOp::Div && y.lit.is_none_or(|n| n == 0) { let z = self.b.ins().f64const(0.0); let bad = self.b.ins().fcmp(FloatCC::Equal, q, z); self.refuse(bad) }
                (tag::FLOAT, match o { BinOp::Add => self.b.ins().fadd(p, q), BinOp::Sub => self.b.ins().fsub(p, q), BinOp::Mul => self.b.ins().fmul(p, q), _ => self.b.ins().fdiv(p, q) })
            }
            BinOp::FloorDiv | BinOp::Mod if bits => {
                let r = match y.lit {
                    Some(n) if n > 0 && n & (n - 1) == 0 => if o == BinOp::Mod { self.b.ins().band_imm_s(x.v, n - 1) } else { self.b.ins().sshr_imm_u(x.v, n.trailing_zeros() as i64) },
                    l => {
                        if l.is_none_or(|n| n <= 0) { let ok = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, y.v, 0); self.need(ok) }
                        let q = self.divide(x.v, y.v, l);
                        let m = self.b.ins().imul(q, y.v);
                        let r = self.b.ins().isub(x.v, m);
                        let neg = self.b.ins().sshr_imm_u(r, 63);
                        if o == BinOp::Mod { let f = self.b.ins().band(neg, y.v); self.b.ins().iadd(r, f) } else { self.b.ins().iadd(q, neg) }
                    }
                };
                (tag::INT, r)
            }
            BinOp::And | BinOp::Or | BinOp::Xor if bits => (tag::INT, match o { BinOp::And => self.b.ins().band(x.v, y.v), BinOp::Or => self.b.ins().bor(x.v, y.v), _ => self.b.ins().bxor(x.v, y.v) }),
            BinOp::Shr if bits => {
                if y.lit.is_none_or(|n| n < 0) { let ok = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual, y.v, 0); self.need(ok) }
                let m = self.k(63);
                let n = self.b.ins().umin(y.v, m);
                (tag::INT, self.b.ins().sshr(x.v, n))
            }
            BinOp::Shl if bits => {
                let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, y.v, 63);
                self.need(ok);
                let r = self.b.ins().ishl(x.v, y.v);
                let back = self.b.ins().sshr(r, y.v);
                let ok = self.b.ins().icmp(IntCC::Equal, back, x.v);
                self.need(ok);
                (tag::INT, r)
            }
            BinOp::Pow if bits && y.lit == Some(2) => { let (v, bad) = self.b.ins().smul_overflow(x.v, x.v); self.refuse(bad); (tag::INT, v) }
            _ => return self.binary(op, o, d, x, y),
        };
        self.def(d, t, v, Known::No);
        Ok(())
    }
    /// Truncating division by a divisor above 0.
    fn divide(&mut self, x: Value, y: Value, lit: Option<i64>) -> Value {
        if lit.is_some() { return self.b.ins().sdiv(x, y) }
        // most numbers are small, and a 32-bit division is much faster
        let (small, large, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.b.append_block_param(end, types::I64);
        let both = self.b.ins().bor(x, y);
        let top = self.b.ins().ushr_imm_u(both, 32);
        self.b.ins().brif(top, large, &[], small, &[]);
        self.go(small);
        let (p, q) = (self.b.ins().ireduce(types::I32, x), self.b.ins().ireduce(types::I32, y));
        let r = self.b.ins().udiv(p, q);
        let r = self.b.ins().uextend(types::I64, r);
        self.b.ins().jump(end, &[r.into()]);
        self.go(large);
        let r = self.b.ins().sdiv(x, y);
        self.b.ins().jump(end, &[r.into()]);
        self.go(end);
        self.b.block_params(end)[0]
    }

    fn call(&mut self, op: Op, d: Reg, sr: Reg, n: usize) -> G<()> {
        let f = self.read(sr, self.p.fb[self.pc][2])?;
        let arg = |g: &mut Self, i: usize| { let l = g.loc(sr + 1 + i as Reg); let h = match g.st[l].t { T::Any => g.st[l].pred, _ => tag::POLY }; g.read(sr + 1 + i as Reg, h) };
        match f.known {
            Known::Class(s::range) if (1..=3).contains(&n) => {
                let mut a = vec![];
                for i in 0..n { let v = arg(self, i)?; if v.t != tag::INT { return self.slow(op, None) } a.push(v) }
                let (x, y, z) = match a[..] { [b] => { let (z, o) = (self.k(0), self.k(1)); (z, b.v, o) } [a, b] => { let o = self.k(1); (a.v, b.v, o) } [a, b, c] => { if c.lit.is_none_or(|n| n == 0) { self.need(c.v) } (a.v, b.v, c.v) } _ => return self.slow(op, None) };
                self.used(sr, n + 1);
                let l = self.loc(d);
                self.set_aux(l, [x, y, z]);
                self.st[l] = Rs { t: T::Range, dirty: true, heapy: self.st[l].heapy, pinned: false, pred: tag::RANGE, known: Known::No };
                // (anybody may read or set a global)
                if d >= GLOBAL { self.send_home(l)? }
                return Ok(());
            }
            Known::Class(s::float | s::int) if n == 1 => {
                let v = arg(self, 0)?;
                let to = if f.known == Known::Class(s::float) { tag::FLOAT } else { tag::INT };
                let r = match (to, v.t) {
                    (tag::FLOAT, tag::FLOAT) | (tag::INT, tag::INT) => v.v,
                    (tag::FLOAT, tag::INT) => self.b.ins().fcvt_from_sint(types::F64, v.v),
                    (tag::INT, tag::BOOL) => v.v,
                    (tag::INT, tag::FLOAT) => {
                        let a = self.b.ins().fabs(v.v);
                        let m = self.b.ins().f64const(9.2e18);
                        let ok = self.b.ins().fcmp(FloatCC::LessThan, a, m);
                        self.need(ok);
                        self.b.ins().fcvt_to_sint_sat(types::I64, v.v)
                    }
                    _ => { let Some(a) = self.args(sr + 1, 1)? else { return self.slow(op, None) }; let Known::Class(c) = f.known else { return self.slow(op, None) }; return self.native(op, Some(d), nat::CLASS | c as u64, &a, false, (sr, 2)) }
                };
                self.used(sr, 2);
                self.def(d, to, r, Known::No);
                return Ok(());
            }
            Known::Native(i) => {
                let name = crate::builtins::FUNCS[i as usize].1;
                if crate::builtins::FUNCS[i as usize].0 != "builtins" { return self.call_builtin(op, d, sr, n, i) }
                match (name, n) {
                    ("len", 1) => {
                        let v = arg(self, 0)?;
                        let k = match v.t { tag::LIST => self.vec(v.v, self.at.list).1, tag::TUPLE => self.vec(v.v, self.at.tuple).1, tag::STR => self.leaf(leaf::STR_LEN, 0, &[v]), _ => return self.call_builtin(op, d, sr, n, i) };
                        self.spend(4);
                        self.used(sr, 2);
                        self.def(d, tag::INT, k, Known::No);
                        return Ok(());
                    }
                    ("abs", 1) => {
                        let v = arg(self, 0)?;
                        let r = match v.t {
                            tag::FLOAT => self.b.ins().fabs(v.v),
                            tag::INT => { let bad = self.b.ins().icmp_imm_s(IntCC::Equal, v.v, i64::MIN); self.refuse(bad); self.b.ins().iabs(v.v) }
                            _ => return self.call_builtin(op, d, sr, n, i),
                        };
                        self.spend(4);
                        self.used(sr, 2);
                        self.def(d, v.t, r, Known::No);
                        return Ok(());
                    }
                    ("min" | "max", 2) => {
                        let (x, y) = (arg(self, 0)?, arg(self, 1)?);
                        if x.t != y.t || !matches!(x.t, tag::INT | tag::FLOAT) { return self.call_builtin(op, d, sr, n, i) }
                        // the second wins only when it is strictly better
                        let (p, q) = if name == "min" { (y.v, x.v) } else { (x.v, y.v) };
                        let c = if x.t == tag::INT { self.b.ins().icmp(IntCC::SignedLessThan, p, q) } else { self.b.ins().fcmp(FloatCC::LessThan, p, q) };
                        let r = self.b.ins().select(c, y.v, x.v);
                        self.spend(self.at.extreme);
                        self.used(sr, 3);
                        self.def(d, x.t, r, Known::No);
                        return Ok(());
                    }
                    _ => return self.call_builtin(op, d, sr, n, i),
                }
            }
            Known::Class(c) if matches!(c, s::str_ | s::int | s::float | s::list | s::tuple | s::set | s::dict | s::bool_ | s::frozenset) && n <= 1 => {
                let Some(a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
                return self.native(op, Some(d), nat::CLASS | c as u64, &a, false, (sr, n + 1));
            }
            Known::Class(c) if matches!(c, s::reversed | s::enumerate) && (n == 1 || n == 2 && c == s::enumerate) || c == s::zip && n <= 8 || c == s::int && n == 2 => {
                let Some(a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
                return self.native(op, Some(d), nat::CLASS | c as u64, &a, false, (sr, n + 1));
            }
            Known::Class(s::type_) if n == 1 => {
                let x = self.read(sr + 1, tag::POLY)?;
                let c = match x.t { tag::INT => s::int, tag::FLOAT => s::float, tag::BOOL => s::bool_, tag::STR => s::str_, tag::LIST => s::list, tag::TUPLE => s::tuple, _ => 0 };
                if c != 0 {
                    let v = self.c.ext_val(&Val::Class(crate::obj::builtin_class(c)));
                    let v = self.load(types::I64, self.ext, v as i32 * 8);
                    self.used(sr, 2);
                    self.def(d, tag::CLASS, v, Known::Class(c));
                    return Ok(());
                }
                if x.t == tag::INST && self.type_of(d, sr, x)? { return Ok(()) }
            }
            Known::Class(s::super_) if n == 2 => return self.super_(op, d, sr),
            Known::Class(c) if n <= 3 && !matches!(c, s::BaseExceptionGroup | s::ExceptionGroup) && crate::obj::builtin_class(c).is_exc() => {
                let Some(mut a) = self.args_any(sr + 1, n)? else { return self.slow(op, None) };
                a.insert(0, f);
                return self.native(op, Some(d), nat::BOUND, &a, true, (sr, n + 1));
            }
            _ => {}
        }
        self.call_object(op, d, sr, n, &[])
    }
    fn ret(&mut self, a: Reg) -> G<()> {
        let mut x = self.read(a, self.p.fb[self.pc][2])?;
        if x.t == tag::UNB && a >= GLOBAL { return self.leave(Why::Cold) }
        if x.t == tag::VIRT { self.send_home(x.loc)?; x = self.read(a, tag::POLY)? }
        let (t, v) = if x.t == tag::POLY {
            let (h, o) = self.home(x.loc);
            let (t, v) = (self.load(types::I64, h, o), self.load(types::I64, h, o + 8));
            if x.loc < self.n { let z = self.k(0); self.store(z, h, o) } else {
                let (a, end) = (self.b.create_block(), self.b.create_block());
                let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, t, tag::STR as i64);
                self.b.ins().brif(c, a, &[], end, &[]);
                self.go(a);
                self.inc(v);
                self.b.ins().jump(end, &[]);
                self.go(end);
            }
            (t, v)
        } else {
            if heap(x.t) { self.inc(x.v) }
            let v = self.bits(x.t, x.v);
            (self.k(x.t as i64), v)
        };
        self.empty()?;
        let f = self.b.use_var(self.fuel);
        self.store(f, self.ctx, off::FUEL);
        self.b.ins().return_(&[t, v]);
        Ok(())
    }
}

/// What both of two states allow.
fn join(a: Rs, b: Rs) -> Rs {
    let heapy = a.heapy || b.heapy;
    if a.t == T::Dead || b.t == T::Dead { return Rs { heapy, ..DEAD } }
    if a.t == b.t {
        return Rs { t: a.t, dirty: a.dirty || b.dirty, heapy, pinned: a.pinned && b.pinned, pred: if a.pred == b.pred { a.pred } else { tag::POLY }, known: if a.known == b.known { a.known } else { Known::No } };
    }
    let p = |r: &Rs| match r.t { T::Tag(t) => t, _ => r.pred };
    Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: if p(&a) == p(&b) { p(&a) } else { tag::POLY }, known: Known::No }
}
const _: usize = MATH1.len();
