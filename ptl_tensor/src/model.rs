//! M7 model kernels. Images are NHWC; convolution weights are HWIO.
//! All APIs preserve values and accept f32/f64, including strided views.
use crate::autograd::{needs_record, record};
use crate::{DType, Elem, ErrorKind, Result, Tensor, TensorError};

fn error(kind: ErrorKind, msg: &str) -> TensorError {
    TensorError::new(kind, msg)
}
fn floating(x: &Tensor) -> Result<()> {
    if !x.dtype().is_float() {
        return Err(error(
            ErrorKind::DType,
            "model operations require f32 or f64",
        ));
    }
    Ok(())
}
fn same(x: &Tensor, y: &Tensor) -> Result<()> {
    floating(x)?;
    if x.dtype() != y.dtype() {
        return Err(
            error(ErrorKind::DType, "model operand dtypes differ; use astype")
                .with_shapes(x.shape(), y.shape()),
        );
    }
    Ok(())
}
fn spatial(n: usize, kernel: usize, stride: usize, padding: usize) -> Result<usize> {
    if kernel == 0 || stride == 0 {
        return Err(error(
            ErrorKind::Value,
            "kernel and stride must be positive",
        ));
    }
    let padded = padding
        .checked_mul(2)
        .and_then(|p| n.checked_add(p))
        .ok_or_else(|| error(ErrorKind::Shape, "padded dimension overflow"))?;
    Ok(if padded < kernel {
        0
    } else {
        (padded - kernel) / stride + 1
    })
}
fn product(shape: &[usize]) -> Result<usize> {
    shape
        .iter()
        .try_fold(1usize, |n, &d| n.checked_mul(d))
        .filter(|&n| n <= isize::MAX as usize / 8)
        .ok_or_else(|| error(ErrorKind::Shape, "model shape size overflow"))
}
#[derive(Clone, Copy)]
struct Conv {
    b: usize,
    h: usize,
    w: usize,
    ci: usize,
    kh: usize,
    kw: usize,
    co: usize,
    oh: usize,
    ow: usize,
    stride: usize,
    pad: usize,
}
impl Conv {
    fn rows(self) -> usize {
        self.b * self.oh * self.ow
    }
    fn depth(self) -> usize {
        self.kh * self.kw * self.ci
    }
    fn input(self, row: usize, ky: usize, kx: usize) -> Option<usize> {
        let batch = row / (self.oh * self.ow);
        let y = (row / self.ow % self.oh) * self.stride + ky;
        let x = (row % self.ow) * self.stride + kx;
        if y < self.pad || x < self.pad || y - self.pad >= self.h || x - self.pad >= self.w {
            None
        } else {
            Some(((batch * self.h + y - self.pad) * self.w + x - self.pad) * self.ci)
        }
    }
}
fn im2col_t<T: Elem + Copy + Default>(x: &Tensor, c: Conv) -> Result<Tensor> {
    let x = x.contiguous();
    let source = x.as_slice::<T>()?;
    let mut out = Tensor::zeros_dtype(&[c.rows(), c.depth()], x.dtype());
    let data = out.data_mut::<T>()?;
    let mut copied = 0usize;
    for row in 0..c.rows() {
        for ky in 0..c.kh {
            for kx in 0..c.kw {
                if let Some(i) = c.input(row, ky, kx) {
                    let j = row * c.depth() + (ky * c.kw + kx) * c.ci;
                    data[j..j + c.ci].copy_from_slice(&source[i..i + c.ci]);
                    copied += c.ci;
                }
            }
        }
    }
    crate::copies::record("convolution packing", "copy input patches to im2col", copied * std::mem::size_of::<T>());
    Ok(out)
}
fn im2col(x: &Tensor, c: Conv) -> Result<Tensor> {
    match x.dtype() {
        DType::F32 => im2col_t::<f32>(x, c),
        DType::F64 => im2col_t::<f64>(x, c),
        _ => unreachable!(),
    }
}
fn col2im_t<T: Elem + Copy + std::ops::AddAssign>(
    col: &Tensor,
    shape: &[usize],
    c: Conv,
) -> Result<Tensor> {
    let col = col.contiguous();
    let col = col.as_slice::<T>()?;
    let mut out = Tensor::zeros_dtype(shape, T::DTYPE);
    let dst = out.data_mut::<T>()?;
    for row in 0..c.rows() {
        for ky in 0..c.kh {
            for kx in 0..c.kw {
                if let Some(i) = c.input(row, ky, kx) {
                    let j = row * c.depth() + (ky * c.kw + kx) * c.ci;
                    for ch in 0..c.ci {
                        dst[i + ch] += col[j + ch];
                    }
                }
            }
        }
    }
    Ok(out)
}
/// NHWC cross-correlation with HWIO weights; symmetric zero padding, floor output sizes.
pub fn conv2d(
    x: &Tensor,
    weight: &Tensor,
    bias: Option<&Tensor>,
    stride: usize,
    padding: usize,
) -> Result<Tensor> {
    same(x, weight)?;
    if x.ndim() != 4 || weight.ndim() != 4 || x.shape()[3] != weight.shape()[2] {
        return Err(error(
            ErrorKind::Shape,
            "conv2d expects NHWC input and HWIO weight with equal input channels",
        )
        .with_shapes(x.shape(), weight.shape()));
    }
    let s = x.shape();
    let w = weight.shape();
    let c = Conv {
        b: s[0],
        h: s[1],
        w: s[2],
        ci: s[3],
        kh: w[0],
        kw: w[1],
        co: w[3],
        oh: spatial(s[1], w[0], stride, padding)?,
        ow: spatial(s[2], w[1], stride, padding)?,
        stride,
        pad: padding,
    };
    product(&[c.b, c.oh, c.ow, c.co])?;
    product(&[c.b, c.oh, c.ow, c.kh, c.kw, c.ci])?;
    if let Some(b) = bias {
        same(x, b)?;
        if b.shape() != [c.co] {
            return Err(
                error(ErrorKind::Shape, "conv2d bias must have shape (Out,)")
                    .with_shapes(b.shape(), &[c.co]),
            );
        }
    }
    let cols = im2col(x, c)?;
    let matrix = weight
        .detach()
        .reshape(&[c.depth() as isize, c.co as isize])?;
    // Keep numerical checks at the product before bias can conceal an overflow.
    let out = crate::no_grad(|| {
        let mut out = cols.matmul(&matrix)?;
        if let Some(b) = bias {
            // Explicit row shape also admits the one-channel case (bias rule excludes 1).
            out = out.add(&b.detach().reshape(&[1, c.co as isize])?)?;
        }
        out.reshape(&[c.b as isize, c.oh as isize, c.ow as isize, c.co as isize])
    })?;
    let inputs = [Some(x), Some(weight), bias]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if !needs_record(&inputs) {
        return Ok(out);
    }
    let xs = x.shape().to_vec();
    let ws = weight.shape().to_vec();
    let has_bias = bias.is_some();
    Ok(record(out, &inputs, move |g, need| {
        let g = g.reshape(&[c.rows() as isize, c.co as isize])?;
        let gx = if need[0] {
            let gc = g.matmul(&matrix.t()?)?;
            Some(match g.dtype() {
                DType::F32 => col2im_t::<f32>(&gc, &xs, c)?,
                DType::F64 => col2im_t::<f64>(&gc, &xs, c)?,
                _ => unreachable!(),
            })
        } else {
            None
        };
        let gw = if need[1] {
            Some(
                cols.t()?
                    .matmul(&g)?
                    .reshape(&ws.iter().map(|&n| n as isize).collect::<Vec<_>>())?,
            )
        } else {
            None
        };
        let mut gs = vec![gx, gw];
        if has_bias {
            gs.push(if need[2] {
                Some(g.sum_axis(0, false)?)
            } else {
                None
            });
        }
        Ok(gs)
    }))
}
/// NHWC max pooling, no padding; first maximum wins ties. Overlapping windows accumulate.
pub fn max_pool2d(x: &Tensor, kernel: usize, stride: Option<usize>) -> Result<Tensor> {
    floating(x)?;
    if x.ndim() != 4 {
        return Err(error(ErrorKind::Shape, "max_pool2d expects NHWC rank 4"));
    }
    let s = x.shape();
    let stride = stride.unwrap_or(kernel);
    let c = Conv {
        b: s[0],
        h: s[1],
        w: s[2],
        ci: s[3],
        kh: kernel,
        kw: kernel,
        co: s[3],
        oh: spatial(s[1], kernel, stride, 0)?,
        ow: spatial(s[2], kernel, stride, 0)?,
        stride,
        pad: 0,
    };
    let shape = vec![c.b, c.oh, c.ow, c.ci];
    let count = product(&shape)?;
    let source = x.to_f64_vec();
    let mut out = vec![0.0; count];
    let mut selected = vec![0; count];
    for row in 0..c.rows() {
        for ch in 0..c.ci {
            let mut best = c.input(row, 0, 0).unwrap() + ch;
            for ky in 0..kernel {
                for kx in 0..kernel {
                    let i = c.input(row, ky, kx).unwrap() + ch;
                    if source[i] > source[best] || (source[i].is_nan() && !source[best].is_nan()) {
                        best = i;
                    }
                }
            }
            out[row * c.ci + ch] = source[best];
            selected[row * c.ci + ch] = best;
        }
    }
    let out = Tensor::from_f64s(&out, &shape, x.dtype())?;
    let shape = x.shape().to_vec();
    let dt = x.dtype();
    Ok(record(out, &[x], move |g, need| {
        if !need[0] {
            return Ok(vec![None]);
        }
        let mut dx = vec![0.0; product(&shape)?];
        for (i, v) in selected.into_iter().zip(g.to_f64_vec()) {
            dx[i] += v;
        }
        Ok(vec![Some(Tensor::from_f64s(&dx, &shape, dt)?)])
    }))
}
/// Normalize the last axis (population variance), optional per-feature affine weight/bias.
pub fn layer_norm(
    x: &Tensor,
    weight: Option<&Tensor>,
    bias: Option<&Tensor>,
    eps: f64,
) -> Result<Tensor> {
    floating(x)?;
    let n = x
        .shape()
        .last()
        .copied()
        .filter(|&n| n > 0)
        .ok_or_else(|| error(ErrorKind::Shape, "layer_norm needs a nonempty last axis"))?;
    if !eps.is_finite() || eps <= 0.0 {
        return Err(error(
            ErrorKind::Value,
            "layer_norm eps must be finite and positive",
        ));
    }
    for p in [weight, bias].into_iter().flatten() {
        same(x, p)?;
        if p.shape() != [n] {
            return Err(error(
                ErrorKind::Shape,
                "layer_norm affine shape must equal the last axis",
            )
            .with_shapes(x.shape(), p.shape()));
        }
    }
    let xv = x.to_f64_vec();
    let w = weight
        .map(Tensor::to_f64_vec)
        .unwrap_or_else(|| vec![1.0; n]);
    let b = bias.map(Tensor::to_f64_vec).unwrap_or_else(|| vec![0.0; n]);
    let mut norm = vec![0.0; xv.len()];
    let mut inv = Vec::with_capacity(xv.len() / n);
    let mut y = vec![0.0; xv.len()];
    for (row, values) in xv.chunks(n).enumerate() {
        // Center before summing: large equal offsets do not overflow the mean.
        let mean = values[0] + values.iter().map(|v| v - values[0]).sum::<f64>() / n as f64;
        let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64;
        let r = (variance + eps).sqrt().recip();
        inv.push(r);
        for j in 0..n {
            let i = row * n + j;
            norm[i] = (values[j] - mean) * r;
            y[i] = norm[i] * w[j] + b[j];
        }
        if !crate::nonfinite_allowed()
            && values.iter().all(|v| v.is_finite())
            && (!variance.is_finite()
                || !r.is_finite()
                || norm[row * n..(row + 1) * n].iter().any(|v| !v.is_finite()))
        {
            return Err(error(
                ErrorKind::Nonfinite,
                "layer_norm normalization created NaN or infinity from finite inputs",
            ));
        }
    }
    let inputs = [Some(x), weight, bias]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let out = Tensor::from_f64s(&y, x.shape(), x.dtype())?;
    if !crate::nonfinite_allowed() {
        let values = out.to_f64_vec();
        for (i, &value) in values.iter().enumerate() {
            let row = i / n;
            if !value.is_finite()
                && w[i % n].is_finite()
                && b[i % n].is_finite()
                && xv[row * n..(row + 1) * n].iter().all(|v| v.is_finite())
            {
                return Err(error(
                    ErrorKind::Nonfinite,
                    "layer_norm affine transform created NaN or infinity from finite inputs",
                ));
            }
        }
    }
    let shape = x.shape().to_vec();
    let dt = x.dtype();
    let has_w = weight.is_some();
    let has_b = bias.is_some();
    Ok(record(out, &inputs, move |g, need| {
        let gy = g.to_f64_vec();
        let mut dx = vec![0.0; gy.len()];
        let mut dw = vec![0.0; n];
        let mut db = vec![0.0; n];
        for row in 0..inv.len() {
            let base = row * n;
            let mean = (0..n).map(|j| gy[base + j] * w[j]).sum::<f64>() / n as f64;
            let dot = (0..n)
                .map(|j| gy[base + j] * w[j] * norm[base + j])
                .sum::<f64>()
                / n as f64;
            for j in 0..n {
                let i = base + j;
                dx[i] = inv[row] * (gy[i] * w[j] - mean - norm[i] * dot);
                dw[j] += gy[i] * norm[i];
                db[j] += gy[i];
            }
        }
        let mut gs = vec![if need[0] {
            Some(Tensor::from_f64s(&dx, &shape, dt)?)
        } else {
            None
        }];
        if has_w {
            gs.push(if need[1] {
                Some(Tensor::from_f64s(&dw, &[n], dt)?)
            } else {
                None
            });
        }
        if has_b {
            let i = 1 + usize::from(has_w);
            gs.push(if need[i] {
                Some(Tensor::from_f64s(&db, &[n], dt)?)
            } else {
                None
            });
        }
        Ok(gs)
    }))
}
/// Gather rows of a (Vocabulary, Features) table. Negative/out-of-range IDs are R205.
pub fn embedding(weight: &Tensor, indices: &Tensor) -> Result<Tensor> {
    floating(weight)?;
    if weight.ndim() != 2 {
        return Err(error(ErrorKind::Shape, "embedding weight must have rank 2"));
    }
    if !matches!(indices.dtype(), DType::I32 | DType::I64) {
        return Err(error(
            ErrorKind::DType,
            "embedding indices must be i32 or i64",
        ));
    }
    let ids = if indices.dtype() == DType::I64 {
        indices.to_vec::<i64>()?
    } else {
        indices
            .to_vec::<i32>()?
            .into_iter()
            .map(i64::from)
            .collect()
    };
    if ids
        .iter()
        .any(|&i| i < 0 || i as usize >= weight.shape()[0])
    {
        return Err(error(
            ErrorKind::Index,
            "embedding index out of vocabulary range",
        ));
    }
    weight.take(indices, 0)
}
/// Inverted dropout using caller-owned randomness. Eval, p=0 and p=1 consume no samples.
/// The draw callback allows the language to share its Philox stream with random.*.
pub fn dropout_with(
    x: &Tensor,
    p: f64,
    train: bool,
    mut draw: impl FnMut() -> f64,
) -> Result<Tensor> {
    floating(x)?;
    if !p.is_finite() || !(0.0..=1.0).contains(&p) {
        return Err(error(
            ErrorKind::Value,
            "dropout p must be finite and in [0,1]",
        ));
    }
    if !train || p == 0.0 {
        return Ok(x.clone());
    }
    let scale = if p == 1.0 { 0.0 } else { 1.0 / (1.0 - p) };
    let mask = (0..x.numel())
        .map(|_| if p == 1.0 || draw() < p { 0.0 } else { scale })
        .collect::<Vec<_>>();
    let xv = x.to_f64_vec();
    let y = xv
        .iter()
        .zip(&mask)
        .map(|(&v, &m)| if m == 0.0 { 0.0 } else { v * m })
        .collect::<Vec<_>>();
    let shape = x.shape().to_vec();
    let dt = x.dtype();
    let out = crate::numerics::checked(
        Tensor::from_f64s(&y, x.shape(), x.dtype())?,
        &[x],
        "dropout",
        true,
    )?;
    Ok(record(out, &[x], move |g, need| {
        let values = g
            .to_f64_vec()
            .iter()
            .zip(&mask)
            .map(|(&v, &m)| if m == 0.0 { 0.0 } else { v * m })
            .collect::<Vec<_>>();
        Ok(vec![if need[0] {
            Some(Tensor::from_f64s(&values, &shape, dt)?)
        } else {
            None
        }])
    }))
}
pub fn dropout(x: &Tensor, p: f64, train: bool) -> Result<Tensor> {
    crate::rng::with_rng(|rng| dropout_with(x, p, train, || rng.uniform()))
}

/// Fused scaled dot-product attention, (..., Queries, Depth) × (..., Keys, Depth).
/// Leading dimensions match exactly; V is (..., Keys, ValueDepth). Boolean mask
/// True means allowed; floating masks are additive, with -inf for exclusion.
/// Masks broadcast explicitly to (..., Queries, Keys). Fully masked rows return zero.
/// Inference uses one score row of scratch; AD saves probabilities in its arena capture.
pub fn attention(q: &Tensor, k: &Tensor, v: &Tensor, mask: Option<&Tensor>) -> Result<Tensor> {
    same(q, k)?;
    same(q, v)?;
    let rank = q.ndim();
    if rank < 2
        || k.ndim() != rank
        || v.ndim() != rank
        || q.shape()[..rank - 2] != k.shape()[..rank - 2]
        || q.shape()[..rank - 2] != v.shape()[..rank - 2]
        || q.shape()[rank - 1] != k.shape()[rank - 1]
        || k.shape()[rank - 2] != v.shape()[rank - 2]
    {
        return Err(error(
            ErrorKind::Shape,
            "attention needs equal batch dimensions and compatible Q/K depth and K/V lengths",
        )
        .with_shapes(q.shape(), k.shape()));
    }
    let (n, s, d, dv) = (
        q.shape()[rank - 2],
        k.shape()[rank - 2],
        q.shape()[rank - 1],
        v.shape()[rank - 1],
    );
    if d == 0 {
        return Err(error(
            ErrorKind::Shape,
            "attention query/key depth must be positive",
        ));
    }
    let batches = product(&q.shape()[..rank - 2])?;
    let mut score_shape = q.shape()[..rank - 2].to_vec();
    score_shape.extend([n, s]);
    product(&score_shape)?;
    let mv = if let Some(m) = mask {
        if m.dtype() != DType::Bool && m.dtype() != q.dtype() {
            return Err(error(
                ErrorKind::DType,
                "attention mask must be bool or match the query dtype",
            ));
        }
        if crate::broadcast_shapes(m.shape(), &score_shape)? != score_shape {
            return Err(error(
                ErrorKind::Shape,
                "attention mask does not broadcast to score shape",
            )
            .with_shapes(m.shape(), &score_shape));
        }
        Some(m.broadcast_to(&score_shape)?.to_f64_vec())
    } else {
        None
    };
    let bool_mask = mask.is_some_and(|m| m.dtype() == DType::Bool);
    let inputs = [Some(q), Some(k), Some(v), mask]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let tracked = needs_record(&inputs);
    let (qv, kv, vv) = (q.to_f64_vec(), k.to_f64_vec(), v.to_f64_vec());
    let scale = 1.0 / (d as f64).sqrt();
    let mut prob = if tracked {
        vec![0.0; batches * n * s]
    } else {
        Vec::new()
    };
    let mut y = vec![0.0; batches * n * dv];
    let mut scores = vec![0.0; s];
    let rounded = |a: f64| {
        if q.dtype() == DType::F32 {
            a as f32 as f64
        } else {
            a
        }
    };
    for batch in 0..batches {
        for i in 0..n {
            let qi = (batch * n + i) * d;
            let si = (batch * n + i) * s;
            for j in 0..s {
                let kj = (batch * s + j) * d;
                let dot = rounded((0..d).map(|z| qv[qi + z] * kv[kj + z]).sum::<f64>());
                if !crate::nonfinite_allowed()
                    && !dot.is_finite()
                    && qv[qi..qi + d]
                        .iter()
                        .chain(&kv[kj..kj + d])
                        .all(|x| x.is_finite())
                {
                    return Err(error(
                        ErrorKind::Nonfinite,
                        "attention QK product created NaN or infinity from finite inputs",
                    ));
                }
                scores[j] = rounded(dot * scale);
                if let Some(m) = &mv {
                    let before = scores[j];
                    scores[j] = if bool_mask {
                        if m[si + j] != 0.0 {
                            scores[j]
                        } else {
                            f64::NEG_INFINITY
                        }
                    } else {
                        rounded(scores[j] + m[si + j])
                    };
                    if !bool_mask
                        && !crate::nonfinite_allowed()
                        && before.is_finite()
                        && m[si + j].is_finite()
                        && !scores[j].is_finite()
                    {
                        return Err(error(
                            ErrorKind::Nonfinite,
                            "attention mask addition created NaN or infinity from finite inputs",
                        ));
                    }
                }
            }
            let max = scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if max == f64::NEG_INFINITY {
                continue;
            }
            for a in &mut scores {
                *a = (*a - max).exp();
            }
            let total = scores.iter().sum::<f64>();
            for a in &mut scores {
                *a = rounded(*a / total);
            }
            if !crate::nonfinite_allowed() && scores.iter().any(|a| !a.is_finite()) {
                return Err(error(
                    ErrorKind::Nonfinite,
                    "attention normalization created NaN or infinity",
                ));
            }
            if tracked {
                prob[si..si + s].copy_from_slice(&scores);
            }
            for z in 0..dv {
                let yi = (batch * n + i) * dv + z;
                y[yi] = rounded(
                    (0..s)
                        .filter(|&j| scores[j] != 0.0)
                        .map(|j| scores[j] * vv[(batch * s + j) * dv + z])
                        .sum(),
                );
                if !crate::nonfinite_allowed()
                    && !y[yi].is_finite()
                    && (0..s).all(|j| scores[j] == 0.0 || vv[(batch * s + j) * dv + z].is_finite())
                    && scores.iter().all(|p| p.is_finite())
                {
                    return Err(error(
                        ErrorKind::Nonfinite,
                        "attention PV product created NaN or infinity from finite inputs",
                    ));
                }
            }
        }
    }
    let mut out_shape = q.shape()[..rank - 2].to_vec();
    out_shape.extend([n, dv]);
    let out = crate::numerics::checked(
        Tensor::from_f64s(&y, &out_shape, q.dtype())?,
        &inputs,
        "attention",
        false,
    )?;
    if !tracked {
        return Ok(out);
    }
    let (qs, ks, vs) = (q.shape().to_vec(), k.shape().to_vec(), v.shape().to_vec());
    let dt = q.dtype();
    let ms = mask.map(|m| m.shape().to_vec());
    Ok(record(out, &inputs, move |g, need| {
        let gy = g.to_f64_vec();
        let (mut dq, mut dk, mut dv_out) = (
            vec![0.0; qv.len()],
            vec![0.0; kv.len()],
            vec![0.0; vv.len()],
        );
        let mut dm = if ms.is_some() && !bool_mask {
            vec![0.0; prob.len()]
        } else {
            Vec::new()
        };
        let mut dp = vec![0.0; s];
        for batch in 0..batches {
            for i in 0..n {
                let si = (batch * n + i) * s;
                let qi = (batch * n + i) * d;
                let gi = (batch * n + i) * dv;
                for j in 0..s {
                    dp[j] = (0..dv)
                        .map(|z| gy[gi + z] * vv[(batch * s + j) * dv + z])
                        .sum();
                }
                let dot = (0..s).map(|j| prob[si + j] * dp[j]).sum::<f64>();
                for j in 0..s {
                    let p = prob[si + j];
                    if p == 0.0 {
                        continue;
                    }
                    let ds = p * (dp[j] - dot);
                    for z in 0..d {
                        dq[qi + z] += ds * scale * kv[(batch * s + j) * d + z];
                        dk[(batch * s + j) * d + z] += ds * scale * qv[qi + z];
                    }
                    for z in 0..dv {
                        dv_out[(batch * s + j) * dv + z] += p * gy[gi + z];
                    }
                    if !dm.is_empty() {
                        dm[si + j] = ds;
                    }
                }
            }
        }
        let mut gs = vec![
            if need[0] {
                Some(Tensor::from_f64s(&dq, &qs, dt)?)
            } else {
                None
            },
            if need[1] {
                Some(Tensor::from_f64s(&dk, &ks, dt)?)
            } else {
                None
            },
            if need[2] {
                Some(Tensor::from_f64s(&dv_out, &vs, dt)?)
            } else {
                None
            },
        ];
        if let Some(ms) = ms {
            gs.push(if need[3] {
                Some(crate::sum_to_shape(
                    &Tensor::from_f64s(&dm, &score_shape, dt)?,
                    &ms,
                )?)
            } else {
                None
            });
        }
        Ok(gs)
    }))
}

impl Tensor {
    pub fn conv2d(
        &self,
        w: &Tensor,
        b: Option<&Tensor>,
        stride: usize,
        padding: usize,
    ) -> Result<Tensor> {
        conv2d(self, w, b, stride, padding)
    }
    pub fn max_pool2d(&self, kernel: usize, stride: Option<usize>) -> Result<Tensor> {
        max_pool2d(self, kernel, stride)
    }
    pub fn layer_norm(&self, w: Option<&Tensor>, b: Option<&Tensor>, eps: f64) -> Result<Tensor> {
        layer_norm(self, w, b, eps)
    }
    pub fn dropout(&self, p: f64, train: bool) -> Result<Tensor> {
        dropout(self, p, train)
    }
    pub fn embedding(&self, indices: &Tensor) -> Result<Tensor> {
        embedding(self, indices)
    }
    pub fn attention(&self, k: &Tensor, v: &Tensor, mask: Option<&Tensor>) -> Result<Tensor> {
        attention(self, k, v, mask)
    }
}
