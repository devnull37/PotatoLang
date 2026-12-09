//! M7 acceptance: real MNIST, two NHWC convolutions and pooling, exactly three epochs.
//! PTL_MNIST_DIR=/path/to/uncompressed/idx cargo run --release --example mnist_cnn
//! Missing/malformed data is an error; synthetic data never counts as MNIST acceptance.
use ptl_tensor::{
    adam, adam_state, batches, grad, kernel_name, no_grad, num_threads, AdamOptions, ErrorKind,
    Idx, Result, Rng, Tensor, TensorError,
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};
fn read_idx(path: &Path, expected: &[usize]) -> Result<(Vec<usize>, Vec<u8>)> {
    let b = std::fs::read(path)?;
    if b.len() < 4 || b[..3] != [0, 0, 8] || b[3] as usize != expected.len() {
        return Err(TensorError::new(
            ErrorKind::Parse,
            format!("invalid IDX header: {}", path.display()),
        ));
    }
    let header = 4 + 4 * expected.len();
    if b.len() < header {
        return Err(TensorError::new(
            ErrorKind::Parse,
            "truncated IDX dimensions",
        ));
    }
    let dims = (0..expected.len())
        .map(|i| u32::from_be_bytes(b[4 + 4 * i..8 + 4 * i].try_into().unwrap()) as usize)
        .collect::<Vec<_>>();
    if dims.iter().zip(expected).any(|(a, b)| *b != 0 && a != b)
        || dims.iter().try_fold(1usize, |n, d| n.checked_mul(*d)) != Some(b.len() - header)
    {
        return Err(TensorError::new(
            ErrorKind::Parse,
            "invalid IDX dimensions/length",
        ));
    }
    Ok((dims, b[header..].to_vec()))
}
fn pair(dir: &Path, images: &str, labels: &str, n: usize) -> Result<(Tensor, Tensor)> {
    let (_, x) = read_idx(&dir.join(images), &[n, 28, 28])?;
    let (_, y) = read_idx(&dir.join(labels), &[n])?;
    if y.iter().any(|v| *v >= 10) {
        return Err(TensorError::new(
            ErrorKind::Parse,
            "MNIST labels must be in 0..10",
        ));
    }
    Ok((
        Tensor::from_vec(
            x.into_iter().map(|v| v as f32 / 255.0).collect(),
            &[n, 28, 28, 1],
        )?,
        Tensor::from_vec(y.into_iter().map(|v| v as i64).collect(), &[n])?,
    ))
}
fn forward(p: &[Tensor], x: &Tensor) -> Result<Tensor> {
    let a = x
        .conv2d(&p[0], Some(&p[1]), 1, 0)?
        .relu()?
        .max_pool2d(2, None)?;
    let a = a
        .conv2d(&p[2], Some(&p[3]), 1, 0)?
        .relu()?
        .max_pool2d(2, None)?;
    let a = a.reshape(&[x.shape()[0] as isize, 800])?;
    a.matmul(&p[4])?
        .add(&p[5])?
        .relu()?
        .matmul(&p[6])?
        .add(&p[7])
}
fn accuracy(p: &[Tensor], x: &Tensor, y: &Tensor) -> Result<f64> {
    no_grad(|| {
        let mut hits = 0usize;
        for start in (0..x.shape()[0]).step_by(128) {
            let idx = [Idx::range(
                start as isize,
                (start + 128).min(x.shape()[0]) as isize,
            )];
            let pred = forward(p, &x.slice(&idx)?)?
                .argmax_axis(-1, false)?
                .to_vec::<i64>()?;
            let labels = y.slice(&idx)?.to_vec::<i64>()?;
            hits += pred.iter().zip(labels).filter(|(a, b)| **a == *b).count();
        }
        Ok(hits as f64 / x.shape()[0] as f64)
    })
}
fn main() -> Result<()> {
    let dir = std::env::var_os("PTL_MNIST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("data"));
    let (x, y) = pair(
        &dir,
        "train-images-idx3-ubyte",
        "train-labels-idx1-ubyte",
        60000,
    )?;
    let (xt, yt) = pair(
        &dir,
        "t10k-images-idx3-ubyte",
        "t10k-labels-idx1-ubyte",
        10000,
    )?;
    if std::env::args().any(|arg| arg == "--export-npy") {
        for (name, data) in [
            ("cnn_train_x.npy", &x),
            ("train_y.npy", &y),
            ("cnn_test_x.npy", &xt),
            ("test_y.npy", &yt),
        ] {
            ptl_tensor::save_npy(dir.join(name), data)?;
        }
        println!("exported normalized MNIST .npy files to {}", dir.display());
        return Ok(());
    }
    let mut rng = Rng::new(42);
    let mut params = vec![
        Tensor::randn_with(&[3, 3, 1, 16], &mut rng).mul_scalar((2.0f64 / 9.0).sqrt())?,
        Tensor::zeros(&[16]),
        Tensor::randn_with(&[3, 3, 16, 32], &mut rng).mul_scalar((2.0f64 / 144.0).sqrt())?,
        Tensor::zeros(&[32]),
        Tensor::randn_with(&[800, 128], &mut rng).mul_scalar((2.0f64 / 800.0).sqrt())?,
        Tensor::zeros(&[128]),
        Tensor::randn_with(&[128, 10], &mut rng).mul_scalar((2.0f64 / 128.0).sqrt())?,
        Tensor::zeros(&[10]),
    ];
    let mut states = params.iter().map(adam_state).collect::<Result<Vec<_>>>()?;
    println!("real MNIST: train 60000, test 10000; conv3x3(1→16)-pool2-conv3x3(16→32)-pool2-800→128→10 ReLU; seed=42; Adam lr=0.001; batch=128; epochs=3; kernels={} threads={}",kernel_name(),num_threads());
    let total = Instant::now();
    let mut final_accuracy = 0.0;
    for epoch in 1..=3 {
        let start = Instant::now();
        let mut loss_sum = 0.0;
        let mut samples = 0;
        for (xb, yb) in batches(&x, &y, 128, true, &mut rng)? {
            let (loss, g) = grad(
                |p| forward(p, &xb)?.cross_entropy(&yb),
                &params.iter().collect::<Vec<_>>(),
            )?;
            let n = xb.shape()[0];
            loss_sum += loss.item()? * n as f64;
            samples += n;
            for i in 0..params.len() {
                (params[i], states[i]) =
                    adam(&params[i], &g[i], &states[i], AdamOptions::default())?;
            }
        }
        let train_ms = start.elapsed().as_secs_f64() * 1000.0;
        final_accuracy = accuracy(&params, &xt, &yt)?;
        println!("epoch {epoch}: mean loss {:.6}; test accuracy {:.4} ({:.2}%); training_ms={train_ms:.3}; elapsed_ms={:.3}",loss_sum/samples as f64,final_accuracy,100.0*final_accuracy,total.elapsed().as_secs_f64()*1000.0);
    }
    assert!(
        final_accuracy >= 0.985,
        "M7 acceptance failed: test accuracy {final_accuracy:.4} < 0.985 after 3 epochs"
    );
    Ok(())
}
