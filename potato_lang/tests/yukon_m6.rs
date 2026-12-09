#![cfg(feature = "jit")]
use potatolang::{jit::{self, tier::Tiered}, yukon, vm::yukon as compiler};
use ptl_rt::{builtins::{Runtime, host::MemoryHost}, Value};
use ptl_vm::Vm;

fn run(src: &str, native: bool) -> (Result<i32, potatolang::error::Diag>, String, jit::tier::Stats) {
    let c = yukon::check_typed_program(src, "m6.ptl");
    assert!(c.ok(), "{:?}", c.diags);
    let p = compiler::compile_hir(&c.hir, src, "m6.ptl").unwrap();
    let tier = Tiered::new(&p, &c.hir);
    let stats = tier.stats.clone();
    let mut vm = Vm::new(&p);
    if native { vm.native = Some(Box::new(tier)); }
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let result = vm.run(&mut rt).map_err(|e| compiler::diagnostic(e, src));
    let s = stats.borrow().clone();
    (result, rt.host.output, s)
}
fn parity(src: &str) -> jit::tier::Stats {
    let vm = run(src, false); let native = run(src, true);
    assert_eq!(format!("{:?}", vm.0), format!("{:?}", native.0));
    assert_eq!(vm.1, native.1);
    native.2
}

#[test]
fn typed_ir_forms_bounded_tile_groups_and_reductions() {
    let src = "fn fused(a: tensor[f32, (N)], b: tensor[f32, (N)], c: tensor[f32, (N)]) -> tensor[f32, (N)]\n    return relu(a + b * c)\nend\nfn reduced(a: tensor[f32, (N)], b: tensor[f32, (N)], c: tensor[f32, (N)]) -> float\n    return sum(relu(a + b * c))\nend\nlet a = tensor([-1.0, 2.0, 3.0])\nprint(fused(a, a, a))\nprint(reduced(a, a, a))\n";
    let c = yukon::check_typed_program(src, "m6.ptl");
    assert!(c.ok(), "{:?}", c.diags);
    let lowered = jit::lower_checked(&c).unwrap();
    ptl_jit::verify(&lowered.module).unwrap();
    assert!(lowered.hosts.iter().any(|h| h.operation.starts_with("ptl_m6::tile")));
    assert!(parity(src).native_calls >= 1);
}

#[test]
fn native_tensor_calls_preserve_record_gradients_and_symbolic_batch_sizes() {
    let src = "type P(w: tensor[f64, (2, 2)], b: tensor[f64, (2)])\nfn forward(p: P, x: tensor[f64, (B, 2)]) -> tensor[f64, (B, 2)]\n    return tanh(x @ p.w + p.b)\nend\nfn loss(p: P, x: tensor[f64, (B, 2)]) -> float\n    return sum(forward(p, x))\nend\nlet p = P(tensor([[0.2, 0.1], [0.3, 0.4]], dtype=f64), tensor([0.1, -0.2], dtype=f64))\nlet x = tensor([[1.0, 2.0], [3.0, 4.0]], dtype=f64)\nlet g = grad(loss)(p, x)\nprint(g.w)\nprint(g.b)\nassert_grad_close(lambda q: loss(q, x), p)\nprint(forward(p, ones(3, 2, dtype=f64)))\n";
    assert!(parity(src).native_calls >= 2);
}

#[test]
fn tracked_forward_executes_natively_while_scalar_loss_retains_its_node() {
    let src = "fn forward(w: tensor[f64, (2)], x: tensor[f64, (2)]) -> tensor[f64, (2)]\n    return tanh(w * x)\nend\nfn loss(w: tensor[f64, (2)], x: tensor[f64, (2)]) -> float\n    return sum(forward(w, x))\nend\nprint(grad(loss)(tensor([0.2, 0.3], dtype=f64), tensor([1.0, 2.0], dtype=f64)))\n";
    assert_eq!(parity(src).native_calls, 1);
}

#[test]
fn locals_and_scalar_ad_loads_do_not_get_consumed() {
    let src = "fn safe(x: tensor[f32, (N)]) -> tensor[f32, (N)]\n    let y = x + x\n    let z = relu(y)\n    return y + z\nend\nfn scalar(x: tensor[f64, (2)]) -> float\n    return sum(x[0] * x[1])\nend\nprint(safe(tensor([-2.0, 3.0])))\nprint(grad(scalar)(tensor([2.0, 3.0], dtype=f64)))\n";
    assert!(parity(src).native_calls >= 1);
}

#[test]
fn fused_fault_replays_exact_source_diagnostic() {
    let src = "fn f(a: tensor[f32, (N)], b: tensor[f32, (N)]) -> tensor[f32, (N)]\n    return relu(log(a) + b)\nend\nprint(f(tensor([0.0]), tensor([1.0])))\n";
    assert!(parity(src).native_calls >= 1);
}

#[test]
fn consumed_matrix_temporaries_reuse_but_returned_aliases_do_not() {
    let src = "fn identity(x: tensor[f32, (2, 2)]) -> tensor[f32, (2, 2)]\n    return x\nend\nfn f(x: tensor[f32, (2, 2)]) -> tensor[f32, (2, 2)]\n    let a = relu(x @ x)\n    let b = relu(identity(x))\n    return a + b\nend\nlet x = tensor([[-2.0, 1.0], [0.0, 3.0]])\nprint(f(x))\nprint(x)\n";
    let c = yukon::check_typed_program(src, "m6.ptl");
    assert!(c.ok(), "{:?}", c.diags);
    let lower = jit::lower_checked(&c).unwrap();
    assert!(lower.hosts.iter().any(|h| h.operation.starts_with("ptl_m6::reuse")));
    assert!(parity(src).native_calls >= 1);
}

#[test]
fn scalar_operands_and_tensor_negation_preserve_gradients() {
    let src = "fn forward(x: tensor[f64, (2)]) -> tensor[f64, (2)]\n    return tanh(1.0 - -x * 0.5)\nend\nfn loss(x: tensor[f64, (2)]) -> float\n    return sum(forward(x))\nend\nlet x = tensor([0.2, -0.3], dtype=f64)\nprint(forward(x))\nprint(grad(loss)(x))\nassert_grad_close(loss, x)\n";
    assert!(parity(src).native_calls >= 2);
}

#[test]
fn native_views_keep_strides_and_tape_nodes() {
    let src = "fn reverse(x: tensor[f64, (N)]) -> tensor[f64, (N)]\n    return x[::-1]\nend\nfn viewed(x: tensor[f64, (2, 2)]) -> tensor[f64, (2, 2)]\n    return reshape(x[:, None, :], (2, 2))\nend\nfn loss(x: tensor[f64, (2, 2)]) -> float\n    return sum(tanh(viewed(x)))\nend\nlet x = tensor([[0.2, 0.4], [0.1, -0.3]], dtype=f64)\nprint(viewed(x))\nprint(reverse(tensor([1.0, 2.0, 3.0], dtype=f64)))\nprint(grad(loss)(x))\nassert_grad_close(loss, x)\n";
    assert!(parity(src).native_calls >= 3);
}

#[test]
fn unknown_entry_dimensions_are_rebound_each_invocation() {
    let c = yukon::check_typed_program("fn f(x: tensor[f32, (B, 2)], y: tensor[f32, (B, 2)]) -> tensor[f32, (B, 2)]\n    return relu(x + y)\nend\n", "m6.ptl");
    assert!(c.ok(), "{:?}", c.diags);
    let lower = jit::lower_checked(&c).unwrap();
    let stub = lower.entry("f").unwrap();
    for n in [1, 3, 0] {
        let x = Value::from(ptl_tensor::Tensor::ones_dtype(&[n, 2], ptl_tensor::DType::F32));
        assert!(stub.prepare(&lower.module, &[x.clone(), x]).is_ok());
    }
    let x = Value::from(ptl_tensor::Tensor::ones_dtype(&[2, 2], ptl_tensor::DType::F32));
    let y = Value::from(ptl_tensor::Tensor::ones_dtype(&[3, 2], ptl_tensor::DType::F32));
    assert!(stub.prepare(&lower.module, &[x, y]).unwrap_err().reason.starts_with("X400"));
}
