//! VM and P5 JIT CLI adapters: `potato run FILE --tier vm|jit`.
use super::yukon;
use crate::error::{
    envelope::{Run, Usage},
    render::Format,
};
use ptl_rt::builtins::Runtime;
use ptl_rt::{
    builtins::host::{Host, MemoryHost, SystemHost},
    RtResult,
};
use std::{io::Write, time::Instant};

struct CliHost {
    system: SystemHost,
    input: Option<MemoryHost>,
    output: Option<String>,
    no_sleep: bool,
}
impl Host for CliHost {
    fn write(&mut self, s: &str) -> RtResult<()> {
        if let Some(out) = &mut self.output {
            out.push_str(s);
            Ok(())
        } else {
            self.system.write(s)
        }
    }
    fn read_line(&mut self) -> RtResult<Option<String>> {
        match &mut self.input {
            Some(h) => h.read_line(),
            None => self.system.read_line(),
        }
    }
    fn read_all(&mut self) -> RtResult<String> {
        match &mut self.input {
            Some(h) => h.read_all(),
            None => self.system.read_all(),
        }
    }
    fn time(&mut self) -> RtResult<f64> {
        self.system.time()
    }
    fn perf_counter(&mut self) -> RtResult<f64> {
        self.system.perf_counter()
    }
    fn sleep(&mut self, seconds: f64) -> RtResult<()> {
        if self.no_sleep {
            std::time::Duration::try_from_secs_f64(seconds).map_err(|_| {
                ptl_rt::Fault::out_of_range("sleep length must be finite and nonnegative")
            })?;
            Ok(())
        } else {
            self.system.sleep(seconds)
        }
    }
}

pub const RUN_HELP: &str = "\
potato run: run a PotatoLang (.ptl) or Python 3 (.py) program

Usage: potato run FILE [options] [-- ARGS...]

Options:
  --tier vm|jit|interp   execution engine (default: jit)
  --dialect D            py | ptl | yukon | auto (default: auto by extension)
  --time                 print wall time in milliseconds
  --stats                print timing, tier, and dialect summary
  --seed N               RNG seed (unsigned integer)
  --input TEXT           provide stdin text
  --timeout S            wall-clock limit in seconds
  --output-cap BYTES     stdout byte limit
  --memory-cap BYTES     memory byte limit
  --pretty               show source snippet and caret view for errors
  --format concise|detailed  JSON diagnostic detail level
  --json                 machine-readable JSON result envelope
  --stream               stream stdout events as NDJSON
  --no-sleep             skip sleep() calls (also POTATO_NO_SLEEP=1)
  --allow-nonfinite      allow NaN/Inf in numeric operations
  --no-color             disable ANSI colors (also NO_COLOR=1)
  -- ARGS...             pass arguments to sys.argv
  -h, --help             show this help
";

/// Return `None` for commands owned by another work package or legacy execution paths.
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("run") {
        return None;
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{RUN_HELP}");
        return Some(0);
    }
    let tier = args
        .windows(2)
        .find(|w| w[0] == "--tier")
        .map(|w| w[1].as_str())
        .or_else(|| args.iter().find_map(|s| s.strip_prefix("--tier=")));
    if !matches!(tier, Some("vm" | "jit")) {
        return None;
    }
    let tier = tier.unwrap();
    if tier == "jit" && !cfg!(feature = "jit") {
        let u = Usage::new("this build has no JIT support", "rebuild with the default jit feature, or use --tier vm");
        if args.iter().any(|a| a == "--json") { println!("{}", u.to_json()); } else { eprintln!("{}", u.to_text()); }
        return Some(2);
    }
    let json = args.iter().any(|a| a == "--json");
    let usage = |msg: &str| {
        let u = Usage::new(
            msg,
            "potato run FILE --tier vm|jit [--dialect py|ptl|auto] [--json] [--time] [--stats] [--seed N] [--input TEXT]",
        );
        if json {
            println!("{}", u.to_json());
        } else {
            eprintln!("{}", u.to_text());
        }
        2
    };
    let mut file = None;
    let mut input = None;
    let mut seed_value = 0u64;
    let mut format = Format::Concise;
    let mut pretty = false;
    let mut no_color = false;
    let mut no_sleep = std::env::var("POTATO_NO_SLEEP").is_ok_and(|v| v == "1");
    let mut show_time = false;
    let mut show_stats = false;
    let mut allow_nonfinite = false;
    let mut dialect_override: Option<crate::py_dialect::Dialect> = None;
    let mut program_args: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            // B1: `potato run f.ptl -- a b` makes `sys.argv == ["f.ptl", "a", "b"]`.
            "--" => {
                program_args = args[i + 1..].to_vec();
                break;
            }
            "--tier" => {
                i += 1;
            }
            "--tier=vm" | "--tier=jit" | "--json" => {}
            "--no-color" => no_color = true,
            "--dialect" => {
                i += 1;
                let Some(d) = args.get(i).map(String::as_str) else {
                    return Some(usage("--dialect needs py, ptl, yukon or auto"));
                };
                if d == "auto" {
                    dialect_override = None;
                } else if let Some(parsed) = crate::py_dialect::Dialect::parse(d) {
                    dialect_override = Some(parsed);
                } else {
                    return Some(usage("--dialect needs py, ptl, yukon or auto"));
                }
            }
            arg if arg.starts_with("--dialect=") => {
                let d = &arg["--dialect=".len()..];
                if d == "auto" {
                    dialect_override = None;
                } else if let Some(parsed) = crate::py_dialect::Dialect::parse(d) {
                    dialect_override = Some(parsed);
                } else {
                    return Some(usage("--dialect needs py, ptl, yukon or auto"));
                }
            }
            "--seed" => {
                i += 1;
                let Some(seed) = args.get(i).and_then(|s| s.parse().ok()) else {
                    return Some(usage("--seed needs an unsigned integer"));
                };
                seed_value = seed;
            }
            "--input" => {
                i += 1;
                let Some(text) = args.get(i) else {
                    return Some(usage("--input needs text"));
                };
                input = Some(text.clone());
            }
            "--format" => {
                i += 1;
                let Some(f) = args.get(i).and_then(|s| Format::parse(s)) else {
                    return Some(usage("--format needs concise or detailed"));
                };
                format = f;
            }
            "--pretty" => pretty = true,
            "--no-sleep" => no_sleep = true,
            "--time" => show_time = true,
            "--stats" => show_stats = true,
            "--profile" => {
                let u = Usage::new(
                    "--profile is a separate subcommand",
                    "run `potato profile FILE` to profile execution, or `potato run FILE --stats` for timing",
                );
                if json { println!("{}", u.to_json()); } else { eprintln!("{}", u.to_text()); }
                return Some(2);
            }
            "--allow-nonfinite" => allow_nonfinite = true,
            flag if flag.starts_with('-') => {
                return Some(usage(&format!("unknown run option {flag}")))
            }
            path => {
                if file.replace(path.to_string()).is_some() {
                    return Some(usage("run needs exactly one file"));
                }
            }
        }
        i += 1;
    }
    let Some(file) = file else {
        return Some(usage("run needs a file"));
    };
    let source = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) => {
            let diag = crate::error::Diag::new("R218", e.to_string())
                .at(crate::error::Span::point(&file, 1, 1));
            if json {
                println!(
                    "{}",
                    Run {
                        exit: 1,
                        stdout: String::new(),
                        stdout_truncated: false,
                        ms: 0,
                        tier: tier.into(),
                        error: Some(diag)
                    }
                    .to_json(format, &crate::error::SourceMap::new())
                );
            } else {
                eprint!("{}", diag.render_for_stderr(&crate::error::SourceMap::new(), pretty, no_color));
            }
            return Some(1);
        }
    };
    let dialect = dialect_override.unwrap_or_else(|| crate::py_dialect::Dialect::for_path(&file));
    let start = Instant::now();
    let argv: Vec<String> = std::iter::once(file.clone()).chain(program_args).collect();
    ptl_rt::builtins::set_program_args(argv.clone());
    let mut runtime = Runtime::new(
        CliHost {
            system: SystemHost::default(),
            input: input.as_deref().map(MemoryHost::new),
            output: json.then(String::new),
            no_sleep,
        },
        seed_value,
    );
    // Python runs on the typed engine only when that gives Python's own results.
    let python = dialect == crate::py_dialect::Dialect::Python;
    let mut full = python && !matches!(ptl_py::compile_unless_typed(&source, &[]), Ok(None));
    let prepared: Result<(crate::yukon::TypedProgram, String, Option<crate::py_dialect::Lowering>), crate::error::Diag> =
        match dialect {
            _ if full => Err(crate::error::Diag::new("E126", "")),
            crate::py_dialect::Dialect::Yukon => {
                let checked = crate::yukon::check_typed_program(&source, &file);
                if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
                    Err(d.clone())
                } else {
                    Ok((checked, source.clone(), None))
                }
            }
            crate::py_dialect::Dialect::Python => {
                let mut loader = |p: &std::path::Path| std::fs::read_to_string(p).map_err(|e| e.to_string());
                let mut check = |text: &str| crate::yukon::check_typed_unverified(text, &file, &mut loader);
                match crate::py_dialect::lower_checked(&source, &file, 0, &mut check) {
                    Ok((lowering, checked)) => {
                        if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
                            Err(lowering.python_diag(d, 0))
                        } else {
                            let text = lowering.text.clone();
                            Ok((checked, text, Some(lowering)))
                        }
                    }
                    Err(diags) => Err(diags
                        .into_iter()
                        .find(|d| d.is_error())
                        .unwrap_or_else(|| crate::error::Diag::new("E100", "invalid Python program"))),
                }
            }
        };
    let compile_elapsed = start.elapsed();
    full |= python && prepared.is_err();
    ptl_py::allow_jit(tier == "jit");
    let tier = if full { "python" } else { tier };
    let result = if full { crate::py_dialect::run_python(&source, &file, &argv, &mut runtime.host, seed_value) } else { prepared.and_then(|(checked, run_source, lowering)| {
        let map_err = |d: crate::error::Diag| match &lowering {
            Some(l) => l.python_diag(&d, 0),
            None => d,
        };
        if tier == "jit" {
            #[cfg(feature = "jit")]
            {
                crate::jit::tier::run(&checked.hir, &run_source, &file, &mut runtime, allow_nonfinite)
                    .map_err(map_err)
            }
            #[cfg(not(feature = "jit"))]
            {
                unreachable!()
            }
        } else {
            yukon::compile_hir(&checked.hir, &run_source, &file)
                .map_err(&map_err)
                .and_then(|program| {
                    let mut vm = ptl_vm::Vm::new(&program);
                    vm.max_depth = 1000;
                    vm.allow_nonfinite = allow_nonfinite;
                    vm.truthy = dialect == crate::py_dialect::Dialect::Python;
                    vm.run(&mut runtime)
                        .map_err(|error| map_err(yukon::diagnostic(error, &run_source)))
                })
        }
    })};
    let total_elapsed = start.elapsed();
    let elapsed = total_elapsed.as_millis() as u64;
    let (exit, error) = match result {
        Ok(exit) => (exit, None),
        Err(error) => (1, Some(error)),
    };
    let mut sources = crate::error::SourceMap::new();
    sources.add(&file, &source);
    if json {
        println!(
            "{}",
            Run {
                exit,
                stdout: runtime.host.output.take().unwrap_or_default(),
                stdout_truncated: false,
                ms: elapsed,
                tier: tier.into(),
                error
            }
            .to_json(format, &sources)
        );
    } else {
        if let Some(error) = error {
            eprint!("{}", error.render_for_stderr(&sources, pretty, no_color));
        }
        if show_stats {
            let compile_ms = compile_elapsed.as_secs_f64() * 1000.0;
            let total_ms = total_elapsed.as_secs_f64() * 1000.0;
            let exec_ms = (total_ms - compile_ms).max(0.0);
            eprintln!(
                "stats: total {total_ms:.2} ms (compile {compile_ms:.2} ms, exec {exec_ms:.2} ms) tier={tier} dialect={}",
                dialect.name()
            );
        } else if show_time {
            eprintln!("{elapsed} ms ({tier})");
        }
        let _ = std::io::stdout().flush();
    }
    Some(exit)
}
