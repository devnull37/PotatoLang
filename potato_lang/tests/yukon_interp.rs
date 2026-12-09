//! R3 reference interpreter: observable semantics, callbacks, COW and fault provenance.
use potatolang::interp::yukon::{Interpreter, Options};
use ptl_rt::builtins::host::MemoryHost;

fn run(source:&str,input:&str)->(String,Result<i32,potatolang::error::Diag>) {
    let mut it=Interpreter::new(MemoryHost::new(input),Options::default());
    let result=it.run(source,"program.ptl");
    (it.runtime.host.output,result)
}
fn output(source:&str,expected:&str) {
    let (out,result)=run(source,"");
    assert_eq!(result,Ok(0),"{source}\n{out}");
    assert_eq!(out,expected,"{source}");
}
#[test]
fn python_numeric_and_boolean_semantics() {
    output("print(7 / 2, -7 // 2, -7 % 3, 2 ** -2, -2 ** 2, 6 ^ 3)\nprint(round(2.5), round(3.5), 1e-5)\nprint(False and (1 / 0 == 0), True or (1 / 0 == 0))",
        "3.5 -4 2 0.25 -4 5\n2 4 1e-05\nFalse True\n");
}
#[test]
fn cow_nested_places_slice_and_delete() {
    output("type P(xs: list[list[int]])\nvar a = P([[1, 2], [3]])\nvar b = a\nb.xs[0].append(4)\nb.xs[0][1] += 10\nb.xs[1][:] = [9, 8]\ndel b.xs[0][0]\nprint(a, b)",
        "P(xs=[[1, 2], [3]]) P(xs=[[12, 4], [9, 8]])\n");
}
#[test]
fn defaults_callbacks_and_closure_snapshots() {
    output("fn add(var xs = [])\n    xs.append(1)\n    return xs\nend\nvar k = 5\nlet f = lambda x: x + k\nk = 99\nprint(f(2), add(), add())\nprint(sorted([3, 1, 2], key=lambda x: -x))\nprint(list(map(f, [1, 2])))",
        "7 [1] [1]\n[3, 2, 1]\n[6, 7]\n");
}
#[test]
fn recursive_higher_order_calls_share_runtime() {
    output("fn f(x)\n    return sum(map(lambda n: n * x, range(4)))\nend\nprint(list(map(f, [2, 3])))","[12, 18]\n");
    let (out,result)=run("fn next_value(x)\n    print(x, end=\"|\")\n    return float(input())\nend\nprint(list(map(next_value, [1, 2])))","2.5\n3.5\n");
    assert_eq!(result,Ok(0)); assert_eq!(out,"1|2|[2.5, 3.5]\n");
}
#[test]
fn comprehensions_destructuring_and_loop_flow() {
    output("let x = 10\nprint([(a, b) for a in range(3) for b in range(a) if b != 1], x)\nprint({str(i): i * i for i in range(3)})\nvar a, b = 1, 2\na, b = b, a\nvar total = 0\nfor i, n in enumerate([3, 4, 5])\n    if i == 1\n        continue\n    end\n    total += n\nend\nprint(a, b, total)","[(1, 0), (2, 0)] 10\n{'0': 0, '1': 1, '2': 4}\n2 1 8\n");
}
#[test]
fn fstrings_and_unicode() {
    output("let s = \"é🥔中\"\nlet width = 6\nprint(s[-2], s[::-1], len(s))\nprint(f\"{s!r}|{7:03}|{3.14159:>{width}.2f}|{s:.2}\")", "🥔 中🥔é 3\n'é🥔中'|007|  3.14|é🥔\n");
}
#[test]
fn recursion_fault_stack_and_bounded_locals() {
    let source="fn divide(n)\n    let text = \"x\" * 100\n    return n / 0\nend\nfn outer(x)\n    return divide(x)\nend\nprint(outer(7))";
    let (_,result)=run(source,""); let d=result.unwrap_err();
    assert_eq!(d.code,"R201"); assert_eq!(d.at.unwrap().line,3);
    assert_eq!(d.stack.iter().map(|f|f.sym.as_str()).collect::<Vec<_>>(),["fn divide","fn outer","<module>"]);
    assert!(d.locals.iter().any(|(k,v)|k=="n"&&v=="7"));
    assert!(d.locals.iter().all(|(_,v)|v.chars().count()<=80));
    let mut it=Interpreter::new(MemoryHost::new(""),Options {max_depth:8,..Options::default()});
    assert_eq!(it.run("fn f()\n    return f()\nend\nprint(f())","x.ptl").unwrap_err().code,"R208");
}
#[test]
fn assertions_sides_and_test_only_execution() {
    let mut it=Interpreter::new(MemoryHost::new(""),Options::default());
    let source="print(\"main\")\ntest \"caught\"\n    assert True\nend\ntest \"bad\"\n    let n = 1\n    assert n == 2, \"unequal\"\nend";
    assert_eq!(it.run(source,"t.ptl"),Ok(0)); assert_eq!(it.runtime.host.output,"main\n");
    assert_eq!(it.run_test("caught"),Ok(()));
    let d=it.run_test("bad").unwrap_err();
    assert_eq!((d.code.as_str(),d.msg.as_str()),("R209","unequal"));
    assert_eq!(d.left.as_deref(),Some("1"));assert_eq!(d.right.as_deref(),Some("2"));
}
#[test]
fn static_errors_prevent_effects_and_exit_propagates_from_callbacks() {
    let (out,result)=run("print(\"never\")\nlet xs = []\nxs.append(1)","");
    assert_eq!(out,"");assert_eq!(result.unwrap_err().code,"E107");
    let (out,result)=run("fn stop(x)\n    exit(7)\nend\nprint(list(map(stop, [1])))","");
    assert_eq!(result,Ok(7));assert_eq!(out,"");
}
#[test]
fn tensor_operators_views_and_cow() {
    output("var a = tensor([[1.0, 2.0], [3.0, 4.0]])\nvar b = a\nb[0, 0] = 9.0\nprint(a.tolist(), b.tolist(), a.shape)\nprint((a @ a.T).tolist(), a[:, 0].tolist())", "[[1.0, 2.0], [3.0, 4.0]] [[9.0, 2.0], [3.0, 4.0]] (2, 2)\n[[5.0, 11.0], [11.0, 25.0]] [1.0, 3.0]\n");
}

#[test]
fn returned_lambda_defaults_use_captured_values_and_callable_record_fields() {
    output("type Op(f: fn(int) -> int)\nfn make(n)\n    return lambda x=n: x + 1\nend\nlet f = make(8)\nlet op = Op(f)\nprint(f(), op.f(2))", "9 3\n");
    output("var grid = {}\ngrid[(1, 2)] = 3\ngrid[(1, 2)] += 4\nprint(grid[(1, 2)], \"x=\" + None)", "7 x=None\n");
}
#[test]
fn dynamic_data_is_checked_at_annotated_boundaries() {
    let source="fn identity(x: int) -> int\n    return x\nend\nlet x = json.loads(\"\\\"text\\\"\")\nprint(identity(x))";
    let (_,result)=run(source,"");
    assert_eq!(result.unwrap_err().code,"R206");
}
#[test]
fn tensor_nonfinite_fault_reports_the_producing_operation() {
    let (_,result)=run("let x = zeros(3)\nlet y = log(x)\nprint(y.shape)","");
    let d=result.unwrap_err(); assert_eq!(d.code,"X406"); assert_eq!(d.at.unwrap().line,2);
    let mut it=Interpreter::new(MemoryHost::new(""),Options {allow_nonfinite:true,..Options::default()});
    assert_eq!(it.run("let x = zeros(3)\nlet y = log(x)\nprint(y.shape)","t.ptl"),Ok(0));
    assert_eq!(it.runtime.host.output,"(3,)\n");
    // A permissive session must restore the kernel policy before the next session runs.
    let (_,result)=run("print(log(zeros(1)))","");
    assert_eq!(result.unwrap_err().code,"X406");
}

#[test]
fn mutable_builtin_receivers_are_evaluated_once_and_support_keywords() {
    output("var calls = 0\nfn pick()\n    calls += 1\n    return 0\nend\nvar rows = [[1, 2, 3, 4]]\nrandom.shuffle(rows[pick()])\nrandom.shuffle(x=rows[0])\nprint(calls, sorted(rows[0]))", "1 [1, 2, 3, 4]\n");
}

#[test]
fn sibling_modules_initialize_once_and_keep_fault_sources() {
    let dir=std::env::temp_dir().join(format!("ptl-r3-import-{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let leaf=dir.join("leaf.ptl");
    std::fs::write(&leaf,"print(\"leaf\")\nlet label = \"cm\"\nfn divide(x)\n    return x / 0\nend\n").unwrap();
    std::fs::write(dir.join("left.ptl"),"import leaf\nlet label = leaf.label\n").unwrap();
    std::fs::write(dir.join("right.ptl"),"import leaf\nlet label = leaf.label\n").unwrap();
    let mut it=Interpreter::new(MemoryHost::new(""),Options::default());
    let file=dir.join("main.ptl").to_string_lossy().into_owned();
    let result=it.run("import left\nimport right\nimport leaf\nprint(left.label.upper(), right.label)\nprint(leaf.divide(1))",&file);
    assert_eq!(it.runtime.host.output,"leaf\nCM cm\n");
    let error=result.unwrap_err();assert_eq!(error.code,"R201");
    assert_eq!(error.at.unwrap().file,leaf.to_string_lossy());
    assert!(error.src.unwrap().contains("return x / 0"));
    std::fs::remove_dir_all(&dir).unwrap();
}
