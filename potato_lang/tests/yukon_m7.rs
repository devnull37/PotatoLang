//! M7 only: integration through the shared Runtime, on R3 and P1.
use potatolang::interp::yukon::{Interpreter, Options};
use potatolang::yukon::check_program;
use ptl_rt::builtins::host::MemoryHost;
#[test]
fn model_corpus_checks_and_runs_on_both_tiers() {
    for name in [
        "conv_pool",
        "embedding",
        "attention_mask",
        "dropout_eval",
        "layer_norm",
        "gradients",
    ] {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/yukon/model")
            .join(name);
        let src = std::fs::read_to_string(base.with_extension("ptl")).unwrap();
        let expected = std::fs::read_to_string(base.with_extension("out")).unwrap();
        let check = check_program(&src, "m7.ptl");
        assert!(check.ok(), "{name}: {:?}", check.diags);
        let mut it = Interpreter::new(MemoryHost::default(), Options::default());
        assert_eq!(it.run(&src, "m7.ptl").unwrap(), 0, "{name}");
        assert_eq!(it.runtime.host.output, expected, "{name} interp");
        let program = potatolang::vm::yukon::compile(&check, &src, "m7.ptl").unwrap();
        let mut vm = ptl_vm::Vm::new(&program);
        let mut rt = ptl_rt::builtins::Runtime::new(MemoryHost::default(), 0);
        assert_eq!(vm.run(&mut rt).unwrap(), 0, "{name}");
        assert_eq!(rt.host.output, expected, "{name} vm");
    }
}
