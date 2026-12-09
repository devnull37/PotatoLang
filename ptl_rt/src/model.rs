//! M7 model builtin dispatch. Kept separate from the M3/F9 primitive signature table.
use crate::builtins::{Args, Keywords, Runtime, host::Host};
use crate::{Fault, RtResult, Value, tensor};
use ptl_tensor::Tensor as K;
include!("model_signatures.rs");

pub fn handles(name: &str) -> bool {
    MODEL_SIGNATURES.iter().any(|s| s.name == name)
}
fn optional<'a>(a: &Args<'a>, i: usize, key: &str) -> RtResult<Option<&'a K>> {
    a.opt(i, key)
        .filter(|v| !v.is_none())
        .map(tensor::expect)
        .transpose()
}
fn size(n: i64, key: &str) -> RtResult<usize> {
    usize::try_from(n).map_err(|_| Fault::wrong_type(format!("{key} must be nonnegative")))
}
pub(crate) fn call<H: Host>(
    rt: &mut Runtime<H>,
    name: &str,
    args: &[Value],
    kwargs: &Keywords,
) -> RtResult<Value> {
    let a = Args::new("", name, args, kwargs)?;
    let out = match name {
        "conv2d" => ptl_tensor::conv2d(
            tensor::expect(a.req(0, "x")?)?,
            tensor::expect(a.req(1, "weight")?)?,
            optional(&a, 2, "bias")?,
            size(a.int_opt(3, "stride", 1)?, "stride")?,
            size(a.int_opt(4, "padding", 0)?, "padding")?,
        )?,
        "max_pool2d" => ptl_tensor::max_pool2d(
            tensor::expect(a.req(0, "x")?)?,
            size(crate::builtins::integer(a.req(1, "kernel")?)?, "kernel")?,
            a.opt(2, "stride")
                .filter(|v| !v.is_none())
                .map(|v| size(crate::builtins::integer(v)?, "stride"))
                .transpose()?,
        )?,
        "attention" => ptl_tensor::attention(
            tensor::expect(a.req(0, "q")?)?,
            tensor::expect(a.req(1, "k")?)?,
            tensor::expect(a.req(2, "v")?)?,
            optional(&a, 3, "mask")?,
        )?,
        "layer_norm" => ptl_tensor::layer_norm(
            tensor::expect(a.req(0, "x")?)?,
            optional(&a, 1, "weight")?,
            optional(&a, 2, "bias")?,
            a.float_opt(3, "eps", 1e-5)?,
        )?,
        "embedding" => ptl_tensor::embedding(
            tensor::expect(a.req(0, "weight")?)?,
            tensor::expect(a.req(1, "indices")?)?,
        )?,
        "dropout" => {
            let x = tensor::expect(a.req(0, "x")?)?;
            let p = crate::tensor::scalar_number(a.req(1, "p")?)?;
            let train = a
                .opt(2, "train")
                .map(Value::as_bool)
                .transpose()?
                .unwrap_or(true);
            // Reserve the full Philox range first so exhaustion never leaves a partial draw.
            // Same 53-bit uniform construction and word order as random.random().
            if !x.dtype().is_float() || !p.is_finite() || !(0.0..=1.0).contains(&p) {
                return ptl_tensor::dropout_with(x, p, train, || 0.0)
                    .map(tensor::wrap)
                    .map_err(Into::into);
            }
            let mut position = if train && p > 0.0 && p < 1.0 {
                rt.rng.reserve(2 * x.numel() as u128)?
            } else {
                0
            };
            let seed = rt.rng.seed_value();
            ptl_tensor::dropout_with(x, p, train, || {
                let a = (crate::builtins::rng::Philox::word_at(seed, position) >> 5) as u64;
                let b = (crate::builtins::rng::Philox::word_at(seed, position + 1) >> 6) as u64;
                position += 2;
                ((a << 26) | b) as f64 / 9007199254740992.0
            })?
        }
        _ => return Err(Fault::wrong_type("unknown model builtin")),
    };
    Ok(tensor::wrap(out))
}
