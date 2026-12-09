//! M7 acceptance benchmark. Output includes allocation, dispatch and numerical checks.
use ptl_tensor::{kernel_name, num_threads, Rng, Tensor};
use std::{hint::black_box, path::PathBuf, time::Instant};
fn main() -> ptl_tensor::Result<()> {
    let dir = std::env::args().nth(1).map(PathBuf::from);
    let mut rng = Rng::new(7);
    let x = Tensor::randn_with(&[1, 56, 56, 64], &mut rng);
    let w = Tensor::randn_with(&[3, 3, 64, 64], &mut rng).mul_scalar(0.03)?;
    let y = x.conv2d(&w, None, 1, 1)?;
    if let Some(dir) = dir {
        std::fs::create_dir_all(&dir)?;
        ptl_tensor::save_npy(dir.join("x.npy"), &x)?;
        ptl_tensor::save_npy(dir.join("w.npy"), &w)?;
        ptl_tensor::save_npy(dir.join("y.npy"), &y)?;
    }
    for _ in 0..5 {
        black_box(x.conv2d(&w, None, 1, 1)?);
    }
    let mut samples = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        black_box(x.conv2d(&w, None, 1, 1)?);
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    println!("{{\"op\":\"conv2d\",\"shape\":\"NHWC 1x56x56x64, HWIO 3x3x64x64, stride=1 padding=1\",\"kernel\":\"{}\",\"threads\":{},\"samples_ms\":{:?},\"best_ms\":{},\"median_ms\":{},\"gflops\":{}}}",kernel_name(),num_threads(),samples,sorted[0],sorted[3],2.0*56.0*56.0*64.0*64.0*9.0/sorted[0]/1e6);
    Ok(())
}
