use potatolang::{error::App, yukon::{check_typed_program, ast::*, shapes::{solver::{Dimension as D, DimSolver, Proof}, validate_entry}}};
use std::{fs, path::Path, process::Command};

fn check(s: &str) -> potatolang::yukon::TypedProgram { check_typed_program(s, "shapes.ptl") }
fn clean(s: &str) -> potatolang::yukon::TypedProgram {
    let c = check(s); assert!(c.ok(), "{s}\n{:#?}",c.diags); c
}
fn shape(c: &potatolang::yukon::TypedProgram, name: &str) -> String {
    let id = c.hir.resolution.bindings.iter().position(|b| b.name == name).unwrap();
    c.hir.bindings[id].to_string()
}
fn error(s: &str, code: &str) -> potatolang::error::Diag {
    let c = check(s); let d = c.diags.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("missing {code}: {s}\n{:#?}",c.diags)).clone();
    let (a,b) = d.shapes.as_ref().expect("both shapes"); assert!(d.msg.contains(a)&&d.msg.contains(b)); d
}
#[test]
fn e3_shape_mutations_and_repairs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bench/agents/tasks");
    for (name,code) in [("mut01_linear_layout","X401"),("mut02_regression_loss","X402"),("mut03_score_offsets","X402"),("mut04_standardize_axis","X402")] {
        let src = fs::read_to_string(root.join(name).join("mutant.ptl")).unwrap();
        let d = error(&src,code);
        assert!(!d.fixes.is_empty(), "{name}: {d:#?}");
        for f in &d.fixes {
            assert_ne!(f.app,App::Placeholder);
            let fixed = f.apply("shapes.ptl",&src).unwrap();
            let c = check(&fixed);
            assert!(!c.diags.iter().any(|d| d.code == code),"{name}: {fixed}\n{:#?}",c.diags);
        }
        let fixed = fs::read_to_string(root.join(name).join("fixed.ptl")).unwrap();
        clean(&fixed);
    }
}
#[test]
fn strict_broadcast_rule() {
    for (a,b,out) in [("(3, 4)","(4)","(3, 4)"),("(3, 1)","(3, 4)","(3, 4)"),("(0, 4)","(4)","(0, 4)"),("()","(2, 3)","(2, 3)")] {
        let src = format!("let a = zeros({a})\nlet b = zeros({b})\nlet c = a + b\nprint(c)");
        let c = clean(&src); assert_eq!(shape(&c,"c"),format!("tensor[f32, {out}]"));
    }
    for (a,b) in [("(3)","(3, 1)"),("(3, 1)","(3)"),("(1)","(3, 1)"),("(1, 4)","(4)"),("(2, 3, 4)","(3, 4)"),("(3, 4)","(2, 4)")] {
        error(&format!("let a = zeros({a})\nlet b = zeros({b})\nprint(a + b)"),"X402");
    }
    clean("fn affine(x: tensor[f32, (B, In)], w: tensor[f32, (In, Out)], b: tensor[f32, (Out)]) -> tensor[f32, (B, Out)]\n    return x @ w + b\nend\nprint(affine(zeros(3, 4), zeros(4, 5), zeros(5)))");
}
#[test]
fn matmul_vectors_and_batches() {
    for (a,b,out) in [("(3)","(3)","()"),("(2, 3)","(3)","(2)"),("(3)","(3, 4)","(4)"),("(5, 2, 3)","(3, 4)","(5, 2, 4)"),("(5, 2, 3)","(1, 3, 4)","(5, 2, 4)")] {
        let c = clean(&format!("let c = zeros({a}) @ zeros({b})\nprint(c)")); assert_eq!(shape(&c,"c"),format!("tensor[f32, {out}]"));
    }
    error("print(zeros(2, 3) @ zeros(4, 3))","X401");
    error("print(zeros(5, 2, 3) @ zeros(7, 3, 4))","X400");
}
#[test]
fn dimensions_bind_per_call_and_record_value() {
    let c = clean("fn ident(x: tensor[f32, (B, N)]) -> tensor[f32, (B, N)]\n    return x\nend\nlet a = ident(zeros(2, 3))\nlet b = ident(zeros(4, 5))\nprint(a, b)");
    assert_eq!(shape(&c,"a"),"tensor[f32, (2, 3)]"); assert_eq!(shape(&c,"b"),"tensor[f32, (4, 5)]");
    clean("type P(w: tensor[f32, (In, H)], b: tensor[f32, (H)])\nlet a = P(zeros(3, 4), zeros(4))\nlet b = P(zeros(5, 6), zeros(6))\nprint(a, b)");
    error("type P(w: tensor[f32, (In, H)], b: tensor[f32, (H)])\nprint(P(zeros(3, 4), zeros(5)))","X400");
    error("fn paired(x: tensor[f32, (B, N)], y: tensor[f32, (B)])\n    print(x, y)\nend\npaired(zeros(2, 3), zeros(4))","X400");
}
#[test]
fn record_parameter_dimensions_bind_independently() {
    use ptl_rt::{Value,Tensor,Record,RecordType}; use ptl_tensor::{Tensor as K,DType};
    let c = clean("type P(w: tensor[f32, (In, H)], b: tensor[f32, (H)])\nfn f(p: P, q: P)\n    print(p, q)\nend\nf(P(zeros(2, 3), zeros(3)), P(zeros(4, 5), zeros(5)))");
    let scope = c.hir.shapes.entry_guards[0].scope;
    let tensor = |s:&[usize]| Value::Tensor(Tensor::new(K::zeros_dtype(s,DType::F32)));
    let ty = RecordType::new("P", &["w","b"]);
    let record = |n,h|Value::Record(Record::new(ty.clone(),vec![tensor(&[n,h]),tensor(&[h])]).unwrap());
    validate_entry(&c.hir,scope,&[record(2,3),record(4,5)]).unwrap();
}
#[test]
fn unannotated_shapes_infer_from_calls() {
    let c = clean("fn mul(x, w)\n    return x @ w\nend\nlet y = mul(zeros(2, 3), zeros(3, 4))\nprint(y)");
    assert_eq!(shape(&c,"y"),"tensor[f32, (2, 4)]");
    error("fn mul(x, w)\n    return x @ w\nend\nprint(mul(zeros(2, 3), zeros(4, 3)))","X401");
}
#[test]
fn dtype_errors_offer_verified_casts() {
    let src = "let a = zeros(2, 3, dtype=f32)\nlet b = zeros(2, 3, dtype=f64)\nprint(a + b)";
    let d = error(src,"X403"); assert!(d.msg.contains("f32")&&d.msg.contains("f64"));
    for f in d.fixes { clean(&f.apply("shapes.ptl",src).unwrap()); }
    clean("print(zeros(2, 3) + 1)");
}
#[test]
fn named_axes_are_lowered_and_reductions_keep_shapes() {
    let src = "fn reductions(x: tensor[f32, (B, N)])\n    let a = sum(x, axis=B)\n    let b = x.mean(axis=N, keepdims=True)\n    let c = x.softmax(axis=N)\n    let d = x.sum(B)\n    print(a, b, c, d)\nend\nreductions(zeros(2, 3))";
    let c = clean(src);
    assert_eq!(shape(&c,"a"),"tensor[f32, (N)]"); assert_eq!(shape(&c,"b"),"tensor[f32, (B, 1)]");
    assert_eq!(c.hir.shapes.named_axes.len(),4);
    let dump = c.hir.program.dump(); assert!(dump.contains("(kw axis 0)")&&dump.contains("(kw axis 1)"));
    let d = error("fn f(x: tensor[f32, (B, N)])\n    print(sum(x, axis=Out))\nend\nf(zeros(2, 3))","X404");
    assert!(!d.fixes.is_empty());
    error("print(sum(zeros(2, 3), axis=2))","X404");
    error("fn f(x: tensor[f32, (B, B)])\n    print(sum(x, axis=B))\nend\nf(zeros(2, 2))","X404");
    let c = clean("let a = sum(zeros(2, 3, dtype=i64))\nlet b = sum(zeros(2, 3), keepdims=True)\nprint(a, b)");
    assert_eq!(shape(&c,"a"),"int"); assert_eq!(shape(&c,"b"),"tensor[f32, (1, 1)]");
    let c = clean("type P(x: tensor[f32, (B, N)])\nfn f(p: P)\n    print(sum(p.x, axis=B))\nend\nf(P(zeros(2, 3)))");
    assert_eq!(c.hir.shapes.named_axes.len(),1);
}
#[test]
fn axis_names_do_not_hide_unknown_user_identifiers() {
    let c = check("fn f(axis: int)\n    print(axis)\nend\nf(axis=Missing)"); assert!(c.diags.iter().any(|d|d.code=="E123"));
}
#[test]
fn reshape_products_and_inferred_size() {
    let c = clean("let a = zeros(2, 3, 4).reshape((2, -1))\nlet b = zeros(0, 3).reshape((-1, 3))\nprint(a, b)");
    assert_eq!(shape(&c,"a"),"tensor[f32, (2, 12)]"); assert_eq!(shape(&c,"b"),"tensor[f32, (0, 3)]");
    error("print(zeros(2, 3).reshape((4, 2)))","X408"); error("print(zeros(2, 3).reshape((-1, -1)))","X408");
    let c = clean("fn flatten(x: tensor[f32, (B, C, H, W)])\n    return rearrange(x, \"B C H W -> B (C H W)\")\nend\nlet a = flatten(zeros(2, 3, 4, 5))\nprint(a)");
    assert_eq!(shape(&c,"a"),"tensor[f32, (2, 60)]");
}
#[test]
fn rearrange_patterns_and_product_errors() {
    let c = clean("let a = rearrange(zeros(2, 12), \"B (H W) -> B H W\", H=3)\nlet b = rearrange(zeros(2, 3, 4), \"... H W -> ... (H W)\")\nprint(a, b)");
    assert_eq!(shape(&c,"a"),"tensor[f32, (2, 3, 4)]"); assert_eq!(shape(&c,"b"),"tensor[f32, (2, 12)]");
    for pat in ["B C -> B B","B C -> B","B (C -> B C","B (H W) -> B H W"] {
        error(&format!("print(rearrange(zeros(2, 3), \"{pat}\"))"),"X409");
    }
    error("print(rearrange(zeros(2, 12), \"B (H W) -> B H W\", H=5))","X409");
}
#[test]
fn indexing_slicing_and_shape_ops() {
    let c = clean("let x = zeros(5, 3)\nlet a = x[1:5:2, :]\nlet b = x[:, None]\nlet c = x[0, 1]\nlet d = x.T\nlet e = stack([x, x], axis=1)\nlet f = concatenate([x, x], axis=0)\nprint(a, b, c, d, e, f)");
    for (n,t) in [("a","tensor[f32, (2, 3)]"),("b","tensor[f32, (5, 1, 3)]"),("c","float"),("d","tensor[f32, (3, 5)]"),("e","tensor[f32, (5, 2, 3)]"),("f","tensor[f32, (10, 3)]")] { assert_eq!(shape(&c,n),t); }
}
#[test]
fn masks_and_gathers_keep_their_output_rank() {
    let c = clean("let x = zeros(2, 3)\nlet a = x[x > 0]\nlet b = x[tensor([0, 1])]\nprint(a, b)");
    assert_eq!(shape(&c,"a"),"tensor[f32, (_)]");
    assert_eq!(shape(&c,"b"),"tensor[f32, (2, 3)]");
}
#[test]
fn shape_annotations_and_ellipsis() {
    error("let a: tensor[f32, (2, 3)] = zeros(3, 2)\nprint(a)","X400");
    clean("fn f(x: tensor[f32, (..., 3)])\n    print(x)\nend\nf(zeros(2, 4, 3))");
    error("fn f(x: tensor[f32, (..., 3)])\n    print(x)\nend\nf(zeros(2, 4, 5))","X400");
}
#[test]
fn non_scalar_gradient() {
    let d = error("fn loss(x: tensor[f32, (N)]) -> tensor[f32, (N)]\n    return x * x\nend\nlet g = grad(loss)\nprint(g)","X405");
    assert!(!d.fixes.is_empty());
}
#[test]
fn live_views_detect_parent_writes_and_copy_fixes() {
    let src = "var x = zeros(2, 3)\nlet v = x[:, :]\nx[0, 0] = 1.0\nprint(v)";
    let d = error(src,"X407"); for f in d.fixes { clean(&f.apply("shapes.ptl",src).unwrap()); }
    clean("var x = zeros(2, 3)\nlet v = x[:, :]\nprint(v)\nx[0, 0] = 1.0\nprint(x)");
    clean("var x = zeros(2, 3)\nlet copied = x[x > 0]\nx[0, 0] = 1.0\nprint(copied)");
}
#[test]
fn mlp_has_entry_guards_and_no_loop_checks() {
    let design = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/DESIGN-YUKON.md")).unwrap();
    let src = design.split("Spec `ml` section example (CI-tested):").nth(1).unwrap().split("```ptl\n").nth(1).unwrap().split("```").next().unwrap();
    let c = clean(src);
    assert!(!c.hir.shapes.entry_guards.is_empty());
    for g in &c.hir.shapes.entry_guards {
        assert!(matches!(c.hir.program.body.iter().find(|s| s.pos.start() == g.at).map(|s|&s.kind),Some(StmtKind::Fn{..})),"guard in body: {g:?}");
    }
    assert_eq!(shape(&c,"xb"),"tensor"); // loaded data remains unknown until loss entry
}
#[test]
fn entry_guards_bind_unknown_dims_once() {
    use ptl_rt::{Value,Tensor}; use ptl_tensor::{Tensor as K,DType};
    let c = clean("fn f(x: tensor[f32, (B, N)], y: tensor[f32, (B)])\n    print(x, y)\nend\nf(load_npy(\"x.npy\"), load_npy(\"y.npy\"))");
    let scope = c.hir.shapes.entry_guards[0].scope;
    let tensor = |shape:&[usize]| Value::Tensor(Tensor::new(K::zeros_dtype(shape,DType::F32)));
    validate_entry(&c.hir,scope,&[tensor(&[2,3]),tensor(&[2])]).unwrap();
    let d = validate_entry(&c.hir,scope,&[tensor(&[2,3]),tensor(&[4])]).unwrap_err(); assert_eq!(d.code,"X400"); assert!(d.shapes.is_some());
}
#[test]
fn dimension_solver_equalities_and_products() {
    let mut s = DimSolver::default();
    assert_eq!(s.bind(&D::Symbol("N".into()),&D::Fixed(4)),Proof::Equal);
    assert_eq!(s.bind(&D::Symbol("N".into()),&D::Fixed(5)),Proof::Different);
    let p = D::product([D::Symbol("H".into()),D::Fixed(3)]);
    assert_eq!(s.equate_product(p,D::Fixed(12)),Proof::Equal); assert_eq!(s.resolve(&D::Symbol("H".into())),D::Fixed(4));
    assert_eq!(D::product([D::Symbol("B".into()),D::Symbol("N".into())]),D::product([D::Symbol("N".into()),D::Symbol("B".into())]));
    let mut s = DimSolver::default();
    assert_eq!(s.equate_product(D::Fixed(12),D::product([D::Fixed(3),D::Symbol("H".into())])),Proof::Equal);
    assert_eq!(s.resolve(&D::Symbol("H".into())),D::Fixed(4));
    let product = D::product([D::Symbol("B".into()),D::Symbol("N".into())]);
    assert_eq!(s.equate_product(product.clone(),D::Fixed(6)),Proof::Unknown);
    assert_eq!(s.bind(&D::Symbol("B".into()),&D::Fixed(2)),Proof::Equal);
    assert_eq!(s.bind(&D::Symbol("N".into()),&D::Fixed(4)),Proof::Different);
    assert_eq!(s.prove(&product,&D::Fixed(6)),Proof::Different);
}
#[test]
fn shapes_cli_is_deterministic_and_contains_inferred_shapes() {
    let path = std::env::temp_dir().join(format!("f9-shapes-{}.ptl",std::process::id()));
    fs::write(&path,"let x = zeros(2, 3)\nlet y = x.sum(axis=0)\nprint(y)").unwrap();
    let run = || Command::new(env!("CARGO_BIN_EXE_potato")).args(["check",path.to_str().unwrap(),"--shapes","--json"]).output().unwrap();
    let a = run(); let b = run(); fs::remove_file(path).unwrap(); assert!(a.status.success(),"{}",String::from_utf8_lossy(&a.stdout)); assert_eq!(a.stdout,b.stdout);
    let out = String::from_utf8(a.stdout).unwrap(); assert!(out.contains("ptl.types/2")&&out.contains("tensor[f32, (2, 3)]")&&out.contains("tensor[f32, (3)]"));
}
