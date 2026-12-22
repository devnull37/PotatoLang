//! Real SVD the way LAPACK `dgesdd` does it for small matrices (Householder bidiagonalisation, then the implicit QR
//! of `dbdsqr`), so that the signs and order of the singular vectors are numpy's.
use super::linalg::{larfg, lartg};

/// Machine epsilon as LAPACK means it, 2^-53.
const EPS: f64 = f64::EPSILON / 2.0;

/// A row-major matrix.
struct Mat { d: Vec<f64>, r: usize, c: usize }
impl Mat {
    fn new(r: usize, c: usize) -> Mat { Mat { d: vec![0.0; r * c], r, c } }
    fn eye(r: usize, c: usize) -> Mat { let mut m = Mat::new(r, c); for i in 0..r.min(c) { m.d[i * c + i] = 1.0 } m }
    fn at(&self, i: usize, j: usize) -> f64 { self.d[i * self.c + j] }
    fn set(&mut self, i: usize, j: usize, v: f64) { self.d[i * self.c + j] = v }
    /// Apply `I - tau v v^T` from the left to rows `r0..` and columns `c0..`.
    fn left(&mut self, v: &[f64], tau: f64, r0: usize, c0: usize) {
        if tau == 0.0 { return }
        let c = self.c;
        let mut w = vec![0.0; c - c0.min(c)];
        for (k, x) in v.iter().enumerate() { let row = &self.d[(r0 + k) * c + c0..(r0 + k + 1) * c]; for (s, a) in w.iter_mut().zip(row) { *s += x * a } }
        for (k, x) in v.iter().enumerate() { let t = tau * x; let row = &mut self.d[(r0 + k) * c + c0..(r0 + k + 1) * c]; for (a, s) in row.iter_mut().zip(&w) { *a -= t * s } }
    }
    /// Apply `I - tau v v^T` from the right to rows `r0..` and columns `c0..`.
    fn right(&mut self, v: &[f64], tau: f64, r0: usize, c0: usize) {
        if tau == 0.0 { return }
        let c = self.c;
        for i in r0..self.r {
            let row = &mut self.d[i * c + c0..i * c + c0 + v.len()];
            let mut s = 0.0;
            for (a, x) in row.iter().zip(v) { s += a * x }
            let t = tau * s;
            for (a, x) in row.iter_mut().zip(v) { *a -= t * x }
        }
    }
    fn transposed(&self) -> Mat { let mut m = Mat::new(self.c, self.r); for i in 0..self.r { for j in 0..self.c { m.set(j, i, self.at(i, j)) } } m }
}

/// A reflector and the first row or column it touches.
struct Refl { v: Vec<f64>, tau: f64, at: usize }

fn reflector(alpha: f64, mut x: Vec<f64>, at: usize) -> (f64, Refl) {
    let (beta, tau) = larfg(alpha, &mut x);
    let mut v = Vec::with_capacity(x.len() + 1);
    v.push(1.0);
    v.extend(x);
    (beta, Refl { v, tau, at })
}

/// Householder QR: the triangle stays in `a`, the reflectors are returned.
fn qr(a: &mut Mat) -> Vec<Refl> {
    let mut out = vec![];
    for j in 0..a.r.min(a.c) {
        let x: Vec<f64> = (j + 1..a.r).map(|i| a.at(i, j)).collect();
        let (beta, h) = reflector(a.at(j, j), x, j);
        if j + 1 < a.c { a.left(&h.v, h.tau, j, j + 1) }
        a.set(j, j, beta);
        for i in j + 1..a.r { a.set(i, j, 0.0) }
        out.push(h);
    }
    out
}

/// `dgebd2`: the diagonal, the off-diagonal and the reflectors on each side.
fn bidiagonal(a: &mut Mat) -> (Vec<f64>, Vec<f64>, Vec<Refl>, Vec<Refl>) {
    let (m, n) = (a.r, a.c);
    let k = m.min(n);
    let (mut d, mut e, mut q, mut p) = (vec![0.0; k], vec![0.0; k.saturating_sub(1)], vec![], vec![]);
    for i in 0..k {
        if m >= n {
            let (beta, h) = reflector(a.at(i, i), (i + 1..m).map(|r| a.at(r, i)).collect(), i);
            d[i] = beta;
            if i + 1 < n { a.left(&h.v, h.tau, i, i + 1) }
            q.push(h);
            if i + 1 < n {
                let (beta, g) = reflector(a.at(i, i + 1), (i + 2..n).map(|c| a.at(i, c)).collect(), i + 1);
                e[i] = beta;
                a.right(&g.v, g.tau, i + 1, i + 1);
                p.push(g);
            }
        } else {
            let (beta, g) = reflector(a.at(i, i), (i + 1..n).map(|c| a.at(i, c)).collect(), i);
            d[i] = beta;
            if i + 1 < m { a.right(&g.v, g.tau, i + 1, i) }
            p.push(g);
            if i + 1 < m {
                let (beta, h) = reflector(a.at(i + 1, i), (i + 2..m).map(|r| a.at(r, i)).collect(), i + 1);
                e[i] = beta;
                a.left(&h.v, h.tau, i + 1, i + 1);
                q.push(h);
            }
        }
    }
    (d, e, q, p)
}

/// `dlas2`: singular values of `[[f, g], [0, h]]`, smallest first.
fn las2(f: f64, g: f64, h: f64) -> (f64, f64) {
    let (fa, ga, ha) = (f.abs(), g.abs(), h.abs());
    let (mn, mx) = (fa.min(ha), fa.max(ha));
    if mn == 0.0 {
        let big = if mx == 0.0 { ga } else { mx.max(ga) * (1.0 + (mx.min(ga) / mx.max(ga)).powi(2)).sqrt() };
        return (0.0, big);
    }
    if ga < mx {
        let (s, t, u) = (1.0 + mn / mx, (mx - mn) / mx, (ga / mx).powi(2));
        let c = 2.0 / ((s * s + u).sqrt() + (t * t + u).sqrt());
        return (mn * c, mx / c);
    }
    let u = mx / ga;
    if u == 0.0 { return ((mn * mx) / ga, ga) }
    let (s, t) = (1.0 + mn / mx, (mx - mn) / mx);
    let c = 1.0 / ((1.0 + (s * u).powi(2)).sqrt() + (1.0 + (t * u).powi(2)).sqrt());
    let small = (mn * c) * u;
    (small + small, ga / (c + c))
}

/// `dlasv2`: the SVD of a 2x2 triangle: (ssmin, ssmax, snr, csr, snl, csl).
fn lasv2(f: f64, g: f64, h: f64) -> (f64, f64, f64, f64, f64, f64) {
    let sign = |a: f64, b: f64| a.abs().copysign(b);
    let (mut ft, mut ht) = (f, h);
    let (mut fa, mut ha) = (f.abs(), h.abs());
    let mut pmax = 1;
    let swap = ha > fa;
    if swap { pmax = 3; std::mem::swap(&mut ft, &mut ht); std::mem::swap(&mut fa, &mut ha) }
    let (gt, ga) = (g, g.abs());
    let (ssmin, ssmax, clt, crt, slt, srt);
    if ga == 0.0 {
        (ssmin, ssmax, clt, crt, slt, srt) = (ha, fa, 1.0, 1.0, 0.0, 0.0);
    } else {
        let mut big = false;
        if ga > fa {
            pmax = 2;
            big = fa / ga < EPS;
        }
        if big {
            (ssmin, ssmax, clt, crt, slt, srt) = (if ha > 1.0 { fa / (ga / ha) } else { (fa / ga) * ha }, ga, 1.0, ft / gt, ht / gt, 1.0);
        } else {
            let d = fa - ha;
            let mut l = if d == fa { 1.0 } else { d / fa };
            let m = gt / ft;
            let mut t = 2.0 - l;
            let mm = m * m;
            let s = (t * t + mm).sqrt();
            let r = if l == 0.0 { m.abs() } else { (l * l + mm).sqrt() };
            let a = 0.5 * (s + r);
            if mm == 0.0 {
                t = if l == 0.0 { sign(2.0, ft) * sign(1.0, gt) } else { gt / sign(d, ft) + m / t };
            } else {
                t = (m / (s + t) + m / (r + l)) * (1.0 + a);
            }
            l = (t * t + 4.0).sqrt();
            let c = 2.0 / l;
            let sn = t / l;
            (ssmin, ssmax, crt, srt, clt, slt) = (ha / a, fa * a, c, sn, (c + sn * m) / a, (ht / ft) * sn / a);
        }
    }
    let (csl, snl, csr, snr) = if swap { (srt, crt, slt, clt) } else { (clt, slt, crt, srt) };
    let tsign = match pmax {
        1 => sign(1.0, csr) * sign(1.0, csl) * sign(1.0, f),
        2 => sign(1.0, snr) * sign(1.0, csl) * sign(1.0, g),
        _ => sign(1.0, snr) * sign(1.0, snl) * sign(1.0, h),
    };
    let ssmax = sign(ssmax, tsign);
    let ssmin = sign(ssmin, tsign * sign(1.0, f) * sign(1.0, h));
    (ssmin, ssmax, snr, csr, snl, csl)
}

/// Rotate rows `i` and `i+1`.
fn rot_rows(m: &mut Mat, i: usize, c: f64, s: f64) {
    for k in 0..m.c {
        let (x, t) = (m.at(i, k), m.at(i + 1, k));
        m.set(i + 1, k, c * t - s * x);
        m.set(i, k, s * t + c * x);
    }
}
/// Rotate columns `j` and `j+1`.
fn rot_cols(m: &mut Mat, j: usize, c: f64, s: f64) {
    for k in 0..m.r {
        let (x, t) = (m.at(k, j), m.at(k, j + 1));
        m.set(k, j + 1, c * t - s * x);
        m.set(k, j, s * t + c * x);
    }
}
/// `drot` of two rows / two columns.
fn drot_rows(m: &mut Mat, i: usize, j: usize, c: f64, s: f64) {
    for k in 0..m.c { let (x, y) = (m.at(i, k), m.at(j, k)); m.set(i, k, c * x + s * y); m.set(j, k, c * y - s * x) }
}
fn drot_cols(m: &mut Mat, i: usize, j: usize, c: f64, s: f64) {
    for k in 0..m.r { let (x, y) = (m.at(k, i), m.at(k, j)); m.set(k, i, c * x + s * y); m.set(k, j, c * y - s * x) }
}
fn swap_pair(d: &mut [f64], vt: &mut Mat, u: &mut Mat, i: usize, j: usize) {
    d.swap(i, j);
    for k in 0..vt.c { let (x, y) = (vt.at(i, k), vt.at(j, k)); vt.set(i, k, y); vt.set(j, k, x) }
    for k in 0..u.r { let (x, y) = (u.at(k, i), u.at(k, j)); u.set(k, i, y); u.set(k, j, x) }
}

/// `dbdsqr` on an upper bidiagonal matrix. `d` and `e` are used 1-based (slot 0 is spare).
fn bdsqr(d: &mut [f64], e: &mut [f64], n: usize, vt: &mut Mat, u: &mut Mat) -> bool {
    let tol = (EPS.powf(-0.125)).clamp(10.0, 100.0) * EPS;
    let unfl = f64::MIN_POSITIVE;
    let maxitr = 6usize;
    let mut sminoa = d[1].abs();
    if sminoa != 0.0 {
        let mut mu = sminoa;
        for i in 2..=n {
            mu = d[i].abs() * (mu / (mu + e[i - 1].abs()));
            sminoa = sminoa.min(mu);
            if sminoa == 0.0 { break }
        }
    }
    sminoa /= (n as f64).sqrt();
    let thresh = (tol * sminoa).max(maxitr as f64 * (n as f64 * (n as f64 * unfl)));
    let maxitdivn = maxitr * n;
    let (mut iterdivn, mut iter) = (0usize, -1i64);
    let (mut oldll, mut oldm) = (0usize, 0usize);
    let mut first = true;
    let mut idir = 0;
    let mut m = n;
    let mut work: Vec<(f64, f64, f64, f64)> = vec![(1.0, 0.0, 1.0, 0.0); n + 1];
    let mut guard = 0usize;
    while m > 1 {
        guard += 1;
        if guard > 100 * n + 1000 { return false }
        if iter >= n as i64 { iter -= n as i64; iterdivn += 1; if iterdivn >= maxitdivn { return false } }
        let mut smax = d[m].abs();
        let mut ll = 0;
        let mut split = false;
        for lll in 1..m {
            let l = m - lll;
            let abss = d[l].abs();
            let abse = e[l].abs();
            if abse <= thresh { split = true; ll = l; break }
            smax = smax.max(abss).max(abse);
        }
        if split {
            e[ll] = 0.0;
            if ll == m - 1 { m -= 1; continue }
        }
        ll += 1;
        if ll == m - 1 {
            let (sigmn, sigmx, sinr, cosr, sinl, cosl) = lasv2(d[m - 1], e[m - 1], d[m]);
            d[m - 1] = sigmx;
            e[m - 1] = 0.0;
            d[m] = sigmn;
            drot_rows(vt, m - 2, m - 1, cosr, sinr);
            drot_cols(u, m - 2, m - 1, cosl, sinl);
            m -= 2;
            continue;
        }
        if first || ll > oldm || m < oldll {
            idir = if d[ll].abs() >= d[m].abs() { 1 } else { 2 };
        }
        first = false;
        let smin;
        if idir == 1 {
            if e[m - 1].abs() <= tol * d[m].abs() { e[m - 1] = 0.0; continue }
            let mut mu = d[ll].abs();
            let mut low = mu;
            let mut again = false;
            for lll in ll..m {
                if e[lll].abs() <= tol * mu { e[lll] = 0.0; again = true; break }
                mu = d[lll + 1].abs() * (mu / (mu + e[lll].abs()));
                low = low.min(mu);
            }
            if again { continue }
            smin = low;
        } else {
            if e[ll].abs() <= tol * d[ll].abs() { e[ll] = 0.0; continue }
            let mut mu = d[m].abs();
            let mut low = mu;
            let mut again = false;
            for lll in (ll..m).rev() {
                if e[lll].abs() <= tol * mu { e[lll] = 0.0; again = true; break }
                mu = d[lll].abs() * (mu / (mu + e[lll].abs()));
                low = low.min(mu);
            }
            if again { continue }
            smin = low;
        }
        oldll = ll;
        oldm = m;
        let mut shift = 0.0;
        if !(n as f64 * tol * (smin / smax) <= EPS.max(0.01 * tol)) {
            let sll;
            if idir == 1 { sll = d[ll].abs(); shift = las2(d[m - 1], e[m - 1], d[m]).0 } else { sll = d[m].abs(); shift = las2(d[ll], e[ll], d[ll + 1]).0 }
            if sll > 0.0 && (shift / sll).powi(2) < EPS { shift = 0.0 }
        }
        iter += (m - ll) as i64;
        let sign = |x: f64| 1f64.copysign(x);
        if shift == 0.0 {
            if idir == 1 {
                let (mut cs, mut oldcs, mut oldsn) = (1.0, 1.0, 0.0);
                for i in ll..m {
                    let (c, sn, r) = lartg(d[i] * cs, e[i]);
                    cs = c;
                    if i > ll { e[i - 1] = oldsn * r }
                    let (c2, s2, r2) = lartg(oldcs * r, d[i + 1] * sn);
                    oldcs = c2;
                    oldsn = s2;
                    d[i] = r2;
                    work[i - ll] = (cs, sn, oldcs, oldsn);
                }
                let h = d[m] * cs;
                d[m] = h * oldcs;
                e[m - 1] = h * oldsn;
                for (k, i) in (ll..m).enumerate() { rot_rows(vt, i - 1, work[k].0, work[k].1) }
                for (k, i) in (ll..m).enumerate() { rot_cols(u, i - 1, work[k].2, work[k].3) }
                if e[m - 1].abs() <= thresh { e[m - 1] = 0.0 }
            } else {
                let (mut cs, mut oldcs, mut oldsn) = (1.0, 1.0, 0.0);
                for i in (ll + 1..=m).rev() {
                    let (c, sn, r) = lartg(d[i] * cs, e[i - 1]);
                    cs = c;
                    if i < m { e[i] = oldsn * r }
                    let (c2, s2, r2) = lartg(oldcs * r, d[i - 1] * sn);
                    oldcs = c2;
                    oldsn = s2;
                    d[i] = r2;
                    work[i - ll - 1] = (cs, -sn, oldcs, -oldsn);
                }
                let h = d[ll] * cs;
                d[ll] = h * oldcs;
                e[ll] = h * oldsn;
                for i in (ll..m).rev() { rot_rows(vt, i - 1, work[i - ll].2, work[i - ll].3) }
                for i in (ll..m).rev() { rot_cols(u, i - 1, work[i - ll].0, work[i - ll].1) }
                if e[ll].abs() <= thresh { e[ll] = 0.0 }
            }
        } else if idir == 1 {
            let mut f = (d[ll].abs() - shift) * (sign(d[ll]) + shift / d[ll]);
            let mut g = e[ll];
            for i in ll..m {
                let (cosr, sinr, r) = lartg(f, g);
                if i > ll { e[i - 1] = r }
                f = cosr * d[i] + sinr * e[i];
                e[i] = cosr * e[i] - sinr * d[i];
                g = sinr * d[i + 1];
                d[i + 1] *= cosr;
                let (cosl, sinl, r) = lartg(f, g);
                d[i] = r;
                f = cosl * e[i] + sinl * d[i + 1];
                d[i + 1] = cosl * d[i + 1] - sinl * e[i];
                if i < m - 1 { g = sinl * e[i + 1]; e[i + 1] *= cosl }
                work[i - ll] = (cosr, sinr, cosl, sinl);
            }
            e[m - 1] = f;
            for (k, i) in (ll..m).enumerate() { rot_rows(vt, i - 1, work[k].0, work[k].1) }
            for (k, i) in (ll..m).enumerate() { rot_cols(u, i - 1, work[k].2, work[k].3) }
            if e[m - 1].abs() <= thresh { e[m - 1] = 0.0 }
        } else {
            let mut f = (d[m].abs() - shift) * (sign(d[m]) + shift / d[m]);
            let mut g = e[m - 1];
            for i in (ll + 1..=m).rev() {
                let (cosr, sinr, r) = lartg(f, g);
                if i < m { e[i] = r }
                f = cosr * d[i] + sinr * e[i - 1];
                e[i - 1] = cosr * e[i - 1] - sinr * d[i];
                g = sinr * d[i - 1];
                d[i - 1] *= cosr;
                let (cosl, sinl, r) = lartg(f, g);
                d[i] = r;
                f = cosl * e[i - 1] + sinl * d[i - 1];
                d[i - 1] = cosl * d[i - 1] - sinl * e[i - 1];
                if i > ll + 1 { g = sinl * e[i - 2]; e[i - 2] *= cosl }
                work[i - ll - 1] = (cosr, -sinr, cosl, -sinl);
            }
            e[ll] = f;
            if e[ll].abs() <= thresh { e[ll] = 0.0 }
            for i in (ll..m).rev() { rot_rows(vt, i - 1, work[i - ll].2, work[i - ll].3) }
            for i in (ll..m).rev() { rot_cols(u, i - 1, work[i - ll].0, work[i - ll].1) }
        }
    }
    true
}

/// The SVD of a bidiagonal matrix as `dbdsdc` returns it for small sizes: (s, U, VT), largest first.
fn bidiagonal_svd(d0: &[f64], e0: &[f64], lower: bool) -> Option<(Vec<f64>, Mat, Mat)> {
    let n = d0.len();
    let (mut u, mut vt) = (Mat::eye(n, n), Mat::eye(n, n));
    if n == 1 {
        if d0[0] < 0.0 { u.set(0, 0, -1.0) }
        return Some((vec![d0[0].abs()], u, vt));
    }
    let mut d: Vec<f64> = std::iter::once(0.0).chain(d0.iter().copied()).collect();
    let mut e: Vec<f64> = std::iter::once(0.0).chain(e0.iter().copied()).chain(std::iter::once(0.0)).collect();
    let mut turns = vec![];
    if lower {
        for i in 1..n {
            let (cs, sn, r) = lartg(d[i], e[i]);
            d[i] = r;
            e[i] = sn * d[i + 1];
            d[i + 1] *= cs;
            turns.push((cs, -sn));
        }
    }
    if !bdsqr(&mut d, &mut e, n, &mut vt, &mut u) { return None }
    let mut s = d.split_off(1);
    // positive values, in decreasing order
    for i in 0..n { if s[i] < 0.0 { s[i] = -s[i]; for k in 0..n { let x = vt.at(i, k); vt.set(i, k, -x) } } }
    for i in 0..n - 1 {
        let (mut low, mut smin) = (0, s[0]);
        for j in 1..n - i { if s[j] <= smin { low = j; smin = s[j] } }
        if low != n - 1 - i { swap_pair(&mut s, &mut vt, &mut u, low, n - 1 - i) }
    }
    // dlasdq orders them upwards, then dbdsdc downwards again: ties change places
    for i in 0..n {
        let mut low = i;
        for j in i + 1..n { if s[j] < s[low] { low = j } }
        if low != i { swap_pair(&mut s, &mut vt, &mut u, low, i) }
    }
    for i in 0..n - 1 {
        let mut high = i;
        for j in i + 1..n { if s[j] > s[high] { high = j } }
        if high != i { swap_pair(&mut s, &mut vt, &mut u, high, i) }
    }
    for i in (0..turns.len()).rev() { rot_rows(&mut u, i, turns[i].0, turns[i].1) }
    Some((s, u, vt))
}

/// `[[a, 0], [0, I]]` cut to r×c.
fn embed(a: &Mat, r: usize, c: usize) -> Mat {
    let mut out = Mat::eye(r, c);
    for i in 0..a.r.min(r) { for j in 0..a.c.min(c) { out.set(i, j, a.at(i, j)) } }
    for i in 0..a.r.min(r) { for j in a.c..c { out.set(i, j, 0.0) } }
    for i in a.r..r { for j in 0..a.c.min(c) { out.set(i, j, 0.0) } }
    out
}

/// Bidiagonalise and solve: (s, U of m×qc, VT of pr×n).
fn direct(mut a: Mat, full: bool) -> Option<(Vec<f64>, Mat, Mat)> {
    let (m, n) = (a.r, a.c);
    let k = m.min(n);
    let (d, e, q, p) = bidiagonal(&mut a);
    let (s, ub, vtb) = bidiagonal_svd(&d, &e, m < n)?;
    let mut u = embed(&ub, m, if full { m } else { k });
    for h in q.iter().rev() { u.left(&h.v, h.tau, h.at, 0) }
    let mut vt = embed(&vtb, if full { n } else { k }, n);
    for g in p.iter().rev() { vt.right(&g.v, g.tau, 0, g.at) }
    Some((s, u, vt))
}

/// The SVD of a real r×c matrix: (U, s, VT), thin unless `full`. None when it does not converge.
pub fn svd(a: &[f64], r: usize, c: usize, full: bool) -> Option<(Vec<f64>, Vec<f64>, Vec<f64>)> {
    let k = r.min(c);
    let a = Mat { d: a.to_vec(), r, c };
    if k == 0 { return Some((Mat::eye(r, if full { r } else { 0 }).d, vec![], Mat::eye(if full { c } else { 0 }, c).d)) }
    // `dgesdd` scales a matrix of extreme size before working on it
    let big = a.d.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    if !big.is_finite() { return None }
    let scale = if big != 0.0 && (big < 1e-140 || big > 1e140) { 1.0 / big } else { 1.0 };
    let mut a = a;
    if scale != 1.0 { for x in a.d.iter_mut() { *x *= scale } }
    let tall = r > c && r >= k * 11 / 6;
    let wide = c > r && c >= k * 11 / 6;
    let (mut s, u, vt) = if tall {
        // QR first, then the SVD of the triangle
        let mut t = a;
        let q = qr(&mut t);
        let top = embed(&t, k, k);
        let (s, ur, vt) = direct(top, false)?;
        let mut u = embed(&ur, r, if full { r } else { k });
        for h in q.iter().rev() { u.left(&h.v, h.tau, h.at, 0) }
        (s, u, vt)
    } else if wide {
        // LQ first: the QR of the transpose
        let mut t = a.transposed();
        let q = qr(&mut t);
        let low = embed(&t, k, k).transposed();
        let (s, u, vl) = direct(low, false)?;
        let mut vt = embed(&vl, if full { c } else { k }, c);
        for h in q.iter().rev() { vt.right(&h.v, h.tau, 0, h.at) }
        (s, u, vt)
    } else {
        direct(a, full)?
    };
    if scale != 1.0 { for x in s.iter_mut() { *x /= scale } }
    Some((u.d, s, vt.d))
}
