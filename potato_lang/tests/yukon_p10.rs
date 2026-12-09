use potatolang::{profiler, yukon};
use ptl_rt::builtins::{Runtime, host::MemoryHost};
use std::{path::Path, time::Duration};
#[allow(dead_code)]
#[path = "diag/json.rs"] mod json;
#[global_allocator]
static ALLOC: ptl_tensor::profile::Allocator = ptl_tensor::profile::Allocator;

fn profile(src: &str, tier: &str) -> profiler::Report {
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let report = profiler::run(src, "p10.ptl", tier, &mut rt, Duration::from_micros(1)).unwrap();
    assert_eq!(report.exit,0);
    report
}
#[test]
fn vm_profile_contains_real_allocations_source_lines_and_valid_json() {
    let r=profile("fn grow()\n    var xs = []\n    for i in range(2000)\n        xs = xs + [i]\n    end\n    return len(xs)\nend\nprint(grow())\n","vm");
    assert!(r.data.allocations.values().sum::<u64>()>1_000_000);
    assert_eq!(r.notes[0].code,"P803");
    assert!(r.notes[0].msg.contains("list growth"));
    let fixed=r.notes[0].fixes[0].apply("p10.ptl","fn grow()\n    var xs = []\n    for i in range(2000)\n        xs = xs + [i]\n    end\n    return len(xs)\nend\nprint(grow())\n").unwrap();
    assert!(fixed.contains("xs.append(i)"));assert!(yukon::check_typed_program(&fixed,"p10.ptl").ok());
    let doc=json::parse(&r.to_json()).unwrap();
    assert_eq!(doc.get("schema").unwrap().as_str(),Some("ptl.profile/2"));
    let schemas=json::Schemas::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../schemas").as_path(),vec![
        ("^[ERTXWAIP][0-9]{3}$".into(),|s|s.len()==4&&s[1..].chars().all(|c|c.is_ascii_digit())),
        ("^potato explain [ERTXWAIP][0-9]{3}$".into(),|s|s.starts_with("potato explain ")),
        ("^(.+):([0-9]+):([0-9]+)-(?:([0-9]+):)?([0-9]+)$".into(),|s|potatolang::error::Span::parse(s).is_some()),
    ]);
    schemas.validate("ptl.profile-2.schema.json",&doc).unwrap();
}
#[test]
fn speedscope_weights_and_frames_match_vm_samples() {
    let r=profile("var n = 0\nfor i in range(10000)\n    n += i\nend\nprint(n)\n","vm");
    let doc=json::parse(&r.speedscope()).unwrap();
    let json::Json::Arr(profiles)=doc.get("profiles").unwrap() else {panic!()};
    let p=&profiles[0];let json::Json::Arr(weights)=p.get("weights").unwrap() else {panic!()};
    let json::Json::Arr(samples)=p.get("samples").unwrap() else {panic!()};
    assert_eq!(samples.len(),weights.len());assert!(!samples.is_empty());
    let sum=weights.iter().map(|v|if let json::Json::Num(n)=v {*n}else{panic!()}).sum::<f64>();
    let json::Json::Num(end)=p.get("endValue").unwrap() else {panic!()};
    assert!((sum-end).abs()<0.001);
}
#[test]
fn errors_and_repeated_sessions_do_not_leave_profiling_enabled() {
    let mut rt=Runtime::new(MemoryHost::default(),0);
    let err=profiler::run("print(1 // 0)\n","p10.ptl","vm",&mut rt,Duration::from_micros(1)).err().unwrap();
    assert_eq!(err.code,"R201");assert!(!ptl_tensor::profile::enabled());
    profile("print(42)\n","vm");assert!(!ptl_tensor::profile::enabled());
}
#[test]
fn dead_causes_and_inferred_unannotated_functions_get_no_dynamic_note() {
    let r=profile("fn dead(n: Any)\n    return n + 1\nend\nfn inferred(n)\n    return n + 1\nend\nprint(inferred(3))\n","vm");
    assert!(r.notes.iter().all(|d|d.code!="P800"));
}
#[cfg(feature="jit")]
#[test]
fn native_samples_include_direct_callee_source_stacks() {
    let r=profile("fn inner(n: int) -> int\n    var x = 0\n    for i in range(n)\n        x += i\n    end\n    return x\nend\nfn outer(n: int) -> int\n    return inner(n)\nend\nprint(outer(100000))\n","jit");
    assert!(r.data.samples.iter().any(|s|s.stack.iter().any(|id|r.data.sites[*id].sym=="fn inner")&&s.stack.iter().any(|id|r.data.sites[*id].sym=="fn outer")));
    assert!(r.data.calls.iter().any(|(id,n)|r.data.sites[*id].sym=="fn inner"&&*n>0));
    assert!(r.notes.iter().all(|d|d.code!="P800"));
}
#[cfg(feature="jit")]
#[test]
fn cli_json_and_speedscope_keep_program_stdout_out_of_the_report() {
    let file=Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/yukon_p10/01_dynamic_int.ptl");
    let out=std::process::Command::new(env!("CARGO_BIN_EXE_potato")).args(["profile",file.to_str().unwrap(),"--json","--seed","17"]).output().unwrap();
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
    let doc=json::parse(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
    let json::Json::Arr(notes)=doc.get("notes").unwrap() else {panic!()};assert_eq!(notes[0].get("code").unwrap().as_str(),Some("P800"));
}

#[cfg(feature="jit")]
#[test]
fn native_cow_is_attributed_and_only_retained_checks_are_counted() {
    let r=profile("fn copy(xs: list[int]) -> int\n    var ys = xs\n    ys[0] = 7\n    return ys[0] + xs[0]\nend\nprint(copy([1, 2]))\n","jit");
    assert!(r.data.effects.iter().any(|((_,kind),c)|*kind=="P801"&&c.bytes>0),"{:?}",r.data.effects);
    assert!(r.data.effects.iter().any(|((_,kind),c)|*kind=="P804.native"&&c.calls>0));
    let r=profile("fn reduce(xs: list[int]) -> int\n    var total = 0\n    for i in range(len(xs))\n        total += xs[i]\n    end\n    return total\nend\nprint(reduce([1, 2, 3]))\n","jit");
    assert!(r.data.effects.iter().all(|((_,kind),_)|*kind!="P804.native"),"{:?}",r.data.effects);
}

#[test]
fn tensor_kernel_timing_and_layout_copies_are_source_attributed() {
    let r=profile("fn layout()\n    let x = ones(8, 8)\n    let view = transpose(x)\n    var total = 0.0\n    for i in range(20)\n        let flat = reshape(view, (64,))\n        total += float(flat[0])\n    end\n    return total\nend\nprint(layout())\n","vm");
    assert!(r.data.kernels.iter().any(|((_,op),c)|op=="tensor copy"&&c.ns>0));
    assert_eq!(r.notes[0].code,"P805");
    assert!(!r.notes[0].fixes[0].edits.is_empty());
}
