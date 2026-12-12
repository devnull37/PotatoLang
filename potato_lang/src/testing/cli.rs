//! R4 CLI adapter; legacy commands without Yukon options remain with the legacy runner.
use super::{run, yukon::{self, TestOptions}};
use crate::error::{envelope::Usage, render::Format};
use std::time::Duration;
pub const TEST_HELP: &str = "\
potato test: run test blocks in .ptl files or test_* functions in .py files

Usage: potato test [PATHS...] [options]

Options:
  --filter TEXT       only run tests whose name contains TEXT (repeatable)
  --only FILE NAME    run a single exact test
  --fail-fast         stop after the first failure
  --seed N            RNG seed (unsigned integer)
  --input TEXT        provide stdin text
  --format concise|detailed  JSON diagnostic detail level
  --json              emit NDJSON ptl.test/2 events
  --no-color          disable ANSI colors (also NO_COLOR=1)
  -h, --help          show this help
";

fn usage(msg:&str,json:bool)->i32 {
    let u=Usage::new(msg,"potato run FILE [--json] [--tier vm|jit|interp] [--timeout S] [--output-cap BYTES] [--memory-cap BYTES]; potato test [paths] [--filter TEXT] [--json]");
    if json{println!("{}",u.to_json());}else{eprintln!("{}",u.to_text());}2
}

/// Prepare a `.py` file for Yukon's test runner: lower Python to Yukon and synthesize
/// `test "name"` blocks for every top-level `fn test_*()` (or a module test if none exist).
fn lower_py_test(file: &str, src: &str) -> String {
    let mut loader = |p: &std::path::Path| std::fs::read_to_string(p).map_err(|e| e.to_string());
    let mut check = |text: &str| crate::yukon::check_typed_unverified(text, file, &mut loader);
    let Ok((lowering, checked)) = crate::py_dialect::lower_checked(src, file, 0, &mut check) else {
        return src.to_string();
    };
    let mut test_fns: Vec<String> = Vec::new();
    for stmt in &checked.hir.program.body {
        if let crate::yukon::ast::StmtKind::Fn { name, params, .. } = &stmt.kind {
            if name.starts_with("test_") && params.is_empty() {
                test_fns.push(name.clone());
            }
        }
    }
    let mut out = lowering.text;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if !test_fns.is_empty() {
        for name in test_fns {
            out.push_str(&format!("\ntest \"{name}\"\n    {name}()\nend\n"));
        }
    } else {
        // Wrap top-level statements in a single test block so `assert ...` scripts work.
        let mut wrapped = String::from("test \"module\"\n");
        for line in out.lines() {
            if line.trim().is_empty() {
                wrapped.push('\n');
            } else {
                wrapped.push_str("    ");
                wrapped.push_str(line);
                wrapped.push('\n');
            }
        }
        wrapped.push_str("end\n");
        return wrapped;
    }
    out
}

pub fn dispatch(args:&[String])->Option<i32> {
    let command=args.first()?.as_str();
    if !matches!(command,"run"|"test"|"__r4-worker"){return None;}
    if command=="run" && args.iter().any(|a|a=="-h"||a=="--help") {
        print!("{}", crate::vm::yukon_cli::RUN_HELP);
        return Some(0);
    }
    if command=="test" && args.iter().any(|a|a=="-h"||a=="--help") {
        print!("{TEST_HELP}");
        return Some(0);
    }
    if command=="run" && args.iter().any(|a|matches!(a.as_str(),"--tree"|"--bytecode")){return None;}
    let is_py_run = command == "run" && (args.iter().any(|a| a.ends_with(".py"))
        || args.windows(2).any(|w| w[0] == "--dialect" && matches!(w[1].as_str(), "py" | "python"))
        || args.iter().any(|a| matches!(a.as_str(), "--dialect=py" | "--dialect=python")));
    // Keep the fast, plain-text path (and `.py` runs without supervisor caps) with its tier's adapter.
    // Structured `.ptl` runs and explicitly limited runs use R4's supervisor.
    let needs_supervisor = args.iter().any(|a| matches!(a.split('=').next().unwrap_or(""), "--stream" | "--timeout" | "--output-cap" | "--memory-cap"))
        || (!is_py_run && args.iter().any(|a| a == "--json"));
    if command=="run" && !needs_supervisor {
        let mut native=args.to_vec();
        if !args.iter().any(|a|a=="--tier"||a.starts_with("--tier=")){let at=native.iter().position(|a|a=="--").unwrap_or(native.len());native.splice(at..at,["--tier".into(),run::RunOptions::default().tier]);}
        if let Some(code)=crate::vm::yukon_cli::dispatch(&native){return Some(code);}
        if let Some(code)=crate::interp::yukon_cli::dispatch(&native){return Some(code);}
    }
    let mut run=run::RunOptions::default();let mut test=TestOptions::default();let mut paths=Vec::new();
    let json=args.iter().any(|a|a=="--json"||a=="--stream");let mut explicit_seed=false;
    let mut no_color = false;
    let mut i=1;
    while i<args.len(){
        let (flag,inline)=args[i].split_once('=').map_or((args[i].as_str(),None),|(k,v)|(k,Some(v)));
        let mut value=||{if let Some(v)=inline{Some(v.to_string())}else{i+=1;args.get(i).cloned()}};
        match flag {
            "--json"=>run.json=true,"--stream"=>{run.stream=true;run.json=true;},"--pretty"=>run.pretty=true,"--no-color"=>{no_color=true;},
            "--no-sleep"=>run.no_sleep=true,"--allow-nonfinite"=>run.allow_nonfinite=true,"--fail-fast"=>test.fail_fast=true,
            "--time"|"--stats"=>run.show_time=true,
            "--profile" if command == "run" => {
                let u = Usage::new("--profile is a separate subcommand", "run `potato profile FILE` to profile execution, or `potato run FILE --stats` for timing");
                if json { println!("{}", u.to_json()); } else { eprintln!("{}", u.to_text()); }
                return Some(2);
            }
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
    for file in files {
        match std::fs::read_to_string(&file){
            Ok(s)=>{
                let text = if crate::py_dialect::Dialect::for_path(&file) == crate::py_dialect::Dialect::Python {
                    lower_py_test(&file, &s)
                } else {
                    s
                };
                sources.push((file, text));
            }
            Err(e)=>return Some(usage(&e.to_string(),json))
        }
    }
    let report=yukon::run_tests(&sources,&test);
    let mut failed=0;
    for event in &report.events {
        if json{println!("{}",event.to_json(run.format,&report.sources));}
        else{match event{
            crate::error::envelope::TestEvent::Pass{test,file,..}=>println!("PASS {file} {test}"),
            crate::error::envelope::TestEvent::Fail{test,file,failure,..}=>{
                if crate::error::render::stderr_is_tty() {
                    println!("FAIL {file} {test}:");
                    eprint!("{}", failure.render_for_stderr(&report.sources, true, no_color));
                } else {
                    println!("FAIL {file} {test}: {}",failure.one_line());
                }
            }
            crate::error::envelope::TestEvent::Summary{passed,failed,skipped,..}=>println!("{passed} passed, {failed} failed, {skipped} skipped"),_=>{},
        }}
        if let crate::error::envelope::TestEvent::Summary{failed:n,..}=event{failed=*n;}
    }
    if !json{for d in report.warnings{if !(explicit_seed&&d.code=="W552"){eprint!("{}", d.render_for_stderr(&report.sources, run.pretty, no_color));}}}
    Some(if failed==0{0}else{1})
}
fn collect(path:&std::path::Path,files:&mut Vec<String>)->std::io::Result<()> {
    if path.is_dir(){let mut entries=std::fs::read_dir(path)?.collect::<Result<Vec<_>,_>>()?;entries.sort_by_key(|e|e.path());for e in entries{let p=e.path();if p.is_dir(){if !matches!(e.file_name().to_str(),Some("target"|".git"))&&!e.file_name().to_string_lossy().starts_with("target-"){collect(&p,files)?;}}else if p.extension().is_some_and(|e|e=="ptl"){files.push(p.to_string_lossy().replace('\\',"/"));}}}
    else{files.push(path.to_string_lossy().replace('\\',"/"));}Ok(())
}
