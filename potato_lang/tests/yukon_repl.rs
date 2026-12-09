//! A5 acceptance: protocol goldens, replay/export, and transactional state.
use potatolang::interp::yukon::repl::Session;
use ptl_rt::{builtins::json, Value};
use std::{io::Write, process::{Command, Stdio}, time::{Duration, Instant}};

fn eval(session:&mut Session,source:&str) {
    session.eval(source).unwrap_or_else(|d|panic!("{source}\n{}",d.to_json()));
}
fn field<'a>(v:&'a Value,k:&str)->&'a Value {
    match v {Value::Dict(d)=>d.get(&Value::str(k)).unwrap().unwrap(),_=>panic!("not an object")}
}
trait Text { fn as_str(&self) -> Result<&str, ()>; }
impl Text for Value { fn as_str(&self) -> Result<&str, ()> { match self { Value::Str(s) => Ok(s.as_str()), _ => Err(()) } } }
fn request(session:&mut Session,line:&str)->Value {json::loads(&session.request(line)).unwrap()}

#[test]
fn golden_json_lines_and_cli_transport() {
    for (input, expected) in [(include_str!("yukon_repl/blocks.in.jsonl"), include_str!("yukon_repl/blocks.out.jsonl"))] {
        let mut session=Session::default();
        let actual=input.lines().map(|line|session.request(line)+"\n").collect::<String>();
        assert_eq!(actual,expected);
    }
    let input=include_str!("yukon_repl/session.in.jsonl");
    let expected=include_str!("yukon_repl/session.out.jsonl");
    let mut session=Session::default();
    let actual=input.lines().map(|line|session.request(line)+"\n").collect::<String>();
    assert_eq!(actual,expected);
    let mut child=Command::new(env!("CARGO_BIN_EXE_potato")).args(["repl","--json"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output=child.wait_with_output().unwrap();
    assert!(output.status.success()); assert!(output.stderr.is_empty(),"{}",String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap(),expected);
}

#[test]
fn export_reexecutes_same_bindings_and_rng() {
    let mut original=Session::default();
    for code in ["type P(xs: list[int])", "var p = P([1, 2])", "var k = 3", "let f = lambda x: x + k",
        "fn add(x: int) -> int\n    return x + k\nend", "p.xs.append(add(4))", "k = 9",
        "let r = random.random()", "let w = randn(3, 3)", "let answer = f(5)", "answer"] {eval(&mut original,code);}
    let exported=original.export().to_string();
    let mut replay=Session::default(); eval(&mut replay,&exported);
    assert_eq!(original.bindings(),replay.bindings());
    assert_eq!(original.eval("random.random()").unwrap().value,replay.eval("random.random()").unwrap().value);
    let mut it=potatolang::interp::yukon::Interpreter::new(ptl_rt::builtins::host::MemoryHost::new(""),Default::default());
    assert_eq!(it.run(&exported,"export.ptl"),Ok(0));
}

#[test]
fn failed_eval_rolls_back_cow_rng_definitions_and_history() {
    let mut s=Session::default(); eval(&mut s,"type P(xs: list[int])\nvar p = P([1])\nvar a = {\"x\": [2]}\nvar t = tensor([3.0, 4.0])\nvar n = 1");
    let before=s.bindings(); let history=s.export().to_string();
    let d=s.eval("p.xs.append(9)\na[\"x\"].append(9)\nt[0] = 99.0\nn += 1\nlet discarded = random.random()\nfn bad()\n    return 1\nend\nfail(\"no\")").err().unwrap();
    assert_eq!(d.code,"R216"); assert_eq!(s.bindings(),before); assert_eq!(s.export(),history);
    assert!(s.eval("let n = 2").is_err()); assert_eq!(s.bindings(),before);
    let mut control=Session::default(); eval(&mut control,&history);
    assert_eq!(s.eval("random.random()").unwrap().value,control.eval("random.random()").unwrap().value);
    eval(&mut s,"fn bad()\n    return 2\nend");
    assert_eq!(s.eval("bad()").unwrap().value.as_deref(),Some("2"));
}

#[test]
fn old_closures_functions_and_imports_survive_binding_id_changes() {
    let mut s=Session::default();
    eval(&mut s,"var n = 2\nlet f = lambda x: x + n");
    eval(&mut s,"fn first(x: int) -> int\n    return x + n\nend");
    eval(&mut s,"let g = lambda x: first(x)");
    eval(&mut s,"fn second(x: int) -> int\n    return first(x) * 2\nend");
    eval(&mut s,"n = 10");
    assert_eq!(s.eval("(f(1), first(1), g(1), second(1))").unwrap().value.as_deref(),Some("(3, 11, 11, 22)"));
    let dir=std::env::temp_dir().join(format!("a5-import-{}",std::process::id())); std::fs::create_dir_all(&dir).unwrap();
    let module=dir.join("helper.ptl"); std::fs::write(&module,"print(\"import once\")\nfn square(x: int) -> int\n    return x * x\nend").unwrap();
    // Absolute module paths are not Yukon import syntax; load tests cover file contents.
    let load=format!("{{\"id\":1,\"cmd\":\"load\",\"file\":{}}}",potatolang::error::json_str(module.to_str().unwrap()));
    let result=request(&mut s,&load); assert_eq!(field(&result,"stdout").as_str().unwrap(),"import once\n");
    assert_eq!(s.eval("square(7)").unwrap().value.as_deref(),Some("49"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn previews_are_unicode_bounded_and_tensor_metadata_is_visible() {
    let mut s=Session::default();
    let value=s.eval("\"🥔\" * 400").unwrap().value.unwrap(); assert!(value.chars().count()<=200); assert!(value.ends_with('…'));
    let value=s.eval("zeros(300, 300)").unwrap().value.unwrap();
    let integers=s.eval("tensor([9223372036854775807], dtype=i64)").unwrap().value.unwrap();
    assert!(integers.contains("corners=[9223372036854775807, 9223372036854775807]"));
    assert!(value.contains("shape=[300, 300]")); assert!(value.contains("dtype=f32")); assert!(value.contains("corners=[0.0, 0.0]"));
}

#[test]
fn deadlines_abort_without_changing_state_and_do_not_leak() {
    // 250 ms, not 30 ms: on a loaded machine even `var n = 1` can overrun a 30 ms budget (seen at load 35).
    let mut s=Session::new(Duration::from_millis(250)); eval(&mut s,"var n = 1");
    let now=Instant::now(); let d=s.eval("while True\n    n += 1\nend").err().unwrap();
    assert_eq!(d.code,"I700"); assert!(now.elapsed()<Duration::from_secs(1));
    assert_eq!(s.eval("n").unwrap().value.as_deref(),Some("1"));
    assert_eq!(s.eval("time.sleep(100)").err().unwrap().code,"I700");
    eval(&mut Session::default(),"let ok = 2");
}

#[test]
fn malformed_requests_do_not_terminate_or_mutate_session() {
    let mut s=Session::default(); eval(&mut s,"let x = 1"); let before=s.bindings();
    for line in ["{", "[]", "{}", "{\"id\":1,\"eval\":3}", "{\"cmd\":\"nope\"}", "{\"cmd\":\"load\"}", "{\"cmd\":\"reset\",\"eval\":\"1\"}"] {
        let v=request(&mut s,line); assert_eq!(field(&v,"ok"),&Value::Bool(false)); assert_eq!(s.bindings(),before);
    }
    let v=request(&mut s,"{\"id\":\"hello🥔\",\"eval\":\"x\",\"future\":42}");
    assert_eq!(field(&v,"id").as_str().unwrap(),"hello🥔"); assert_eq!(field(&v,"value").as_str().unwrap(),"1");
}

#[test]
fn kept_session_replays_successes_and_reset_persists() {
    let name=format!("a5_test_{}",std::process::id()); let path=format!(".potato/repl/{name}.ptlsession");
    let mut s=Session::open(&name).unwrap(); eval(&mut s,"var n = 1"); eval(&mut s,"n += 2");
    assert!(s.eval("n = 9\nfail(\"rollback\")").is_err());
    let before=std::fs::read_to_string(&path).unwrap(); assert_eq!(before.lines().count(),2);
    let mut replay=Session::open(&name).unwrap(); assert_eq!(replay.bindings(),s.bindings());
    replay.reset().unwrap(); assert!(Session::open(&name).unwrap().bindings().is_empty());
    assert!(Session::open("../escape").is_err()); std::fs::remove_file(path).unwrap();
}

#[test]
fn failed_eval_keeps_external_file_writes_and_output_bounded() {
    let path=std::env::temp_dir().join(format!("a5-effect-{}",std::process::id()));
    std::fs::write(&path,"original").unwrap();
    let quoted=potatolang::error::json_str(path.to_str().unwrap());
    let mut s=Session::default(); eval(&mut s,"var n = 1");
    let failed=format!("write_file({quoted}, \"discarded\")\nn = 99\nfail(\"rollback\")");
    assert_eq!(s.eval(&failed).err().unwrap().code,"R216");
    assert_eq!(std::fs::read_to_string(&path).unwrap(),"original");
    assert_eq!(s.eval("n = 99\nprint(\"x\" * 70000)").err().unwrap().code,"I701");
    assert_eq!(s.eval("n").unwrap().value.as_deref(),Some("1"));
    assert_eq!(s.eval("n = 99\nexit(0)").err().unwrap().code,"R216");
    assert_eq!(s.eval("n").unwrap().value.as_deref(),Some("1"));
    eval(&mut s,&format!("write_file({quoted}, \"committed\")"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(),"committed");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn imports_initialize_once_across_successful_inputs() {
    let name=format!("a5_import_{}",std::process::id()); let path=format!("{name}.ptl");
    std::fs::write(&path,"print(\"once\")\nvar n = 2\nfn next_value() -> int\n    n += 1\n    return n\nend\n").unwrap();
    let mut s=Session::default();
    assert_eq!(s.eval(&format!("import {name}")).unwrap().stdout,"once\n");
    assert_eq!(s.eval(&format!("{name}.next_value()")).unwrap().value.as_deref(),Some("3"));
    eval(&mut s,"fn unrelated() -> int\n    return 7\nend");
    assert_eq!(s.eval(&format!("{name}.next_value()")).unwrap().value.as_deref(),Some("4"));
    let fail=format!("let discarded = {name}.next_value()\nfail(\"no\")"); assert!(s.eval(&fail).is_err());
    assert_eq!(s.eval(&format!("{name}.next_value()")).unwrap().value.as_deref(),Some("5"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn perf_counter_keeps_one_monotonic_session_clock() {
    let mut s=Session::default();
    eval(&mut s,"let before = time.perf_counter()");
    eval(&mut s,"time.sleep(0.01)");
    eval(&mut s,"let after = time.perf_counter()\nassert after - before >= 0.005");
}
