//! A5: transactional incremental Yukon sessions and the JSON-lines REPL.
//! Kept below the reference evaluator to share its private execution machinery.
use super::*;
use crate::error::{json_str, render::{json_list, Obj}};
use ptl_rt::builtins::{host::Host, json};
use std::{fs, io::{BufRead, Write}, path::{Path, PathBuf}, time::{Duration, Instant}};

// Reuse A2's strict dependency-free JSON reader for wire validation. The runtime
// decoder intentionally also accepts Python's non-finite JSON extensions.
#[path = "../agent/json.rs"]
mod wire_json;

const FILE: &str = "repl.ptl";
const PREVIEW: usize = 200;
const OUTPUT: usize = 64 * 1024;

/// Captures output and stages file writes until the transaction commits. REPL protocol
/// input belongs to the transport, so language input() sees EOF rather than JSON requests.
#[derive(Clone)]
struct ReplHost {
    output: String,
    files: BTreeMap<String, Vec<u8>>,
    start: Instant,
    deadline: Instant,
}
impl ReplHost {
    fn new(timeout: Duration, start: Instant) -> Self {
        let now = Instant::now();
        Self { output: String::new(), files: BTreeMap::new(), start, deadline: now + timeout }
    }
    fn check(&self) -> RtResult<()> {
        if Instant::now() >= self.deadline { Err(Fault::new("I700", "REPL evaluation exceeded its time limit")) } else { Ok(()) }
    }
}
impl Host for ReplHost {
    fn write(&mut self, text: &str) -> RtResult<()> {
        self.check()?;
        if self.output.len().saturating_add(text.len()) > OUTPUT { return Err(Fault::new("I701", "REPL output exceeds 64 KiB")); }
        self.output.push_str(text); Ok(())
    }
    fn read_line(&mut self) -> RtResult<Option<String>> { Ok(None) }
    fn read_all(&mut self) -> RtResult<String> { Ok(String::new()) }
    fn perf_counter(&mut self) -> RtResult<f64> { self.check()?; Ok(self.start.elapsed().as_secs_f64()) }
    fn read_file(&mut self, path: &str) -> RtResult<String> {
        String::from_utf8(self.read_bytes(path)?).map_err(ptl_rt::builtins::host::io_fault)
    }
    fn read_bytes(&mut self, path: &str) -> RtResult<Vec<u8>> {
        self.check()?;
        self.files.get(path).cloned().map(Ok).unwrap_or_else(|| fs::read(path).map_err(ptl_rt::builtins::host::io_fault))
    }
    fn write_file(&mut self, path: &str, text: &str) -> RtResult<()> { self.write_bytes(path, text.as_bytes()) }
    fn append_file(&mut self, path: &str, text: &str) -> RtResult<()> {
        let mut bytes = self.read_bytes(path).unwrap_or_default();
        bytes.extend_from_slice(text.as_bytes());
        self.write_bytes(path, &bytes)
    }
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> RtResult<()> {
        self.check()?; self.files.insert(path.into(), bytes.to_vec()); Ok(())
    }
    fn sleep(&mut self, seconds: f64) -> RtResult<()> {
        let duration = Duration::try_from_secs_f64(seconds).map_err(|_| Fault::out_of_range("sleep length must be finite and nonnegative"))?;
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(duration.min(remaining)); self.check()
    }
}

// A deadline is scoped to an eval, never shared across sessions or other threads.
thread_local! { static DEADLINE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) }; }
struct Deadline(Option<Instant>);
impl Deadline {
    fn enter(deadline: Instant) -> Self { Self(DEADLINE.with(|d| d.replace(Some(deadline)))) }
}
impl Drop for Deadline { fn drop(&mut self) { DEADLINE.with(|d| d.set(self.0)); } }
pub(super) fn checkpoint() -> RtResult<()> {
    if DEADLINE.with(|d| d.get().is_some_and(|end| Instant::now() >= end)) {
        Err(Fault::new("I700", "REPL evaluation exceeded its time limit"))
    } else { Ok(()) }
}

fn snapshot(s: &State) -> State {
    State {
        modules: s.modules.iter().map(|m| ModuleState { file: m.file.clone(), program: m.program.clone(),
            resolution: m.resolution.clone(), globals: m.globals.clone(), imports: m.imports.clone(), initialized: m.initialized }).collect(),
        functions: s.functions.clone(), frames: vec![], sources: s.sources.clone(), diagnostic: None,
        exit: None, max_depth: s.max_depth, allow_nonfinite: s.allow_nonfinite,
    }
}

/// Public for the later MCP adapter. A session lives on its owning thread (values use RC).
pub struct Session {
    state: State,
    rng: builtins::rng::Philox,
    source: String,
    inputs: Vec<String>,
    timeout: Duration,
    start: Instant,
    keep: Option<PathBuf>,
}
impl Default for Session { fn default() -> Self { Self::new(Duration::from_secs(10)) } }
impl Session {
    pub fn new(timeout: Duration) -> Self {
        Self { state: State::new(1000), rng: builtins::rng::Philox::new(0), source: String::new(), inputs: vec![], timeout, start: Instant::now(), keep: None }
    }
    pub fn export(&self) -> &str { &self.source }
    pub fn bindings(&self) -> Vec<(String, String)> {
        let Some(m) = self.state.modules.first() else { return vec![]; };
        let mut values: Vec<_> = m.globals.iter().filter_map(|(&id,v)| {
            let b = &m.resolution.bindings[id];
            (!b.name.starts_with("__repl_value_")).then(|| (b.name.clone(), preview(v)))
        }).collect();
        values.sort_by(|a,b| a.0.cmp(&b.0)); values
    }
    /// Parse/check the entire successful source, but execute only the added top-level
    /// items. Existing values and closure IDs are retained, including imported modules.
    pub fn eval(&mut self, input: &str) -> Result<Evaluation, Diag> {
        let host = ReplHost::new(self.timeout, self.start);
        let _deadline = Deadline::enter(host.deadline);
        let (code, result_name) = capture_expression(input, self.inputs.len());
        let source = format!("{}{}\n", self.source, code.trim_end());
        let checked = checked_source(&source, FILE);
        if let Some(d) = checked.diags.iter().find(|d| d.is_error()) { return Err(d.clone()); }
        checkpoint().map_err(diag_fault)?;
        let previous_lines = self.source.lines().count() as u32;
        let body: Vec<_> = checked.program.body.iter().filter(|s| s.pos.line > previous_lines).cloned().collect();
        let mut state = snapshot(&self.state);
        if state.modules.is_empty() {
            state.add_module(checked.program, checked.resolution, &source, FILE);
            state.modules[0].initialized = true;
        } else {
            // Adding a named function changes the resolver's hoisted binding IDs.
            // Source positions remain stable, so remap globals and lambda captures.
            let old = &state.modules[0].resolution;
            let by_pos: HashMap<_,_> = checked.resolution.bindings.iter().enumerate().map(|(i,b)| ((b.pos,b.name.as_str()),i)).collect();
            let ids: Vec<_> = old.bindings.iter().map(|b| by_pos[&(b.pos,b.name.as_str())]).collect();
            state.modules[0].globals = state.modules[0].globals.iter().map(|(&id,v)| (ids[id],v.clone())).collect();
            for f in &mut state.functions {
                if f.module == 0 { for id in &mut f.captures { *id = ids[*id]; } }
            }
            state.modules[0].program = checked.program;
            state.modules[0].resolution = checked.resolution;
            state.sources.add(FILE, &source);
            for stmt in &body {
                let (name, pos, params, fn_body, record, returns) = match &stmt.kind {
                    StmtKind::Fn {name,name_pos,params,body,returns} => (name,name_pos,params.clone(),body.clone(),None,returns.clone()),
                    StmtKind::Record {name,name_pos,fields} => (name,name_pos,fields.clone(),vec![],Some(RecordType::new(name,&fields.iter().map(|p|p.name.as_str()).collect::<Vec<_>>())),None),
                    _ => continue,
                };
                let id = state.functions.len() as u32;
                state.functions.push(Function {module:0,name:name.clone(),params,body:fn_body,expr:None,captures:vec![],record,pos:stmt.pos,returns});
                let binding = state.modules[0].resolution.references[pos];
                state.modules[0].globals.insert(binding, Value::Func(Func::new(FuncKind::User(id),name,vec![])));
            }
            let mut children: Vec<_> = state.modules[0].resolution.modules.clone().into_iter().collect();
            children.sort_by(|a,b| a.0.cmp(&b.0));
            for (name,child) in children {
                let text = fs::read_to_string(&child.file).unwrap_or_default();
                let id = state.add_module(child.program,*child.resolution,&text,&child.file);
                state.modules[0].imports.insert(name,id);
            }
        }
        let mut runtime = Runtime::new(host,0);
        runtime.rng = self.rng.clone();
        let _numerics = ptl_tensor::allow_nonfinite(false);
        state.frames.push(EvalFrame {module:0,sym:"<module>".into(),pos:Pos::new(previous_lines+1,1,previous_lines+1,1),values:BTreeMap::new(),test:false});
        let result = state.block(&body,&mut runtime);
        state.frames.pop();
        if state.exit.is_some() || matches!(result, Err(Signal::Exit(_))) {
            return Err(Diag::new("R216", "exit() ends an evaluation without committing session state"));
        }
        let exit = state.finish(result)?;
        if exit != 0 { return Err(Diag::new("R216",format!("evaluation exited with code {exit}"))); }
        runtime.host.check().map_err(diag_fault)?;
        let result_value = result_name.as_ref().and_then(|name| state.modules[0].resolution.scopes[0].binding(name))
            .and_then(|id| state.modules[0].globals.get(&id)).filter(|v| !matches!(v,Value::None)).map(preview);
        let mut changed: Vec<String> = state.modules[0].globals.iter().filter_map(|(&id,v)| {
            let name = &state.modules[0].resolution.bindings[id].name;
            if name.starts_with("__repl_value_") { return None; }
            let old = self.state.modules.first().and_then(|m| m.resolution.scopes[0].binding(name).and_then(|id|m.globals.get(&id)));
            if old.is_none_or(|old| !old.py_eq(v)) { Some(name.clone()) } else { None }
        }).collect();
        changed.sort();
        let mut inputs = self.inputs.clone(); inputs.push(input.into());
        for (path,bytes) in &runtime.host.files { fs::write(path,bytes).map_err(|e| io_diag(path,e))?; }
        if let Some(path) = &self.keep { save(path,&inputs)?; }
        self.state = state; self.rng = runtime.rng; self.source = source; self.inputs = inputs;
        Ok(Evaluation {value:result_value,stdout:runtime.host.output,changed})
    }
    pub fn reset(&mut self) -> Result<(), Diag> {
        if let Some(path) = &self.keep { save(path,&[])?; }
        self.state = State::new(1000); self.rng.seed(0); self.source.clear(); self.inputs.clear(); Ok(())
    }
    pub fn open(name: &str) -> Result<Self, Diag> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c,'-'|'_')) {
            return Err(Diag::new("A606","session name must contain only letters, digits, `-` or `_`"));
        }
        let path = PathBuf::from(".potato/repl").join(format!("{name}.ptlsession"));
        let mut session = Self::default();
        match fs::read_to_string(&path) {
            Ok(text) => for (line_no,line) in text.lines().enumerate() {
                let request = json::loads(line).map_err(diag_fault)?;
                let code = field(&request,"eval").and_then(|v|string_value(v).ok()).ok_or_else(|| Diag::new("A606",format!("invalid session entry at line {}",line_no+1)))?;
                session.eval(code)?;
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
            Err(e) => return Err(io_diag(&path.to_string_lossy(),e)),
        }
        session.keep = Some(path); Ok(session)
    }
    /// One input line produces one reply, including malformed requests; a bad request
    /// never terminates a live session. Unknown fields are ignored.
    pub fn request(&mut self, line: &str) -> String {
        let wire = match wire_json::parse(line) {
            Ok(v) => v,
            Err(msg) => return failure("null", Diag::new("A606", msg)),
        };
        let object = match wire.object() {
            Ok(v) => v,
            Err(msg) => return failure("null", Diag::new("A606", msg)),
        };
        let request = match json::loads(line) { Ok(v) => v, Err(f) => return failure("null",diag_fault(f)) };
        let id = match field(&request,"id") {
            None | Some(Value::None) => "null".into(),
            Some(Value::Int(n)) => n.to_string(),
            Some(Value::Str(s)) => json_str(s.as_str()),
            _ => return failure("null",Diag::new("A606","id must be an integer, string or null")),
        };
        for key in ["eval", "cmd", "file"] {
            if let Some(v) = object.get(key) {
                if let Err(msg) = v.string() {
                    return failure(&id, Diag::new("A606", format!("{key}: {msg}")));
                }
            }
        }
        let result = (|| {
            if !matches!(request,Value::Dict(_)) { return Err(Diag::new("A606","REPL request must be an object")); }
            let eval = field(&request,"eval"); let cmd = field(&request,"cmd");
            if eval.is_some() == cmd.is_some() { return Err(Diag::new("A606","provide exactly one of eval or cmd")); }
            if let Some(code) = eval {
                let code = string_value(code).map_err(diag_fault)?;
                return self.eval(code).map(|r|r.reply(&id));
            }
            match string_value(cmd.unwrap()).map_err(diag_fault)? {
                "bindings" => Ok(base(&id).raw("bindings",&json_list(self.bindings().iter().map(|(name,value)| Obj::new().str("name",name).str("value",value).finish()))).finish()),
                "export" => Ok(base(&id).str("source",self.export()).finish()),
                "reset" => { let changed: Vec<_> = self.bindings().into_iter().map(|(n,_)|n).collect(); self.reset()?; Ok(base(&id).raw("changed",&json_list(changed.iter().map(|s|json_str(s)))).finish()) },
                "load" => {
                    let file = field(&request,"file").and_then(|v|string_value(v).ok()).ok_or_else(|| Diag::new("A606","load needs a file string"))?;
                    let source = fs::read_to_string(file).map_err(|e|io_diag(file,e))?;
                    self.eval(&source).map(|r|r.reply(&id))
                },
                name => Err(Diag::new("A606",format!("unknown REPL command `{name}`"))),
            }
        })();
        result.unwrap_or_else(|d|failure(&id,d))
    }
}

pub struct Evaluation { pub value: Option<String>, pub stdout: String, pub changed: Vec<String> }
impl Evaluation {
    fn reply(&self,id:&str)->String {
        base(id).raw("value",&self.value.as_ref().map(|s|json_str(s)).unwrap_or_else(||"null".into()))
            .str("stdout",&self.stdout).raw("changed",&json_list(self.changed.iter().map(|s|json_str(s)))).finish()
    }
}
fn base(id:&str)->Obj { Obj::new().raw("id",id).bool("ok",true) }
fn failure(id:&str,d:Diag)->String { Obj::new().raw("id",id).bool("ok",false).raw("error",&d.to_json()).finish() }
fn field<'a>(value:&'a Value,key:&str)->Option<&'a Value> {
    if let Value::Dict(d)=value { d.get(&Value::str(key)).ok().flatten() } else { None }
}
fn string_value(v: &Value) -> RtResult<&str> { match v { Value::Str(s) => Ok(s.as_str()), _ => Err(Fault::new("A606", "expected a string")) } }
fn diag_fault(f:Fault)->Diag { Diag::new(f.code,f.msg).at(crate::error::Span::point(FILE,1,1)) }
fn io_diag(path:&str,e:std::io::Error)->Diag { Diag::new("R218",e.to_string()).at(crate::error::Span::point(path,1,1)) }
fn preview(value:&Value)->String {
    let text = if let Value::Tensor(t)=value {
        let raw=t.raw();
        let corners = if raw.numel()==0 { "[]".into() } else {
            let first=vec![0;raw.ndim()]; let last:Vec<_>=raw.shape().iter().map(|d|d-1).collect();
            let corner = |indices: &[usize]| {
                let index = Value::tuple(indices.iter().map(|&n| Value::Int(n as i64)).collect());
                t.index(&index).map(|v| fmt::repr(&v)).unwrap_or_else(|_| "?".into())
            };
            format!("[{}, {}]", corner(&first), corner(&last))
        };
        format!("tensor(shape={:?}, dtype={}, corners={corners})",raw.shape(),raw.dtype())
    } else { fmt::repr(value) };
    clip(&text,PREVIEW)
}
fn capture_expression(input:&str,index:usize)->(String,Option<String>) {
    let (program,diags)=crate::yukon::parse_program(input,FILE);
    if diags.iter().any(Diag::is_error) { return (input.into(),None); }
    if let Some(stmt)=program.body.last() {
        if matches!(stmt.kind,StmtKind::Expr(_)) {
            let name=format!("__repl_value_{index}");
            // Insert at the start of the last top-level expression (Unicode columns).
            let offset=input.split_inclusive('\n').take(stmt.pos.line as usize-1).map(str::len).sum::<usize>()
                + input.lines().nth(stmt.pos.line as usize-1).unwrap_or("").chars().take(stmt.pos.col as usize-1).map(char::len_utf8).sum::<usize>();
            let mut source=input.to_string(); source.insert_str(offset,&format!("let {name} = "));
            return (source,Some(name));
        }
    }
    (input.into(),None)
}
fn save(path:&Path,inputs:&[String])->Result<(),Diag> {
    let parent=path.parent().unwrap(); fs::create_dir_all(parent).map_err(|e|io_diag(&parent.to_string_lossy(),e))?;
    let temporary=path.with_extension(format!("ptlsession.{}.tmp",std::process::id()));
    let text=inputs.iter().map(|code|format!("{{\"eval\":{}}}\n",json_str(code))).collect::<String>();
    fs::write(&temporary,text).and_then(|_|fs::rename(&temporary,path)).map_err(|e|io_diag(&path.to_string_lossy(),e))
}

pub fn dispatch(args:&[String])->Option<i32> {
    if args.first().map(String::as_str)!=Some("repl") { return None; }
    // Interactive `potato repl` (without --json or --keep) is handled by main.rs.
    if !args.iter().any(|a| a == "--json" || a == "--keep") {
        return None;
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return None;
    }
    let mut keep=None; let mut i=1;
    while i<args.len() {
        match args[i].as_str() {
            "--json" => {},
            "--keep" => { i+=1; keep=args.get(i).cloned(); if keep.is_none() { return Some(usage("--keep needs a session name")); } },
            flag => return Some(usage(&format!("unknown REPL option {flag}"))),
        }
        i+=1;
    }
    // No banner/prompts: both modes use the same one-line transport.
    let thread=std::thread::Builder::new().stack_size(64*1024*1024).spawn(move|| {
        let mut session=match keep { Some(name)=>match Session::open(&name) {Ok(s)=>s,Err(d)=>{println!("{}",failure("null",d));return 1;}}, None=>Session::default() };
        let stdin=std::io::stdin(); let mut stdout=std::io::stdout().lock();
        for line in stdin.lock().lines() {
            let line=match line {Ok(s)=>s,Err(_)=>return 1};
            let reply=session.request(&line);
            if writeln!(stdout,"{reply}").and_then(|_|stdout.flush()).is_err() {return 1;}
        }
        0
    });
    Some(match thread {Ok(t)=>t.join().unwrap_or(70),Err(_)=>70})
}
fn usage(msg:&str)->i32 { println!("{}",crate::error::envelope::Usage::new(msg,"potato repl [--json] [--keep NAME]").to_json()); 2 }
