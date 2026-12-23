//! A6: offline model docs, runnable spec fixtures, grammar exports and project template.
use crate::error::{json_str, envelope::Usage};
use crate::interp::yukon::{Interpreter, Options};
use ptl_rt::builtins::host::MemoryHost;
use std::{fs, path::Path};

pub const LLMS: &str = include_str!("../../docs/llms.txt");
pub const LLMS_FULL: &str = include_str!("../../docs/llms-full.txt");
pub const AGENTS_TEMPLATE: &str = include_str!("../../docs/bundle/AGENTS.template.md");
pub const MAIN_TEMPLATE: &str = include_str!("../../docs/bundle/main.template.ptl");
/// Declarative table mirroring the Yukon expression, statement and type parser.
/// Both exported dialects are generated from this table, with corpus drift checks in CI.
pub const GRAMMAR_TABLE: &str = include_str!("yukon/grammar.gbnf");
const PAGES: &[(&str, &str)] = &[
    ("index", include_str!("../../docs/index.md")),
    ("spec", include_str!("../../docs/spec.md")),
    ("builtins", include_str!("../../docs/builtins.md")),
    ("ml", include_str!("../../docs/ml.md")),
    ("errors", include_str!("../../docs/errors.md")),
    ("codes", include_str!("../../docs/codes.md")),
    ("tools", include_str!("../../docs/tools.md")),
    ("examples/core_01", include_str!("../../docs/examples/core_01.md")),
    ("examples/core_02", include_str!("../../docs/examples/core_02.md")),
    ("examples/core_03", include_str!("../../docs/examples/core_03.md")),
    ("examples/core_04", include_str!("../../docs/examples/core_04.md")),
    ("examples/core_05", include_str!("../../docs/examples/core_05.md")),
    ("examples/core_07", include_str!("../../docs/examples/core_07.md")),
    ("examples/core_08", include_str!("../../docs/examples/core_08.md")),
    ("examples/core_09", include_str!("../../docs/examples/core_09.md")),
    ("examples/core_10", include_str!("../../docs/examples/core_10.md")),
    ("examples/core_11", include_str!("../../docs/examples/core_11.md")),
];
const SECTIONS: &[(&str, &str, &str)] = &[
    ("core", "Core language", crate::SPEC),
    ("builtins", "Builtin signatures", include_str!("../../spec/builtins.md")),
    ("ml", "Tensors and ML", include_str!("../../spec/ml.md")),
    ("errors", "Error codes", include_str!("../../spec/errors.md")),
    ("tools", "Agent tools", include_str!("../../spec/tools.md")),
];
struct Block {
    name: &'static str, section: &'static str, source: &'static str, mode: &'static str,
    code: &'static str, input: &'static str, stdout: &'static str,
}
include!("../../docs/bundle/blocks.rs");
include!("../../docs/bundle/tokens.rs");

pub fn page(name: &str) -> Option<&'static str> {
    let name = name.strip_suffix(".md").unwrap_or(name);
    PAGES.iter().find(|(id, _)| *id == name).map(|(_, text)| *text)
}
pub fn section(name: &str) -> Option<&'static str> {
    SECTIONS.iter().find(|(id, _, _)| *id == name).map(|(_, _, text)| *text)
}
pub fn spec_json(name: &str) -> Option<String> {
    let markdown = section(name)?;
    let sections = SECTIONS.iter().map(|(id, title, _)| {
        let tokens = TOKEN_COUNTS.iter().find(|(key, _)| key == id).map(|(_, n)| *n).unwrap();
        format!("{{\"id\":{},\"title\":{},\"tokens\":{tokens}}}", json_str(id), json_str(title))
    }).collect::<Vec<_>>().join(",");
    Some(format!("{{\"schema\":\"ptl.spec/2\",\"version\":{},\"markdown\":{},\"sections\":[{sections}]}}", json_str(crate::VERSION), json_str(markdown)))
}

#[path = "docs/grammar.rs"]
mod grammar;
pub use grammar::{gbnf, lark};

fn check_block(b: &Block) -> Result<(), String> {
    let file = format!("spec/{}.ptl", b.name);
    let typed = crate::yukon::check_typed_program(b.source, &file);
    if b.mode == "check" {
        return if typed.ok() {Ok(())} else {Err(typed.diags.iter().filter(|d| d.is_error()).map(|d| d.one_line()).collect::<Vec<_>>().join("\n"))};
    }
    if b.mode == "fail" && typed.diags.iter().any(|d| d.is_error() && d.code == b.code) {return Ok(());}
    let mut it = Interpreter::new(MemoryHost::new(b.input), Options::default());
    let result = it.run(b.source, &file);
    if b.mode == "fail" {
        return match result { Err(d) if d.code == b.code => Ok(()), other => Err(format!("expected {}, found {other:?}", b.code)) };
    }
    match result {Ok(0) => {}, Ok(code) => return Err(format!("exit {code}")), Err(d) => return Err(d.one_line())};
    if b.mode == "test" {
        for stmt in &typed.hir.program.body {
            if let crate::yukon::ast::StmtKind::Test {name, ..} = &stmt.kind {
                // Each test gets fresh bindings and RNG, matching potato test.
                let mut fresh = Interpreter::new(MemoryHost::new(b.input), Options::default());
                fresh.run(b.source, &file).map_err(|d| d.one_line())?;
                fresh.run_test(name).map_err(|d| d.one_line())?;
            }
        }
    } else if it.runtime.host.output != b.stdout {
        return Err(format!("stdout: expected {:?}, found {:?}", b.stdout, it.runtime.host.output));
    }
    Ok(())
}
/// Run every published spec block, with its checked input/output or expected diagnostic.
/// No legacy expected-failure list is honored here.
pub fn check_spec(selected: Option<&str>, json: bool) -> i32 {
    let selected = selected.map(str::to_owned);
    let results = std::thread::Builder::new().stack_size(64 * 1024 * 1024).spawn(move || {
        BLOCKS.iter().filter(|b| selected.as_deref().is_none_or(|s| b.section == s))
            .map(|b| (b.name, check_block(b))).collect::<Vec<_>>()
    });
    let results = match results {Ok(thread) => match thread.join() {Ok(r) => r, Err(_) => return 70}, Err(_) => return 70};
    let failed = results.iter().filter(|(_, r)| r.is_err()).count();
    if json {
        let items = results.iter().map(|(name, result)| format!("{{\"name\":{},\"ok\":{},\"error\":{}}}",
            json_str(name), result.is_ok(), result.as_ref().err().map(|e| json_str(e)).unwrap_or("null".into()))).collect::<Vec<_>>().join(",");
        println!("{{\"schema\":\"ptl.spec-check/2\",\"ok\":{},\"passed\":{},\"failed\":{failed},\"blocks\":[{items}]}}", failed == 0, results.len() - failed);
    } else {
        for (name, result) in &results {match result {Ok(()) => println!("PASS {name}"), Err(e) => println!("FAIL {name}: {e}")};}
        println!("{} passed, {failed} failed", results.len() - failed);
    }
    if failed == 0 {0} else {1}
}

pub fn new_project(path: &Path, force: bool) -> Result<(), String> {
    // Refuse an existing destination by default. --force only replaces the two template files.
    if path.exists() && !force {return Err(format!("{} already exists; use --force to replace the template files", path.display()));}
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    let targets = [("main.ptl", MAIN_TEMPLATE), ("AGENTS.md", AGENTS_TEMPLATE)];
    // Preflight both files before changing either.
    for (name, _) in targets {
        let file = path.join(name);
        if file.exists() && !file.is_file() {return Err(format!("{} is not a regular file", file.display()));}
        if fs::symlink_metadata(&file).is_ok_and(|m| m.file_type().is_symlink()) {return Err(format!("{} is a symlink", file.display()));}
    }
    for (name, text) in targets {fs::write(path.join(name), text).map_err(|e| e.to_string())?;}
    Ok(())
}

/// `potato guide`: the agent skill and its cards, in the binary.
const GUIDE: &[(&str, &str)] = &[
    ("skill", include_str!("../../skills/ptl/SKILL.md")),
    ("verify", include_str!("../../skills/ptl/references/verify.md")),
    ("traps", include_str!("../../skills/ptl/references/traps.md")),
    ("limits", include_str!("../../skills/ptl/references/limits.md")),
];

fn guide(args: &[String]) -> i32 {
    match args {
        [] => print!("{}", GUIDE[0].1),
        [topic] if GUIDE.iter().any(|(n, _)| n == topic) => print!("{}", GUIDE.iter().find(|(n, _)| n == topic).map_or("", |g| g.1)),
        [flag] if matches!(flag.as_str(), "-h" | "--help") => println!("potato guide [TOPIC]: how to use potato, for coding agents; works offline\ntopics: {}", topics()),
        [flag, dir] if flag == "--install" => {
            // the skill as files, for agents that read skills from a folder
            let root = Path::new(dir).join("ptl");
            let write = || {
                std::fs::create_dir_all(root.join("references"))?;
                for (name, text) in GUIDE {
                    let path = if *name == "skill" { root.join("SKILL.md") } else { root.join("references").join(format!("{name}.md")) };
                    std::fs::write(path, text)?;
                }
                std::io::Result::Ok(())
            };
            if let Err(e) = write() {
                eprintln!("potato guide: cannot write {}: {e}", root.display());
                return 1;
            }
            println!("wrote {}", root.join("SKILL.md").display());
        }
        _ => {
            eprintln!("potato guide: the topics are {} (or --install SKILLS_DIR)", topics());
            return 2;
        }
    }
    0
}

fn topics() -> String { GUIDE.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ") }

pub fn dispatch(args: &[String]) -> Option<i32> {
    let cmd = args.first()?.as_str();
    if cmd == "guide" {return Some(guide(&args[1..]));}
    if !matches!(cmd, "docs" | "spec" | "new" | "plant") {return None;}
    let json = args.iter().any(|s| s == "--json");
    let usage = |msg: &str| {
        let u = Usage::new(msg, "potato docs --llms|--llms-full|--md PAGE; potato spec [--section core|builtins|ml|errors|tools] [--json|--check|--gbnf|--lark]; potato new NAME");
        if json {println!("{}", u.to_json());} else {eprintln!("{}", u.to_text());} 2
    };
    let mut selection = None;
    let mut check = false;
    let mut force = false;
    let mut name = None;
    let mut i = 1;
    while i < args.len() {
        let flag = args[i].as_str();
        let value = match flag {
            "--section" | "--md" => {i += 1; match args.get(i) {Some(v) => Some(v.as_str()), None => return Some(usage("option needs a value"))}},
            _ => None,
        };
        match flag {
            "--json" => {},
            "--check" if cmd == "spec" => check = true,
            "--force" | "-f" if matches!(cmd, "new" | "plant") => force = true,
            "--section" if cmd == "spec" => {if selection.replace(value.unwrap()).is_some() {return Some(usage("choose one section"));}},
            "--md" if cmd == "docs" => {if selection.replace(value.unwrap()).is_some() {return Some(usage("choose one docs output"));}},
            "--llms" | "--llms-full" if cmd == "docs" => {if selection.replace(flag).is_some() {return Some(usage("choose one docs output"));}},
            "--gbnf" | "--lark" if cmd == "spec" => {if selection.replace(flag).is_some() {return Some(usage("choose one spec output"));}},
            s if s.starts_with("--section=") && cmd == "spec" => {if selection.replace(&s[10..]).is_some() {return Some(usage("choose one section"));}},
            s if !s.starts_with('-') && matches!(cmd, "new" | "plant") => {if name.replace(s).is_some() {return Some(usage("new needs one project name"));}},
            _ => return Some(usage(&format!("unknown {cmd} option {flag}"))),
        }
        i += 1;
    }
    if matches!(cmd, "new" | "plant") {
        let path = Path::new(name.unwrap_or("potato-project"));
        return Some(match new_project(path, force) {
            Ok(()) => {if json {println!("{{\"schema\":\"ptl.new/2\",\"ok\":true,\"path\":{}}}", json_str(&path.to_string_lossy()));} else {println!("Created {}: main.ptl, tests, AGENTS.md", path.display());} 0},
            Err(e) => {if json {println!("{{\"schema\":\"ptl.new/2\",\"ok\":false,\"msg\":{}}}", json_str(&e));} else {eprintln!("{e}");} 3},
        });
    }
    if cmd == "docs" {
        let text = match selection {
            Some("--llms") => Some(LLMS), Some("--llms-full") => Some(LLMS_FULL),
            Some(name) => page(name), None => return Some(usage("choose --llms, --llms-full, or --md PAGE")),
        };
        return Some(match text {
            Some(text) => {if json {println!("{{\"schema\":\"ptl.docs/2\",\"markdown\":{}}}", json_str(text));} else {print!("{text}");} 0},
            None => usage("unknown docs page"),
        });
    }
    let selected = selection.unwrap_or("core");
    if matches!(selected, "--gbnf" | "--lark") {
        if json || check {return Some(usage("grammar exports cannot combine with --json or --check"));}
        print!("{}", if selected == "--gbnf" {gbnf()} else {lark()}); return Some(0);
    }
    let Some(markdown) = section(selected) else {return Some(usage("unknown spec section"));};
    if check {return Some(check_spec(selection, json));}
    if json {println!("{}", spec_json(selected).unwrap());} else {print!("{markdown}");}
    Some(0)
}
