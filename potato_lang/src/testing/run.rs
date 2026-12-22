//! R4 run supervisor. User code lives in a child process, so a deadline can stop
//! loops, blocking I/O and kernel calls without leaving an evaluator thread alive.
use crate::error::{Diag, SourceMap, Span, envelope::Run, render::{Format, Obj}};
use ptl_rt::{Value, builtins::{host::{Host, MemoryHost, SystemHost}, json}, RtResult};
use std::{io::{BufRead, BufReader, Write}, process::{Command, Stdio}, sync::mpsc, time::{Duration, Instant}};
use super::yukon::append_bounded;

pub const DEFAULT_OUTPUT_CAP: usize = 1024 * 1024;
pub const DEFAULT_MEMORY_CAP: usize = 512 * 1024 * 1024;
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub seed: u64, pub input: Option<String>, pub tier: String, pub timeout: Option<Duration>,
    pub output_cap: usize, pub memory_cap: usize, pub stream: bool, pub json: bool,
    pub format: Format, pub pretty: bool, pub no_sleep: bool, pub allow_nonfinite: bool, pub show_time: bool,
}
impl Default for RunOptions {
    fn default() -> Self {Self { seed:0,input:None,tier:if cfg!(feature="jit"){"jit"}else{"vm"}.into(),timeout:None,output_cap:DEFAULT_OUTPUT_CAP,memory_cap:DEFAULT_MEMORY_CAP,stream:false,json:false,format:Format::Concise,pretty:false,no_sleep:false,allow_nonfinite:false,show_time:false }}
}
fn field<'a>(v: &'a Value, name: &str) -> Option<&'a Value> { let Value::Dict(d)=v else{return None;};d.get(&Value::str(name)).ok().flatten() }
fn text(v: &Value) -> Option<&str> { if let Value::Str(s)=v {Some(s.as_str())}else{None} }
pub struct RunHost { pub input: Option<MemoryHost>, pub system: SystemHost, pub no_sleep: bool }
impl Host for RunHost {
    fn write(&mut self,s:&str)->RtResult<()> {
        // Bound individual IPC events even when one print writes a very large string.
        let mut rest=s;
        while !rest.is_empty() {
            let mut n=rest.len().min(4096);while !rest.is_char_boundary(n){n-=1;}
            println!("{}", Run::stdout_event(&rest[..n]));
            std::io::stdout().flush().map_err(ptl_rt::builtins::host::io_fault)?;
            rest=&rest[n..];
        }
        Ok(())
    }
    fn read_line(&mut self)->RtResult<Option<String>> {match &mut self.input{Some(h)=>h.read_line(),None=>self.system.read_line()}}
    fn read_all(&mut self)->RtResult<String> {match &mut self.input{Some(h)=>h.read_all(),None=>self.system.read_all()}}
    fn time(&mut self)->RtResult<f64> {self.system.time()}
    fn perf_counter(&mut self)->RtResult<f64> {self.system.perf_counter()}
    fn sleep(&mut self,s:f64)->RtResult<()> {if self.no_sleep {Duration::try_from_secs_f64(s).map_err(|_|ptl_rt::Fault::out_of_range("sleep must be finite and nonnegative"))?;Ok(())}else{self.system.sleep(s)}}
}

/// Hidden worker entry point. Its stdout is an internal NDJSON transport, never user text.
pub fn worker(file:&str, options:&RunOptions)->i32 {
    let source=match std::fs::read_to_string(file){Ok(s)=>s,Err(e)=>{
        let d=Diag::new("R218",e.to_string()).at(Span::point(file,1,1));
        println!("{}",Obj::new().str("type","diagnostic").str("text",&d.one_line()).finish());
        println!("{}",Run{exit:1,stdout:String::new(),stdout_truncated:false,ms:0,tier:options.tier.clone(),error:Some(d)}.to_json(options.format,&SourceMap::new()));return 1;
    }};
    let host=RunHost {system:SystemHost::default(),input:options.input.as_deref().map(MemoryHost::new),no_sleep:options.no_sleep};
    let start=Instant::now();
    let (result,sources)=if crate::py_dialect::Dialect::for_path(file)==crate::py_dialect::Dialect::Python {
        let mut host=host;
        let r=crate::py_dialect::run_python(&source,file,&[file.to_string()],&mut host,options.seed);
        let mut s=SourceMap::new();s.add(file,&source);(r,s)
    }else if options.tier=="interp" {
        let mut it=crate::interp::yukon::Interpreter::new(host,crate::interp::yukon::Options {seed:options.seed,allow_nonfinite:options.allow_nonfinite,..Default::default()});
        let r=it.run(&source,file);(r,it.sources().clone())
    }else{
        let checked=crate::yukon::check_typed_program(&source,file);
        let mut rt=ptl_rt::builtins::Runtime::new(host,options.seed);
        let r=if options.tier=="jit" {
            #[cfg(feature="jit")]
            {checked.diags.iter().find(|d|d.is_error()).cloned().map_or_else(||crate::jit::tier::run(&checked.hir,&source,file,&mut rt,options.allow_nonfinite),Err)}
            #[cfg(not(feature="jit"))]
            {Err(Diag::new("I799","JIT unavailable"))}
        }else{checked.diags.iter().find(|d|d.is_error()).cloned().map_or_else(||crate::vm::yukon::compile_hir(&checked.hir,&source,file),Err).and_then(|program|{
            let mut vm=ptl_vm::Vm::new(&program);vm.max_depth=1000;vm.allow_nonfinite=options.allow_nonfinite;
            vm.run(&mut rt).map_err(|e|crate::vm::yukon::diagnostic(e,&source))
        })};
        let mut s=SourceMap::new();s.add(file,&source);(r,s)
    };
    let (exit,error)=match result{Ok(c)=>(c,None),Err(d)=>(crate::error::envelope::exit_code_for(std::slice::from_ref(&d)),Some(d))};
    let rendered=error.as_ref().map(|d|if options.pretty{d.render_pretty(&sources,false)}else{d.one_line()});
    if let Some(text)=rendered{println!("{}",Obj::new().str("type","diagnostic").str("text",&text).finish());}
    if let Some(bytes)=resident(std::process::id()){println!("{}",Obj::new().str("type","memory").num("bytes",bytes).finish());}
    println!("{}",Run {exit,stdout:String::new(),stdout_truncated:false,ms:start.elapsed().as_millis() as u64,tier:options.tier.clone(),error}.to_json(options.format,&sources));
    exit
}
/// Peak resident memory, including tensor buffers, on the Linux target.
fn resident(pid:u32)->Option<usize> {
    let status=std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|line|line.strip_prefix("VmHWM:").or_else(||line.strip_prefix("VmRSS:")).and_then(|s|s.split_whitespace().next()).and_then(|s|s.parse::<usize>().ok()).and_then(|kb|kb.checked_mul(1024)))
}
pub fn supervise(executable:&std::path::Path,file:&str,options:&RunOptions)->i32 {
    let start=Instant::now();
    let mut command=Command::new(executable);
    command.args(["__r4-worker",file,"--tier",&options.tier,"--seed",&options.seed.to_string()]);
    if let Some(input)=&options.input{command.args(["--input",input]);}
    if options.no_sleep{command.arg("--no-sleep");}
    if options.allow_nonfinite{command.arg("--allow-nonfinite");}
    if options.format==Format::Detailed{command.args(["--format","detailed"]);}
    if options.pretty{command.arg("--pretty");}
    let mut child=match command.stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn(){Ok(c)=>c,Err(e)=>{
        let u=crate::error::envelope::Usage::new(e.to_string(),"could not start the execution worker");if options.json{println!("{}",u.to_json());}else{eprintln!("{}",u.to_text());}return 70;
    }};
    let stdout=child.stdout.take().unwrap();
    let stderr=child.stderr.take().unwrap();
    let (sender,receiver)=mpsc::sync_channel::<String>(16);
    let reader=std::thread::spawn(move||{for line in BufReader::new(stdout).lines(){let Ok(line)=line else{break;};if sender.send(line).is_err(){break;}}});
    // Drain diagnostics so a worker panic cannot fill its stderr pipe and deadlock.
    let errors=std::thread::spawn(move||{let mut out=String::new();for line in BufReader::new(stderr).lines(){if let Ok(line)=line{append_bounded(&mut out,&line,4096);}else{break;}}out});
    let mut output=String::new();let mut truncated=false;let mut fault=None;let mut result=None;let mut rendered_error=None;
    loop {
        if options.timeout.is_some_and(|d|start.elapsed()>=d){fault=Some(Diag::new("I700","execution exceeded its time limit").at(Span::point(file,1,1)).hint("increase --timeout or fix the loop"));break;}
        if options.memory_cap>0 && resident(child.id()).is_some_and(|n|n>options.memory_cap){fault=Some(Diag::new("I702","execution exceeded its memory cap").at(Span::point(file,1,1)).hint("reduce live data or increase --memory-cap"));break;}
        match receiver.recv_timeout(Duration::from_millis(2)) {
            Ok(line)=>{
                let Ok(event)=json::loads(&line)else{fault=Some(Diag::new("I799","invalid execution worker response"));break;};
                if field(&event,"type").and_then(text)==Some("stdout") {
                    let s=field(&event,"text").and_then(text).unwrap_or("");
                    let before=output.len();truncated|=append_bounded(&mut output,s,options.output_cap);
                    let added=&output[before..];
                    if options.stream{println!("{}",Run::stdout_event(added));}else if !options.json{print!("{added}");let _=std::io::stdout().flush();}
                    if truncated{fault=Some(Diag::new("I701","execution exceeded its output cap").at(Span::point(file,1,1)).hint("narrow the output or increase --output-cap"));break;}
                }else if field(&event,"type").and_then(text)==Some("diagnostic"){rendered_error=field(&event,"text").and_then(text).map(str::to_owned);}
                else if field(&event,"type").and_then(text)==Some("memory"){
                    if let Some(Value::Int(bytes))=field(&event,"bytes"){
                        if options.memory_cap>0 && *bytes as usize>options.memory_cap{fault=Some(Diag::new("I702","execution exceeded its memory cap").at(Span::point(file,1,1)).hint("reduce live data or increase --memory-cap"));break;}
                    }
                }
                else if field(&event,"schema").and_then(text)==Some("ptl.run/2"){result=Some((line,event));break;}
                else {fault=Some(Diag::new("I799","unexpected execution worker event"));break;}
            }
            Err(mpsc::RecvTimeoutError::Disconnected)=>{fault=Some(Diag::new("I799","execution worker terminated without a result"));break;}
            Err(mpsc::RecvTimeoutError::Timeout)=>{},
        }
    }
    // A result is terminal; killing also prevents a failed worker from lingering.
    let _=child.kill();let _=child.wait();drop(receiver);let _=reader.join();let panic_output=errors.join().unwrap_or_default();
    let ms=start.elapsed().as_millis() as u64;
    if let Some(mut d)=fault {
        if d.code=="I799" && !panic_output.is_empty(){d.msg.push_str(": ");d.msg.push_str(&panic_output);}
        let exit=crate::error::envelope::exit_code_for(std::slice::from_ref(&d));
        if options.json||options.stream{println!("{}",Run{exit,stdout:output,stdout_truncated:truncated,ms,tier:options.tier.clone(),error:Some(d)}.to_json(options.format,&SourceMap::new()));}else{eprintln!("{}",d.one_line());}return exit;
    }
    let (raw,event)=result.unwrap();
    let exit=match field(&event,"exit"){Some(Value::Int(n))=>*n as i32,_=>70};
    // Preserve the worker's diagnostic verbatim, including detailed stack/locals.
    let error=raw.split_once(",\"error\":").and_then(|(_,s)|s.strip_suffix('}')).unwrap_or("null");
    if options.json||options.stream{println!("{}",Obj::new().str("schema","ptl.run/2").bool("ok",exit==0&&error=="null").num("exit",exit).str("stdout",&output).bool("stdout_truncated",truncated).num("ms",ms).str("tier",&options.tier).raw("error",error).finish());}
    else if let Some(rendered)=rendered_error{eprintln!("{rendered}");}
    if options.show_time && !options.json && !options.stream{eprintln!("{ms} ms ({})",options.tier);}
    exit
}
