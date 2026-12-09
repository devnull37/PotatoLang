//! File protocol used by m7-pytorch.py for independent forward/backward references.
use ptl_tensor::{Result, Tensor};
fn op(name: &str, p: &[Tensor], options: &[&str]) -> Result<Tensor> {
    Ok(match name {
        "conv" => p[0].conv2d(
            &p[1],
            p.get(2),
            options[0].parse().unwrap(),
            options[1].parse().unwrap(),
        )?,
        "pool" => p[0].max_pool2d(
            options[0].parse().unwrap(),
            Some(options[1].parse().unwrap()),
        )?,
        "norm" => p[0].layer_norm(p.get(1), p.get(2), options[0].parse().unwrap())?,
        "attention" => p[0].attention(&p[1], &p[2], p.get(3))?,
        "embedding" => p[0].embedding(&p[1])?,
        "dropout" => p[0].dropout(options[0].parse().unwrap(), options[1] == "true")?,
        _ => panic!("unknown op {name}"),
    })
}
fn main() -> Result<()> {
    let root = std::env::args().nth(1).unwrap();
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if !path.is_dir() {
            continue;
        }
        let config = std::fs::read_to_string(path.join("config.txt"))?;
        let fields = config.split_whitespace().collect::<Vec<_>>();
        let count: usize = fields[1].parse().unwrap();
        let inputs = (0..count)
            .map(|i| ptl_tensor::load_npy(path.join(format!("in{i}.npy"))))
            .collect::<Result<Vec<_>>>()?;
        let output = op(fields[0], &inputs, &fields[2..])?;
        ptl_tensor::save_npy(path.join("actual.npy"), &output)?;
        let indices = inputs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.dtype().is_float().then_some(i))
            .collect::<Vec<_>>();
        let floats = indices.iter().map(|&i| &inputs[i]).collect::<Vec<_>>();
        let (_, gs) = ptl_tensor::grad(
            |p| {
                let mut all = inputs.clone();
                for (&i, v) in indices.iter().zip(p) {
                    all[i] = v.clone();
                }
                let out = op(fields[0], &all, &fields[2..])?;
                out.mul(&out)?.sum()
            },
            &floats,
        )?;
        for (&i, g) in indices.iter().zip(gs) {
            ptl_tensor::save_npy(path.join(format!("grad{i}.npy")), &g)?;
        }
    }
    Ok(())
}
