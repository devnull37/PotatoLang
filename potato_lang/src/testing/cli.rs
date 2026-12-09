//! R4 CLI adapter; legacy commands without Yukon options remain with the legacy runner.
use super::{run, yukon::{self, TestOptions}};
use crate::error::{envelope::Usage, render::Format};
use std::time::Duration;
fn usage(msg:&str,json:bool)->i32 {
    let u=Usage::new(msg,"potato run FILE [--json] [--tier vm|jit|interp] [--timeout S] [--output-cap BYTES] [--memory-cap BYTES]; potato test [paths] [--filter TEXT] [--json]");
    if json{println!("{}",u.to_json());}else{eprintln!("{}",u.to_text());}2
}
pub fn dispatch(args:&[String])->Option<i32> {
    let command=args.first()?.as_str();
    if !matches!(command,"run"|"test"|"__r4-worker"){return None;}
    if command=="run" && args.iter().any(|a|matches!(a.as_str(),"--tree"|"--bytecode")){return None;}
    // Keep the fast, plain-text path with its tier's adapter. Structured runs and
    // explicitly limited runs use R4's supervisor.
    if command=="run" && !args.iter().any(|a|matches!(a.split('=').next().unwrap_or(""),"--json"|"--stream"|"--timeout"|"--output-cap"|"--memory-cap")) {
        let mut native=args.to_vec();
        if !args.iter().any(|a|a=="--tier"||a.starts_with("--tier=")){let at=native.iter().position(|a|a=="--").unwrap_or(native.len());native.splice(at..at,["--tier".into(),run::RunOptions::default().tier]);}
        if let Some(code)=crate::vm::yukon_cli::dispatch(&native){return Some(code);}
        if let Some(code)=crate::interp::yukon_cli::dispatch(&native){return Some(code);}
    }
    let mut run=run::RunOptions::default();let mut test=TestOptions::default();let mut paths=Vec::new();
    let json=args.iter().any(|a|a=="--json"||a=="--stream");let mut explicit_seed=false;
    let mut i=1;
    while i<args.len(){
        let (flag,inline)=args[i].split_once('=').map_or((args[i].as_str(),None),|(k,v)|(k,Some(v)));
        let mut value=||{if let Some(v)=inline{Some(v.to_string())}else{i+=1;args.get(i).cloned()}};
        match flag {
            "--json"=>run.json=true,"--stream"=>{run.stream=true;run.json=true;},"--pretty"=>run.pretty=true,"--no-color"=>{},
            "--no-sleep"=>run.no_sleep=true,"--allow-nonfinite"=>run.allow_nonfinite=true,"--fail-fast"=>test.fail_fast=true,
            "--time"=>run.show_time=true,
            "--tier"=>{let Some(v)=value().filter(|v|matches!(v.as_str(),"vm"|"interp"|"jit"))else{return Some(usage("--tier needs vm, jit or interp",json));};if v=="jit"&&!cfg!(feature="jit"){return Some(usage("this build has no JIT support; use --tier vm",json));}run.tier=v;},
            "--seed"=>{let Some(n)=value().and_then(|v|v.parse().ok())else{return Some(usage("--seed needs an unsigned integer",json));};run.seed=n;test.seed=n;explicit_seed=true;},
            "--input"=>{let Some(s)=value()else{return Some(usage("--input needs text",json));};test.input=s.clone();run.input=Some(s);},
            "--timeout"=>{let Some(d)=value().and_then(|v|v.parse::<f64>().ok()).and_then(|n|Duration::try_from_secs_f64(n).ok()).filter(|d|!d.is_zero())else{return Some(usage("--timeout needs positive finite seconds",json));};run.timeout=Some(d);},
            "--output-cap"|"--memory-cap"=>{let Some(n)=value().and_then(|v|v.parse::<usize>().ok()).filter(|n|*n>0)else{return Some(usage("caps need positive byte counts",json));};if flag=="--output-cap"{run.output_cap=n;}else{run.memory_cap=n;}},
            "--format"=>{let Some(f)=value().and_then(|v|Format::parse(&v))else{return Some(usage("--format needs concise or detailed",json));};run.format=f;},
            "--filter"=>{let Some(s)=value()else{return Some(usage("--filter needs text",json));};test.filters.push(s);},
            "--only"=>{let Some(f)=value()else{return Some(usage("--only needs FILE NAME",json));};i+=1;let Some(n)=args.get(i)else{return Some(usage("--only needs FILE NAME",json));};test.only.push((f,n.clone()));},
            a if a.starts_with('-')=>return Some(usage(&format!("unknown {command} option {a}"),json)),
            _=>paths.push(args[i].clone()),
        }
        i+=1;
    }
    run.no_sleep|=std::env::var("POTATO_NO_SLEEP").is_ok_and(|v|v=="1");
    if command!="test" {
        if paths.len()!=1{return Some(usage("run needs exactly one file",json));}
        if command=="__r4-worker"{return Some(std::thread::Builder::new().stack_size(512*1024*1024).spawn(move || run::worker(&paths[0], &run)).map_or(70, |t| t.join().unwrap_or(70)));}
        return Some(match std::env::current_exe(){Ok(exe)=>run::supervise(&exe,&paths[0],&run),Err(e)=>usage(&e.to_string(),json)});
    }
    if paths.is_empty(){paths.push(".".into());}
    let mut files=Vec::new();
    for path in paths{if let Err(e)=collect(std::path::Path::new(&path),&mut files){return Some(usage(&e.to_string(),json));}}
    files.sort();files.dedup();
    let mut sources=Vec::new();
    for file in files {match std::fs::read_to_string(&file){Ok(s)=>sources.push((file,s)),Err(e)=>return Some(usage(&e.to_string(),json))}}
    let report=yukon::run_tests(&sources,&test);
    let mut failed=0;
    for event in &report.events {
        if json{println!("{}",event.to_json(run.format,&report.sources));}
        else{match event{
            crate::error::envelope::TestEvent::Pass{test,file,..}=>println!("PASS {file} {test}"),
            crate::error::envelope::TestEvent::Fail{test,file,failure,..}=>println!("FAIL {file} {test}: {}",failure.one_line()),
            crate::error::envelope::TestEvent::Summary{passed,failed,skipped,..}=>println!("{passed} passed, {failed} failed, {skipped} skipped"),_=>{},
        }}
        if let crate::error::envelope::TestEvent::Summary{failed:n,..}=event{failed=*n;}
    }
    if !json{for d in report.warnings{if !(explicit_seed&&d.code=="W552"){eprintln!("{}",d.one_line());}}}
    Some(if failed==0{0}else{1})
}
fn collect(path:&std::path::Path,files:&mut Vec<String>)->std::io::Result<()> {
    if path.is_dir(){let mut entries=std::fs::read_dir(path)?.collect::<Result<Vec<_>,_>>()?;entries.sort_by_key(|e|e.path());for e in entries{let p=e.path();if p.is_dir(){if !matches!(e.file_name().to_str(),Some("target"|".git"))&&!e.file_name().to_string_lossy().starts_with("target-"){collect(&p,files)?;}}else if p.extension().is_some_and(|e|e=="ptl"){files.push(p.to_string_lossy().replace('\\',"/"));}}}
    else{files.push(path.to_string_lossy().replace('\\',"/"));}Ok(())
}
