//! `potato verify`: property tests, contracts and model checks for plain Python files.
//!
//! The work is in the engine's `ptl_verify` module. This file loads each file once, and runs each
//! test in its own copy of that sandbox with its own budgets. So the tests share nothing, an
//! endless loop or a denied capability stops one test only, and a file with many tests stays fast.
//! `--mutants` tries small changes to the source to see if the tests notice them.

use crate::error::render::{color_enabled, json_list, Obj, Style};
use crate::mcp::json::{parse, Json};
use crate::sandbox::{Dialect, ExecutionReceipt, SandboxError, WorkspaceSnapshot};
use crate::sandbox_cli::{flag_name, flag_value, render_error, PolicyArgs};
use crate::verify_keys::Project;
use std::io::IsTerminal;

/// `println!` for output that somebody can cut off, as `| head` does: then there is nobody to tell.
macro_rules! out {
    ($($x:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($x)*);
    }};
}
pub(crate) use out;

pub const USAGE: &str = "\
potato verify: test plain Python with made inputs, contracts and model checks, in the sandbox

Usage: potato verify FILE.py... [flags]

What it runs (the files stay plain Python; they can import each other):
  def test_x()                  one run; `async def` also tries other orders of the tasks
  def prop_x(n: int, s: str)    many inputs made from the annotations; fails when it raises
                                or returns False, and then shows the smallest inputs found
  @requires(..) @ensures(..)    contracts of a function, tested with made inputs
  class X(Model)                every state that a small model can reach
  Names come from `from ptl_verify import assume, requires, ensures, Between, Len, Model`.
  A finite set of inputs that is small enough runs completely (\"all 24 cases\").

  After the random cases of a property or a contract, a short search for a proof shows that it
  holds for every input (whole numbers, conditions, loops, short lists).

Tests:
  -k TEXT               only the tests with TEXT in their name
  --runs N              random cases for each test (default 200)
  --cases N             run every input when there are at most N (default 5000)
  --prove               every property and contract must hold for every input: search longer, say
                        why a proof is missing, and fail then; --no-prove: no proofs at all
  --seed N              other random cases (default 0; the same seed gives the same cases)
  --replay NAME:TAPE    run one failing case again
  --mutants[=N]         make up to N (default 100) small changes to the code and list the ones
                        that no test finds; --min-score P fails under P percent
  --no-cache            run every test. A test that passed does not run again while the code that it
                        can reach, and the flags, stay the same: it shows `(saved)`
  --list                print the names of the tests
  --json                print a ptl.verify/1 report

Sandbox (each test has these budgets; a flag of `potato sandbox` works here too):
  --fuel N (50000000)  --memory-mb N (256)  --timeout-ms N (10000)  --mount VPATH=HOST

Exit codes: 0 every test passed, 1 a test failed (or a proof is missing, with --prove), 2 bad usage.
";

/// One Python file: its module name and text.
struct File {
    path: String,
    module: String,
    text: String,
}

/// The files with the sandbox in which each one is loaded (and one without any).
struct Suite {
    files: Vec<File>,
    empty: WorkspaceSnapshot,
    loaded: Vec<WorkspaceSnapshot>,
    /// The same with the prover, for the first proof of a file.
    proving: Vec<std::cell::OnceCell<WorkspaceSnapshot>>,
}

struct Options {
    policy: PolicyArgs,
    /// The flags of the sandbox as the user wrote them, for the `replay` line.
    shown: String,
    only: Option<String>,
    runs: u64,
    cases: u64,
    replay: Option<(String, String)>,
    mutants: Option<usize>,
    min_score: f64,
    prove: Prove,
    cache: bool,
}

/// Whether to look for proofs, and whether they must exist.
#[derive(Clone, Copy, PartialEq)]
enum Prove {
    No,
    Try,
    Must,
}

struct Test {
    file: usize,
    name: String,
    line: String,
}

/// The result of one test: the JSON of `ptl_verify.Report`, plus what the host saw.
struct Outcome {
    ok: bool,
    json: String,
    report: Json,
    fuel: u64,
    ms: f64,
    /// What the search for a proof gave, for a test without a failure and with inputs.
    proof: Option<Proof>,
    /// From an earlier run, with the same code.
    saved: bool,
}

/// `text`: what is proved, or why nothing is.
struct Proof {
    full: bool,
    part: bool,
    text: String,
}

/// `potato verify ...`; `None` for other commands.
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("verify") {
        return None;
    }
    Some(run(&args[1..]).unwrap_or_else(|msg| {
        eprintln!("potato verify: {msg}\nTry: potato verify --help");
        2
    }))
}

fn count(flag: &str, v: &str) -> Result<u64, String> {
    v.parse().ok().filter(|n| (1..=100_000_000).contains(n)).ok_or_else(|| format!("{flag} needs a whole number from 1, got `{v}`"))
}

fn run(args: &[String]) -> Result<i32, String> {
    let policy = PolicyArgs { fuel: 50_000_000, memory_mb: 256, timeout_ms: 10_000, output_kb: 1024, ..PolicyArgs::default() };
    let mut o = Options { policy, shown: String::new(), only: None, runs: 200, cases: 5000, replay: None, mutants: None, min_score: 0.0, prove: Prove::Try, cache: true };
    let (mut paths, mut json, mut list, mut no_color) = (vec![], false, false, false);
    let mut i = 0;
    while i < args.len() {
        let (arg, start) = (args[i].as_str(), i);
        let flag = flag_name(arg);
        match flag {
            "-h" | "--help" => {
                out!("{}", USAGE.trim_end());
                return Ok(0);
            }
            "--json" if arg == flag => json = true,
            "--list" if arg == flag => list = true,
            "--no-color" if arg == flag => no_color = true,
            "--prove" if arg == flag => o.prove = Prove::Must,
            "--no-cache" if arg == flag => o.cache = false,
            "--no-prove" if arg == flag => o.prove = Prove::No,
            "-k" | "--filter" => o.only = Some(flag_value(args, &mut i, flag)?.to_string()),
            "--runs" => o.runs = count(flag, flag_value(args, &mut i, flag)?)?,
            "--cases" => o.cases = count(flag, flag_value(args, &mut i, flag)?)?,
            "--replay" => {
                let v = flag_value(args, &mut i, flag)?;
                let (name, tape) = v.rsplit_once(':').ok_or("--replay needs NAME:TAPE, as a failing test prints it")?;
                if tape.split('.').any(|n| n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())) {
                    return Err(format!("--replay: `{tape}` is not a tape, as a failing test prints it"));
                }
                o.replay = Some((name.into(), tape.into()));
            }
            // the number is optional, so it needs the `=`
            "--mutants" => o.mutants = Some(if arg == flag { 100 } else { count(flag, flag_value(args, &mut i, flag)?)? as usize }),
            "--min-score" => {
                let v = flag_value(args, &mut i, flag)?;
                o.min_score = v.trim_end_matches('%').parse().ok().filter(|p| (0.0..=100.0).contains(p)).ok_or("--min-score needs a percentage from 0 to 100")?;
                o.mutants = o.mutants.or(Some(100));
            }
            _ if o.policy.take(args, &mut i)? => args[start..=i].iter().for_each(|a| o.shown += &format!(" {}", word(a))),
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}")),
            _ => paths.push(arg.to_string()),
        }
        i += 1;
    }
    if paths.is_empty() {
        return Err("give a Python file: potato verify shop.py".into());
    }
    let files = paths.into_iter().map(read).collect::<Result<Vec<_>, _>>()?;
    for (i, f) in files.iter().enumerate() {
        if let Some(g) = files[..i].iter().find(|g| g.module == f.module) {
            return Err(format!("{} and {} are the same module `{}`; test them one after the other", g.path, f.path, f.module));
        }
    }
    let color = !json && std::io::stdout().is_terminal() && color_enabled(no_color);
    let style = Style::new(color);

    let bad = |path: &str, e: &SandboxError| {
        let text = render_error(path, e);
        if json {
            out!("{}", Obj::new().str("schema", "ptl.verify/1").bool("ok", false).str("error", &text).finish());
        } else {
            eprintln!("{text}");
        }
        Ok(1)
    };
    let mut suite = match start(files, &o) {
        Ok(s) => s,
        Err(e) => return bad("potato verify", &e),
    };
    let mut tests = vec![];
    for at in 0..suite.files.len() {
        match load(&suite.empty, &suite.files[at], None) {
            Ok((loaded, list)) => {
                for t in parse(&list)?.array().unwrap_or_default() {
                    let name = t.get("name").and_then(Json::text).unwrap_or_default().to_string();
                    let line = number(t, "line");
                    tests.push(Test { file: at, name, line });
                }
                suite.loaded.push(loaded);
                suite.proving.push(Default::default());
            }
            Err(e) => return bad(&suite.files[at].path, &e),
        }
    }
    let files = &suite.files;
    let all: Vec<String> = tests.iter().map(|t| t.name.clone()).collect();
    if let Some(name) = o.replay.as_ref().map(|(name, _)| name).or(o.only.as_ref()) {
        let exact = o.replay.is_some();
        tests.retain(|t| if exact { t.name == *name } else { t.name.contains(name.as_str()) });
    }
    if tests.is_empty() {
        let known = if all.is_empty() { "a file needs `test_*` or `prop_*` functions, contracts or a `Model`".into() } else { format!("the names are: {}", all.join(", ")) };
        return Err(format!("no tests found; {known}"));
    }
    if list {
        for t in &tests {
            out!("{}:{}: {}", files[t.file].path, t.line, t.name);
        }
        return Ok(0);
    }

    let wide = tests.iter().map(|t| t.name.chars().count()).max().unwrap_or(0).min(40);
    let mut done = vec![];
    let texts: Vec<(&str, &str)> = suite.files.iter().map(|f| (f.module.as_str(), f.text.as_str())).collect();
    let project = Project::new(&texts);
    let mut cache = Cache::open(&suite, project.as_ref(), &tests, &o);
    for (at, t) in tests.iter().enumerate() {
        let r = cache.as_ref().and_then(|c| c.find(at)).unwrap_or_else(|| {
            let r = one(&suite, project.as_ref(), t, &o);
            if o.prove != Prove::No && o.replay.is_none() { proved(&suite, &project, t, &o, r) } else { r }
        });
        if let Some(c) = &mut cache {
            c.add(at, &r);
        }
        if !json {
            print_test(files, t, &r, wide, &style, &o);
        }
        done.push(r);
    }
    if let Some(c) = cache {
        c.save();
    }
    let failed = done.iter().filter(|r| !r.ok).count();
    let mut score = None;
    if let Some(limit) = o.mutants {
        if failed == 0 {
            let s = mutants(&suite, &tests, &all, &done, &o, limit)?;
            if !json {
                s.print(files, &style);
            }
            score = Some(s);
        } else if !json {
            out!("No mutants: first make every test pass.");
        }
    }
    let open = done.iter().filter(|r| r.proof.as_ref().is_some_and(|p| !p.full)).count();
    let good = failed == 0 && (open == 0 || o.prove != Prove::Must) && score.as_ref().is_none_or(|s| s.percent() >= o.min_score);
    if json {
        let list = json_list(tests.iter().zip(&done).map(|(t, r)| {
            let mut out = Obj::new().str("file", &files[t.file].path).raw("line", &t.line).raw("report", &r.json);
            if let Some(p) = &r.proof {
                out = out.raw("proof", &Obj::new().bool("every_input", p.full).str("text", &p.text).finish());
            }
            if r.saved {
                out = out.bool("saved", true);
            }
            out.num("fuel", r.fuel).num("ms", format!("{:.3}", r.ms)).finish()
        }));
        let mut out = Obj::new().str("schema", "ptl.verify/1").bool("ok", good).num("passed", done.len() - failed).num("failed", failed).num("seed", o.policy.seed).raw("tests", &list);
        if let Some(s) = &score {
            out = out.raw("mutants", &s.json(files));
        }
        out!("{}", out.finish());
    } else {
        let ms = done.iter().filter(|r| !r.saved).fold(0.0, |all, r| all + r.ms);
        let mut text = format!("{} passed", done.len() - failed);
        if failed > 0 {
            text += &format!(", {failed} failed");
        }
        let full = done.iter().filter(|r| r.proof.as_ref().is_some_and(|p| p.full)).count();
        if full > 0 {
            text += &format!(", {full} proved");
        }
        if open > 0 && o.prove == Prove::Must {
            text += &format!(", {open} without a proof");
        }
        let saved = done.iter().filter(|r| r.saved).count();
        if saved > 0 {
            text += &format!(", {saved} saved from an earlier run");
        }
        out!("\n{}{text}{} in {ms:.0} ms", if good { style.cyan } else { style.red }, style.reset);
    }
    Ok(i32::from(!good))
}

fn read(path: String) -> Result<File, String> {
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let module = module_name(&path)?;
    if ptl_py::library().contains(&&*module) {
        return Err(format!("{path}: `{module}` is a module of the standard library, which an import finds first; give the file another name"));
    }
    Ok(File { module, path, text })
}

pub(crate) fn module_name(path: &str) -> Result<String, String> {
    let module = std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
    let good = module.chars().enumerate().all(|(i, c)| c == '_' || if i == 0 { c.is_alphabetic() } else { c.is_alphanumeric() });
    if !good || module.is_empty() || !path.ends_with(".py") {
        return Err(format!("{path}: the file name must be a Python module name, like shop.py"));
    }
    Ok(module)
}

pub(crate) fn number(o: &Json, key: &str) -> String {
    match o.get(key) {
        Some(Json::Number(n)) => n.clone(),
        _ => "0".into(),
    }
}

/// A word of a command line, in quotes when a shell needs them.
fn word(s: &str) -> String {
    let plain = !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "-_./=:,+@%".contains(c));
    if plain { s.into() } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

/// A sandbox with all files in it and `ptl_verify` ready.
fn start(files: Vec<File>, o: &Options) -> Result<Suite, SandboxError> {
    let mut sb = o.policy.sandbox(Dialect::Python);
    for f in &files {
        sb = sb.with_read_only_file(&format!("{}.py", f.module), f.text.as_bytes().to_vec());
    }
    let mut w = sb.workspace();
    match w.eval("import ptl_verify").error {
        Some(e) => Err(e),
        None => Ok(Suite { files, empty: w.snapshot(), loaded: vec![], proving: vec![] }),
    }
}

/// Import a file in a copy of `empty` and list its tests. `change` is another text for one file.
fn load(empty: &WorkspaceSnapshot, file: &File, change: Option<(&File, &str)>) -> Result<(WorkspaceSnapshot, String), SandboxError> {
    let mut w = empty.fork();
    if let Some((f, text)) = change {
        w.virtual_fs_mut().insert(&format!("{}.py", f.module), text.as_bytes().to_vec(), true);
    }
    let r = w.eval(&format!("ptl_verify._load('{}')", file.module));
    match r.error {
        Some(e) => Err(e),
        None => Ok((w.snapshot(), r.result_json)),
    }
}

/// Run one step of `ptl_verify._job` in a copy of a sandbox that has the module.
fn step(loaded: &WorkspaceSnapshot, module: &str, policy: &PolicyArgs, job: &Obj) -> ExecutionReceipt {
    let mut w = loaded.fork();
    *w.policy_mut() = policy.sandbox(Dialect::Python).policy().clone();
    w.eval(&format!("ptl_verify._job('{module}', {})", quote(&job.clone().finish())))
}

/// A job for a test. Its cases use the constants of the code that it can reach, not those of `unused`.
fn job(op: &str, o: &Options, unused: &[&str]) -> Obj {
    Obj::new().raw("unused", &json_list(unused.iter().map(|n| quote(n)))).str("op", op).num("runs", o.runs).num("cases", o.cases).num("seed", o.policy.seed)
}

fn one(suite: &Suite, project: Option<&Project>, t: &Test, o: &Options) -> Outcome {
    let (loaded, module) = (&suite.loaded[t.file], suite.files[t.file].module.as_str());
    let run = |policy: &PolicyArgs, job: &Obj| step(loaded, module, policy, job);
    let unused = project.map(|p| p.unused(module, &t.name)).unwrap_or_default();
    let job = |op: &str| job(op, o, &unused);
    let mut j = job("run").str("name", &t.name);
    if let Some((_, tape)) = &o.replay {
        j = j.str("replay", tape);
    }
    let r = run(&o.policy, &j);
    let outcome = |json: String| {
        let report = parse(&json).unwrap_or(Json::Null);
        let ok = matches!(report.get("status").and_then(Json::text), Some("passed" | "exhaustive"));
        Outcome { ok, json, report, fuel: r.fuel_used, ms: r.elapsed_ms, proof: None, saved: false }
    };
    let Some(e) = &r.error else { return outcome(r.result_json.clone()) };
    // The sandbox stopped the test. Run it again with a note of each case to find out more. The
    // note is on standard output: `:` and the entries of a case, `+` when it ran to its end, `!`
    // and a case that failed. This run has more memory and time for the notes, so it decides nothing.
    let watch = PolicyArgs { output_kb: 32 << 10, memory_mb: o.policy.memory_mb + 64, timeout_ms: o.policy.timeout_ms * 2, ..o.policy.clone() };
    let w = run(&watch, &j.clone().bool("watch", true));
    let status = |json: &str| parse(json).ok().and_then(|r| r.get("status").and_then(Json::text).map(str::to_string)).unwrap_or_default();
    if w.ok && status(&w.result_json) == "failed" {
        return outcome(w.result_json);
    }
    let replay = |tape: &str| run(&o.policy, &job("run").str("name", &t.name).str("replay", tape));
    let limit = format!("the limit {} ended the search", e.code);
    let smaller_note = format!("{limit} for smaller inputs");
    let mut fault = (e.code.to_string(), e.message.clone(), e.hint.clone());
    let mut stopped = None;
    let mut state = false;
    if let Some(tape) = w.stdout.rsplit('\n').find_map(|l| l.strip_prefix('!')) {
        // a case failed, and the search for smaller inputs used the rest of the budget
        let again = replay(tape);
        match again.error {
            None if status(&again.result_json) == "failed" => return outcome(noted(&again.result_json, &smaller_note)),
            None => {
                fault = (String::new(), "a case failed, but it does not fail alone".into(), Some("the code keeps state between calls".into()));
                state = true;
            }
            Some(x) => fault = (x.code.to_string(), x.message, x.hint),
        }
        stopped = Some(tape);
    }
    let tapes: Vec<&str> = w.stdout.split('\n').filter_map(|l| l.strip_prefix(':')).map(|l| if l.is_empty() { "0" } else { l.trim_end_matches('.') }).collect();
    let mut ran = w.stdout.split('\n').filter(|l| *l == "+").count();
    if stopped.is_none() && o.replay.is_none() && e.code != "R222" && tapes.len() > 1 {
        // is there a case that goes over the budget on its own? The last one, when the second run
        // stopped too; else each one can be it
        let start = std::time::Instant::now();
        let some = if w.ok { &tapes[..] } else { &tapes[tapes.len() - 1..] };
        for tape in some {
            let again = replay(tape);
            match again.error {
                None if status(&again.result_json) == "failed" => return outcome(noted(&again.result_json, &smaller_note)),
                None => ran += usize::from(!w.ok && status(&again.result_json) != "error"),
                Some(x) => {
                    fault = (x.code.to_string(), x.message, x.hint);
                    stopped = Some(tape);
                    break;
                }
            }
            if start.elapsed().as_millis() as u64 > 4 * o.policy.timeout_ms.max(1000) {
                break;
            }
        }
        if stopped.is_none() {
            // each case is good on its own: all of them together used the budget
            let out = Obj::new().str("name", &t.name);
            return outcome(if ran == 0 {
                out.str("status", "error").str("error", &format!("no input is allowed: all {} were skipped", tapes.len())).str("note", &limit).finish()
            } else {
                let count = format!("{ran} case{}", if ran == 1 { "" } else { "s" });
                out.str("status", "passed").num("cases", ran).str("count", &count).str("note", &format!("{limit} after {count}; no case failed")).finish()
            });
        }
    }
    let (code, message, hint) = fault;
    let mut out = Obj::new().str("name", &t.name).str("status", "failed").str("error", format!("{code} {message}").trim_start()).opt_str("note", hint.as_deref());
    let tape = stopped.or(tapes.last().copied()).unwrap_or("0");
    let tape = if state { tape.to_string() } else { smaller(tape, &|tape: &str| replay(tape).error.is_some_and(|x| x.code == code)) };
    let shown = run(&o.policy, &job("run").str("name", &t.name).str("show", &tape));
    if shown.ok {
        let pairs = parse(&shown.result_json).ok();
        if pairs.as_ref().and_then(Json::array).is_some_and(|p| !p.is_empty()) {
            out = out.raw("inputs", &shown.result_json);
        }
        out = out.str("replay", &tape);
    }
    outcome(out.finish())
}

/// Look for a proof after the cases of a test passed. The proof can also find an input that fails.
fn proved(suite: &Suite, project: &Option<Project>, t: &Test, o: &Options, mut r: Outcome) -> Outcome {
    let get = |r: &Json, key: &str| r.get(key).and_then(Json::text).unwrap_or_default().to_string();
    let kind = get(&r.report, "kind");
    if !r.ok || get(&r.report, "status") == "exhaustive" || kind == "test" {
        return r;
    }
    if matches!(kind.as_str(), "property" | "contract" | "") {
        // a short search has less time, so that tests without a proof stay fast
        let must = o.prove == Prove::Must;
        let policy = if must { o.policy.clone() } else { PolicyArgs { timeout_ms: o.policy.timeout_ms.min(1000), ..o.policy.clone() } };
        let job = job("prove", o, &[]).str("name", &t.name).num("effort", if must { "1.0" } else { "0.2" });
        let module = &suite.files[t.file].module;
        // the prover reads only the lines that the test needs
        let job = match project {
            Some(p) => job.raw("files", &p.slice(module, &t.name).iter().fold(Obj::new(), |o, (name, text)| o.str(name, text)).finish()),
            None => job,
        };
        let ready = suite.proving[t.file].get_or_init(|| {
            let mut w = suite.loaded[t.file].fork();
            w.eval("import ptl_prove");
            w.snapshot()
        });
        let p = step(ready, module, &policy, &job);
        r.ms += p.elapsed_ms;
        let report = parse(&p.result_json).unwrap_or(Json::Null);
        let status = if p.ok { get(&report, "status") } else { String::new() };
        if status == "failed" {
            // it must fail in a new copy too, as the `replay:` line does
            let tape = get(&report, "replay");
            let again = step(&suite.loaded[t.file], module, &o.policy, &self::job("run", o, &[]).str("name", &t.name).str("replay", &tape));
            if again.ok && parse(&again.result_json).is_ok_and(|r| get(&r, "status") != "failed") {
                r.proof = Some(Proof { full: false, part: false, text: "the code keeps state between calls".into() });
                return r;
            }
            return Outcome { ok: false, json: p.result_json, report, proof: None, ..r };
        }
        let text = match (&p.error, status.as_str()) {
            (None, "proved" | "bounded") => get(&report, "count"),
            (None, _) => get(&report, "proof"),
            (Some(e), _) => format!("the search for a proof ended with {} {}", e.code, e.message),
        };
        r.proof = Some(Proof { full: status == "proved", part: status == "bounded", text });
    } else {
        let text = if kind == "schedule" { "there are more orders of the tasks than it tried" } else { "there are more states than it looked at" };
        r.proof = Some(Proof { full: false, part: false, text: text.into() });
    }
    r
}

/// The results of tests that passed, from earlier runs: a line of JSON for each key. A key is a
/// digest of this program, the flags and the code that the test can reach (`verify_keys`).
struct Cache {
    path: std::path::PathBuf,
    keys: Vec<String>,
    lines: Vec<(String, String)>,
    new: Vec<(String, String)>,
}

impl Cache {
    /// `None` when there is no place for it, or when a result can depend on more than the code.
    fn open(suite: &Suite, project: Option<&Project>, tests: &[Test], o: &Options) -> Option<Cache> {
        let p = &o.policy;
        if !o.cache || o.replay.is_some() || o.mutants.is_some() || !p.deterministic || !p.allow_hosts.is_empty() {
            return None;
        }
        let dir = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
        let home = dir("POTATO_CACHE_DIR").or_else(|| {
            let base = dir("XDG_CACHE_HOME").or_else(|| dir("LOCALAPPDATA")).or_else(|| Some(dir("HOME")?.join(".cache")))?;
            Some(base.join("potato"))
        })?;
        let program = std::env::current_exe().and_then(std::fs::metadata).ok()?;
        let made = program.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        let mut flags = format!(
            "{} {} {made} {} {} {} {} {} {} {} {} {}",
            env!("CARGO_PKG_VERSION"), program.len(), o.runs, o.cases, o.prove as u8, p.seed, p.fuel, p.memory_mb, p.timeout_ms, p.output_kb, p.jit
        );
        for m in &p.mounts {
            flags += &format!(" {:?} {} {}", m.path, m.writable, digest(&m.bytes));
        }
        let project = project?;
        let keys = tests.iter().map(|t| digest(format!("{flags} {}", project.key(&suite.files[t.file].module, &t.name)).as_bytes())).collect();
        let places: Vec<String> = suite.files.iter().map(|f| std::fs::canonicalize(&f.path).map(|p| p.display().to_string()).unwrap_or_default()).collect();
        let path = home.join("verify").join(format!("{}.jsonl", &digest(places.join("\n").as_bytes())[..32]));
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let lines = text.lines().filter_map(|l| Some((parse(l).ok()?.get("key")?.text()?.to_string(), l.to_string()))).collect();
        Some(Cache { path, keys, lines, new: vec![] })
    }

    fn find(&self, at: usize) -> Option<Outcome> {
        let line = parse(&self.lines.iter().find(|(key, _)| *key == self.keys[at])?.1).ok()?;
        let json = line.get("report")?.text()?.to_string();
        let flag = |name: &str| matches!(line.get(name), Some(Json::Bool(true)));
        let proof = line.get("proof").and_then(Json::text).map(|text| Proof { full: flag("full"), part: flag("part"), text: text.into() });
        let report = parse(&json).ok()?;
        Some(Outcome { ok: true, report, json, fuel: number(&line, "fuel").parse().ok()?, ms: number(&line, "ms").parse().ok()?, proof, saved: true })
    }

    /// Keep a result that the same code always gives: not one that a limit of time ended.
    fn add(&mut self, at: usize, r: &Outcome) {
        // (a line number in the text of a proof can be another one the next time)
        let limited = r.report.get("note").and_then(Json::text).is_some_and(|n| n.contains("the limit "));
        if !r.ok || limited || r.proof.as_ref().is_some_and(|p| p.text.contains(" ended with R") || p.text.contains(" in line ")) {
            return;
        }
        let mut line = Obj::new().str("key", &self.keys[at]).num("fuel", r.fuel).num("ms", format!("{:.3}", r.ms)).str("report", &r.json);
        if let Some(p) = &r.proof {
            line = line.bool("full", p.full).bool("part", p.part).str("proof", &p.text);
        }
        self.new.push((self.keys[at].clone(), line.finish()));
    }

    /// Write the results of this run, then those of earlier ones: the newest first, some for each test.
    fn save(mut self) {
        let known: std::collections::HashSet<String> = self.new.iter().map(|(key, _)| key.clone()).collect();
        if self.new.iter().all(|n| self.lines.contains(n)) {
            return;
        }
        self.new.extend(self.lines.into_iter().filter(|(key, _)| !known.contains(key)));
        self.new.truncate(4 * self.keys.len() + 200);
        let text: String = self.new.iter().map(|(_, line)| format!("{line}\n")).collect();
        let part = self.path.with_extension(format!("{}.tmp", std::process::id()));
        // a cache that cannot be written is no failure of a test
        let _ = self.path.parent().map(std::fs::create_dir_all);
        if std::fs::write(&part, text).is_err() || std::fs::rename(&part, &self.path).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    ptl_rt::sandbox::sha256_hex(bytes)
}

/// A report with a note, if it has none.
fn noted(json: &str, note: &str) -> String {
    if json.contains("\"note\":") {
        return json.into();
    }
    format!("{}, \"note\": {}}}", json.trim_end().trim_end_matches('}'), quote(note))
}

/// Lower the entries of a tape that the sandbox stops, for a short time. The engine cannot do this:
/// a budget fault ends its run.
fn smaller(tape: &str, stops: &dyn Fn(&str) -> bool) -> String {
    let start = std::time::Instant::now();
    let Ok(mut best) = tape.split('.').map(|n| u128::from_str_radix(n, 36)).collect::<Result<Vec<_>, _>>() else { return tape.into() };
    let text = |v: &[u128]| v.iter().map(|n| base36(*n)).collect::<Vec<_>>().join(".");
    let stops = |v: &[u128]| start.elapsed().as_secs() < 4 && stops(&text(v));
    for at in 0..best.len() {
        // the smallest entry that still stops, when each larger one does too; the last bit stays,
        // because it is the sign of a whole number
        let bit = best[at] % 2;
        let (mut low, mut high) = (0, best[at] / 2);
        let lowered = |n: u128| {
            let mut trial = best.clone();
            trial[at] = n * 2 + bit;
            stops(&trial)
        };
        // up from the small ones first: a run that does not stop there is short, one that stops is long
        let mut near = 0;
        while near < high {
            if lowered(near) {
                high = near;
                break;
            }
            low = near + 1;
            near = near * 2 + 1;
        }
        while low < high {
            let middle = low + (high - low) / 2;
            if lowered(middle) { high = middle } else { low = middle + 1 }
        }
        best[at] = high * 2 + bit;
    }
    text(&best)
}

fn base36(mut n: u128) -> String {
    let mut out = vec![];
    loop {
        out.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

fn print_test(files: &[File], t: &Test, r: &Outcome, wide: usize, s: &Style, o: &Options) {
    let file = &files[t.file];
    let get = |key: &str| r.report.get(key).and_then(Json::text).unwrap_or_default();
    if r.ok {
        let count = match &r.proof {
            Some(p) if p.full => p.text.clone(),
            Some(p) if p.part => format!("{}, {}", get("count"), p.text),
            _ => get("count").to_string(),
        };
        let count = if r.saved { count + " (saved)" } else { count };
        let missing = r.proof.as_ref().filter(|p| !p.full && o.prove == Prove::Must);
        let (color, word) = if missing.is_some() { (s.yellow, "NO PROOF") } else { (s.cyan, "ok") };
        out!("{color}{word:<8}{}{}{:wide$}  {}{count}{}", s.reset, if missing.is_some() { "  " } else { "" }, t.name, s.dim, s.reset);
        if let Some(p) = missing.filter(|p| !p.part) {
            out!("          {}", p.text);
        }
        if !get("note").is_empty() {
            out!("          {}", get("note"));
        }
        return;
    }
    out!("{}FAILED{}  {}{}{}  {}:{}", s.red, s.reset, s.bold, t.name, s.reset, file.path, t.line);
    for step in r.report.get("trace").and_then(Json::array).unwrap_or_default() {
        out!("    {}", step.text().unwrap_or_default());
    }
    for pair in r.report.get("inputs").and_then(Json::array).unwrap_or_default() {
        if let Some([Json::String(name), Json::String(value)]) = pair.array() {
            out!("    {name} = {value}");
        }
    }
    let at = get("where");
    out!("    {}{}{}{}", s.yellow, get("error"), s.reset, if at.is_empty() { String::new() } else { format!("  ({at})") });
    if let Some((name, line)) = at.rsplit_once(':') {
        let from = files.iter().find(|f| std::path::Path::new(&f.path).file_name().is_some_and(|n| n == name));
        let text = from.and_then(|f| f.text.lines().nth(line.parse::<usize>().ok()?.checked_sub(1)?));
        if let Some(text) = text {
            out!("    {}{line} | {}{}", s.dim, text.trim(), s.reset);
        }
    }
    if !get("note").is_empty() {
        out!("    note: {}", get("note"));
    }
    if !get("output").trim().is_empty() {
        for line in get("output").lines().take(10) {
            out!("    | {line}");
        }
    }
    if !get("replay").is_empty() && r.report.get("inputs").is_some() | r.report.get("trace").is_some() {
        let paths: Vec<String> = std::iter::once(file).chain(files.iter().filter(|f| f.path != file.path)).map(|f| word(&f.path)).collect();
        out!("    {}replay: potato verify {}{} --replay {}:{}{}", s.dim, paths.join(" "), o.shown, t.name, get("replay"), s.reset);
    }
}

/// A small change to a source, and the test that found it.
struct Mutant {
    file: usize,
    line: usize,
    column: usize,
    old: String,
    new: String,
    found: bool,
}

struct Score {
    mutants: Vec<Mutant>,
    /// Tests that the sandbox stops here although nothing changed: they tell nothing.
    left_out: Vec<String>,
    tests: usize,
}

impl Score {
    fn found(&self) -> usize {
        self.mutants.iter().filter(|m| m.found).count()
    }

    fn percent(&self) -> f64 {
        if self.tests == 0 {
            0.0
        } else if self.mutants.is_empty() {
            100.0
        } else {
            self.found() as f64 * 100.0 / self.mutants.len() as f64
        }
    }

    fn print(&self, files: &[File], s: &Style) {
        if !self.left_out.is_empty() {
            out!("\nleft out, because the tests do not end within their limits here: {}", self.left_out.join(", "));
        }
        if self.tests == 0 {
            out!("No score: no test is left.");
            return;
        }
        out!("\nmutants: the tests found {} of {} small changes ({:.0}%)", self.found(), self.mutants.len(), self.percent());
        for m in self.mutants.iter().filter(|m| !m.found) {
            let line = files[m.file].text.lines().nth(m.line - 1).unwrap_or_default();
            let new = if m.new.is_empty() { "(nothing)" } else { &m.new };
            out!("  {}{}:{}:{}{}  {} -> {new}  {}{}{}", s.yellow, files[m.file].path, m.line, m.column + 1, s.reset, m.old, s.dim, line.trim(), s.reset);
        }
        if self.found() < self.mutants.len() {
            out!("  No test fails after these changes. Add a test for each one that matters.");
        }
    }

    fn json(&self, files: &[File]) -> String {
        let missed = json_list(self.mutants.iter().filter(|m| !m.found).map(|m| {
            Obj::new().str("file", &files[m.file].path).num("line", m.line).num("col", m.column + 1).str("old", &m.old).str("new", &m.new).finish()
        }));
        let left_out = json_list(self.left_out.iter().map(|n| quote(n)));
        Obj::new().num("total", self.mutants.len()).num("found", self.found()).num("score", format!("{:.1}", self.percent())).raw("missed", &missed).raw("left_out", &left_out).finish()
    }
}

/// `text` with `old` at (line, column in characters) replaced by `new`.
fn changed(text: &str, line: usize, column: usize, old: &str, new: &str) -> Option<String> {
    let start: usize = text.split_inclusive('\n').take(line.checked_sub(1)?).map(str::len).sum();
    let rest = text.get(start..)?;
    let at = start + rest.char_indices().nth(column)?.0;
    text[at..].starts_with(old).then(|| format!("{}{new}{}", &text[..at], &text[at + old.len()..]))
}

fn mutants(suite: &Suite, tests: &[Test], all: &[String], done: &[Outcome], o: &Options, limit: usize) -> Result<Score, String> {
    let files = &suite.files;
    let names = json_list(all.iter().filter(|n| n.starts_with("test_") || n.starts_with("prop_")).map(|n| quote(n)));
    let mut found = vec![];
    for (at, f) in files.iter().enumerate() {
        let r = suite.empty.fork().eval(&format!("ptl_verify._mutants(open('{}.py').read(), {limit}, {names})", f.module));
        if let Some(e) = r.error {
            return Err(e.message);
        }
        for m in parse(&r.result_json)?.array().unwrap_or_default() {
            if let Some([Json::Number(line), Json::Number(column), Json::String(old), Json::String(new)]) = m.array() {
                found.push(Mutant { file: at, line: line.parse().unwrap_or(1), column: column.parse().unwrap_or(0), old: old.clone(), new: new.clone(), found: false });
            }
        }
    }
    if found.len() > limit {
        let n = found.len();
        let mut at = 0;
        found.retain(|_| {
            at += 1;
            at * limit / n != (at - 1) * limit / n
        });
    }
    // a change that makes the tests much longer counts as found
    let fuel: u64 = done.iter().map(|r| r.fuel).sum();
    let ms: f64 = done.iter().map(|r| r.ms).sum();
    let policy = PolicyArgs { fuel: (fuel * 5).max(2_000_000), timeout_ms: (ms as u64 * 5).max(o.policy.timeout_ms), ..o.policy.clone() };
    // each test with its number of random cases: fewer when a limit ended its search
    let runs = |r: &Outcome| match r.report.get("note").and_then(Json::text) {
        Some(note) if note.starts_with("the limit ") => number(&r.report, "cases"),
        _ => o.runs.to_string(),
    };
    let mut groups: Vec<Vec<(String, &str)>> = (0..files.len())
        .map(|run| tests.iter().zip(done).filter(|(t, _)| t.file == run).map(|(t, r)| (format!("[{}, {}]", quote(&t.name), runs(r)), t.name.as_str())).collect())
        .collect();
    let fails = |loaded: &WorkspaceSnapshot, run: usize, names: &[(String, &str)]| {
        let r = step(loaded, &files[run].module, &policy, &job("first", o, &[]).raw("names", &json_list(names.iter().map(|n| n.0.clone()))));
        r.error.is_some() || r.result_json != "\"\""
    };
    // tests that disturb each other in one sandbox each get their own here too
    let apart: Vec<bool> = groups.iter().enumerate().map(|(run, names)| !names.is_empty() && fails(&suite.loaded[run], run, names)).collect();
    let mut left_out = vec![];
    for (run, names) in groups.iter_mut().enumerate().filter(|(run, _)| apart[*run]) {
        names.retain(|n| {
            let bad = fails(&suite.loaded[run], run, std::slice::from_ref(n));
            if bad {
                left_out.push(n.1.to_string());
            }
            !bad
        });
    }
    let left: usize = groups.iter().map(Vec::len).sum();
    if left == 0 {
        return Ok(Score { mutants: vec![], left_out, tests: 0 });
    }
    let mut kept = vec![];
    for mut m in found {
        let Some(text) = changed(&files[m.file].text, m.line, m.column, &m.old, &m.new) else { continue };
        let mut valid = true;
        for (run, names) in groups.iter().enumerate().filter(|(_, names)| !names.is_empty()) {
            match load(&suite.empty, &files[run], Some((&files[m.file], &text))) {
                Ok((loaded, _)) => m.found = names.chunks(if apart[run] { 1 } else { names.len() }).any(|names| fails(&loaded, run, names)),
                Err(e) => {
                    valid = !e.code.starts_with('E') && !["SyntaxError", "IndentationError"].iter().any(|k| e.message.starts_with(k));
                    m.found = valid;
                }
            }
            if m.found || !valid {
                break;
            }
        }
        if valid {
            kept.push(m);
        }
    }
    Ok(Score { mutants: kept, left_out, tests: left })
}

pub(crate) fn quote(s: &str) -> String {
    ptl_rt::builtins::json::dumps_default(&ptl_rt::Value::from(s)).unwrap_or_default()
}
