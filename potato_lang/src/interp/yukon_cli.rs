//! CLI adapter for the R3 interpreter. The VM's independent adapter owns `--tier vm`.
use super::yukon::{Interpreter, Options};
use crate::error::{envelope::{Run,Usage}, render::Format};
use ptl_rt::{builtins::host::{Host,MemoryHost,SystemHost}, RtResult};
use std::{io::Write,time::Instant};

struct CliHost {
    system: SystemHost,
    input: Option<MemoryHost>,
    output: Option<String>,
    no_sleep: bool,
}
impl Host for CliHost {
    fn write(&mut self,s:&str)->RtResult<()> {
        if let Some(out)=&mut self.output {out.push_str(s);Ok(())}else{self.system.write(s)}
    }
    fn read_line(&mut self)->RtResult<Option<String>> {match &mut self.input {Some(h)=>h.read_line(),None=>self.system.read_line()}}
    fn read_all(&mut self)->RtResult<String> {match &mut self.input {Some(h)=>h.read_all(),None=>self.system.read_all()}}
    fn time(&mut self)->RtResult<f64> {self.system.time()}
    fn perf_counter(&mut self)->RtResult<f64> {self.system.perf_counter()}
    fn sleep(&mut self,seconds:f64)->RtResult<()> {
        if self.no_sleep {
            std::time::Duration::try_from_secs_f64(seconds)
                .map_err(|_|ptl_rt::Fault::out_of_range("sleep length must be finite and nonnegative"))?;
            Ok(())
        }else{self.system.sleep(seconds)}
    }
}

/// Return `None` for commands owned by another work package or legacy execution paths.
pub fn dispatch(args:&[String])->Option<i32> {
    if args.first().map(String::as_str)!=Some("run") {return None;}
    let tier=args.windows(2).find(|w|w[0]=="--tier").map(|w|w[1].as_str())
        .or_else(||args.iter().find_map(|s|s.strip_prefix("--tier=")));
    if tier!=Some("interp") {return None;}
    let json=args.iter().any(|a|a=="--json");
    let usage=|msg:&str| {let u=Usage::new(msg,"potato run FILE --tier interp [--json] [--seed N] [--input TEXT]");if json{println!("{}",u.to_json());}else{eprintln!("{}",u.to_text());}2};
    let mut file=None;
    let mut input=None;
    let mut options=Options::default();
    let mut format=Format::Concise;
    let mut pretty=false;
    let mut no_sleep=std::env::var("POTATO_NO_SLEEP").is_ok_and(|v|v=="1");
    let mut show_time=false;
    let mut i=1;
    while i<args.len() {
        match args[i].as_str() {
            "--tier"=>{i+=1;}
            "--tier=interp"|"--json"|"--no-color"=>{},
            "--seed"=>{i+=1;let Some(seed)=args.get(i).and_then(|s|s.parse().ok())else{return Some(usage("--seed needs an unsigned integer"));};options.seed=seed;}
            "--input"=>{i+=1;let Some(text)=args.get(i)else{return Some(usage("--input needs text"));};input=Some(text.clone());}
            "--format"=>{i+=1;let Some(f)=args.get(i).and_then(|s|Format::parse(s))else{return Some(usage("--format needs concise or detailed"));};format=f;}
            "--pretty"=>pretty=true,
            "--no-sleep"=>no_sleep=true,
            "--allow-nonfinite"=>options.allow_nonfinite=true,
            "--time"=>show_time=true,
            flag if flag.starts_with('-')=>return Some(usage(&format!("unknown interpreter option {flag}"))),
            path=>{if file.replace(path.to_string()).is_some(){return Some(usage("run needs exactly one file"));}}
        }
        i+=1;
    }
    let Some(file)=file else{return Some(usage("run needs a file"));};
    let source=match std::fs::read_to_string(&file){Ok(s)=>s,Err(e)=>{
        let diag=crate::error::Diag::new("R218",e.to_string()).at(crate::error::Span::point(&file,1,1));
        if json {println!("{}",Run {exit:1,stdout:String::new(),stdout_truncated:false,ms:0,tier:"interp".into(),error:Some(diag)}.to_json(format,&crate::error::SourceMap::new()));}
        else {eprintln!("{}",diag.one_line());}
        return Some(1);
    }};
    // The reference walker uses the native stack; give recursion faults room to be reported.
    let result=std::thread::Builder::new().stack_size(512*1024*1024).spawn(move||{
        let mut it=Interpreter::new(CliHost {system:SystemHost::default(),input:input.as_deref().map(MemoryHost::new),output:json.then(String::new),no_sleep},options);
        let start=Instant::now();
        let result=it.run(&source,&file);
        let elapsed=start.elapsed().as_millis() as u64;
        let (exit,error)=match result {Ok(exit)=>(exit,None),Err(error)=>(1,Some(error))};
        if json {println!("{}",Run {exit,stdout:it.runtime.host.output.take().unwrap_or_default(),stdout_truncated:false,ms:elapsed,tier:"interp".into(),error}.to_json(format,it.sources()));}
        else {
            if let Some(error)=error {if pretty {eprint!("{}",error.render_pretty(it.sources(),false));}else{eprintln!("{}",error.one_line());}}
            if show_time {eprintln!("{elapsed} ms (interp)");}
            let _=std::io::stdout().flush();
        }
        exit
    });
    Some(match result {Ok(thread)=>thread.join().unwrap_or(70),Err(_)=>70})
}
