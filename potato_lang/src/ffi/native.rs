//! Foreign frame helpers and effect recording, included inside jit::hosts.
use super::*;
use ptl_rt::ffi::{self as rt, Frame, CType};
/// Native preparation and finish surround the direct call. No helper is visible to bytecode.
pub(super) unsafe fn invoke(ctx:*mut RtCtx,id:u32,slots:*const u64)->u64 {
    let state=unsafe{&mut *((*ctx).user.cast::<HostState<'_>>())};
    let h=&state.module.hosts[id as usize];let op=&state.hosts[id as usize].operation;
    let outcome=(||->RtResult<u64>{
        if let Some(t)=op.strip_prefix("ffi.check|") {
            let result=rt::check_integer(CType::parse(t).unwrap(),unsafe{*slots} as i64);
            if let Err(e)=&result{state.events.push_back(Event{name:"__ffi$call".into(),result:Err(e.clone()),receiver:None});}
            return result.map(|n|n as u64);
        }
        if let Some(t)=op.strip_prefix("ffi.return|") {
            let t=CType::parse(t).unwrap();
            let result=unsafe{rt::result(t,if t==CType::Void{0}else{*slots})};
            state.events.push_back(Event{name:"__ffi$call".into(),result:result.clone(),receiver:None});
            return result.and_then(|v|h.ret.map_or(Ok(0),|t|native_values::write(state.module,t,v).map(|v|v[0])));
        }
        if let Some(sig)=op.strip_prefix("ffi.prepare|"){
            let args=h.params.iter().enumerate().map(|(k,t)|unsafe{native_values::read(state.module,*t,std::slice::from_raw_parts(slots.add(k),1))}).collect::<Vec<_>>();
            let frame=rt::prepare(sig,&args);
            match frame{Ok(f)=>Ok(Box::into_raw(Box::new(f)) as u64),Err(e)=>{state.events.push_back(Event{name:"__ffi$call".into(),result:Err(e.clone()),receiver:None});Err(e)}}
        }else if let Some(k)=op.strip_prefix("ffi.arg|"){
            let frame=unsafe{&*(*slots as *const Frame)};
            Ok(frame.args[k.parse::<usize>().unwrap()])
        }else if op=="ffi.finish"{
            let frame=unsafe{Box::from_raw(*slots as *mut Frame)};
            let raw=if frame.signature.ret==CType::Void{0}else{unsafe{*slots.add(1)}};
            let result=unsafe{rt::result(frame.signature.ret,raw)};
            state.events.push_back(Event{name:"__ffi$call".into(),result:result.clone(),receiver:None});
            result.and_then(|v|h.ret.map_or(Ok(0),|t|native_values::write(state.module,t,v).map(|v|v[0])))
        }else{Err(Fault::new("I799","unknown native foreign helper"))}
    })();
    match outcome{Ok(v)=>v,Err(e)=>{unsafe{(*ctx).raise(e.msg.clone())};state.fault=Some(e);0}}
}
