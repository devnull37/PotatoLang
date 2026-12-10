//! W-FFI: Linux x86-64 SysV calls, explicit byte buffers, and boundary ownership.
//! No libffi: the assembly shim installs the ABI's integer, SSE and stack arguments.
use crate::{Fault, RtResult, Value};
use std::{collections::HashMap, ffi::{c_char, CStr, CString}, sync::{Mutex, OnceLock}};
#[cfg(all(target_os="linux",target_arch="x86_64"))]
use std::ffi::{c_int, c_void};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CType { I64, F64, Bool, I8, I16, I32, U8, U16, U32, U64, Usize, Ptr, Str, Void }
impl CType {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s { "int"|"i64"=>Self::I64,"float"|"f64"=>Self::F64,"bool"=>Self::Bool,
            "i8"=>Self::I8,"i16"=>Self::I16,"i32"=>Self::I32,"u8"=>Self::U8,"u16"=>Self::U16,
            "u32"=>Self::U32,"u64"=>Self::U64,"usize"=>Self::Usize,"ptr"=>Self::Ptr,
            "str"=>Self::Str,"None"=>Self::Void,_=>return None })
    }
    pub fn name(self) -> &'static str { match self {Self::I64=>"int",Self::F64=>"float",Self::Bool=>"bool",Self::I8=>"i8",Self::I16=>"i16",Self::I32=>"i32",Self::U8=>"u8",Self::U16=>"u16",Self::U32=>"u32",Self::U64=>"u64",Self::Usize=>"usize",Self::Ptr=>"ptr",Self::Str=>"str",Self::Void=>"None"} }
    pub fn c(self) -> &'static str { match self {Self::I64=>"int64_t",Self::F64=>"double",Self::Bool=>"bool",Self::I8=>"int8_t",Self::I16=>"int16_t",Self::I32=>"int32_t",Self::U8=>"uint8_t",Self::U16=>"uint16_t",Self::U32=>"uint32_t",Self::U64=>"uint64_t",Self::Usize=>"size_t",Self::Ptr=>"void*",Self::Str=>"const char*",Self::Void=>"void"} }
}
#[derive(Clone, Debug)]
pub struct Signature { pub library:String, pub symbol:String, pub params:Vec<CType>, pub ret:CType }
fn hex(s:&str)->String { s.as_bytes().iter().map(|b|format!("{b:02x}")).collect() }
fn unhex(s:&str)->Option<String> { if s.len()%2!=0{return None} let v=(0..s.len()).step_by(2).map(|k|u8::from_str_radix(s.get(k..k+2)?,16).ok()).collect::<Option<Vec<_>>>()?;String::from_utf8(v).ok() }
impl Signature {
    pub fn encode(&self)->String {format!("{}|{}|{}|{}",hex(&self.library),hex(&self.symbol),self.params.iter().map(|t|t.name()).collect::<Vec<_>>().join(","),self.ret.name())}
    pub fn decode(s:&str)->RtResult<Self> {
        let bad=||Fault::new("P910","invalid encoded C signature");
        let a=s.split('|').collect::<Vec<_>>();if a.len()!=4{return Err(bad())}
        let params=if a[2].is_empty(){vec![]}else{a[2].split(',').map(|s|CType::parse(s).filter(|t|*t!=CType::Void).ok_or_else(bad)).collect::<RtResult<Vec<_>>>()?};
        if params.len()>32{return Err(Fault::new("P910","C calls accept at most 32 arguments"))}
        Ok(Self{library:unhex(a[0]).ok_or_else(bad)?,symbol:unhex(a[1]).ok_or_else(bad)?,params,ret:CType::parse(a[3]).ok_or_else(bad)?})
    }
}
fn boundary(msg:impl Into<String>)->Fault {Fault::new("P912",msg)}
fn text(v:&Value)->RtResult<&str>{if let Value::Str(s)=v{Ok(s.as_str())}else{Err(boundary("expected str at C boundary"))}}
fn integer(v:&Value)->RtResult<i64>{if let Value::Int(n)=v{Ok(*n)}else{Err(boundary("expected int at C boundary"))}}
pub fn supported()->bool {cfg!(all(target_os="linux",target_arch="x86_64"))}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[link(name="dl")]
unsafe extern "C" {fn dlopen(s:*const c_char,flags:c_int)->*mut c_void;fn dlsym(h:*mut c_void,s:*const c_char)->*mut c_void;fn dlerror()->*const c_char;}
/// Symbols and library handles are kept for process lifetime, including compiled JIT pointers.
pub fn resolve(sig:&Signature)->RtResult<usize> {
    #[cfg(all(target_os="linux",target_arch="x86_64"))] {
        static SYMBOLS:OnceLock<Mutex<HashMap<(String,String),usize>>>=OnceLock::new();
        let mut cache=SYMBOLS.get_or_init(Default::default).lock().unwrap();
        let key=(sig.library.clone(),sig.symbol.clone());if let Some(p)=cache.get(&key){return Ok(*p)}
        let lib=match sig.library.as_str(){"c"=>"libc.so.6".into(),"m"=>"libm.so.6".into(),s if s.contains('/')||s.ends_with(".so")||s.contains(".so.")=>s.into(),s=>format!("lib{s}.so")};
        let lib=CString::new(lib).map_err(|_|boundary("library name contains NUL"))?;
        let sym=CString::new(sig.symbol.as_str()).map_err(|_|boundary("symbol contains NUL"))?;
        unsafe {
            dlerror();let h=dlopen(lib.as_ptr(),2);if h.is_null(){return Err(load_error(&sig.library,&sig.symbol))}
            dlerror();let p=dlsym(h,sym.as_ptr());if p.is_null(){return Err(load_error(&sig.library,&sig.symbol))}
            cache.insert(key,p as usize);Ok(p as usize)
        }
    }
    #[cfg(not(all(target_os="linux",target_arch="x86_64")))] {let _=sig;Err(Fault::new("P911","C ABI interop requires Linux x86-64 SysV"))}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
unsafe fn load_error(lib:&str,sym:&str)->Fault {let p=unsafe{dlerror()};let msg=if p.is_null(){"unknown loader error".into()}else{unsafe{CStr::from_ptr(p)}.to_string_lossy().into_owned()};Fault::new("P911",format!("cannot load C symbol {sym:?} from {lib:?}: {msg}"))}

/// Checked scalar conversion, also used by direct native lowering without a frame allocation.
pub fn check_integer(t:CType,n:i64)->RtResult<i64>{
    let (lo,hi)=match t{CType::I8=>(i8::MIN as i64,i8::MAX as i64),CType::I16=>(i16::MIN as i64,i16::MAX as i64),CType::I32=>(i32::MIN as i64,i32::MAX as i64),CType::U8=>(0,u8::MAX as i64),CType::U16=>(0,u16::MAX as i64),CType::U32=>(0,u32::MAX as i64),CType::U64|CType::Usize=>(0,i64::MAX),_=>(i64::MIN,i64::MAX)};
    if n<lo||n>hi{return Err(boundary(format!("{n} does not fit C {}",t.name())))}Ok(n)
}
pub struct Frame { pub signature:Signature, pub args:Vec<u64>, strings:Vec<CString> }
pub fn prepare(signature:&str,args:&[Value])->RtResult<Frame> {
    let sig=Signature::decode(signature)?;
    if args.len()!=sig.params.len(){return Err(boundary(format!("C {} expects {} arguments, got {}",sig.symbol,sig.params.len(),args.len())))}
    let mut frame=Frame{signature:sig,args:vec![],strings:vec![]};
    for (t,v) in frame.signature.params.iter().zip(args) {
        let raw=match t {
            CType::Str=>{let s=CString::new(text(v)?).map_err(|_|boundary("C input str contains an interior NUL"))?;let p=s.as_ptr() as u64;frame.strings.push(s);p},
            CType::F64=>{let n=match v{Value::Float(f)=>*f,Value::Int(n)=>*n as f64,_=>return Err(boundary("expected float at C boundary"))};if n.is_nan(){return Err(boundary("NaN cannot cross C boundary"))}n.to_bits()},
            CType::Bool=>if let Value::Bool(b)=v{*b as u64}else{return Err(boundary("expected bool at C boundary"))},
            CType::Void=>return Err(boundary("None is only a C return type")),
            _=>check_integer(*t,integer(v)?)? as u64

        };frame.args.push(raw);
    }
    Ok(frame)
}
/// Read a C return. C-owned strings are copied, never released by ptl.
/// # Safety
/// A `str` return must point to live NUL-terminated UTF-8 until the copy completes.
pub unsafe fn result(t:CType,raw:u64)->RtResult<Value> {
    Ok(match t {
        CType::Void=>Value::None,CType::I64|CType::Ptr=>Value::Int(raw as i64),
        CType::I8=>Value::Int(raw as i8 as i64),CType::I16=>Value::Int(raw as i16 as i64),CType::I32=>Value::Int(raw as i32 as i64),
        CType::U8=>Value::Int(raw as u8 as i64),CType::U16=>Value::Int(raw as u16 as i64),CType::U32=>Value::Int(raw as u32 as i64),
        CType::U64|CType::Usize=>Value::Int(i64::try_from(raw).map_err(|_|boundary("C unsigned return exceeds ptl int (i64)"))?),
        CType::Bool=>Value::Bool(raw as u8!=0),
        CType::F64=>{let f=f64::from_bits(raw);if !f.is_finite(){return Err(boundary("C float return must be finite"))}Value::Float(f)},
        CType::Str=>{if raw==0{return Err(boundary("C returned NULL for str; declare ptr for nullable strings"))}let s=unsafe{CStr::from_ptr(raw as *const c_char)}.to_str().map_err(|_|boundary("C string return is not UTF-8"))?;Value::str(s)},
    })
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
core::arch::global_asm!(r#"
.text
.global ptl_ffi_sysv_call
.type ptl_ffi_sysv_call,@function
ptl_ffi_sysv_call:
    push r12
    push r13
    push r14
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    sub rsp, 256
    mov rsi, r14
    mov rdi, rsp
    mov ecx, 32
    rep movsq
    movq xmm0, [r13+48]
    movq xmm1, [r13+56]
    movq xmm2, [r13+64]
    movq xmm3, [r13+72]
    movq xmm4, [r13+80]
    movq xmm5, [r13+88]
    movq xmm6, [r13+96]
    movq xmm7, [r13+104]
    mov rdi, [r13]
    mov rsi, [r13+8]
    mov rdx, [r13+16]
    mov rcx, [r13+24]
    mov r8, [r13+32]
    mov r9, [r13+40]
    xor eax, eax
    call r12
    mov [r13+112], rax
    movq [r13+120], xmm0
    add rsp, 256
    pop r14
    pop r13
    pop r12
    ret
.size ptl_ffi_sysv_call, .-ptl_ffi_sysv_call
.section .note.GNU-stack,"",@progbits
"#);
#[cfg(all(target_os="linux",target_arch="x86_64"))]
unsafe extern "C" {fn ptl_ffi_sysv_call(ptr:usize,regs:*mut u64,stack:*const u64);}
fn invoke(frame:&Frame)->RtResult<Value> {
    let ptr=resolve(&frame.signature)?;
    #[cfg(all(target_os="linux",target_arch="x86_64"))] {
        let mut regs=[0u64;16];let mut stack=[0u64;32];let(mut g,mut f,mut s)=(0,0,0);
        for(t,a)in frame.signature.params.iter().zip(&frame.args){if *t==CType::F64&&f<8{regs[6+f]=*a;f+=1}else if *t!=CType::F64&&g<6{regs[g]=*a;g+=1}else{stack[s]=*a;s+=1}}
        unsafe {ptl_ffi_sysv_call(ptr,regs.as_mut_ptr(),stack.as_ptr());result(frame.signature.ret,regs[if frame.signature.ret==CType::F64{15}else{14}])}
    }
    #[cfg(not(all(target_os="linux",target_arch="x86_64")))] {let _=(frame,ptr);unreachable!()}
}
// Buffers have an explicit lifetime, independent of the creating thread's runtime.
static BUFFERS:OnceLock<Mutex<HashMap<usize,Box<[u8]>>>>=OnceLock::new();
fn buffers()->&'static Mutex<HashMap<usize,Box<[u8]>>>{BUFFERS.get_or_init(Default::default)}
fn size(v:&Value)->RtResult<usize>{usize::try_from(integer(v)?).map_err(|_|boundary("buffer size/offset must be nonnegative"))}
pub fn handles(name:&str)->bool{matches!(name,"__ffi$call"|"ffi_buffer"|"ffi_read"|"ffi_write"|"ffi_free"|"ffi_string")}
pub fn call(name:&str,args:&[Value])->RtResult<Value> {
    let arity=match name{"__ffi$call"=>1..=33,"ffi_read"=>2..=2,"ffi_write"=>3..=3,_=>1..=1};
    if !arity.contains(&args.len()){return Err(boundary(format!("invalid argument count for {name}")))}
    match name {
        "__ffi$call"=>{let sig=args.first().ok_or_else(||boundary("missing C signature"))?;invoke(&prepare(text(sig)?,&args[1..])?)},
        "ffi_buffer"=>{let n=size(&args[0])?;if n==0{return Err(boundary("ffi_buffer size must be positive"))}let mut v=Vec::new();v.try_reserve_exact(n).map_err(|_|boundary("cannot allocate C buffer"))?;v.resize(n,0u8);let b=v.into_boxed_slice();let ptr=b.as_ptr() as usize;buffers().lock().unwrap().insert(ptr,b);Ok(Value::Int(ptr as i64))},
        "ffi_free"=>{let ptr=integer(&args[0])? as usize;if buffers().lock().unwrap().remove(&ptr).is_none(){return Err(boundary("ffi_free needs a live ptl-owned buffer"))}Ok(Value::None)},
        "ffi_read"=>{let p=integer(&args[0])? as usize;let n=size(&args[1])?;{let t=buffers().lock().unwrap();let b=t.get(&p).ok_or_else(||boundary("ffi_read needs a live ptl-owned buffer"))?;if n>b.len(){return Err(boundary("ffi_read exceeds buffer size"))}Ok(Value::list(b[..n].iter().map(|b|Value::Int(*b as i64)).collect()))}},
        "ffi_write"=>{let p=integer(&args[0])? as usize;let off=size(&args[1])?;let Value::List(values)=&args[2] else{return Err(boundary("ffi_write needs list[int]"))};let data=values.iter().map(|v|u8::try_from(integer(v)?).map_err(|_|boundary("buffer bytes must be 0..255"))).collect::<RtResult<Vec<_>>>()?;{let mut t=buffers().lock().unwrap();let b=t.get_mut(&p).ok_or_else(||boundary("ffi_write needs a live ptl-owned buffer"))?;let end=off.checked_add(data.len()).filter(|n|*n<=b.len()).ok_or_else(||boundary("ffi_write exceeds buffer size"))?;b[off..end].copy_from_slice(&data);Ok(Value::None)}},
        "ffi_string"=>{let ptr=integer(&args[0])? as u64;if ptr==0{Ok(Value::None)}else{unsafe{result(CType::Str,ptr)}}},
        _=>Err(boundary("unknown ffi helper")),
    }
}
// Keep the allocation length independently of the C string's current contents. A C caller
// may edit a returned char buffer (including its NUL) before releasing it on any thread.
static EXPORT_STRINGS:OnceLock<Mutex<HashMap<usize,Box<[u8]>>>>=OnceLock::new();
pub fn export_string(s:&str)->RtResult<*mut c_char>{
    let text=CString::new(s).map_err(|_|boundary("exported str contains interior NUL"))?;
    let mut bytes=text.into_bytes_with_nul().into_boxed_slice();let p=bytes.as_mut_ptr().cast::<c_char>();
    EXPORT_STRINGS.get_or_init(Default::default).lock().unwrap().insert(p as usize,bytes);Ok(p)
}
/// Export strings belong to the C caller, independently of any ptl runtime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ptl_ffi_string_free(p:*mut c_char){
    if p.is_null(){return}
    if EXPORT_STRINGS.get_or_init(Default::default).lock().unwrap().remove(&(p as usize)).is_none(){
        eprintln!("P912: ptl_ffi_string_free needs a live exported string");std::process::abort();
    }
}
