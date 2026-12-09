//! W-TOOL LSP: scripted JSON-RPC sessions against `potato lsp`, in-process and through the binary.
use potatolang::lsp::serve;
use std::io::{Cursor, Write};
use std::process::{Command, Stdio};

fn frame(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}
const URI: &str = "file:///nonexistent-lsp-test/main.ptl";
fn init() -> Vec<String> {
    vec![
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#.into(),
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#.into(),
    ]
}
fn open(text: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{URI}","languageId":"ptl","version":1,"text":"{}"}}}}}}"#, esc(text))
}
fn request(id: u32, method: &str, line: u32, ch: u32) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{{"textDocument":{{"uri":"{URI}"}},"position":{{"line":{line},"character":{ch}}}}}}}"#)
}
fn finish() -> Vec<String> {
    vec![r#"{"jsonrpc":"2.0","id":99,"method":"shutdown"}"#.into(), r#"{"jsonrpc":"2.0","method":"exit"}"#.into()]
}
/// Run a script and return (exit code, every outgoing message body).
fn session(messages: Vec<String>) -> (i32, Vec<String>) {
    let input: Vec<u8> = messages.iter().flat_map(|m| frame(m)).collect();
    let mut out = Vec::new();
    let code = serve(Cursor::new(input), &mut out).unwrap();
    (code, split(&out))
}
fn split(mut bytes: &[u8]) -> Vec<String> {
    let mut v = Vec::new();
    while !bytes.is_empty() {
        let text = std::str::from_utf8(bytes).unwrap();
        let (head, rest) = text.split_once("\r\n\r\n").unwrap();
        let n: usize = head.strip_prefix("Content-Length: ").unwrap().parse().unwrap();
        v.push(rest[..n].to_string());
        bytes = &rest.as_bytes()[n..];
    }
    v
}
fn reply(out: &[String], id: u32) -> &str {
    out.iter().find(|m| m.starts_with(&format!(r#"{{"jsonrpc":"2.0","id":{id},"#))).unwrap_or_else(|| panic!("no reply {id} in {out:?}"))
}

const BAD: &str = "let x = 1\nx = 2\nprint(prnt(x))\n";

#[test]
fn lifecycle_capabilities_and_exit_codes() {
    let mut script = init();
    script.extend(finish());
    let (code, out) = session(script);
    assert_eq!(code, 0);
    let caps = reply(&out, 1);
    for key in ["hoverProvider", "definitionProvider", "documentSymbolProvider", "documentFormattingProvider", "completionProvider", "codeActionProvider"] {
        assert!(caps.contains(key), "{key} missing: {caps}");
    }
    assert!(reply(&out, 99).contains(r#""result":null"#));
    // `exit` without `shutdown` is an error exit; requests before `initialize` are refused.
    let (code, out) = session(vec![r#"{"jsonrpc":"2.0","id":5,"method":"textDocument/hover","params":{}}"#.into(), r#"{"jsonrpc":"2.0","method":"exit"}"#.into()]);
    assert_eq!(code, 1);
    assert!(reply(&out, 5).contains("-32002"));
    let mut script = init();
    script.push(r#"{"jsonrpc":"2.0","id":7,"method":"workspace/nothing"}"#.into());
    let (_, out) = session(script);
    assert!(reply(&out, 7).contains("-32601"));
}

#[test]
fn diagnostics_on_open_and_change_use_the_existing_codes() {
    let mut script = init();
    script.push(open(BAD));
    script.push(format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{URI}","version":2}},"contentChanges":[{{"text":"print(1)\n"}}]}}}}"#));
    script.extend(finish());
    let (_, out) = session(script);
    let published: Vec<_> = out.iter().filter(|m| m.contains("publishDiagnostics")).collect();
    assert_eq!(published.len(), 2);
    assert!(published[0].contains(r#""code":"E107""#) && published[0].contains(r#""code":"E105""#), "{}", published[0]);
    assert!(published[0].contains(r#""severity":1"#) && published[0].contains(r#""source":"potato""#));
    // E107 is at line 2, columns 1-2: zero-based line 1, characters 0-1.
    assert!(published[0].contains(r#""range":{"start":{"line":1,"character":0},"end":{"line":1,"character":1}}"#), "{}", published[0]);
    assert!(published[1].contains(r#""diagnostics":[]"#), "{}", published[1]);
}

#[test]
fn code_actions_carry_fix_edits() {
    let mut script = init();
    script.push(open(BAD));
    script.push(format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/codeAction","params":{{"textDocument":{{"uri":"{URI}"}},"range":{{"start":{{"line":1,"character":0}},"end":{{"line":1,"character":0}}}},"context":{{"diagnostics":[]}}}}}}"#
    ));
    script.extend(finish());
    let (_, out) = session(script);
    let r = reply(&out, 2);
    assert!(r.contains(r#""title":"change `let x` to `var x`""#), "{r}");
    assert!(r.contains(r#""kind":"quickfix""#) && r.contains(r#""isPreferred":true"#));
    assert!(r.contains(r#""newText":"var""#) && r.contains(r#""range":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}}"#), "{r}");
    assert!(r.contains("source.fixAll"), "{r}");
    assert!(!r.contains("use `print`"), "the E105 fix is off the cursor line: {r}");
}

#[test]
fn hover_shows_inferred_type_and_builtin_doc() {
    let src = "let count = 3\nprint(count)\nlet s = \"a\"\nprint(s.upper())\n";
    let mut script = init();
    script.push(open(src));
    script.push(request(2, "textDocument/hover", 1, 7)); // `count`
    script.push(request(3, "textDocument/hover", 1, 1)); // `print`
    script.push(request(4, "textDocument/hover", 3, 8)); // `upper`
    script.extend(finish());
    let (_, out) = session(script);
    assert!(reply(&out, 2).contains("let count: int"), "{}", reply(&out, 2));
    assert!(reply(&out, 3).contains("Python print semantics"), "{}", reply(&out, 3));
    assert!(reply(&out, 4).contains("str.upper() -> str"), "{}", reply(&out, 4));
}

#[test]
fn go_to_definition_and_document_symbols() {
    let src = "fn double(n: int) -> int\n    return n * 2\nend\ntest \"doubles\"\n    assert double(2) == 4\nend\nprint(double(4))\n";
    let mut script = init();
    script.push(open(src));
    script.push(request(2, "textDocument/definition", 6, 8)); // `double` in the call
    script.push(format!(r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/documentSymbol","params":{{"textDocument":{{"uri":"{URI}"}}}}}}"#));
    script.extend(finish());
    let (_, out) = session(script);
    let def = reply(&out, 2);
    assert!(def.contains(URI) && def.contains(r#""start":{"line":0,"character":3}"#), "{def}");
    let symbols = reply(&out, 3);
    assert!(symbols.contains(r#""name":"double""#) && symbols.contains(r#""kind":12"#) && symbols.contains("doubles"), "{symbols}");
}

#[test]
fn formatting_returns_a_whole_document_edit() {
    let messy = "fn f(a)\nreturn   a+1\nend\n";
    let mut script = init();
    script.push(open(messy));
    script.push(format!(r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/formatting","params":{{"textDocument":{{"uri":"{URI}"}},"options":{{"tabSize":4,"insertSpaces":true}}}}}}"#));
    script.extend(finish());
    let (_, out) = session(script);
    let r = reply(&out, 2);
    assert!(r.contains(r#""newText":"fn f(a)\n    return a + 1\nend\n""#), "{r}");
}

#[test]
fn completion_offers_locals_builtins_and_methods() {
    let src = "let potato_count = 3\nlet name = \"x\"\npot\nname.up\n";
    let mut script = init();
    script.push(open(src));
    script.push(request(2, "textDocument/completion", 2, 3));
    script.push(request(3, "textDocument/completion", 3, 7));
    script.extend(finish());
    let (_, out) = session(script);
    let locals = reply(&out, 2);
    assert!(locals.contains(r#""label":"potato_count""#) && locals.contains(r#""label":"print""#) && locals.contains("int"), "{locals}");
    let methods = reply(&out, 3);
    assert!(methods.contains(r#""label":"upper""#) && methods.contains(r#""label":"lower""#), "{methods}");
    assert!(!methods.contains(r#""label":"append""#), "str receiver must not list list methods: {methods}");
}

#[test]
fn utf16_columns_and_the_real_binary() {
    // 🥔 is two UTF-16 units but one Yukon column.
    let src = "let s = \"🥔\"\nlet n = missing\n";
    let mut input = Vec::new();
    for m in init().into_iter().chain([open(src)]).chain(finish()) {
        input.extend(frame(&m));
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_potato")).arg("lsp").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(&input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let out = split(&output.stdout);
    let diag = out.iter().find(|m| m.contains("publishDiagnostics")).unwrap();
    assert!(diag.contains(r#""line":1"#), "{diag}");
    assert!(Command::new(env!("CARGO_BIN_EXE_potato")).args(["lsp", "--bogus"]).status().unwrap().code() == Some(2));
}
