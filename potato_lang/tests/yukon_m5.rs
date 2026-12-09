use potatolang::interp::yukon::{Interpreter, Options};
use potatolang::yukon::check_program;
use ptl_rt::builtins::host::MemoryHost;
fn codes(src: &str) -> Vec<String> {
    let c = check_program(src, "m5.ptl");
    assert!(c.ok(), "{:?}", c.diags);
    c.diags
        .into_iter()
        .filter(|d| matches!(d.code.as_str(), "W550" | "W551"))
        .map(|d| d.code)
        .collect()
}
#[test]
fn warnings_trace_softmax_inputs_and_publish_checked_fixes() {
    for (src,code) in [
        ("let x = randn(2, 3)\nlet y = tensor([0, 1])\nprint(cross_entropy(softmax(x), y))", "W550"),
        ("let x = randn(2, 3)\nlet y = tensor([0, 1])\nlet probabilities = softmax(x)\nlet alias = probabilities\nprint(cross_entropy(alias, y))", "W550"),
        ("let x = randn(2, 3)\nprint(log(softmax(x, axis=1)))", "W551"),
        ("let x = randn(2, 3)\nlet probabilities = softmax(x, axis=1)\nprint(log(probabilities))", "W551"),
    ] {
        let c=check_program(src,"m5.ptl");assert!(c.ok(),"{:?}",c.diags);
        let d=c.diags.iter().find(|d|d.code==code).unwrap_or_else(||panic!("missing {code}: {:?}",c.diags));
        assert!(!d.fixes.is_empty(),"{d:?}");
        for f in &d.fixes {let fixed=f.apply("m5.ptl",src).unwrap();let result=check_program(&fixed,"m5.ptl");assert!(result.ok(),"{fixed}\n{:?}",result.diags);assert!(!result.diags.iter().any(|d|d.code==code));}
    }
    assert!(codes("let x = randn(2, 3)\nlet y = tensor([0, 1])\nprint(cross_entropy(x, y))\nprint(log_softmax(x))").is_empty());
    assert!(codes("fn softmax(x)\n    return x\nend\nlet x = randn(2, 3)\nlet y = tensor([0, 1])\nprint(cross_entropy(softmax(x), y))").is_empty());
    assert!(codes("let x = randn(2, 3)\nlet y = tensor([0, 1])\nvar p = softmax(x)\np = x\nprint(cross_entropy(p, y))").is_empty());
}
#[test]
fn planted_log_zero_has_exact_op_span_and_opt_out_works() {
    let src = "let x = zeros(3)\nlet y = log(x)\nprint(y)\n";
    let mut it = Interpreter::new(MemoryHost::default(), Options::default());
    let d = it.run(src, "nan.ptl").unwrap_err();
    assert_eq!(d.code, "X406");
    let at = d.at.unwrap();
    assert_eq!((at.line, at.col, at.end_line, at.end_col), (2, 9, 2, 15));
    let mut it = Interpreter::new(
        MemoryHost::default(),
        Options {
            allow_nonfinite: true,
            ..Options::default()
        },
    );
    assert_eq!(it.run(src, "nan.ptl").unwrap(), 0);
    assert_eq!(it.runtime.host.output, "tensor([-inf, -inf, -inf], f32)\n");
    let mut strict = Interpreter::new(MemoryHost::default(), Options::default());
    assert_eq!(strict.run(src, "nan.ptl").unwrap_err().code, "X406");
}
