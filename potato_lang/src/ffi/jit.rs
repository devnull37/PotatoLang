//! Register native C symbols. The JIT emits their C ABI with no runtime-context parameter.
use ptl_jit::{ir::HostImport,Jit};
use ptl_rt::ffi::{resolve,Signature};
pub fn configure(jit:&mut Jit,h:&HostImport)->Result<bool,String>{
    let Some(rest)=h.name.strip_prefix("ptl_rt::ffi.direct|") else{return Ok(false)};
    let (encoded,_)=rest.split_once('(').ok_or("invalid native C import")?;
    let sig=Signature::decode(encoded).map_err(|e|e.msg)?;
    let ptr=resolve(&sig).map_err(|e|e.msg)?;
    // The ffi.direct marker instructs the JIT to omit its ordinary host context argument.
    unsafe{jit.register_host(&h.name,&h.params,h.ret,ptr as *const u8);}
    Ok(true)
}
