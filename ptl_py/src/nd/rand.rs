//! numpy's two generators: the legacy MT19937 `RandomState` and PCG64 `Generator`.
//! A generator's state lives in a `uint64` array owned by the Python object.
use super::zig::*;
use super::*;
use crate::mt::Mt;

const PCG_MULT: u128 = 0x2360ed051fc65da4_4385df649fccf645;

enum Source { Mt { mt: Mt, has: bool, gauss: f64 }, Pcg { state: u128, inc: u128, has: bool, word: u32 } }

/// The 627-word state `RandomState.seed(seed)` produces.
pub fn mt_seed(seed: u32) -> Vec<u64> {
    let mut s = vec![0u64; 627];
    let mut x = seed;
    for (pos, w) in s.iter_mut().take(624).enumerate() {
        *w = x as u64;
        x = 1812433253u32.wrapping_mul(x ^ (x >> 30)).wrapping_add(pos as u32 + 1);
    }
    s[624] = 624;
    s
}
pub fn mt_seed_array(key: &[u32]) -> Vec<u64> {
    let mt = Mt::seed_u32s(key);
    let (words, _) = mt.state();
    let mut s: Vec<u64> = words.iter().map(|w| *w as u64).collect();
    s.extend([624, 0, 0]);
    s
}
/// `SeedSequence(entropy).generate_state` followed by PCG64's own seeding.
pub fn pcg_seed(entropy: &[u32]) -> Vec<u64> {
    const MULT_A: u32 = 0x931e8875;
    const MULT_B: u32 = 0x58f38ded;
    let mut hc: u32 = 0x43b0d7e5;
    let mut hashmix = |v: u32| {
        let mut v = v ^ hc;
        hc = hc.wrapping_mul(MULT_A);
        v = v.wrapping_mul(hc);
        v ^ (v >> 16)
    };
    let mix = |x: u32, y: u32| { let r = x.wrapping_mul(0xca01f9dd).wrapping_sub(y.wrapping_mul(0x4973f715)); r ^ (r >> 16) };
    let mut pool = [0u32; 4];
    for (i, p) in pool.iter_mut().enumerate() { *p = hashmix(entropy.get(i).copied().unwrap_or(0)) }
    for i in 0..4 { for j in 0..4 { if i != j { let h = hashmix(pool[i]); pool[j] = mix(pool[j], h) } } }
    for &e in entropy.iter().skip(4) { for j in 0..4 { let h = hashmix(e); pool[j] = mix(pool[j], h) } }
    let mut hc: u32 = 0x8b51f9dd;
    let words: Vec<u32> = (0..8).map(|i| {
        let mut d = pool[i % 4] ^ hc;
        hc = hc.wrapping_mul(MULT_B);
        d = d.wrapping_mul(hc);
        d ^ (d >> 16)
    }).collect();
    let v: Vec<u64> = words.chunks(2).map(|c| c[0] as u64 | (c[1] as u64) << 32).collect();
    let initstate = (v[0] as u128) << 64 | v[1] as u128;
    let inc = ((v[2] as u128) << 64 | v[3] as u128) << 1 | 1;
    let state = inc.wrapping_add(initstate).wrapping_mul(PCG_MULT).wrapping_add(inc);
    vec![(state >> 64) as u64, state as u64, (inc >> 64) as u64, inc as u64, 0, 0]
}

impl Source {
    fn load(s: &[u64]) -> Option<Source> {
        match s.len() {
            627 => {
                let words: Vec<u32> = s[..624].iter().map(|w| *w as u32).collect();
                Some(Source::Mt { mt: Mt::from_state(&words, (s[624] as usize).min(624))?, has: s[625] != 0, gauss: f64::from_bits(s[626]) })
            }
            6 => Some(Source::Pcg { state: (s[0] as u128) << 64 | s[1] as u128, inc: (s[2] as u128) << 64 | s[3] as u128, has: s[4] != 0, word: s[5] as u32 }),
            _ => None,
        }
    }
    fn store(&self, s: &mut [u64]) {
        match self {
            Source::Mt { mt, has, gauss } => {
                let (words, i) = mt.state();
                for (a, b) in s.iter_mut().zip(words.iter()) { *a = *b as u64 }
                s[624] = i as u64;
                s[625] = *has as u64;
                s[626] = gauss.to_bits();
            }
            Source::Pcg { state, has, word, .. } => { s[0] = (*state >> 64) as u64; s[1] = *state as u64; s[4] = *has as u64; s[5] = *word as u64 }
        }
    }
    fn legacy(&self) -> bool { matches!(self, Source::Mt { .. }) }
    fn u64(&mut self) -> u64 {
        match self {
            Source::Mt { mt, .. } => { let hi = mt.next_u32() as u64; hi << 32 | mt.next_u32() as u64 }
            Source::Pcg { state, inc, .. } => {
                *state = state.wrapping_mul(PCG_MULT).wrapping_add(*inc);
                let x = (*state >> 64) as u64 ^ *state as u64;
                x.rotate_right((*state >> 122) as u32)
            }
        }
    }
    fn u32(&mut self) -> u32 {
        if let Source::Mt { mt, .. } = self { return mt.next_u32() }
        if let Source::Pcg { has, word, .. } = self { if *has { *has = false; return *word } }
        let x = self.u64();
        if let Source::Pcg { has, word, .. } = self { *has = true; *word = (x >> 32) as u32 }
        x as u32
    }
    fn double(&mut self) -> f64 {
        match self {
            Source::Mt { mt, .. } => mt.random(),
            _ => (self.u64() >> 11) as f64 * (1.0 / 9007199254740992.0),
        }
    }
    fn gauss(&mut self) -> f64 {
        if self.legacy() {
            if let Source::Mt { has, gauss, .. } = self { if *has { *has = false; return std::mem::take(gauss) } }
            loop {
                let x1 = 2.0 * self.double() - 1.0;
                let x2 = 2.0 * self.double() - 1.0;
                let r2 = x1 * x1 + x2 * x2;
                if r2 >= 1.0 || r2 == 0.0 { continue }
                let f = (-2.0 * r2.ln() / r2).sqrt();
                if let Source::Mt { has, gauss, .. } = self { *has = true; *gauss = f * x1 }
                return f * x2;
            }
        }
        loop {
            let r = self.u64();
            let idx = (r & 0xff) as usize;
            let r = r >> 8;
            let negative = r & 1 != 0;
            let rabs = (r >> 1) & 0x000fffffffffffff;
            let mut x = rabs as f64 * f64::from_bits(WI[idx]);
            if negative { x = -x }
            if rabs < KI[idx] { return x }
            if idx == 0 {
                const R0: f64 = 3.6541528853610088;
                loop {
                    let xx = -0.27366123732975828 * (-self.double()).ln_1p();
                    let yy = -(-self.double()).ln_1p();
                    if yy + yy > xx * xx { return if (rabs >> 8) & 1 != 0 { -(R0 + xx) } else { R0 + xx } }
                }
            }
            let (a, b) = (f64::from_bits(FI[idx - 1]), f64::from_bits(FI[idx]));
            if (a - b) * self.double() + b < (-0.5 * x * x).exp() { return x }
        }
    }
    fn exponential(&mut self) -> f64 {
        if self.legacy() { return -(1.0 - self.double()).ln() }
        loop {
            let ri = self.u64() >> 3;
            let idx = (ri & 0xff) as usize;
            let ri = ri >> 8;
            let x = ri as f64 * f64::from_bits(WE[idx]);
            if ri < KE[idx] { return x }
            if idx == 0 { return 7.69711747013104972 - (-self.double()).ln_1p() }
            let (a, b) = (f64::from_bits(FE[idx - 1]), f64::from_bits(FE[idx]));
            if (a - b) * self.double() + b < (-x).exp() { return x }
        }
    }
    /// Uniform in `0..=max` by masked rejection.
    fn interval(&mut self, max: u64) -> u64 {
        if max == 0 { return 0 }
        let mask = u64::MAX >> max.leading_zeros();
        loop {
            let v = if max <= 0xffffffff { self.u32() as u64 & mask } else { self.u64() & mask };
            if v <= max { return v }
        }
    }
    /// Uniform in `0..=rng`: masked rejection for the legacy generator, Lemire's method for PCG64.
    fn bounded(&mut self, rng: u64) -> u64 {
        if rng == 0 { return 0 }
        if rng == 0xffffffff { return self.u32() as u64 }
        if rng == u64::MAX { return self.u64() }
        if self.legacy() { return self.interval(rng) }
        self.lemire(rng)
    }
    /// `n` values in `0..=rng` for a type of `bits` bits (1, 8 or 16): one 32-bit draw gives several.
    fn small(&mut self, bits: u32, rng: u32, n: usize) -> Vec<i64> {
        if rng == 0 { return vec![0; n] }
        let full = (1u32 << bits) - 1;
        let (mut word, mut left) = (0u32, 0u32);
        let mut next = |me: &mut Self| {
            if left == 0 { word = me.u32(); left = 32 / bits - 1 } else { word >>= bits; left -= 1 }
            word & full
        };
        let mask = u32::MAX >> rng.leading_zeros();
        (0..n).map(|_| i64::from(
            if rng == full { next(self) }
            else if self.legacy() { loop { let v = next(self) & mask; if v <= rng { break v } } }
            else {
                let k = rng + 1;
                let mut m = next(self) * k;
                if m & full < k { let low = (full - rng) % k; while m & full < low { m = next(self) * k } }
                m >> bits
            }
        )).collect()
    }
    fn lemire(&mut self, rng: u64) -> u64 {
        if rng == 0 { return 0 }
        if rng == 0xffffffff { return self.u32() as u64 }
        if rng == u64::MAX { return self.u64() }
        if rng < 0xffffffff {
            let n = rng as u32 + 1;
            let mut m = self.u32() as u64 * n as u64;
            if (m as u32) < n {
                let threshold = (u32::MAX - rng as u32) % n;
                while (m as u32) < threshold { m = self.u32() as u64 * n as u64 }
            }
            return m >> 32;
        }
        let n = rng + 1;
        let mut m = self.u64() as u128 * n as u128;
        if (m as u64) < n {
            let threshold = (u64::MAX - rng) % n;
            while (m as u64) < threshold { m = self.u64() as u128 * n as u128 }
        }
        (m >> 64) as u64
    }
    fn poisson(&mut self, lam: f64) -> i64 {
        if lam == 0.0 { return 0 }
        if lam < 10.0 {
            let target = (-lam).exp();
            let (mut x, mut prod) = (0, 1.0);
            loop {
                prod *= self.double();
                if prod > target { x += 1 } else { return x }
            }
        }
        let slam = lam.sqrt();
        let loglam = lam.ln();
        let b = 0.931 + 2.53 * slam;
        let a = -0.059 + 0.02483 * b;
        let invalpha = 1.1239 + 1.1328 / (b - 3.4);
        let vr = 0.9277 - 3.6224 / (b - 2.0);
        loop {
            let u = self.double() - 0.5;
            let v = self.double();
            let us = 0.5 - u.abs();
            let k = ((2.0 * a / us + b) * u + lam + 0.43).floor();
            if us >= 0.07 && v <= vr { return k as i64 }
            if k < 0.0 || (us < 0.013 && v > us) { continue }
            if v.ln() + invalpha.ln() - (a / (us * us) + b).ln() <= -lam + k * loglam - libm::lgamma(k + 1.0) { return k as i64 }
        }
    }
    fn binomial(&mut self, n: i64, p: f64) -> i64 {
        if n == 0 || p == 0.0 { return 0 }
        let flip = p > 0.5;
        let p = if flip { 1.0 - p } else { p };
        let r = if p * n as f64 <= 30.0 { self.binomial_inversion(n, p) } else { self.binomial_btpe(n, p) };
        if flip { n - r } else { r }
    }
    fn binomial_inversion(&mut self, n: i64, p: f64) -> i64 {
        let q = 1.0 - p;
        let qn = (n as f64 * q.ln()).exp();
        let np = n as f64 * p;
        let bound = (n as f64).min(np + 10.0 * (np * q + 1.0).sqrt()) as i64;
        let (mut x, mut px, mut u) = (0i64, qn, self.double());
        while u > px {
            x += 1;
            if x > bound { x = 0; px = qn; u = self.double() } else {
                u -= px;
                px = ((n - x + 1) as f64 * p * px) / (x as f64 * q);
            }
        }
        x
    }
    /// Kachitvichyanukul and Schmeiser's BTPE (p <= 0.5, n p > 30).
    fn binomial_btpe(&mut self, n: i64, p: f64) -> i64 {
        let nf = n as f64;
        let r = p.min(1.0 - p);
        let q = 1.0 - r;
        let fm = nf * r + r;
        let m = fm.floor() as i64;
        let mf = m as f64;
        let p1 = (2.195 * (nf * r * q).sqrt() - 4.6 * q).floor() + 0.5;
        let xm = mf + 0.5;
        let xl = xm - p1;
        let xr = xm + p1;
        let c = 0.134 + 20.5 / (15.3 + mf);
        let a = (fm - xl) / (fm - xl * r);
        let laml = a * (1.0 + a / 2.0);
        let a = (xr - fm) / (xr * q);
        let lamr = a * (1.0 + a / 2.0);
        let p2 = p1 * (1.0 + 2.0 * c);
        let p3 = p2 + c / laml;
        let p4 = p3 + c / lamr;
        let nrq = nf * r * q;
        loop {
            let u = self.double() * p4;
            let mut v = self.double();
            let y: i64;
            if u <= p1 { return (xm - p1 * v + u).floor() as i64 }
            if u <= p2 {
                let x = xl + (u - p1) / c;
                v = v * c + 1.0 - (mf - x + 0.5).abs() / p1;
                if v > 1.0 { continue }
                y = x.floor() as i64;
            } else if u <= p3 {
                y = (xl + v.ln() / laml).floor() as i64;
                if y < 0 || v == 0.0 { continue }
                v *= (u - p2) * laml;
            } else {
                y = (xr - v.ln() / lamr).floor() as i64;
                if y > n || v == 0.0 { continue }
                v *= (u - p3) * lamr;
            }
            let k = (y - m).abs();
            let kf = k as f64;
            if !(k > 20 && kf < nrq / 2.0 - 1.0) {
                let s = r / q;
                let a = s * (nf + 1.0);
                let mut f = 1.0;
                if m < y { for i in m + 1..=y { f *= a / i as f64 - s } } else if m > y { for i in y + 1..=m { f /= a / i as f64 - s } }
                if v > f { continue }
                return y;
            }
            let rho = (kf / nrq) * ((kf * (kf / 3.0 + 0.625) + 0.16666666666666666) / nrq + 0.5);
            let t = -kf * kf / (2.0 * nrq);
            let av = v.ln();
            if av < t - rho { return y }
            if av > t + rho { continue }
            let yf = y as f64;
            let x1 = yf + 1.0;
            let f1 = mf + 1.0;
            let z = nf + 1.0 - mf;
            let w = nf - yf + 1.0;
            let (x2, f2, z2, w2) = (x1 * x1, f1 * f1, z * z, w * w);
            let tail = |v: f64, v2: f64| (13680.0 - (462.0 - (132.0 - (99.0 - 140.0 / v2) / v2) / v2) / v2) / v / 166320.0;
            if av > xm * (f1 / x1).ln() + (nf - mf + 0.5) * (z / w).ln() + (yf - mf) * (w * r / (x1 * q)).ln() + tail(f1, f2) + tail(z, z2) + tail(x1, x2) + tail(w, w2) { continue }
            return y;
        }
    }
}

/// Run `f` on the generator stored in `state`.
fn with<T>(vm: &mut Vm, state: &Nd, f: impl FnOnce(&mut Vm, &mut Draws) -> R<T>) -> R<T> {
    let words = state.u(vm)?;
    let Some(src) = Source::load(&words) else { return vm.value_err("state is not a legal bit generator state") };
    let mut d = Draws(src);
    let r = f(vm, &mut d);
    let mut words = words;
    d.0.store(&mut words);
    let data = Data::U64(words);
    state.buf.borrow_mut().scatter(state.offsets(), &data);
    r
}
pub struct Draws(Source);

/// `n` draws of the distribution `kind`.
pub fn draw(vm: &mut Vm, state: &Nd, kind: &str, n: usize, a: &Val, b: &Val) -> R<Nd> {
    let shape = vec![n];
    checked_size(vm, &shape)?;
    budget(vm, Dt::F64, n)?;
    // the generators cost more than a plain element
    vm.tick(n as u64)?;
    let floats = |d: Vec<f64>| Nd::new(Dt::F64, vec![d.len()], Data::F64(d));
    let ints = |d: Vec<i64>| Nd::new(Dt::I64, vec![d.len()], Data::I64(d));
    Ok(match kind {
        "double" => with(vm, state, |_, d| Ok(floats((0..n).map(|_| d.0.double()).collect())))?,
        "float" => with(vm, state, |_, d| Ok(floats((0..n).map(|_| f64::from(d.0.u32() >> 8) / 16777216.0).collect())))?,
        "int1" | "int8" | "int16" => {
            let bits = kind[3..].parse().unwrap_or(8);
            let (lo, hi) = (vm.index(a)?, vm.index(b)?);
            let Some(rng) = hi.checked_sub(lo).filter(|r| (1..=1 << bits).contains(r)) else { return vm.value_err("low >= high") };
            with(vm, state, |_, d| { let mut v = d.0.small(bits, rng as u32 - 1, n); for x in &mut v { *x += lo } Ok(ints(v)) })?
        }
        "gauss" => with(vm, state, |_, d| Ok(floats((0..n).map(|_| d.0.gauss()).collect())))?,
        "exp" => with(vm, state, |_, d| Ok(floats((0..n).map(|_| d.0.exponential()).collect())))?,
        "int" => {
            // [a, b) within the signed 64-bit range
            let (lo, hi) = (vm.to_f64(a)?, vm.to_f64(b)?);
            if lo < -9.223372036854775808e18 { return vm.value_err("low is out of bounds for int64") }
            if hi > 9.223372036854775808e18 { return vm.value_err("high is out of bounds for int64") }
            let lo = vm.index(a)?;
            let top = match b { Val::Big(x) => x.to_i64().map_or(i64::MAX, |v| v - 1), v => { let h = vm.index(v)?; if h <= lo { return vm.value_err("low >= high") } h - 1 } };
            let rng = (top as u64).wrapping_sub(lo as u64);
            with(vm, state, |_, d| Ok(ints((0..n).map(|_| lo.wrapping_add(d.0.bounded(rng) as i64)).collect())))?
        }
        "perm" => {
            // Fisher-Yates over `a` items; `n` must equal it
            let mut v: Vec<i64> = (0..n as i64).collect();
            with(vm, state, |_, d| { for i in (1..n).rev() { let j = d.0.interval(i as u64) as usize; v.swap(i, j) } Ok(()) })?;
            ints(v)
        }
        "floyd" => {
            // `n` distinct values out of `a`, as Generator.choice without replacement
            let pop = vm.index(a)?.max(0) as usize;
            if n > pop { return vm.value_err("Cannot take a larger sample than population when replace is False") }
            if pop > 10000 && n > pop / 50 {
                budget(vm, Dt::I64, pop)?;
                let mut v: Vec<i64> = (0..pop as i64).collect();
                let first = (pop - n).max(1);
                with(vm, state, |_, d| { for i in (first..pop).rev() { let j = d.0.lemire(i as u64) as usize; v.swap(i, j) } Ok(()) })?;
                ints(v.split_off(pop - n))
            } else {
                let size = (1.2 * n as f64) as u64;
                let mask = if size == 0 { 0 } else { u64::MAX >> size.leading_zeros() };
                budget(vm, Dt::I64, mask as usize + 1 + n)?;
                let mut set = vec![u64::MAX; mask as usize + 1];
                let mut out = Vec::with_capacity(n);
                with(vm, state, |_, d| {
                    for j in pop - n..pop {
                        let v = d.0.lemire(j as u64);
                        let mut loc = (v & mask) as usize;
                        while set[loc] != u64::MAX && set[loc] != v { loc = (loc + 1) & mask as usize }
                        let take = if set[loc] == u64::MAX { set[loc] = v; v } else {
                            let mut loc = j & mask as usize;
                            while set[loc] != u64::MAX { loc = (loc + 1) & mask as usize }
                            set[loc] = j as u64;
                            j as u64
                        };
                        out.push(take as i64);
                    }
                    for i in (1..n).rev() { let j = d.0.lemire(i as u64) as usize; out.swap(i, j) }
                    Ok(())
                })?;
                ints(out)
            }
        }
        "poisson" => {
            let lam = from_val(vm, a, Some(Dt::F64))?.f(vm)?;
            if lam.is_empty() { return Ok(ints(vec![])) }
            if lam.iter().any(|x| !(*x >= 0.0 && *x < 9.2e18)) { return vm.value_err("lam < 0 or lam is NaN") }
            with(vm, state, |vm, d| { let mut o = Vec::with_capacity(n); for i in 0..n { let l = lam[i % lam.len()]; if l < 10.0 { vm.tick(l as u64)? } o.push(d.0.poisson(l)) } Ok(ints(o)) })?
        }
        "binomial" => {
            let count = from_val(vm, a, None)?.i(vm)?;
            let p = from_val(vm, b, Some(Dt::F64))?.f(vm)?;
            if count.is_empty() || p.is_empty() { return Ok(ints(vec![])) }
            if count.iter().any(|x| *x < 0) { return vm.value_err("n < 0") }
            if p.iter().any(|x| !(0.0..=1.0).contains(x)) { return vm.value_err("p < 0, p > 1 or p is NaN") }
            with(vm, state, |vm, d| {
                let mut o = Vec::with_capacity(n);
                for i in 0..n {
                    let (k, q) = (count[i % count.len()], p[i % p.len()]);
                    vm.tick((k as f64 * q.min(1.0 - q)).min(1e9) as u64 / 8 + 1)?;
                    o.push(d.0.binomial(k.min(1 << 52), q));
                }
                Ok(ints(o))
            })?
        }
        _ => return vm.value_err("unknown distribution"),
    })
}
