//! Machine code for the full Python engine (`ptl_py`).
//!
//! `ptl_py` decides what to compile and writes the Cranelift IR; it stays free of `unsafe`. This
//! crate holds what cannot be safe: executable memory, the call into it, the way back, and the
//! probes that find out how the standard library lays out the few types that generated code
//! reads.
//!
//! # Trust
//!
//! [`Engine::run`] is a safe function that runs machine code. It is sound only when the IR came
//! from `ptl_py::jit`, whose rules are: every load of a counted value is behind a check of its
//! tag, every index behind a check of the length, every reference it stores is counted, and
//! nothing is kept across a callback but what the frame owns.

mod pool;
pub use pool::Wait;

pub use cranelift_codegen::ir::{self, condcodes, types, InstBuilder};
pub use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
pub use cranelift_module::FuncId;

use cranelift_codegen::ir::{AbiParam, Function, Signature, UserFuncName};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{default_libcall_names, Linkage, Module, ModuleReloc};
use std::rc::Rc;

/// What generated code and the engine share. Generated code gets a pointer to it.
#[repr(C)]
pub struct Ctx {
    /// Steps left; negative: ask for more at the next loop turn.
    pub fuel: i64,
    /// Base of the counted values of a native activation (`stack`), and its end.
    pub sp: u64,
    pub sp_end: u64,
    /// Python call depth, and the depth at which a call must go back to the interpreter.
    pub depth: i64,
    pub limit: i64,
    /// Where the next words of a leaving activation go. The area has a word for each register of
    /// `stack` and [`SPARE`] more; the compiler refuses code that could need more than its share.
    pub dump: u64,
    /// The native stack pointer below which a call must go back to the interpreter.
    pub low: u64,
    /// Next free record of `recs`.
    pub rec: u64,
    /// Words the engine resolves for each run (constants, code objects).
    pub ext: u64,
    /// The globals of each module.
    pub globals: u64,
    /// Not zero: a class changed, so what the code assumes about classes may be wrong.
    pub stale: u64,
    /// A value on its way out (see `drop_slot`).
    pub tmp: [u64; 4],
    host: *mut (),
}

/// Most native stack that one generated function may take.
pub const FRAME: usize = 64 << 10;
/// Words of the dump area for an activation whose registers are not on `stack`.
pub const SPARE: usize = 4096;

/// One activation that left machine code, innermost first.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Rec {
    /// The unit, and the exit inside it.
    pub unit: u32,
    pub exit: u32,
    /// Address of its registers, and of the end of its words in the dump area.
    pub base: u64,
    pub dump: u64,
}
const _: () = assert!(std::mem::offset_of!(Rec, exit) == std::mem::offset_of!(Rec, unit) + 4);

pub mod off {
    use super::{Ctx, Rec};
    use std::mem::{offset_of, size_of};
    pub const FUEL: i32 = offset_of!(Ctx, fuel) as i32;
    pub const SP: i32 = offset_of!(Ctx, sp) as i32;
    pub const SP_END: i32 = offset_of!(Ctx, sp_end) as i32;
    pub const DEPTH: i32 = offset_of!(Ctx, depth) as i32;
    pub const LIMIT: i32 = offset_of!(Ctx, limit) as i32;
    pub const DUMP: i32 = offset_of!(Ctx, dump) as i32;
    pub const LOW: i32 = offset_of!(Ctx, low) as i32;
    pub const REC: i32 = offset_of!(Ctx, rec) as i32;
    pub const EXT: i32 = offset_of!(Ctx, ext) as i32;
    pub const GLOBALS: i32 = offset_of!(Ctx, globals) as i32;
    pub const STALE: i32 = offset_of!(Ctx, stale) as i32;
    pub const TMP: i32 = offset_of!(Ctx, tmp) as i32;
    pub const REC_UNIT: i32 = offset_of!(Rec, unit) as i32;
    pub const REC_EXIT: i32 = offset_of!(Rec, exit) as i32;
    pub const REC_BASE: i32 = offset_of!(Rec, base) as i32;
    pub const REC_DUMP: i32 = offset_of!(Rec, dump) as i32;
    pub const REC_SIZE: i64 = size_of::<Rec>() as i64;
}

/// What generated code calls back.
pub trait Host {
    /// Value type of a register: 16 bytes, tag first.
    type Val;
    /// Do operation `what` for the activation with registers at `base`.
    fn call(&mut self, ctx: &mut Ctx, what: u64, base: u64, arg: u64) -> u64;
    /// Small helper `I`: three borrowed values and a word. It must not release anything.
    fn leaf<const I: usize>(&mut self, ctx: &mut Ctx, w: u64, a: &Self::Val, b: &Self::Val, c: &Self::Val) -> u64;
    /// A native function or method on borrowed values; the result goes to `ctx` (0: done).
    fn native(&mut self, ctx: &mut Ctx, what: u64, args: &[Self::Val]) -> u64;
    /// The last reference to a value goes.
    fn free(&mut self, v: Self::Val);
}

unsafe extern "C" fn host_call<H: Host>(ctx: *mut Ctx, what: u64, base: u64, arg: u64) -> u64 {
    let c = unsafe { &mut *ctx };
    let h = unsafe { &mut *(c.host as *mut H) };
    h.call(c, what, base, arg)
}
/// Release the value in `ctx.tmp`, whose count is one.
unsafe extern "C" fn drop_slot<H: Host>(ctx: *mut Ctx) {
    let c = unsafe { &mut *ctx };
    let v: H::Val = c.take();
    let h = unsafe { &mut *(c.host as *mut H) };
    h.free(v);
}
/// Small helper `I`. `w`: the tags of the three values in its low bytes, and what else the helper takes.
unsafe extern "C" fn leaf_call<H: Host, const I: usize>(ctx: *mut Ctx, w: u64, a: u64, b: u64, c: u64) -> u64 {
    const { assert!(std::mem::size_of::<H::Val>() == 16 && std::mem::align_of::<H::Val>() == 8) }
    let x = unsafe { &mut *ctx };
    let h = unsafe { &mut *(x.host as *mut H) };
    let v: [[u64; 2]; 3] = [[w & 255, a], [w >> 8 & 255, b], [w >> 16 & 255, c]];
    let v: &[H::Val; 3] = unsafe { &*(&raw const v).cast() };
    h.leaf::<I>(x, w >> 24, &v[0], &v[1], &v[2])
}
unsafe extern "C" fn native_call<H: Host>(ctx: *mut Ctx, what: u64, args: *const H::Val, n: u64) -> u64 {
    let x = unsafe { &mut *ctx };
    let h = unsafe { &mut *(x.host as *mut H) };
    h.native(x, what, unsafe { std::slice::from_raw_parts(args, n as usize) })
}
/// Number of small helpers.
pub const LEAFS: usize = 32;
fn leafs<H: Host>() -> [*const u8; LEAFS] {
    macro_rules! all { ($($i:literal)*) => { [$(leaf_call::<H, $i> as *const u8),*] } }
    all!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31)
}

/// The functions generated code can call.
#[derive(Clone, Copy)]
pub struct Imports { pub host: FuncId, pub drop: FuncId, pub leaf: [FuncId; LEAFS], pub native: FuncId, pub math1: [FuncId; MATH1.len()], pub pow: FuncId, pub fmod: FuncId }

extern "C" fn m_sin(x: f64) -> f64 { x.sin() }
extern "C" fn m_cos(x: f64) -> f64 { x.cos() }
extern "C" fn m_tan(x: f64) -> f64 { x.tan() }
extern "C" fn m_exp(x: f64) -> f64 { x.exp() }
extern "C" fn m_ln(x: f64) -> f64 { x.ln() }
extern "C" fn m_pow(x: f64, y: f64) -> f64 { x.powf(y) }
extern "C" fn m_fmod(x: f64, y: f64) -> f64 { x % y }
/// Names of the one-argument functions in `Imports::math1`.
pub const MATH1: [&str; 5] = ["sin", "cos", "tan", "exp", "ln"];
const MATH1_AT: [extern "C" fn(f64) -> f64; 5] = [m_sin, m_cos, m_tan, m_exp, m_ln];

/// Executable memory and everything compiled into it.
pub struct Engine { m: Option<JITModule>, isa: OwnedTargetIsa, /// Functions that wait to be compiled.
    queue: Vec<(FuncId, Function)>, pub imports: Imports, pub code_bytes: usize, n: usize }

impl Engine {
    /// `None` when this machine or process cannot run generated code.
    pub fn new<H: Host>() -> Option<Engine> {
        let mut f = settings::builder();
        for (k, v) in [("opt_level", "none"), ("regalloc_algorithm", "backtracking"), ("enable_verifier", if cfg!(debug_assertions) { "true" } else { "false" }), ("use_colocated_libcalls", "false"), ("enable_probestack", "true"), ("probestack_strategy", "inline"), ("is_pic", "false"), ("unwind_info", "false"), ("enable_multi_ret_implicit_sret", "true")] { f.set(k, v).ok()? }
        let isa = cranelift_native::builder().ok()?.finish(settings::Flags::new(f)).ok()?;
        if isa.pointer_bits() != 64 { return None }
        let mut b = JITBuilder::with_isa(isa.clone(), default_libcall_names());
        b.symbol("py_host", host_call::<H> as *const u8);
        b.symbol("py_drop", drop_slot::<H> as *const u8);
        b.symbol("py_native", native_call::<H> as *const u8);
        for (i, p) in leafs::<H>().into_iter().enumerate() { b.symbol(format!("py_leaf{i}"), p); }
        for (n, p) in MATH1.iter().zip(MATH1_AT) { b.symbol(format!("py_{n}"), p as *const u8); }
        b.symbol("py_pow", m_pow as *const u8);
        b.symbol("py_fmod", m_fmod as *const u8);
        let mut m = JITModule::new(b);
        let (i, d) = (AbiParam::new(types::I64), AbiParam::new(types::F64));
        let mut import = |n: &str, ps: &[AbiParam], r: Option<AbiParam>| {
            let mut s = m.make_signature();
            s.params.extend_from_slice(ps);
            s.returns.extend(r);
            m.declare_function(n, Linkage::Import, &s).ok()
        };
        let host = import("py_host", &[i; 4], Some(i))?;
        let drop = import("py_drop", &[i], None)?;
        let native = import("py_native", &[i; 4], Some(i))?;
        let mut leaf = [host; LEAFS];
        for (k, f) in leaf.iter_mut().enumerate() { *f = import(&format!("py_leaf{k}"), &[i; 5], Some(i))? }
        let mut math1 = [host; MATH1.len()];
        for (k, n) in MATH1.iter().enumerate() { math1[k] = import(&format!("py_{n}"), &[d], Some(d))? }
        let pow = import("py_pow", &[d; 2], Some(d))?;
        let fmod = import("py_fmod", &[d; 2], Some(d))?;
        Some(Engine { m: Some(m), isa, queue: vec![], imports: Imports { host, drop, leaf, native, math1, pow, fmod }, code_bytes: 0, n: 0 })
    }
    /// The convention between generated functions.
    pub fn signature(&self, params: &[ir::Type], returns: &[ir::Type]) -> Signature {
        let mut s = Signature::new(CallConv::Fast);
        s.params.extend(params.iter().map(|t| AbiParam::new(*t)));
        s.returns.extend(returns.iter().map(|t| AbiParam::new(*t)));
        s
    }
    /// The convention of functions the engine calls: `(ctx, base) -> word`.
    pub fn entry_signature(&self) -> Option<Signature> {
        let mut s = self.m.as_ref()?.make_signature();
        s.params.extend([AbiParam::new(types::I64); 2]);
        s.returns.push(AbiParam::new(types::I64));
        Some(s)
    }
    /// Close a function: every block is filled and sealed.
    pub fn seal(&self, b: FunctionBuilder) { if let Some(m) = &self.m { b.finalize(m.target_config()) } }
    pub fn declare(&mut self, s: &Signature) -> Option<FuncId> {
        self.n += 1;
        self.m.as_mut()?.declare_function(&format!("u{}", self.n), Linkage::Local, s).ok()
    }
    /// An empty function to build with `FunctionBuilder`.
    pub fn function(&self, s: Signature) -> Function { Function::with_name_signature(UserFuncName::user(0, 0), s) }
    pub fn import(&mut self, id: FuncId, f: &mut Function) -> Option<ir::FuncRef> { Some(self.m.as_mut()?.declare_func_in_func(id, f)) }
    /// Compile this function with the next `finish` or `start`.
    pub fn define(&mut self, id: FuncId, f: Function) { self.queue.push((id, f)) }
    /// Compile what waits, here, and make it runnable.
    pub fn finish(&mut self) -> Result<(), String> {
        let mut parts = vec![];
        for (id, f) in std::mem::take(&mut self.queue) { parts.push(compile(&self.isa, id, f)?) }
        self.install(parts)
    }
    /// Have other threads compile what waits; the code goes to `install`. `None`: nobody is free.
    pub fn start(&mut self) -> Option<Wait> { pool::start(&self.isa, &mut self.queue) }
    pub fn install(&mut self, parts: Vec<Part>) -> Result<(), String> {
        let m = self.m.as_mut().ok_or("closed")?;
        for p in parts {
            m.define_function_bytes(p.id, p.align, &p.code, &p.relocs).map_err(|e| format!("{e:?}"))?;
            self.code_bytes += p.code.len();
        }
        m.finalize_definitions().map_err(|e| e.to_string())
    }
    /// Forget what waits.
    pub fn clear(&mut self) { self.queue.clear() }
    pub fn address(&self, id: FuncId) -> u64 { self.m.as_ref().map_or(0, |m| m.get_finalized_function(id) as u64) }
    /// Call the entry function at `at` (from [`Engine::address`]).
    #[inline]
    pub fn run<H: Host>(at: u64, ctx: &mut Ctx, host: &mut H, base: u64) -> u64 {
        let f: extern "C" fn(*mut Ctx, u64) -> u64 = unsafe { std::mem::transmute(at as usize as *const u8) };
        let old = std::mem::replace(&mut ctx.host, (host as *mut H).cast());
        let r = f(ctx, base);
        ctx.host = old;
        r
    }
}
/// The machine code of one function, not in its place yet.
pub struct Part { id: FuncId, align: u64, code: Vec<u8>, relocs: Vec<ModuleReloc> }
fn compile(isa: &OwnedTargetIsa, id: FuncId, f: Function) -> Result<Part, String> {
    let mut cx = Context::for_function(f);
    cx.compile(&**isa, &mut Default::default()).map_err(|e| format!("{:?}", e.inner))?;
    let r = cx.compiled_code().ok_or("no code")?;
    // (what `Ctx::low` keeps free for one activation)
    if r.buffer.frame_layout().is_none_or(|l| l.frame_to_fp_offset as usize > FRAME) { return Err("too much stack".into()) }
    let align = (r.buffer.alignment as u64).max(isa.function_alignment().minimum as u64).max(isa.symbol_alignment());
    let code = r.code_buffer().to_vec();
    let relocs = r.buffer.relocs().iter().map(|x| ModuleReloc::from_mach_reloc(x, &cx.func, id)).collect();
    Ok(Part { id, align, code, relocs })
}
impl Drop for Engine {
    fn drop(&mut self) { if let Some(m) = self.m.take() { unsafe { m.free_memory() } } }
}
impl Ctx {
    pub fn new() -> Ctx { Ctx { fuel: 0, sp: 0, sp_end: 0, depth: 0, limit: 0, dump: 0, low: 0, rec: 0, ext: 0, globals: 0, stale: 0, tmp: [0; 4], host: std::ptr::null_mut() } }
}
impl Ctx {
    /// The value generated code left in `tmp` (tag, payload), with its reference.
    pub fn take<V>(&mut self) -> V {
        const { assert!(std::mem::size_of::<V>() == 16 && std::mem::align_of::<V>() == 8) }
        let v = unsafe { std::ptr::read(self.tmp.as_ptr().cast()) };
        self.tmp = [0; 4];
        v
    }
}
impl Ctx {
    /// Hand a value (with its reference) to generated code, in `tmp[2 * i..]`.
    pub fn give<V>(&mut self, i: usize, v: V) {
        const { assert!(std::mem::size_of::<V>() == 16 && std::mem::align_of::<V>() == 8) }
        let w = words(&v);
        std::mem::forget(v);
        self.tmp[2 * i..2 * i + 2].copy_from_slice(&w);
    }
}
impl Default for Ctx { fn default() -> Self { Ctx::new() } }

// ------------------------------------------------------------------------------------- probes

/// The two words of a 16-byte value (tag, payload).
#[inline]
pub fn words<V>(v: &V) -> [u64; 2] {
    const { assert!(std::mem::size_of::<V>() == 16 && std::mem::align_of::<V>() == 8) }
    unsafe { std::ptr::read((v as *const V).cast()) }
}
/// A value from its tag and payload; machine code holds the reference behind the payload, and
/// this makes another one.
#[inline]
pub fn copy_of<V: Clone>(tag: u8, word: u64) -> V {
    const { assert!(std::mem::size_of::<V>() == 16 && std::mem::align_of::<V>() == 8) }
    let w = [tag as u64, word];
    unsafe { (*(&raw const w).cast::<V>()).clone() }
}
/// The first four words of a value of at least that size.
pub fn four_words<V>(v: &V) -> [u64; 4] {
    const { assert!(std::mem::size_of::<V>() >= 32 && std::mem::align_of::<V>() == 8) }
    unsafe { std::ptr::read((v as *const V).cast()) }
}
/// The address of a value, for generated code that reads it at once.
pub fn address<V>(v: &V) -> u64 { v as *const V as u64 }
/// Where a `Vec` keeps its pointer and its length and capacity, in bytes; `None` if that cannot be told.
pub struct VecAt { pub ptr: i32, pub len: i32, pub cap: i32 }
pub fn probe_vec<T>() -> Option<VecAt> {
    let mut v: Vec<T> = Vec::with_capacity(77);
    // the length is only read back, and set to zero before the vector goes
    unsafe { v.set_len(33) }
    let w: [u64; 3] = unsafe { std::ptr::read((&raw const v).cast()) };
    let p = v.as_ptr() as u64;
    unsafe { v.set_len(0) }
    let find = |x: u64| { let mut i = w.iter().enumerate().filter(|(_, y)| **y == x); let r = i.next()?.0; i.next().is_none().then_some(r as i32 * 8) };
    if std::mem::size_of::<Vec<T>>() != 24 || v.capacity() != 77 { return None }
    Some(VecAt { ptr: find(p)?, len: find(33)?, cap: find(77)? })
}
/// Distance from the word an `Rc` holds to its value, when the strong count is the first word there.
pub fn probe_rc() -> Option<i32> {
    let r = Rc::new(0x1234_5678_9abc_u64);
    let raw: u64 = unsafe { std::ptr::read((&raw const r).cast()) };
    let (a, b) = (r.clone(), r.clone());
    let n: u64 = unsafe { std::ptr::read(raw as *const u64) };
    drop(a);
    let m: u64 = unsafe { std::ptr::read(raw as *const u64) };
    drop(b);
    (n == 3 && m == 2).then(|| (Rc::as_ptr(&r) as u64).wrapping_sub(raw) as i32)
}
