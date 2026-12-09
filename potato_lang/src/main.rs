//! `potato`: the PotatoLang command line. Run it with no arguments for the menu.

use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use potatolang::backends::{self, Target};
use potatolang::fmt::{format_source, open_blocks};
use potatolang::vm::Vm;
use potatolang::parser::{parse_program, parse_program_in, Known};
use potatolang::ast::StmtKind;
use potatolang::value::Value;
use potatolang::error::json_str;
use potatolang::{facts, Io, RunOptions};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/examples.rs"));
}

const TITLE: &str = r#"  ___     _        _       _
 | _ \___| |_ __ _| |_ ___| |   __ _ _ _  __ _
 |  _/ _ \  _/ _` |  _/ _ \ |__/ _` | ' \/ _` |
 |_| \___/\__\__,_|\__\___/____\__,_|_||_\__, |
                                         |___/"#;

// ---------------------------------------------------------------------------------------------
// Colours and messages
// ---------------------------------------------------------------------------------------------

mod race;

#[global_allocator]
static PROFILE_ALLOCATOR: ptl_tensor::profile::Allocator = ptl_tensor::profile::Allocator;

#[derive(Clone, Copy)]
struct Style {
    color: bool,
}

impl Style {
    fn detect(force_off: bool) -> Style {
        let off = force_off || std::env::var_os("NO_COLOR").is_some() || !io::stderr().is_terminal();
        Style { color: !off }
    }
    fn paint(&self, code: &str, s: &str) -> String {
        if self.color {
            format!("\x1b[{}m{}\x1b[0m", code, s)
        } else {
            s.to_string()
        }
    }
    fn gold(&self, s: &str) -> String {
        self.paint("1;33", s)
    }
    fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }
    fn green(&self, s: &str) -> String {
        self.paint("32", s)
    }
    fn red(&self, s: &str) -> String {
        self.paint("1;31", s)
    }
}

fn say(msg: &str) {
    eprintln!("🥔 {}", msg);
}

// ---------------------------------------------------------------------------------------------
// The real-terminal Io
// ---------------------------------------------------------------------------------------------

struct StdIo {
    out: io::Stdout,
    lines: Option<io::Lines<io::StdinLock<'static>>>,
    /// Output not written yet (`potato run` into a file or pipe: one write per 64 KB instead
    /// of one per line). Flushed before input, sleeps and errors, and at the end.
    pending: Option<String>,
}

impl StdIo {
    fn new() -> Self {
        StdIo { out: io::stdout(), lines: None, pending: None }
    }

    /// Buffer the output when stdout is not a terminal (a person watching sees every line).
    fn buffered() -> Self {
        let pending = if io::stdout().is_terminal() { None } else { Some(String::with_capacity(1 << 16)) };
        StdIo { out: io::stdout(), lines: None, pending }
    }

    fn flush_pending(&mut self) {
        if let Some(p) = self.pending.as_mut() {
            if !p.is_empty() {
                let mut o = self.out.lock();
                let _ = o.write_all(p.as_bytes());
                let _ = o.flush();
                p.clear();
            }
        }
    }
}

impl Drop for StdIo {
    fn drop(&mut self) {
        self.flush_pending();
    }
}

impl Io for StdIo {
    fn print(&mut self, text: &str) {
        if let Some(p) = self.pending.as_mut() {
            p.push_str(text);
            if p.len() >= 1 << 16 {
                self.flush_pending();
            }
            return;
        }
        let mut o = self.out.lock();
        let _ = o.write_all(text.as_bytes());
        if !text.ends_with('\n') {
            let _ = o.flush();
        }
    }
    fn read_line(&mut self) -> Option<String> {
        self.flush_pending();
        let _ = self.out.flush();
        let lines = self.lines.get_or_insert_with(|| io::stdin().lock().lines());
        match lines.next() {
            Some(Ok(l)) => Some(l.trim_end_matches('\r').to_string()),
            _ => None,
        }
    }
    fn sleep(&mut self, ms: u64) {
        self.flush_pending();
        let _ = self.out.flush();
        std::thread::sleep(Duration::from_millis(ms));
    }
    fn now_ms(&mut self) -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
    }
}

/// Run `f` on a thread with a big stack, so deeply recursive potato programs have room.
fn with_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(512 * 1024 * 1024).spawn(f).expect("could not start the potato thread").join().unwrap_or_else(|_| process::exit(101))
}

fn read_file(path: &str) -> Result<String, i32> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) => {
            let mut msg = format!("I couldn't open '{}': {}.", path, e);
            if e.kind() == io::ErrorKind::NotFound {
                let dir = Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
                let names: Vec<String> = fs::read_dir(dir)
                    .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".ptl")).collect())
                    .unwrap_or_default();
                let file = Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                if let Some(s) = potatolang::error::suggest(&file, names.iter().map(|s| s.as_str())) {
                    msg = format!("I couldn't find '{}'. Did you mean '{}'?", path, s);
                } else {
                    msg = format!("I couldn't find '{}'.", path);
                }
            }
            say(&msg);
            Err(3)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------------------------

struct RunFlags {
    seed: Option<u64>,
    /// Use the tree-walking interpreter (the reference) instead of the bytecode VM.
    tree: bool,
    /// Print the VM's bytecode instead of running.
    bytecode: bool,
    no_sleep: bool,
    time: bool,
    json: bool,
}

/// An Io for `--json` runs: output is collected, input comes from stdin.
struct JsonIo {
    out: String,
    lines: Option<io::Lines<io::StdinLock<'static>>>,
}

impl Io for JsonIo {
    fn print(&mut self, text: &str) {
        self.out.push_str(text);
    }
    fn read_line(&mut self) -> Option<String> {
        let lines = self.lines.get_or_insert_with(|| io::stdin().lock().lines());
        match lines.next() {
            Some(Ok(l)) => Some(l.trim_end_matches('\r').to_string()),
            _ => None,
        }
    }
    fn sleep(&mut self, _ms: u64) {}
    fn now_ms(&mut self) -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
    }
}

fn json_list(items: &[String]) -> String {
    format!("[{}]", items.join(","))
}

fn cmd_run_source(name: String, src: String, flags: &RunFlags, style: Style) -> i32 {
    let opts = RunOptions { seed: flags.seed, no_sleep: flags.no_sleep || std::env::var("POTATO_NO_SLEEP").map(|v| v == "1").unwrap_or(false), max_depth: 0, tree: flags.tree };
    let show_time = flags.time;
    if flags.bytecode {
        return match parse_program(&src) {
            Ok(prog) => {
                let mut io = StdIo::new();
                match Vm::new(&mut io, Some(0)).disassemble(&prog) {
                    Ok(text) => {
                        print!("{}", text);
                        0
                    }
                    Err(e) => {
                        say(&format!("The VM couldn't compile this program: {}", e.0));
                        1
                    }
                }
            }
            Err(e) => {
                eprint!("{}", e.render(&name, &src, style.color));
                e.exit_code()
            }
        };
    }
    if flags.json {
        // One JSON object: {ok, exit_code, stdout, diagnostics}. Sleeps are skipped.
        return with_big_stack(move || {
            let mut io = JsonIo { out: String::new(), lines: None };
            let r = potatolang::run_program(&src, &mut io, &RunOptions { no_sleep: true, ..opts });
            let (code, diags) = match r {
                Ok(c) => (c, vec![]),
                Err(e) => (e.exit_code(), vec![e.to_json(&name, &src)]),
            };
            println!("{{\"ok\":{},\"exit_code\":{},\"stdout\":{},\"diagnostics\":{}}}", diags.is_empty() && code == 0, code, json_str(&io.out), json_list(&diags));
            code
        });
    }
    with_big_stack(move || {
        let start = Instant::now();
        let mut io = StdIo::buffered();
        let r = potatolang::run_program(&src, &mut io, &opts);
        io.flush_pending();
        let _ = io::stdout().flush();
        match r {
            Ok(code) => {
                if show_time {
                    say(&format!("Done! Your potato cooked in {} ms.", start.elapsed().as_millis()));
                }
                code
            }
            Err(e) => {
                eprint!("{}", e.render(&name, &src, style.color));
                e.exit_code()
            }
        }
    })
}

fn cmd_run(path: &str, flags: &RunFlags, style: Style) -> i32 {
    let src = match read_file(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    cmd_run_source(path.to_string(), src, flags, style)
}

fn cmd_check(paths: &[String], json: bool, style: Style) -> i32 {
    if paths.is_empty() {
        say("Tell me which files to check, like:  potato check main.ptl");
        return 3;
    }
    let mut bad = 0;
    let mut diags = Vec::new();
    for p in paths {
        let src = match read_file(p) {
            Ok(s) => s,
            Err(c) => return c,
        };
        if let Err(e) = parse_program(&src) {
            if json {
                diags.push(e.to_json(p, &src));
            } else {
                eprint!("{}", e.render(p, &src, style.color));
            }
            bad += 1;
        }
    }
    if json {
        println!("{{\"ok\":{},\"files\":{},\"diagnostics\":{}}}", bad == 0, paths.len(), json_list(&diags));
        return if bad == 0 { 0 } else { 2 };
    }
    if bad == 0 {
        let n = paths.len();
        say(&format!("No potato problems found in {} file{}. Ship it.", n, if n == 1 { "" } else { "s" }));
        0
    } else {
        2
    }
}

fn cmd_fmt(paths: &[String], check_only: bool, to_stdout: bool, style: Style) -> i32 {
    if paths.is_empty() {
        say("Tell me which files to format, like:  potato fmt main.ptl");
        return 3;
    }
    let mut code = 0;
    for p in paths {
        let src = match read_file(p) {
            Ok(s) => s,
            Err(c) => return c,
        };
        match format_source(&src) {
            Ok(out) => {
                if to_stdout {
                    print!("{}", out);
                } else if check_only {
                    if out != src {
                        say(&format!("{} is not in canonical form. Run:  potato fmt {}", p, p));
                        code = 1;
                    }
                } else if out != src {
                    if let Err(e) = fs::write(p, &out) {
                        say(&format!("I couldn't write '{}': {}", p, e));
                        return 3;
                    }
                    say(&format!("Formatted {}. Every line is in its proper row now.", p));
                } else {
                    say(&format!("{} was already formatted.", p));
                }
            }
            Err(e) => {
                eprint!("{}", e.render(p, &src, style.color));
                code = 2;
            }
        }
    }
    code
}

fn tool_exists(tool: &str) -> bool {
    Command::new(tool).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn python_cmd() -> &'static str {
    if tool_exists("python3") {
        "python3"
    } else {
        "python"
    }
}

struct BakeFlags {
    target: Option<Target>,
    out: Option<String>,
    run: bool,
    to_stdout: bool,
    keep: bool,
    /// `--to exe`: bake to assembly, then assemble and link a native program.
    native: bool,
}

impl BakeFlags {
    fn new() -> Self {
        BakeFlags { target: None, out: None, run: false, to_stdout: false, keep: false, native: false }
    }
}

/// Assemble and link a baked `.s` file into a native Linux program. Returns the program path.
fn build_native(s_path: &Path, bin: &Path) -> Result<PathBuf, String> {
    if !(cfg!(target_os = "linux") && cfg!(target_arch = "x86_64")) {
        return Err(format!("The x86-64 baker makes Linux programs, and this machine is not x86-64 Linux. Copy {} to one and run:  as {} -o x.o && ld -z noseparate-code --gc-sections -s -e _start x.o -o x", s_path.display(), s_path.display()));
    }
    for tool in ["as", "ld"] {
        if !tool_exists(tool) {
            return Err(format!("I need '{}' (from GNU binutils) to finish the x86-64 bake, but it isn't installed. Try:  sudo apt install binutils", tool));
        }
    }
    let obj = bin.with_extension("o");
    let fill = |a: &&str| a.replace("{src}", &s_path.to_string_lossy()).replace("{obj}", &obj.to_string_lossy()).replace("{out}", &bin.to_string_lossy());
    let asm_args: Vec<String> = backends::asm::ASSEMBLE_ARGS.iter().map(fill).collect();
    let o = Command::new("as").args(&asm_args).output().map_err(|e| format!("I couldn't start 'as': {}", e))?;
    if !o.status.success() {
        return Err(format!("The assembler wasn't happy with the baked code. That's my fault, not yours. Please report it!\n{}", String::from_utf8_lossy(&o.stderr).lines().take(12).collect::<Vec<_>>().join("\n")));
    }
    let link_args: Vec<String> = backends::asm::LINK_ARGS.iter().map(fill).collect();
    let o = Command::new("ld").args(&link_args).output().map_err(|e| format!("I couldn't start 'ld': {}", e))?;
    let _ = fs::remove_file(&obj);
    if !o.status.success() {
        return Err(format!("The linker wasn't happy with the baked code. That's my fault, not yours. Please report it!\n{}", String::from_utf8_lossy(&o.stderr).lines().take(12).collect::<Vec<_>>().join("\n")));
    }
    Ok(if bin.is_absolute() || bin.components().count() > 1 { bin.to_path_buf() } else { Path::new(".").join(bin) })
}

fn cmd_bake(path: &str, flags: &BakeFlags, style: Style) -> i32 {
    let src = match read_file(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let target = if flags.native {
        Target::Asm
    } else {
        flags.target.or_else(|| flags.out.as_deref().and_then(|o| Target::from_extension(Path::new(o).extension()?.to_str()?))).unwrap_or(Target::Rust)
    };
    let prog = match parse_program(&src) {
        Ok(p) => p,
        Err(e) => {
            eprint!("{}", e.render(path, &src, style.color));
            return 2;
        }
    };
    let file_name = Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
    let code = backends::bake_with_source(&prog, target, &file_name, Some(&src));
    if flags.to_stdout {
        print!("{}", code);
        return 0;
    }
    // For `--to exe`, -o names the program; the .s file sits next to it.
    let bin_path = flags.out.as_ref().filter(|_| flags.native).map(PathBuf::from).unwrap_or_else(|| Path::new(path).with_extension(""));
    let out_path = if flags.native {
        let mut p = bin_path.clone().into_os_string();
        p.push(".s");
        PathBuf::from(p)
    } else {
        match &flags.out {
            Some(o) => PathBuf::from(o),
            None => Path::new(path).with_extension(target.extension()),
        }
    };
    if let Err(e) = fs::write(&out_path, &code) {
        say(&format!("I couldn't write '{}': {}", out_path.display(), e));
        return 3;
    }
    let lines = code.lines().count();
    if !flags.native {
        say(&format!("Baked {} into {} -> {} ({} lines).", path, target.name(), out_path.display(), lines));
    }
    if !flags.run && !flags.native {
        let how = match target {
            Target::Rust => format!("rustc -O {} && ./{}", out_path.display(), out_path.with_extension("").display()),
            Target::Js => format!("node {}", out_path.display()),
            Target::Python => format!("{} {}", python_cmd(), out_path.display()),
            Target::Asm => {
                let stem = out_path.with_extension("");
                format!("as {} -o {}.o && ld -z noseparate-code --gc-sections -s -e _start {}.o -o {} && ./{}   (or: potato bake {} --to exe)", out_path.display(), stem.display(), stem.display(), stem.display(), stem.display(), path)
            }
        };
        say(&format!("Run it with:  {}", style.dim(&how)));
        return 0;
    }
    let status = match target {
        Target::Asm => {
            let bin = match build_native(&out_path, &bin_path) {
                Ok(b) => b,
                Err(msg) => {
                    say(&msg);
                    return 4;
                }
            };
            let size = fs::metadata(&bin).map(|m| m.len()).unwrap_or(0);
            if flags.native {
                say(&format!(
                    "Cooked {} into a native x86-64 program -> {} ({} bytes, {} lines of assembly, no libc).",
                    path,
                    bin.display(),
                    size,
                    lines
                ));
                if !flags.keep {
                    let _ = fs::remove_file(&out_path);
                } else {
                    say(&format!("The assembly is in {}.", out_path.display()));
                }
                if !flags.run {
                    say(&format!("Run it with:  {}", style.dim(&bin.display().to_string())));
                    return 0;
                }
            }
            let r = Command::new(&bin).status();
            if !flags.native && !flags.keep {
                let _ = fs::remove_file(&bin);
            }
            r
        }
        Target::Rust => {
            if !tool_exists("rustc") {
                say("I need rustc to finish baking, but it isn't installed. Get it from https://rustup.rs, or try --to js instead.");
                return 4;
            }
            let bin = out_path.with_extension(if cfg!(windows) { "exe" } else { "" });
            say("Compiling with rustc...");
            let c = Command::new("rustc").arg("-O").arg(&out_path).arg("-o").arg(&bin).status();
            match c {
                Ok(s) if s.success() => {}
                _ => {
                    say("rustc wasn't happy with the baked code. That's my fault, not yours. Please report it!");
                    return 4;
                }
            }
            let bin_run = if bin.is_absolute() || bin.components().count() > 1 { bin.clone() } else { Path::new(".").join(&bin) };
            let r = Command::new(&bin_run).status();
            if !flags.keep {
                let _ = fs::remove_file(&bin);
                let _ = fs::remove_file(bin.with_extension("pdb"));
            }
            r
        }
        Target::Js => {
            if !tool_exists("node") {
                say("I need node to run JavaScript, but it isn't installed. Get it from https://nodejs.org.");
                return 4;
            }
            Command::new("node").arg(&out_path).status()
        }
        Target::Python => {
            let py = python_cmd();
            if !tool_exists(py) {
                say("I need python3 to run Python, but it isn't installed.");
                return 4;
            }
            Command::new(py).arg(&out_path).status()
        }
    };
    if !flags.native && !flags.keep && flags.out.is_none() {
        let _ = fs::remove_file(&out_path);
    }
    match status {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            say(&format!("I couldn't run the baked program: {}", e));
            4
        }
    }
}

fn cmd_test(path: &str, json: bool, seed: u64, tree: bool, style: Style) -> i32 {
    let src = match read_file(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let name = path.to_string();
    with_big_stack(move || {
        let prog = match parse_program(&src) {
            Ok(p) => p,
            Err(e) => {
                if json {
                    println!("{{\"ok\":false,\"passed\":0,\"failed\":0,\"tests\":[],\"diagnostics\":[{}]}}", e.to_json(&name, &src));
                } else {
                    eprint!("{}", e.render(&name, &src, style.color));
                }
                return 2;
            }
        };
        let report = potatolang::testing::run_tests_with(&prog, "", seed, tree);
        let code = if report.ok() { 0 } else { 1 };
        if json {
            let tests: Vec<String> = report
                .results
                .iter()
                .map(|r| {
                    format!(
                        "{{\"name\":{},\"line\":{},\"ok\":{},\"output\":{},\"diagnostic\":{}}}",
                        json_str(&r.name),
                        r.line,
                        r.ok,
                        json_str(&r.output),
                        r.error.as_ref().map(|e| e.to_json(&name, &src)).unwrap_or_else(|| "null".into())
                    )
                })
                .collect();
            let diags: Vec<String> = report.setup_error.iter().map(|e| e.to_json(&name, &src)).collect();
            println!(
                "{{\"ok\":{},\"passed\":{},\"failed\":{},\"tests\":{},\"diagnostics\":{}}}",
                report.ok(),
                report.passed(),
                report.failed(),
                json_list(&tests),
                json_list(&diags)
            );
            return code;
        }
        if let Some(e) = &report.setup_error {
            say("The top level of the program had a problem before the tests ran:");
            eprint!("{}", e.render(&name, &src, style.color));
        }
        if report.results.is_empty() {
            say(&format!("{} has no tests. Add one like:  test \"it works\" ... end", name));
            return code;
        }
        for r in &report.results {
            if r.ok {
                println!("{} test \"{}\"", style.green("ok  "), r.name);
            } else {
                println!("{} test \"{}\"", style.red("FAIL"), r.name);
                if !r.output.is_empty() {
                    print!("{}", r.output);
                    if !r.output.ends_with('\n') {
                        println!();
                    }
                }
                if let Some(e) = &r.error {
                    eprint!("{}", e.render(&name, &src, style.color));
                }
            }
        }
        let (p, f) = (report.passed(), report.failed());
        if f == 0 {
            say(&format!("{} test{} passed. Fresh out of the oven.", p, if p == 1 { "" } else { "s" }));
        } else {
            say(&format!("{} passed, {} failed.", p, f));
        }
        code
    })
}

fn cmd_migrate(path: &str, out: Option<&str>, style: Style) -> i32 {
    let src = match read_file(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let m = match potatolang::migrate::migrate(&src) {
        Ok(m) => m,
        Err(e) => {
            say("I couldn't migrate this PotatoLang 1.x or 2.0-alpha program:");
            eprint!("{}", e.render(path, &src, style.color));
            return 1;
        }
    };
    for (line, note) in &m.notes {
        if *line > 0 {
            say(&format!("note: {} line {}: {}", path, line, note));
        } else {
            say(&format!("note: {}: {}", path, note));
        }
    }
    let checked = potatolang::yukon::check_typed_program(&m.source, out.unwrap_or("migrated.ptl"));
    for d in checked.diags.iter().filter(|d| d.is_error()) {
        say(&d.one_line());
    }
    if !checked.ok() { return 1; }
    match out {
        Some(o) => {
            if let Err(e) = fs::write(o, &m.source) {
                say(&format!("I couldn't write '{}': {}", o, e));
                return 1;
            }
            say(&format!("Migrated {} to PotatoLang 2.0 -> {}", path, o));
        }
        None => print!("{}", m.source),
    }
    0
}

fn cmd_new(name: Option<&str>, force: bool) -> i32 {
    let path = Path::new(name.unwrap_or("potato-project"));
    match potatolang::docs::new_project(path, force) {
        Ok(()) => { say(&format!("Planted {}. Run: potato run {}/main.ptl", path.display(), path.display())); 0 }
        Err(e) => { say(&e); 3 }
    }
}

fn example_description(name: &str, src: &str) -> String {
    match name {
        "hello" => return "The classic Hello World (the template that 'potato new' plants)".into(),
        "legacy_math" => return "The original 2024 main.ptl, migrated to 2.0 and still printing 15 5 50 2 0".into(),
        _ => {}
    }
    src.lines()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().trim_start_matches('#').trim_start_matches("//").trim().to_string())
        .unwrap_or_default()
}

fn cmd_examples(name: Option<&str>, show: bool, copy: bool, flags: &RunFlags, style: Style) -> i32 {
    let list = embedded::EXAMPLES;
    match name {
        None => {
            println!("{}", style.gold(&format!("🥔 {} examples in the sack:", list.len())));
            for (n, src, _) in list {
                println!("  {:<20} {}", style.green(n), example_description(n, src));
            }
            println!();
            println!("{}", style.dim("Run one:  potato examples fizzmash     Show it: --show     Copy it here: --copy"));
            0
        }
        Some(n) => {
            let n = n.trim_end_matches(".ptl");
            match list.iter().find(|(x, _, _)| *x == n) {
                Some((name, src, _)) => {
                    if show {
                        print!("{}", src);
                        0
                    } else if copy {
                        let path = format!("{}.ptl", name);
                        if Path::new(&path).exists() {
                            say(&format!("{} already exists here, so I left it alone.", path));
                            return 3;
                        }
                        let _ = fs::write(&path, src);
                        say(&format!("Copied {} here. Run it with:  potato run {}", path, path));
                        0
                    } else {
                        cmd_run_source(format!("{}.ptl", name), src.to_string(), flags, style)
                    }
                }
                None => {
                    let hint = potatolang::error::suggest(n, list.iter().map(|(x, _, _)| *x)).map(|s| format!(" Did you mean '{}'?", s)).unwrap_or_default();
                    say(&format!("There's no example called '{}'.{} Try:  potato examples", n, hint));
                    3
                }
            }
        }
    }
}

fn random_fact() -> &'static str {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7);
    let mut rng = potatolang::value::Rng::new(t);
    facts::FACTS[rng.range(0, facts::FACTS.len() as i64 - 1) as usize]
}

// ---------------------------------------------------------------------------------------------
// REPL
// ---------------------------------------------------------------------------------------------

fn cmd_repl(style: Style) -> i32 {
    with_big_stack(move || repl(style))
}

fn repl(style: Style) -> i32 {
    println!("{}", style.gold(&format!("🥔 {}", potatolang::version_line())));
    println!("Welcome to the REPL. Type a line and press Enter. Blocks keep going until you close them.");
    println!("{}", style.dim("Commands: :help  :vars  :funcs  :reset  :quit (or 'bye')"));
    let mut io = StdIo::new();
    let mut known = Known::default();
    let mut interp = Vm::new(&mut io, None);
    let stdin = io::stdin();
    let mut buf = String::new();
    loop {
        let prompt = if buf.is_empty() { "potato> " } else { "....... " };
        print!("{}", style.gold(prompt));
        let _ = io::stdout().flush();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
            println!();
            break;
        }
        let line = line.trim_end_matches(['\n', '\r']).to_string();
        if buf.is_empty() {
            match line.trim() {
                ":quit" | ":q" | "bye" | "exit" => break,
                ":help" => {
                    println!("Type any PotatoLang statement, like:  say \"hi\"  or  var x = 5");
                    println!("Type an expression to see its value, like:  x * 2");
                    println!("Built-in functions:");
                    for b in potatolang::builtins::BUILTINS {
                        println!("  {}", b.doc);
                    }
                    continue;
                }
                ":vars" => {
                    let names = interp.global_values();
                    if names.is_empty() {
                        println!("{}", style.dim("No variables yet. Plant one with: var x = 5"));
                    }
                    for (k, v) in names {
                        println!("  {} = {}", style.green(&k), v.repr());
                    }
                    continue;
                }
                ":funcs" => {
                    let mut names: Vec<_> = interp.functions().iter().map(|(n, ps)| format!("{}({})", n, ps.join(", "))).collect();
                    names.sort();
                    if names.is_empty() {
                        println!("{}", style.dim("No functions yet."));
                    }
                    for n in names {
                        println!("  {}", n);
                    }
                    continue;
                }
                ":reset" => {
                    interp.reset();
                    known = Known::default();
                    println!("{}", style.dim("Fresh field. Everything is forgotten."));
                    continue;
                }
                _ => {}
            }
        }
        buf.push_str(&line);
        buf.push('\n');
        if open_blocks(&buf) > 0 {
            continue;
        }
        let src = std::mem::take(&mut buf);
        if src.trim().is_empty() {
            continue;
        }
        let single = !src.trim_end().contains('\n');
        match parse_program_in(&src, &known) {
            Ok(prog) => {
                for f in &prog.funcs {
                    known.funcs.insert(f.name.clone(), f.params.len());
                }
                for s in &prog.stmts {
                    if let StmtKind::NewVar { name, mutable, .. } = &s.kind {
                        known.globals.insert(name.clone(), *mutable);
                    }
                }
                for g in &prog.globals {
                    known.globals.entry(g.clone()).or_insert(true);
                }
                // A single function call: show what it gives back.
                if single && prog.funcs.is_empty() && prog.stmts.len() == 1 {
                    if let StmtKind::Call(e) = &prog.stmts[0].kind {
                        match interp.eval(e) {
                            Ok(Ok(Value::Nothing)) => {}
                            Ok(Ok(v)) => println!("{}", style.green(&v.repr())),
                            Ok(Err(code)) => println!("{}", style.dim(&format!("(the program asked to exit with code {})", code))),
                            Err(err) => eprint!("{}", err.render("repl", &src, style.color)),
                        }
                        continue;
                    }
                }
                match interp.run(&prog) {
                    Ok(code) if code != 0 => println!("{}", style.dim(&format!("(the program asked to exit with code {})", code))),
                    Ok(_) => {}
                    Err(e) => eprint!("{}", e.render("repl", &src, style.color)),
                }
            }
            Err(e) => {
                // Not a statement? Maybe it's an expression: show its value.
                if single {
                    let wrapped = format!("let __repl__ = {}", src.trim());
                    if let Ok(prog) = parse_program_in(&wrapped, &known) {
                        match interp.run(&prog) {
                            Ok(_) => {
                                if let Some(v) = interp.take_global("__repl__") {
                                    println!("{}", style.green(&v.repr()));
                                }
                            }
                            Err(err) => eprint!("{}", err.render("repl", &wrapped, style.color)),
                        }
                        continue;
                    }
                }
                eprint!("{}", e.render("repl", &src, style.color));
            }
        }
    }
    println!("🥔 Bye! Don't forget to water your variables.");
    0
}

// ---------------------------------------------------------------------------------------------
// The menu (the fun front door)
// ---------------------------------------------------------------------------------------------

fn banner(style: Style) -> String {
    let spud: Vec<&str> = facts::SPUD.trim_matches('\n').lines().collect();
    let title: Vec<&str> = TITLE.lines().collect();
    let mut out = String::new();
    for i in 0..spud.len().max(title.len() + 3) {
        let left = spud.get(i).copied().unwrap_or("");
        let right = if i < title.len() {
            style.gold(title[i])
        } else if i == title.len() + 1 {
            style.gold(&format!("PotatoLang {} \"{}\"", potatolang::VERSION, potatolang::CODENAME))
        } else if i == title.len() + 2 {
            style.dim(potatolang::TAGLINE)
        } else {
            String::new()
        };
        out.push_str(&format!("{:<22}{}\n", left, right).trim_end().to_string());
        out.push('\n');
    }
    out
}

fn ask_line(prompt: &str) -> Option<String> {
    print!("{}", prompt);
    let _ = io::stdout().flush();
    let mut s = String::new();
    if io::stdin().lock().read_line(&mut s).ok()? == 0 {
        return None;
    }
    Some(s.trim().to_string())
}

fn menu(style: Style) -> i32 {
    print!("{}", banner(style));
    let flags = RunFlags { seed: None, no_sleep: false, time: true, json: false, tree: false, bytecode: false };
    loop {
        println!();
        println!("  {}", style.gold("What would you like to do?"));
        println!("    1. Plant a Yukon project (potato-project/)");
        println!("    2. Run a .ptl file");
        println!("    3. Bake a .ptl file into Rust / JavaScript / Python / x86-64");
        println!("    4. Open the REPL");
        println!("    5. Browse the examples");
        println!("    6. Tell me a potato fact");
        println!("    7. Leave");
        let choice = match ask_line(&format!("  {}", style.gold("potato> "))) {
            Some(c) => c,
            None => {
                println!();
                return 0;
            }
        };
        match choice.as_str() {
            "1" => {
                let force = Path::new("potato-project").exists() && ask_line("  potato-project already exists. Replace the template files? (y/N) ").map(|a| a.eq_ignore_ascii_case("y")).unwrap_or(false);
                cmd_new(None, force);
            }
            "2" => {
                let f = ask_line("  Which file? [main.ptl] ").unwrap_or_default();
                let f = if f.is_empty() { "main.ptl".to_string() } else { f };
                cmd_run(&f, &flags, style);
            }
            "3" => {
                let f = ask_line("  Which file? [main.ptl] ").unwrap_or_default();
                let f = if f.is_empty() { "main.ptl".to_string() } else { f };
                let t = ask_line("  Into what? 1) Rust (and run it, the classic)  2) JavaScript  3) Python  4) a native x86-64 program  [1] ").unwrap_or_default();
                let mut bake = BakeFlags::new();
                match t.as_str() {
                    "2" | "js" | "javascript" => bake.target = Some(Target::Js),
                    "3" | "py" | "python" => bake.target = Some(Target::Python),
                    "4" | "asm" | "exe" | "native" => bake.native = true,
                    _ => {
                        bake.target = Some(Target::Rust);
                        bake.run = true;
                    }
                }
                cmd_bake(&f, &bake, style);
            }
            "4" => {
                cmd_repl(style);
            }
            "5" => {
                cmd_examples(None, false, false, &flags, style);
                let n = ask_line("  Which one should I run? (Enter to skip) ").unwrap_or_default();
                if !n.is_empty() {
                    cmd_examples(Some(&n), false, false, &flags, style);
                }
            }
            "6" => println!("  🥔 {}", random_fact()),
            "7" | "q" | "quit" | "exit" | "bye" => {
                println!("  🥔 Bye! Don't forget to water your variables.");
                return 0;
            }
            "potato" | "spud" => {
                println!("  🥔 You said the magic word.");
                println!("  🥔 {}", random_fact());
            }
            "" => {}
            _ => println!("  🥔 That's not on the menu. Pick a number from 1 to 7."),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Argument parsing
// ---------------------------------------------------------------------------------------------

fn usage(style: Style) {
    println!("{}", style.gold(&format!("🥔 {}", potatolang::version_line())));
    println!();
    println!("Usage:");
    println!("  potato                          the menu (the fun front door)");
    println!("  potato run <file> [options]     run a program (--json: one JSON result)");
    println!("  potato <file.ptl>               same as run");
    println!("  potato test <file> [--json]     run the program's test blocks");
    println!("  potato check <file>... [--json] look for problems without running anything");
    println!("                                  (--dialect py|ptl|auto; .py files check as Python)");
    println!("  potato sandbox [file | -e CODE | -] [--fuel n] [--memory-mb n] [--timeout-ms n]");
    println!("                                  run Python or ptl with no ambient authority and hard");
    println!("                                  budgets; --mount, --allow-host, --input, --receipt");
    println!("  potato fmt <file>... [--check]  rewrite programs in the one canonical form");
    println!("  potato outline <file> [--json] symbols, signatures and guarded-edit hashes");
    println!("  potato show [file::]SYMBOL [--json]   one symbol's source (--file FILE)");
    println!("  potato edit --json < request   apply an atomic, guarded symbol/text edit");
    println!("  potato spec                     the whole language on one page (--section, --check, --gbnf, --lark)");
    println!("  potato docs --llms|--llms-full|--md PAGE   offline model docs");
    println!("  potato explain CODE [--json]    diagnostic explanation and wrong/right examples");
    println!("  potato migrate <old.ptl> [-o new.ptl]   rewrite 1.x or 2.0-alpha in Yukon syntax");
    println!("  potato bake <file> --to rust|js|python|asm [-o out] [--run] [--stdout]");
    println!("                                  bake (transpile) a program into another language");
    println!("  potato bake <file> --to exe     compile optimizing C with gcc -O3 -march=native");
    println!("  potato profile <file> [--tier vm|jit] [--json | --speedscope [FILE]]");
    println!("  potato race <file> [--seed n] [--json]   compare interp/VM/JIT/asm");
    println!("  potato repl --json [--keep NAME] JSON-lines Yukon session");
    println!("  potato mcp                      opt-in agent MCP server on stdio");
    println!("  potato code-mode [policy flags] Code Mode MCP server on stdio: run_code, check_code,");
    println!("                                  sandbox_info (--tools-manifest FILE for host tools)");
    println!("  potato lsp                      language server (LSP) on stdio");
    println!("  potato new [name] [--force]     create a Yukon project with main.ptl, tests and AGENTS.md");
    println!("  potato examples [name]          list the bundled examples, or run one (--show, --copy)");
    println!("  potato fact                     one true potato fact");
    println!("  potato --version");
    println!();
    println!("Run options:");
    println!("  --seed <n>      make random numbers repeatable");
    println!("  --no-sleep      skip every sleep (also: POTATO_NO_SLEEP=1)");
    println!("  --time          say how long the program took");
    println!("  --tree          use the tree-walking interpreter (the reference) instead of the VM");
    println!("  --bytecode      show the VM's bytecode instead of running");
    println!("  --json          machine-readable output (run, check, test)");
    println!("  --no-color      plain output (also: NO_COLOR=1)");
    println!();
    println!("{}", style.dim("Language: potato spec  (or SPEC.md and LANGUAGE.md in https://github.com/devnull37/PotatoLang)"));
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let no_color = raw.iter().any(|a| a == "--no-color");
    let style = Style::detect(no_color);
    let args: Vec<String> = raw.into_iter().filter(|a| a != "--no-color").collect();
    process::exit(dispatch(args, style));
}

fn dispatch(mut args: Vec<String>, style: Style) -> i32 {
    // `potato FILE` is `potato run FILE`: the default entry point is Yukon, not the legacy runner.
    if let Some(first) = args.first() {
        if !first.starts_with('-') && (first.ends_with(".ptl") || Path::new(first).is_file()) && !matches!(first.as_str(), "run" | "test" | "check" | "fmt" | "bake" | "race" | "migrate" | "sandbox" | "code-mode") {
            args.insert(0, "run".into());
        }
    }
    #[cfg(feature = "jit")]
    if let Some(code) = potatolang::backends::c::dispatch(&args) { return code; }
    if let Some(code) = potatolang::backends::asm::dispatch(&args) { return code; }
    if let Some(code) = potatolang::profiler::dispatch(&args) { return code; }
    if let Some(code) = potatolang::tier_race::dispatch(&args) { return code; }
    if let Some(code) = potatolang::mcp::dispatch(&args) { return code; }
    if let Some(code) = potatolang::sandbox_cli::dispatch(&args) { return code; }
    if let Some(code) = potatolang::code_mode::dispatch(&args) { return code; }
    if let Some(code) = potatolang::lsp::dispatch(&args) { return code; }
    if let Some(code) = potatolang::pkg::dispatch(&args) { return code; }
    if let Some(code) = potatolang::testing::cli::dispatch(&args) { return code; }
    if let Some(code) = potatolang::interp::yukon::repl::dispatch(&args) {
        return code;
    }
    if let Some(code) = potatolang::yukon::type_cli::dispatch(&args) {
        return code;
    }
    if let Some(code) = potatolang::vm::yukon_cli::dispatch(&args) {
        return code;
    }
    if let Some(code) = potatolang::interp::yukon_cli::dispatch(&args) {
        return code;
    }
    if let Some(code) = potatolang::agent::dispatch(&args) {
        return code;
    }
    if let Some(code) = potatolang::docs::dispatch(&args) { return code; }
    if args.is_empty() {
        return menu(style);
    }
    let cmd = args[0].as_str();
    let rest = &args[1..];

    // A1 owns explanations; A6 dispatches the spec and docs bundle above.
    if cmd == "explain" { return potatolang::error::registry::cmd_explain(rest); }

    // Shared flag parsing.
    let mut positional: Vec<String> = Vec::new();
    let mut run = RunFlags { seed: None, no_sleep: false, time: false, json: false, tree: false, bytecode: false };
    let mut bake = BakeFlags::new();
    let mut force = false;
    let mut json = false;
    let mut check_only = false;
    let mut show = false;
    let mut copy = false;
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i].as_str();
        let mut value = || -> Option<String> {
            i += 1;
            rest.get(i).cloned()
        };
        match a {
            "--seed" => match value().and_then(|v| v.parse().ok()) {
                Some(s) => run.seed = Some(s),
                None => {
                    say("--seed needs a whole number, like --seed 42");
                    return 3;
                }
            },
            "--no-sleep" => run.no_sleep = true,
            "--time" => run.time = true,
            "--tree" => run.tree = true,
            "--bytecode" => run.bytecode = true,
            "--to" | "-t" => {
                let v = value();
                match v.as_deref() {
                    Some("exe" | "native" | "binary" | "bin" | "elf") => bake.native = true,
                    other => match other.and_then(Target::parse) {
                        Some(t) => bake.target = Some(t),
                        None => {
                            say("--to needs one of: rust, js, python, asm, exe");
                            return 3;
                        }
                    },
                }
            }
            "-o" | "--out" => bake.out = value(),
            "--run" => bake.run = true,
            "--stdout" => bake.to_stdout = true,
            "--keep" => bake.keep = true,
            "--force" | "-f" => force = true,
            "--json" => {
                json = true;
                run.json = true;
            }
            "--check" => check_only = true,
            "--show" => show = true,
            "--copy" => copy = true,
            _ if a.starts_with("--") => {
                say(&format!("I don't know the option '{}'. Try:  potato help", a));
                return 3;
            }
            _ => positional.push(a.to_string()),
        }
        i += 1;
    }

    let need_file = |what: &str| -> i32 {
        say(&format!("Tell me which file to {}, like:  potato {} main.ptl", what, what));
        3
    };

    match cmd {
        "run" => match positional.first() {
            Some(f) => cmd_run(f, &run, style),
            None => need_file("run"),
        },
        "bake" | "build" | "transpile" | "compile" => match positional.first() {
            Some(f) => cmd_bake(f, &bake, style),
            None => need_file("bake"),
        },
        "race" => match positional.first() {
            Some(f) => race::cmd_race(f, run.seed.unwrap_or(42), json, style),
            None => need_file("race"),
        },
        "check" => cmd_check(&positional, json, style),
        "fmt" => cmd_fmt(&positional, check_only, bake.to_stdout, style),
        "test" => match positional.first() {
            Some(f) => cmd_test(f, json, run.seed.unwrap_or(42), run.tree, style),
            None => need_file("test"),
        },
        "migrate" => match positional.first() {
            Some(f) => cmd_migrate(f, bake.out.as_deref(), style),
            None => need_file("migrate"),
        },
        "spec" => {
            print!("{}", potatolang::SPEC);
            0
        }
        "repl" => cmd_repl(style),
        "new" | "plant" => cmd_new(positional.first().map(|s| s.as_str()), force),
        "examples" | "example" => cmd_examples(positional.first().map(|s| s.as_str()), show, copy, &RunFlags { no_sleep: run.no_sleep, seed: run.seed, time: false, json: false, tree: run.tree, bytecode: false }, style),
        "fact" | "facts" => {
            println!("🥔 {}", random_fact());
            0
        }
        "--version" | "-V" | "version" => {
            print!("{}", banner(style));
            println!("commit {} - built {} (UTC)", env!("PTL_GIT_COMMIT"), env!("PTL_BUILD_DATE"));
            0
        }
        "--help" | "-h" | "help" => {
            usage(style);
            0
        }
        _ if cmd.ends_with(".ptl") || Path::new(cmd).is_file() => {
            let mut flags = run;
            if flags.seed.is_none() {
                flags.seed = None;
            }
            cmd_run(cmd, &flags, style)
        }
        _ => {
            let cmds = ["run", "test", "check", "fmt", "spec", "docs", "explain", "migrate", "bake", "race", "repl", "mcp", "code-mode", "sandbox", "lsp", "new", "examples", "fact", "help"];
            let hint = potatolang::error::suggest(cmd, cmds.iter().copied()).map(|s| format!(" Did you mean '{}'?", s)).unwrap_or_default();
            say(&format!("I don't know the command '{}'.{} Try:  potato help", cmd, hint));
            let _ = style.red("");
            3
        }
    }
}
