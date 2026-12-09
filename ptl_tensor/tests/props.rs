//! Property tests: every op against a scalar reference.
//!
//! Inputs are random shapes (rank 0-4, sizes including 0 and 1) and random
//! strided views (permuted, stepped, reversed, broadcast) of every dtype. The
//! reference model below computes expected values element by element with
//! its own index arithmetic; it shares no code with the crate's kernels.
//! Everything runs under each supported kernel set and with 1 and N threads.
//! Set `PTL_PROP_CASES` to change the number of cases per family (default 60)
//! and `PTL_PROP_SEED` to explore other random streams.

use ptl_tensor::{
    concat, cross_entropy, mse, set_kernel_set, set_num_threads, set_par_min_elems, stack, where_, CmpOp, DType, Idx, KernelSet, Rng,
    Tensor,
};

// ---------------------------------------------------------------- reference model

/// A strided view over f64 data, mirroring the crate's descriptor.
#[derive(Clone, Debug)]
struct Model {
    data: Vec<f64>,
    shape: Vec<usize>,
    strides: Vec<isize>,
    offset: isize,
}

fn numel(s: &[usize]) -> usize {
    s.iter().product()
}

/// Row-major multi-indices of `shape`.
fn indices(shape: &[usize]) -> Vec<Vec<usize>> {
    let n = numel(shape);
    let mut out = Vec::with_capacity(n);
    for mut flat in 0..n {
        let mut ix = vec![0; shape.len()];
        for d in (0..shape.len()).rev() {
            ix[d] = flat % shape[d];
            flat /= shape[d];
        }
        out.push(ix);
    }
    out
}

impl Model {
    fn contiguous(data: Vec<f64>, shape: &[usize]) -> Model {
        let mut strides = vec![0isize; shape.len()];
        let mut acc = 1isize;
        for i in (0..shape.len()).rev() {
            strides[i] = acc;
            acc *= shape[i] as isize;
        }
        Model { data, shape: shape.to_vec(), strides, offset: 0 }
    }
    fn at(&self, ix: &[usize]) -> f64 {
        let mut o = self.offset;
        for (i, &v) in ix.iter().enumerate() {
            o += v as isize * self.strides[i];
        }
        self.data[o as usize]
    }
    fn values(&self) -> Vec<f64> {
        indices(&self.shape).iter().map(|ix| self.at(ix)).collect()
    }
}

/// Expected values `vals` (row-major) and their shape.
#[derive(Clone, Debug)]
struct Want {
    shape: Vec<usize>,
    vals: Vec<f64>,
}

// ---------------------------------------------------------------- generators

struct Gen {
    rng: Rng,
}

impl Gen {
    fn below(&mut self, n: usize) -> usize {
        self.rng.below(n as u64) as usize
    }
    fn chance(&mut self, p: f64) -> bool {
        self.rng.uniform() < p
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())]
    }
    fn dim(&mut self) -> usize {
        self.pick(&[0, 1, 1, 1, 2, 2, 3, 3, 4, 5, 7, 8, 13])
    }
    fn shape(&mut self, max_rank: usize, max_numel: usize) -> Vec<usize> {
        loop {
            let r = self.below(max_rank + 1);
            let s: Vec<usize> = (0..r).map(|_| self.dim()).collect();
            if numel(&s) <= max_numel {
                return s;
            }
        }
    }
    fn value(&mut self, dt: DType, kind: Vals) -> f64 {
        match (dt, kind) {
            (DType::Bool, _) => self.chance(0.5) as u8 as f64,
            (DType::I32 | DType::I64, Vals::Positive) => 1.0 + self.below(9) as f64,
            (DType::I32 | DType::I64, Vals::NearOne) => self.pick(&[1.0, 1.0, -1.0, 2.0]),
            (DType::I32 | DType::I64, _) => self.below(41) as f64 - 20.0,
            (_, Vals::Positive) => 0.25 + 3.0 * self.rng.uniform(),
            (_, Vals::NearOne) => 0.8 + 0.4 * self.rng.uniform(),
            (_, Vals::Small) => (self.rng.normal() * 1.5).clamp(-4.0, 4.0),
            (DType::F32, _) => self.rng.normal() as f32 as f64,
            _ => self.rng.normal(),
        }
    }

    /// A random view of the given logical shape and its reference model.
    fn view(&mut self, shape: &[usize], dt: DType, kind: Vals) -> (Tensor, Model) {
        let r = shape.len();
        // Per axis: broadcast (stride 0), or slice with a step from a bigger parent.
        let mut parent = vec![0usize; r];
        let mut slices = Vec::with_capacity(r);
        let mut bcast = vec![false; r];
        for i in 0..r {
            let len = shape[i];
            if len > 1 && self.chance(0.12) {
                bcast[i] = true;
                parent[i] = 1 + self.below(2);
                slices.push(Idx::range(0, 1));
                continue;
            }
            let step: isize = if len <= 1 { 1 } else { self.pick(&[1, 1, 1, 2, -1, -2, 3]) };
            let extra = self.below(3);
            let span = if len == 0 { 0 } else { (len - 1) * step.unsigned_abs() + 1 };
            parent[i] = span + extra;
            let idx = if len == 0 {
                let s = self.below(parent[i] + 1) as isize;
                Idx::Range { start: Some(s), end: Some(s), step: 1 }
            } else if step > 0 {
                let s = self.below(extra + 1) as isize;
                Idx::Range { start: Some(s), end: Some(s + span as isize), step }
            } else {
                let s = (parent[i] - 1 - self.below(extra + 1)) as isize;
                let e = s - span as isize;
                Idx::Range { start: Some(s), end: if e < 0 { None } else { Some(e) }, step }
            };
            slices.push(idx);
        }
        // Store the parent with permuted axes, then permute back.
        let mut perm: Vec<usize> = (0..r).collect();
        if r > 1 && self.chance(0.4) {
            for i in (1..r).rev() {
                let j = self.below(i + 1);
                perm.swap(i, j);
            }
        }
        let stored: Vec<usize> = perm.iter().map(|&p| parent[p]).collect();
        let data: Vec<f64> = (0..numel(&stored)).map(|_| round_to(self.value(dt, kind), dt)).collect();
        let base = Tensor::from_f64s(&data, &stored, dt).unwrap();
        let mut m = Model::contiguous(data, &stored);
        // inverse permutation: axis i of the view is stored axis inv[i]
        let mut inv = vec![0; r];
        for (k, &p) in perm.iter().enumerate() {
            inv[p] = k;
        }
        let mut t = base.permute(&inv).unwrap();
        m.shape = inv.iter().map(|&k| m.shape[k]).collect();
        m.strides = inv.iter().map(|&k| m.strides[k]).collect();
        t = t.slice(&slices).unwrap();
        for (i, ix) in slices.iter().enumerate() {
            if let Idx::Range { start, step, .. } = *ix {
                let len = if bcast[i] { 1 } else { shape[i] };
                if len > 0 {
                    m.offset += start.unwrap() * m.strides[i];
                }
                m.shape[i] = len;
                m.strides[i] *= step;
            }
        }
        if bcast.iter().any(|&b| b) {
            t = t.broadcast_to(shape).unwrap();
            for i in 0..r {
                if bcast[i] {
                    m.shape[i] = shape[i];
                    m.strides[i] = 0;
                }
            }
        }
        assert_eq!(t.shape(), shape);
        assert_eq!(m.shape, shape);
        (t, m)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Vals {
    Normal,
    Positive,
    NearOne,
    Small,
}

// ---------------------------------------------------------------- comparison

fn close(got: &Tensor, want: &Want, dt: DType, rtol: f64, atol: f64, what: &str) {
    assert_eq!(got.shape(), want.shape.as_slice(), "{what}: shape");
    assert_eq!(got.dtype(), dt, "{what}: dtype");
    let g = got.to_f64_vec();
    for (i, (&a, &b)) in g.iter().zip(&want.vals).enumerate() {
        let ok = if dt.is_float() {
            (a.is_nan() && b.is_nan()) || a == b || (a - b).abs() <= atol + rtol * b.abs()
        } else {
            a == b
        };
        assert!(ok, "{what}: element {i} of shape {:?}: got {a}, want {b}", want.shape);
    }
}

fn tol(dt: DType) -> (f64, f64) {
    match dt {
        DType::F32 => (2e-6, 1e-6),
        DType::F64 => (1e-12, 1e-12),
        _ => (0.0, 0.0),
    }
}

/// Round a reference value to what dtype `dt` can hold.
fn round_to(v: f64, dt: DType) -> f64 {
    match dt {
        DType::F32 => v as f32 as f64,
        DType::I32 => v as i32 as f64,
        DType::I64 => v as i64 as f64,
        DType::Bool => (v != 0.0) as u8 as f64,
        DType::F64 => v,
    }
}

const NUM: [DType; 4] = [DType::F32, DType::F64, DType::I32, DType::I64];
const FLOATS: [DType; 2] = [DType::F32, DType::F64];
const ALL: [DType; 5] = [DType::F32, DType::F64, DType::I32, DType::I64, DType::Bool];

// ---------------------------------------------------------------- broadcasting shapes

/// Operand shape compatible with `out` under the Yukon rule.
fn operand_shape(g: &mut Gen, out: &[usize]) -> Vec<usize> {
    match g.below(6) {
        0 => vec![],                                                   // scalar
        1 if !out.is_empty() && out[out.len() - 1] != 1 => vec![out[out.len() - 1]], // bias
        2 | 3 => out.iter().map(|&d| if g.chance(0.4) { 1 } else { d }).collect(),
        _ => out.to_vec(),
    }
}

fn bcast_index(ix: &[usize], shape: &[usize]) -> Vec<usize> {
    let lead = ix.len() - shape.len();
    shape.iter().enumerate().map(|(i, &d)| if d == 1 { 0 } else { ix[lead + i] }).collect()
}

// ---------------------------------------------------------------- families

fn floor_div_ref(a: f64, b: f64) -> f64 {
    (a / b).floor()
}

fn prop_binary(g: &mut Gen, cases: usize) {
    type Ref = fn(f64, f64, DType) -> f64;
    let ops: [(&str, Ref, Vals); 9] = [
        ("add", |a, b, _| a + b, Vals::Normal),
        ("sub", |a, b, _| a - b, Vals::Normal),
        ("mul", |a, b, _| a * b, Vals::Normal),
        ("div", |a, b, _| a / b, Vals::Positive),
        ("floor_div", |a, b, _| floor_div_ref(a, b), Vals::Positive),
        ("rem", |a, b, _| a - b * floor_div_ref(a, b), Vals::Positive),
        ("pow", |a, b, dt| if dt.is_float() { a.powf(b) } else { (a as i64).pow(b as u32) as f64 }, Vals::Small),
        ("maximum", |a, b, _| a.max(b), Vals::Normal),
        ("minimum", |a, b, _| a.min(b), Vals::Normal),
    ];
    for _ in 0..cases {
        for &(name, f, kind) in &ops {
            let dt = g.pick(&NUM);
            let out = g.shape(4, 600);
            let (sa, sb) = (operand_shape(g, &out), operand_shape(g, &out));
            let (sa, sb) = if g.chance(0.5) { (sa, sb) } else { (sb, sa) };
            let out_shape = if numel(&sa) == 1 && sa.is_empty() { sb.clone() } else { out.clone() };
            let out_shape = if sb.is_empty() && sa.len() <= 1 { sa.clone() } else { out_shape };
            let ka = if name == "pow" && dt.is_float() { Vals::Positive } else { Vals::Normal };
            let kb = if name == "pow" { if dt.is_float() { Vals::Small } else { Vals::Positive } } else { kind };
            let (ta, ma) = g.view(&sa, dt, ka);
            let (tb, mb) = g.view(&sb, dt, kb);
            let r = match name {
                "add" => ta.add(&tb),
                "sub" => ta.sub(&tb),
                "mul" => ta.mul(&tb),
                "div" => ta.div(&tb),
                "floor_div" => ta.floor_div(&tb),
                "rem" => ta.rem(&tb),
                "pow" => ta.pow(&tb),
                "maximum" => ta.maximum(&tb),
                _ => ta.minimum(&tb),
            };
            let _ = out_shape;
            let Ok(expect_shape) = ptl_tensor::broadcast_yukon(&sa, &sb) else {
                // e.g. (4, 1) with a rank-1 (3): refused by the Yukon rule.
                assert_eq!(r.unwrap_err().diag_code(), "X402", "{name} {sa:?} {sb:?}");
                continue;
            };
            let got = r.unwrap_or_else(|e| panic!("{name} {sa:?} {sb:?} {dt}: {e}"));
            let rdt = if name == "div" && !dt.is_float() { DType::F64 } else { dt };
            let vals = indices(&expect_shape)
                .iter()
                .map(|ix| {
                    let (a, b) = (ma.at(&bcast_index(ix, &sa)), mb.at(&bcast_index(ix, &sb)));
                    let v = f(a, b, dt);
                    let v = if rdt == DType::I32 { (v as i64 as i32) as f64 } else { v };
                    round_to(v, rdt)
                })
                .collect();
            let (rt, at) = tol(rdt);
            let (rt, at) = if name == "pow" { (rt * 4.0, at) } else { (rt, at) };
            let (rt, at) = if name == "rem" || name == "floor_div" { (rt, at * 4.0) } else { (rt, at) };
            close(&got, &Want { shape: expect_shape, vals }, rdt, rt, at, &format!("{name} {sa:?} {sb:?} {dt}"));
        }
    }
}

fn prop_compare_where_cast(g: &mut Gen, cases: usize) {
    let cmps = [(CmpOp::Eq, "=="), (CmpOp::Ne, "!="), (CmpOp::Lt, "<"), (CmpOp::Le, "<="), (CmpOp::Gt, ">"), (CmpOp::Ge, ">=")];
    for _ in 0..cases {
        let dt = g.pick(&ALL);
        let out = g.shape(4, 600);
        let (sa, sb) = (operand_shape(g, &out), operand_shape(g, &out));
        let (ta, ma) = g.view(&sa, dt, Vals::NearOne);
        let (tb, mb) = g.view(&sb, dt, Vals::NearOne);
        let Ok(shape) = ptl_tensor::broadcast_yukon(&sa, &sb) else {
            assert_eq!(ta.compare(&tb, CmpOp::Lt).unwrap_err().diag_code(), "X402");
            continue;
        };
        for &(op, name) in &cmps {
            let got = ta.compare(&tb, op).unwrap();
            let vals = indices(&shape)
                .iter()
                .map(|ix| {
                    let (a, b) = (ma.at(&bcast_index(ix, &sa)), mb.at(&bcast_index(ix, &sb)));
                    (match op {
                        CmpOp::Eq => a == b,
                        CmpOp::Ne => a != b,
                        CmpOp::Lt => a < b,
                        CmpOp::Le => a <= b,
                        CmpOp::Gt => a > b,
                        CmpOp::Ge => a >= b,
                    }) as u8 as f64
                })
                .collect();
            close(&got, &Want { shape: shape.clone(), vals }, DType::Bool, 0.0, 0.0, &format!("cmp {name} {dt}"));
        }
        // where(cond, a, b) with a third broadcast operand
        let sc = operand_shape(g, &shape);
        let (tc, mc) = g.view(&sc, DType::Bool, Vals::Normal);
        let wshape = ptl_tensor::broadcast_yukon(&sc, &sa).and_then(|s| ptl_tensor::broadcast_yukon(&s, &sb));
        if wshape.is_err() {
            assert_eq!(where_(&tc, &ta, &tb).unwrap_err().diag_code(), "X402");
        }
        if let Ok(wshape) = wshape {
            let got = where_(&tc, &ta, &tb).unwrap();
            let vals = indices(&wshape)
                .iter()
                .map(|ix| {
                    if mc.at(&bcast_index(ix, &sc)) != 0.0 {
                        ma.at(&bcast_index(ix, &sa))
                    } else {
                        mb.at(&bcast_index(ix, &sb))
                    }
                })
                .collect();
            close(&got, &Want { shape: wshape, vals }, dt, 0.0, 0.0, "where");
        }
        // cast to every dtype
        for to in ALL {
            let got = ta.cast(to).unwrap();
            let vals = ma
                .values()
                .iter()
                .map(|&v| match to {
                    DType::Bool => (v != 0.0) as u8 as f64,
                    DType::I32 => v as i32 as f64,
                    DType::I64 => v as i64 as f64,
                    DType::F32 => v as f32 as f64,
                    DType::F64 => v,
                })
                .collect();
            close(&got, &Want { shape: sa.clone(), vals }, to, 0.0, 0.0, &format!("cast {dt}->{to}"));
        }
    }
}

fn erf_ref(x: f64) -> f64 {
    // Taylor series; inputs are clamped to |x| <= 4 by the generator.
    let mut sum = 0.0;
    let mut term = x;
    let mut n = 0.0;
    loop {
        let t = term / (2.0 * n + 1.0);
        sum += t;
        if t.abs() < 1e-17 * sum.abs().max(1e-300) {
            break;
        }
        n += 1.0;
        term *= -x * x / n;
    }
    2.0 / std::f64::consts::PI.sqrt() * sum
}

fn prop_unary(g: &mut Gen, cases: usize) {
    type Ref = fn(f64) -> f64;
    let ops: [(&str, Ref, Vals, bool); 9] = [
        ("neg", |x| -x, Vals::Normal, true),
        ("abs", |x| x.abs(), Vals::Normal, true),
        ("relu", |x| x.max(0.0), Vals::Normal, true),
        ("exp", |x| x.exp(), Vals::Small, false),
        ("log", |x| x.ln(), Vals::Positive, false),
        ("sqrt", |x| x.sqrt(), Vals::Positive, false),
        ("tanh", |x| x.tanh(), Vals::Small, false),
        ("sigmoid", |x| 1.0 / (1.0 + (-x).exp()), Vals::Small, false),
        ("gelu", |x| 0.5 * x * (1.0 + erf_ref(x / std::f64::consts::SQRT_2)), Vals::Small, false),
    ];
    for _ in 0..cases {
        for &(name, f, kind, ints) in &ops {
            let dt = if ints { g.pick(&NUM) } else { g.pick(&FLOATS) };
            let shape = g.shape(4, 800);
            let (t, m) = g.view(&shape, dt, kind);
            let got = match name {
                "neg" => t.neg(),
                "abs" => t.abs(),
                "relu" => t.relu(),
                "exp" => t.exp(),
                "log" => t.log(),
                "sqrt" => t.sqrt(),
                "tanh" => t.tanh(),
                "sigmoid" => t.sigmoid(),
                _ => t.gelu(),
            }
            .unwrap();
            let vals = m.values().iter().map(|&x| round_to(f(x), dt)).collect();
            let (rt, at) = tol(dt);
            close(&got, &Want { shape: shape.clone(), vals }, dt, rt * 2.0, at, &format!("{name} {dt}"));
        }
        // clip with optional bounds
        let dt = g.pick(&NUM);
        let shape = g.shape(3, 400);
        let (t, m) = g.view(&shape, dt, Vals::Normal);
        let (lo, hi) = (g.chance(0.7).then_some(-1.0), g.chance(0.7).then_some(2.0));
        let got = t.clip(lo, hi).unwrap();
        let vals = m.values().iter().map(|&x| x.max(lo.unwrap_or(f64::NEG_INFINITY)).min(hi.unwrap_or(f64::INFINITY))).collect();
        close(&got, &Want { shape, vals }, dt, 0.0, 0.0, "clip");
    }
}

/// Reduce `m` over `axis` with `f(values) -> value`; keepdims shape handling.
fn reduce_ref(m: &Model, axis: Option<usize>, keep: bool, f: &dyn Fn(&[f64]) -> f64) -> Want {
    let shape = &m.shape;
    match axis {
        None => {
            let v = f(&m.values());
            Want { shape: if keep { vec![1; shape.len()] } else { vec![] }, vals: vec![v] }
        }
        Some(ax) => {
            let mut ks = shape.clone();
            ks[ax] = 1;
            let vals = indices(&ks)
                .iter()
                .map(|ix| {
                    let col: Vec<f64> = (0..shape[ax])
                        .map(|j| {
                            let mut i2 = ix.clone();
                            i2[ax] = j;
                            m.at(&i2)
                        })
                        .collect();
                    f(&col)
                })
                .collect();
            if !keep {
                ks.remove(ax);
            }
            Want { shape: ks, vals }
        }
    }
}

fn prop_reductions(g: &mut Gen, cases: usize) {
    for _ in 0..cases {
        let dt = g.pick(&NUM);
        let shape = g.shape(4, 900);
        let (t, m) = g.view(&shape, dt, Vals::Normal);
        let axis = if shape.is_empty() || g.chance(0.3) { None } else { Some(g.below(shape.len())) };
        let ax = axis.map(|a| if g.chance(0.5) { a as isize } else { a as isize - shape.len() as isize });
        let keep = g.chance(0.5);
        let n = match axis {
            None => numel(&shape),
            Some(a) => shape[a],
        };
        let abs_sum = m.values().iter().map(|v| v.abs()).sum::<f64>();
        let (rt, at) = tol(dt);
        let sum_tol = at + if dt == DType::F32 { 6e-8 * (n as f64).sqrt() * 8.0 * abs_sum } else { 1e-14 * abs_sum };
        let sum = |v: &[f64]| v.iter().sum::<f64>();
        let want = reduce_ref(&m, axis, keep, &|v| round_to(sum(v), dt));
        close(&t.sum_opt(ax, keep).unwrap(), &want, dt, rt, sum_tol, &format!("sum {dt} {shape:?} {axis:?}"));
        if n > 0 {
            let w = reduce_ref(&m, axis, keep, &|v| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
            close(&t.max_opt(ax, keep).unwrap(), &w, dt, 0.0, 0.0, "max");
            let w = reduce_ref(&m, axis, keep, &|v| v.iter().cloned().fold(f64::INFINITY, f64::min));
            close(&t.min_opt(ax, keep).unwrap(), &w, dt, 0.0, 0.0, "min");
            let w = reduce_ref(&m, axis, keep, &|v| {
                let mx = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                v.iter().position(|&x| x == mx).unwrap() as f64
            });
            close(&t.argmax_opt(ax, keep).unwrap(), &w, DType::I64, 0.0, 0.0, "argmax");
            let w = reduce_ref(&m, axis, keep, &|v| {
                let mn = v.iter().cloned().fold(f64::INFINITY, f64::min);
                v.iter().position(|&x| x == mn).unwrap() as f64
            });
            close(&t.argmin_opt(ax, keep).unwrap(), &w, DType::I64, 0.0, 0.0, "argmin");
        } else {
            assert_eq!(t.max_opt(ax, keep).unwrap_err().diag_code(), "R212");
            assert_eq!(t.argmax_opt(ax, keep).unwrap_err().diag_code(), "R212");
        }
        // prod on values near 1 (ints: +-1, 2)
        let (tp, mp) = g.view(&shape, dt, Vals::NearOne);
        let w = reduce_ref(&mp, axis, keep, &|v| match dt {
            // Integer tensors wrap on overflow (NumPy behaviour).
            DType::I32 => v.iter().fold(1i32, |a, &x| a.wrapping_mul(x as i32)) as f64,
            DType::I64 => v.iter().fold(1i64, |a, &x| a.wrapping_mul(x as i64)) as f64,
            _ => round_to(v.iter().product::<f64>(), dt),
        });
        let ptol = if dt == DType::F32 { 1e-6 * n as f64 } else { rt };
        close(&tp.prod_opt(ax, keep).unwrap(), &w, dt, ptol, at, "prod");
        if dt.is_float() {
            let mean = |v: &[f64]| sum(v) / v.len() as f64;
            let w = reduce_ref(&m, axis, keep, &|v| round_to(mean(v), dt));
            let mtol = sum_tol / (n.max(1) as f64);
            if n > 0 {
                close(&t.mean_opt(ax, keep).unwrap(), &w, dt, rt, mtol + at, "mean");
                let var = |v: &[f64]| {
                    let mu = mean(v);
                    v.iter().map(|x| (x - mu) * (x - mu)).sum::<f64>() / v.len() as f64
                };
                let w = reduce_ref(&m, axis, keep, &|v| round_to(var(v), dt));
                let vt = if dt == DType::F32 { 2e-5 } else { 1e-11 };
                close(&t.var_opt(ax, keep, 0).unwrap(), &w, dt, vt, vt, "var");
                let w = reduce_ref(&m, axis, keep, &|v| round_to(var(v).sqrt(), dt));
                close(&t.std_opt(ax, keep, 0).unwrap(), &w, dt, vt, vt * 10.0, "std");
            }
            let w = reduce_ref(&m, axis, keep, &|v| {
                let mx = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                if v.is_empty() {
                    f64::NEG_INFINITY
                } else {
                    round_to(mx + v.iter().map(|x| (x - mx).exp()).sum::<f64>().ln(), dt)
                }
            });
            if n > 0 {
                close(&t.logsumexp_opt(ax, keep).unwrap(), &w, dt, rt * 4.0, at * 4.0, "logsumexp");
            }
        }
    }
}

fn prop_softmax_ml(g: &mut Gen, cases: usize) {
    for _ in 0..cases {
        let dt = g.pick(&FLOATS);
        let mut shape = g.shape(4, 600);
        if shape.is_empty() {
            shape.push(g.dim());
        }
        let (t, m) = g.view(&shape, dt, Vals::Normal);
        let ax = g.below(shape.len());
        for log in [false, true] {
            let got = if log { t.log_softmax(ax as isize) } else { t.softmax(ax as isize) }.unwrap();
            let vals = indices(&shape)
                .iter()
                .map(|ix| {
                    let col: Vec<f64> = (0..shape[ax])
                        .map(|j| {
                            let mut i2 = ix.clone();
                            i2[ax] = j;
                            m.at(&i2)
                        })
                        .collect();
                    let mx = col.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                    let lse = mx + col.iter().map(|x| (x - mx).exp()).sum::<f64>().ln();
                    let v = m.at(ix) - lse;
                    round_to(if log { v } else { v.exp() }, dt)
                })
                .collect();
            let (rt, at) = tol(dt);
            close(&got, &Want { shape: shape.clone(), vals }, dt, rt * 4.0, at * 4.0, &format!("softmax log={log}"));
        }
        // cross_entropy (index labels, i64 or i32), one_hot, mse
        let rows: Vec<usize> = shape[..shape.len() - 1].to_vec();
        let c = shape[shape.len() - 1];
        if c > 0 {
            let lab: Vec<i64> = (0..numel(&rows)).map(|_| g.below(c) as i64).collect();
            let lt = if g.chance(0.5) {
                Tensor::from_vec(lab.clone(), &rows).unwrap()
            } else {
                Tensor::from_vec(lab.iter().map(|&v| v as i32).collect::<Vec<_>>(), &rows).unwrap()
            };
            let got = cross_entropy(&t, &lt).unwrap();
            let lv = m.values();
            let mut total = 0.0;
            for (r, &y) in lab.iter().enumerate() {
                let row = &lv[r * c..(r + 1) * c];
                let mx = row.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                let lse = mx + row.iter().map(|x| (x - mx).exp()).sum::<f64>().ln();
                total += lse - row[y as usize];
            }
            let want = round_to(total / lab.len().max(1) as f64, dt);
            close(&got, &Want { shape: vec![], vals: vec![want] }, dt, 1e-5, 1e-5, "cross_entropy");
            let oh = lt.one_hot(c).unwrap();
            let mut ohv = vec![0.0; lab.len() * c];
            for (r, &y) in lab.iter().enumerate() {
                ohv[r * c + y as usize] = 1.0;
            }
            let mut ohs = rows.clone();
            ohs.push(c);
            close(&oh, &Want { shape: ohs, vals: ohv }, DType::F32, 0.0, 0.0, "one_hot");
        }
        let (u, mu) = g.view(&shape, dt, Vals::Normal);
        if numel(&shape) > 0 {
            let want = m.values().iter().zip(mu.values()).map(|(a, b)| (a - b) * (a - b)).sum::<f64>() / numel(&shape) as f64;
            close(&mse(&t, &u).unwrap(), &Want { shape: vec![], vals: vec![round_to(want, dt)] }, dt, 1e-5, 1e-6, "mse");
        }
    }
}

fn prop_matmul(g: &mut Gen, cases: usize) {
    let dims = [0usize, 1, 2, 3, 5, 6, 7, 16, 17, 33, 64];
    for _ in 0..cases {
        let dt = g.pick(&NUM);
        let (m, n, k) = (g.pick(&dims), g.pick(&dims), g.pick(&dims));
        let batch: Vec<usize> = (0..g.below(3)).map(|_| g.pick(&[1, 2, 3])).collect();
        let ab: Vec<usize> = batch.iter().map(|&d| if g.chance(0.3) { 1 } else { d }).collect();
        let bb: Vec<usize> = batch.iter().map(|&d| if g.chance(0.3) { 1 } else { d }).collect();
        let mut sa = ab.clone();
        sa.extend([m, k]);
        let mut sb = bb.clone();
        sb.extend([k, n]);
        let (ta, ma) = g.view(&sa, dt, Vals::Normal);
        let (tb, mb) = g.view(&sb, dt, Vals::Normal);
        let got = ta.matmul(&tb).unwrap();
        let bshape = ptl_tensor::broadcast_shapes(&ab, &bb).unwrap();
        let mut oshape = bshape.clone();
        oshape.extend([m, n]);
        let mut errs = Vec::new();
        let vals = indices(&oshape)
            .iter()
            .map(|ix| {
                let nb = bshape.len();
                let (i, j) = (ix[nb], ix[nb + 1]);
                let (mut s, mut sabs) = (0.0, 0.0);
                for p in 0..k {
                    let mut ia = bcast_index(&ix[..nb], &ab);
                    ia.extend([i, p]);
                    let mut ib = bcast_index(&ix[..nb], &bb);
                    ib.extend([p, j]);
                    let (x, y) = (ma.at(&ia), mb.at(&ib));
                    s += x * y;
                    sabs += (x * y).abs();
                }
                errs.push(sabs);
                let s = if dt == DType::I32 { (s as i64 as i32) as f64 } else { s };
                round_to(s, dt)
            })
            .collect::<Vec<f64>>();
        assert_eq!(got.shape(), oshape.as_slice());
        let gv = got.to_f64_vec();
        for (idx, ((&a, &b), &e)) in gv.iter().zip(&vals).zip(&errs).enumerate() {
            let tol = match dt {
                DType::F32 => 1e-6 * e * (k as f64).sqrt().max(1.0) + 1e-6,
                DType::F64 => 1e-13 * e + 1e-13,
                _ => 0.0,
            };
            assert!((a - b).abs() <= tol, "matmul {dt} {sa:?}@{sb:?} elem {idx}: got {a} want {b}");
        }
    }
    // 1-D promotion rules
    let v = Tensor::from_vec(vec![1.0f64, 2.0, 3.0], &[3]).unwrap();
    assert_eq!(v.matmul(&v).unwrap().shape(), &[] as &[usize]);
    assert_eq!(v.matmul(&v).unwrap().item().unwrap(), 14.0);
}

fn prop_shape_ops(g: &mut Gen, cases: usize) {
    for _ in 0..cases {
        let dt = g.pick(&ALL);
        let shape = g.shape(4, 500);
        let (t, m) = g.view(&shape, dt, Vals::Normal);
        let vals = m.values();
        let n = numel(&shape);
        // reshape to a random factorisation (view or copy), with -1
        let mut target = vec![];
        let mut rest = n;
        for f in [2usize, 3, 5] {
            if rest > 0 && rest % f == 0 && g.chance(0.5) {
                target.push(f as isize);
                rest /= f;
            }
        }
        target.push(-1);
        if n > 0 || target.len() == 1 {
            let r = t.reshape(&target).unwrap();
            let rs: Vec<usize> = r.shape().to_vec();
            close(&r, &Want { shape: rs, vals: vals.clone() }, dt, 0.0, 0.0, "reshape");
        }
        // permute / transpose_all
        let mut perm: Vec<usize> = (0..shape.len()).collect();
        for i in (1..perm.len()).rev() {
            let j = g.below(i + 1);
            perm.swap(i, j);
        }
        let p = t.permute(&perm).unwrap();
        let ps: Vec<usize> = perm.iter().map(|&i| shape[i]).collect();
        let pv = indices(&ps)
            .iter()
            .map(|ix| {
                let mut src = vec![0; shape.len()];
                for (k, &pi) in perm.iter().enumerate() {
                    src[pi] = ix[k];
                }
                m.at(&src)
            })
            .collect();
        close(&p, &Want { shape: ps, vals: pv }, dt, 0.0, 0.0, "permute");
        let ta = t.transpose_all().unwrap();
        let rs: Vec<usize> = shape.iter().rev().cloned().collect();
        let tv = indices(&rs).iter().map(|ix| m.at(&ix.iter().rev().cloned().collect::<Vec<_>>())).collect();
        close(&ta, &Want { shape: rs, vals: tv }, dt, 0.0, 0.0, "transpose_all");
        // expand_dims / squeeze_all
        let ax = g.below(shape.len() + 1) as isize;
        let e = t.expand_dims(ax).unwrap();
        let mut es = shape.clone();
        es.insert(ax as usize, 1);
        close(&e, &Want { shape: es, vals: vals.clone() }, dt, 0.0, 0.0, "expand_dims");
        let sq: Vec<usize> = shape.iter().cloned().filter(|&d| d != 1).collect();
        close(&t.squeeze_all().unwrap(), &Want { shape: sq, vals: vals.clone() }, dt, 0.0, 0.0, "squeeze_all");
        if shape.is_empty() {
            continue;
        }
        // concat / stack along a random axis
        let ax = g.below(shape.len());
        let mut s2 = shape.clone();
        s2[ax] = g.dim();
        let (u, mu) = g.view(&s2, dt, Vals::Normal);
        let c = concat(&[&t, &u], ax as isize).unwrap();
        let mut cs = shape.clone();
        cs[ax] += s2[ax];
        let cv = indices(&cs)
            .iter()
            .map(|ix| {
                if ix[ax] < shape[ax] {
                    m.at(ix)
                } else {
                    let mut j = ix.clone();
                    j[ax] -= shape[ax];
                    mu.at(&j)
                }
            })
            .collect();
        close(&c, &Want { shape: cs, vals: cv }, dt, 0.0, 0.0, "concat");
        let (w, mw) = g.view(&shape, dt, Vals::Normal);
        let sax = g.below(shape.len() + 1);
        let st = stack(&[&t, &w], sax as isize).unwrap();
        let mut ss = shape.clone();
        ss.insert(sax, 2);
        let sv = indices(&ss)
            .iter()
            .map(|ix| {
                let mut j = ix.clone();
                let which = j.remove(sax);
                if which == 0 { m.at(&j) } else { mw.at(&j) }
            })
            .collect();
        close(&st, &Want { shape: ss, vals: sv }, dt, 0.0, 0.0, "stack");
        // take along an axis (with negative and repeated indices)
        let tax = g.below(shape.len());
        if shape[tax] > 0 {
            let ni = g.below(5);
            let raw: Vec<i64> = (0..ni).map(|_| g.below(2 * shape[tax]) as i64 - shape[tax] as i64).collect();
            let it = Tensor::from_vec(raw.clone(), &[ni]).unwrap();
            let got = t.take(&it, tax as isize).unwrap();
            let mut ts = shape.clone();
            ts[tax] = ni;
            let tv = indices(&ts)
                .iter()
                .map(|ix| {
                    let mut j = ix.clone();
                    let r = raw[ix[tax]];
                    j[tax] = if r < 0 { (r + shape[tax] as i64) as usize } else { r as usize };
                    m.at(&j)
                })
                .collect();
            close(&got, &Want { shape: ts, vals: tv }, dt, 0.0, 0.0, "take");
            let bad = Tensor::from_vec(vec![shape[tax] as i64], &[1]).unwrap();
            assert_eq!(t.take(&bad, tax as isize).unwrap_err().diag_code(), "R205");
        }
        // boolean mask over the leading k axes
        let k = 1 + g.below(shape.len());
        let mshape = shape[..k].to_vec();
        let mvals: Vec<bool> = (0..numel(&mshape)).map(|_| g.chance(0.5)).collect();
        let mask = Tensor::from_vec(mvals.clone(), &mshape).unwrap();
        let got = t.masked_select(&mask).unwrap();
        let rest: Vec<usize> = shape[k..].to_vec();
        let mut want = Vec::new();
        let mut count = 0;
        for (p, ix) in indices(&mshape).iter().enumerate() {
            if mvals[p] {
                count += 1;
                for r in indices(&rest) {
                    let mut full = ix.clone();
                    full.extend(r);
                    want.push(m.at(&full));
                }
            }
        }
        let mut ms = vec![count];
        ms.extend(rest);
        close(&got, &Want { shape: ms, vals: want }, dt, 0.0, 0.0, "masked_select");
    }
}

fn random_index(g: &mut Gen, shape: &[usize]) -> Vec<Idx> {
    let mut idx = Vec::new();
    let mut used_ellipsis = false;
    let mut ax = 0;
    while ax < shape.len() {
        let d = shape[ax] as isize;
        match g.below(7) {
            0 if d > 0 => {
                idx.push(Idx::At(g.below(2 * d as usize) as isize - d));
                ax += 1;
            }
            1 => idx.push(Idx::NewAxis),
            2 if !used_ellipsis => {
                used_ellipsis = true;
                idx.push(Idx::Ellipsis);
                ax = shape.len(); // consumes the rest (trailing entries below would be fine too)
            }
            3 => {
                idx.push(Idx::All);
                ax += 1;
            }
            _ => {
                let step = g.pick(&[1isize, 1, 2, 3, -1, -2]);
                let r = |g: &mut Gen| -> Option<isize> { if g.chance(0.3) { None } else { Some(g.below(2 * d as usize + 3) as isize - d - 1) } };
                idx.push(Idx::Range { start: r(g), end: r(g), step });
                ax += 1;
            }
        }
    }
    idx
}

/// Python list-slicing reference for one axis.
fn py_range(d: usize, start: Option<isize>, end: Option<isize>, step: isize) -> Vec<usize> {
    let d = d as isize;
    let norm = |v: isize| if v < 0 { v + d } else { v };
    let mut out = vec![];
    if step > 0 {
        let s = start.map(norm).unwrap_or(0).clamp(0, d);
        let e = end.map(norm).unwrap_or(d).clamp(0, d);
        let mut i = s;
        while i < e {
            out.push(i as usize);
            i += step;
        }
    } else {
        let s = start.map(norm).unwrap_or(d - 1).clamp(-1, d - 1);
        let e = end.map(norm).unwrap_or(-1).clamp(-1, d - 1);
        let mut i = s;
        while i > e {
            out.push(i as usize);
            i += step;
        }
    }
    out
}

fn prop_indexing_and_cow(g: &mut Gen, cases: usize) {
    for _ in 0..cases {
        let dt = g.pick(&ALL);
        let shape = g.shape(4, 500);
        let (t, m) = g.view(&shape, dt, Vals::Normal);
        let idx = random_index(g, &shape);
        let got = t.slice(&idx).unwrap();
        // Reference: per entry, the list of source positions (or None = new axis).
        let mut axes: Vec<Option<Vec<usize>>> = Vec::new(); // output axes
        let mut fixed: Vec<(usize, usize)> = Vec::new(); // (axis, position)
        let mut map: Vec<Option<usize>> = Vec::new(); // output axis -> source axis
        let mut ax = 0;
        let consuming = idx.iter().filter(|i| !matches!(i, Idx::NewAxis | Idx::Ellipsis)).count();
        for &ix in &idx {
            match ix {
                Idx::NewAxis => {
                    axes.push(None);
                    map.push(None);
                }
                Idx::Ellipsis => {
                    for _ in 0..shape.len() - consuming {
                        axes.push(Some((0..shape[ax]).collect()));
                        map.push(Some(ax));
                        ax += 1;
                    }
                }
                Idx::At(i) => {
                    let d = shape[ax] as isize;
                    fixed.push((ax, if i < 0 { (i + d) as usize } else { i as usize }));
                    ax += 1;
                }
                Idx::All => {
                    axes.push(Some((0..shape[ax]).collect()));
                    map.push(Some(ax));
                    ax += 1;
                }
                Idx::Range { start, end, step } => {
                    axes.push(Some(py_range(shape[ax], start, end, step)));
                    map.push(Some(ax));
                    ax += 1;
                }
            }
        }
        while ax < shape.len() {
            axes.push(Some((0..shape[ax]).collect()));
            map.push(Some(ax));
            ax += 1;
        }
        let oshape: Vec<usize> = axes.iter().map(|a| a.as_ref().map(|v| v.len()).unwrap_or(1)).collect();
        let vals = indices(&oshape)
            .iter()
            .map(|oix| {
                let mut src = vec![0; shape.len()];
                for &(a, p) in &fixed {
                    src[a] = p;
                }
                for (o, s) in map.iter().enumerate() {
                    if let Some(s) = s {
                        src[*s] = axes[o].as_ref().unwrap()[oix[o]];
                    }
                }
                m.at(&src)
            })
            .collect();
        close(&got, &Want { shape: oshape.clone(), vals }, dt, 0.0, 0.0, &format!("slice {idx:?} of {shape:?}"));
        assert!(got.shares_storage(&t), "basic indexing is a view");

        // Copy-on-write: assigning through a copy never changes the original.
        if numel(&shape) > 0 && dt != DType::Bool {
            let before = t.to_f64_vec();
            let mut c = t.clone();
            let ix: Vec<usize> = shape.iter().map(|&d| g.below(d)).collect();
            c.set(&ix, 42.0).unwrap();
            assert_eq!(t.to_f64_vec(), before, "set on a copy changed the original");
            assert_eq!(c.get(&ix).unwrap(), 42.0);
            let mut c2 = t.clone();
            let region = c2.slice(&idx).unwrap();
            let src = Tensor::full_dtype(&[], 7.0, dt);
            c2.assign(&idx, &src).unwrap();
            assert_eq!(t.to_f64_vec(), before, "assign on a copy changed the original");
            let after = c2.slice(&idx).unwrap().to_f64_vec();
            assert!(after.iter().all(|&v| v == 7.0) && after.len() == region.numel());
        }
    }
    // A unique tensor is written in place (no copy).
    let mut x = Tensor::zeros(&[1000]);
    let p = x.desc().data;
    x.set(&[3], 1.0).unwrap();
    assert_eq!(x.desc().data, p);
    assert!(x.is_unique());
    // Overlapping self-assignment reads the old values.
    let mut y = Tensor::arange(0.0, 5.0, 1.0).unwrap();
    let shifted = y.slice(&[Idx::to(4)]).unwrap();
    y.assign(&[Idx::from(1)], &shifted).unwrap();
    assert_eq!(y.to_vec::<f32>().unwrap(), vec![0.0, 0.0, 1.0, 2.0, 3.0]);
}

fn prop_rearrange(g: &mut Gen, cases: usize) {
    for _ in 0..cases {
        let dt = g.pick(&ALL);
        let (a, b, c) = (g.pick(&[1, 2, 3]), g.pick(&[1, 2, 4]), g.pick(&[0, 1, 3]));
        let (t, m) = g.view(&[a, b, c], dt, Vals::Normal);
        // "x y z -> z (x y)"
        let r = t.rearrange("x y z -> z (x y)", &[]).unwrap();
        let vals = indices(&[c, a * b]).iter().map(|ix| m.at(&[ix[1] / b, ix[1] % b, ix[0]])).collect();
        close(&r, &Want { shape: vec![c, a * b], vals }, dt, 0.0, 0.0, "rearrange merge");
        // split then merge: "(x y) z -> y (z x)" with x given
        let mf = Tensor::from_f64s(&m.values(), &[a * b, c], dt).unwrap();
        let r = mf.rearrange("(x y) z -> y (z x)", &[("x", a)]).unwrap();
        let vals = indices(&[b, c * a]).iter().map(|ix| m.at(&[ix[1] % a, ix[0], ix[1] / a])).collect();
        close(&r, &Want { shape: vec![b, c * a], vals }, dt, 0.0, 0.0, "rearrange split");
    }
    let t = Tensor::zeros(&[2, 3]);
    for (bad, code) in [
        ("a b -> a", "X409"),
        ("a b c -> a b c", "X409"),
        ("a a -> a a", "X409"),
        ("a b -> a (b", "X409"),
        ("(a b) c -> a b c", "X409"),
        ("a b -> b a c", "X409"),
    ] {
        assert_eq!(t.rearrange(bad, &[]).unwrap_err().diag_code(), code, "{bad}");
    }
    assert_eq!(t.rearrange("(a b) c -> a b c", &[("a", 4)]).unwrap_err().diag_code(), "X408");
    assert_eq!(t.rearrange("a b -> (b a)", &[]).unwrap().shape(), &[6]);
    assert_eq!(t.rearrange("a b -> a () b", &[]).unwrap().shape(), &[2, 1, 3]);
}

fn prop_constructors(g: &mut Gen) {
    let l = Tensor::linspace(0.0, 1.0, 5, DType::F64).unwrap();
    assert_eq!(l.to_vec::<f64>().unwrap(), vec![0.0, 0.25, 0.5, 0.75, 1.0]);
    assert_eq!(Tensor::linspace(2.0, 3.0, 1, DType::F32).unwrap().to_vec::<f32>().unwrap(), vec![2.0]);
    assert_eq!(Tensor::linspace(2.0, 3.0, 0, DType::F32).unwrap().numel(), 0);
    let e = Tensor::eye(2, Some(3), DType::I64);
    assert_eq!(e.to_vec::<i64>().unwrap(), vec![1, 0, 0, 0, 1, 0]);
    let mut r = Rng::new(g.below(1000) as u64);
    let ri = Tensor::randint_with(-3, 4, &[1000], &mut r).unwrap();
    let v = ri.to_vec::<i64>().unwrap();
    assert!(v.iter().all(|&x| (-3..4).contains(&x)) && v.contains(&-3) && v.contains(&3));
    assert!(Tensor::randint(5, 5, &[1]).is_err());
    assert_eq!(Tensor::zeros(&[3, 2]).len().unwrap(), 3);
    assert!(Tensor::scalar(1.0).len().is_err());
}

fn prop_large(g: &mut Gen) {
    // Sizes above the parallel threshold, odd tails, strided operands.
    let n = 300_007;
    for dt in [DType::F32, DType::F64, DType::I64] {
        let (a, ma) = g.view(&[n], dt, Vals::Normal);
        let (b, mb) = g.view(&[n], dt, Vals::Normal);
        let got = a.add(&b).unwrap().mul(&a).unwrap();
        let vals = ma.values().iter().zip(mb.values()).map(|(&x, y)| round_to(round_to(x + y, dt) * x, dt)).collect();
        close(&got, &Want { shape: vec![n], vals }, dt, tol(dt).0, tol(dt).1, "large add*mul");
        let s = a.sum().unwrap().item().unwrap();
        let want: f64 = ma.values().iter().sum();
        let abs: f64 = ma.values().iter().map(|v| v.abs()).sum();
        assert!((s - want).abs() <= 2e-6 * abs + 1e-6, "large sum {dt}: {s} vs {want}");
    }
    // Bias broadcast over a big matrix with a transposed operand.
    let (x, mx) = g.view(&[513, 700], DType::F32, Vals::Normal);
    let (bias, mbias) = g.view(&[700], DType::F32, Vals::Normal);
    let got = x.add(&bias).unwrap().relu().unwrap();
    let vals = indices(&[513, 700]).iter().map(|ix| round_to((mx.at(ix) + mbias.at(&[ix[1]])) as f32 as f64, DType::F32).max(0.0)).collect();
    close(&got, &Want { shape: vec![513, 700], vals }, DType::F32, 0.0, 0.0, "large bias relu");
    for ax in [0isize, 1] {
        let s = x.sum_axis(ax, false).unwrap();
        let want = reduce_ref(&mx, Some(ax as usize), false, &|v| v.iter().sum::<f64>());
        close(&s, &want, DType::F32, 1e-5, 1e-4, "large sum axis");
    }
    let sm = x.softmax(-1).unwrap();
    let rows = sm.sum_axis(-1, false).unwrap().to_f64_vec();
    assert!(rows.iter().all(|r| (r - 1.0).abs() < 1e-5));
    // Tiled copy of transposed views (odd sizes, reversed columns, 3-D).
    for dt in [DType::F32, DType::I64, DType::Bool] {
        let data: Vec<f64> = (0..2 * 77 * 45).map(|i| (i % 251) as f64).collect();
        let base = Tensor::from_f64s(&data, &[2, 77, 45], dt).unwrap();
        let mb = Model::contiguous(data, &[2, 77, 45]);
        for rev in [false, true] {
            let mut v = base.permute(&[0, 2, 1]).unwrap(); // (2, 45, 77), strides (.., 1, 45)
            let mut m = mb.clone();
            m.shape = vec![2, 45, 77];
            m.strides = vec![mb.strides[0], 1, 45];
            if rev {
                v = v.slice(&[Idx::All, Idx::All, Idx::step(-1)]).unwrap();
                m.offset += 76 * 45;
                m.strides[2] = -45;
            }
            let got = v.contiguous();
            assert!(got.is_contiguous());
            let want: Vec<f64> = m.values().iter().map(|&x| round_to(x, dt)).collect();
            close(&got, &Want { shape: vec![2, 45, 77], vals: want }, dt, 0.0, 0.0, "tiled transpose copy");
            let sum = v.cast(DType::F64).unwrap().add(&v.cast(DType::F64).unwrap()).unwrap();
            let vals = m.values().iter().map(|x| 2.0 * round_to(*x, dt)).collect();
            close(&sum, &Want { shape: vec![2, 45, 77], vals }, DType::F64, 0.0, 0.0, "add on transposed views");
        }
    }
    // Determinism: the same sum on 1 thread and on N threads is bit-identical.
    let (big, _) = g.view(&[1 << 20], DType::F32, Vals::Normal);
    let wide = big.reshape(&[1024, 1024]).unwrap();
    set_num_threads(1);
    let s1 = big.sum().unwrap().item().unwrap();
    let c1 = wide.sum_axis(0, false).unwrap().to_vec::<f32>().unwrap();
    set_num_threads(usize::MAX);
    let sn = big.sum().unwrap().item().unwrap();
    let cn = wide.sum_axis(0, false).unwrap().to_vec::<f32>().unwrap();
    assert_eq!(s1.to_bits(), sn.to_bits(), "sum depends on the thread count");
    assert_eq!(c1, cn, "sum over axis 0 depends on the thread count");
}

fn run_all(seed: u64) {
    let cases = std::env::var("PTL_PROP_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let extra: u64 = std::env::var("PTL_PROP_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut g = Gen { rng: Rng::new(seed.wrapping_add(extra.wrapping_mul(7919))) };
    prop_constructors(&mut g);
    prop_binary(&mut g, cases);
    prop_compare_where_cast(&mut g, cases);
    prop_unary(&mut g, cases);
    prop_reductions(&mut g, cases * 2);
    prop_softmax_ml(&mut g, cases);
    prop_matmul(&mut g, cases);
    prop_shape_ops(&mut g, cases);
    prop_indexing_and_cow(&mut g, cases * 2);
    prop_rearrange(&mut g, cases / 4 + 1);
    prop_large(&mut g);
}

/// One test so the kernel-set / thread switches never race another test.
#[test]
fn every_op_matches_the_scalar_reference() {
    let sets: Vec<KernelSet> = [KernelSet::Avx2Fma, KernelSet::Baseline].into_iter().filter(|s| s.supported()).collect();
    for (i, &set) in sets.iter().enumerate() {
        assert!(set_kernel_set(set));
        // Default threads, then 1 thread, then "parallel for everything" to
        // push small tensors through the chunked parallel paths too.
        set_num_threads(usize::MAX);
        run_all(1000 + i as u64);
        set_num_threads(1);
        run_all(2000 + i as u64);
        set_num_threads(usize::MAX);
        set_par_min_elems(64);
        run_all(3000 + i as u64);
        set_par_min_elems(ptl_tensor::pool::DEFAULT_PAR_MIN_ELEMS);
    }
}
