//! C AOT's runtime seam. Typed calls use C; unsupported entries keep executing bytecode.
//! Imports, tensor kernels, value conversion and diagnostic effect replay are shared with P5.
use super::{hosts, native_values, tier, Lowered};
use crate::{error::Diag, yukon::hir::Hir};
use ptl_jit::{abi, ir as i, layout, num, RtCtx};
use ptl_rt::{builtins::{host::{Host, MemoryHost, SystemHost}, Runtime, BuiltinContext}, Value};
use ptl_vm::{NativeExecutor, Outcome, Proto, VmFault};
use std::{ffi::{c_char, CStr}, rc::Rc};

// Capture I/O in JSON mode while keeping the public runner's real system clocks.
struct AotHost { memory:Option<MemoryHost>, system:SystemHost, no_sleep:bool }
impl AotHost {
    fn new(input:Option<&str>)->Self {
        Self { memory:input.map(MemoryHost::new),system:SystemHost::default(),
            no_sleep:std::env::var("POTATO_NO_SLEEP").is_ok_and(|v|v=="1") }
    }
}
impl Host for AotHost {
    fn write(&mut self,s:&str)->ptl_rt::RtResult<()> {
        match &mut self.memory {Some(h)=>h.write(s),None=>self.system.write(s)}
    }
    fn read_line(&mut self)->ptl_rt::RtResult<Option<String>> {
        match &mut self.memory {Some(h)=>h.read_line(),None=>self.system.read_line()}
    }
    fn read_all(&mut self)->ptl_rt::RtResult<String> {
        match &mut self.memory {Some(h)=>h.read_all(),None=>self.system.read_all()}
    }
    fn time(&mut self)->ptl_rt::RtResult<f64> {self.system.time()}
    fn perf_counter(&mut self)->ptl_rt::RtResult<f64> {self.system.perf_counter()}
    fn sleep(&mut self,s:f64)->ptl_rt::RtResult<()> {
        if self.no_sleep {
            std::time::Duration::try_from_secs_f64(s).map_err(|_|ptl_rt::Fault::out_of_range("sleep must be finite and nonnegative"))?;
            Ok(())
        }else{self.system.sleep(s)}
    }
}

pub type Dispatch = unsafe extern "C" fn(*mut RtCtx, u32, *const u64, *mut u64, u32) -> i32;
struct Executor<'a> { lower: &'a Lowered, program: &'a ptl_vm::Program, dispatch: Dispatch, lifted: bool }
unsafe fn release(m: &i::Module, t: i::Ty, raw: &[u64]) {
    for (s, v) in layout::slots(m, t).iter().zip(raw) {
        match s {
            layout::Slot::List(_) => abi::list_release(*v as *mut abi::ListHdr),
            layout::Slot::Handle(_) if *v != 0 => Rc::decrement_strong_count(*v as *const Value),
            layout::Slot::Tensor => abi::tensor_release(*v as *mut abi::TensorDesc),
            _ => (),
        }
    }
}
impl NativeExecutor for Executor<'_> {
    fn call(&mut self, proto: &Proto, args: &[Value], globals: &[Value], live: &[bool],
        runtime: &mut dyn BuiltinContext, depth: usize, max_depth: usize) -> Result<Option<Outcome>, VmFault> {
        let name = proto.name.strip_prefix("fn ").unwrap_or(&proto.name);
        let Some(stub) = self.lower.entry(name) else { return Ok(None) };
        // Probe availability before validating or encoding a rejected C entry.
        if unsafe { (self.dispatch)(std::ptr::null_mut(),stub.function.0,std::ptr::null(),std::ptr::null_mut(),0) } == 2 {
            return Ok(None);
        }
        if max_depth != 1000+usize::from(self.lifted) || args.iter().any(tier::tracked) {
            return Ok(None);
        }
        let m = &self.lower.module;
        if m.func(stub.function).param_types().iter().zip(args).any(|(t,v)| super::semantics::argument(m,*t,v)) {
            return Ok(None);
        }
        if stub.prepare(m, args).is_err() { return Ok(None); }
        let mut raw = Vec::new();
        for (t,v) in m.func(stub.function).param_types().iter().zip(args) {
            match native_values::write(m, *t, v.clone()) {
                Ok(v) => raw.extend(v),
                Err(_) => return Ok(None),
            }
        }
        let mut ids=vec![0; m.funcs.len()];
        for (k,e) in self.lower.entries.iter().enumerate() { ids[e.function.0 as usize]=k; }
        let mut host = hosts::HostState { runtime, module: m, hosts: &self.lower.hosts,
            fault: None, exit: None, events: Default::default(), hot: std::ptr::null_mut(),
            allow_nonfinite: false, entries: &self.lower.entries, entry_ids: &ids,
            prepared_entry: Some(stub.function.0) };
        let mut ctx = RtCtx::new(0, false, (&mut host as *mut hosts::HostState<'_>).cast());
        let ret = m.func(stub.function).ret;
        let mut out = vec![0; ret.map_or(0, |t| layout::slots(m,t).len()).max(1)];
        let status = unsafe { (self.dispatch)(&mut ctx, stub.function.0, raw.as_ptr(), out.as_mut_ptr(), depth.saturating_sub(1+usize::from(self.lifted)) as u32) };
        if status == 2 {
            let mut offset = 0;
            for t in m.func(stub.function).param_types() {
                let n = layout::slots(m,t).len();
                unsafe { release(m,t,&raw[offset..offset+n]); }
                offset += n;
            }
            return Ok(None);
        }
        if let Some(exit) = host.exit { return Ok(Some(Outcome::Exit(exit))); }
        if status == 0 {
            let value = ret.map_or(Value::None, |t| unsafe {
                let v = native_values::read(m,t,&out);
                release(m,t,&out);
                v
            });
            return Ok(Some(Outcome::Value(value)));
        }
        // Native frames abort; replay their bytecode for the exact source/locals diagnostic.
        // Recorded host events prevent output, RNG and files from being performed twice.
        let id = self.program.functions.iter().position(|f| f.name == proto.name && f.file == proto.file).unwrap() as u32;
        let mut vm = ptl_vm::Vm::new(self.program);
        vm.restore_globals(globals,live);
        vm.max_depth = max_depth.saturating_sub(depth-1);
        let mut replay = hosts::Replay { events: std::mem::take(&mut host.events), pure: Runtime::new(MemoryHost::default(),0) };
        match vm.call_entry(id,args,&mut replay) {
            Err(e) => Err(e),
            Ok(_) => Err(VmFault { fault: host.fault.unwrap_or_else(|| ptl_rt::Fault::new("I799","C AOT fault did not reproduce in bytecode")),
                file: proto.file.clone(), source: proto.source.clone(), span: proto.definition,
                stack: vec![], locals: vec![], left: None, right: None }),
        }
    }
}

pub(crate) fn prepare(hir: &Hir, source: &str, file: &str) -> Result<(Hir, Lowered), Diag> {
    let hir = tier::aot_module_function(hir,source,file).unwrap_or_else(|| hir.clone());
    let lower = tier::lower_safe(&hir).unwrap_or_else(|error| Lowered {
        module:i::Module::new(), entries:vec![], hosts:vec![], constants:Default::default(),
        fallback:vec![super::Fallback{binding:0,name:"<program>".into(),error}],
    });
    Ok((hir,lower))
}
fn run(source: &str, file: &str, dispatch: Option<Dispatch>, runtime: &mut dyn BuiltinContext) -> Result<i32, Diag> {
    let checked = crate::yukon::check_typed_program(source,file);
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) { return Err(d.clone()); }
    let (hir,lower) = prepare(&checked.hir,source,file)?;
    let program = crate::vm::yukon::compile_hir(&hir,source,file)?;
    let mut vm = ptl_vm::Vm::new(&program);
    let lifted=hir.program!=checked.hir.program;
    // The synthetic module frame is invisible to the language call-depth limit.
    vm.max_depth=1000+usize::from(lifted);
    if let Some(dispatch) = dispatch {
        vm.native = Some(Box::new(Executor { lower: &lower, program: &program, dispatch, lifted }));
    }
    vm.run(runtime).map_err(|mut e| {
        if hir.program != checked.hir.program {
            if e.stack.first().is_some_and(|f|f.symbol=="fn $p5_module") {
                for (slot,name) in program.globals.iter().enumerate() {
                    if name!="$p5_module"&&!e.locals.iter().any(|(n,_)|n==name) {
                        if let Some(v)=vm.global(slot){e.locals.push((name.clone(),ptl_rt::fmt::repr(v)));}
                    }
                }
                if let Ok(original)=crate::vm::yukon::compile_hir(&checked.hir,source,file) {
                    e.locals.sort_by_key(|(name,_)|original.globals.iter().position(|n|n==name).unwrap_or(usize::MAX));
                }
            }
            if let Some(k) = e.stack.iter().position(|f| f.symbol == "fn $p5_module") {
                e.stack[k].symbol = "<module>".into(); e.stack.truncate(k+1);
            }
        }
        crate::vm::yukon::diagnostic(e,source)
    })
}

#[no_mangle]
pub unsafe extern "C" fn ptl_aot_run(source: *const c_char, source_len: usize, file: *const c_char, dispatch: Dispatch,
    metadata: *const u8, metadata_len: usize, entry: u32) -> i32 {
    let trace = std::env::var_os("PTL_AOT_TRACE").is_some();
    let t0 = trace.then(std::time::Instant::now);
    let source_bytes = std::slice::from_raw_parts(source.cast::<u8>(), source_len);
    let file = CStr::from_ptr(file).to_str().unwrap();
    let seed = std::env::var("POTATO_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    // Populate sys.argv from process arguments (argv[0] = executable path, argv[1..] = user args).
    // --json is a native parity/debugging interface, matching potato run's detailed envelope.
    let raw_args: Vec<String> = std::env::args().collect();
    let json = raw_args.iter().skip(1).any(|s| s == "--json");
    let program_args: Vec<String> = if raw_args.is_empty() {
        vec![file.to_string()]
    } else if json {
        raw_args.iter().enumerate()
            .filter(|(i, s)| *i == 0 || s.as_str() != "--json")
            .map(|(_, s)| s.clone())
            .collect()
    } else {
        raw_args
    };
    ptl_rt::builtins::set_program_args(program_args);
    if json {
        use std::io::Read;
        let source = std::str::from_utf8(source_bytes).unwrap();
        let mut input = String::new(); std::io::stdin().read_to_string(&mut input).unwrap();
        let mut rt = Runtime::new(AotHost::new(Some(&input)),seed);
        let result = start(source_bytes,file,dispatch,metadata,metadata_len,entry,&mut rt,trace);
        let (exit,error) = match result { Ok(n) => (n,"null".into()), Err(d) => (1,d.to_json_detailed(&crate::error::SourceMap::single(file,source))) };
        println!("{{\"exit\":{exit},\"stdout\":{},\"error\":{error}}}",crate::error::json_str(&rt.host.memory.as_ref().unwrap().output));
        exit
    } else {
        let mut rt = Runtime::new(AotHost::new(None),seed);
        if let Some(t0) = t0 { eprintln!("aot: runtime ready {:?}",t0.elapsed()); }
        let result = match start(source_bytes,file,dispatch,metadata,metadata_len,entry,&mut rt,trace) { Ok(n) => n, Err(d) => { eprintln!("{}",d.one_line()); 1 } };
        if let Some(t0) = t0 { eprintln!("aot: program done {:?}",t0.elapsed()); }
        result
    }
}

mod metadata;
pub(crate) use metadata::encode as encode_metadata;

unsafe fn start(source_bytes: &[u8], file: &str, dispatch: Dispatch, metadata: *const u8,
    metadata_len: usize, entry: u32, runtime: &mut dyn BuiltinContext, trace: bool) -> Result<i32, Diag> {
    if metadata.is_null() || std::env::var_os("PTL_AOT_EAGER").is_some() {
        let source = std::str::from_utf8(source_bytes).unwrap();
        return run(source,file,Some(dispatch),runtime);
    }
    // Only layout/import descriptions are needed by native code. The checked HIR,
    // bytecode and source maps are built only if execution needs diagnostic replay.
    let t = trace.then(std::time::Instant::now);
    let lower = metadata::decode(std::slice::from_raw_parts(metadata,metadata_len));
    if let Some(t) = t { eprintln!("aot: metadata decoded {:?}",t.elapsed()); }
    let mut host = hosts::HostState { runtime, module: &lower.module, hosts: &lower.hosts,
        fault: None, exit: None, events: Default::default(), hot: std::ptr::null_mut(),
        allow_nonfinite: false, entries: &[], entry_ids: &[], prepared_entry: None };
    let mut ctx = RtCtx::new(0,false,(&mut host as *mut hosts::HostState<'_>).cast());
    let mut out = [0u64;1];
    let status = dispatch(&mut ctx,entry,std::ptr::null(),out.as_mut_ptr(),0);
    if let Some(exit) = host.exit { return Ok(exit); }
    if status == 0 { return Ok(0); }
    let source = std::str::from_utf8(source_bytes).unwrap();
    let mut replay = hosts::Replay { events: std::mem::take(&mut host.events),
        pure: Runtime::new(MemoryHost::default(),0) };
    run(source,file,None,&mut replay)
}
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_host(ctx: *mut RtCtx, id: u32, slots: *const u64) -> u64 { hosts::invoke(ctx,id,slots) }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_failed(ctx: *mut RtCtx) -> bool { (*ctx).failed() }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_guard(ctx: *mut RtCtx, id: u32, slots: *const u64) { hosts::guard(ctx,id,slots); }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_list_new(ctx: *mut RtCtx, ty: u32, n: i64) -> *mut abi::ListHdr {
    let state = &*((*ctx).user as *const hosts::HostState<'_>);
    let t = state.module.ty(i::TyRef(ty));
    let p = abi::list_alloc(native_values::info(state.module,t),n.max(0) as usize);
    if p.is_null() { (*ctx).raise("list allocation failed"); }
    p
}
/// Uninitialized scalar list allocator for callers that immediately overwrite every element.
/// Uses the exact same layout/alignment (16) and global allocator as `ptl_jit::abi::list_alloc`.
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_list_new_uninit(ctx: *mut RtCtx, ty: u32, n: i64) -> *mut abi::ListHdr {
    let state = &*((*ctx).user as *const hosts::HostState<'_>);
    let t = state.module.ty(i::TyRef(ty));
    let info = native_values::info(state.module, t);
    let len = n.max(0) as usize;
    if info.has_rc {
        let p = abi::list_alloc(info, len);
        if p.is_null() { (*ctx).raise("list allocation failed"); }
        return p;
    }
    let layout = len
        .checked_mul(info.size)
        .and_then(|b| b.checked_add(abi::LIST_DATA as usize))
        .filter(|&b| b <= abi::MAX_LIST_BYTES)
        .and_then(|b| std::alloc::Layout::from_size_align(b, 16).ok());
    let Some(layout) = layout else {
        (*ctx).raise("list allocation failed");
        return std::ptr::null_mut();
    };
    let raw = std::alloc::alloc(layout);
    if raw.is_null() {
        (*ctx).raise("list allocation failed");
        return std::ptr::null_mut();
    }
    let p = raw as *mut abi::ListHdr;
    (*p).rc = 1;
    (*p).len = len as i64;
    (*p).cap = len as i64;
    (*p).info = info;
    p
}
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_unique(ctx: *mut RtCtx, p: *mut abi::ListHdr, grow: bool) -> *mut abi::ListHdr {
    if grow { abi::rt_list_grow(ctx,p) } else if (*p).rc != 1 { abi::rt_list_unique(ctx,p) } else { p }
}
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_list_drop(p: *mut abi::ListHdr) { abi::list_release(p); }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_handle_retain(p: *const Value) { if !p.is_null() { Rc::increment_strong_count(p); } }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_handle_drop(p: *const Value) { if !p.is_null() { Rc::decrement_strong_count(p); } }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_tensor_drop(p: *mut abi::TensorDesc) { abi::tensor_release(p); }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_string(s: *const c_char, len: usize) -> *const Value {
    let text=std::str::from_utf8(std::slice::from_raw_parts(s.cast::<u8>(),len)).unwrap();
    Rc::into_raw(Rc::new(Value::str(text)))
}
#[no_mangle]
pub extern "C" fn ptl_aot_truediv(a: i64, b: i64) -> f64 {
    // Match the VM Number::true_div representation and rounding at this seam.
    (a as f64)/(b as f64)
}
#[no_mangle]
pub extern "C" fn ptl_aot_cmp(a: i64, b: f64) -> i32 {
    match num::cmp_int_float(a,b) { std::cmp::Ordering::Less => -1, std::cmp::Ordering::Equal => 0, std::cmp::Ordering::Greater => 1 }
}
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_pow(ctx: *mut RtCtx, a: f64, b: f64) -> f64 {
    match num::py_float_pow(a,b) { Ok(v) => v, Err(k) => { (*ctx).raise_kind(k,None); 0.0 } }
}

#[no_mangle]
pub extern "C" fn ptl_aot_hypot(a:f64,b:f64)->f64 { num::py_hypot(a,b) }
#[no_mangle]
pub unsafe extern "C" fn ptl_aot_float_special(ctx:*mut RtCtx,a:f64,b:f64,div:bool)->f64 {
    use ptl_rt::num::Number;
    let r=if div{Number::Float(a).floor_div(Number::Float(b))}else{Number::Float(a).modulo(Number::Float(b))};
    match r {Ok(n)=>n.as_float(),Err(e)=>{(*ctx).raise(e.code());0.0}}
}

#[path="../ffi/exports.rs"]
mod ffi_exports;
