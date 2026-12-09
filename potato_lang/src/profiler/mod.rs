//! `potato profile`: cooperative wall-clock samples, source allocations and kernel timings.
//! Reports obey ptl.profile/2. Compiler time is in elapsed wall time but excluded from
//! execution samples/allocations. Native source safe points change the profiled code;
//! benchmark fixes using `run`, not the instrumented elapsed time.
mod notes;
use crate::{error::{json_str, Diag, SourceMap, envelope::Usage, render::Format}, yukon};
use ptl_rt::builtins::{host::{Host, MemoryHost, SystemHost}, Runtime};
use ptl_tensor::profile::{self, Data};
use std::{collections::{BTreeMap, BTreeSet, HashMap}, time::Duration};

pub struct Report { pub data: Data, pub tier: String, pub notes: Vec<Diag>, pub stdout: String, pub exit: i32, source: String, file: String }
impl Report {
    fn at(&self, id: usize) -> String {
        let s = &self.data.sites[id]; format!("{}:{}:{}-{}", s.file, s.line, s.col, s.col+1)
    }
    pub fn to_json(&self) -> String {
        let q = json_str;
        let mut hot = BTreeMap::<&str, (u64, u64, u64, usize)>::new();
        let mut lines = BTreeMap::<(&str, usize), (u64, usize)>::new();
        let total = self.data.samples.iter().map(|s| s.ns).sum::<u64>().max(1) as f64;
        for sample in &self.data.samples {
            let mut seen = BTreeSet::new();
            for &id in &sample.stack {
                let site = &self.data.sites[id];
                let h = hot.entry(&site.sym).or_insert((0,0,0,id));
                if seen.insert(site.sym.as_str()) { h.1 += sample.ns; }
            }
            if let Some(&id) = sample.stack.last() {
                let site = &self.data.sites[id];
                hot.entry(&site.sym).or_insert((0,0,0,id)).0 += sample.ns;
                let l = lines.entry((&site.file, site.line)).or_insert((0,id)); l.0 += sample.ns;
            }
        }
        for (&id, &n) in &self.data.calls {
            let s = &self.data.sites[id]; hot.entry(&s.sym).or_insert((0,0,0,id)).2 += n;
        }
        let mut hot = hot.into_iter().collect::<Vec<_>>(); hot.sort_by_key(|(sym,h)| (std::cmp::Reverse(h.0), *sym));
        let hot = hot.iter().map(|(sym,(own,incl,calls,id))| format!("{{\"sym\":{},\"at\":{},\"self_pct\":{},\"total_pct\":{},\"calls\":{calls}}}",q(sym),q(&self.at(*id)), *own as f64*100.0/total, *incl as f64*100.0/total)).collect::<Vec<_>>().join(",");
        let mut lines = lines.into_values().collect::<Vec<_>>(); lines.sort_by_key(|(ns,id)| (std::cmp::Reverse(*ns), *id));
        let hot_lines = lines.iter().map(|(ns,id)| { let s = &self.data.sites[*id];
            format!("{{\"at\":{},\"src\":{},\"pct\":{}}}",q(&self.at(*id)),q(&if s.file == self.file { self.source.lines().nth(s.line.saturating_sub(1)).unwrap_or("").to_string() } else { notes::source_line(&s.file,s.line) }), *ns as f64*100.0/total)
        }).collect::<Vec<_>>().join(",");
        let mut alloc = BTreeMap::<&str,u64>::new();
        for (&id,&bytes) in &self.data.allocations { *alloc.entry(&self.data.sites[id].sym).or_default() += bytes; }
        let bytes = alloc.values().sum::<u64>();
        let mut alloc = alloc.into_iter().collect::<Vec<_>>(); alloc.sort_by_key(|(sym,n)| (std::cmp::Reverse(*n),*sym));
        let alloc = alloc.iter().map(|(sym,n)|format!("{{\"sym\":{},\"bytes\":{n}}}",q(sym))).collect::<Vec<_>>().join(",");
        let mut kernels = self.data.kernels.iter().collect::<Vec<_>>(); kernels.sort_by_key(|((id,op),c)| (std::cmp::Reverse(c.ns),*id,op.as_str()));
        let kernels = kernels.iter().map(|((id,op),c)| format!("{{\"op\":{},\"at\":{},\"ms\":{},\"gflops\":{}}}",q(op),q(&self.at(*id)),c.ns as f64/1e6, if c.ns == 0 { 0.0 } else { c.bytes as f64/c.ns as f64 })).collect::<Vec<_>>().join(",");
        let map = SourceMap::new();
        let notes = self.notes.iter().map(|d|d.to_json_format(Format::Detailed,&map)).collect::<Vec<_>>().join(",");
        format!("{{\"schema\":\"ptl.profile/2\",\"ms\":{},\"tier\":{},\"hot\":[{hot}],\"hot_lines\":[{hot_lines}],\"alloc\":{{\"bytes\":{bytes},\"top\":[{alloc}]}},\"kernels\":[{kernels}],\"notes\":[{notes}]}}",self.data.elapsed.as_millis(),q(&self.tier))
    }
    pub fn speedscope(&self) -> String {
        let frames = self.data.sites.iter().map(|s|format!("{{\"name\":{},\"file\":{},\"line\":{},\"col\":{}}}",json_str(&s.sym),json_str(&s.file),s.line,s.col)).collect::<Vec<_>>().join(",");
        let samples = self.data.samples.iter().map(|s|format!("[{}]",s.stack.iter().map(usize::to_string).collect::<Vec<_>>().join(","))).collect::<Vec<_>>().join(",");
        let weights = self.data.samples.iter().map(|s|(s.ns as f64/1e6).to_string()).collect::<Vec<_>>().join(",");
        let end = self.data.samples.iter().map(|s|s.ns).sum::<u64>() as f64/1e6;
        format!("{{\"$schema\":\"https://www.speedscope.app/file-format-schema.json\",\"name\":\"Potato {}\",\"activeProfileIndex\":0,\"shared\":{{\"frames\":[{frames}]}},\"profiles\":[{{\"type\":\"sampled\",\"name\":\"{} execution\",\"unit\":\"milliseconds\",\"startValue\":0,\"endValue\":{end},\"samples\":[{samples}],\"weights\":[{weights}]}}]}}",self.tier,self.tier)
    }
}
/// Profile a checked program with an injected host, preserving its output/faults.
pub fn run<H: Host>(source: &str, file: &str, tier: &str, runtime: &mut Runtime<H>, interval: Duration) -> Result<Report, Diag> {
    if !matches!(tier,"vm"|"jit") || (tier == "jit" && !cfg!(feature="jit")) { return Err(Diag::new("A600","profile tier unavailable; use vm or a JIT build")); }
    let checked = yukon::check_typed_program(source,file);
    if let Some(d) = checked.diags.iter().find(|d|d.is_error()) { return Err(d.clone()); }
    #[cfg(feature="jit")]
    let lifted = (tier == "jit").then(||crate::jit::tier::module_function(&checked.hir,source,file)).flatten();
    #[cfg(feature="jit")]
    let hir = lifted.as_ref().unwrap_or(&checked.hir);
    #[cfg(not(feature="jit"))]
    let hir = &checked.hir;
    let program = crate::vm::yukon::compile_hir(hir,source,file)?;
    let session = profile::Session::start(interval);
    #[cfg(feature="jit")]
    let _native_profile = ptl_jit::profiling::install(profile::native_cost);
    let mut vm = ptl_vm::Vm::new(&program);
    #[cfg(feature="jit")]
    let stats = if tier == "jit" {
        let native = crate::jit::tier::Tiered::new(&program,hir);
        let stats = native.stats.clone(); vm.native = Some(Box::new(native)); Some(stats)
    } else { None };
    let result = vm.run(runtime).map_err(|e|crate::vm::yukon::diagnostic(e,source));
    let data = session.finish();
    #[cfg(feature="jit")]
    let fallback = stats.map(|s|s.borrow().fallback.clone()).unwrap_or_default();
    #[cfg(not(feature="jit"))]
    let fallback: Vec<String> = vec![];
    let notes = notes::diagnose(&data,&checked.hir,source,file,tier,&fallback);
    Ok(Report { data, tier: tier.into(), notes, stdout: String::new(), exit: result?, source: source.into(), file: file.into() })
}
struct CliHost { system: SystemHost, input: Option<MemoryHost>, output: String, no_sleep: bool }
impl Host for CliHost {
    fn write(&mut self,s:&str)->ptl_rt::RtResult<()> { self.output.push_str(s); Ok(()) }
    fn read_line(&mut self)->ptl_rt::RtResult<Option<String>> { match &mut self.input { Some(h)=>h.read_line(),None=>self.system.read_line() } }
    fn read_all(&mut self)->ptl_rt::RtResult<String> { match &mut self.input { Some(h)=>h.read_all(),None=>self.system.read_all() } }
    fn time(&mut self)->ptl_rt::RtResult<f64> { self.system.time() }
    fn perf_counter(&mut self)->ptl_rt::RtResult<f64> { self.system.perf_counter() }
    fn sleep(&mut self,s:f64)->ptl_rt::RtResult<()> { if self.no_sleep { Duration::try_from_secs_f64(s).map_err(|_|ptl_rt::Fault::out_of_range("sleep length must be finite and nonnegative"))?; Ok(()) } else { self.system.sleep(s) } }
}
pub fn dispatch(args:&[String])->Option<i32> {
    if args.first().map(String::as_str)!=Some("profile") { return None; }
    let json=args.iter().any(|a|a=="--json");
    let usage=|msg:&str| {let u=Usage::new(msg,"potato profile FILE [--tier vm|jit] [--json] [--speedscope [FILE]] [--seed N] [--input TEXT] [--interval-us N]"); if json { println!("{}",u.to_json()); } else { eprintln!("{}",u.to_text()); } 2};
    let mut file=None; let mut tier=if cfg!(feature="jit") {"jit"} else {"vm"};
    let mut seed=0; let mut input=None; let mut speedscope=None; let mut interval=1000;
    let mut no_sleep=false; let mut i=1;
    while i<args.len() {
        match args[i].as_str() {
            "--json"=>{}, "--no-sleep"=>no_sleep=true,
            "--tier"=>{i+=1; let Some(t)=args.get(i) else {return Some(usage("--tier needs vm or jit"));}; tier=t;},
            s if s.starts_with("--tier=")=>tier=&s[7..],
            "--seed"=>{i+=1; let Some(n)=args.get(i).and_then(|s|s.parse().ok()) else {return Some(usage("--seed needs an unsigned integer"));}; seed=n;},
            "--input"=>{i+=1; let Some(s)=args.get(i) else {return Some(usage("--input needs text"));}; input=Some(s.clone());},
            "--interval-us"=>{i+=1; let Some(n)=args.get(i).and_then(|s|s.parse::<u64>().ok()).filter(|n|*n>0) else {return Some(usage("--interval-us needs a positive integer"));}; interval=n;},
            "--speedscope"=>{ let path=if args.get(i+1).is_some_and(|s|!s.starts_with('-')) && file.is_some() {i+=1;args[i].clone()} else {"-".into()}; speedscope=Some(path);},
            s if s.starts_with("--speedscope=")=>speedscope=Some(s[13..].into()),
            s if s.starts_with('-')=>return Some(usage(&format!("unknown profile option {s}"))),
            s=>{if file.replace(s.to_string()).is_some(){return Some(usage("profile needs exactly one file"));}}
        }; i+=1;
    }
    let Some(file)=file else{return Some(usage("profile needs a file"));};
    if !matches!(tier,"vm"|"jit") || (tier=="jit" && !cfg!(feature="jit")) {return Some(usage("profile tier unavailable; use vm or a JIT build"));}
    if json && speedscope.as_deref()==Some("-") {return Some(usage("--json with --speedscope requires an output file"));}
    let source=match std::fs::read_to_string(&file) {Ok(s)=>s,Err(e)=>{eprintln!("{file}: {e}");return Some(1);}};
    let mut runtime=Runtime::new(CliHost {system:SystemHost::default(),input:input.as_deref().map(MemoryHost::new),output:String::new(),no_sleep},seed);
    let mut report=match run(&source,&file,tier,&mut runtime,Duration::from_micros(interval)) {Ok(r)=>r,Err(d)=>{if json {println!("{}",d.to_json_format(Format::Detailed,&SourceMap::new()));} else {eprintln!("{}",d.one_line());}return Some(1);}};
    report.stdout=runtime.host.output;
    if let Some(path)=speedscope.as_deref().filter(|p|*p!="-") {if let Err(e)=std::fs::write(path,report.speedscope()) {eprintln!("{path}: {e}");return Some(1);}}
    if json {println!("{}",report.to_json());}
    else if speedscope.as_deref()==Some("-") {println!("{}",report.speedscope());}
    else {
        eprint!("{}",report.stdout);
        println!("{} ms ({tier}); {} samples; {} bytes allocated", report.data.elapsed.as_millis(),report.data.samples.len(),report.data.allocations.values().sum::<u64>());
        for d in &report.notes {println!("{}",d.one_line());}
        let mut hot=HashMap::new(); for s in &report.data.samples {if let Some(id)=s.stack.last(){*hot.entry(&report.data.sites[*id].sym).or_insert(0u64)+=s.ns;}}
        let mut hot=hot.into_iter().collect::<Vec<_>>();hot.sort_by_key(|(_,ns)|std::cmp::Reverse(*ns));
        for (sym,ns) in hot.iter().take(10) {println!("  {:8.3} ms  {sym}",*ns as f64/1e6);}
    }
    Some(report.exit)
}
