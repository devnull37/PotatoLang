//! `potato`: the PotatoLang command line. Run it with no arguments for the menu.

use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use potatolang::backends::{self, Target};
use potatolang::fmt::format_source;
use potatolang::vm::Vm;
use potatolang::parser::parse_program;
use potatolang::error::json_str;
use potatolang::sandbox::{Dialect, Sandbox, SandboxPolicy, SandboxWorkspace};
use potatolang::{facts, Io, RunOptions};
use ptl_rt::sandbox::CapabilityPolicy;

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
        let clicolor_zero = std::env::var("CLICOLOR").ok().as_deref() == Some("0");
        let off = force_off || clicolor_zero || std::env::var_os("NO_COLOR").is_some() || !io::stderr().is_terminal();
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
    fn cyan(&self, s: &str) -> String {
        self.paint("36", s)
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
        if p.ends_with(".py") {
            say(&format!("{p}: potato fmt formats .ptl files; Python (.py) files are left unchanged."));
            continue;
        }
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
// Interactive REPL (SandboxWorkspace + zero-dependency Unix termios line editor)
// ---------------------------------------------------------------------------------------------

const REPL_HELP: &str = "\
potato repl: interactive PotatoLang / Python 3 REPL

Usage: potato repl [options]

Options:
  --py                   start in Python 3 dialect (default)
  --ptl, --yukon         start in Yukon (.ptl) dialect
  --dialect py|ptl       choose starting dialect
  --no-jit               disable JIT compilation
  --fuel N               fuel limit per evaluation (default 50000000)
  --json [--keep NAME]   JSON-lines machine protocol (for agents/tools)
  --no-color             disable ANSI colors (also NO_COLOR=1)
  -h, --help             show this help
";

const EVAL_HELP: &str = "\
potato eval / -e: evaluate inline Python 3 or PotatoLang code

Usage: potato -e CODE [options]
       potato eval CODE [options]

Options:
  --py                   Python 3 dialect (default)
  --ptl, --yukon         Yukon (.ptl) dialect
  --dialect py|ptl       choose dialect
  --time                 print elapsed time
  --stats                print compile and execution timing summary
  --no-jit               run on bytecode VM
  --seed N               RNG seed (default 0)
  --json                 print JSON execution receipt
  --no-color             disable ANSI colors
  -h, --help             show this help
";

const BENCH_HELP: &str = "\
potato bench: benchmark a .py or .ptl program (median, min, p90, mean)

Usage: potato bench FILE [options]

Options:
  --runs N               measured iterations (default 7)
  --warmup N             warmup iterations before timing (default 2)
  --tier jit|vm          execution tier (default jit)
  --dialect py|ptl|auto  override dialect (default auto by extension)
  --compare-python       also time python3 on the file (or sibling .py) and show speedup
  --json                 machine-readable JSON summary
  --no-color             disable ANSI colors
  -h, --help             show this help
";

const CHECK_HELP: &str = "\
potato check: type-check and lint files without running them

Usage: potato check FILE... [options]

Options:
  --dialect py|ptl|auto      choose dialect (default auto: .py is Python)
  --pretty                   show source snippet and caret view
  --format concise|detailed  JSON diagnostic detail level
  --max-diagnostics N        maximum diagnostics shown (default 20)
  --types                    print inferred types
  --shapes                   print inferred tensor shapes
  --json                     machine-readable ptl.check/2 JSON
  --no-color                 disable ANSI colors
  -h, --help                 show this help
";

const FMT_HELP: &str = "\
potato fmt: format .ptl files in canonical Yukon style

Usage: potato fmt FILE... [--check] [--stdout] [-h|--help]

Notes:
  Formats .ptl files in place (or prints to stdout with --stdout).
  Python (.py) files are left unchanged with a friendly notice.
";

enum ReadLine {
    Line(String),
    Interrupted,
    Eof,
}

struct LineEditor {
    history: Vec<String>,
    history_path: Option<PathBuf>,
    interactive: bool,
}

impl LineEditor {
    fn new(interactive: bool) -> Self {
        let mut ed = LineEditor {
            history: Vec::new(),
            history_path: None,
            interactive,
        };
        if interactive {
            if let Some(home) = std::env::var_os("HOME") {
                let p = PathBuf::from(home).join(".potato_history");
                if let Ok(content) = fs::read_to_string(&p) {
                    for line in content.lines() {
                        if !line.trim().is_empty() {
                            ed.history.push(line.to_string());
                        }
                    }
                    if ed.history.len() > 1000 {
                        let drop_n = ed.history.len() - 1000;
                        ed.history.drain(0..drop_n);
                    }
                }
                ed.history_path = Some(p);
            }
        }
        ed
    }

    fn push_history(&mut self, entry: &str) {
        let clean = entry.trim_end();
        if clean.is_empty() || clean.contains('\n') {
            return;
        }
        if self.history.last().map(String::as_str) != Some(clean) {
            self.history.push(clean.to_string());
            if self.history.len() > 1000 {
                self.history.remove(0);
            }
        }
    }

    fn save_history(&self) {
        if let Some(path) = &self.history_path {
            let mut text = String::new();
            for h in &self.history {
                text.push_str(h);
                text.push('\n');
            }
            let _ = fs::write(path, text);
        }
    }

    fn read_line(&mut self, prompt_styled: &str, prompt_plain_len: usize) -> ReadLine {
        if !self.interactive {
            let mut line = String::new();
            match io::stdin().lock().read_line(&mut line) {
                Ok(0) | Err(_) => return ReadLine::Eof,
                Ok(_) => return ReadLine::Line(line.trim_end_matches(['\n', '\r']).to_string()),
            }
        }
        #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
        {
            if let Some(res) = raw_tty::read_line_raw(prompt_styled, prompt_plain_len, &self.history) {
                return res;
            }
        }
        // Fallback when raw mode is unavailable (non-Linux or unsupported terminal).
        let _ = prompt_plain_len;
        print!("{prompt_styled}");
        let _ = io::stdout().flush();
        let mut line = String::new();
        match io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => ReadLine::Eof,
            Ok(_) => ReadLine::Line(line.trim_end_matches(['\n', '\r']).to_string()),
        }
    }
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
mod raw_tty {
    use super::ReadLine;
    use std::io::{self, Write};

    const STDIN_FD: i32 = 0;
    const TCSAFLUSH: i32 = 2;
    const ICANON: u32 = 0x0002;
    const ECHO: u32 = 0x0008;
    const ISIG: u32 = 0x0001;
    const IEXTEN: u32 = 0x8000;
    const IXON: u32 = 0x0400;
    const ICRNL: u32 = 0x0100;
    const VMIN: usize = 6;
    const VTIME: usize = 5;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Termios {
        c_iflag: u32,
        c_oflag: u32,
        c_cflag: u32,
        c_lflag: u32,
        c_line: u8,
        c_cc: [u8; 32],
        c_ispeed: u32,
        c_ospeed: u32,
    }

    unsafe extern "C" {
        fn tcgetattr(fd: i32, termios: *mut Termios) -> i32;
        fn tcsetattr(fd: i32, optional_actions: i32, termios: *const Termios) -> i32;
        fn read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize;
    }

    struct RawGuard {
        orig: Termios,
    }

    impl RawGuard {
        fn enter() -> Option<Self> {
            let mut orig = std::mem::MaybeUninit::<Termios>::zeroed();
            let rc = unsafe { tcgetattr(STDIN_FD, orig.as_mut_ptr()) };
            if rc != 0 {
                return None;
            }
            let orig = unsafe { orig.assume_init() };
            let mut raw = orig;
            raw.c_lflag &= !(ICANON | ECHO | ISIG | IEXTEN);
            raw.c_iflag &= !(IXON | ICRNL);
            raw.c_cc[VMIN] = 1;
            raw.c_cc[VTIME] = 0;
            let rc = unsafe { tcsetattr(STDIN_FD, TCSAFLUSH, &raw) };
            if rc != 0 {
                return None;
            }
            Some(RawGuard { orig })
        }
    }

    impl Drop for RawGuard {
        fn drop(&mut self) {
            unsafe {
                tcsetattr(STDIN_FD, TCSAFLUSH, &self.orig);
            }
        }
    }

    fn read_byte() -> Option<u8> {
        let mut b = 0u8;
        let n = unsafe { read(STDIN_FD, (&mut b as *mut u8).cast::<std::ffi::c_void>(), 1) };
        if n == 1 { Some(b) } else { None }
    }

    fn redraw(prompt_styled: &str, _prompt_plain_len: usize, buf: &[char], cursor: usize) {
        let text: String = buf.iter().collect();
        let mut out = io::stdout().lock();
        let _ = write!(out, "\r{prompt_styled}{text}\x1b[K");
        let tail = buf.len().saturating_sub(cursor);
        if tail > 0 {
            let _ = write!(out, "\x1b[{tail}D");
        }
        let _ = out.flush();
    }

    pub fn read_line_raw(prompt_styled: &str, prompt_plain_len: usize, history: &[String]) -> Option<ReadLine> {
        let _guard = RawGuard::enter()?;
        let mut buf: Vec<char> = Vec::new();
        let mut cursor: usize = 0;
        let mut hist_idx: usize = history.len();
        let mut draft: Vec<char> = Vec::new();

        redraw(prompt_styled, prompt_plain_len, &buf, cursor);

        loop {
            let Some(b) = read_byte() else {
                return Some(ReadLine::Eof);
            };
            match b {
                b'\r' | b'\n' => {
                    let mut out = io::stdout().lock();
                    let _ = write!(out, "\r\n");
                    let _ = out.flush();
                    return Some(ReadLine::Line(buf.into_iter().collect()));
                }
                0x03 => {
                    // Ctrl-C: clear line
                    let mut out = io::stdout().lock();
                    let _ = write!(out, "^C\r\n");
                    let _ = out.flush();
                    return Some(ReadLine::Interrupted);
                }
                0x04 => {
                    // Ctrl-D: EOF on empty line, otherwise delete at cursor
                    if buf.is_empty() {
                        let mut out = io::stdout().lock();
                        let _ = write!(out, "\r\n");
                        let _ = out.flush();
                        return Some(ReadLine::Eof);
                    } else if cursor < buf.len() {
                        buf.remove(cursor);
                    }
                }
                0x01 => cursor = 0,          // Ctrl-A (Home)
                0x05 => cursor = buf.len(),  // Ctrl-E (End)
                0x02 => cursor = cursor.saturating_sub(1), // Ctrl-B
                0x06 => { if cursor < buf.len() { cursor += 1; } } // Ctrl-F
                0x0b => buf.truncate(cursor), // Ctrl-K (kill to EOL)
                0x15 => {
                    // Ctrl-U (kill to start)
                    buf.drain(0..cursor);
                    cursor = 0;
                }
                0x17 => {
                    // Ctrl-W (delete previous word)
                    let mut start = cursor;
                    while start > 0 && buf[start - 1].is_whitespace() {
                        start -= 1;
                    }
                    while start > 0 && !buf[start - 1].is_whitespace() {
                        start -= 1;
                    }
                    buf.drain(start..cursor);
                    cursor = start;
                }
                0x0c => {
                    // Ctrl-L (clear screen)
                    let mut out = io::stdout().lock();
                    let _ = write!(out, "\x1b[2J\x1b[H");
                    let _ = out.flush();
                }
                0x10 => {
                    // Ctrl-P (history up)
                    if hist_idx > 0 {
                        if hist_idx == history.len() {
                            draft = buf.clone();
                        }
                        hist_idx -= 1;
                        buf = history[hist_idx].chars().collect();
                        cursor = buf.len();
                    }
                }
                0x0e => {
                    // Ctrl-N (history down)
                    if hist_idx < history.len() {
                        hist_idx += 1;
                        buf = if hist_idx == history.len() {
                            draft.clone()
                        } else {
                            history[hist_idx].chars().collect()
                        };
                        cursor = buf.len();
                    }
                }
                0x08 | 0x7f => {
                    // Backspace
                    if cursor > 0 {
                        cursor -= 1;
                        buf.remove(cursor);
                    }
                }
                b'\t' => {
                    for _ in 0..4 {
                        buf.insert(cursor, ' ');
                        cursor += 1;
                    }
                }
                0x1b => {
                    // Escape sequence
                    let Some(next) = read_byte() else { continue };
                    if next == b'[' {
                        let Some(code) = read_byte() else { continue };
                        match code {
                            b'A' => {
                                if hist_idx > 0 {
                                    if hist_idx == history.len() {
                                        draft = buf.clone();
                                    }
                                    hist_idx -= 1;
                                    buf = history[hist_idx].chars().collect();
                                    cursor = buf.len();
                                }
                            }
                            b'B' => {
                                if hist_idx < history.len() {
                                    hist_idx += 1;
                                    buf = if hist_idx == history.len() {
                                        draft.clone()
                                    } else {
                                        history[hist_idx].chars().collect()
                                    };
                                    cursor = buf.len();
                                }
                            }
                            b'C' => { if cursor < buf.len() { cursor += 1; } }
                            b'D' => { cursor = cursor.saturating_sub(1); }
                            b'H' => cursor = 0,
                            b'F' => cursor = buf.len(),
                            b'1' | b'3' | b'4' | b'7' | b'8' => {
                                let tilde = read_byte();
                                if tilde == Some(b'~') {
                                    match code {
                                        b'1' | b'7' => cursor = 0,
                                        b'4' | b'8' => cursor = buf.len(),
                                        b'3' => {
                                            if cursor < buf.len() {
                                                buf.remove(cursor);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            _ => {}
                        }
                    } else if next == b'O' {
                        if let Some(code) = read_byte() {
                            match code {
                                b'H' => cursor = 0,
                                b'F' => cursor = buf.len(),
                                _ => {}
                            }
                        }
                    }
                }
                b if b >= 0x20 => {
                    let ch = if b < 0x80 {
                        Some(b as char)
                    } else {
                        let expected = if (b & 0xE0) == 0xC0 {
                            2
                        } else if (b & 0xF0) == 0xE0 {
                            3
                        } else if (b & 0xF8) == 0xF0 {
                            4
                        } else {
                            1
                        };
                        let mut bytes = vec![b];
                        for _ in 1..expected {
                            if let Some(nb) = read_byte() {
                                bytes.push(nb);
                            }
                        }
                        std::str::from_utf8(&bytes).ok().and_then(|s| s.chars().next())
                    };
                    if let Some(c) = ch {
                        buf.insert(cursor, c);
                        cursor += 1;
                    }
                }
                _ => {}
            }
            redraw(prompt_styled, prompt_plain_len, &buf, cursor);
        }
    }
}

/// Strip `#` comment outside quotes on a single line.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, c) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
        } else if c == '#' {
            return &line[..idx];
        }
    }
    line
}

/// Count unclosed (), [], {} outside quotes and comments.
fn unclosed_brackets(src: &str) -> i32 {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for line in src.lines() {
        for c in line.chars() {
            if escaped {
                escaped = false;
                continue;
            }
            if let Some(q) = quote {
                if c == '\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            } else if c == '\'' || c == '"' {
                quote = Some(c);
            } else if c == '#' {
                break;
            } else {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth -= 1,
                    _ => {}
                }
            }
        }
        if quote.is_some() {
            // Single-line string unclosed at EOL resets to avoid trapping forever on syntax error.
            quote = None;
        }
    }
    depth.max(0)
}

/// Count open Yukon blocks (`fn`, `if`, `for`, `while`, `test` awaiting `end`).
fn yukon_open_blocks(src: &str) -> usize {
    let mut depth = 0usize;
    for line in src.lines() {
        let t = strip_comment(line).trim();
        let word = t.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or("");
        match word {
            "fn" | "if" | "for" | "while" | "test" => depth += 1,
            "end" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// Whether the multi-line REPL buffer still needs more lines before evaluating.
fn repl_needs_more(buf: &str, last_line: &str, dialect: Dialect) -> bool {
    if unclosed_brackets(buf) > 0 {
        return true;
    }
    if last_line.trim_end().ends_with('\\') {
        return true;
    }
    match dialect {
        Dialect::Python => {
            let first_code = buf.lines().map(strip_comment).map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
            if first_code.ends_with(':') {
                // Keep reading until the user submits a blank line.
                return !last_line.trim().is_empty();
            }
            false
        }
        Dialect::Yukon => yukon_open_blocks(buf) > 0,
    }
}

/// Describe a runtime `ptl_rt::Value` in clean type notation (for REPL `:type`).
fn describe_value_type(v: &ptl_rt::Value) -> String {
    match v {
        ptl_rt::Value::None => "None".into(),
        ptl_rt::Value::Int(_) => "int".into(),
        ptl_rt::Value::Float(_) => "float".into(),
        ptl_rt::Value::Str(_) => "str".into(),
        ptl_rt::Value::Bool(_) => "bool".into(),
        ptl_rt::Value::Range(_) => "range".into(),
        ptl_rt::Value::List(xs) => {
            let slice = xs.as_slice();
            if slice.is_empty() {
                "list[Any]".into()
            } else {
                let first = describe_value_type(&slice[0]);
                if slice.iter().all(|x| describe_value_type(x) == first) {
                    format!("list[{first}]")
                } else {
                    "list[Any]".into()
                }
            }
        }
        ptl_rt::Value::Tuple(xs) => {
            let parts: Vec<String> = xs.as_slice().iter().map(describe_value_type).collect();
            format!("tuple[{}]", parts.join(", "))
        }
        ptl_rt::Value::Dict(d) => {
            let mut k_ty: Option<String> = None;
            let mut v_ty: Option<String> = None;
            for (k, val) in d.iter() {
                let kt = describe_value_type(&k);
                let vt = describe_value_type(&val);
                k_ty = Some(match k_ty {
                    None => kt,
                    Some(prev) if prev == kt => prev,
                    _ => "Any".into(),
                });
                v_ty = Some(match v_ty {
                    None => vt,
                    Some(prev) if prev == vt => prev,
                    _ => "Any".into(),
                });
            }
            format!("dict[{}, {}]", k_ty.unwrap_or_else(|| "Any".into()), v_ty.unwrap_or_else(|| "Any".into()))
        }
        ptl_rt::Value::Set(s) => {
            let mut e_ty: Option<String> = None;
            for item in s.iter() {
                let it = describe_value_type(&item);
                e_ty = Some(match e_ty {
                    None => it,
                    Some(prev) if prev == it => prev,
                    _ => "Any".into(),
                });
            }
            format!("set[{}]", e_ty.unwrap_or_else(|| "Any".into()))
        }
        ptl_rt::Value::Record(r) => r.type_name().to_string(),
        ptl_rt::Value::Func(f) => format!("fn {}", f.name()),
        ptl_rt::Value::Tensor(t) => {
            let raw = t.raw();
            let shape: Vec<String> = raw.shape().iter().map(|d| d.to_string()).collect();
            format!("tensor[{}, ({})]", raw.dtype(), shape.join(", "))
        }
    }
}

fn format_duration_us(us: f64) -> String {
    if us < 1000.0 {
        format!("{us:.1} us")
    } else if us < 1_000_000.0 {
        format!("{:.2} ms", us / 1000.0)
    } else {
        format!("{:.3} s", us / 1_000_000.0)
    }
}

struct ReplConfig {
    dialect: Dialect,
    jit: bool,
    fuel: Option<u64>,
}

impl Default for ReplConfig {
    fn default() -> Self {
        ReplConfig {
            dialect: Dialect::Python,
            jit: cfg!(feature = "jit"),
            fuel: Some(50_000_000),
        }
    }
}

fn cmd_repl(args: &[String], style: Style) -> i32 {
    let mut cfg = ReplConfig::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{REPL_HELP}");
                return 0;
            }
            "--py" | "--python" => cfg.dialect = Dialect::Python,
            "--ptl" | "--yukon" => cfg.dialect = Dialect::Yukon,
            "--dialect" => {
                i += 1;
                match args.get(i).and_then(|d| Dialect::parse(d)) {
                    Some(d) => cfg.dialect = d,
                    None => {
                        say("--dialect needs py or ptl");
                        return 2;
                    }
                }
            }
            "--no-jit" => cfg.jit = false,
            "--fuel" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    Some(n) => cfg.fuel = Some(n),
                    None => {
                        say("--fuel needs a positive integer");
                        return 2;
                    }
                }
            }
            flag => {
                say(&format!("unknown repl option '{flag}'. Try: potato repl --help"));
                return 2;
            }
        }
        i += 1;
    }
    with_big_stack(move || repl(cfg, style))
}

fn repl_policy(cfg: &ReplConfig) -> SandboxPolicy {
    SandboxPolicy::strict()
        .with_dialect(cfg.dialect)
        .with_capabilities(CapabilityPolicy::allow_all())
        .with_fuel(cfg.fuel)
        .with_timeout(Some(Duration::from_secs(10)))
        .with_memory(Some(256 << 20))
        .with_output(Some(1 << 20))
        .with_jit(cfg.jit)
        .with_deterministic(false)
}

fn print_repl_receipt(code: &str, r: &potatolang::sandbox::ExecutionReceipt, style: Style) {
    if !r.stdout.is_empty() {
        print!("{}", r.stdout);
        if !r.stdout.ends_with('\n') {
            println!();
        }
    }
    if let Some(err) = &r.error {
        if style.color {
            eprint!("{}", potatolang::sandbox_cli::render_error_tty("<repl>", code, err, true));
        } else {
            eprintln!("{}", potatolang::sandbox_cli::render_error("<repl>", err));
        }
    } else if r.stdout.is_empty() {
        if let Some(v) = r.result.as_ref().filter(|v| !v.is_none()) {
            println!("{}", style.green(&ptl_rt::fmt::repr(v)));
        }
    }
}

fn repl(mut cfg: ReplConfig, style: Style) -> i32 {
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let mut editor = LineEditor::new(interactive);
    let mut ws = SandboxWorkspace::new(repl_policy(&cfg));
    let mut snapshots: std::collections::BTreeMap<String, potatolang::sandbox::WorkspaceSnapshot> =
        std::collections::BTreeMap::new();

    if interactive {
        println!("{}", style.gold(&format!("PotatoLang {} (interactive REPL, {} mode)", potatolang::version_line(), cfg.dialect.name())));
        println!("{}", style.dim("Commands: :help  :dialect py|ptl  :time EXPR  :type EXPR  :vars  :load FILE  :jit on|off  :fuel N  :reset  :quit"));
    }

    let mut buf = String::new();
    loop {
        let (prompt_plain, prompt_styled) = if buf.is_empty() {
            let p = match cfg.dialect {
                Dialect::Python => "py> ",
                Dialect::Yukon => "ptl> ",
            };
            (p, style.gold(p))
        } else {
            ("... ", style.dim("... "))
        };
        let line = match editor.read_line(&prompt_styled, prompt_plain.len()) {
            ReadLine::Line(l) => l,
            ReadLine::Interrupted => {
                buf.clear();
                continue;
            }
            ReadLine::Eof => {
                if !buf.trim().is_empty() {
                    let src = std::mem::take(&mut buf);
                    let r = ws.eval(&src);
                    print_repl_receipt(&src, &r, style);
                }
                break;
            }
        };

        if buf.is_empty() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if matches!(trimmed, ":quit" | ":q" | "exit" | "exit()" | "quit" | "quit()" | "bye") {
                break;
            }
            if trimmed.starts_with(':') {
                editor.push_history(trimmed);
                let (cmd, arg) = trimmed.split_once(char::is_whitespace).map_or((trimmed, ""), |(c, a)| (c, a.trim()));
                match cmd {
                    ":help" | ":h" | ":?" => {
                        println!("Interactive REPL commands:");
                        println!("  :dialect py|ptl   switch between Python 3 and Yukon (.ptl) syntax (shortcuts: :py, :ptl)");
                        println!("  :time <expr>      time cold session eval and warm repeat in microseconds");
                        println!("  :type <expr>      inspect the type of an expression without mutating state");
                        println!("  :vars             list live session variables and definitions");
                        println!("  :funcs            list live session functions and classes");
                        println!("  :load <file>      load and evaluate a .py or .ptl file into this session");
                        println!("  :jit [on|off]     toggle or inspect JIT compilation");
                        println!("  :fuel [N|none]    set or inspect per-turn fuel budget");
                        println!("  :snapshot [name]  save an O(1) copy-on-write snapshot (default: 'default')");
                        println!("  :restore [name]   rewind session state to a saved snapshot");
                        println!("  :reset            clear all session variables and definitions");
                        println!("  :quit / :q        leave the REPL (or Ctrl-D)");
                    }
                    ":py" => {
                        cfg.dialect = Dialect::Python;
                        ws.policy_mut().dialect = Dialect::Python;
                        println!("{}", style.cyan("Switched to Python 3 dialect."));
                    }
                    ":ptl" | ":yukon" => {
                        cfg.dialect = Dialect::Yukon;
                        ws.policy_mut().dialect = Dialect::Yukon;
                        println!("{}", style.cyan("Switched to Yukon (.ptl) dialect."));
                    }
                    ":dialect" => {
                        if arg.is_empty() {
                            println!("dialect: {}", cfg.dialect.name());
                        } else if let Some(d) = Dialect::parse(arg) {
                            cfg.dialect = d;
                            ws.policy_mut().dialect = d;
                            println!("{}", style.cyan(&format!("Switched to {} dialect.", d.name())));
                        } else {
                            eprintln!("usage: :dialect py|ptl");
                        }
                    }
                    ":jit" => {
                        match arg {
                            "" => println!("jit: {}", if cfg.jit { "on" } else { "off" }),
                            "on" | "true" | "1" => {
                                cfg.jit = true;
                                ws.policy_mut().jit = true;
                                println!("{}", style.cyan("JIT enabled."));
                            }
                            "off" | "false" | "0" => {
                                cfg.jit = false;
                                ws.policy_mut().jit = false;
                                println!("{}", style.cyan("JIT disabled (bytecode VM only)."));
                            }
                            _ => eprintln!("usage: :jit on|off"),
                        }
                    }
                    ":fuel" => {
                        match arg {
                            "" => match cfg.fuel {
                                Some(n) => println!("fuel: {n}"),
                                None => println!("fuel: unlimited"),
                            },
                            "none" | "unlimited" | "off" => {
                                cfg.fuel = None;
                                ws.policy_mut().limits.fuel = None;
                                println!("{}", style.cyan("Fuel limit removed."));
                            }
                            other => match other.parse::<u64>() {
                                Ok(n) if n > 0 => {
                                    cfg.fuel = Some(n);
                                    ws.policy_mut().limits.fuel = Some(n);
                                    println!("{}", style.cyan(&format!("Fuel limit set to {n}.")));
                                }
                                _ => eprintln!("usage: :fuel <positive integer> | unlimited"),
                            },
                        }
                    }
                    ":vars" => {
                        let vars = ws.variables();
                        let defs = ws.definitions();
                        if vars.is_empty() && defs.is_empty() {
                            println!("{}", style.dim("No variables or definitions yet."));
                        } else {
                            for name in vars {
                                let repr = ws.get(&name).map(|v| ptl_rt::fmt::repr(&v)).unwrap_or_else(|| "?".into());
                                println!("  {} = {}", style.green(&name), repr);
                            }
                            for def in defs {
                                println!("  {} {}", style.cyan("def"), def);
                            }
                        }
                    }
                    ":funcs" => {
                        let defs = ws.definitions();
                        if defs.is_empty() {
                            println!("{}", style.dim("No functions or classes yet."));
                        } else {
                            for def in defs {
                                println!("  {def}");
                            }
                        }
                    }
                    ":reset" => {
                        ws.reset();
                        snapshots.clear();
                        println!("{}", style.dim("Session reset."));
                    }
                    ":snapshot" => {
                        let name = if arg.is_empty() { "default" } else { arg };
                        snapshots.insert(name.to_string(), ws.snapshot());
                        println!("{}", style.cyan(&format!("Saved snapshot '{name}'.")));
                    }
                    ":restore" => {
                        let name = if arg.is_empty() { "default" } else { arg };
                        if let Some(snap) = snapshots.get(name) {
                            ws.restore(snap);
                            println!("{}", style.cyan(&format!("Restored snapshot '{name}'.")));
                        } else {
                            eprintln!("no snapshot named '{name}'");
                        }
                    }
                    ":load" => {
                        if arg.is_empty() {
                            eprintln!("usage: :load <file>");
                        } else {
                            match fs::read_to_string(arg) {
                                Ok(src) => {
                                    let file_dialect = Dialect::for_path(arg);
                                    let r = ws.eval_with_dialect(&src, file_dialect);
                                    print_repl_receipt(&src, &r, style);
                                    if r.ok {
                                        println!("{}", style.dim(&format!("Loaded {arg} ({}).", file_dialect.name())));
                                    }
                                }
                                Err(e) => eprintln!("cannot read '{arg}': {e}"),
                            }
                        }
                    }
                    ":type" => {
                        if arg.is_empty() {
                            eprintln!("usage: :type <expr>");
                        } else if let Some(v) = ws.get(arg) {
                            println!("{}", style.cyan(&describe_value_type(&v)));
                        } else {
                            // Evaluate on an O(1) snapshot fork so :type never mutates session state.
                            let mut probe = ws.snapshot().fork();
                            let r = probe.eval(arg);
                            if let Some(err) = &r.error {
                                if style.color {
                                    eprint!("{}", potatolang::sandbox_cli::render_error_tty("<repl>", arg, err, true));
                                } else {
                                    eprintln!("{}", potatolang::sandbox_cli::render_error("<repl>", err));
                                }
                            } else if let Some(v) = &r.result {
                                println!("{}", style.cyan(&describe_value_type(v)));
                            } else if ws.definitions().iter().any(|d| d == arg) {
                                println!("{}", style.cyan(&format!("fn/type {arg}")));
                            } else {
                                println!("{}", style.cyan("None"));
                            }
                        }
                    }
                    ":time" => {
                        if arg.is_empty() {
                            eprintln!("usage: :time <expr>");
                        } else {
                            let snap = ws.snapshot();
                            let mut f1 = snap.fork();
                            let t0 = Instant::now();
                            let r = f1.eval(arg);
                            let first_us = t0.elapsed().as_secs_f64() * 1e6;
                            print_repl_receipt(arg, &r, style);
                            if r.ok {
                                // Measure warm repeat: compiled when standalone, else forked repeat.
                                let warm_str = if ws.variables().is_empty() && ws.definitions().is_empty() {
                                    let mut sb = Sandbox::new(repl_policy(&cfg));
                                    if let Ok(prog) = sb.compile(arg) {
                                        let _ = sb.eval_compiled(&prog);
                                        let reps = if first_us < 5000.0 { 20 } else { 3 };
                                        let tw = Instant::now();
                                        for _ in 0..reps {
                                            let _ = sb.eval_compiled(&prog);
                                        }
                                        let avg_us = tw.elapsed().as_secs_f64() * 1e6 / reps as f64;
                                        format!(", warm compiled: {}", format_duration_us(avg_us))
                                    } else {
                                        String::new()
                                    }
                                } else {
                                    let mut f2 = snap.fork();
                                    let tw = Instant::now();
                                    let _ = f2.eval(arg);
                                    let warm_us = tw.elapsed().as_secs_f64() * 1e6;
                                    format!(", warm repeat: {}", format_duration_us(warm_us))
                                };
                                println!(
                                    "{}",
                                    style.dim(&format!(
                                        "time: {} (exec: {}{}, fuel: {}, native_calls: {})",
                                        format_duration_us(first_us),
                                        format_duration_us(r.elapsed_ms * 1000.0),
                                        warm_str,
                                        r.fuel_used,
                                        r.native_calls
                                    ))
                                );
                            }
                        }
                    }
                    _ => {
                        let cmds = [":help", ":dialect", ":py", ":ptl", ":time", ":type", ":vars", ":funcs", ":load", ":jit", ":fuel", ":snapshot", ":restore", ":reset", ":quit"];
                        let hint = potatolang::error::suggest(cmd, cmds.iter().copied())
                            .map(|s| format!(" Did you mean '{s}'?"))
                            .unwrap_or_default();
                        eprintln!("unknown command '{cmd}'.{hint} Try :help");
                    }
                }
                continue;
            }
        }

        buf.push_str(&line);
        buf.push('\n');
        if repl_needs_more(&buf, &line, cfg.dialect) {
            continue;
        }
        let src = std::mem::take(&mut buf);
        if src.trim().is_empty() {
            continue;
        }
        editor.push_history(src.trim());
        let r = ws.eval(&src);
        print_repl_receipt(&src, &r, style);
    }

    editor.save_history();
    if interactive {
        println!("Bye!");
    }
    0
}

// ---------------------------------------------------------------------------------------------
// Inline eval (`potato -e CODE` / `potato eval CODE`)
// ---------------------------------------------------------------------------------------------

fn cmd_eval(args: &[String], style: Style) -> i32 {
    let mut code: Option<String> = None;
    let mut dialect = Dialect::Python;
    let mut jit = cfg!(feature = "jit");
    let mut seed = 0u64;
    let mut show_time = false;
    let mut show_stats = false;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{EVAL_HELP}");
                return 0;
            }
            "--py" | "--python" => dialect = Dialect::Python,
            "--ptl" | "--yukon" => dialect = Dialect::Yukon,
            "--dialect" => {
                i += 1;
                match args.get(i).and_then(|d| Dialect::parse(d)) {
                    Some(d) => dialect = d,
                    None => {
                        say("--dialect needs py or ptl");
                        return 2;
                    }
                }
            }
            a if a.starts_with("--dialect=") => {
                let d = &a["--dialect=".len()..];
                match Dialect::parse(d) {
                    Some(parsed) => dialect = parsed,
                    None => {
                        say("--dialect needs py or ptl");
                        return 2;
                    }
                }
            }
            "--no-jit" => jit = false,
            "--time" => show_time = true,
            "--stats" => show_stats = true,
            "--json" => json = true,
            "--seed" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    Some(s) => seed = s,
                    None => {
                        say("--seed needs an unsigned integer");
                        return 2;
                    }
                }
            }
            flag if flag.starts_with('-') => {
                say(&format!("unknown eval option '{flag}'. Try: potato eval --help"));
                return 2;
            }
            src => {
                if code.replace(src.to_string()).is_some() {
                    say("give one code string to evaluate, e.g. potato -e '1 + 2'");
                    return 2;
                }
            }
        }
        i += 1;
    }
    let Some(src) = code else {
        say("give code to evaluate, e.g. potato -e '1 + 2 * 3'");
        return 2;
    };
    // `Sandbox::eval` runs inline on the main thread when enough stack remains and falls back to
    // an 8 MiB worker automatically, avoiding a 512 MiB thread spawn on every `potato -e` call.
    let policy = SandboxPolicy::strict()
        .with_dialect(dialect)
        .with_capabilities(CapabilityPolicy::allow_all())
        .with_fuel(None)
        .with_timeout(None)
        .with_memory(None)
        .with_output(None)
        .with_jit(jit)
        .with_deterministic(false)
        .with_seed(seed);
    let mut sb = Sandbox::new(policy);
    let start = Instant::now();
    let receipt = sb.eval(&src);
    let total_us = start.elapsed().as_secs_f64() * 1e6;
    if json {
        println!("{}", receipt.to_json());
        return receipt.exit_code;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(receipt.stdout.as_bytes());
    if receipt.stdout.is_empty() {
        if let Some(v) = receipt.result.as_ref().filter(|v| !v.is_none()) {
            let _ = writeln!(out, "{}", ptl_rt::fmt::repr(v));
        }
    }
    let _ = out.flush();
    if let Some(err) = &receipt.error {
        if style.color {
            eprint!("{}", potatolang::sandbox_cli::render_error_tty("<eval>", &src, err, true));
        } else {
            eprintln!("{}", potatolang::sandbox_cli::render_error("<eval>", err));
        }
    }
    if show_stats {
        let exec_us = receipt.elapsed_ms * 1000.0;
        let compile_us = (total_us - exec_us).max(0.0);
        eprintln!(
            "stats: total {} (compile {}, exec {}) dialect={} jit={}",
            format_duration_us(total_us),
            format_duration_us(compile_us),
            format_duration_us(exec_us),
            dialect.name(),
            if jit { "on" } else { "off" }
        );
    } else if show_time {
        eprintln!("{} ({})", format_duration_us(total_us), if jit { "jit" } else { "vm" });
    }
    receipt.exit_code
}

// ---------------------------------------------------------------------------------------------
// Benchmark command (`potato bench FILE`)
// ---------------------------------------------------------------------------------------------

fn stats_summary(samples_us: &[f64]) -> (f64, f64, f64, f64) {
    let mut v = samples_us.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    let median = if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 };
    let min = v[0];
    let p90_idx = (((n - 1) as f64) * 0.90).round() as usize;
    let p90 = v[p90_idx.min(n - 1)];
    let mean = v.iter().sum::<f64>() / n as f64;
    (median, min, p90, mean)
}

fn cmd_bench(args: &[String], style: Style) -> i32 {
    let mut file: Option<String> = None;
    let mut runs: usize = 7;
    let mut warmup: usize = 2;
    let mut jit = cfg!(feature = "jit");
    let mut dialect_override: Option<Dialect> = None;
    let mut compare_python = false;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{BENCH_HELP}");
                return 0;
            }
            "--runs" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<usize>().ok()).filter(|&n| n > 0) {
                    Some(n) => runs = n,
                    None => {
                        say("--runs needs a positive integer");
                        return 2;
                    }
                }
            }
            "--warmup" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    Some(n) => warmup = n,
                    None => {
                        say("--warmup needs a non-negative integer");
                        return 2;
                    }
                }
            }
            "--tier" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("jit") => jit = true,
                    Some("vm") => jit = false,
                    _ => {
                        say("--tier needs jit or vm");
                        return 2;
                    }
                }
            }
            "--dialect" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("auto") => dialect_override = None,
                    Some(d) => match Dialect::parse(d) {
                        Some(parsed) => dialect_override = Some(parsed),
                        None => {
                            say("--dialect needs py, ptl or auto");
                            return 2;
                        }
                    },
                    None => {
                        say("--dialect needs py, ptl or auto");
                        return 2;
                    }
                }
            }
            "--compare-python" => compare_python = true,
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                say(&format!("unknown bench option '{flag}'. Try: potato bench --help"));
                return 2;
            }
            p => {
                if file.replace(p.to_string()).is_some() {
                    say("potato bench takes one file");
                    return 2;
                }
            }
        }
        i += 1;
    }
    let Some(path) = file else {
        say("Tell me which file to benchmark, like: potato bench script.py");
        return 2;
    };
    let src = match read_file(&path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let dialect = dialect_override.unwrap_or_else(|| Dialect::for_path(&path));
    with_big_stack(move || {
        let policy = SandboxPolicy::strict()
            .with_dialect(dialect)
            .with_capabilities(CapabilityPolicy::allow_all())
            .with_fuel(None)
            .with_timeout(None)
            .with_memory(None)
            .with_output(None)
            .with_jit(jit)
            .with_deterministic(false);
        let mut sb = Sandbox::new(policy);

        let tc = Instant::now();
        let compiled = match sb.compile(&src) {
            Ok(p) => p,
            Err(r) => {
                if let Some(err) = &r.error {
                    eprintln!("{}", potatolang::sandbox_cli::render_error(&path, err));
                }
                return r.exit_code;
            }
        };
        let compile_us = tc.elapsed().as_secs_f64() * 1e6;

        // Warmup runs (also prime JIT cache for the compiled program).
        let mut ref_stdout = String::new();
        for _ in 0..warmup.max(1) {
            let r = sb.eval_compiled(&compiled);
            if !r.ok {
                if let Some(err) = &r.error {
                    eprintln!("{}", potatolang::sandbox_cli::render_error(&path, err));
                }
                return r.exit_code;
            }
            ref_stdout = r.stdout;
        }

        let mut compute_us = Vec::with_capacity(runs);
        let mut wall_us = Vec::with_capacity(runs);
        for _ in 0..runs {
            let t0 = Instant::now();
            let r = sb.eval_compiled(&compiled);
            let elapsed = t0.elapsed().as_secs_f64() * 1e6;
            if !r.ok {
                if let Some(err) = &r.error {
                    eprintln!("{}", potatolang::sandbox_cli::render_error(&path, err));
                }
                return r.exit_code;
            }
            compute_us.push(r.elapsed_ms * 1000.0);
            wall_us.push(elapsed);
        }

        let (c_med, c_min, c_p90, c_mean) = stats_summary(&compute_us);
        let (w_med, w_min, w_p90, w_mean) = stats_summary(&wall_us);

        let mut py_stats: Option<(String, (f64, f64, f64, f64), bool)> = None;
        if compare_python {
            let py_path = if path.ends_with(".py") {
                Some(path.clone())
            } else {
                let sibling = Path::new(&path).with_extension("py");
                sibling.is_file().then(|| sibling.to_string_lossy().to_string())
            };
            if let Some(py_file) = py_path {
                let py = python_cmd();
                let mut py_samples = Vec::with_capacity(runs);
                let mut py_out = String::new();
                for _ in 0..warmup {
                    let _ = Command::new(py).arg(&py_file).output();
                }
                for _ in 0..runs {
                    let t0 = Instant::now();
                    if let Ok(o) = Command::new(py).arg(&py_file).output() {
                        py_samples.push(t0.elapsed().as_secs_f64() * 1e6);
                        py_out = String::from_utf8_lossy(&o.stdout).into_owned();
                    }
                }
                if !py_samples.is_empty() {
                    py_stats = Some((py_file, stats_summary(&py_samples), py_out == ref_stdout));
                }
            } else {
                eprintln!("note: --compare-python skipped (no matching .py file found for {path})");
            }
        }

        if json {
            let py_json = match &py_stats {
                Some((pf, (med, min, p90, mean), parity)) => format!(
                    ",{{\"python_file\":{},\"python_median_ms\":{:.4},\"python_min_ms\":{:.4},\"python_p90_ms\":{:.4},\"python_mean_ms\":{:.4},\"outputs_match\":{},\"speedup_vs_python\":{:.3}}}",
                    json_str(pf), med / 1000.0, min / 1000.0, p90 / 1000.0, mean / 1000.0, parity, med / w_med.max(0.001)
                ),
                None => String::new(),
            };
            println!(
                "{{\"file\":{},\"dialect\":{},\"tier\":{},\"runs\":{},\"warmup\":{},\"compile_ms\":{:.4},\"compute_median_ms\":{:.4},\"compute_min_ms\":{:.4},\"compute_p90_ms\":{:.4},\"compute_mean_ms\":{:.4},\"wall_median_ms\":{:.4},\"wall_min_ms\":{:.4},\"wall_p90_ms\":{:.4},\"wall_mean_ms\":{:.4}{}}}",
                json_str(&path),
                json_str(dialect.name()),
                json_str(if jit { "jit" } else { "vm" }),
                runs,
                warmup,
                compile_us / 1000.0,
                c_med / 1000.0,
                c_min / 1000.0,
                c_p90 / 1000.0,
                c_mean / 1000.0,
                w_med / 1000.0,
                w_min / 1000.0,
                w_p90 / 1000.0,
                w_mean / 1000.0,
                if py_json.is_empty() { String::new() } else { format!(",\"python\":{}", &py_json[1..]) }
            );
            return 0;
        }

        println!(
            "{} {} ({}, {}, runs={}, warmup={})",
            style.gold("bench"),
            path,
            dialect.name(),
            if jit { "jit" } else { "vm" },
            runs,
            warmup
        );
        println!("  compile:  {}", format_duration_us(compile_us));
        println!(
            "  compute:  median {}  min {}  p90 {}  mean {}",
            style.green(&format_duration_us(c_med)),
            format_duration_us(c_min),
            format_duration_us(c_p90),
            format_duration_us(c_mean)
        );
        println!(
            "  wall:     median {}  min {}  p90 {}  mean {}",
            format_duration_us(w_med),
            format_duration_us(w_min),
            format_duration_us(w_p90),
            format_duration_us(w_mean)
        );
        if let Some((pf, (p_med, p_min, p_p90, p_mean), parity)) = py_stats {
            let ratio = p_med / w_med.max(0.001);
            let cmp = if ratio >= 1.0 {
                style.green(&format!("{ratio:.2}x faster than python3"))
            } else {
                style.red(&format!("{:.2}x slower than python3", 1.0 / ratio))
            };
            println!(
                "  python3:  median {}  min {}  p90 {}  mean {}  ({})",
                format_duration_us(p_med),
                format_duration_us(p_min),
                format_duration_us(p_p90),
                format_duration_us(p_mean),
                pf
            );
            println!("  vs py3:   {cmp}  (outputs match: {parity})");
        }
        0
    })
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
                cmd_repl(&[], style);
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
    println!("  potato                          interactive REPL on a TTY (or `potato menu`)");
    println!("  potato -e CODE [options]        evaluate inline Python 3 or Yukon code (`potato eval`)");
    println!("  potato run <file> [options]     run a .py or .ptl program (--json, --time, --stats)");
    println!("  potato <file.py|file.ptl>       same as run");
    println!("  potato repl [--py|--ptl]        interactive REPL (or `--json [--keep NAME]` for agents)");
    println!("  potato bench <file> [options]   benchmark median/min/p90/mean (--runs, --warmup, --compare-python)");
    println!("  potato test [paths] [options]   run .ptl test blocks or .py test_* functions (--filter, --json)");
    println!("  potato check <file>... [opts]   type-check without running (--dialect py|ptl|auto, --pretty, --json)");
    println!("  potato sandbox [file | -e CODE | -] [--fuel n] [--memory-mb n] [--timeout-ms n]");
    println!("                                  run Python or ptl with no ambient authority and hard");
    println!("                                  budgets; --mount, --allow-host, --input, --receipt");
    println!("  potato verify <file.py>...      property tests, contracts and model checks in the sandbox;");
    println!("                                  --prove needs a proof for every input, --mutants finds code");
    println!("                                  that no test covers (--json, --replay)");
    println!("  potato effects <file.py>...     what each function can touch: files, network, environment,");
    println!("                                  processes; --allow files,clock fails on more (--json)");
    println!("  potato fmt <file>... [--check]  format .ptl programs in canonical Yukon form");
    println!("  potato outline <file> [--json]  symbols, signatures and guarded-edit hashes");
    println!("  potato show [file::]SYMBOL      one symbol's source (--file FILE, --json)");
    println!("  potato edit --json < request    apply an atomic, guarded symbol/text edit");
    println!("  potato spec                     the whole language on one page (--section, --check, --gbnf, --lark)");
    println!("  potato docs --llms|--llms-full|--md PAGE   offline model docs");
    println!("  potato guide [verify|traps|limits]   short cards for coding agents (--install SKILLS_DIR)");
    println!("  potato explain CODE [--json]    diagnostic explanation and wrong/right examples");
    println!("  potato migrate <old.ptl> [-o new.ptl]   rewrite 1.x or 2.0-alpha in Yukon syntax");
    println!("  potato bake <file> --to rust|js|python|asm|exe [-o out] [--run] [--stdout]");
    println!("                                  transpile or compile native binary (gcc -O3 -march=native)");
    println!("  potato profile <file> [--tier vm|jit] [--json | --speedscope [FILE]]");
    println!("  potato race <file> [--seed n] [--json]   compare interp/VM/JIT/asm");
    println!("  potato mcp                      opt-in agent MCP server on stdio");
    println!("  potato code-mode [policy flags] Code Mode MCP server on stdio: run_code, check_code,");
    println!("                                  sandbox_info (--tools-manifest FILE for host tools)");
    println!("  potato lsp                      language server (LSP) on stdio");
    println!("  potato new [name] [--force]     create a Yukon project with main.ptl, tests and AGENTS.md");
    println!("  potato examples [name]          list the bundled examples, or run one (--show, --copy)");
    println!("  potato menu                     interactive starter menu");
    println!("  potato fact                     one true potato fact");
    println!("  potato --version");
    println!();
    println!("Run options (pass `potato <command> --help` for full command flags):");
    println!("  --tier vm|jit|interp        select execution tier (default: jit)");
    println!("  --dialect py|ptl|auto       override language dialect (default: auto by extension)");
    println!("  --time / --stats            show wall time or compile+exec timing breakdown");
    println!("  --pretty                    show source snippet and caret view for diagnostics");
    println!("  --format concise|detailed   JSON diagnostic detail level");
    println!("  --timeout <sec>             wall-clock timeout in seconds");
    println!("  --input <text>              provide stdin text");
    println!("  --seed <n>                  make random numbers repeatable");
    println!("  --no-sleep                  skip every sleep (also: POTATO_NO_SLEEP=1)");
    println!("  --tree / --bytecode         tree-walking reference interpreter or bytecode dump");
    println!("  --json                      machine-readable JSON output");
    println!("  --no-color                  disable ANSI colors (also: NO_COLOR=1, CLICOLOR=0)");
    println!("  -- <args...>                forward arguments to sys.argv");
    println!();
    println!("{}", style.dim("Language: potato spec  (or SPEC.md and LANGUAGE.md in https://github.com/devnull37/PotatoLang)"));
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let no_color = raw.iter().any(|a| a == "--no-color");
    potatolang::error::render::set_no_color(no_color);
    let style = Style::detect(no_color);
    let args: Vec<String> = raw.into_iter().filter(|a| a != "--no-color").collect();
    process::exit(dispatch(args, style));
}

fn dispatch(mut args: Vec<String>, style: Style) -> i32 {
    // Top-level inline evaluation: `potato -e CODE` / `potato --eval CODE` / `potato eval CODE`.
    if let Some(first) = args.first().map(String::as_str) {
        if matches!(first, "-e" | "--eval" | "eval") {
            return cmd_eval(&args[1..], style);
        }
        if first == "bench" {
            return cmd_bench(&args[1..], style);
        }
        if first == "menu" {
            return menu(style);
        }
        if first == "check" && args.iter().any(|a| a == "-h" || a == "--help") {
            print!("{CHECK_HELP}");
            return 0;
        }
        if first == "fmt" && args.iter().any(|a| a == "-h" || a == "--help") {
            print!("{FMT_HELP}");
            return 0;
        }
    }
    // `potato FILE` is `potato run FILE`: auto-detects `.ptl` and `.py` files.
    if let Some(first) = args.first() {
        if !first.starts_with('-')
            && (first.ends_with(".ptl") || first.ends_with(".py") || Path::new(first).is_file())
            && !matches!(
                first.as_str(),
                "run" | "test" | "check" | "fmt" | "bake" | "race" | "migrate" | "sandbox" | "verify" | "effects" | "code-mode" | "bench" | "eval" | "repl" | "menu"
            )
        {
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
    if let Some(code) = potatolang::verify_cli::dispatch(&args) { return code; }
    if let Some(code) = potatolang::effects_cli::dispatch(&args) { return code; }
    if let Some(code) = potatolang::code_mode::dispatch(&args) { return code; }
    if let Some(code) = potatolang::lsp::dispatch(&args) { return code; }
    if let Some(code) = potatolang::pkg::dispatch(&args) { return code; }
    if let Some(code) = potatolang::testing::cli::dispatch(&args) { return code; }
    if let Some(code) = potatolang::interp::yukon::repl::dispatch(&args) {
        return code;
    }
    if args.first().map(String::as_str) == Some("repl") {
        return cmd_repl(&args[1..], style);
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
        if io::stdin().is_terminal() && io::stdout().is_terminal() {
            return cmd_repl(&[], style);
        }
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
            "-h" | "--help" => {
                usage(style);
                return 0;
            }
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
        "repl" => cmd_repl(&[], style),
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
        _ if cmd.ends_with(".ptl") || cmd.ends_with(".py") || Path::new(cmd).is_file() => {
            let mut flags = run;
            if flags.seed.is_none() {
                flags.seed = None;
            }
            cmd_run(cmd, &flags, style)
        }
        _ => {
            let cmds = [
                "run", "eval", "bench", "test", "check", "fmt", "outline", "show", "edit",
                "spec", "docs", "guide", "explain", "migrate", "bake", "profile", "race", "repl",
                "mcp", "code-mode", "sandbox", "verify", "effects", "lsp", "new", "examples", "menu", "fact", "help",
            ];
            let hint = potatolang::error::suggest(cmd, cmds.iter().copied()).map(|s| format!(" Did you mean '{}'?", s)).unwrap_or_default();
            say(&format!("I don't know the command '{}'.{} Try:  potato help", cmd, hint));
            let _ = style.red("");
            3
        }
    }
}
