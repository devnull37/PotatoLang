//! cargo run --release --example m4_memory: Linux RSS over 10k structured grad calls.
use ptl_rt::{autograd, tensor, Record, RecordType, Value};
use ptl_tensor::{DType, Tensor};
fn rss_kib() -> usize {
    std::fs::read_to_string("/proc/self/status").unwrap().lines()
        .find(|l| l.starts_with("VmRSS:")).unwrap().split_whitespace().nth(1).unwrap().parse().unwrap()
}
fn main() {
    ptl_tensor::set_num_threads(1);
    ptl_tensor::set_buffer_cache_limit(0);
    let ty = RecordType::new("Params", &["w", "bias"]);
    let p = Value::Record(Record::new(ty, vec![
        tensor::wrap(Tensor::full_dtype(&[32, 128], 0.2, DType::F64)),
        Value::tuple(vec![tensor::wrap(Tensor::full_dtype(&[128], 0.1, DType::F64))]),
    ]).unwrap());
    let step = || {
        let (_, g) = autograd::value_and_grad(|p| {
            let Value::Record(r) = p else { unreachable!() };
            let Value::Tuple(b) = r.get("bias")? else { unreachable!() };
            let mut x = tensor::expect(r.get("w")?)?.add(tensor::expect(&b.as_slice()[0])?)?;
            for _ in 0..8 { x = x.mul_scalar(0.9)?.tanh()?; }
            Ok(tensor::wrap(x.mul(&x)?.mean()?))
        }, &p).unwrap();
        std::hint::black_box(g);
        assert!(!ptl_tensor::is_grad_enabled());
    };
    for _ in 0..200 { step(); }
    let start = std::time::Instant::now();
    let initial = rss_kib();
    let mut readings = vec![initial];
    println!("step,rss_kib");
    println!("0,{initial}");
    for i in 1..=10000 {
        step();
        if i % 1000 == 0 {
            let rss = rss_kib();
            println!("{i},{rss}");
            readings.push(rss);
        }
    }
    let spread = readings.iter().max().unwrap() - readings.iter().min().unwrap();
    println!("elapsed_ms={:.3},rss_spread_kib={spread}", start.elapsed().as_secs_f64() * 1000.0);
    assert!(spread <= 1024, "tape memory RSS increased by more than 1 MiB after warmup");
}
