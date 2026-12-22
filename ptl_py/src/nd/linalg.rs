//! Matrix products and the linear-algebra routines behind `numpy.linalg`.
use super::*;

const MM: &str = "with gufunc signature (n?,k),(k,m?)->(n?,m?)";

/// OpenBLAS `ddot`'s summation order.
fn ddot(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let n1 = n & !15;
    let mut acc = [0.0f64; 16];
    let mut i = 0;
    while i < n1 { for j in 0..16 { acc[j] = a[i + j].mul_add(b[i + j], acc[j]) } i += 16 }
    let mut s = 0.0;
    if n1 > 0 {
        let r: [[f64; 2]; 8] = std::array::from_fn(|k| [acc[2 * k], acc[2 * k + 1]]);
        let add = |x: [f64; 2], y: [f64; 2]| [x[0] + y[0], x[1] + y[1]];
        let v = add(add(add(r[0], r[1]), add(r[2], r[3])), add(add(r[4], r[5]), add(r[6], r[7])));
        s = v[0] + v[1];
    }
    for i in n1..n { s += a[i] * b[i] }
    s
}
/// OpenBLAS `dgemv` for a row-major `rows`×`m` matrix times a vector.
fn gemv(a: &[f64], x: &[f64], rows: usize) -> Vec<f64> {
    let m = x.len();
    if rows == 1 { return vec![ddot(a, x)] }
    let n1 = m & !3;
    let tail = |a: &[f64], mut s: f64| {
        match m - n1 {
            1 => s = a[n1].mul_add(x[n1], s),
            2 => s += a[n1].mul_add(x[n1], a[n1 + 1] * x[n1 + 1]),
            3 => { let t = a[n1].mul_add(x[n1], a[n1 + 1] * x[n1 + 1]); s += a[n1 + 2].mul_add(x[n1 + 2], t) }
            _ => {}
        }
        s
    };
    let main = rows & !3;
    (0..rows).map(|i| {
        let row = &a[i * m..(i + 1) * m];
        let mut acc = [0.0f64; 4];
        let s = if i < main {
            for j in 0..n1 { acc[j % 4] = row[j].mul_add(x[j], acc[j % 4]) }
            (acc[0] + acc[2]) + (acc[1] + acc[3])
        } else if rows & 2 != 0 && i < main + 2 {
            for j in 0..n1 { acc[j % 2] += row[j] * x[j] }
            acc[0] + acc[1]
        } else {
            for j in 0..n1 { acc[j % 4] += row[j] * x[j] }
            (acc[0] + acc[2]) + (acc[1] + acc[3])
        };
        tail(row, s)
    }).collect()
}
/// OpenBLAS's `dgemv_n` (Haswell): `y[i] += sum_k at(i, k) * x[k]`, in the kernel's order of additions.
/// `compact` says that the matrix is packed (its leading dimension is under 4), which the kernel unrolls.
fn gemv_n(y: &mut [f64], at: impl Fn(usize, usize) -> f64, x: &[f64], compact: bool) {
    let cols = x.len();
    let main = y.len() & !3;
    for (i, v) in y.iter_mut().enumerate() {
        if i >= main {
            let mut t = 0.0;
            let mut k = 0;
            if compact { while k + 4 <= cols { t += at(i, k) * x[k] + at(i, k + 1) * x[k + 1]; t += at(i, k + 2) * x[k + 2] + at(i, k + 3) * x[k + 3]; k += 4 } }
            for k in k..cols { t += at(i, k) * x[k] }
            *v += t;
            continue;
        }
        let mut k = 0;
        while k + 4 <= cols {
            *v += at(i, k + 2).mul_add(x[k + 2], at(i, k) * x[k]) + at(i, k + 3).mul_add(x[k + 3], at(i, k + 1) * x[k + 1]);
            k += 4;
        }
        if cols - k >= 2 { *v += at(i, k) * x[k] + at(i, k + 1) * x[k + 1]; k += 2 }
        if k < cols { *v += at(i, k) * x[k] }
    }
}
/// A vector times a row-major `k`×`m` matrix.
fn gevm(x: &[f64], b: &[f64], m: usize) -> Vec<f64> {
    if m == 1 { return vec![ddot(x, b)] }
    let mut y = vec![0.0; m];
    gemv_n(&mut y, |j, i| b[i * m + j], x, m < 4);
    y
}
/// `n`×`k` times `k`×`m`, both row-major.
fn mm_f64(a: &[f64], b: &[f64], n: usize, k: usize, m: usize) -> Vec<f64> {
    if k == 0 { return vec![0.0; n * m] }
    if n == 1 && m == 1 { return vec![ddot(a, b)] }
    if m == 1 { return gemv(a, b, n) }
    if n == 1 { return gevm(a, b, m) }
    if packed(n, k, m) { let mut out = vec![0.0; n * m]; ptl_tensor::gemm::gemm_slices(n, m, k, a, b, &mut out); return out }
    mm_plain(a, b, n, k, m)
}
/// The SIMD kernel sums each element in the same order with the same fused steps, so it gives
/// the same bits; tiny products and processors without FMA use the plain loop.
fn packed(n: usize, k: usize, m: usize) -> bool { n * k * m >= 64 && ptl_tensor::has_avx2_fma() }
fn mm_plain(a: &[f64], b: &[f64], n: usize, k: usize, m: usize) -> Vec<f64> {
    let mut out = vec![0.0; n * m];
    for (i, row) in out.chunks_mut(m).enumerate() {
        for (x, y) in row.iter_mut().zip(&b[..m]) { *x = a[i * k] * y }
        for l in 1..k {
            let v = a[i * k + l];
            for (x, y) in row.iter_mut().zip(&b[l * m..(l + 1) * m]) { *x = v.mul_add(*y, *x) }
        }
    }
    out
}

/// Products of the matrix stacks `a` (…,n,k) and `b` (…,k,m), already laid out contiguously as `count` matrices.
fn product(vm: &mut Vm, dt: Dt, a: &Data, b: &Data, count: usize, n: usize, k: usize, m: usize) -> R<Data> {
    let total = checked_size(vm, &[count, n, m])?;
    budget(vm, dt, total)?;
    let work = (count as u64).saturating_mul(n as u64).saturating_mul(m as u64).saturating_mul(k as u64);
    vm.tick(work / 8 + 1)?;
    Ok(match (a, b) {
        (Data::F64(x), Data::F64(y)) => Data::F64((0..count).flat_map(|c| mm_f64(&x[c * n * k..(c + 1) * n * k], &y[c * k * m..(c + 1) * k * m], n, k, m)).collect()),
        (Data::F32(x), Data::F32(y)) => {
            let mut o = vec![0.0f32; total];
            if n > 1 && m > 1 && packed(n, k, m) {
                for c in 0..count { ptl_tensor::gemm::gemm_slices(n, m, k, &x[c * n * k..(c + 1) * n * k], &y[c * k * m..(c + 1) * k * m], &mut o[c * n * m..(c + 1) * n * m]) }
                return Ok(Data::F32(o));
            }
            for c in 0..count { for i in 0..n { for j in 0..m {
                let mut s = 0.0f32;
                for l in 0..k { s = x[c * n * k + i * k + l].mul_add(y[c * k * m + l * m + j], s) }
                o[c * n * m + i * m + j] = s;
            } } }
            Data::F32(o)
        }
        _ => {
            macro_rules! go {
                ($x:ident, $y:ident, $zero:expr, $add:expr, $mul:expr) => {{
                    let mut o = vec![$zero; total];
                    for c in 0..count { for i in 0..n { for l in 0..k {
                        let v = $x[c * n * k + i * k + l];
                        for j in 0..m { let t = c * n * m + i * m + j; o[t] = $add(o[t], $mul(v, $y[c * k * m + l * m + j])); }
                    } } }
                    o
                }};
            }
            macro_rules! int { ($x:ident, $y:ident, $v:ident) => { Data::$v(go!($x, $y, 0, |a: _, b: _| wrap_add(a, b), |a: _, b: _| wrap_mul(a, b))) } }
            match (a, b) {
                (Data::I64(x), Data::I64(y)) => int!(x, y, I64), (Data::I32(x), Data::I32(y)) => int!(x, y, I32), (Data::I16(x), Data::I16(y)) => int!(x, y, I16), (Data::I8(x), Data::I8(y)) => int!(x, y, I8),
                (Data::U64(x), Data::U64(y)) => int!(x, y, U64), (Data::U32(x), Data::U32(y)) => int!(x, y, U32), (Data::U16(x), Data::U16(y)) => int!(x, y, U16), (Data::U8(x), Data::U8(y)) => int!(x, y, U8),
                (Data::Bool(x), Data::Bool(y)) => Data::Bool(go!(x, y, false, |a, b| a || b, |a, b| a && b)),
                (Data::C128(x), Data::C128(y)) => Data::C128(go!(x, y, (0.0, 0.0), |a: C, b: C| (a.0 + b.0, a.1 + b.1), ufunc::cmul)),
                (Data::Obj(x), Data::Obj(y)) => {
                    let mut o = Vec::with_capacity(total);
                    for c in 0..count { for i in 0..n { for j in 0..m {
                        let mut s: Option<Val> = None;
                        for l in 0..k {
                            vm.tick(1)?;
                            let p = vm.binop(BinOp::Mul, &x[c * n * k + i * k + l], &y[c * k * m + l * m + j], false)?;
                            s = Some(match s { None => p, Some(q) => vm.binop(BinOp::Add, &q, &p, false)? });
                        }
                        o.push(s.unwrap_or(Val::Int(0)));
                    } } }
                    Data::Obj(o)
                }
                _ => return raise_np(vm, "_UFuncNoLoopError", "ufunc 'matmul' did not contain a loop with signature matching types None"),
            }
        }
    })
}
trait Wrap: Copy { fn wa(self, o: Self) -> Self; fn wm(self, o: Self) -> Self; }
macro_rules! wrap { ($($t:ty),*) => { $(impl Wrap for $t { #[inline] fn wa(self, o: $t) -> $t { self.wrapping_add(o) } #[inline] fn wm(self, o: $t) -> $t { self.wrapping_mul(o) } })* } }
wrap!(i8, i16, i32, i64, u8, u16, u32, u64);
#[inline] fn wrap_add<T: Wrap>(a: T, b: T) -> T { a.wa(b) }
#[inline] fn wrap_mul<T: Wrap>(a: T, b: T) -> T { a.wm(b) }

fn converted(vm: &mut Vm, a: &Nd, to: Dt) -> R<Data> { if to == Dt::Obj && a.dt != Dt::Obj { let d = a.data(vm)?; Ok(Data::Obj(elements(vm, &d)?)) } else { a.converted(vm, to) } }

/// `a @ b`.
pub fn matmul(vm: &mut Vm, a: &Nd, b: &Nd) -> R<Nd> {
    for (i, x) in [a, b].iter().enumerate() {
        if x.ndim() == 0 { return vm.value_err(format!("matmul: Input operand {i} does not have enough dimensions (has 0, gufunc core {MM} requires 1)")) }
    }
    let (va, vb) = (a.ndim() == 1, b.ndim() == 1);
    let ash = if va { vec![1, a.shape[0]] } else { a.shape.clone() };
    let bsh = if vb { vec![b.shape[0], 1] } else { b.shape.clone() };
    let (n, k) = (ash[ash.len() - 2], ash[ash.len() - 1]);
    let (k2, m) = (bsh[bsh.len() - 2], bsh[bsh.len() - 1]);
    if k != k2 { return vm.value_err(format!("matmul: Input operand 1 has a mismatch in its core dimension 0, {MM} (size {k2} is different from {k})")) }
    let dt = promote(a.dt, b.dt);
    let outer = ufunc::broadcast_shapes(vm, &[&ash[..ash.len() - 2], &bsh[..bsh.len() - 2]])?;
    let count = checked_size(vm, &outer)?;
    let stack = |vm: &mut Vm, x: &Nd, sh: &[usize], vector: bool, rows: usize, cols: usize| -> R<Data> {
        let x = if vector { let st = if sh[0] == 1 { vec![0, x.strides[0]] } else { vec![x.strides[0], 0] }; x.view_of(sh.to_vec(), st, x.offset) } else { x.clone() };
        let mut to = outer.clone();
        to.extend([rows, cols]);
        let total = checked_size(vm, &to)?;
        budget(vm, dt, total)?;
        converted(vm, &ufunc::broadcast_view(&x, &to), dt)
    };
    let x = stack(vm, a, &ash, va, n, k)?;
    let y = stack(vm, b, &bsh, vb, k, m)?;
    let data = product(vm, dt, &x, &y, count, n, k, m)?;
    let mut shape = outer;
    if !va { shape.push(n) }
    if !vb { shape.push(m) }
    Ok(Nd::new(dt, shape, data))
}
pub fn matmul_vals(vm: &mut Vm, a: &Val, b: &Val) -> R<Val> {
    let x = from_val(vm, a, None)?;
    let y = from_val(vm, b, None)?;
    matmul(vm, &x, &y)?.ret(vm)
}
/// `np.dot`.
pub fn dot(vm: &mut Vm, a: &Nd, b: &Nd) -> R<Nd> {
    if a.ndim() == 0 || b.ndim() == 0 { return ufunc::binary(vm, ufunc::Bin::Mul, ufunc::Opnd::Arr(a.clone()), ufunc::Opnd::Arr(b.clone())) }
    let bk = if b.ndim() == 1 { 0 } else { b.ndim() - 2 };
    let k = a.shape[a.ndim() - 1];
    if k != b.shape[bk] { return vm.value_err(format!("shapes {} and {} not aligned: {k} (dim {}) != {} (dim {bk})", shape_text(&a.shape), shape_text(&b.shape), a.ndim() - 1, b.shape[bk])) }
    let dt = promote(a.dt, b.dt);
    let n: usize = a.shape[..a.ndim() - 1].iter().product();
    let m = if b.ndim() == 1 { 1 } else { b.shape[b.ndim() - 1] };
    let pre: usize = b.shape[..bk].iter().product();
    // `b` with the contracted axis first: (k, pre * m)
    let mut perm = vec![bk];
    perm.extend((0..b.ndim()).filter(|&d| d != bk));
    let bv = b.view_of(perm.iter().map(|&d| b.shape[d]).collect(), perm.iter().map(|&d| b.strides[d]).collect(), b.offset);
    let cols = checked_size(vm, &[pre, m])?;
    budget(vm, dt, a.size().saturating_add(b.size()))?;
    let x = converted(vm, a, dt)?;
    let y = converted(vm, &bv, dt)?;
    let data = product(vm, dt, &x, &y, 1, n, k, cols)?;
    let mut shape = a.shape[..a.ndim() - 1].to_vec();
    shape.extend(&b.shape[..bk]);
    if b.ndim() > 1 { shape.push(m) }
    Ok(Nd::new(dt, shape, data))
}

// ------------------------------------------------------------------------------- decompositions

/// A stack of matrices as f64.
pub struct Stack { pub data: Vec<f64>, pub lead: Vec<usize>, pub count: usize, pub r: usize, pub c: usize, pub dt: Dt }
pub fn stack(vm: &mut Vm, a: &Nd, square: bool) -> R<Stack> {
    if a.ndim() < 2 { return raise_np(vm, "LinAlgError", &format!("{}-dimensional array given. Array must be at least two-dimensional", a.ndim())) }
    let (r, c) = (a.shape[a.ndim() - 2], a.shape[a.ndim() - 1]);
    if square && r != c { return raise_np(vm, "LinAlgError", "Last 2 dimensions of the array must be square") }
    let dt = match a.dt { Dt::F32 => Dt::F32, Dt::C128 => return vm.type_err("complex matrices are not supported in numpy.linalg here"), Dt::Obj | Dt::Str(_) => return vm.type_err(format!("array type {} is unsupported in linalg", a.dt.name())), _ => Dt::F64 };
    budget(vm, Dt::F64, a.size())?;
    let lead = a.shape[..a.ndim() - 2].to_vec();
    let count = checked_size(vm, &lead)?;
    // cubic work, charged up front
    let k = r.max(c) as u64;
    vm.tick((count as u64).saturating_mul(k).saturating_mul(k).saturating_mul(r.min(c) as u64) / 4 + 1)?;
    Ok(Stack { data: a.f(vm)?, lead, count, r, c, dt })
}
impl Stack {
    pub fn matrix(&self, i: usize) -> &[f64] { &self.data[i * self.r * self.c..(i + 1) * self.r * self.c] }
    /// An array of shape `lead + tail` holding `data`.
    pub fn out(&self, tail: &[usize], data: Vec<f64>) -> Nd {
        let mut shape = self.lead.clone();
        shape.extend(tail);
        if self.dt == Dt::F32 { Nd::new(Dt::F32, shape, Data::F32(data.into_iter().map(|x| x as f32).collect())) } else { Nd::new(Dt::F64, shape, Data::F64(data)) }
    }
}
/// OpenBLAS's `ddot` with a stride: two partial sums, four elements at a time.
fn ddot_strided(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let (mut s, mut t) = (0.0, 0.0);
    let mut i = 0;
    while i + 4 <= n {
        s += a[i] * b[i] + a[i + 2] * b[i + 2];
        t += a[i + 1] * b[i + 1] + a[i + 3] * b[i + 3];
        i += 4;
    }
    while i < n { s += a[i] * b[i]; i += 1 }
    s + t
}
/// Left-looking LU with partial pivoting, as OpenBLAS `getf2` does it. Returns the pivots and whether one was zero.
fn lu(a: &mut [f64], n: usize) -> (Vec<usize>, bool) {
    let mut piv = vec![0; n];
    let mut singular = false;
    let mut col = vec![0.0; n];
    for j in 0..n {
        for i in 0..n { col[i] = a[i * n + j] }
        for i in 0..j { col.swap(i, piv[i]) }
        for i in 1..j { let s = ddot_strided(&a[i * n..i * n + i], &col[..i]); col[i] -= s }
        if j > 0 {
            let x: Vec<f64> = col[..j].iter().map(|v| -v).collect();
            gemv_n(&mut col[j..], |i, k| a[(j + i) * n + k], &x, false);
        }
        let mut p = j;
        for i in j + 1..n { if col[i].abs() > col[p].abs() { p = i } }
        piv[j] = p;
        for i in 0..n { a[i * n + j] = col[i] }
        let t = col[p];
        if t != 0.0 {
            if p != j { for k in 0..=j { a.swap(j * n + k, p * n + k) } }
            if t.abs() >= f64::MIN_POSITIVE { let r = 1.0 / t; for i in j + 1..n { a[i * n + j] *= r } } else { for i in j + 1..n { a[i * n + j] /= t } }
        } else { singular = true }
    }
    (piv, singular)
}
/// Solve `LU x = P b` in place for the `m` right-hand sides of the row-major `b`.
fn lu_solve(a: &[f64], piv: &[usize], n: usize, b: &mut [f64], m: usize) {
    for i in 0..n { if piv[i] != i { for j in 0..m { b.swap(i * m + j, piv[i] * m + j) } } }
    if m == 1 {
        // `dtrsv`: the leading multiple of 16 elements of each update is fused
        let axpy = |y: &mut [f64], alpha: f64, at: &dyn Fn(usize) -> f64| {
            let fused = y.len() & !15;
            for (i, v) in y.iter_mut().enumerate() { if i < fused { *v = alpha.mul_add(at(i), *v) } else { *v += alpha * at(i) } }
        };
        for i in 0..n { let x = -b[i]; axpy(&mut b[i + 1..n], x, &|k| a[(i + 1 + k) * n + i]) }
        for i in (0..n).rev() { b[i] /= a[i * n + i]; let x = -b[i]; axpy(&mut b[..i], x, &|k| a[k * n + i]) }
        return;
    }
    // `dtrsm`: blocks of four rows, first updated by the rows already solved, then solved among themselves
    let update = |b: &mut [f64], rows: std::ops::Range<usize>, done: std::ops::Range<usize>| {
        for i in rows {
            for j in 0..m {
                let mut t = 0.0;
                for k in done.clone() { t = a[i * n + k].mul_add(b[k * m + j], t) }
                b[i * m + j] -= t;
            }
        }
    };
    let mut blocks = vec![];
    let mut at = 0;
    while at + 4 <= n { blocks.push((at, 4)); at += 4 }
    for s in [2, 1] { if n & s != 0 { blocks.push((at, s)); at += s } }
    for &(at, s) in &blocks {
        update(b, at..at + s, 0..at);
        for i in at..at + s { for k in i + 1..at + s { for j in 0..m { b[k * m + j] -= b[i * m + j] * a[k * n + i] } } }
    }
    let mut blocks = vec![];
    if n & 1 != 0 { blocks.push((n - 1, 1)) }
    if n & 2 != 0 { blocks.push(((n & !1) - 2, 2)) }
    let mut at = n & !3;
    while at >= 4 { at -= 4; blocks.push((at, 4)) }
    for &(at, s) in &blocks {
        update(b, at..at + s, at + s..n);
        for i in (at..at + s).rev() {
            let inv = 1.0 / a[i * n + i];
            for j in 0..m { b[i * m + j] *= inv }
            for k in at..i { for j in 0..m { b[k * m + j] -= b[i * m + j] * a[k * n + i] } }
        }
    }
}
pub fn solve(vm: &mut Vm, a: &Nd, b: &Nd) -> R<Nd> {
    let s = stack(vm, a, true)?;
    let n = s.r;
    if b.ndim() == 0 { return vm.value_err("solve: Input operand 1 does not have enough dimensions (has 0, gufunc core with signature (m,m),(m,n)->(m,n) requires 2)") }
    let vector = b.ndim() == 1;
    let (br, m) = if vector { (b.shape[0], 1) } else { (b.shape[b.ndim() - 2], b.shape[b.ndim() - 1]) };
    if br != n { let sig = if vector { "(m,m),(m)->(m)" } else { "(m,m),(m,n)->(m,n)" }; return vm.value_err(format!("solve: Input operand 1 has a mismatch in its core dimension 0, with gufunc signature {sig} (size {br} is different from {n})")) }
    let lead = if vector { vec![] } else { b.shape[..b.ndim() - 2].to_vec() };
    let outer = ufunc::broadcast_shapes(vm, &[&s.lead, &lead])?;
    let count = checked_size(vm, &outer)?;
    let total = checked_size(vm, &[count, n, m])?;
    budget(vm, Dt::F64, total.saturating_mul(2))?;
    vm.tick((total as u64).saturating_mul(n as u64) / 4 + 1)?;
    let rhs = if vector {
        let v = b.converted(vm, Dt::F64)?;
        let Data::F64(v) = v else { return vm.type_err("bad right-hand side") };
        (0..count).flat_map(|_| v.iter().copied()).collect::<Vec<f64>>()
    } else {
        let mut to = outer.clone();
        to.extend([n, m]);
        ufunc::broadcast_view(b, &to).f(vm)?
    };
    let which = {
        let ids = Nd::new(Dt::I64, s.lead.clone(), Data::I64((0..s.count as i64).collect()));
        ufunc::broadcast_view(&ids, &outer).i(vm)?
    };
    let mut out = rhs;
    for c in 0..count {
        let mut f = s.matrix(which[c] as usize).to_vec();
        let (piv, singular) = lu(&mut f, n);
        if singular { return raise_np(vm, "LinAlgError", "Singular matrix") }
        lu_solve(&f, &piv, n, &mut out[c * n * m..(c + 1) * n * m], m);
    }
    let mut shape = outer;
    shape.push(n);
    if !vector { shape.push(m) }
    let dt = if a.dt == Dt::F32 && b.dt == Dt::F32 { Dt::F32 } else { Dt::F64 };
    let r = Nd::new(Dt::F64, shape, Data::F64(out));
    Ok(if dt == Dt::F32 { Nd::new(dt, r.shape.clone(), r.converted(vm, dt)?) } else { r })
}
pub fn inv(vm: &mut Vm, a: &Nd) -> R<Nd> {
    let s = stack(vm, a, true)?;
    let n = s.r;
    let mut out = vec![0.0; s.data.len()];
    for c in 0..s.count {
        let mut f = s.matrix(c).to_vec();
        let (piv, singular) = lu(&mut f, n);
        if singular { return raise_np(vm, "LinAlgError", "Singular matrix") }
        let b = &mut out[c * n * n..(c + 1) * n * n];
        for i in 0..n { b[i * n + i] = 1.0 }
        lu_solve(&f, &piv, n, b, n);
    }
    Ok(s.out(&[n, n], out))
}
/// (sign, log|det|) of each matrix.
pub fn slogdet(vm: &mut Vm, a: &Nd) -> R<(Nd, Nd)> {
    let s = stack(vm, a, true)?;
    let n = s.r;
    let (mut sign, mut log) = (Vec::with_capacity(s.count), Vec::with_capacity(s.count));
    for c in 0..s.count {
        let mut f = s.matrix(c).to_vec();
        let (piv, singular) = lu(&mut f, n);
        if singular { sign.push(0.0); log.push(f64::NEG_INFINITY); continue }
        let mut g = 1.0;
        let mut l = 0.0;
        for i in 0..n {
            if piv[i] != i { g = -g }
            let d = f[i * n + i];
            if d < 0.0 { g = -g }
            l += d.abs().ln();
        }
        sign.push(g);
        log.push(l);
    }
    Ok((s.out(&[], sign), s.out(&[], log)))
}
pub fn cholesky(vm: &mut Vm, a: &Nd) -> R<Nd> {
    let s = stack(vm, a, true)?;
    let n = s.r;
    let mut out = vec![0.0; s.data.len()];
    for c in 0..s.count {
        let m = s.matrix(c);
        let l = &mut out[c * n * n..(c + 1) * n * n];
        for j in 0..n {
            let mut d = 0.0;
            for k in 0..j { d += l[j * n + k] * l[j * n + k] }
            let ajj = m[j * n + j] - d;
            if !(ajj > 0.0) { return raise_np(vm, "LinAlgError", "Matrix is not positive definite") }
            let ajj = ajj.sqrt();
            l[j * n + j] = ajj;
            for i in j + 1..n {
                let mut d = 0.0;
                for k in 0..j { d += l[i * n + k] * l[j * n + k] }
                l[i * n + j] = (m[i * n + j] - d) / ajj;
            }
        }
    }
    Ok(s.out(&[n, n], out))
}

fn norm2(x: &[f64]) -> f64 {
    let scale = x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if scale == 0.0 || !scale.is_finite() { return scale }
    scale * x.iter().map(|v| (v / scale) * (v / scale)).sum::<f64>().sqrt()
}
/// LAPACK `dlarfg`: a reflector `I - tau v v^T` (v[0] = 1) taking `(alpha, x)` to `(beta, 0)`.
pub(super) fn larfg(alpha: f64, x: &mut [f64]) -> (f64, f64) {
    let xn = norm2(x);
    if xn == 0.0 { return (alpha, 0.0) }
    let beta = -alpha.hypot(xn).copysign(alpha);
    let tau = (beta - alpha) / beta;
    let r = 1.0 / (alpha - beta);
    for v in x.iter_mut() { *v *= r }
    (beta, tau)
}
/// Householder QR of an r×c matrix: (q of r×q_cols, r of q_cols×c).
fn householder(a: &[f64], r: usize, c: usize, complete: bool) -> (Vec<f64>, Vec<f64>) {
    let k = r.min(c);
    let qc = if complete { r } else { k };
    let mut a = a.to_vec();
    let mut vs: Vec<(Vec<f64>, f64)> = Vec::with_capacity(k);
    for j in 0..k {
        let mut x: Vec<f64> = (j + 1..r).map(|i| a[i * c + j]).collect();
        let (beta, tau) = larfg(a[j * c + j], &mut x);
        let mut v = vec![1.0];
        v.extend(x);
        a[j * c + j] = beta;
        for i in j + 1..r { a[i * c + j] = 0.0 }
        if tau != 0.0 {
            for col in j + 1..c {
                let mut w = 0.0;
                for i in j..r { w += v[i - j] * a[i * c + col] }
                for i in j..r { a[i * c + col] -= tau * v[i - j] * w }
            }
        }
        vs.push((v, tau));
    }
    let mut q = vec![0.0; r * qc];
    for i in 0..qc.min(r) { q[i * qc + i] = 1.0 }
    for j in (0..k).rev() {
        let (v, tau) = &vs[j];
        if *tau == 0.0 { continue }
        for col in j..qc {
            let mut w = 0.0;
            for i in j..r { w += v[i - j] * q[i * qc + col] }
            for i in j..r { q[i * qc + col] -= tau * v[i - j] * w }
        }
    }
    let rm = a[..qc * c].to_vec();
    (q, rm)
}
pub fn qr(vm: &mut Vm, a: &Nd, complete: bool) -> R<(Nd, Nd)> {
    let s = stack(vm, a, false)?;
    let (r, c) = (s.r, s.c);
    let qc = if complete { r } else { r.min(c) };
    let total = checked_size(vm, &[s.count, r, r.max(c)])?;
    budget(vm, Dt::F64, total.saturating_mul(2))?;
    let (mut q, mut rm) = (Vec::new(), Vec::new());
    for i in 0..s.count { let (x, y) = householder(s.matrix(i), r, c, complete); q.extend(x); rm.extend(y) }
    Ok((s.out(&[r, qc], q), s.out(&[qc, c], rm)))
}

/// LAPACK `dlartg`: (c, s, r) with c*f + s*g = r.
pub(super) fn lartg(f: f64, g: f64) -> (f64, f64, f64) {
    if g == 0.0 { return (1.0, 0.0, f) }
    if f == 0.0 { return (0.0, 1.0f64.copysign(g), g.abs()) }
    let d = f.hypot(g);
    let r = d.copysign(f);
    (f.abs() / d, g / r, r)
}
/// LAPACK `dlaev2`: eigenvalues (rt1 the larger in magnitude) and rt1's unit eigenvector of [[a, b], [b, c]].
fn laev2(a: f64, b: f64, c: f64) -> (f64, f64, f64, f64) {
    let (sm, df, tb) = (a + c, a - c, b + b);
    let (adf, ab) = (df.abs(), tb.abs());
    let (acmx, acmn) = if a.abs() > c.abs() { (a, c) } else { (c, a) };
    let rt = if adf > ab { adf * (1.0 + (ab / adf).powi(2)).sqrt() } else if adf < ab { ab * (1.0 + (adf / ab).powi(2)).sqrt() } else { ab * 2.0f64.sqrt() };
    let (rt1, rt2, sg1) = if sm < 0.0 { let r1 = 0.5 * (sm - rt); (r1, (acmx / r1) * acmn - (b / r1) * b, -1) } else if sm > 0.0 { let r1 = 0.5 * (sm + rt); (r1, (acmx / r1) * acmn - (b / r1) * b, 1) } else { (0.5 * rt, -0.5 * rt, 1) };
    let (cs, sg2) = if df >= 0.0 { (df + rt, 1) } else { (df - rt, -1) };
    let (mut cs1, mut sn1) = if cs.abs() > ab { let ct = -tb / cs; let sn = 1.0 / (1.0 + ct * ct).sqrt(); (ct * sn, sn) } else if ab == 0.0 { (1.0, 0.0) } else { let tn = -cs / tb; let c1 = 1.0 / (1.0 + tn * tn).sqrt(); (c1, tn * c1) };
    if sg1 == sg2 { let t = cs1; cs1 = -sn1; sn1 = t }
    (rt1, rt2, cs1, sn1)
}
/// Rotate columns `j` and `j+1` of the n×n matrix `z` (LAPACK `dlasr`, variable pivot).
fn rotate(z: &mut [f64], n: usize, j: usize, c: f64, s: f64) {
    for i in 0..n {
        let t = z[i * n + j + 1];
        z[i * n + j + 1] = c * t - s * z[i * n + j];
        z[i * n + j] = s * t + c * z[i * n + j];
    }
}
/// Eigen-decomposition of a symmetric tridiagonal matrix (implicit QL/QR, as LAPACK `dsteqr`).
fn steqr(d: &mut [f64], e: &mut [f64], z: &mut [f64]) -> bool {
    let n = d.len();
    let eps = f64::EPSILON / 2.0;
    let eps2 = eps * eps;
    let tiny = f64::MIN_POSITIVE;
    let mut total = 0;
    let max_total = n * 30;
    let mut l1 = 0;
    while l1 < n {
        if l1 > 0 { e[l1 - 1] = 0.0 }
        let mut m = l1;
        while m + 1 < n {
            let t = e[m].abs();
            if t == 0.0 { break }
            if t <= d[m].abs().sqrt() * d[m + 1].abs().sqrt() * eps { e[m] = 0.0; break }
            m += 1;
        }
        let (mut l, mut lend) = (l1 as isize, m as isize);
        l1 = m + 1;
        if lend == l { continue }
        if d[lend as usize].abs() < d[l as usize].abs() { std::mem::swap(&mut l, &mut lend) }
        let down = lend > l;
        let mut cs: Vec<(f64, f64)> = vec![(0.0, 0.0); n];
        while if down { l <= lend } else { l >= lend } {
            let lu = l as usize;
            let mut m = l;
            while m != lend {
                let mu = m as usize;
                let (k, nb) = if down { (mu, mu + 1) } else { (mu - 1, mu - 1) };
                if e[k] * e[k] <= (eps2 * d[mu].abs()) * d[nb].abs() + tiny { break }
                m += if down { 1 } else { -1 };
            }
            let mu = m as usize;
            if m != lend { e[if down { mu } else { mu - 1 }] = 0.0 }
            let mut p = d[lu];
            if m == l { l += if down { 1 } else { -1 }; continue }
            if m == if down { l + 1 } else { l - 1 } {
                let j = lu.min(mu);
                let (rt1, rt2, c, s) = laev2(d[j], e[j], d[j + 1]);
                rotate(z, n, j, c, s);
                d[j] = rt1;
                d[j + 1] = rt2;
                e[j] = 0.0;
                l += if down { 2 } else { -2 };
                continue;
            }
            if total == max_total { return false }
            total += 1;
            let el = if down { e[lu] } else { e[lu - 1] };
            let next = if down { d[lu + 1] } else { d[lu - 1] };
            let mut g = (next - p) / (2.0 * el);
            let r = g.hypot(1.0);
            g = d[mu] - p + el / (g + r.copysign(g));
            let (mut s, mut c) = (1.0, 1.0);
            p = 0.0;
            if down {
                for i in (lu..mu).rev() {
                    let f = s * e[i];
                    let b = c * e[i];
                    let (cc, ss, r) = lartg(g, f);
                    c = cc; s = ss;
                    if i != mu - 1 { e[i + 1] = r }
                    g = d[i + 1] - p;
                    let r = (d[i] - g) * s + 2.0 * c * b;
                    p = s * r;
                    d[i + 1] = g + p;
                    g = c * r - b;
                    cs[i] = (c, -s);
                }
                for j in (lu..mu).rev() { rotate(z, n, j, cs[j].0, cs[j].1) }
            } else {
                for i in mu..lu {
                    let f = s * e[i];
                    let b = c * e[i];
                    let (cc, ss, r) = lartg(g, f);
                    c = cc; s = ss;
                    if i != mu { e[i - 1] = r }
                    g = d[i] - p;
                    let r = (d[i + 1] - g) * s + 2.0 * c * b;
                    p = s * r;
                    d[i] = g + p;
                    g = c * r - b;
                    cs[i] = (c, s);
                }
                for j in mu..lu { rotate(z, n, j, cs[j].0, cs[j].1) }
            }
            d[lu] -= p;
            e[if down { lu } else { lu - 1 }] = g;
        }
    }
    // ascending order, carrying the vectors
    for i in 0..n {
        let mut k = i;
        for j in i + 1..n { if d[j] < d[k] { k = j } }
        if k != i { d.swap(i, k); for r in 0..n { z.swap(r * n + i, r * n + k) } }
    }
    true
}
/// Symmetric eigen-decomposition from the lower triangle: (values, row-major vectors in columns).
fn syev(a: &[f64], n: usize) -> Option<(Vec<f64>, Vec<f64>)> {
    let mut a = a.to_vec();
    for i in 0..n { for j in i + 1..n { a[i * n + j] = a[j * n + i] } }
    let (mut d, mut e) = (vec![0.0; n], vec![0.0; n]);
    let mut vs: Vec<(Vec<f64>, f64)> = vec![];
    for i in 0..n.saturating_sub(1) {
        let mut x: Vec<f64> = (i + 2..n).map(|r| a[r * n + i]).collect();
        let (beta, tau) = larfg(a[(i + 1) * n + i], &mut x);
        e[i] = beta;
        let mut v = vec![1.0];
        v.extend(x);
        if tau != 0.0 {
            let k = n - i - 1;
            let o = i + 1;
            let mut w: Vec<f64> = (0..k).map(|r| tau * (0..k).map(|c| a[(o + r) * n + o + c] * v[c]).sum::<f64>()).collect();
            let alpha = -0.5 * tau * w.iter().zip(&v).map(|(x, y)| x * y).sum::<f64>();
            for (x, y) in w.iter_mut().zip(&v) { *x += alpha * y }
            for r in 0..k { for c in 0..k { a[(o + r) * n + o + c] -= v[r] * w[c] + w[r] * v[c] } }
        }
        vs.push((v, tau));
    }
    for i in 0..n { d[i] = a[i * n + i] }
    let mut z = vec![0.0; n * n];
    for i in 0..n { z[i * n + i] = 1.0 }
    for (i, (v, tau)) in vs.iter().enumerate().rev() {
        if *tau == 0.0 { continue }
        for col in i + 1..n {
            let mut w = 0.0;
            for r in i + 1..n { w += v[r - i - 1] * z[r * n + col] }
            for r in i + 1..n { z[r * n + col] -= tau * v[r - i - 1] * w }
        }
    }
    steqr(&mut d, &mut e, &mut z).then_some((d, z))
}
pub fn eigh(vm: &mut Vm, a: &Nd, upper: bool) -> R<(Nd, Nd)> {
    let s = stack(vm, a, true)?;
    let n = s.r;
    let (mut w, mut v) = (Vec::new(), Vec::new());
    for c in 0..s.count {
        let mut m = s.matrix(c).to_vec();
        if upper { for i in 0..n { for j in 0..i { m[i * n + j] = m[j * n + i] } } }
        if m.iter().any(|x| !x.is_finite()) { return raise_np(vm, "LinAlgError", "Eigenvalues did not converge") }
        let Some((d, z)) = syev(&m, n) else { return raise_np(vm, "LinAlgError", "Eigenvalues did not converge") };
        w.extend(d);
        v.extend(z);
    }
    Ok((s.out(&[n], w), s.out(&[n, n], v)))
}

/// LAPACK `dlanv2`: the standard form of a real 2×2 block and the rotation that gives it.
fn lanv2(mut a: f64, mut b: f64, mut c: f64, mut d: f64) -> ([f64; 4], [(f64, f64); 2], f64, f64) {
    let eps = f64::EPSILON / 2.0;
    let (mut cs, mut sn) = (1.0, 0.0);
    if c == 0.0 {
    } else if b == 0.0 {
        cs = 0.0;
        sn = 1.0;
        std::mem::swap(&mut a, &mut d);
        b = -c;
        c = 0.0;
    } else if a - d == 0.0 && b.is_sign_negative() != c.is_sign_negative() {
    } else {
        let mut temp = a - d;
        let mut p = 0.5 * temp;
        let bcmax = b.abs().max(c.abs());
        let bcmis = b.abs().min(c.abs()) * 1.0f64.copysign(b) * 1.0f64.copysign(c);
        let scale = p.abs().max(bcmax);
        let mut z = p / scale * p + bcmax / scale * bcmis;
        if z >= 4.0 * eps {
            z = p + (scale.sqrt() * z.sqrt()).copysign(p);
            a = d + z;
            d -= bcmax / z * bcmis;
            let tau = c.hypot(z);
            cs = z / tau;
            sn = c / tau;
            b -= c;
            c = 0.0;
        } else {
            let sigma = b + c;
            let tau = sigma.hypot(temp);
            cs = (0.5 * (1.0 + sigma.abs() / tau)).sqrt();
            sn = -(p / (tau * cs)) * 1.0f64.copysign(sigma);
            let (aa, bb, cc, dd) = (a * cs + b * sn, -a * sn + b * cs, c * cs + d * sn, -c * sn + d * cs);
            a = aa * cs + cc * sn;
            b = bb * cs + dd * sn;
            c = -aa * sn + cc * cs;
            d = -bb * sn + dd * cs;
            temp = 0.5 * (a + d);
            a = temp;
            d = temp;
            if c != 0.0 {
                if b != 0.0 {
                    if b.is_sign_negative() == c.is_sign_negative() {
                        let (sab, sac) = (b.abs().sqrt(), c.abs().sqrt());
                        p = (sab * sac).copysign(c);
                        let tau = 1.0 / (b + c).abs().sqrt();
                        a = temp + p;
                        d = temp - p;
                        b -= c;
                        c = 0.0;
                        let (cs1, sn1) = (sab * tau, sac * tau);
                        let t = cs * cs1 - sn * sn1;
                        sn = cs * sn1 + sn * cs1;
                        cs = t;
                    }
                } else {
                    b = -c;
                    c = 0.0;
                    let t = cs;
                    cs = -sn;
                    sn = t;
                }
            }
        }
    }
    let wi = if c == 0.0 { 0.0 } else { b.abs().sqrt() * c.abs().sqrt() };
    ([a, b, c, d], [(a, wi), (d, 0.0 - wi)], cs, sn)
}
/// Real Schur form of a general matrix: (t, z, eigenvalues as (re, im)).
fn schur(a: &[f64], n: usize) -> Option<(Vec<f64>, Vec<f64>, Vec<(f64, f64)>)> {
    let mut h = a.to_vec();
    let mut z = vec![0.0; n * n];
    for i in 0..n { z[i * n + i] = 1.0 }
    // Hessenberg reduction
    for i in 0..n.saturating_sub(2) {
        let mut x: Vec<f64> = (i + 2..n).map(|r| h[r * n + i]).collect();
        let (beta, tau) = larfg(h[(i + 1) * n + i], &mut x);
        let mut v = vec![1.0];
        v.extend(x);
        h[(i + 1) * n + i] = beta;
        for r in i + 2..n { h[r * n + i] = 0.0 }
        if tau == 0.0 { continue }
        for m in [&mut h, &mut z] {
            for r in 0..n {
                let mut w = 0.0;
                for c in i + 1..n { w += m[r * n + c] * v[c - i - 1] }
                for c in i + 1..n { m[r * n + c] -= tau * w * v[c - i - 1] }
            }
        }
        for c in i + 1..n {
            let mut w = 0.0;
            for r in i + 1..n { w += v[r - i - 1] * h[r * n + c] }
            for r in i + 1..n { h[r * n + c] -= tau * v[r - i - 1] * w }
        }
    }
    let ulp = f64::EPSILON;
    let small = f64::MIN_POSITIVE * (n as f64 / ulp);
    let mut w = vec![(0.0, 0.0); n];
    let mut i = n as isize - 1;
    let itmax = 30 * n.max(10);
    macro_rules! at { ($r:expr, $c:expr) => { h[($r) * n + ($c)] } }
    while i >= 0 {
        let hi = i as usize;
        let mut l = 0;
        let mut done = false;
        for its in 0..=itmax {
            let mut k = hi;
            while k > l {
                if at!(k, k - 1).abs() <= small { break }
                let mut tst = at!(k - 1, k - 1).abs() + at!(k, k).abs();
                if tst == 0.0 {
                    if k >= 2 { tst += at!(k - 1, k - 2).abs() }
                    if k + 1 < n { tst += at!(k + 1, k).abs() }
                }
                if at!(k, k - 1).abs() <= ulp * tst {
                    let ab = at!(k, k - 1).abs().max(at!(k - 1, k).abs());
                    let ba = at!(k, k - 1).abs().min(at!(k - 1, k).abs());
                    let aa = at!(k, k).abs().max((at!(k - 1, k - 1) - at!(k, k)).abs());
                    let bb = at!(k, k).abs().min((at!(k - 1, k - 1) - at!(k, k)).abs());
                    let s = aa + ab;
                    if ba * (ab / s) <= small.max(ulp * (bb * (aa / s))) { break }
                }
                k -= 1;
            }
            l = k;
            if l > 0 { at!(l, l - 1) = 0.0 }
            if l + 1 >= hi { done = true; break }
            if its == itmax { break }
            let (mut h11, mut h12, mut h21, mut h22);
            if its > 0 && its % 20 == 10 {
                let s = at!(l + 1, l).abs() + at!(l + 2, l + 1).abs();
                h11 = 0.75 * s + at!(l, l); h12 = -0.4375 * s; h21 = s; h22 = h11;
            } else if its > 0 && its % 20 == 0 {
                let s = at!(hi, hi - 1).abs() + at!(hi - 1, hi - 2).abs();
                h11 = 0.75 * s + at!(hi, hi); h12 = -0.4375 * s; h21 = s; h22 = h11;
            } else {
                h11 = at!(hi - 1, hi - 1); h21 = at!(hi, hi - 1); h12 = at!(hi - 1, hi); h22 = at!(hi, hi);
            }
            let s = h11.abs() + h12.abs() + h21.abs() + h22.abs();
            let (rt1r, rt1i, rt2r, rt2i);
            if s == 0.0 { rt1r = 0.0; rt1i = 0.0; rt2r = 0.0; rt2i = 0.0 } else {
                h11 /= s; h21 /= s; h12 /= s; h22 /= s;
                let tr = (h11 + h22) / 2.0;
                let det = (h11 - tr) * (h22 - tr) - h12 * h21;
                let disc = det.abs().sqrt();
                if det >= 0.0 { rt1r = tr * s; rt2r = rt1r; rt1i = disc * s; rt2i = -rt1i } else {
                    let (a, b) = (tr + disc, tr - disc);
                    let v = if (a - h22).abs() <= (b - h22).abs() { a * s } else { b * s };
                    rt1r = v; rt2r = v; rt1i = 0.0; rt2i = 0.0;
                }
            }
            let mut m = hi - 2;
            let mut v = [0.0f64; 3];
            loop {
                let h21s = at!(m + 1, m);
                let s = (at!(m, m) - rt2r).abs() + rt2i.abs() + h21s.abs();
                let h21s = at!(m + 1, m) / s;
                v[0] = h21s * at!(m, m + 1) + (at!(m, m) - rt1r) * ((at!(m, m) - rt2r) / s) - rt1i * (rt2i / s);
                v[1] = h21s * (at!(m, m) + at!(m + 1, m + 1) - rt1r - rt2r);
                v[2] = h21s * at!(m + 2, m + 1);
                let s = v[0].abs() + v[1].abs() + v[2].abs();
                for x in v.iter_mut() { *x /= s }
                if m == l { break }
                if at!(m, m - 1).abs() * (v[1].abs() + v[2].abs()) <= ulp * v[0].abs() * (at!(m - 1, m - 1).abs() + at!(m, m).abs() + at!(m + 1, m + 1).abs()) { break }
                m -= 1;
            }
            for k in m..hi {
                let nr = 3.min(hi - k + 1);
                if k > m { for j in 0..nr { v[j] = at!(k + j, k - 1) } }
                let mut x = v[1..nr].to_vec();
                let (beta, tau) = larfg(v[0], &mut x);
                v[1..nr].copy_from_slice(&x);
                if k > m {
                    at!(k, k - 1) = beta;
                    at!(k + 1, k - 1) = 0.0;
                    if k + 1 < hi { at!(k + 2, k - 1) = 0.0 }
                } else if m > l { at!(k, k - 1) *= 1.0 - tau }
                let (v2, t2) = (v[1], tau * v[1]);
                let (v3, t3) = if nr == 3 { (v[2], tau * v[2]) } else { (0.0, 0.0) };
                for j in k..n {
                    let sum = at!(k, j) + v2 * at!(k + 1, j) + if nr == 3 { v3 * at!(k + 2, j) } else { 0.0 };
                    at!(k, j) -= sum * tau;
                    at!(k + 1, j) -= sum * t2;
                    if nr == 3 { at!(k + 2, j) -= sum * t3 }
                }
                for j in 0..=(k + 3).min(hi) {
                    let sum = at!(j, k) + v2 * at!(j, k + 1) + if nr == 3 { v3 * at!(j, k + 2) } else { 0.0 };
                    at!(j, k) -= sum * tau;
                    at!(j, k + 1) -= sum * t2;
                    if nr == 3 { at!(j, k + 2) -= sum * t3 }
                }
                for j in 0..n {
                    let sum = z[j * n + k] + v2 * z[j * n + k + 1] + if nr == 3 { v3 * z[j * n + k + 2] } else { 0.0 };
                    z[j * n + k] -= sum * tau;
                    z[j * n + k + 1] -= sum * t2;
                    if nr == 3 { z[j * n + k + 2] -= sum * t3 }
                }
            }
        }
        if !done { return None }
        if l == hi { w[hi] = (at!(hi, hi), 0.0) } else {
            let p = hi - 1;
            let (t, ev, cs, sn) = lanv2(at!(p, p), at!(p, hi), at!(hi, p), at!(hi, hi));
            at!(p, p) = t[0]; at!(p, hi) = t[1]; at!(hi, p) = t[2]; at!(hi, hi) = t[3];
            w[p] = ev[0];
            w[hi] = ev[1];
            let rot = |x: f64, y: f64| (cs * x + sn * y, cs * y - sn * x);
            for j in hi + 1..n { let (x, y) = rot(at!(p, j), at!(hi, j)); at!(p, j) = x; at!(hi, j) = y }
            for j in 0..p { let (x, y) = rot(at!(j, p), at!(j, hi)); at!(j, p) = x; at!(j, hi) = y }
            for j in 0..n { let (x, y) = rot(z[j * n + p], z[j * n + hi]); z[j * n + p] = x; z[j * n + hi] = y }
        }
        i = l as isize - 1;
    }
    Some((h, z, w))
}
fn cdiv(a: C, b: C) -> C {
    if b.0.abs() >= b.1.abs() { let r = b.1 / b.0; let d = b.0 + b.1 * r; ((a.0 + a.1 * r) / d, (a.1 - a.0 * r) / d) } else { let r = b.0 / b.1; let d = b.1 + b.0 * r; ((a.0 * r + a.1) / d, (a.1 * r - a.0) / d) }
}
/// Right eigenvectors (unit length, columns) from the real Schur form.
fn trevc(t: &[f64], z: &[f64], w: &[(f64, f64)], n: usize) -> Vec<C> {
    let smin = f64::MIN_POSITIVE / f64::EPSILON;
    let mut out = vec![(0.0, 0.0); n * n];
    let tn = t.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    let floor = (f64::EPSILON * tn).max(smin);
    let mut k = 0;
    while k < n {
        let pair = k + 1 < n && w[k].1 != 0.0;
        let top = if pair { k + 2 } else { k + 1 };
        let lam = w[k];
        let mut x = vec![(0.0, 0.0); n];
        if pair {
            let (b, c) = (t[k * n + k + 1], t[(k + 1) * n + k]);
            if b.abs() >= c.abs() { x[k] = (1.0, 0.0); x[k + 1] = (0.0, lam.1 / b) } else { x[k] = (-lam.1 / c, 0.0); x[k + 1] = (0.0, 1.0) }
        } else { x[k] = (1.0, 0.0) }
        // right-hand side of the rows above the block
        let mut rhs: Vec<C> = (0..k).map(|i| { let mut s = (0.0, 0.0); for j in k..top { let v = ufunc::cmul((t[i * n + j], 0.0), x[j]); s = (s.0 - v.0, s.1 - v.1) } s }).collect();
        let mut j = k;
        while j > 0 {
            let two = j >= 2 && t[(j - 1) * n + j - 2] != 0.0;
            let lo = if two { j - 2 } else { j - 1 };
            if two {
                let m = [[(t[lo * n + lo] - lam.0, -lam.1), (t[lo * n + lo + 1], 0.0)], [(t[(lo + 1) * n + lo], 0.0), (t[(lo + 1) * n + lo + 1] - lam.0, -lam.1)]];
                let sub = |a: C, b: C| (a.0 - b.0, a.1 - b.1);
                let mut det = sub(ufunc::cmul(m[0][0], m[1][1]), ufunc::cmul(m[0][1], m[1][0]));
                if det.0.abs() + det.1.abs() < floor * floor { det = (floor * floor, 0.0) }
                x[lo] = cdiv(sub(ufunc::cmul(rhs[lo], m[1][1]), ufunc::cmul(m[0][1], rhs[lo + 1])), det);
                x[lo + 1] = cdiv(sub(ufunc::cmul(m[0][0], rhs[lo + 1]), ufunc::cmul(rhs[lo], m[1][0])), det);
            } else {
                let mut d = (t[lo * n + lo] - lam.0, -lam.1);
                if d.0.abs() + d.1.abs() < floor { d = (floor, 0.0) }
                x[lo] = cdiv(rhs[lo], d);
            }
            for i in 0..lo { for c in lo..j { let v = ufunc::cmul((t[i * n + c], 0.0), x[c]); rhs[i] = (rhs[i].0 - v.0, rhs[i].1 - v.1) } }
            j = lo;
        }
        // back to the original basis, then normalise as dgeev does
        let mut v: Vec<C> = (0..n).map(|r| { let mut s = (0.0, 0.0); for c in 0..top { s.0 += z[r * n + c] * x[c].0; s.1 += z[r * n + c] * x[c].1 } s }).collect();
        let big = v.iter().fold(0.0f64, |m, c| m.max(c.0.abs() + c.1.abs()));
        if big > 0.0 { for c in v.iter_mut() { c.0 /= big; c.1 /= big } }
        let len = norm2(&v.iter().flat_map(|c| [c.0, c.1]).collect::<Vec<_>>());
        if len > 0.0 { for c in v.iter_mut() { c.0 /= len; c.1 /= len } }
        if pair {
            let mut p = 0;
            for i in 1..n { if v[i].0 * v[i].0 + v[i].1 * v[i].1 > v[p].0 * v[p].0 + v[p].1 * v[p].1 { p = i } }
            let (cs, sn, _) = lartg(v[p].0, v[p].1);
            for c in v.iter_mut() { *c = (cs * c.0 + sn * c.1, cs * c.1 - sn * c.0) }
            v[p].1 = 0.0;
        }
        for r in 0..n { out[r * n + k] = v[r]; if pair { out[r * n + k + 1] = (v[r].0, -v[r].1) } }
        k = top;
    }
    out
}
pub fn eig(vm: &mut Vm, a: &Nd) -> R<(Nd, Nd)> {
    let s = stack(vm, a, true)?;
    let n = s.r;
    let (mut w, mut v) = (Vec::new(), Vec::new());
    for c in 0..s.count {
        let m = s.matrix(c);
        if m.iter().any(|x| !x.is_finite()) { return raise_np(vm, "LinAlgError", "Array must not contain infs or NaNs") }
        let Some((t, z, ev)) = schur(m, n) else { return raise_np(vm, "LinAlgError", "Eigenvalues did not converge") };
        v.extend(trevc(&t, &z, &ev, n));
        w.extend(ev);
    }
    let mut shape = s.lead.clone();
    shape.push(n);
    let mut vshape = shape.clone();
    vshape.push(n);
    Ok((Nd::new(Dt::C128, shape, Data::C128(w)), Nd::new(Dt::C128, vshape, Data::C128(v))))
}

pub fn svd(vm: &mut Vm, a: &Nd, full: bool) -> R<(Nd, Nd, Nd)> {
    let s = stack(vm, a, false)?;
    let (r, c) = (s.r, s.c);
    let k = r.min(c);
    let (ur, vc) = if full { (r, c) } else { (k, k) };
    let side = if full { r.max(c) } else { k };
    let total = checked_size(vm, &[s.count, r.max(c), side])?;
    budget(vm, Dt::F64, total.saturating_mul(4))?;
    let work = r.saturating_mul(c).saturating_mul(k).saturating_add(r.max(c).saturating_mul(side).saturating_mul(k));
    vm.tick((s.count.saturating_mul(work) / 2) as u64 + 1)?;
    let (mut us, mut ss, mut vs) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..s.count {
        let Some((u, sv, vt)) = super::svd::svd(s.matrix(i), r, c, full) else { return raise_np(vm, "LinAlgError", "SVD did not converge") };
        us.extend(u);
        ss.extend(sv);
        vs.extend(vt);
    }
    Ok((s.out(&[r, ur], us), s.out(&[k], ss), s.out(&[vc, c], vs)))
}

// ------------------------------------------------------------------------------------ Fourier

/// Mixed-radix decimation in time; `tw[k] = exp(-2πik/N)` for the outermost length N.
fn fft_rec(x: &[C], stride: usize, out: &mut [C], factors: &[usize], tw: &[C], total: usize) {
    let n = out.len();
    if n == 1 { out[0] = x[0]; return }
    let p = factors[0];
    let m = n / p;
    for q in 0..p { fft_rec(&x[q * stride..], stride * p, &mut out[q * m..(q + 1) * m], &factors[1..], tw, total) }
    let step = total / n;
    let add = |a: C, b: C| (a.0 + b.0, a.1 + b.1);
    let sub = |a: C, b: C| (a.0 - b.0, a.1 - b.1);
    let mul = |a: C, b: C| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let mut t = vec![(0.0, 0.0); p];
    for k in 0..m {
        t[0] = out[k];
        for q in 1..p { let i = (q * k * step) % total; t[q] = if i == 0 { out[q * m + k] } else { mul(out[q * m + k], tw[i]) } }
        match p {
            2 => { out[k] = add(t[0], t[1]); out[m + k] = sub(t[0], t[1]) }
            4 => {
                let (a, b, c, d) = (add(t[0], t[2]), sub(t[0], t[2]), add(t[1], t[3]), sub(t[1], t[3]));
                let d = (d.1, -d.0);
                out[k] = add(a, c);
                out[m + k] = add(b, d);
                out[2 * m + k] = sub(a, c);
                out[3 * m + k] = sub(b, d);
            }
            _ => for r in 0..p {
                let mut s = t[0];
                for q in 1..p { let i = (q * r % p) * (total / p); s = add(s, if i == 0 { t[q] } else { mul(t[q], tw[i]) }) }
                out[r * m + k] = s;
            },
        }
    }
}
/// `exp(-2πik/n)`, exact at the quarter turns.
fn twiddle(k: usize, n: usize) -> C {
    let (q, r) = ((4 * k) / n, (4 * k) % n);
    let a = std::f64::consts::FRAC_PI_2 * (r as f64 / n as f64);
    let (s, c) = if 2 * r <= n { a.sin_cos() } else { let b = std::f64::consts::FRAC_PI_2 * ((n - r) as f64 / n as f64); let (s, c) = b.sin_cos(); (c, s) };
    match q % 4 { 0 => (c, -s), 1 => (-s, -c), 2 => (-c, s), _ => (s, c) }
}
/// The discrete Fourier transform of each row of length `n`.
pub fn fft(vm: &mut Vm, rows: &[C], n: usize, inverse: bool) -> R<Vec<C>> {
    if n == 0 { return vm.value_err("Invalid number of FFT data points (0) specified.") }
    let mut factors = vec![];
    let mut m = n;
    while m % 4 == 0 { factors.push(4); m /= 4 }
    while m % 2 == 0 { factors.push(2); m /= 2 }
    let mut p = 3;
    while m > 1 { while m % p == 0 { factors.push(p); m /= p } p += 2; if p * p > m && m > 1 { factors.push(m); break } }
    let cost: usize = factors.iter().sum::<usize>().max(1);
    vm.tick((rows.len() as u64).saturating_mul(cost as u64) / 4 + 1)?;
    vm.room(n.saturating_mul(32).saturating_add(rows.len().saturating_mul(32)))?;
    let tw: Vec<C> = (0..n).map(|k| twiddle(k, n)).collect();
    let mut out = vec![(0.0, 0.0); rows.len()];
    for (src, dst) in rows.chunks(n).zip(out.chunks_mut(n)) {
        // the inverse transform is the forward one between two conjugations
        if inverse {
            let x: Vec<C> = src.iter().map(|c| (c.0, -c.1)).collect();
            fft_rec(&x, 1, dst, &factors, &tw, n);
            for c in dst.iter_mut() { *c = (c.0 / n as f64, -c.1 / n as f64) }
        } else { fft_rec(src, 1, dst, &factors, &tw, n) }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_simd_product_has_the_bits_of_the_plain_loop() {
        let mut seed = 7u64;
        let mut next = || { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((seed >> 33) as f64 / 2f64.powi(30) - 1.0) * 2f64.powi((seed >> 20) as i32 % 9 - 4) };
        for (n, k, m) in [(2, 16, 2), (3, 7, 5), (4, 4, 4), (5, 1, 13), (8, 8, 8), (9, 33, 10), (17, 64, 3), (31, 100, 29), (64, 64, 64), (6, 256, 70), (100, 40, 101)] {
            let a: Vec<f64> = (0..n * k).map(|_| next()).collect();
            let b: Vec<f64> = (0..k * m).map(|_| next()).collect();
            let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&mm_f64(&a, &b, n, k, m)), bits(&mm_plain(&a, &b, n, k, m)), "{n}x{k}x{m}");
        }
    }
}
