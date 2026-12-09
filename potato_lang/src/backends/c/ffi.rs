//! W-FFI direct C prototypes, library links, and static-library/header generation.
use super::*;
use ptl_rt::ffi::{CType,Signature};
fn signature(op:&str)->Option<Signature>{Signature::decode(op.strip_prefix("ffi.direct|")?).ok()}
pub(super) fn prototypes(lower:&Lowered)->String{
    let mut seen=HashMap::new();let mut out=String::new();
    for h in &lower.hosts{if let Some(sig)=signature(&h.operation){
        if seen.insert(sig.symbol.clone(),sig.encode()).is_none(){writeln!(out,"/* PTL_FFI_SIGNATURE:{} */",sig.encode()).unwrap();writeln!(out,"extern {} __ptl_ffi_c_{}({}) __asm__({});",sig.ret.c(),sig.symbol,if sig.params.is_empty(){"void".into()}else{sig.params.iter().map(|t|t.c()).collect::<Vec<_>>().join(",")},quote(&sig.symbol)).unwrap();}
    }}out
}
impl Gen<'_>{
    pub(super) fn foreign(&mut self,sig:Signature,args:&[Expr])->Result<String,String>{
        let mut pre=String::new();let mut names=vec![];
        for(e,t)in args.iter().zip(&sig.params){let v=self.fresh();write!(pre,"{} {v}={};",ty(self.t(e)?),self.expr(e)?).unwrap();names.push(format!("({}){}",t.c(),if matches!(t,CType::Ptr|CType::Str){format!("(uintptr_t){v}")}else{v}));}
        pre.push_str(&self.lazy_scan());pre.push_str(&self.barrier());
        let call=format!("__ptl_ffi_c_{}({})",sig.symbol,names.join(","));
        let result=match sig.ret{CType::Void=>format!("{call};(void)0"),CType::F64|CType::Bool=>call,CType::Ptr|CType::Str=>format!("(int64_t)(uintptr_t){call}"),_=>format!("(int64_t){call}")};
        Ok(format!("({{{pre}{result};}})"))
    }
}
pub(super) fn direct(op:&str)->Option<Signature>{signature(op)}
/// Generated link metadata is source text, not a shell command.
pub(super) fn link_args(source:&str)->Result<Vec<String>,String>{
    let mut signatures=source.lines().filter_map(|line|line.strip_prefix("/* PTL_FFI_SIGNATURE:").and_then(|s|s.strip_suffix(" */")).and_then(|s|Signature::decode(s).ok())).collect::<Vec<_>>();
    if signatures.is_empty()&&!source.starts_with("/* Yukon") {
        let checked=crate::yukon::check_typed_program(source,"<ffi-link>");
        if let Some(d)=checked.diags.iter().find(|d|d.is_error()){return Err(d.one_line())}
        for s in &checked.hir.program.body{if let crate::yukon::ast::StmtKind::Fn{body,..}=&s.kind{
            for s in body{if let crate::yukon::ast::StmtKind::Return(Some(crate::yukon::ast::Expr{kind:crate::yukon::ast::ExprKind::Call{func,args,..},..}))=&s.kind{
                if matches!(&func.kind,crate::yukon::ast::ExprKind::Name(n) if n=="__ffi$call"){if let Some(sig)=crate::ffi::foreign_call(args){signatures.push(sig)}}
            }}
        }}
    }
    let mut libraries=HashSet::new();let mut args=vec![];
    for sig in signatures{if libraries.insert(sig.library.clone()){
        if sig.library.contains('/'){args.push(sig.library)}
        else if sig.library.ends_with(".so")||sig.library.contains(".so."){args.push(format!("-l:{}",sig.library))}
        else{if sig.library.starts_with('-')||!sig.library.bytes().all(|b|b.is_ascii_alphanumeric()||b"_+.-".contains(&b)){return Err("P910: invalid bare C library name".into())}args.push(format!("-l{}",sig.library));}
    }}Ok(args)
}
pub(super) fn library_cli(args:&[String])->Option<i32>{
    if args.first().map(String::as_str)!=Some("bake")||!args.windows(2).any(|w|w[0]=="--to"&&w[1]=="lib"){return None}
    let(mut file,mut output)=(None,None);let mut i=1;
    while i<args.len(){match args[i].as_str(){"--to"=>i+=1,"-o"|"--out"=>{i+=1;output=args.get(i).cloned()},"--no-color"|"--json"=>(),s if !s.starts_with('-')&&file.is_none()=>file=Some(s.to_owned()),s=>{eprintln!("bake --to lib: unknown option {s}");return Some(2)}}i+=1}
    let result=(||->Result<(),String>{let file=file.ok_or("bake --to lib needs a source file")?;let out=output.map(PathBuf::from).unwrap_or_else(||Path::new(&file).with_extension("a"));if out.extension().and_then(|s|s.to_str())!=Some("a"){return Err("P913: --to lib currently produces a static .a library".into())}let source=std::fs::read_to_string(&file).map_err(|e|e.to_string())?;library(&source,&file,&out)})();Some(match result{Ok(())=>0,Err(e)=>{eprintln!("{e}");1}})
}
fn command(cmd:&mut Command)->Result<(),String>{let o=cmd.output().map_err(|e|e.to_string())?;if o.status.success(){Ok(())}else{Err(String::from_utf8_lossy(&o.stderr).into_owned())}}
fn archive()->Result<PathBuf,String>{
    if let Some(p)=std::env::var_os("PTL_AOT_RUNTIME"){return Ok(p.into())}
    let exe=std::env::current_exe().map_err(|e|e.to_string())?;let dir=exe.parent().unwrap();
    [dir.to_path_buf(),dir.join("deps"),dir.parent().unwrap_or(dir).to_path_buf()].into_iter().flat_map(|p|std::fs::read_dir(p).into_iter().flatten().flatten()).map(|e|e.path()).filter(|p|p.file_name().is_some_and(|n|n=="libpotatolang.a"||(n.to_string_lossy().starts_with("libpotatolang-")&&n.to_string_lossy().ends_with(".a")))).max_by_key(|p|std::fs::metadata(p).and_then(|m|m.modified()).ok()).ok_or("P913: runtime archive unavailable; build potato with --lib --bin potato or set PTL_AOT_RUNTIME".into())
}
fn library(source:&str,file:&str,out:&Path)->Result<(),String>{
    let checked=crate::yukon::check_typed_program(source,file);
    if let Some(d)=checked.diags.iter().find(|d|d.is_error()){return Err(d.one_line())}
    let exports=checked.hir.program.body.iter().filter_map(crate::ffi::exported).collect::<Vec<_>>();
    if exports.is_empty(){return Err("P913: --to lib needs at least one export fn".into())}
    let mut emitted=super::emit(source,file).map_err(|d|d.one_line())?;
    let (_,lower)=aot::prepare(&checked.hir,source,file).map_err(|d|d.one_line())?;
    let end=emitted.code.rfind("\nint main(void)").ok_or("P913: missing native dispatch")?;emitted.code.truncate(end);
    let data=aot::encode_metadata(&lower);
    writeln!(emitted.code,"\nstatic const unsigned char ffi_metadata[] = {};\nextern uint64_t ptl_ffi_export_invoke(const char*,const unsigned char*,size_t,int(*)(void*,uint32_t,const uint64_t*,uint64_t*,uint32_t),uint32_t,const uint64_t*);",bytes(&data)).unwrap();
    let mut header=String::from("/* Generated by potato bake --to lib. Top-level ptl statements do not run.\n * Faults abort; str results are owned and released with ptl_ffi_string_free.\n * Link this archive and the libraries listed below. */\n#pragma once\n#include <stdint.h>\n#include <stdbool.h>\n#include <stddef.h>\n#ifdef __cplusplus\nextern \"C\" {\n#endif\nvoid ptl_ffi_string_free(char*);\n");
    for sig in exports{
        if !emitted.native.contains(&sig.symbol){return Err(format!("P913: export {} is not fully native",sig.symbol))}
        let entry=lower.entry(&sig.symbol).ok_or("P913: exported entry missing")?;
        let mut params=vec![];let mut values=vec![];
        for(k,t)in sig.params.iter().enumerate(){params.push(format!("{} a{k}",t.c()));values.push(if *t==CType::F64{format!("bits(a{k})")}else if matches!(t,CType::Str|CType::Ptr){format!("(uint64_t)(uintptr_t)a{k}")}else{format!("(uint64_t)a{k}")});}
        let params=if params.is_empty(){"void".into()}else{params.join(",")};
        let ret=if sig.ret==CType::Str{"char*"}else{sig.ret.c()};
        writeln!(header,"{ret} {}({params});",sig.symbol).unwrap();
        let invoke=format!("ptl_ffi_export_invoke({},ffi_metadata,sizeof(ffi_metadata)-1,dispatch,{},(uint64_t[]){{{}}})",quote(&sig.encode()),entry.function.0,values.join(","));
        let body=match sig.ret{CType::Void=>format!("{invoke};"),CType::F64=>format!("return number({invoke});"),CType::Str|CType::Ptr=>format!("return ({ret})(uintptr_t){invoke};"),_=>format!("return ({ret}){invoke};")};
        writeln!(emitted.code,"{ret} {}({params}){{{body}}}",sig.symbol).unwrap();
    }
    let links=link_args(source)?;writeln!(header,"/* Link dependencies BEFORE this archive: -Wl,--no-as-needed {} -Wl,--as-needed; then this archive, -lm -ldl -lpthread. */\n#ifdef __cplusplus\n}}\n#endif",links.join(" ")).unwrap();
    let c=out.with_extension("c");let object=out.with_extension("o");let h=out.with_extension("h");
    if [out,&c,&h,&object].iter().any(|p|*p==Path::new(file)){return Err("output would overwrite ptl source".into())}
    std::fs::write(&c,emitted.code).map_err(|e|e.to_string())?;
    command(Command::new("gcc").args(["-std=gnu11","-O3","-fPIC","-ffp-contract=off","-fno-fast-math","-c"]).arg(&c).arg("-o").arg(&object))?;
    // GNU ar MRI composes the generated entry object and the runtime into one static archive.
    let runtime=archive()?.canonicalize().map_err(|e|e.to_string())?;
    if [out,&object,&runtime].iter().any(|p|p.to_string_lossy().contains(['\n','\r','"'])){return Err("P913: unsupported archive path".into())}
    use std::io::Write as IoWrite;
    let mut child=Command::new("ar").arg("-M").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e|e.to_string())?;
    let script=format!("CREATE \"{}\"\nADDMOD \"{}\"\nADDLIB \"{}\"\nSAVE\nEND\n",out.display(),object.display(),runtime.display());
    child.stdin.take().unwrap().write_all(script.as_bytes()).map_err(|e|e.to_string())?;
    let result=child.wait_with_output().map_err(|e|e.to_string())?;if !result.status.success(){return Err(String::from_utf8_lossy(&result.stderr).into_owned())}
    std::fs::write(h,header).map_err(|e|e.to_string())?;let _=std::fs::remove_file(object);Ok(())
}
