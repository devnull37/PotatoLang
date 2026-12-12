//! M7 model kernels. Images are NHWC; convolution weights are HWIO.
//! All APIs preserve values and accept f32/f64, including strided views.
//! Native-dtype AVX2+FMA + GEMM implementations (zero `to_f64_vec()` overhead).
use crate::autograd::{needs_record, record};
use crate::dtype::{Float, Num};
use crate::gemm::{gemm, gemm_checked, gemm_epilogue_checked, GemmActivation, GemmElem, GemmEpilogue, MatRef};
use crate::pool::{num_threads, par_min_elems, par_range, parallel_for};
use crate::simd;
use crate::storage::{ABuf, SyncPtr};
use crate::{DType, ErrorKind, Result, Tensor, TensorError};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
fn im2col_t<T: Num>(x: &Tensor, c: Conv) -> Result<Tensor> {
    let x = x.contiguous();
    let source = x.contig_slice::<T>();
    let rows = c.rows();
    let depth = c.depth();
    let total = rows * depth;
    let copied = AtomicUsize::new(0);
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(total, |optr| {
            let optr_s = SyncPtr(optr);
            let n_boh = c.b * c.oh;
            let elems_per_boh = (c.ow * depth).max(1);
            par_range(n_boh, (par_min_elems() / elems_per_boh).max(1), |s, e| {
                let mut local_copied = 0usize;
                for boh in s..e {
                    let batch = boh / c.oh;
                    let oy = boh % c.oh;
                    let batch_in = batch * c.h * c.w * c.ci;
                    let row_base = boh * c.ow;
                    for ox in 0..c.ow {
                        let dst_row = optr_s.get().add((row_base + ox) * depth);
                        let mut col_off = 0usize;
                        for ky in 0..c.kh {
                            let y = oy * c.stride + ky;
                            let y_ok = y >= c.pad && (y - c.pad) < c.h;
                            if !y_ok {
                                std::ptr::write_bytes(dst_row.add(col_off), 0, c.kw * c.ci);
                                col_off += c.kw * c.ci;
                                continue;
                            }
                            let row_in = batch_in + (y - c.pad) * c.w * c.ci;
                            for kx in 0..c.kw {
                                let x_pos = ox * c.stride + kx;
                                if x_pos < c.pad || (x_pos - c.pad) >= c.w {
                                    std::ptr::write_bytes(dst_row.add(col_off), 0, c.ci);
                                } else {
                                    let src_off = row_in + (x_pos - c.pad) * c.ci;
                                    std::ptr::copy_nonoverlapping(
                                        source.as_ptr().add(src_off),
                                        dst_row.add(col_off),
                                        c.ci,
                                    );
                                    local_copied += c.ci;
                                }
                                col_off += c.ci;
                            }
                        }
                    }
                }
                if local_copied > 0 {
                    copied.fetch_add(local_copied, Ordering::Relaxed);
                }
            });
        })
    };
    crate::copies::record(
        "convolution packing",
        "copy input patches to im2col",
        copied.load(Ordering::Relaxed) * std::mem::size_of::<T>(),
    );
    Ok(Tensor::from_buf(out, [rows, depth]))
}
fn im2col(x: &Tensor, c: Conv) -> Result<Tensor> {
    match x.dtype() {
        DType::F32 => im2col_t::<f32>(x, c),
        DType::F64 => im2col_t::<f64>(x, c),
        _ => unreachable!(),
    }
}
fn col2im_t<T: Num>(col: &Tensor, shape: &[usize], c: Conv) -> Result<Tensor> {
    let col = col.contiguous();
    let col = col.contig_slice::<T>();
    let total = product(shape)?;
    let mut out = ABuf::<T>::zeroed(total);
    let dst_ptr = SyncPtr(out.as_mut_ptr());
    let depth = c.depth();
    let batch_stride = c.h * c.w * c.ci;
    let par_b = c.b >= 2 && !crate::budget::is_active() && num_threads() > 1 && total >= par_min_elems();
    let run_batch = |batch: usize| unsafe {
        let dst_b = std::slice::from_raw_parts_mut(dst_ptr.get().add(batch * batch_stride), batch_stride);
        for oy in 0..c.oh {
            let row_base = (batch * c.oh + oy) * c.ow;
            for ox in 0..c.ow {
                let col_row = (row_base + ox) * depth;
                let mut col_off = 0usize;
                for ky in 0..c.kh {
                    let y = oy * c.stride + ky;
                    if y < c.pad || (y - c.pad) >= c.h {
                        col_off += c.kw * c.ci;
                        continue;
                    }
                    let y_off = (y - c.pad) * c.w * c.ci;
                    for kx in 0..c.kw {
                        let x_pos = ox * c.stride + kx;
                        if x_pos >= c.pad && (x_pos - c.pad) < c.w {
                            let i = y_off + (x_pos - c.pad) * c.ci;
                            let j = col_row + col_off;
                            simd::acc(&mut dst_b[i..i + c.ci], &col[j..j + c.ci], |a: T, b: T| a.add(b));
                        }
                        col_off += c.ci;
                    }
                }
            }
        }
    };
    if par_b {
        parallel_for(c.b, &run_batch);
    } else {
        for batch in 0..c.b {
            run_batch(batch);
        }
    }
    Ok(Tensor::from_buf(out, shape))
}

fn conv2d_gemm_bias<T: Float + GemmElem>(
    cols: &Tensor,
    matrix: &Tensor,
    bias: &Tensor,
    c: Conv,
    check_finite: bool,
) -> (Tensor, bool) {
    let bc = bias.contiguous();
    let bs = bc.contig_slice::<T>();
    let rows = c.rows();
    let depth = c.depth();
    let co = c.co;
    let cd = cols.data::<T>();
    let md = matrix.data::<T>();
    let (crs, ccs) = (cols.strides()[0], cols.strides()[1]);
    let (mrs, mcs) = (matrix.strides()[0], matrix.strides()[1]);
    let mut any_bad = false;
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(rows * co, |optr| {
            any_bad = gemm_epilogue_checked(
                rows,
                co,
                depth,
                MatRef { ptr: cd.as_ptr().wrapping_add(cols.offset()), rs: crs, cs: ccs },
                MatRef { ptr: md.as_ptr().wrapping_add(matrix.offset()), rs: mrs, cs: mcs },
                optr,
                co,
                GemmEpilogue {
                    bias: Some(bs),
                    activation: GemmActivation::None,
                },
                check_finite,
            );
        })
    };
    (Tensor::from_buf(out, [c.b, c.oh, c.ow, c.co]), any_bad)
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
    let is_1x1 = c.kh == 1 && c.kw == 1 && c.stride == 1 && c.pad == 0;
    let cols = if is_1x1 {
        x.detach().contiguous().reshape(&[c.rows() as isize, c.ci as isize])?
    } else {
        im2col(x, c)?
    };
    let matrix = weight
        .detach()
        .reshape(&[c.depth() as isize, c.co as isize])?;
    let out = crate::no_grad(|| -> Result<Tensor> {
        // Fuse bias into GEMM epilogue whenever bias is finite (or nonfinite allowed),
        // keeping exact overflow detection at the product before any nonfinite bias can mask it.
        if let Some(b) = bias {
            let check = !crate::nonfinite_allowed();
            let bias_bad = check && crate::numerics::bad(b);
            if !bias_bad {
                let (raw, any_bad) = match x.dtype() {
                    DType::F32 => conv2d_gemm_bias::<f32>(&cols, &matrix, b, c, check),
                    DType::F64 => conv2d_gemm_bias::<f64>(&cols, &matrix, b, c, check),
                    _ => unreachable!(),
                };
                return crate::numerics::checked_if(raw, any_bad, &[x, weight], "conv2d", false);
            }
            let out = cols.matmul(&matrix)?;
            let out = out.add(&b.detach().reshape(&[1, c.co as isize])?)?;
            return out.reshape(&[c.b as isize, c.oh as isize, c.ow as isize, c.co as isize]);
        }
        let out = cols.matmul(&matrix)?;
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
            Some(if is_1x1 {
                let xs_i: Vec<isize> = xs.iter().map(|&d| d as isize).collect();
                gc.reshape(&xs_i)?
            } else {
                match g.dtype() {
                    DType::F32 => col2im_t::<f32>(&gc, &xs, c)?,
                    DType::F64 => col2im_t::<f64>(&gc, &xs, c)?,
                    _ => unreachable!(),
                }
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
fn max_pool2d_typed<T: Float>(x: &Tensor, c: Conv, shape: &[usize], tracked: bool) -> Result<(Tensor, Vec<usize>)> {
    let xc = x.contiguous();
    let src = xc.contig_slice::<T>();
    let count = product(shape)?;
    let mut selected = if tracked { vec![0usize; count] } else { Vec::new() };
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(count, |optr| {
            let ci = c.ci;
            let k = c.kh;
            for row in 0..c.rows() {
                let obase = row * ci;
                let base0 = c.input(row, 0, 0).unwrap();
                if !tracked {
                    std::ptr::copy_nonoverlapping(src.as_ptr().add(base0), optr.add(obase), ci);
                    let dst = std::slice::from_raw_parts_mut(optr.add(obase), ci);
                    for ky in 0..k {
                        for kx in 0..k {
                            if ky == 0 && kx == 0 {
                                continue;
                            }
                            let i0 = c.input(row, ky, kx).unwrap();
                            let win = &src[i0..i0 + ci];
                            simd::acc(dst, win, |best: T, v: T| {
                                if v > best || (v.is_nan() && !best.is_nan()) {
                                    v
                                } else {
                                    best
                                }
                            });
                        }
                    }
                } else {
                    for ch in 0..ci {
                        let mut best = base0 + ch;
                        let mut best_v = src[best];
                        for ky in 0..k {
                            for kx in 0..k {
                                let i = c.input(row, ky, kx).unwrap() + ch;
                                let v = src[i];
                                if v > best_v || (v.is_nan() && !best_v.is_nan()) {
                                    best = i;
                                    best_v = v;
                                }
                            }
                        }
                        optr.add(obase + ch).write(best_v);
                        selected[obase + ch] = best;
                    }
                }
            }
        })
    };
    Ok((Tensor::from_buf(out, shape), selected))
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
    let tracked = needs_record(&[x]);
    let (out, selected) = match x.dtype() {
        DType::F32 => max_pool2d_typed::<f32>(x, c, &shape, tracked)?,
        DType::F64 => max_pool2d_typed::<f64>(x, c, &shape, tracked)?,
        _ => unreachable!(),
    };
    if !tracked {
        return Ok(out);
    }
    let in_shape = x.shape().to_vec();
    let dt = x.dtype();
    Ok(record(out, &[x], move |g, need| {
        if !need[0] {
            return Ok(vec![None]);
        }
        let n_in = product(&in_shape)?;
        let gc = g.contiguous();
        let dx = match dt {
            DType::F32 => {
                let mut buf = ABuf::<f32>::zeroed(n_in);
                for (&i, &v) in selected.iter().zip(gc.contig_slice::<f32>()) {
                    buf[i] += v;
                }
                Tensor::from_buf(buf, in_shape.as_slice())
            }
            DType::F64 => {
                let mut buf = ABuf::<f64>::zeroed(n_in);
                for (&i, &v) in selected.iter().zip(gc.contig_slice::<f64>()) {
                    buf[i] += v;
                }
                Tensor::from_buf(buf, in_shape.as_slice())
            }
            _ => unreachable!(),
        };
        Ok(vec![Some(dx)])
    }))
}

fn layer_norm_typed<T: Float>(
    x: &Tensor,
    weight: Option<&Tensor>,
    bias: Option<&Tensor>,
    eps: f64,
    n: usize,
    tracked: bool,
) -> Result<(Tensor, Vec<T>, Vec<T>)> {
    let x_owned;
    let xc = if x.is_contiguous() {
        x
    } else {
        x_owned = x.contiguous();
        &x_owned
    };
    let xv = xc.contig_slice::<T>();
    let rows = xv.len() / n;
    let wc = weight.map(Tensor::contiguous);
    let bc = bias.map(Tensor::contiguous);
    let w_slice = wc.as_ref().map(|t| t.contig_slice::<T>());
    let b_slice = bc.as_ref().map(|t| t.contig_slice::<T>());
    let check = !crate::nonfinite_allowed();
    let mut norm = if tracked { vec![T::zero(); xv.len()] } else { Vec::new() };
    let mut inv = if tracked { vec![T::zero(); rows] } else { Vec::new() };
    let any_bad = AtomicBool::new(false);
    let eps_t = T::from_f64(eps);
    let w_ptr = w_slice.map(|s| SyncPtr(s.as_ptr() as *mut T));
    let b_ptr = b_slice.map(|s| SyncPtr(s.as_ptr() as *mut T));
    let norm_ptr = if tracked { Some(SyncPtr(norm.as_mut_ptr())) } else { None };
    let inv_ptr = if tracked { Some(SyncPtr(inv.as_mut_ptr())) } else { None };
    let y = unsafe {
        ABuf::<T>::from_uninit_fn(xv.len(), |yptr| {
            let y_s = SyncPtr(yptr);
            par_range(rows, ((par_min_elems() * 2) / n).max(1), |s, e| {
                let mut local_bad = false;
                for row in s..e {
                    let base = row * n;
                    let (inv_r, bad) = T::layer_norm_row_checked(
                        xv.as_ptr().add(base),
                        w_ptr.map(|p| p.get() as *const T),
                        b_ptr.map(|p| p.get() as *const T),
                        y_s.get().add(base),
                        norm_ptr.map(|p| p.get().add(base)),
                        n,
                        eps_t,
                        check,
                    );
                    if let Some(ip) = inv_ptr {
                        ip.get().add(row).write(inv_r);
                    }
                    if bad {
                        local_bad = true;
                    }
                }
                if local_bad {
                    any_bad.store(true, Ordering::Relaxed);
                }
            });
        })
    };
    if check && any_bad.load(Ordering::Relaxed) {
        // Rare path: verify per-row whether non-finite came from finite inputs or propagated.
        let y_slice = &y[..];
        let inv_n = 1.0 / n as f64;
        for row in 0..rows {
            let base = row * n;
            let vals = &xv[base..base + n];
            let y_row = &y_slice[base..base + n];
            let vals_finite = !T::simd_bad_slice(vals);
            if !vals_finite {
                continue;
            }
            // Check normalization overflow first.
            let x0 = vals[0];
            let sum: f64 = vals.iter().map(|v| (v.sub(x0)).to_f64()).sum();
            let mean = T::from_f64(x0.to_f64() + sum * inv_n);
            let var_f64: f64 = vals.iter().map(|v| { let d = v.sub(mean).to_f64(); d * d }).sum::<f64>() * inv_n;
            let r_f64 = (var_f64 + eps).sqrt().recip();
            if !var_f64.is_finite() || !r_f64.is_finite() {
                return Err(error(
                    ErrorKind::Nonfinite,
                    "layer_norm normalization created NaN or infinity from finite inputs",
                ));
            }
            for j in 0..n {
                if !y_row[j].to_f64().is_finite() {
                    let wf = w_slice.map_or(true, |w| w[j].to_f64().is_finite());
                    let bf = b_slice.map_or(true, |b| b[j].to_f64().is_finite());
                    if wf && bf {
                        return Err(error(
                            ErrorKind::Nonfinite,
                            "layer_norm affine transform created NaN or infinity from finite inputs",
                        ));
                    }
                }
            }
        }
    }
    Ok((Tensor::from_buf(y, x.shape()), norm, inv))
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
    let inputs = [Some(x), weight, bias]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let tracked = needs_record(&inputs);
    if !tracked {
        return match x.dtype() {
            DType::F32 => Ok(layer_norm_typed::<f32>(x, weight, bias, eps, n, false)?.0),
            DType::F64 => Ok(layer_norm_typed::<f64>(x, weight, bias, eps, n, false)?.0),
            _ => unreachable!(),
        };
    }
    let shape = x.shape().to_vec();
    let dt = x.dtype();
    let has_w = weight.is_some();
    let has_b = bias.is_some();
    match dt {
        DType::F32 => {
            let (out, norm, inv) = layer_norm_typed::<f32>(x, weight, bias, eps, n, true)?;
            let w_saved = weight.map(|t| t.contiguous().contig_slice::<f32>().to_vec());
            Ok(record(out, &inputs, move |g, need| {
                layer_norm_bwd::<f32>(g, &norm, &inv, w_saved.as_deref(), &shape, n, has_w, has_b, need)
            }))
        }
        DType::F64 => {
            let (out, norm, inv) = layer_norm_typed::<f64>(x, weight, bias, eps, n, true)?;
            let w_saved = weight.map(|t| t.contiguous().contig_slice::<f64>().to_vec());
            Ok(record(out, &inputs, move |g, need| {
                layer_norm_bwd::<f64>(g, &norm, &inv, w_saved.as_deref(), &shape, n, has_w, has_b, need)
            }))
        }
        _ => unreachable!(),
    }
}

#[allow(clippy::too_many_arguments)]
fn layer_norm_bwd<T: Float>(
    g: &Tensor,
    norm: &[T],
    inv: &[T],
    w: Option<&[T]>,
    shape: &[usize],
    n: usize,
    has_w: bool,
    has_b: bool,
    need: &[bool],
) -> Result<Vec<Option<Tensor>>> {
    let gc = g.contiguous();
    let gy = gc.contig_slice::<T>();
    let mut dx = if need[0] { ABuf::<T>::zeroed(gy.len()) } else { ABuf::<T>::zeroed(0) };
    let mut dw = if has_w && need[1] { ABuf::<T>::zeroed(n) } else { ABuf::<T>::zeroed(0) };
    let need_b = has_b && need[1 + usize::from(has_w)];
    let mut db = if need_b { ABuf::<T>::zeroed(n) } else { ABuf::<T>::zeroed(0) };
    let inv_n = 1.0 / n as f64;
    let mut gw = vec![T::zero(); n];
    for (row, &inv_r) in inv.iter().enumerate() {
        let base = row * n;
        let gy_row = &gy[base..base + n];
        let norm_row = &norm[base..base + n];
        if need[0] {
            if let Some(wv) = w {
                simd::map2(&mut gw, gy_row, wv, |a: T, b: T| a.mul(b));
            } else {
                gw.copy_from_slice(gy_row);
            }
            let mean = T::from_f64(T::simd_sum(&gw).to_f64() * inv_n);
            let mut dot_acc = 0.0f64;
            for j in 0..n {
                dot_acc += gw[j].to_f64() * norm_row[j].to_f64();
            }
            let dot = T::from_f64(dot_acc * inv_n);
            let dx_row = &mut dx[base..base + n];
            for j in 0..n {
                dx_row[j] = inv_r.mul(gw[j].sub(mean).sub(norm_row[j].mul(dot)));
            }
        }
        if has_w && need[1] {
            for j in 0..n {
                dw[j] = dw[j].add(gy_row[j].mul(norm_row[j]));
            }
        }
        if need_b {
            simd::acc(&mut db, gy_row, |a: T, b: T| a.add(b));
        }
    }
    let mut gs = vec![if need[0] {
        Some(Tensor::from_buf(dx, shape))
    } else {
        None
    }];
    if has_w {
        gs.push(if need[1] {
            Some(Tensor::from_buf(dw, [n]))
        } else {
            None
        });
    }
    if has_b {
        gs.push(if need_b {
            Some(Tensor::from_buf(db, [n]))
        } else {
            None
        });
    }
    Ok(gs)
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
fn dropout_typed<T: Float>(
    x: &Tensor,
    p: f64,
    scale: f64,
    tracked: bool,
    mut draw: impl FnMut() -> f64,
) -> Result<(Tensor, Vec<T>)> {
    let x_owned;
    let xc = if x.is_contiguous() {
        x
    } else {
        x_owned = x.contiguous();
        &x_owned
    };
    let xv = xc.contig_slice::<T>();
    let n = xv.len();
    let sc = T::from_f64(scale);
    let zero = T::zero();
    let mut mask = if tracked { Vec::with_capacity(n) } else { Vec::new() };
    let y = unsafe {
        ABuf::<T>::from_uninit_fn(n, |optr| {
            for i in 0..n {
                let m = if p == 1.0 || draw() < p { zero } else { sc };
                if tracked {
                    mask.push(m);
                }
                let v = if m == zero { zero } else { xv[i].mul(m) };
                optr.add(i).write(v);
            }
        })
    };
    Ok((Tensor::from_buf(y, x.shape()), mask))
}

/// Inverted dropout using caller-owned randomness. Eval, p=0 and p=1 consume no samples.
/// The draw callback allows the language to share its Philox stream with random.*.
pub fn dropout_with(
    x: &Tensor,
    p: f64,
    train: bool,
    draw: impl FnMut() -> f64,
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
    let tracked = needs_record(&[x]);
    if !tracked {
        let out = match x.dtype() {
            DType::F32 => dropout_typed::<f32>(x, p, scale, false, draw)?.0,
            DType::F64 => dropout_typed::<f64>(x, p, scale, false, draw)?.0,
            _ => unreachable!(),
        };
        return crate::numerics::checked(out, &[x], "dropout", true);
    }
    let shape = x.shape().to_vec();
    match x.dtype() {
        DType::F32 => {
            let (raw, mask) = dropout_typed::<f32>(x, p, scale, true, draw)?;
            let out = crate::numerics::checked(raw, &[x], "dropout", true)?;
            Ok(record(out, &[x], move |g, need| {
                if !need[0] {
                    return Ok(vec![None]);
                }
                let gc = g.contiguous();
                let gv = gc.contig_slice::<f32>();
                let dx = unsafe {
                    ABuf::<f32>::from_uninit_fn(gv.len(), |optr| {
                        for i in 0..gv.len() {
                            let m = mask[i];
                            optr.add(i).write(if m == 0.0 { 0.0 } else { gv[i] * m });
                        }
                    })
                };
                Ok(vec![Some(Tensor::from_buf(dx, shape.as_slice()))])
            }))
        }
        DType::F64 => {
            let (raw, mask) = dropout_typed::<f64>(x, p, scale, true, draw)?;
            let out = crate::numerics::checked(raw, &[x], "dropout", true)?;
            Ok(record(out, &[x], move |g, need| {
                if !need[0] {
                    return Ok(vec![None]);
                }
                let gc = g.contiguous();
                let gv = gc.contig_slice::<f64>();
                let dx = unsafe {
                    ABuf::<f64>::from_uninit_fn(gv.len(), |optr| {
                        for i in 0..gv.len() {
                            let m = mask[i];
                            optr.add(i).write(if m == 0.0 { 0.0 } else { gv[i] * m });
                        }
                    })
                };
                Ok(vec![Some(Tensor::from_buf(dx, shape.as_slice()))])
            }))
        }
        _ => unreachable!(),
    }
}
pub fn dropout(x: &Tensor, p: f64, train: bool) -> Result<Tensor> {
    crate::rng::with_rng(|rng| dropout_with(x, p, train, || rng.uniform()))
}

#[inline]
fn any_nonfinite<T: Float>(s: &[T]) -> bool {
    T::simd_bad_slice(s)
}

#[allow(clippy::too_many_arguments)]
fn attention_typed<T: Float + GemmElem>(
    q: &Tensor,
    k: &Tensor,
    v: &Tensor,
    mask: Option<&Tensor>,
    score_shape: &[usize],
    out_shape: &[usize],
    batches: usize,
    n: usize,
    s: usize,
    d: usize,
    dv: usize,
    tracked: bool,
) -> Result<(Tensor, Vec<T>, bool)> {
    let (qc, kc, vc) = (q.contiguous(), k.contiguous(), v.contiguous());
    let (qv, kv, vv) = (qc.contig_slice::<T>(), kc.contig_slice::<T>(), vc.contig_slice::<T>());
    let bool_mask = mask.is_some_and(|m| m.dtype() == DType::Bool);
    let mask_b = match mask {
        Some(m) => Some(m.broadcast_raw(score_shape)?.contiguous()),
        None => None,
    };
    let scale = T::from_f64(1.0 / (d as f64).sqrt());
    let check = !crate::nonfinite_allowed();
    let mut prob = if tracked { vec![T::zero(); batches * n * s] } else { Vec::new() };
    if n == 0 || s == 0 || dv == 0 {
        return Ok((Tensor::from_buf(ABuf::<T>::zeroed(batches * n * dv), out_shape), prob, false));
    }
    let mask_bool_slice = if bool_mask { mask_b.as_ref().map(|m| m.contig_slice::<bool>()) } else { None };
    let mask_val_slice = if !bool_mask { mask_b.as_ref().map(|m| m.contig_slice::<T>()) } else { None };

    let err_slot: std::sync::Mutex<Option<TensorError>> = std::sync::Mutex::new(None);
    let failed = AtomicBool::new(false);
    let any_out_bad = AtomicBool::new(false);
    let prob_ptr = if tracked { Some(SyncPtr(prob.as_mut_ptr())) } else { None };

    let y = unsafe {
        ABuf::<T>::from_uninit_fn(batches * n * dv, |yptr| {
            let y_s = SyncPtr(yptr);
            let run_batch = |batch: usize, scores: &mut [T], row_tmp: &mut [T]| {
                if failed.load(Ordering::Relaxed) {
                    return;
                }
                let q_off = batch * n * d;
                let k_off = batch * s * d;
                let v_off = batch * s * dv;
                let y_off = batch * n * dv;
                let s_off = batch * n * s;
                // 1. Scores = Q_b @ K_b^T via AVX2+FMA GEMM with fused finite check.
                let qk_bad = gemm_checked(
                    n,
                    s,
                    d,
                    MatRef { ptr: qv.as_ptr().add(q_off), rs: d as isize, cs: 1 },
                    MatRef { ptr: kv.as_ptr().add(k_off), rs: 1, cs: d as isize },
                    scores.as_mut_ptr(),
                    s,
                    check,
                );
                if check && qk_bad {
                    for i in 0..n {
                        for j in 0..s {
                            if !scores[i * s + j].to_f64().is_finite() {
                                let q_fin = !any_nonfinite(&qv[q_off + i * d..q_off + (i + 1) * d]);
                                let k_fin = !any_nonfinite(&kv[k_off + j * d..k_off + (j + 1) * d]);
                                if q_fin && k_fin {
                                    *err_slot.lock().unwrap() = Some(error(
                                        ErrorKind::Nonfinite,
                                        "attention QK product created NaN or infinity from finite inputs",
                                    ));
                                    failed.store(true, Ordering::Relaxed);
                                    return;
                                }
                            }
                        }
                    }
                }
                // 2-4. Scale + mask + row-wise numerically stable AVX2 softmax.
                if mask_b.is_none() {
                    // Fused scale + softmax: eliminates an entire N x S read+write pass!
                    for i in 0..n {
                        let row = &mut scores[i * s..(i + 1) * s];
                        let mx_raw = T::simd_max(row, row[0]);
                        let mx = mx_raw.mul(scale);
                        if mx == T::neg_infinity() {
                            row.fill(T::zero());
                            continue;
                        }
                        let total = T::exp_scale_sub_sum_ptr(row.as_ptr(), row_tmp.as_mut_ptr(), s, scale, mx);
                        let inv = T::one().div(total);
                        simd::map1(row, row_tmp, |v: T| v.mul(inv));
                        if check && any_nonfinite(row) {
                            *err_slot.lock().unwrap() = Some(error(
                                ErrorKind::Nonfinite,
                                "attention normalization created NaN or infinity",
                            ));
                            failed.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                } else {
                    simd::map1_inplace(scores, |x: T| x.mul(scale));
                    if let Some(mv_all) = mask_bool_slice {
                        let mv = &mv_all[s_off..s_off + n * s];
                        let neg_inf = T::neg_infinity();
                        for (sc, &ok) in scores.iter_mut().zip(mv) {
                            if !ok {
                                *sc = neg_inf;
                            }
                        }
                    } else if let Some(mv_all) = mask_val_slice {
                        let mv = &mv_all[s_off..s_off + n * s];
                        if check {
                            for (sc, &m) in scores.iter_mut().zip(mv) {
                                let before = *sc;
                                let after = before.add(m);
                                if before.to_f64().is_finite() && m.to_f64().is_finite() && !after.to_f64().is_finite() {
                                    *err_slot.lock().unwrap() = Some(error(
                                        ErrorKind::Nonfinite,
                                        "attention mask addition created NaN or infinity from finite inputs",
                                    ));
                                    failed.store(true, Ordering::Relaxed);
                                    return;
                                }
                                *sc = after;
                            }
                        } else {
                            simd::acc(scores, mv, |a: T, b: T| a.add(b));
                        }
                    }
                    for i in 0..n {
                        let row = &mut scores[i * s..(i + 1) * s];
                        let mx = T::simd_max(row, row[0]);
                        if mx == T::neg_infinity() {
                            row.fill(T::zero());
                            continue;
                        }
                        let total = T::exp_sub_sum(row, row_tmp, mx);
                        let inv = T::one().div(total);
                        simd::map1(row, row_tmp, |v: T| v.mul(inv));
                        if check && any_nonfinite(row) {
                            *err_slot.lock().unwrap() = Some(error(
                                ErrorKind::Nonfinite,
                                "attention normalization created NaN or infinity",
                            ));
                            failed.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                }
                if let Some(pp) = prob_ptr {
                    std::ptr::copy_nonoverlapping(scores.as_ptr(), pp.get().add(s_off), n * s);
                }
                // 5. Y_b = P_b @ V_b via AVX2+FMA GEMM with fused finite check!
                let v_batch = &vv[v_off..v_off + s * dv];
                let y_dst = y_s.get().add(y_off);
                let pv_bad = if !any_nonfinite(v_batch) {
                    gemm_checked(
                        n,
                        dv,
                        s,
                        MatRef { ptr: scores.as_ptr(), rs: s as isize, cs: 1 },
                        MatRef { ptr: v_batch.as_ptr(), rs: dv as isize, cs: 1 },
                        y_dst,
                        dv,
                        check,
                    )
                } else {
                    // Filtered fallback so exact 0.0 attention weights do not multiply non-finite V values.
                    let mut bad = false;
                    for i in 0..n {
                        for z in 0..dv {
                            let mut sum = 0.0f64;
                            for j in 0..s {
                                let p = scores[i * s + j];
                                if p != T::zero() {
                                    sum += p.to_f64() * v_batch[j * dv + z].to_f64();
                                }
                            }
                            let val = T::from_f64(sum);
                            if check && !val.to_f64().is_finite() {
                                bad = true;
                            }
                            y_dst.add(i * dv + z).write(val);
                        }
                    }
                    bad
                };
                if check && pv_bad {
                    any_out_bad.store(true, Ordering::Relaxed);
                    for i in 0..n {
                        let p_row = &scores[i * s..(i + 1) * s];
                        let p_fin = !any_nonfinite(p_row);
                        for z in 0..dv {
                            if !(*y_dst.add(i * dv + z)).to_f64().is_finite()
                                && p_fin
                                && (0..s).all(|j| p_row[j] == T::zero() || v_batch[j * dv + z].to_f64().is_finite())
                            {
                                *err_slot.lock().unwrap() = Some(error(
                                    ErrorKind::Nonfinite,
                                    "attention PV product created NaN or infinity from finite inputs",
                                ));
                                failed.store(true, Ordering::Relaxed);
                                return;
                            }
                        }
                    }
                }
            };

            let par_batches = batches >= 2
                && !crate::budget::is_active()
                && num_threads() > 1
                && batches.saturating_mul(n).saturating_mul(s).saturating_mul(d + dv) >= 65_536;
            if par_batches {
                let nt = num_threads().min(batches);
                let per = batches.div_ceil(nt);
                parallel_for(batches.div_ceil(per), &|chunk| {
                    let b0 = chunk * per;
                    let b1 = (b0 + per).min(batches);
                    let mut scores = vec![T::zero(); n * s];
                    let mut row_tmp = vec![T::zero(); s];
                    for batch in b0..b1 {
                        run_batch(batch, &mut scores, &mut row_tmp);
                    }
                });
            } else {
                let mut scores = vec![T::zero(); n * s];
                let mut row_tmp = vec![T::zero(); s];
                for batch in 0..batches {
                    run_batch(batch, &mut scores, &mut row_tmp);
                }
            }
        })
    };
    if let Some(err) = err_slot.into_inner().unwrap() {
        return Err(err);
    }
    Ok((Tensor::from_buf(y, out_shape), prob, any_out_bad.load(Ordering::Relaxed)))
}

#[allow(clippy::too_many_arguments)]
fn attention_bwd<T: Float + GemmElem>(
    g: &Tensor,
    qv: &[T],
    kv: &[T],
    vv: &[T],
    prob: &[T],
    qs: &[usize],
    ks: &[usize],
    vs: &[usize],
    ms: Option<&[usize]>,
    bool_mask: bool,
    score_shape: &[usize],
    batches: usize,
    n: usize,
    s: usize,
    d: usize,
    dv: usize,
    need: &[bool],
) -> Result<Vec<Option<Tensor>>> {
    let gc = g.contiguous();
    let gy = gc.contig_slice::<T>();
    let scale = T::from_f64(1.0 / (d as f64).sqrt());
    let mut dq = if need[0] { ABuf::<T>::zeroed(qv.len()) } else { ABuf::<T>::zeroed(0) };
    let mut dk = if need[1] { ABuf::<T>::zeroed(kv.len()) } else { ABuf::<T>::zeroed(0) };
    let mut dv_out = if need[2] { ABuf::<T>::zeroed(vv.len()) } else { ABuf::<T>::zeroed(0) };
    let want_dm = ms.is_some() && !bool_mask && need.get(3).copied().unwrap_or(false);
    let mut dm = if want_dm { ABuf::<T>::zeroed(prob.len()) } else { ABuf::<T>::zeroed(0) };

    if n > 0 && s > 0 && dv > 0 {
        let mut dp = vec![T::zero(); n * s];
        let mut ds = vec![T::zero(); n * s];
        for batch in 0..batches {
            let q_off = batch * n * d;
            let k_off = batch * s * d;
            let v_off = batch * s * dv;
            let g_off = batch * n * dv;
            let s_off = batch * n * s;
            let p_b = &prob[s_off..s_off + n * s];
            let gy_b = &gy[g_off..g_off + n * dv];
            // dV_b = P_b^T @ dY_b
            if need[2] {
                unsafe {
                    gemm(
                        s,
                        dv,
                        n,
                        MatRef { ptr: p_b.as_ptr(), rs: 1, cs: s as isize },
                        MatRef { ptr: gy_b.as_ptr(), rs: dv as isize, cs: 1 },
                        dv_out.as_mut_ptr().add(v_off),
                        dv,
                    );
                }
            }
            if need[0] || need[1] || want_dm {
                // dP_b = dY_b @ V_b^T
                unsafe {
                    gemm(
                        n,
                        s,
                        dv,
                        MatRef { ptr: gy_b.as_ptr(), rs: dv as isize, cs: 1 },
                        MatRef { ptr: vv.as_ptr().add(v_off), rs: 1, cs: dv as isize },
                        dp.as_mut_ptr(),
                        s,
                    );
                }
                for i in 0..n {
                    let row_p = &p_b[i * s..(i + 1) * s];
                    let row_dp = &dp[i * s..(i + 1) * s];
                    let mut dot = 0.0f64;
                    for j in 0..s {
                        dot += row_p[j].to_f64() * row_dp[j].to_f64();
                    }
                    let dot_t = T::from_f64(dot);
                    let row_ds = &mut ds[i * s..(i + 1) * s];
                    for j in 0..s {
                        let p = row_p[j];
                        row_ds[j] = if p == T::zero() { T::zero() } else { p.mul(row_dp[j].sub(dot_t)) };
                    }
                }
                if want_dm {
                    dm[s_off..s_off + n * s].copy_from_slice(&ds);
                }
                if need[0] || need[1] {
                    simd::map1_inplace(&mut ds, |x: T| x.mul(scale));
                    if need[0] {
                        // dQ_b = (dS * scale) @ K_b
                        unsafe {
                            gemm(
                                n,
                                d,
                                s,
                                MatRef { ptr: ds.as_ptr(), rs: s as isize, cs: 1 },
                                MatRef { ptr: kv.as_ptr().add(k_off), rs: d as isize, cs: 1 },
                                dq.as_mut_ptr().add(q_off),
                                d,
                            );
                        }
                    }
                    if need[1] {
                        // dK_b = (dS * scale)^T @ Q_b
                        unsafe {
                            gemm(
                                s,
                                d,
                                n,
                                MatRef { ptr: ds.as_ptr(), rs: 1, cs: s as isize },
                                MatRef { ptr: qv.as_ptr().add(q_off), rs: d as isize, cs: 1 },
                                dk.as_mut_ptr().add(k_off),
                                d,
                            );
                        }
                    }
                }
            }
        }
    }
    let mut gs = vec![
        if need[0] { Some(Tensor::from_buf(dq, qs)) } else { None },
        if need[1] { Some(Tensor::from_buf(dk, ks)) } else { None },
        if need[2] { Some(Tensor::from_buf(dv_out, vs)) } else { None },
    ];
    if let Some(ms) = ms {
        gs.push(if want_dm {
            Some(crate::sum_to_shape(&Tensor::from_buf(dm, score_shape), ms)?)
        } else {
            None
        });
    }
    Ok(gs)
}

/// Fused scaled dot-product attention, (..., Queries, Depth) x (..., Keys, Depth).
/// Leading dimensions match exactly; V is (..., Keys, ValueDepth). Boolean mask
/// True means allowed; floating masks are additive, with -inf for exclusion.
/// Masks broadcast explicitly to (..., Queries, Keys). Fully masked rows return zero.
/// Uses native-dtype AVX2+FMA GEMM for Q@K^T and P@V plus AVX2 masked softmax.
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
    if let Some(m) = mask {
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
    }
    let bool_mask = mask.is_some_and(|m| m.dtype() == DType::Bool);
    let inputs = [Some(q), Some(k), Some(v), mask]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let tracked = needs_record(&inputs);
    let mut out_shape = q.shape()[..rank - 2].to_vec();
    out_shape.extend([n, dv]);

    if !tracked {
        let (raw, any_bad) = match q.dtype() {
            DType::F32 => {
                let (t, _, b) = attention_typed::<f32>(q, k, v, mask, &score_shape, &out_shape, batches, n, s, d, dv, false)?;
                (t, b)
            }
            DType::F64 => {
                let (t, _, b) = attention_typed::<f64>(q, k, v, mask, &score_shape, &out_shape, batches, n, s, d, dv, false)?;
                (t, b)
            }
            _ => unreachable!(),
        };
        return crate::numerics::checked_if(raw, any_bad, &inputs, "attention", false);
    }
    let (qs, ks, vs) = (q.shape().to_vec(), k.shape().to_vec(), v.shape().to_vec());
    let ms = mask.map(|m| m.shape().to_vec());
    match q.dtype() {
        DType::F32 => {
            let (raw, prob, any_bad) = attention_typed::<f32>(q, k, v, mask, &score_shape, &out_shape, batches, n, s, d, dv, true)?;
            let out = crate::numerics::checked_if(raw, any_bad, &inputs, "attention", false)?;
            let qv = q.contiguous().contig_slice::<f32>().to_vec();
            let kv = k.contiguous().contig_slice::<f32>().to_vec();
            let vv = v.contiguous().contig_slice::<f32>().to_vec();
            Ok(record(out, &inputs, move |g, need| {
                attention_bwd::<f32>(g, &qv, &kv, &vv, &prob, &qs, &ks, &vs, ms.as_deref(), bool_mask, &score_shape, batches, n, s, d, dv, need)
            }))
        }
        DType::F64 => {
            let (raw, prob, any_bad) = attention_typed::<f64>(q, k, v, mask, &score_shape, &out_shape, batches, n, s, d, dv, true)?;
            let out = crate::numerics::checked_if(raw, any_bad, &inputs, "attention", false)?;
            let qv = q.contiguous().contig_slice::<f64>().to_vec();
            let kv = k.contiguous().contig_slice::<f64>().to_vec();
            let vv = v.contiguous().contig_slice::<f64>().to_vec();
            Ok(record(out, &inputs, move |g, need| {
                attention_bwd::<f64>(g, &qv, &kv, &vv, &prob, &qs, &ks, &vs, ms.as_deref(), bool_mask, &score_shape, batches, n, s, d, dv, need)
            }))
        }
        _ => unreachable!(),
    }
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
