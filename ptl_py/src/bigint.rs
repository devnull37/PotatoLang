//! Arbitrary-precision signed integers with Python `int` semantics.
//!
//! Values that fit in an `i64` are stored inline (no heap use). Larger values are
//! a sign and a little-endian `u64` magnitude.
//!
//! Memory guard: `pow`, `shl` and parsing never build a result of more than
//! `MAX_BITS` bits. `pow`/`shl` then give 0, so a caller that can reach such
//! sizes must use `checked_pow`/`checked_shl`. Time and memory metering of large
//! `mul`, `pow` and `modpow` calls is the caller's job (see `size_bytes`).

use std::cmp::Ordering;
use std::fmt;

/// Largest number of bits `pow`, `shl` and `parse` will build (32 MiB).
pub const MAX_BITS: u64 = 1 << 28;

/// Operands with fewer limbs than this use schoolbook multiplication.
const KARATSUBA: usize = 32;

/// CPython's hash modulus (2^61 - 1).
const HASH_P: u64 = (1 << 61) - 1;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct BigInt(Repr);

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Repr {
    /// Every value in the i64 range uses this form.
    Small(i64),
    /// Values outside the i64 range; `mag` has no high zero limbs.
    Big { neg: bool, mag: Vec<u64> },
}

// ---------------------------------------------------------------------------
// Magnitude helpers (little-endian limbs, no high zero limbs on input).
// ---------------------------------------------------------------------------

fn trim(v: &mut Vec<u64>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

fn trimmed(v: &[u64]) -> &[u64] {
    let mut n = v.len();
    while n > 0 && v[n - 1] == 0 {
        n -= 1;
    }
    &v[..n]
}

fn bits_of(v: &[u64]) -> u64 {
    match v.last() {
        Some(&top) => v.len() as u64 * 64 - u64::from(top.leading_zeros()),
        None => 0,
    }
}

fn cmp_mag(a: &[u64], b: &[u64]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

fn add_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut carry = false;
    for (i, &x) in a.iter().enumerate() {
        let y = b.get(i).copied().unwrap_or(0);
        let (s1, c1) = x.overflowing_add(y);
        let (s2, c2) = s1.overflowing_add(u64::from(carry));
        out.push(s2);
        carry = c1 | c2;
    }
    if carry {
        out.push(1);
    }
    out
}

/// `a -= b`, requires `a >= b` as numbers.
fn sub_in_place(a: &mut [u64], b: &[u64]) {
    let mut borrow = false;
    for (i, x) in a.iter_mut().enumerate() {
        if i >= b.len() && !borrow {
            break;
        }
        let y = b.get(i).copied().unwrap_or(0);
        let (d1, c1) = x.overflowing_sub(y);
        let (d2, c2) = d1.overflowing_sub(u64::from(borrow));
        *x = d2;
        borrow = c1 | c2;
    }
}

/// `a - b` for `a >= b`.
fn sub_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut out = a.to_vec();
    sub_in_place(&mut out, b);
    trim(&mut out);
    out
}

/// `out[at..] += v`; `out` must be long enough to hold the sum.
fn add_at(out: &mut [u64], at: usize, v: &[u64]) {
    let mut carry = false;
    for (i, x) in out.iter_mut().skip(at).enumerate() {
        if i >= v.len() && !carry {
            break;
        }
        let y = v.get(i).copied().unwrap_or(0);
        let (s1, c1) = x.overflowing_add(y);
        let (s2, c2) = s1.overflowing_add(u64::from(carry));
        *x = s2;
        carry = c1 | c2;
    }
}

/// `v = v * m + a`.
fn mul_add_small(v: &mut Vec<u64>, m: u64, a: u64) {
    let mut carry = a;
    for x in v.iter_mut() {
        let t = u128::from(*x) * u128::from(m) + u128::from(carry);
        *x = t as u64;
        carry = (t >> 64) as u64;
    }
    if carry != 0 {
        v.push(carry);
    }
}

/// Add the product `a * b` into `out` (which has room for `a.len() + b.len()`).
fn mul_into(out: &mut [u64], a: &[u64], b: &[u64]) {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    if b.is_empty() {
        return;
    }
    if b.len() < KARATSUBA {
        for (i, &y) in b.iter().enumerate() {
            let mut carry = 0u64;
            let row = &mut out[i..];
            for (o, &x) in row.iter_mut().zip(a.iter()) {
                let t = u128::from(x) * u128::from(y) + u128::from(*o) + u128::from(carry);
                *o = t as u64;
                carry = (t >> 64) as u64;
            }
            add_at(row, a.len(), &[carry]);
        }
        return;
    }
    if a.len() >= 2 * b.len() {
        // Unbalanced: multiply slice by slice.
        for (i, chunk) in a.chunks(b.len()).enumerate() {
            let mut t = vec![0u64; chunk.len() + b.len()];
            mul_into(&mut t, chunk, b);
            add_at(out, i * b.len(), trimmed(&t));
        }
        return;
    }
    let h = a.len() / 2;
    let (a0, a1) = (trimmed(&a[..h]), &a[h..]);
    let (b0, b1) = (trimmed(&b[..h]), &b[h..]);
    let mut z0 = vec![0u64; a0.len() + b0.len()];
    mul_into(&mut z0, a0, b0);
    let mut z2 = vec![0u64; a1.len() + b1.len()];
    mul_into(&mut z2, a1, b1);
    let sa = add_mag(a0, a1);
    let sb = add_mag(b0, b1);
    let mut z1 = vec![0u64; sa.len() + sb.len()];
    mul_into(&mut z1, &sa, &sb);
    sub_in_place(&mut z1, trimmed(&z0));
    sub_in_place(&mut z1, trimmed(&z2));
    add_at(out, 0, trimmed(&z0));
    add_at(out, h, trimmed(&z1));
    add_at(out, 2 * h, trimmed(&z2));
}

fn mul_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0u64; a.len() + b.len()];
    mul_into(&mut out, a, b);
    trim(&mut out);
    out
}

fn shl_mag(a: &[u64], n: u64) -> Vec<u64> {
    if a.is_empty() {
        return Vec::new();
    }
    let limbs = (n / 64) as usize;
    let bits = (n % 64) as u32;
    let mut out = Vec::with_capacity(limbs + a.len() + 1);
    out.resize(limbs, 0);
    if bits == 0 {
        out.extend_from_slice(a);
    } else {
        let mut carry = 0u64;
        for &x in a {
            out.push((x << bits) | carry);
            carry = x >> (64 - bits);
        }
        if carry != 0 {
            out.push(carry);
        }
    }
    out
}

/// `a >> n`, and whether any one bits were dropped.
fn shr_mag(a: &[u64], n: u64) -> (Vec<u64>, bool) {
    if n >= bits_of(a) {
        return (Vec::new(), !a.is_empty());
    }
    let limbs = (n / 64) as usize;
    let bits = (n % 64) as u32;
    let mut lost = a[..limbs].iter().any(|&x| x != 0);
    let mut out = a[limbs..].to_vec();
    if bits != 0 {
        lost |= out.first().map_or(false, |&x| x << (64 - bits) != 0);
        let len = out.len();
        for i in 0..len {
            let high = if i + 1 < len { out[i + 1] << (64 - bits) } else { 0 };
            out[i] = (out[i] >> bits) | high;
        }
        trim(&mut out);
    }
    (out, lost)
}

/// Divide by one non-zero limb.
fn divrem_limb(a: &[u64], d: u64) -> (Vec<u64>, u64) {
    let mut q = vec![0u64; a.len()];
    let mut rem = 0u64;
    if d <= u64::from(u32::MAX) {
        for i in (0..a.len()).rev() {
            let hi = (rem << 32) | (a[i] >> 32);
            let qh = hi / d;
            let lo = ((hi - qh * d) << 32) | (a[i] & 0xffff_ffff);
            let ql = lo / d;
            rem = lo - ql * d;
            q[i] = (qh << 32) | ql;
        }
    } else {
        for i in (0..a.len()).rev() {
            let cur = (u128::from(rem) << 64) | u128::from(a[i]);
            let t = cur / u128::from(d);
            rem = (cur - t * u128::from(d)) as u64;
            q[i] = t as u64;
        }
    }
    trim(&mut q);
    (q, rem)
}

/// Truncating division of magnitudes; `v` must not be empty.
fn divrem_mag(u: &[u64], v: &[u64]) -> (Vec<u64>, Vec<u64>) {
    if cmp_mag(u, v) == Ordering::Less {
        return (Vec::new(), u.to_vec());
    }
    if v.len() == 1 {
        let (q, r) = divrem_limb(u, v[0]);
        let r = if r == 0 { Vec::new() } else { vec![r] };
        return (q, r);
    }
    // Long division after normalising so the top divisor bit is set.
    let n = v.len();
    let m = u.len() - n;
    let s = v[n - 1].leading_zeros();
    let vn = shl_mag(v, u64::from(s));
    let mut un = shl_mag(u, u64::from(s));
    un.resize(u.len() + 1, 0);
    let top = u128::from(vn[n - 1]);
    let second = u128::from(vn[n - 2]);
    let mut q = vec![0u64; m + 1];
    for j in (0..=m).rev() {
        let num = (u128::from(un[j + n]) << 64) | u128::from(un[j + n - 1]);
        let mut qhat = num / top;
        let mut rhat = num - qhat * top;
        while (qhat >> 64) != 0 || qhat * second > ((rhat << 64) | u128::from(un[j + n - 2])) {
            qhat -= 1;
            rhat += top;
            if (rhat >> 64) != 0 {
                break;
            }
        }
        let mut qd = qhat as u64;
        // un[j..=j+n] -= qd * vn
        let mut carry = 0u64;
        let mut borrow = false;
        for i in 0..n {
            let p = u128::from(qd) * u128::from(vn[i]) + u128::from(carry);
            carry = (p >> 64) as u64;
            let (d1, c1) = un[j + i].overflowing_sub(p as u64);
            let (d2, c2) = d1.overflowing_sub(u64::from(borrow));
            un[j + i] = d2;
            borrow = c1 | c2;
        }
        let (d1, c1) = un[j + n].overflowing_sub(carry);
        let (d2, c2) = d1.overflowing_sub(u64::from(borrow));
        un[j + n] = d2;
        if c1 | c2 {
            // The estimate was one too large: add the divisor back.
            qd = qd.wrapping_sub(1);
            let mut c = false;
            for i in 0..n {
                let (s1, k1) = un[j + i].overflowing_add(vn[i]);
                let (s2, k2) = s1.overflowing_add(u64::from(c));
                un[j + i] = s2;
                c = k1 | k2;
            }
            un[j + n] = un[j + n].wrapping_add(u64::from(c));
        }
        q[j] = qd;
    }
    trim(&mut q);
    un.truncate(n);
    trim(&mut un);
    let (r, _) = shr_mag(&un, u64::from(s));
    (q, r)
}

/// Two's complement of a sign-magnitude number, sign extended to `len` limbs.
fn twos(neg: bool, mag: &[u64], len: usize) -> Vec<u64> {
    let mut out = vec![0u64; len];
    out[..mag.len()].copy_from_slice(mag);
    if neg {
        negate_twos(&mut out);
    }
    out
}

fn negate_twos(v: &mut [u64]) {
    let mut carry = true;
    for x in v.iter_mut() {
        let (s, c) = (!*x).overflowing_add(u64::from(carry));
        *x = s;
        carry = c;
    }
}

/// Largest power `radix^k` that fits in `limit`, with `k`.
fn radix_chunk(radix: u64, limit: u64) -> (u64, usize) {
    let mut p = radix;
    let mut k = 1usize;
    while let Some(n) = p.checked_mul(radix) {
        if n > limit {
            break;
        }
        p = n;
        k += 1;
    }
    (p, k)
}

const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// Divide `v` in place by `d < 2^32`, giving the remainder.
#[inline(always)]
fn divide_halves(v: &mut [u64], d: u64) -> u64 {
    let mut rem = 0u64;
    for x in v.iter_mut().rev() {
        let hi = (rem << 32) | (*x >> 32);
        let qh = hi / d;
        let lo = ((hi - qh * d) << 32) | (*x & 0xffff_ffff);
        let ql = lo / d;
        rem = lo - ql * d;
        *x = (qh << 32) | ql;
    }
    rem
}

/// Append the digits of `mag`, least significant first.
fn push_digits_rev(out: &mut Vec<u8>, mag: &[u64], radix: u64) {
    let mut v = mag.to_vec();
    let (chunk, k) = radix_chunk(radix, u64::from(u32::MAX));
    while v.len() > 1 {
        // The decimal divisor is a constant so it compiles to a multiply.
        let mut r = if radix == 10 {
            divide_halves(&mut v, 1_000_000_000)
        } else {
            divide_halves(&mut v, chunk)
        };
        trim(&mut v);
        for _ in 0..k {
            out.push(DIGITS[(r % radix) as usize]);
            r /= radix;
        }
    }
    let mut r = v.first().copied().unwrap_or(0);
    while r != 0 {
        out.push(DIGITS[(r % radix) as usize]);
        r /= radix;
    }
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    if a == 0 {
        return b;
    }
    if b == 0 {
        return a;
    }
    let k = (a | b).trailing_zeros();
    a >>= a.trailing_zeros();
    loop {
        b >>= b.trailing_zeros();
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        b -= a;
        if b == 0 {
            return a << k;
        }
    }
}

/// 2^e as an f64 for `-1022 <= e <= 1023`.
fn pow2(e: i64) -> f64 {
    f64::from_bits(((1023 + e).clamp(1, 2046) as u64) << 52)
}

impl BigInt {
    // -- construction -------------------------------------------------------

    /// Build from a sign and any magnitude, normalising the form.
    fn make(neg: bool, mut mag: Vec<u64>) -> BigInt {
        trim(&mut mag);
        match mag.len() {
            0 => return BigInt(Repr::Small(0)),
            1 => {
                let m = mag[0];
                if !neg && m <= i64::MAX as u64 {
                    return BigInt(Repr::Small(m as i64));
                }
                if neg && m <= 1u64 << 63 {
                    return BigInt(Repr::Small((m as i64).wrapping_neg()));
                }
            }
            _ => {}
        }
        if mag.capacity() > mag.len() * 2 + 4 {
            mag.shrink_to_fit();
        }
        BigInt(Repr::Big { neg, mag })
    }

    /// Sign and magnitude; `tmp` holds the limb of an inline value.
    fn view<'a>(&'a self, tmp: &'a mut [u64; 1]) -> (bool, &'a [u64]) {
        match &self.0 {
            Repr::Small(v) => {
                tmp[0] = v.unsigned_abs();
                let len = usize::from(*v != 0);
                (*v < 0, &tmp[..len])
            }
            Repr::Big { neg, mag } => (*neg, mag),
        }
    }

    fn small(&self) -> Option<i64> {
        match self.0 {
            Repr::Small(v) => Some(v),
            Repr::Big { .. } => None,
        }
    }

    pub fn from_i64(v: i64) -> Self {
        BigInt(Repr::Small(v))
    }

    pub fn from_i128(v: i128) -> Self {
        if let Ok(s) = i64::try_from(v) {
            return BigInt(Repr::Small(s));
        }
        let m = v.unsigned_abs();
        BigInt::make(v < 0, vec![m as u64, (m >> 64) as u64])
    }

    pub fn from_u64(v: u64) -> Self {
        match i64::try_from(v) {
            Ok(s) => BigInt(Repr::Small(s)),
            Err(_) => BigInt(Repr::Big { neg: false, mag: vec![v] }),
        }
    }

    pub fn to_i64(&self) -> Option<i64> {
        self.small()
    }

    // -- predicates ----------------------------------------------------------

    pub fn is_zero(&self) -> bool {
        self.0 == Repr::Small(0)
    }

    pub fn is_negative(&self) -> bool {
        match &self.0 {
            Repr::Small(v) => *v < 0,
            Repr::Big { neg, .. } => *neg,
        }
    }

    /// Bits in the magnitude (`int.bit_length`).
    pub fn bit_length(&self) -> u64 {
        match &self.0 {
            Repr::Small(v) => 64 - u64::from(v.unsigned_abs().leading_zeros()),
            Repr::Big { mag, .. } => bits_of(mag),
        }
    }

    /// Approximate memory used by this value.
    pub fn size_bytes(&self) -> usize {
        let heap = match &self.0 {
            Repr::Small(_) => 0,
            Repr::Big { mag, .. } => mag.capacity() * 8,
        };
        std::mem::size_of::<BigInt>() + heap
    }

    // -- text ----------------------------------------------------------------

    /// Parse `[+-]digits` in radix 2..=36. No spaces, prefixes or underscores.
    pub fn parse(digits: &str, radix: u32) -> Option<Self> {
        if !(2..=36).contains(&radix) {
            return None;
        }
        let (neg, body) = match digits.as_bytes().split_first() {
            Some((b'-', rest)) => (true, rest),
            Some((b'+', rest)) => (false, rest),
            _ => (false, digits.as_bytes()),
        };
        if body.is_empty() || !body.iter().all(|&c| (c as char).to_digit(radix).is_some()) {
            return None;
        }
        let start = body.iter().position(|&c| c != b'0').unwrap_or(body.len());
        let body = &body[start..];
        let per_digit = u64::from(32 - (radix - 1).leading_zeros());
        if (body.len() as u64).saturating_mul(per_digit) > MAX_BITS {
            return None;
        }
        let value = |c: u8| u64::from((c as char).to_digit(radix).unwrap_or(0));
        let mut mag: Vec<u64>;
        if radix.is_power_of_two() {
            let shift = radix.trailing_zeros();
            mag = Vec::with_capacity(body.len() * shift as usize / 64 + 1);
            let mut acc = 0u128;
            let mut have = 0u32;
            for &c in body.iter().rev() {
                acc |= u128::from(value(c)) << have;
                have += shift;
                if have >= 64 {
                    mag.push(acc as u64);
                    acc >>= 64;
                    have -= 64;
                }
            }
            if acc != 0 {
                mag.push(acc as u64);
            }
        } else {
            let (_, k) = radix_chunk(u64::from(radix), u64::MAX);
            mag = Vec::with_capacity(body.len() / k + 1);
            let first = body.len() % k;
            let (head, tail) = body.split_at(first);
            for chunk in std::iter::once(head).chain(tail.chunks(k)) {
                let mut v = 0u64;
                let mut m = 1u64;
                for &c in chunk {
                    v = v.wrapping_mul(u64::from(radix)).wrapping_add(value(c));
                    m = m.wrapping_mul(u64::from(radix));
                }
                mul_add_small(&mut mag, m, v);
            }
        }
        Some(BigInt::make(neg, mag))
    }

    /// Lower-case digits with a `-` prefix; empty for a radix outside 2..=36.
    pub fn to_string_radix(&self, radix: u32) -> String {
        if !(2..=36).contains(&radix) {
            return String::new();
        }
        let mut tmp = [0];
        let (neg, mag) = self.view(&mut tmp);
        if mag.is_empty() {
            return "0".to_string();
        }
        let bits = bits_of(mag);
        let per_digit = u64::from(31 - radix.leading_zeros()).max(1);
        let mut out: Vec<u8> = Vec::with_capacity((bits / per_digit) as usize + 34);
        if radix.is_power_of_two() {
            let shift = u64::from(radix.trailing_zeros());
            let mask = u64::from(radix) - 1;
            let count = (bits + shift - 1) / shift;
            for i in 0..count {
                let pos = i * shift;
                let limb = (pos / 64) as usize;
                let off = (pos % 64) as u32;
                let mut d = mag[limb] >> off;
                if off != 0 && limb + 1 < mag.len() {
                    d |= mag[limb + 1] << (64 - off);
                }
                out.push(DIGITS[(d & mask) as usize]);
            }
        } else {
            push_digits_rev(&mut out, mag, u64::from(radix));
        }
        if neg {
            out.push(b'-');
        }
        out.iter().rev().map(|&c| c as char).collect()
    }

    // -- arithmetic ----------------------------------------------------------

    fn add_signed(&self, o: &BigInt, flip: bool) -> BigInt {
        let (mut t1, mut t2) = ([0], [0]);
        let (an, am) = self.view(&mut t1);
        let (bn, bm) = o.view(&mut t2);
        let bn = bn ^ flip;
        if an == bn {
            return BigInt::make(an, add_mag(am, bm));
        }
        match cmp_mag(am, bm) {
            Ordering::Equal => BigInt::from_i64(0),
            Ordering::Greater => BigInt::make(an, sub_mag(am, bm)),
            Ordering::Less => BigInt::make(bn, sub_mag(bm, am)),
        }
    }

    pub fn add(&self, o: &Self) -> Self {
        if let (Some(a), Some(b)) = (self.small(), o.small()) {
            return BigInt::from_i128(i128::from(a) + i128::from(b));
        }
        self.add_signed(o, false)
    }

    pub fn sub(&self, o: &Self) -> Self {
        if let (Some(a), Some(b)) = (self.small(), o.small()) {
            return BigInt::from_i128(i128::from(a) - i128::from(b));
        }
        self.add_signed(o, true)
    }

    pub fn mul(&self, o: &Self) -> Self {
        if let (Some(a), Some(b)) = (self.small(), o.small()) {
            return BigInt::from_i128(i128::from(a) * i128::from(b));
        }
        let (mut t1, mut t2) = ([0], [0]);
        let (an, am) = self.view(&mut t1);
        let (bn, bm) = o.view(&mut t2);
        BigInt::make(an != bn, mul_mag(am, bm))
    }

    /// Python `divmod`: the remainder has the divisor's sign.
    pub fn divmod_floor(&self, o: &Self) -> Option<(Self, Self)> {
        if o.is_zero() {
            return None;
        }
        if let (Some(a), Some(b)) = (self.small(), o.small()) {
            if let (Some(mut q), Some(mut r)) = (a.checked_div(b), a.checked_rem(b)) {
                if r != 0 && (r < 0) != (b < 0) {
                    q -= 1;
                    r += b;
                }
                return Some((BigInt::from_i64(q), BigInt::from_i64(r)));
            }
            // i64::MIN by -1
            return Some((BigInt::from_i128(-i128::from(a)), BigInt::from_i64(0)));
        }
        let (mut t1, mut t2) = ([0], [0]);
        let (an, am) = self.view(&mut t1);
        let (bn, bm) = o.view(&mut t2);
        let (mut q, mut r) = divrem_mag(am, bm);
        if an != bn && !r.is_empty() {
            q = add_mag(&q, &[1]);
            r = sub_mag(bm, &r);
        }
        Some((BigInt::make(an != bn, q), BigInt::make(bn, r)))
    }

    pub fn neg(&self) -> Self {
        match &self.0 {
            Repr::Small(v) => BigInt::from_i128(-i128::from(*v)),
            Repr::Big { neg, mag } => BigInt::make(!*neg, mag.clone()),
        }
    }

    pub fn abs(&self) -> Self {
        if self.is_negative() {
            self.neg()
        } else {
            self.clone()
        }
    }

    /// `self ** e`, or `None` if the result would pass `MAX_BITS`.
    pub fn checked_pow(&self, e: u32) -> Option<Self> {
        if e == 0 {
            return Some(BigInt::from_i64(1));
        }
        match self.small() {
            Some(0) => return Some(BigInt::from_i64(0)),
            Some(1) => return Some(BigInt::from_i64(1)),
            Some(-1) => return Some(BigInt::from_i64(if e & 1 == 0 { 1 } else { -1 })),
            _ => {}
        }
        if (self.bit_length() - 1).saturating_mul(u64::from(e)) >= MAX_BITS {
            return None;
        }
        let mut result = self.clone();
        for i in (0..31 - e.leading_zeros()).rev() {
            result = result.mul(&result);
            if (e >> i) & 1 != 0 {
                result = result.mul(self);
            }
        }
        Some(result)
    }

    /// `self ** e` (0 if the result would pass `MAX_BITS`).
    pub fn pow(&self, e: u32) -> Self {
        self.checked_pow(e).unwrap_or_else(|| BigInt::from_i64(0))
    }

    /// Non-negative remainder of `self` modulo the magnitude `m`.
    fn rem_mag(&self, m: &[u64]) -> Vec<u64> {
        let mut tmp = [0];
        let (neg, mag) = self.view(&mut tmp);
        let (_, r) = divrem_mag(mag, m);
        if neg && !r.is_empty() {
            sub_mag(m, &r)
        } else {
            r
        }
    }

    /// Python `pow(self, exp, m)` for `exp >= 0`; `None` if `m == 0` or `exp < 0`.
    pub fn modpow(&self, exp: &Self, m: &Self) -> Option<Self> {
        if m.is_zero() || exp.is_negative() {
            return None;
        }
        let mut t1 = [0];
        let (mneg, mm) = m.view(&mut t1);
        if mm == [1] {
            return Some(BigInt::from_i64(0));
        }
        let mut t2 = [0];
        let (_, em) = exp.view(&mut t2);
        let ebits = bits_of(em);
        let bit = |i: u64| (em[(i / 64) as usize] >> (i % 64)) & 1 != 0;
        let base = self.rem_mag(mm);
        let result: Vec<u64> = if mm.len() == 1 {
            let md = u128::from(mm[0]);
            let b = u128::from(base.first().copied().unwrap_or(0));
            let mut r = 1u128 % md;
            for i in (0..ebits).rev() {
                r = r * r % md;
                if bit(i) {
                    r = r * b % md;
                }
            }
            vec![r as u64]
        } else {
            let mut r = vec![1u64];
            for i in (0..ebits).rev() {
                r = divrem_mag(&mul_mag(&r, &r), mm).1;
                if bit(i) {
                    r = divrem_mag(&mul_mag(&r, &base), mm).1;
                }
            }
            r
        };
        let result = trimmed(&result);
        Some(if mneg && !result.is_empty() {
            BigInt::make(true, sub_mag(mm, result))
        } else {
            BigInt::make(false, result.to_vec())
        })
    }

    /// Modular inverse as `pow(self, -1, m)`; `None` if `m == 0` or not invertible.
    pub fn modinv(&self, m: &Self) -> Option<Self> {
        if m.is_zero() {
            return None;
        }
        let am = m.abs();
        let (mut r0, mut r1) = (am.clone(), self.divmod_floor(&am)?.1);
        let (mut s0, mut s1) = (BigInt::from_i64(0), BigInt::from_i64(1));
        while !r1.is_zero() {
            let (q, r2) = r0.divmod_floor(&r1)?;
            let s2 = s0.sub(&q.mul(&s1));
            r0 = std::mem::replace(&mut r1, r2);
            s0 = std::mem::replace(&mut s1, s2);
        }
        if r0 != BigInt::from_i64(1) {
            return None;
        }
        // Reduce into the range of `m` (the sign follows `m`).
        Some(s0.divmod_floor(m)?.1)
    }

    /// `self << n`, or `None` if the result would pass `MAX_BITS`.
    pub fn checked_shl(&self, n: u64) -> Option<Self> {
        if self.is_zero() || n == 0 {
            return Some(self.clone());
        }
        if n >= MAX_BITS || self.bit_length() + n > MAX_BITS {
            return None;
        }
        if let Some(v) = self.small() {
            if n < 64 {
                return Some(BigInt::from_i128(i128::from(v) << n));
            }
        }
        let mut tmp = [0];
        let (neg, mag) = self.view(&mut tmp);
        Some(BigInt::make(neg, shl_mag(mag, n)))
    }

    /// `self << n` (0 if the result would pass `MAX_BITS`).
    pub fn shl(&self, n: u64) -> Self {
        self.checked_shl(n).unwrap_or_else(|| BigInt::from_i64(0))
    }

    /// `self >> n`, rounding toward negative infinity.
    pub fn shr(&self, n: u64) -> Self {
        if let Some(v) = self.small() {
            return BigInt::from_i64(v >> n.min(63));
        }
        let mut tmp = [0];
        let (neg, mag) = self.view(&mut tmp);
        let (mut out, lost) = shr_mag(mag, n);
        if neg && lost {
            out = add_mag(&out, &[1]);
        }
        BigInt::make(neg, out)
    }

    fn bitwise(&self, o: &Self, f: fn(u64, u64) -> u64) -> BigInt {
        let (mut t1, mut t2) = ([0], [0]);
        let (an, am) = self.view(&mut t1);
        let (bn, bm) = o.view(&mut t2);
        let len = am.len().max(bm.len()) + 1;
        let mut a = twos(an, am, len);
        let b = twos(bn, bm, len);
        for (x, y) in a.iter_mut().zip(b.iter()) {
            *x = f(*x, *y);
        }
        let neg = a.last().map_or(false, |x| x >> 63 != 0);
        if neg {
            negate_twos(&mut a);
        }
        BigInt::make(neg, a)
    }

    pub fn and(&self, o: &Self) -> Self {
        match (self.small(), o.small()) {
            (Some(a), Some(b)) => BigInt::from_i64(a & b),
            _ => self.bitwise(o, |a, b| a & b),
        }
    }

    pub fn or(&self, o: &Self) -> Self {
        match (self.small(), o.small()) {
            (Some(a), Some(b)) => BigInt::from_i64(a | b),
            _ => self.bitwise(o, |a, b| a | b),
        }
    }

    pub fn xor(&self, o: &Self) -> Self {
        match (self.small(), o.small()) {
            (Some(a), Some(b)) => BigInt::from_i64(a ^ b),
            _ => self.bitwise(o, |a, b| a ^ b),
        }
    }

    /// `~self`.
    pub fn not(&self) -> Self {
        match self.small() {
            Some(v) => BigInt::from_i64(!v),
            None => self.add(&BigInt::from_i64(1)).neg(),
        }
    }

    // -- comparison ----------------------------------------------------------

    pub fn cmp(&self, o: &Self) -> Ordering {
        if let (Some(a), Some(b)) = (self.small(), o.small()) {
            return a.cmp(&b);
        }
        let (mut t1, mut t2) = ([0], [0]);
        let (an, am) = self.view(&mut t1);
        let (bn, bm) = o.view(&mut t2);
        match (an, bn) {
            (false, false) => cmp_mag(am, bm),
            (true, true) => cmp_mag(bm, am),
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
        }
    }

    /// Exact comparison with a float; `None` for NaN.
    pub fn cmp_f64(&self, f: f64) -> Option<Ordering> {
        if f.is_nan() {
            return None;
        }
        if let Some(v) = self.small() {
            if v.unsigned_abs() <= 1 << 53 {
                return (v as f64).partial_cmp(&f);
            }
        }
        if f.is_infinite() {
            return Some(if f > 0.0 { Ordering::Less } else { Ordering::Greater });
        }
        let t = f.trunc();
        let ord = self.cmp(&BigInt::from_f64(t)?);
        if ord != Ordering::Equal {
            return Some(ord);
        }
        t.partial_cmp(&f)
    }

    // -- floats --------------------------------------------------------------

    /// Nearest float (ties to even); `None` if too large.
    pub fn to_f64(&self) -> Option<f64> {
        let (neg, mag) = match &self.0 {
            Repr::Small(v) => return Some(*v as f64),
            Repr::Big { neg, mag } => (*neg, mag),
        };
        let bits = bits_of(mag);
        if bits > 1024 {
            return None;
        }
        // The top 64 bits plus a sticky bit round like the whole number.
        let shift = bits.saturating_sub(64);
        let (top, lost) = shr_mag(mag, shift);
        let mut t = top.first().copied().unwrap_or(0);
        if lost {
            t |= 1;
        }
        let v = t as f64 * pow2(shift as i64);
        if v.is_infinite() {
            return None;
        }
        Some(if neg { -v } else { v })
    }

    /// Truncate toward zero; `None` for NaN and infinities.
    pub fn from_f64(f: f64) -> Option<Self> {
        if !f.is_finite() {
            return None;
        }
        let t = f.trunc();
        if t.abs() < 9.2e18 {
            return Some(BigInt::from_i64(t as i64));
        }
        let raw = t.to_bits();
        let exp = ((raw >> 52) & 0x7ff) as i64 - 1075;
        let m = (raw & ((1u64 << 52) - 1)) | (1u64 << 52);
        Some(BigInt::make(t < 0.0, shl_mag(&[m], exp.max(0) as u64)))
    }

    /// Correctly rounded `a / b` like Python `int / int`.
    /// `None` if `b` is zero or the result is too large.
    pub fn true_div(&self, o: &Self) -> Option<f64> {
        if o.is_zero() {
            return None;
        }
        let (mut t1, mut t2) = ([0], [0]);
        let (an, am) = self.view(&mut t1);
        let (bn, bm) = o.view(&mut t2);
        let neg = an != bn;
        let signed = |v: f64| if neg { -v } else { v };
        let (la, lb) = (bits_of(am), bits_of(bm));
        if la == 0 {
            return Some(signed(0.0));
        }
        if la <= 53 && lb <= 53 {
            return Some(signed(am[0] as f64 / bm[0] as f64));
        }
        let diff = la as i64 - lb as i64;
        if diff > 1025 {
            return None;
        }
        if diff < -1080 {
            return Some(signed(0.0));
        }
        // Quotient with 55 or 56 bits, so rounding has guard bits.
        let shift = diff - 55;
        let (q, r) = if shift >= 0 {
            divrem_mag(am, &shl_mag(bm, shift as u64))
        } else {
            divrem_mag(&shl_mag(am, (-shift) as u64), bm)
        };
        let sticky = !r.is_empty();
        let q = q.first().copied().unwrap_or(0);
        let qbits = 64 - i64::from(q.leading_zeros());
        // Bits to drop: keep 53, or fewer for subnormal results.
        let drop = (qbits - 53).max(-1074 - shift);
        let mut m = q;
        if drop >= 64 {
            m = 0;
        } else if drop > 0 {
            let half = 1u64 << (drop - 1);
            let low = q & ((half << 1).wrapping_sub(1));
            m = q >> drop;
            if low > half || (low == half && (sticky || m & 1 != 0)) {
                m += 1;
            }
        }
        if m == 0 {
            return Some(signed(0.0));
        }
        let e = shift + drop.max(0);
        let mbits = 64 - i64::from(m.leading_zeros());
        if mbits + e > 1024 {
            return None;
        }
        let v = if e < -1000 {
            (m as f64 * pow2(e + 200)) * pow2(-200)
        } else if e > 900 {
            (m as f64 * pow2(e - 200)) * pow2(200)
        } else {
            m as f64 * pow2(e)
        };
        Some(signed(v))
    }

    // -- misc ----------------------------------------------------------------

    /// The same value as CPython's `hash(int)`.
    pub fn py_hash(&self) -> i64 {
        let mut tmp = [0];
        let (neg, mag) = self.view(&mut tmp);
        let mut r = 0u64;
        // 2^64 = 8 (mod 2^61 - 1)
        for &limb in mag.iter().rev() {
            r = ((u128::from(r) * 8 + u128::from(limb)) % u128::from(HASH_P)) as u64;
        }
        let h = if neg { -(r as i64) } else { r as i64 };
        if h == -1 {
            -2
        } else {
            h
        }
    }

    /// `math.isqrt`; `None` for negative values.
    pub fn isqrt(&self) -> Option<Self> {
        if self.is_negative() {
            return None;
        }
        if let Some(v) = self.small() {
            let v = v as u64;
            let mut r = (v as f64).sqrt() as u64;
            while u128::from(r) * u128::from(r) > u128::from(v) {
                r -= 1;
            }
            while u128::from(r + 1) * u128::from(r + 1) <= u128::from(v) {
                r += 1;
            }
            return Some(BigInt::from_u64(r));
        }
        // Precision-doubling Newton iteration.
        let c = (self.bit_length() - 1) / 2;
        let mut a = BigInt::from_i64(1);
        let mut d = 0u64;
        for s in (0..64 - c.leading_zeros()).rev() {
            let e = d;
            d = c >> s;
            let high = self.shr(2 * c + 1 - e - d);
            let q = high.divmod_floor(&a)?.0;
            a = a.shl(d - e - 1).add(&q);
        }
        if a.mul(&a).cmp(self) == Ordering::Greater {
            a = a.sub(&BigInt::from_i64(1));
        }
        Some(a)
    }

    /// Non-negative greatest common divisor.
    pub fn gcd(&self, o: &Self) -> Self {
        if let (Some(a), Some(b)) = (self.small(), o.small()) {
            return BigInt::from_u64(gcd_u64(a.unsigned_abs(), b.unsigned_abs()));
        }
        let (mut t1, mut t2) = ([0], [0]);
        let mut a = self.view(&mut t1).1.to_vec();
        let mut b = o.view(&mut t2).1.to_vec();
        while !b.is_empty() {
            if a.len() == 1 && b.len() == 1 {
                return BigInt::from_u64(gcd_u64(a[0], b[0]));
            }
            let r = divrem_mag(&a, &b).1;
            a = std::mem::replace(&mut b, r);
        }
        BigInt::make(false, a)
    }

    /// Little-endian bytes of the magnitude, with no high zero bytes.
    pub fn to_bytes_le(&self) -> Vec<u8> {
        let mut tmp = [0];
        let (_, mag) = self.view(&mut tmp);
        let mut out: Vec<u8> = mag.iter().flat_map(|x| x.to_le_bytes()).collect();
        while out.last() == Some(&0) {
            out.pop();
        }
        out
    }

    /// Non-negative value from little-endian magnitude bytes.
    pub fn from_bytes_le(b: &[u8]) -> Self {
        let mag = b
            .chunks(8)
            .map(|c| {
                let mut limb = [0u8; 8];
                limb[..c.len()].copy_from_slice(c);
                u64::from_le_bytes(limb)
            })
            .collect();
        BigInt::make(false, mag)
    }
}

impl fmt::Display for BigInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string_radix(10))
    }
}

impl Ord for BigInt {
    fn cmp(&self, o: &Self) -> Ordering {
        BigInt::cmp(self, o)
    }
}

impl PartialOrd for BigInt {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(BigInt::cmp(self, o))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> BigInt {
        BigInt::parse(s, 10).unwrap_or_else(|| BigInt::from_i64(0))
    }

    #[test]
    fn basics() {
        let a = n("123456789012345678901234567890");
        let b = n("-987654321098765432109");
        let (q, r) = a.divmod_floor(&b).unwrap_or((a.clone(), a.clone()));
        assert_eq!(q.mul(&b).add(&r), a);
        assert_eq!(a.sub(&a), BigInt::from_i64(0));
        assert_eq!(a.to_string_radix(10), "123456789012345678901234567890");
        assert_eq!(BigInt::from_i64(i64::MIN).neg().to_string(), "9223372036854775808");
        assert_eq!(BigInt::from_i64(-1).py_hash(), -2);
    }
}
