//! R4's embeddable Yukon test runner. Every test starts with a fresh module and RNG;
//! selecting a failing test therefore reproduces its state without preceding tests.
use crate::{error::{Diag, SourceMap, envelope::TestEvent}, interp::yukon::{Interpreter, Options}, yukon::ast::StmtKind};
use ptl_rt::{builtins::host::{Host, MemoryHost}, RtResult};
use std::time::Instant;
pub const CAPTURE_LIMIT: usize = 4096;

pub fn append_bounded(out: &mut String, s: &str, limit: usize) -> bool {
    let mut end = s.len().min(limit.saturating_sub(out.len()));
    while !s.is_char_boundary(end) { end -= 1; }
    out.push_str(&s[..end]);
    end < s.len()
}
#[derive(Debug)]
pub struct TestHost { pub memory: MemoryHost, pub truncated: bool }
impl TestHost { pub fn new(input: &str) -> Self { Self { memory: MemoryHost::new(input), truncated: false } } }
impl Host for TestHost {
    fn write(&mut self, s: &str) -> RtResult<()> { self.truncated |= append_bounded(&mut self.memory.output, s, CAPTURE_LIMIT); Ok(()) }
    fn read_line(&mut self) -> RtResult<Option<String>> { self.memory.read_line() }
    fn read_all(&mut self) -> RtResult<String> { self.memory.read_all() }
    fn time(&mut self) -> RtResult<f64> { self.memory.time() }
    fn perf_counter(&mut self) -> RtResult<f64> { self.memory.perf_counter() }
    fn sleep(&mut self, s: f64) -> RtResult<()> { self.memory.sleep(s) }
}
#[derive(Clone, Debug, Default)]
pub struct TestOptions {
    pub seed: u64,
    pub input: String,
    /// Substring match, OR across repeated filters.
    pub filters: Vec<String>,
    /// Exact (file, test name) selectors, used by rerun commands.
    pub only: Vec<(String, String)>,
    pub fail_fast: bool,
}
impl TestOptions {
    pub fn selects(&self, file: &str, name: &str) -> bool {
        (self.filters.is_empty() || self.filters.iter().any(|f| name.contains(f))) &&
        (self.only.is_empty() || self.only.iter().any(|(f,n)| f == file && n == name))
    }
}
#[derive(Debug)]
pub struct Report { pub events: Vec<TestEvent>, pub warnings: Vec<Diag>, pub sources: SourceMap }
fn is_python(file: &str) -> bool { crate::py_dialect::Dialect::for_path(file) == crate::py_dialect::Dialect::Python }
fn elapsed(start: Instant) -> u64 { start.elapsed().as_millis() as u64 }
fn shell(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }

pub fn run_tests(files: &[(String, String)], options: &TestOptions) -> Report {
    // The reference walker needs room to turn deep recursion into R208.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let files=files.to_vec(); let options=options.clone();
        return std::thread::Builder::new().stack_size(512*1024*1024)
            .spawn(move || run_tests_here(&files, &options)).expect("could not start the test runner")
            .join().expect("the test runner crashed");
    }
    #[allow(unreachable_code)]
    run_tests_here(files, options)
}
fn run_tests_here(files: &[(String, String)], options: &TestOptions) -> Report {
    let start = Instant::now();
    let mut sources = SourceMap::new();
    let mut parsed = Vec::new();
    let mut warnings = Vec::new();
    for (file, source) in files {
        sources.add(file, source);
        if is_python(file) {
            // every top-level `test_*` function, or the whole file when there is none
            let mut names: Vec<String> = ptl_py::plain_functions(source).unwrap_or_default().into_iter().filter(|n| n.starts_with("test_")).collect();
            if names.is_empty() { names.push("module".into()) }
            parsed.push((file, source, names));
            continue;
        }
        let checked = crate::yukon::check_typed_program(source, file);
        warnings.extend(checked.diags.iter().filter(|d| !d.is_error()).cloned());
        let names = checked.hir.program.body.iter().filter_map(|s| if let StmtKind::Test {name, ..} = &s.kind {Some(name.clone())} else {None}).collect::<Vec<_>>();
        parsed.push((file, source, names));
    }
    let count = parsed.iter().map(|(_,_,names)| names.len()).sum();
    let mut events = vec![TestEvent::Start { files: files.len(), tests: count }];
    let (mut passed, mut failed, mut skipped) = (0,0,0);
    let mut failures = Vec::new();
    let mut stop = false;
    for (file, source, names) in parsed {
        if stop { skipped += names.len(); continue; }
        if is_python(file) {
            for name in names {
                if stop || !options.selects(file, &name) { skipped += 1; continue; }
                let mut host = TestHost::new(&options.input);
                let test_start = Instant::now();
                let program = if name == "module" { source.clone() } else { format!("{source}\n\n{name}()\n") };
                let result = crate::py_dialect::run_python(&program, file, &[file.clone()], &mut host, options.seed)
                    .and_then(|code| if code == 0 { Ok(()) } else { Err(Diag::new("R200", format!("the test called sys.exit({code})"))) });
                match result {
                    Ok(()) => { passed += 1; events.push(TestEvent::Pass { test: name, file: file.clone(), ms: elapsed(test_start) }); }
                    Err(failure) => {
                        failed += 1;
                        failures.push((file.clone(), name.clone()));
                        events.push(TestEvent::Fail { test: name, file: file.clone(), ms: elapsed(test_start), failure, output: host.memory.output });
                        if options.fail_fast { stop = true; }
                    }
                }
            }
            continue;
        }
        let mut setup = Interpreter::new(TestHost::new(&options.input), Options {seed: options.seed, ..Options::default()});
        let setup_start = Instant::now();
        let result = setup.run(source, file).and_then(|code| if code == 0 {Ok(())} else {Err(Diag::new("R200",format!("setup called exit({code})")))});
        if let Err(failure) = result {
            failed += 1;
            events.push(TestEvent::Fail {test:"<setup>".into(), file:file.clone(), ms:elapsed(setup_start), failure, output: setup.runtime.host.memory.output});
            failures.push((file.clone(), "<setup>".into()));
            skipped += names.len();
            if options.fail_fast { stop = true; }
            continue;
        }
        for name in names {
            if stop || !options.selects(file, &name) { skipped += 1; continue; }
            let mut it = Interpreter::new(TestHost::new(&options.input), Options {seed: options.seed, ..Options::default()});
            let test_start = Instant::now();
            let result = it.run(source,file).and_then(|_| { it.runtime.host.memory.output.clear(); it.runtime.host.truncated = false; it.run_test(&name) });
            match result {
                Ok(()) => {passed += 1; events.push(TestEvent::Pass {test:name, file:file.clone(), ms:elapsed(test_start)});}
                Err(failure) => {
                    failed += 1;
                    failures.push((file.clone(),name.clone()));
                    events.push(TestEvent::Fail {test:name, file:file.clone(), ms:elapsed(test_start), failure, output:it.runtime.host.memory.output});
                    if options.fail_fast { stop = true; }
                }
            }
        }
    }
    let rerun = if failures.is_empty() {None} else {
        let mut paths = failures.iter().map(|(f,_)| f.clone()).collect::<Vec<_>>(); paths.sort(); paths.dedup();
        let paths = paths.iter().map(|f| shell(f)).collect::<Vec<_>>().join(" ");
        let selectors = failures.iter().filter(|(_,n)| n != "<setup>").map(|(f,n)| format!(" --only {} {}",shell(f),shell(n))).collect::<String>();
        Some(format!("potato test {paths}{selectors} --seed {}{} --json", options.seed, if options.input.is_empty() {String::new()} else {format!(" --input {}",shell(&options.input))}))
    };
    events.push(TestEvent::Summary {passed, failed, skipped, ms:elapsed(start), rerun});
    Report {events,warnings,sources}
}
