//! Native library entry seam, included under jit::aot.
use super::*;
use ptl_rt::{ffi::{self as ffi_rt,CType,Signature},Fault};
use std::{cell::RefCell,collections::HashMap};
thread_local!{
    static LAYOUTS:RefCell<HashMap<usize,Rc<Lowered>>>=RefCell::new(HashMap::new());
    // The library owns one runtime per calling thread, so RNG and clocks persist across calls.
    static RUNTIMES:RefCell<HashMap<usize,Rc<RefCell<Runtime<SystemHost>>>>>=RefCell::new(HashMap::new());
}
fn abort(message:impl std::fmt::Display)->!{eprintln!("ptl C export failed: {message}");std::process::abort()}
/// A generated typed C entry supplies one slot per scalar/string, never VM execution.
#[no_mangle]
pub unsafe extern "C" fn ptl_ffi_export_invoke(signature:*const c_char,metadata:*const u8,len:usize,dispatch:Dispatch,id:u32,args:*const u64)->u64{
    let sig=unsafe{CStr::from_ptr(signature)}.to_str().unwrap_or_else(|e|abort(e));
    let sig=Signature::decode(sig).unwrap_or_else(|e|abort(e.msg));
    let lower=LAYOUTS.with(|c|c.borrow_mut().entry(metadata as usize).or_insert_with(||Rc::new(unsafe{super::metadata::decode(std::slice::from_raw_parts(metadata,len))})).clone());
    let mut raw=vec![];
    for(k,t)in sig.params.iter().enumerate(){let slot=unsafe{*args.add(k)};let value=unsafe{ffi_rt::result(*t,slot)}.unwrap_or_else(|e|abort(e.msg));raw.push(match t{CType::Str=>Rc::into_raw(Rc::new(value)) as u64,_=>slot});}
    let runtime=RUNTIMES.with(|c|c.borrow_mut().entry(metadata as usize)
        .or_insert_with(||Rc::new(RefCell::new(Runtime::new(SystemHost::default(),0)))).clone());
    let mut runtime=runtime.borrow_mut();
    let mut host=hosts::HostState{runtime:&mut *runtime,module:&lower.module,hosts:&lower.hosts,fault:None,exit:None,events:Default::default(),hot:std::ptr::null_mut(),allow_nonfinite:false,entries:&[],entry_ids:&[],prepared_entry:None};
    let mut ctx=RtCtx::new(0,false,(&mut host as *mut hosts::HostState<'_>).cast());
    let mut result=0u64;
    let status=unsafe{dispatch(&mut ctx,id,raw.as_ptr(),&mut result,0)};
    if status!=0||ctx.failed(){abort(host.fault.map(|e|format!("{}: {}",e.code,e.msg)).unwrap_or_else(||format!("checked native fault in export {}",sig.symbol)))}
    if host.exit.is_some(){abort("P913: exit inside an exported function")}
    if sig.ret==CType::Str {
        let p=result as *const Value;
        let value=unsafe{&*p};
        let Value::Str(s)=value else{abort("P912: export did not return str")};
        let text=ffi_rt::export_string(s.as_str()).unwrap_or_else(|e|abort(e.msg));
        unsafe{Rc::decrement_strong_count(p)};
        return text as u64;
    }
    // Export width annotations have the same checked conversion rules as imports.
    if sig.ret!=CType::Void {
        let value=match sig.ret{CType::F64=>Value::Float(f64::from_bits(result)),CType::Bool=>Value::Bool(result!=0),_=>Value::Int(result as i64)};
        let check=Signature{library:String::new(),symbol:String::new(),params:vec![sig.ret],ret:CType::Void};
        ffi_rt::prepare(&check.encode(),&[value]).unwrap_or_else(|e|abort(e.msg));
        if sig.ret==CType::F64&&!f64::from_bits(result).is_finite(){abort(Fault::new("P912","exported float must be finite").msg)}
    }
    result
}
