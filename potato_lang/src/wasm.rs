//! The WebAssembly face of PotatoLang, used by the browser playground in docs/.
//! Plain `extern "C"` functions, no wasm-bindgen: see docs/potato-host.js for the other side.

use std::cell::RefCell;

use crate::backends::{bake_with_source, Target};
use crate::{parse_program, Io, RunOptions};

#[link(wasm_import_module = "env")]
extern "C" {
    fn host_print(ptr: *const u8, len: usize);
    fn host_error(ptr: *const u8, len: usize);
    fn host_sleep(ms: f64);
    fn host_time() -> f64;
}

thread_local! {
    static RESULT: RefCell<String> = RefCell::new(String::new());
}

fn set_result(s: String) {
    RESULT.with(|r| *r.borrow_mut() = s);
}

unsafe fn read_str(ptr: *const u8, len: usize) -> String {
    if len == 0 {
        return String::new();
    }
    String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
}

#[no_mangle]
pub extern "C" fn potato_alloc(len: usize) -> *mut u8 {
    let mut v: Vec<u8> = Vec::with_capacity(len.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

#[no_mangle]
pub unsafe extern "C" fn potato_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len.max(1)));
}

#[no_mangle]
pub extern "C" fn potato_result_ptr() -> *const u8 {
    RESULT.with(|r| r.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn potato_result_len() -> usize {
    RESULT.with(|r| r.borrow().len())
}

struct WasmIo {
    input: std::collections::VecDeque<String>,
}

impl Io for WasmIo {
    fn print(&mut self, text: &str) {
        unsafe { host_print(text.as_ptr(), text.len()) }
    }
    fn read_line(&mut self) -> Option<String> {
        self.input.pop_front()
    }
    fn sleep(&mut self, ms: u64) {
        unsafe { host_sleep(ms as f64) }
    }
    fn now_ms(&mut self) -> f64 {
        unsafe { host_time() }
    }
}

#[no_mangle]
pub unsafe extern "C" fn potato_run(src_ptr: *const u8, src_len: usize, stdin_ptr: *const u8, stdin_len: usize, seed: i32) -> i32 {
    let src = read_str(src_ptr, src_len);
    let stdin = read_str(stdin_ptr, stdin_len);
    let mut io = WasmIo { input: stdin.lines().map(|s| s.to_string()).collect() };
    let opts = RunOptions { seed: if seed == 0 { None } else { Some(seed as u32 as u64) }, no_sleep: false, max_depth: 1000, tree: false };
    match crate::run_program(&src, &mut io, &opts) {
        Ok(code) => code,
        Err(e) => {
            let text = e.render("playground.ptl", &src, false);
            host_error(text.as_ptr(), text.len());
            e.exit_code()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn potato_bake(src_ptr: *const u8, src_len: usize, target: i32) -> i32 {
    let src = read_str(src_ptr, src_len);
    let t = match target {
        1 => Target::Js,
        2 => Target::Python,
        3 => Target::Asm,
        _ => Target::Rust,
    };
    match parse_program(&src) {
        Ok(prog) => {
            set_result(bake_with_source(&prog, t, "playground.ptl", Some(&src)));
            0
        }
        Err(e) => {
            set_result(e.render("playground.ptl", &src, false));
            2
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn potato_fmt(src_ptr: *const u8, src_len: usize) -> i32 {
    let src = read_str(src_ptr, src_len);
    match crate::fmt::format_source(&src) {
        Ok(out) => {
            set_result(out);
            0
        }
        Err(e) => {
            set_result(e.render("playground.ptl", &src, false));
            2
        }
    }
}

fn host_now_ms() -> f64 {
    unsafe { host_time() }
}

/// Run `src` in the strict capability sandbox (no JIT in the browser) and leave the
/// `ptl.receipt/1` JSON in the result buffer. `dialect`: 0 Python, 1 Yukon. `files`:
/// read-only virtual files as `path\0text\0...`. Returns 0 when the program succeeded, else 1.
#[no_mangle]
pub unsafe extern "C" fn potato_sandbox(src_ptr: *const u8, src_len: usize, files_ptr: *const u8, files_len: usize, dialect: i32, fuel: f64) -> i32 {
    ptl_rt::clock::set_wasm_clock(host_now_ms);
    let src = read_str(src_ptr, src_len);
    let files = read_str(files_ptr, files_len);
    let dialect = if dialect == 1 { crate::sandbox::Dialect::Yukon } else { crate::sandbox::Dialect::Python };
    let fuel = if fuel.is_finite() && fuel >= 1.0 { fuel.min(1e12) as u64 } else { 0 };
    let json = crate::sandbox::playground_receipt(&src, dialect, fuel, &files);
    let ok = json.starts_with("{\"schema\":\"ptl.receipt/1\",\"ok\":true");
    set_result(json);
    if ok { 0 } else { 1 }
}

#[no_mangle]
pub extern "C" fn potato_version() -> i32 {
    set_result(format!("PotatoLang {} \"{}\"", crate::VERSION, crate::CODENAME));
    0
}
