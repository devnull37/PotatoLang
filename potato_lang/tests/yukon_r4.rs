//! R4 acceptance tests. Golden files normalize only wall-clock milliseconds.
use potatolang::{error::{envelope::TestEvent, render::Format}, testing::{assertions::assert_close, yukon::{run_tests, TestOptions}}};
use ptl_rt::{Value, builtins::json};
use std::path::Path;
fn fixture(name:&str)->String {std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/r4").join(name)).unwrap()}
fn integer(v:&Value)->i64 {if let Value::Int(n)=v{*n}else{panic!("expected int")}}
fn normalized(line:&str)->String {
    let mut value=json::loads(line).unwrap();
    if let Value::Dict(ref mut d)=value {if d.get(&Value::str("ms")).unwrap().is_some(){d.insert(Value::str("ms"),Value::Int(0)).unwrap();}}
    let mut rt=ptl_rt::builtins::Runtime::new(ptl_rt::builtins::host::MemoryHost::default(),0);
    match rt.call("json.dumps",&[value],&[("separators".into(),Value::tuple(vec![Value::str(","),Value::str(":" )])),("ensure_ascii".into(),Value::Bool(false))]).unwrap(){ptl_rt::builtins::CallResult::Value(Value::Str(s))=>s.as_str().into(),_=>panic!()}
}
#[test]
fn thirty_golden_ndjson_files(){
    for i in 1..=30 {
        let name=format!("case{i:02}.ptl");let report=run_tests(&[(name.clone(),fixture(&name))],&TestOptions::default());
        let actual=report.events.iter().map(|e|normalized(&e.to_json(Format::Concise,&report.sources))).collect::<Vec<_>>().join("\n")+"\n";
        let expected=fixture(&format!("case{i:02}.ndjson")).lines().map(normalized).collect::<Vec<_>>().join("\n")+"\n";
        assert_eq!(actual,expected,"{name}");
    }
}
#[test]
fn close_numbers_and_tensor_shape_and_tolerances(){
    assert_eq!(assert_close(&[Value::Float(1.000001),Value::Float(1.)],&[]),Ok(Value::None));
    assert_eq!(assert_close(&[Value::Float(f64::INFINITY),Value::Float(f64::INFINITY)],&[]),Ok(Value::None));
    assert_eq!(assert_close(&[Value::Float(1.1),Value::Float(1.)],&[]).unwrap_err().code,"R209");
    assert_eq!(assert_close(&[Value::Int(1),Value::Int(1)],&[("rtol".into(),Value::Float(-1.))]).unwrap_err().code,"R202");
    let mut rt=ptl_rt::builtins::Runtime::new(ptl_rt::builtins::host::MemoryHost::default(),0);
    let mut tensor=|v|match rt.call("tensor",&[v],&[]).unwrap(){ptl_rt::builtins::CallResult::Value(v)=>v,_=>panic!()};
    let a=tensor(Value::list(vec![Value::Float(1.),Value::Float(2.)]));
    let b=tensor(Value::list(vec![Value::Float(1.000001),Value::Float(2.)]));
    let c=tensor(Value::list(vec![Value::list(vec![Value::Float(1.),Value::Float(2.)])]));
    assert_eq!(assert_close(&[a.clone(),b],&[]),Ok(Value::None));
    assert_eq!(assert_close(&[a,c],&[]).unwrap_err().code,"R209");
}
#[test]
fn output_is_bounded_at_unicode_boundaries(){
    let src="test \"output\"\n    print(\"🥔\" * 2000, end=\"\")\n    assert False\nend\n";
    let report=run_tests(&[("out.ptl".into(),src.into())],&TestOptions::default());
    let TestEvent::Fail{output,..}=&report.events[1]else{panic!()};
    assert_eq!(output.len(),4096);assert!(output.chars().all(|c|c=='🥔'));
}
#[test]
fn test_state_is_reproducible_and_fail_fast_counts_skips(){
    let src="var n = 0\ntest \"one\"\n    n += 1\n    assert n == 1\nend\ntest \"two\"\n    assert n == 0\nend\ntest \"bad\"\n    assert False\nend\ntest \"bad prefix\"\n    assert True\nend\n";
    let all=run_tests(&[("state.ptl".into(),src.into())],&TestOptions::default());
    assert!(matches!(all.events.last(),Some(TestEvent::Summary{passed:3,failed:1,..})));
    let one=run_tests(&[("state.ptl".into(),src.into())],&TestOptions{only:vec![("state.ptl".into(),"bad".into())],..Default::default()});
    assert!(matches!(one.events.last(),Some(TestEvent::Summary{passed:0,failed:1,skipped:3,..})));
    let fast=run_tests(&[("state.ptl".into(),src.into())],&TestOptions{fail_fast:true,..Default::default()});
    assert!(matches!(fast.events.last(),Some(TestEvent::Summary{passed:2,failed:1,skipped:1,..})));
}
#[test]
fn warnings_are_attached_to_tests(){
    let checked=potatolang::yukon::check_program("fn helper()\n    return random.random()\nend\ntest \"random\"\n    print(helper())\nend\ntest \"seeded\"\n    random.seed(0)\n    assert random.random() >= 0.0\nend\n","warn.ptl");
    let warnings=potatolang::testing::warnings::warnings(&checked.program,&checked.resolution,"","warn.ptl");
    assert_eq!(warnings.iter().filter(|d|d.code=="W502").count(),1);
    assert_eq!(warnings.iter().filter(|d|d.code=="W552").count(),1);
    let source="let verify = assert_close\nlet draw = random.random\ntest \"aliases\"\n    verify(draw(), 0.5, rtol=1.0)\nend\n";
    let checked=potatolang::yukon::check_program(source,"alias.ptl");
    assert!(!checked.diags.iter().any(|d|d.code=="W502"));
    assert!(checked.diags.iter().any(|d|d.code=="W552"));
}
#[test]
fn equality_sides_are_evaluated_once(){
    let src="var n = 0\nfn count()\n    n += 1\n    return n\nend\ntest \"once\"\n    assert count() == count()\nend\n";
    let report=run_tests(&[("once.ptl".into(),src.into())],&TestOptions::default());
    let TestEvent::Fail{failure,..}=&report.events[1]else{panic!()};
    assert_eq!(failure.left.as_deref(),Some("1"));assert_eq!(failure.right.as_deref(),Some("2"));
}

static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
// Keep timing probes clear of this suite's other CLI process bursts. The lock
// is acquired before the deadline clock starts; the 200 ms bound is unchanged.
static CLI_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct Project(std::path::PathBuf, #[allow(dead_code)] std::sync::MutexGuard<'static, ()>);
impl Project {
    fn new(source:&str)->Self {
        let gate=CLI_TESTS.lock().unwrap_or_else(|e|e.into_inner());
        let n=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let dir=std::env::temp_dir().join(format!("ptl-r4-{}-{n}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();std::fs::write(dir.join("main.ptl"),source).unwrap();Self(dir,gate)
    }
    fn cli(&self,args:&[&str])->std::process::Output {
        std::process::Command::new(env!("CARGO_BIN_EXE_potato")).current_dir(&self.0).args(args).output().unwrap()
    }
}
impl Drop for Project {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn member<'a>(v:&'a Value,key:&str)->&'a Value {let Value::Dict(d)=v else{panic!("object expected")};d.get(&Value::str(key)).unwrap().unwrap()}
fn string(v:&Value)->&str {let Value::Str(s)=v else{panic!("string expected")};s.as_str()}
#[test]
fn deadlines_kill_infinite_loops_and_sleep_within_100ms(){
    for tier in ["interp","vm"] {
        for source in ["while True\nend\n", "time.sleep(10.0)\n"] {
            let p=Project::new(source);let start=std::time::Instant::now();
            let out=p.cli(&["run","main.ptl","--tier",tier,"--json","--timeout","0.1"]);
            let elapsed=start.elapsed();
            assert!(elapsed<std::time::Duration::from_millis(200),"deadline overrun for {tier}: {elapsed:?}");
            assert_eq!(out.status.code(),Some(4));assert!(out.stderr.is_empty());
            let result=json::loads(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
            assert_eq!(string(member(member(&result,"error"),"code")),"I700");
        }
    }
}
#[test]
fn output_and_memory_caps_produce_limit_envelopes(){
    for tier in ["interp","vm"] {
        let p=Project::new("print(\"🥔🥔\", end=\"\")\n");
        let out=p.cli(&["run","main.ptl","--tier",tier,"--json","--output-cap","7"]);
        assert_eq!(out.status.code(),Some(4));
        let result=json::loads(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
        assert_eq!(string(member(&result,"stdout")),"🥔");
        assert_eq!(member(&result,"stdout_truncated"),&Value::Bool(true));
        assert_eq!(string(member(member(&result,"error"),"code")),"I701");
        let out=p.cli(&["run","main.ptl","--tier",tier,"--json","--memory-cap","1024"]);
        assert_eq!(out.status.code(),Some(4));
        let result=json::loads(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
        assert_eq!(string(member(member(&result,"error"),"code")),"I702");
    }
}
#[test]
fn seed_input_exit_and_stream_are_preserved(){
    for tier in ["interp","vm"] {
        let p=Project::new("print(input())\nprint(random.random())\nexit(7)\n");
        let args=["run","main.ptl","--tier",tier,"--json","--seed","123","--input"," a \n"];
        let a=p.cli(&args);let b=p.cli(&args);
        assert_eq!(a.status.code(),Some(7));
        let a=json::loads(std::str::from_utf8(&a.stdout).unwrap()).unwrap();let b=json::loads(std::str::from_utf8(&b.stdout).unwrap()).unwrap();
        assert_eq!(member(&a,"stdout"),member(&b,"stdout"));assert!(string(member(&a,"stdout")).starts_with(" a \n"));
        let streamed=p.cli(&["run","main.ptl","--tier",tier,"--stream","--seed","123","--input"," a \n"]);
        let events=std::str::from_utf8(&streamed.stdout).unwrap().lines().map(|s|json::loads(s).unwrap()).collect::<Vec<_>>();
        let mut text=String::new();for e in &events[..events.len()-1]{assert_eq!(string(member(e,"type")),"stdout");text.push_str(string(member(e,"text")));}
        assert_eq!(text,string(member(events.last().unwrap(),"stdout")));
    }
}
#[test]
fn rerun_selects_exact_failures_across_files_and_shell_quotes(){
    let p=Project::new("test \"bad\"\n    assert False\nend\ntest \"bad prefix\"\n    assert True\nend\ntest \"quote ' test\"\n    assert False\nend\n");
    std::fs::write(p.0.join("other file.ptl"),"test \"bad\"\n    assert True\nend\ntest \"other bad\"\n    assert False\nend\n").unwrap();
    let out=p.cli(&["test","main.ptl","other file.ptl","--json"]);
    let events=std::str::from_utf8(&out.stdout).unwrap().lines().map(|s|json::loads(s).unwrap()).collect::<Vec<_>>();
    let rerun=string(member(events.last().unwrap(),"rerun"));
    let command=rerun.strip_prefix("potato ").unwrap();
    // Only the producer's shell-quoted command is interpreted by the shell.
    let replay=std::process::Command::new("bash").arg("-c").arg(format!("exec \"$POTATO_R4_BIN\" {command}")).env("POTATO_R4_BIN",env!("CARGO_BIN_EXE_potato")).current_dir(&p.0).output().unwrap();
    assert_eq!(replay.status.code(),Some(1));
    let replay=std::str::from_utf8(&replay.stdout).unwrap().lines().map(|s|json::loads(s).unwrap()).collect::<Vec<_>>();
    let names=|es:&[Value]|es.iter().filter(|e|member(e,"type")==&Value::str("fail")).map(|e|(string(member(e,"file")).to_string(),string(member(e,"test")).to_string())).collect::<Vec<_>>();
    assert_eq!(names(&events),names(&replay));
    assert_eq!(integer(member(replay.last().unwrap(),"passed")),0);
}
#[test]
fn fails_is_lazy_test_only_and_recovers_fault_context(){
    let p=Project::new("fn helper()\n    return fails(1 / 0, \"R201\")\nend\ntest \"lazy\"\n    assert helper()\n    assert fails(1 / 0)\n    assert 1 == 2\nend\n");
    let out=p.cli(&["test","main.ptl","--json","--format","detailed"]);
    let events=std::str::from_utf8(&out.stdout).unwrap().lines().map(|s|json::loads(s).unwrap()).collect::<Vec<_>>();
    assert_eq!(string(member(member(&events[1],"failure"),"code")),"R209");
    assert_eq!(string(member(member(&events[1],"failure"),"left")),"1");
    assert!(member(member(&events[1],"failure"),"stack").len().unwrap()>0);
}

#[test]
fn setup_faults_and_test_exit_are_reported(){
    let p=Project::new("print(\"setup\")\nfail(\"bad setup\")\ntest \"never\"\n    assert True\nend\n");
    let out=p.cli(&["test","main.ptl","--json"]);
    let events=std::str::from_utf8(&out.stdout).unwrap().lines().map(|s|json::loads(s).unwrap()).collect::<Vec<_>>();
    assert_eq!(string(member(&events[1],"test")),"<setup>");
    assert_eq!(string(member(member(&events[1],"failure"),"output")),"setup\n");
    assert_eq!(integer(member(events.last().unwrap(),"skipped")),1);
    std::fs::write(p.0.join("main.ptl"),"test \"zero\"\n    exit(0)\nend\ntest \"nonzero\"\n    exit(7)\nend\n").unwrap();
    let out=p.cli(&["test","main.ptl","--json"]);
    assert_eq!(out.status.code(),Some(1));
    let events=std::str::from_utf8(&out.stdout).unwrap().lines().map(|s|json::loads(s).unwrap()).collect::<Vec<_>>();
    assert_eq!(integer(member(events.last().unwrap(),"passed")),1);
    assert_eq!(integer(member(events.last().unwrap(),"failed")),1);
}
#[test]
fn assert_close_keyword_failures_keep_sides_and_text_faults_keep_fixes(){
    let p=Project::new("let verify = assert_close\ntest \"close\"\n    verify(a=1.0, b=2.0, rtol=0.0)\nend\n");
    let out=p.cli(&["test","main.ptl","--json"]);
    let events=std::str::from_utf8(&out.stdout).unwrap().lines().map(|s|json::loads(s).unwrap()).collect::<Vec<_>>();
    assert_eq!(string(member(member(&events[1],"failure"),"left")),"1.0");
    assert_eq!(string(member(member(&events[1],"failure"),"right")),"2.0");
    std::fs::write(p.0.join("main.ptl"),"let x = 1\nx = 2\n").unwrap();
    let out=p.cli(&["run","main.ptl","--timeout","1"]);
    assert_eq!(out.status.code(),Some(1));
    assert!(std::str::from_utf8(&out.stderr).unwrap().contains("fix(machine)"));
}

#[test]
fn close_preserves_scalar_assertion_semantics_during_autodiff(){
    let p=Project::new("fn loss(x)\n    let s = sum(x)\n    assert_close(s, 3.0)\n    return s\nend\ntest \"ad assertion\"\n    let g = grad(loss)(tensor([1.0, 2.0]))\n    assert_close(g, tensor([1.0, 1.0]))\nend\n");
    let out=p.cli(&["test","main.ptl","--json"]);
    assert_eq!(out.status.code(),Some(0),"{}",String::from_utf8_lossy(&out.stdout));
}
