//! The runtime context shared by generated code and host functions, and the `extern "C"`
//! helpers that generated code calls.

use std::ffi::c_void;
use std::mem::offset_of;

use crate::error::ErrorKind;
use crate::num;

/// Per-call runtime context. Generated code receives a pointer to it as a hidden first argument
/// and passes it on to every call, including host functions.
#[repr(C)]
pub struct RtCtx {
    /// Lowest allowed stack pointer; function prologues compare against it.
    pub(crate) stack_limit: usize,
    /// Non-zero once an error is pending. Generated code tests it after fallible calls.
    pub(crate) has_error: u8,
    /// Active IR frames (only maintained when `Jit::max_call_depth` is set).
    pub(crate) depth: u32,
    pub(crate) err_kind: u32,
    pub(crate) err_line: u32,
    pub(crate) err_func: u32,
    pub(crate) host_msg: Option<String>,
    pub(crate) output: Option<Vec<String>>,
    /// Free for the embedder (e.g. a pointer to the interpreter state).
    pub user: *mut c_void,
    pub(crate) tier: *mut TierState,
    /// Sandbox fuel left in the current grant (code compiled with `Jit::fuel_checks`).
    pub(crate) fuel: i64,
    pub(crate) fuel_refill: Option<FuelRefill>,
}
/// Refill sandbox fuel for code compiled with `Jit::fuel_checks`. Returns the new grant (> 0),
/// or raises on the context (`RtCtx::raise`) and returns 0 to stop the program.
pub type FuelRefill = unsafe extern "C" fn(*mut RtCtx) -> i64;
pub(crate) const OFF_FUEL: i32 = offset_of!(RtCtx, fuel) as i32;
/// Called when the inline fuel countdown goes below zero.
pub(crate) extern "C" fn rt_fuel(ctx: *mut RtCtx) {
    let c = unsafe { &mut *ctx };
    let granted = match c.fuel_refill {
        Some(refill) => unsafe { refill(ctx) },
        None => i64::MAX,
    };
    let c = unsafe { &mut *ctx };
    if granted > 0 {
        c.fuel = granted - 1;
    } else {
        c.fuel = 0;
        if c.has_error == 0 {
            c.raise("fuel exhausted");
        }
    }
}
/// Per-compilation-group tier state, owned by the embedder throughout a call.
/// Counts are countdowns; zero disables profiling after tier-up. Function pointers
/// use the generated internal ABI and remain live until all active frames return.
#[repr(C)]
pub struct TierState {
    pub calls: *mut u32,
    pub loops: *mut u32,
    pub functions: *const usize,
    pub hot: unsafe extern "C" fn(*mut RtCtx),
    pub osr: unsafe extern "C" fn(*mut RtCtx),
}
pub(crate) const OFF_TIER: i32 = offset_of!(RtCtx, tier) as i32;
pub(crate) const TIER_CALLS: i32 = offset_of!(TierState, calls) as i32;
pub(crate) const TIER_LOOPS: i32 = offset_of!(TierState, loops) as i32;
pub(crate) const TIER_FUNCTIONS: i32 = offset_of!(TierState, functions) as i32;
pub(crate) extern "C" fn rt_tier_hot(ctx: *mut RtCtx) {
    unsafe { ((*(*ctx).tier).hot)(ctx); }
}
pub(crate) extern "C" fn rt_tier_osr(ctx: *mut RtCtx) {
    unsafe { ((*(*ctx).tier).osr)(ctx); }
}

// Cold `PreserveAll` thunks on x86_64 Linux: save every caller-saved GPR and XMM
// register around `rt_fuel` / `rt_tier_hot` so Cranelift keeps hot loop variables
// in registers without spilling across cold refill/tier-up branches.
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
core::arch::global_asm!(
    ".globl ptl_rt_fuel_preserve_all",
    ".hidden ptl_rt_fuel_preserve_all",
    ".type ptl_rt_fuel_preserve_all, @function",
    "ptl_rt_fuel_preserve_all:",
    "push rax",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "sub rsp, 256",
    "movups [rsp +   0], xmm0",
    "movups [rsp +  16], xmm1",
    "movups [rsp +  32], xmm2",
    "movups [rsp +  48], xmm3",
    "movups [rsp +  64], xmm4",
    "movups [rsp +  80], xmm5",
    "movups [rsp +  96], xmm6",
    "movups [rsp + 112], xmm7",
    "movups [rsp + 128], xmm8",
    "movups [rsp + 144], xmm9",
    "movups [rsp + 160], xmm10",
    "movups [rsp + 176], xmm11",
    "movups [rsp + 192], xmm12",
    "movups [rsp + 208], xmm13",
    "movups [rsp + 224], xmm14",
    "movups [rsp + 240], xmm15",
    "call {rt_fuel}",
    "movups xmm0,  [rsp +   0]",
    "movups xmm1,  [rsp +  16]",
    "movups xmm2,  [rsp +  32]",
    "movups xmm3,  [rsp +  48]",
    "movups xmm4,  [rsp +  64]",
    "movups xmm5,  [rsp +  80]",
    "movups xmm6,  [rsp +  96]",
    "movups xmm7,  [rsp + 112]",
    "movups xmm8,  [rsp + 128]",
    "movups xmm9,  [rsp + 144]",
    "movups xmm10, [rsp + 160]",
    "movups xmm11, [rsp + 176]",
    "movups xmm12, [rsp + 192]",
    "movups xmm13, [rsp + 208]",
    "movups xmm14, [rsp + 224]",
    "movups xmm15, [rsp + 240]",
    "add rsp, 256",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "ret",
    ".size ptl_rt_fuel_preserve_all, .-ptl_rt_fuel_preserve_all",
    ".globl ptl_rt_tier_hot_preserve_all",
    ".hidden ptl_rt_tier_hot_preserve_all",
    ".type ptl_rt_tier_hot_preserve_all, @function",
    "ptl_rt_tier_hot_preserve_all:",
    "push rax",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "sub rsp, 256",
    "movups [rsp +   0], xmm0",
    "movups [rsp +  16], xmm1",
    "movups [rsp +  32], xmm2",
    "movups [rsp +  48], xmm3",
    "movups [rsp +  64], xmm4",
    "movups [rsp +  80], xmm5",
    "movups [rsp +  96], xmm6",
    "movups [rsp + 112], xmm7",
    "movups [rsp + 128], xmm8",
    "movups [rsp + 144], xmm9",
    "movups [rsp + 160], xmm10",
    "movups [rsp + 176], xmm11",
    "movups [rsp + 192], xmm12",
    "movups [rsp + 208], xmm13",
    "movups [rsp + 224], xmm14",
    "movups [rsp + 240], xmm15",
    "call {rt_tier_hot}",
    "movups xmm0,  [rsp +   0]",
    "movups xmm1,  [rsp +  16]",
    "movups xmm2,  [rsp +  32]",
    "movups xmm3,  [rsp +  48]",
    "movups xmm4,  [rsp +  64]",
    "movups xmm5,  [rsp +  80]",
    "movups xmm6,  [rsp +  96]",
    "movups xmm7,  [rsp + 112]",
    "movups xmm8,  [rsp + 128]",
    "movups xmm9,  [rsp + 144]",
    "movups xmm10, [rsp + 160]",
    "movups xmm11, [rsp + 176]",
    "movups xmm12, [rsp + 192]",
    "movups xmm13, [rsp + 208]",
    "movups xmm14, [rsp + 224]",
    "movups xmm15, [rsp + 240]",
    "add rsp, 256",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "ret",
    ".size ptl_rt_tier_hot_preserve_all, .-ptl_rt_tier_hot_preserve_all",
    rt_fuel = sym rt_fuel,
    rt_tier_hot = sym rt_tier_hot,
);

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
extern "C" {
    pub(crate) fn ptl_rt_fuel_preserve_all(ctx: *mut c_void);
    pub(crate) fn ptl_rt_tier_hot_preserve_all(ctx: *mut c_void);
}

#[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
pub(crate) extern "C" fn ptl_rt_fuel_preserve_all(ctx: *mut RtCtx) {
    rt_fuel(ctx);
}

#[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
pub(crate) extern "C" fn ptl_rt_tier_hot_preserve_all(ctx: *mut RtCtx) {
    rt_tier_hot(ctx);
}

pub(crate) const OFF_STACK_LIMIT: i32 = offset_of!(RtCtx, stack_limit) as i32;
pub(crate) const OFF_HAS_ERROR: i32 = offset_of!(RtCtx, has_error) as i32;
pub(crate) const OFF_DEPTH: i32 = offset_of!(RtCtx, depth) as i32;

impl RtCtx {
    pub fn new(stack_limit: usize, capture: bool, user: *mut c_void) -> RtCtx {
        RtCtx {
            stack_limit,
            has_error: 0,
            depth: 0,
            err_kind: 0,
            err_line: 0,
            err_func: 0,
            host_msg: None,
            output: if capture { Some(Vec::new()) } else { None },
            user,
            tier: std::ptr::null_mut(),
            fuel: i64::MAX,
            fuel_refill: None,
        }
    }

    /// Whether a runtime import raised a pending fault (also used by the C AOT ABI).
    pub fn failed(&self) -> bool { self.has_error != 0 }

    /// Called by a host function to raise an error. The host must then return any value; the
    /// generated code checks the flag right after the call and unwinds.
    pub fn raise(&mut self, msg: impl Into<String>) {
        self.raise_kind(ErrorKind::Host, Some(msg.into()));
    }

    /// Raise an error of a given kind (the first error wins). `msg` replaces the default
    /// message.
    pub fn raise_kind(&mut self, kind: ErrorKind, msg: Option<String>) {
        if self.has_error == 0 {
            self.has_error = 1;
            self.err_kind = kind as u32;
            self.host_msg = msg;
        }
    }

    /// Print a line (to the capture buffer if the call captures output, else stdout).
    pub fn print(&mut self, s: String) {
        match &mut self.output {
            Some(v) => v.push(s),
            None => println!("{s}"),
        }
    }
}

/// The runtime error callback. Generated code calls it with the error kind, the source line and
/// the IR function index, then unwinds by returning a non-zero status. If a helper or host
/// already raised (kind `Host` from generated code means "check the flag"), only the location
/// is attached.
pub(crate) extern "C" fn rt_error(ctx: *mut RtCtx, kind: u32, line: u32, func: u32) {
    let ctx = unsafe { &mut *ctx };
    if ctx.has_error != 0 && kind == ErrorKind::Host as u32 {
        ctx.err_line = line;
        ctx.err_func = func;
        return;
    }
    ctx.has_error = 1;
    ctx.err_kind = kind;
    ctx.err_line = line;
    ctx.err_func = func;
}

// ---- pure f64 helpers (the caller checks the result with the finite rule) ----

pub(crate) extern "C" fn rt_py_fmod(a: f64, b: f64) -> f64 {
    num::py_float_mod(a, b)
}
pub(crate) extern "C" fn rt_py_floordiv(a: f64, b: f64) -> f64 {
    num::py_float_floordiv(a, b)
}
pub(crate) extern "C" fn rt_int_truediv(a: i64, b: i64) -> f64 {
    num::int_truediv(a, b)
}
pub(crate) extern "C" fn rt_sin(a: f64) -> f64 {
    a.sin()
}
pub(crate) extern "C" fn rt_cos(a: f64) -> f64 {
    a.cos()
}
pub(crate) extern "C" fn rt_tan(a: f64) -> f64 {
    a.tan()
}
pub(crate) extern "C" fn rt_exp(a: f64) -> f64 {
    a.exp()
}
pub(crate) extern "C" fn rt_ln(a: f64) -> f64 {
    a.ln()
}
pub(crate) extern "C" fn rt_log2(a: f64) -> f64 {
    a.log2()
}
pub(crate) extern "C" fn rt_log10(a: f64) -> f64 {
    a.log10()
}
pub(crate) extern "C" fn rt_atan2(a: f64, b: f64) -> f64 {
    a.atan2(b)
}
pub(crate) extern "C" fn rt_hypot(a: f64, b: f64) -> f64 {
    num::py_hypot(a, b)
}

// ---- fallible helpers: raise on the context; generated code checks `has_error` ----

pub(crate) extern "C" fn rt_float_pow(ctx: *mut RtCtx, a: f64, b: f64) -> f64 {
    match num::py_float_pow(a, b) {
        Ok(v) => v,
        Err(k) => {
            unsafe { (*ctx).raise_kind(k, None) };
            0.0
        }
    }
}
pub(crate) extern "C" fn rt_int_pow(ctx: *mut RtCtx, a: i64, b: i64) -> i64 {
    match num::int_pow(a, b) {
        Ok(v) => v,
        Err(k) => {
            unsafe { (*ctx).raise_kind(k, None) };
            0
        }
    }
}
pub(crate) extern "C" fn rt_int_shl(ctx: *mut RtCtx, a: i64, b: i64) -> i64 {
    match num::int_shl(a, b) {
        Ok(v) => v,
        Err(k) => {
            unsafe { (*ctx).raise_kind(k, None) };
            0
        }
    }
}

/// Shared float formatting for the built-in print hosts (Python `repr`).
pub fn format_f64(v: f64) -> String {
    num::repr_f64(v)
}

/// Shared bool formatting for the built-in print hosts (Python `repr`).
pub fn format_bool(v: bool) -> String {
    if v { "True" } else { "False" }.to_string()
}

pub(crate) extern "C" fn host_print_i64(ctx: *mut RtCtx, v: i64) {
    unsafe { &mut *ctx }.print(v.to_string());
}
pub(crate) extern "C" fn host_print_f64(ctx: *mut RtCtx, v: f64) {
    unsafe { &mut *ctx }.print(format_f64(v));
}
pub(crate) extern "C" fn host_print_bool(ctx: *mut RtCtx, v: u8) {
    unsafe { &mut *ctx }.print(format_bool(v != 0));
}

/// Approximate current stack pointer.
#[inline(never)]
pub(crate) fn approx_sp() -> usize {
    let x = 0u8;
    std::hint::black_box(&x) as *const u8 as usize
}
