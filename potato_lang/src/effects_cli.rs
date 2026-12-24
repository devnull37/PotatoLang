//! `potato effects`: what each function of some Python files can touch, without a run of them.
//!
//! The list comes from the names in the code (`ptl_effects` in the engine). It helps a person or an
//! agent to decide what to allow; the sandbox is what stops the rest.

use crate::error::render::{color_enabled, json_list, Obj, Style};
use crate::mcp::json::{parse, Json};
use crate::sandbox::Dialect;
use crate::sandbox_cli::{flag_name, flag_value, render_error, PolicyArgs};
use crate::verify_cli::{out, module_name, number, quote};
use std::io::IsTerminal;

pub const USAGE: &str = "\
potato effects: list what each function can touch, without a run of the code

Usage: potato effects FILE.py... [--allow LIST] [flags]

The words: read, write (or files for both), network, environment, processes, clock, random,
input, unknown (a module that is not known), anything (code that is made or found while it runs).
A function also has what the functions that it calls have.

  --allow LIST          fail when a function can touch more: --allow files,clock (or --allow none)
  --all                 also list the functions that touch nothing
  --json                print a ptl.effects/1 report

In the code, `from ptl_verify import needs` and `@needs('files')` say what a function can touch at
most; `@needs()` means nothing. The command fails when a function does more.

It reads the code and does not know every object, so it is a help to decide what to allow. A file
or a session that a function gets as an argument counts where it is opened, or by its annotation.
`perhaps` says what a method like `x.get()` can do when nothing shows what `x` is; it does not count
for the limits. The sandbox is what enforces: `potato sandbox` denies files, network, environment
and processes.

Exit codes: 0 good, 1 a function can touch more than `--allow` or `@needs` says, 2 bad usage.
";

/// `potato effects ...`; `None` for other commands.
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("effects") {
        return None;
    }
    Some(run(&args[1..]).unwrap_or_else(|msg| {
        eprintln!("potato effects: {msg}\nTry: potato effects --help");
        2
    }))
}

fn run(args: &[String]) -> Result<i32, String> {
    let (mut paths, mut allow, mut json, mut all, mut no_color) = (vec![], None, false, false, false);
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let flag = flag_name(arg);
        match flag {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(0);
            }
            "--json" if arg == flag => json = true,
            "--all" if arg == flag => all = true,
            "--no-color" if arg == flag => no_color = true,
            "--allow" => {
                let list = flag_value(args, &mut i, flag)?;
                let words = list.split(',').map(str::trim).filter(|w| !w.is_empty() && *w != "none");
                allow.get_or_insert_with(Vec::new).extend(words.map(str::to_string));
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}")),
            _ => paths.push(arg.to_string()),
        }
        i += 1;
    }
    if paths.is_empty() {
        return Err("give a Python file: potato effects shop.py".into());
    }
    let policy = PolicyArgs { fuel: 10_000_000_000, memory_mb: 512, timeout_ms: 60_000, output_kb: 1024, ..PolicyArgs::default() };
    let mut sandbox = policy.sandbox(Dialect::Python);
    let mut modules = vec![];
    for path in &paths {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let module = module_name(path)?;
        if modules.contains(&module) {
            return Err(format!("two files are the same module `{module}`"));
        }
        sandbox = sandbox.with_read_only_file(&format!("{module}.py"), text.into_bytes());
        modules.push(module);
    }
    let names = json_list(modules.iter().map(|m| quote(m)));
    let words = allow.map_or("None".to_string(), |a: Vec<String>| json_list(a.iter().map(|w| quote(w))));
    let r = sandbox.workspace().eval(&format!("__import__('ptl_effects').effects({{name: open(name + '.py').read() for name in {names}}}, {words})"));
    if let Some(e) = &r.error {
        // the command line or a `@needs` has something wrong
        if let Some(text) = e.message.strip_prefix("ValueError: ") {
            return Err(text.to_string());
        }
        eprintln!("{}", render_error("potato effects", e));
        return Ok(1);
    }
    let report = parse(&r.result_json)?;
    let list = report.array().unwrap_or_default();
    let good = list.iter().all(|f| f.get("extra").is_none());
    if json {
        out!("{}", Obj::new().str("schema", "ptl.effects/1").bool("ok", good).raw("functions", &r.result_json).finish());
        return Ok(i32::from(!good));
    }
    let style = Style::new(std::io::stdout().is_terminal() && color_enabled(no_color));
    print(&modules, &paths, list, all, &style);
    Ok(i32::from(!good))
}

fn print(modules: &[String], paths: &[String], list: &[Json], all: bool, s: &Style) {
    let get = |f: &Json, key: &str| f.get(key).and_then(Json::text).unwrap_or_default().to_string();
    let words = |f: &Json, key: &str| f.get(key).and_then(Json::array).map(|w| w.iter().filter_map(Json::text).collect::<Vec<_>>().join(", "));
    let mut over = 0;
    for (module, path) in modules.iter().zip(paths) {
        out!("{}{path}{}", s.bold, s.reset);
        let mut quiet = 0;
        for f in list.iter().filter(|f| get(f, "file") == *module) {
            let effects = f.get("effects").and_then(Json::array).unwrap_or_default();
            let extra = words(f, "extra");
            if effects.is_empty() && f.get("perhaps").is_none() && !all {
                quiet += 1;
                continue;
            }
            let what = if effects.is_empty() { "nothing".into() } else { effects.iter().map(|e| get(e, "effect")).collect::<Vec<_>>().join(", ") };
            out!("  {}{}{}  {}{what}{}", s.bold, get(f, "name"), s.reset, s.cyan, s.reset);
            for e in effects {
                let home = modules.iter().position(|m| *m == get(e, "file")).map_or(path, |at| &paths[at]);
                let via = get(e, "via");
                let via = if via.is_empty() { String::new() } else { format!(", through {via}") };
                out!("    {}{}: {}  ({home}:{}{via}){}", s.dim, get(e, "effect"), get(e, "why"), number(e, "line"), s.reset);
            }
            for e in f.get("perhaps").and_then(Json::array).unwrap_or_default() {
                out!("    {}perhaps {}: when `{}` can be the object of {}{}", s.dim, get(e, "effect"), get(e, "object"), get(e, "via"), s.reset);
            }
            if let Some(extra) = extra {
                over += 1;
                out!("    {}more than it may: {extra}{}", s.red, s.reset);
            }
        }
        if quiet > 0 {
            out!("  {}{quiet} other function{} touch{} nothing{}", s.dim, if quiet == 1 { "" } else { "s" }, if quiet == 1 { "es" } else { "" }, s.reset);
        }
    }
    if over > 0 {
        out!("\n{}{over} function{} can touch more than allowed{}", s.red, if over == 1 { "" } else { "s" }, s.reset);
    }
}
