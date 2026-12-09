//! A4 wire protocol and full conformance through the built binary.
use potatolang::mcp::{Server, serve};
use ptl_rt::{Value, builtins::json};
use std::{io::Cursor, path::PathBuf, process::Command};
fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    match v {Value::Dict(d) => d.get(&Value::str(key)).unwrap().unwrap(), _ => panic!("not an object")}
}
fn request(server: &mut Server, source: &str) -> Value {json::loads(&server.handle(source).unwrap()).unwrap()}
fn hello(server: &mut Server) {
    let result = request(server, r#"{"jsonrpc":"2.0","id":"hello","method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#);
    assert_eq!(field(&result,"id"), &Value::str("hello"));
    assert_eq!(field(field(&result,"result"),"protocolVersion"), &Value::str("2025-06-18"));
    assert!(server.handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
}
#[test]
fn strict_wire_and_lifecycle_recover_without_stdout_noise() {
    let mut server = Server::new(PathBuf::from(env!("CARGO_BIN_EXE_potato")));
    for bad in ["{", r#"{"jsonrpc":"2.0","jsonrpc":"2.0"}"#, r#"{"jsonrpc":"2.0","id":NaN,"method":"ping"}"#] {
        let result = request(&mut server,bad);assert_eq!(field(field(&result,"error"),"code"),&Value::Int(-32700));
    }
    for bad in ["[]", "null", r#"{"jsonrpc":"2.0","id":false,"method":"ping"}"#, r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#] {
        let result = request(&mut server,bad);assert_eq!(field(field(&result,"error"),"code"),&Value::Int(-32600));
    }
    let before = request(&mut server,r#"{"jsonrpc":"2.0","id":0,"method":"tools/list"}"#);
    assert_eq!(field(field(&before,"error"),"code"),&Value::Int(-32000));
    hello(&mut server);
    assert!(server.handle(r#"{"jsonrpc":"2.0","method":"unknown/notification"}"#).is_none());
    let ping = request(&mut server,r#"{"jsonrpc":"2.0","id":"🥔","method":"ping"}"#);
    assert_eq!(field(&ping,"id"),&Value::str("🥔"));
    let huge = server.handle(r#"{"jsonrpc":"2.0","id":12345678901234567890123456789012345678901234567890,"method":"ping"}"#).unwrap();
    assert!(huge.contains("12345678901234567890123456789012345678901234567890"));
    let invalid = request(&mut server,r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ptl_run","arguments":{"code":"print(1)","timeout_s":0}}}"#);
    assert_eq!(field(field(&invalid,"result"),"isError"),&Value::Bool(true));
}
#[test]
fn bounded_framing_accepts_crlf_utf8_and_eof_and_recovers() {
    let mut input = vec![b'x';1024*1024+2];input.push(b'\n');
    input.extend_from_slice(b"\xff\n");
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\r\n");
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}");
    let mut output = vec![];
    serve(Cursor::new(input),&mut output,PathBuf::new()).unwrap();
    let text = String::from_utf8(output).unwrap();let replies:Vec<_> = text.lines().map(|s|json::loads(s).unwrap()).collect();
    assert_eq!(replies.len(),4);
    assert_eq!(field(field(&replies[0],"error"),"code"),&Value::Int(-32600));
    assert_eq!(field(field(&replies[1],"error"),"code"),&Value::Int(-32700));
    assert_eq!(field(&replies[2],"id"),&Value::Int(1));assert_eq!(field(&replies[3],"id"),&Value::Int(2));
}
#[test]
fn all_thirteen_tools_resources_and_three_smoke_tasks() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let output = Command::new("python3").arg(root.join("scripts/mcp.py")).args(["--potato",env!("CARGO_BIN_EXE_potato")]).output().unwrap();
    assert!(output.status.success(),"{}\n{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
}
#[test]
fn schemas_are_current_and_the_binary_rejects_cli_options() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let output = Command::new("python3").arg(root.join("scripts/mcp-schemas.py")).arg("--check").output().unwrap();
    assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
    let output = Command::new(env!("CARGO_BIN_EXE_potato")).args(["mcp","--json"]).output().unwrap();
    assert_eq!(output.status.code(),Some(2));assert!(output.stdout.is_empty());
}

#[test]
fn inline_code_loads_project_siblings_and_cleans_all_scratch() {
    let root = std::env::temp_dir().join(format!("a4-inline-{}",std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("leaf.ptl"),"fn value() -> int\n    return 20\nend\n").unwrap();
    std::fs::write(root.join("code.ptl"),"fn extra() -> int\n    return 1\nend\n").unwrap();
    std::fs::write(root.join("helper.ptl"),"import leaf\nimport code\nfn twice() -> int\n    return (leaf.value() + code.extra()) * 2\nend\n").unwrap();
    let script = r#"
import json, os, pathlib, subprocess
root = pathlib.Path(os.environ['A4_INLINE_ROOT'])
os.environ['TMPDIR'] = str(root)
commands = [
 {'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-06-18','capabilities':{},'clientInfo':{'name':'inline','version':'1'}}},
 {'jsonrpc':'2.0','method':'notifications/initialized'},
 {'jsonrpc':'2.0','id':2,'method':'tools/call','params':{'name':'ptl_run','arguments':{'code':'import helper\nprint(helper.twice())','tier':'interp'}}},
 {'jsonrpc':'2.0','id':3,'method':'tools/call','params':{'name':'ptl_run','arguments':{'code':'import helper\nprint(helper.twice())','tier':'vm'}}},
]
result = subprocess.run([os.environ['A4_POTATO'],'mcp'],cwd=root,input=''.join(json.dumps(c)+'\n' for c in commands),text=True,capture_output=True,timeout=15)
assert result.returncode == 0 and not result.stderr, result.stderr
replies = [json.loads(line) for line in result.stdout.splitlines()]
assert len(replies) == 3, replies
for reply in replies[1:]:
 r = reply['result']['structuredContent']
 assert r['ok'] and r['stdout'] == '42\n', r
assert sorted(p.name for p in root.iterdir()) == ['code.ptl','helper.ptl','leaf.ptl'], list(root.iterdir())
"#;
    let output = Command::new("python3").args(["-c",script]).env("A4_INLINE_ROOT",&root).env("A4_POTATO",env!("CARGO_BIN_EXE_potato")).output().unwrap();
    std::fs::remove_dir_all(root).unwrap();
    assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
}
