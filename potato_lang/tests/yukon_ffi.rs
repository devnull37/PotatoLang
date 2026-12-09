//! W-FFI end-to-end C ABI parity, native coverage and C consumers.
#![cfg(all(target_os="linux",target_arch="x86_64"))]
use std::{path::{Path,PathBuf},process::{Command,Output}};
use potatolang::yukon::check_typed_program;
fn scratch(name:&str)->PathBuf{
    let root=std::env::var_os("POTATO_TEST_SCRATCH").map(PathBuf::from)
        .or_else(||std::env::var_os("CARGO_TARGET_DIR").map(|p|PathBuf::from(p).join("ffi-scratch")))
        .unwrap_or_else(||PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ffi-scratch"));
    let dir=root.join(format!("{name}-{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();dir
}
fn success(o:Output)->String{assert!(o.status.success(),"status {:?}\nstdout {}\nstderr {}",o.status,String::from_utf8_lossy(&o.stdout),String::from_utf8_lossy(&o.stderr));String::from_utf8(o.stdout).unwrap()}
fn runtime()->PathBuf{
    let root=std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    std::fs::read_dir(root).unwrap().flatten().map(|e|e.path()).filter(|p|p.file_name().is_some_and(|n|n.to_string_lossy().starts_with("libpotatolang-")&&n.to_string_lossy().ends_with(".a"))).max_by_key(|p|std::fs::metadata(p).unwrap().modified().unwrap()).unwrap()
}
fn potato()->Command{let mut c=Command::new(env!("CARGO_BIN_EXE_potato"));c.env("TMPDIR",scratch("compiler-temporaries")).env("PTL_TIER_AFTER","0,0").env("PTL_JIT_THREADS","0").env("PTL_JIT_CACHE","0");c}
fn library(dir:&Path)->PathBuf{
    let source=dir.join("fixture.c");let so=dir.join("libfixture.so");
    std::fs::write(&source,r#"
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>
#include <stdio.h>
int32_t neg(int32_t x) { return -x; }
int64_t add(int64_t x, int64_t y) { return x + y; }
double mixed(int32_t x, double y, uint8_t z, double w) { return x+y+z+w; }
double sqrt(double x) { return x+100; }
const char *echo(const char *s) { return s; }
const char *greet(void) { return "hello Yukon"; }
void fill(void *p, size_t n, uint8_t value) { memset(p,value,n); }
bool flip(bool x) { return !x; }
uint64_t too_large(void) { return UINT64_MAX; }
double nan_result(void) { volatile double z=0; return z/z; }
int64_t ints(int64_t a,int64_t b,int64_t c,int64_t d,int64_t e,int64_t f,int64_t g,int64_t h) { return a+b+c+d+e+f+g+h; }
double doubles(double a,double b,double c,double d,double e,double f,double g,double h,double i,double j) { return a+b+c+d+e+f+g+h+i+j; }
int tick(void) { static int count=0; puts("C tick"); fflush(stdout); return ++count; }
"#).unwrap();
    // This gcc subprocess is inside the enclosing slot-wrapped cargo-test batch.
    success(Command::new("gcc").env("TMPDIR",dir).args(["-shared","-fPIC","-O3"]).arg(&source).arg("-o").arg(&so).output().unwrap());so
}
fn decl(lib:&Path,name:&str,params:&str,ret:&str,symbol:&str)->String{format!("extern {:?} fn {name}({params}) -> {ret} = {symbol:?}\nend\n",lib.to_str().unwrap())}
fn parity(source:&str,want:&str,name:&str){
    let checked=check_typed_program(source,"ffi.ptl");assert!(checked.ok(),"{:#?}",checked.diags);
    let dir=scratch(name);let file=dir.join("source.ptl");std::fs::write(&file,source).unwrap();
    for tier in ["interp","vm"]{assert_eq!(success(potato().arg("run").arg(&file).args(["--tier",tier]).output().unwrap()),want,"tier {tier}");}
    #[cfg(feature="jit")] {
        let jit=potato().env("PTL_JIT_STATS","1").arg("run").arg(&file).args(["--tier","jit"]).output().unwrap();
        let stats=String::from_utf8_lossy(&jit.stderr).into_owned();
        assert_eq!(success(jit),want,"JIT");
        assert!(stats.contains("native_calls:")&&!stats.contains("native_calls: 0,"),"FFI did not execute native JIT code: {stats}");
        let emitted=potatolang::backends::c::emit(source,"ffi.ptl").unwrap();
        for s in &checked.hir.program.body{if let potatolang::yukon::ast::StmtKind::Fn{name,..}=&s.kind{if potatolang::ffi::declared(s).is_some(){assert!(emitted.native.contains(name),"foreign {name} fell back: {:?}",emitted.fallback);}}}
        assert!(emitted.code.contains("PTL_FFI_SIGNATURE:"));
        let bin=dir.join("program");success(potato().env("PTL_AOT_RUNTIME",runtime()).arg("bake").arg(&file).args(["--to","exe","-o"]).arg(&bin).output().unwrap());
        assert_eq!(success(Command::new(&bin).output().unwrap()),want,"AOT");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn libc_and_libm_on_every_engine(){
    let source="extern \"c\" fn c_strlen(s: str) -> usize = \"strlen\"\nend\nextern \"c\" fn c_abs(x: i32) -> i32 = \"abs\"\nend\nextern \"c\" fn c_getenv(s: str) -> str = \"getenv\"\nend\nextern \"m\" fn c_sqrt(x: float) -> float = \"sqrt\"\nend\nextern \"m\" fn c_pow(x: float, y: float) -> float = \"pow\"\nend\nprint(c_strlen(\"Yukon🥔\"), c_abs(-42), len(c_getenv(\"PATH\")) > 0, c_sqrt(9.0), c_pow(2.0, 10.0))\n";
    parity(source,"9 42 True 3.0 1024.0\n","system");
}
#[test]
fn custom_c_strings_buffers_widths_and_stack_arguments(){
    let dir=scratch("custom");let lib=library(&dir);
    let mut s=decl(&lib,"negative","x: i32","i32","neg");
    for(n,p,r,y)in [("addition","x: int, y: int","int","add"),("mixed","x: i32, y: float, z: u8, w: float","float","mixed"),("echo","s: str","str","echo"),("greet","","str","greet"),("fill","p: ptr, n: usize, value: u8","None","fill"),("flip","x: bool","bool","flip"),("ints","a: int, b: int, c: int, d: int, e: int, f: int, g: int, h: int","int","ints"),("doubles","a: float, b: float, c: float, d: float, e: float, f: float, g: float, h: float, i: float, j: float","float","doubles")]{s+=&decl(&lib,n,p,r,y)}
    s+=&decl(&lib,"library_sqrt","x: float","float","sqrt");
    s+="print(negative(7), addition(20, 22), mixed(-2, 0.5, 4, 1.5), flip(True), library_sqrt(5.0))\nprint(echo(\"UTF-8 🥔\"), greet())\nlet p = ffi_buffer(4)\nffi_write(p, 0, [1, 2, 3, 4])\nprint(ffi_read(p, 4))\nfill(p, 3, 65)\nprint(ffi_read(p, 4))\nffi_free(p)\nprint(ints(1, 2, 3, 4, 5, 6, 7, 8), doubles(1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0))\n";
    parity(&s,"-7 42 4.0 False 105.0\nUTF-8 🥔 hello Yukon\n[1, 2, 3, 4]\n[65, 65, 65, 4]\n36 55.0\n","custom-parity");std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn diagnostics_and_formatter_preserve_the_surface(){
    for source in ["extern \"c\" fn f(x) -> int = \"abs\"\nend\n","extern \"c\" fn f(x: list[int]) -> int = \"abs\"\nend\n","extern \"c\" fn f(x: int) = \"abs\"\nend\n","extern \"c\" fn f(x: int = 1) -> int = \"abs\"\nend\n","export fn f(x) -> int\n    return x\nend\n"]{let c=check_typed_program(source,"ffi.ptl");assert!(c.diags.iter().any(|d|d.code=="P910"),"{source}\n{:?}",c.diags);}
    let source="extern \"c\" fn c_abs(x: i32) -> i32 = \"abs\"\nend\n\nexport fn ptl_add(a: int, b: int) -> int\n    return a + b\nend\n";
    let dir=scratch("format");let file=dir.join("source.ptl");std::fs::write(&file,source).unwrap();let formatted=success(potato().arg("fmt").arg(&file).arg("--stdout").output().unwrap());assert_eq!(formatted,source);std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn missing_symbols_and_invalid_values_are_clear_faults(){
    use ptl_rt::{ffi,Value};
    let sig=ffi::Signature{library:"c".into(),symbol:"ptl_missing_symbol_for_test".into(),params:vec![],ret:ffi::CType::I64};
    assert_eq!(ffi::call("__ffi$call",&[Value::str(&sig.encode())]).unwrap_err().code,"P911");
    let sig=ffi::Signature{symbol:"abs".into(),params:vec![ffi::CType::I32],..sig};
    assert_eq!(ffi::call("__ffi$call",&[Value::str(&sig.encode()),Value::Int(1i64<<40)]).unwrap_err().code,"P912");
    assert_eq!(ffi::call("ffi_free",&[Value::Int(0)]).unwrap_err().code,"P912");
    let sig=ffi::Signature{symbol:"strlen".into(),params:vec![ffi::CType::Str],ret:ffi::CType::Usize,..sig};
    assert_eq!(ffi::call("__ffi$call",&[Value::str(&sig.encode()),Value::str("a\0b")]).unwrap_err().code,"P912");
    assert_eq!(ffi::call("ffi_string",&[Value::Int(0)]).unwrap(),Value::None);
}
#[cfg(feature="jit")]
#[test]
fn c_program_calls_exported_ptl_and_owns_returned_strings(){
    let dir=scratch("exports");let file=dir.join("export.ptl");let lib=dir.join("libyukon.a");
    let source="export fn ptl_add(a: int, b: int) -> int\n    return a + b\nend\nexport fn ptl_scale(x: float, y: float) -> float\n    return x * y\nend\nexport fn ptl_flip(x: bool) -> bool\n    return not x\nend\nexport fn ptl_greet(s: str) -> str\n    return \"hello \" + s\nend\nexport fn ptl_random() -> float\n    return random.random()\nend\nprint(\"TOP LEVEL MUST NOT RUN\")\n";
    std::fs::write(&file,source).unwrap();success(potato().env("PTL_AOT_RUNTIME",runtime()).arg("bake").arg(&file).args(["--to","lib","-o"]).arg(&lib).output().unwrap());
    let header=std::fs::read_to_string(lib.with_extension("h")).unwrap();assert!(header.contains("extern \"C\""));assert!(header.contains("int64_t ptl_add"));
    let c=dir.join("caller.c");let binary=dir.join("caller");std::fs::write(&c,r#"
#include "libyukon.h"
#include <stdio.h>
int main(void) { printf("%lld %.1f %d\n", (long long)ptl_add(20,22), ptl_scale(2.5,4), ptl_flip(true));
char *s=ptl_greet("C"); puts(s); s[1]=0; ptl_ffi_string_free(s); if(ptl_random()==ptl_random()) return 2; return 0; }
"#).unwrap();
    success(Command::new("gcc").env("TMPDIR",&dir).arg(&c).arg(&lib).args(["-lm","-ldl","-lpthread","-o"]).arg(&binary).output().unwrap());assert_eq!(success(Command::new(binary).output().unwrap()),"42 10.0 0\nhello C\n");
    if Command::new("g++").arg("--version").output().is_ok(){
        let cpp=dir.join("cpp-caller");success(Command::new("g++").env("TMPDIR",&dir).arg(&c).arg(&lib).args(["-lm","-ldl","-lpthread","-o"]).arg(&cpp).output().unwrap());assert_eq!(success(Command::new(cpp).output().unwrap()),"42 10.0 0\nhello C\n");
    }
    let rust=dir.join("caller.rs");let rust_binary=dir.join("rust-caller");
    std::fs::write(&rust,r#"
use std::ffi::{c_char,CStr};
unsafe extern "C" { fn ptl_add(a:i64,b:i64)->i64; fn ptl_greet(s:*const c_char)->*mut c_char; fn ptl_ffi_string_free(s:*mut c_char); }
fn main(){unsafe{println!("{}",ptl_add(20,22));let p=ptl_greet(c"Rust".as_ptr());println!("{}",CStr::from_ptr(p).to_str().unwrap());ptl_ffi_string_free(p);}}
"#).unwrap();
    success(Command::new("/root/.cargo/bin/rustc").env("TMPDIR",&dir).arg("--edition=2021").arg(&rust).arg("-L").arg(format!("native={}",dir.display())).args(["-l","static=yukon","-l","m","-l","dl","-l","pthread","-o"]).arg(&rust_binary).output().unwrap());assert_eq!(success(Command::new(rust_binary).output().unwrap()),"42\nhello Rust\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn foreign_faults_and_replay_do_not_repeat_c_effects(){
    let dir=scratch("faults");let lib=library(&dir);
    let sources=[
        (decl(&lib,"large","","u64","too_large")+"print(large())\n","P912"),
        (decl(&lib,"nan_value","","float","nan_result")+"print(nan_value())\n","P912"),
        (decl(&lib,"fill","p: ptr, n: usize, v: u8","None","fill")+"let p = ffi_buffer(1)\nfill(p, 1, 256)\n","P912"),
        (decl(&lib,"tick","","i32","tick")+"fn work(n: int) -> int\n    print(tick())\n    return 9223372036854775807 + n\nend\nprint(work(1))\n","R202"),
    ];
    for(k,(source,code))in sources.iter().enumerate(){let file=dir.join(format!("fault{k}.ptl"));std::fs::write(&file,source).unwrap();
        let mut tiers=vec!["interp","vm"];if cfg!(feature="jit"){tiers.push("jit")}
        for tier in tiers{let o=potato().arg("run").arg(&file).args(["--tier",tier]).output().unwrap();assert!(!o.status.success());let text=format!("{}{}",String::from_utf8_lossy(&o.stdout),String::from_utf8_lossy(&o.stderr));assert!(text.contains(code),"{tier}: {text}");if *code=="R202"{assert_eq!(text.matches("C tick").count(),1,"{tier}: {text}");}}
        #[cfg(feature="jit")]{let binary=dir.join(format!("fault{k}"));success(potato().env("PTL_AOT_RUNTIME",runtime()).arg("bake").arg(&file).args(["--to","exe","-o"]).arg(&binary).output().unwrap());let o=Command::new(&binary).output().unwrap();assert!(!o.status.success());let text=format!("{}{}",String::from_utf8_lossy(&o.stdout),String::from_utf8_lossy(&o.stderr));assert!(text.contains(code),"AOT: {text}");if *code=="R202"{assert_eq!(text.matches("C tick").count(),1,"AOT: {text}");}}
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature="jit")]
#[test]
fn exports_reject_vm_only_state_instead_of_silent_fallback(){
    let dir=scratch("export-limit");let file=dir.join("source.ptl");let lib=dir.join("bad.a");
    std::fs::write(&file,"var state = 1\nexport fn ptl_state() -> int\n    return state\nend\n").unwrap();
    let o=potato().arg("bake").arg(&file).args(["--to","lib","-o"]).arg(&lib).output().unwrap();assert!(!o.status.success());assert!(String::from_utf8_lossy(&o.stderr).contains("P913"));assert!(!lib.exists());std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn explicit_buffers_outlive_the_creating_thread(){
    use ptl_rt::{ffi,Value};
    let pointer=std::thread::spawn(||{let p=ffi::call("ffi_buffer",&[Value::Int(3)]).unwrap();ffi::call("ffi_write",&[p.clone(),Value::Int(0),Value::list(vec![Value::Int(4),Value::Int(5),Value::Int(6)])]).unwrap();let Value::Int(p)=p else{unreachable!()};p}).join().unwrap();
    let p=Value::Int(pointer);assert_eq!(ffi::call("ffi_read",&[p.clone(),Value::Int(3)]).unwrap(),Value::list(vec![Value::Int(4),Value::Int(5),Value::Int(6)]));ffi::call("ffi_free",&[p]).unwrap();
}
#[test]
fn source_names_do_not_shadow_the_compiler_foreign_bridge(){
    let source="fn __ffi_call(signature: str, x: int) -> int\n    return 99\nend\nextern \"c\" fn c_abs(x: i32) -> i32 = \"abs\"\nend\nprint(c_abs(-1))\n";
    parity(source,"1\n","private-name");
}
