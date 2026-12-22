//! Fast byte primitives in safe Rust: searches written so that LLVM turns the inner loops into
//! vector code, and a linear-time fallback so that no input makes a search quadratic.

const W: usize = 32;

/// Block size of the byte searches.
const B: usize = 128;
/// Whether a block holds `b` (a plain loop over bytes: the compiler turns it into vector compares).
#[inline]
fn block_has(c: &[u8; B], b: u8) -> bool {
    let mut any = 0u8;
    for &x in c { any |= (x == b) as u8 }
    any != 0
}

/// Position of the first `b` in `h`.
#[inline]
pub fn find_byte(h: &[u8], b: u8) -> Option<usize> {
    if h.len() < 2 * W { return h.iter().position(|&x| x == b) }
    let (blocks, rest) = h.as_chunks::<B>();
    for (i, c) in blocks.iter().enumerate() {
        if block_has(c, b) { return c.iter().position(|&x| x == b).map(|p| p + i * B) }
    }
    rest.iter().position(|&x| x == b).map(|p| p + blocks.len() * B)
}

/// Position of the last `b` in `h`.
#[inline]
pub fn rfind_byte(h: &[u8], b: u8) -> Option<usize> {
    if h.len() < 2 * W { return h.iter().rposition(|&x| x == b) }
    let (rest, blocks) = h.as_rchunks::<B>();
    for (i, c) in blocks.iter().enumerate().rev() {
        if block_has(c, b) { return c.iter().rposition(|&x| x == b).map(|p| p + rest.len() + i * B) }
    }
    rest.iter().rposition(|&x| x == b)
}

/// How many bytes of `h` are `b`.
#[inline]
pub fn count_byte(h: &[u8], b: u8) -> usize {
    let (chunks, rest) = h.as_chunks::<W>();
    let mut n = 0usize;
    for c in chunks {
        let mut k = 0u8;
        for &x in c { k += (x == b) as u8 }
        n += k as usize;
    }
    n + rest.iter().filter(|&&x| x == b).count()
}

/// A rough rank of how often a byte occurs in text: the rarer bytes of a needle make the best filter.
const fn rank_of(b: u8) -> u8 {
    match b {
        b' ' => 255, b'e' => 250, b't' => 245, b'a' => 240, b'o' => 235, b'i' => 230, b'n' => 225, b's' => 220, b'r' => 215, b'h' => 210,
        b'l' => 205, b'd' => 200, b'c' => 195, b'u' => 190, b'm' => 185, b'f' | b'p' | b'g' | b'w' | b'y' | b'b' => 175, b'v' | b'k' => 150,
        b'\n' => 170, b'.' | b',' => 165, b'0'..=b'9' => 160, b'x' | b'j' | b'q' | b'z' => 100, b'A'..=b'Z' => 110, 0x80..=0xff => 70, _ => 90,
    }
}
const RANK: [u8; 256] = { let mut t = [0u8; 256]; let mut i = 0; while i < 256 { t[i] = rank_of(i as u8); i += 1 } t };

/// The two positions of the (at least two byte) needle that filter best in a text of `n_hay`
/// bytes: choosing costs more than it saves on a short one.
#[inline]
fn filter_pair(n: &[u8], n_hay: usize) -> (usize, usize) {
    let m = n.len();
    if n_hay < 512 { return (0, m - 1) }
    let rank = |i: usize| RANK[n[i] as usize];
    let (mut a, mut b) = (0, m - 1);
    for i in 0..m { if rank(i) < rank(a) { a = i } }
    for i in 0..m { if i != a && (b == a || rank(i) < rank(b)) { b = i } }
    if a == b { b = if a == 0 { m - 1 } else { 0 } }
    (a, b)
}

/// Position of the first match of `n` in `h`.
pub fn find(h: &[u8], n: &[u8]) -> Option<usize> { find_from(h, n, 0) }

/// Position of the first match of `n` in `h[from..]` (an index into `h`).
pub fn find_from(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    let m = n.len();
    if from > h.len() { return None }
    let hay = &h[from..];
    match m {
        0 => return Some(from),
        1 => return find_byte(hay, n[0]).map(|p| p + from),
        _ => {}
    }
    if m > hay.len() { return None }
    if m > 64 { return two_way(hay, n).map(|p| p + from) }
    // filter on the two rarest distinct positions, then compare
    let (a, b) = filter_pair(n, hay.len());
    let (xa, xb) = (n[a], n[b]);
    let last = hay.len() - m; // last start position
    let mut work = 0usize;
    let budget = 8 * hay.len() + 256;
    let mut i = 0;
    while i + W <= last + 1 {
        let ca = &hay[i + a..i + a + W];
        let cb = &hay[i + b..i + b + W];
        let mut any = 0u8;
        for j in 0..W { any |= ((ca[j] == xa) & (cb[j] == xb)) as u8 }
        if any != 0 {
            for j in 0..W {
                if ca[j] == xa && cb[j] == xb {
                    if &hay[i + j..i + j + m] == n { return Some(i + j + from) }
                    work += m;
                }
            }
            if work > budget { return two_way(&hay[i + W..], n).map(|p| p + i + W + from) }
        }
        i += W;
    }
    while i <= last {
        if hay[i + a] == xa && hay[i + b] == xb {
            if &hay[i..i + m] == n { return Some(i + from) }
            work += m;
            if work > budget { return two_way(&hay[i + 1..], n).map(|p| p + i + 1 + from) }
        }
        i += 1;
    }
    None
}

/// Position of the last match of `n` in `h`.
pub fn rfind(h: &[u8], n: &[u8]) -> Option<usize> {
    let m = n.len();
    match m {
        0 => return Some(h.len()),
        1 => return rfind_byte(h, n[0]),
        _ => {}
    }
    if m > h.len() { return None }
    let (xa, xb) = (n[0], n[m - 1]);
    let mut i = h.len() - m; // start position
    let mut work = 0usize;
    let budget = 8 * h.len() + 256;
    loop {
        if h[i] == xa && h[i + m - 1] == xb {
            if &h[i..i + m] == n { return Some(i) }
            work += m;
            if work > budget {
                // the pathological case: search the reversed texts in linear time
                let rh: Vec<u8> = h[..i + m].iter().rev().copied().collect();
                let rn: Vec<u8> = n.iter().rev().copied().collect();
                return two_way(&rh, &rn).map(|p| i + m - p - m);
            }
        }
        if i == 0 { return None }
        i -= 1;
    }
}

/// Calls `f` with the position of each non-overlapping match of `n` (not empty), left to right,
/// until it returns false. One pass over `h`, linear for every input.
pub fn for_each_match(h: &[u8], n: &[u8], mut f: impl FnMut(usize) -> bool) {
    let m = n.len();
    if m == 0 || m > h.len() { return }
    if m == 1 {
        let b = n[0];
        let (blocks, rest) = h.as_chunks::<W>();
        for (i, c) in blocks.iter().enumerate() {
            let mut any = 0u8;
            for &x in c { any |= (x == b) as u8 }
            if any == 0 { continue }
            for (j, &x) in c.iter().enumerate() { if x == b && !f(i * W + j) { return } }
        }
        for (j, &x) in rest.iter().enumerate() { if x == b && !f(blocks.len() * W + j) { return } }
        return;
    }
    if m > 64 {
        let mut at = 0;
        while let Some(p) = two_way(&h[at..], n) { if !f(at + p) { return } at += p + m }
        return;
    }
    let (a, b) = filter_pair(n, h.len());
    let (xa, xb) = (n[a], n[b]);
    let last = h.len() - m; // last start position
    let (mut next, mut work) = (0usize, 0usize); // the next start a match may have
    let budget = 8 * h.len() + 256;
    let mut i = 0;
    while i + W <= last + 1 {
        let ca = &h[i + a..i + a + W];
        let cb = &h[i + b..i + b + W];
        let mut any = 0u8;
        for j in 0..W { any |= ((ca[j] == xa) & (cb[j] == xb)) as u8 }
        if any != 0 {
            for j in 0..W {
                if ca[j] == xa && cb[j] == xb && i + j >= next {
                    if &h[i + j..i + j + m] == n { if !f(i + j) { return } next = i + j + m } else { work += m }
                }
            }
            if work > budget {
                // many false starts: the linear search takes over
                let mut at = next.max(i + W);
                while at + m <= h.len() { let Some(p) = two_way(&h[at..], n) else { return }; if !f(at + p) { return } at += p + m }
                return;
            }
        }
        i += W;
    }
    i = i.max(next);
    while i <= last {
        if h[i + a] == xa && h[i + b] == xb {
            if &h[i..i + m] == n { if !f(i) { return } i += m; continue }
            work += m;
            if work > budget {
                let mut at = i + 1;
                while at + m <= h.len() { let Some(p) = two_way(&h[at..], n) else { return }; if !f(at + p) { return } at += p + m }
                return;
            }
        }
        i += 1;
    }
}

/// How many non-overlapping matches of `n` in `h` (`n` is not empty).
pub fn count(h: &[u8], n: &[u8]) -> usize {
    if n.len() == 1 { return count_byte(h, n[0]) }
    let mut c = 0;
    for_each_match(h, n, |_| { c += 1; true });
    c
}

/// Critical factorization and period of a needle (Crochemore and Perrin).
fn maximal_suffix(arr: &[u8], greater: bool) -> (usize, usize) {
    let (mut left, mut right, mut offset, mut period) = (0usize, 1usize, 0usize, 1usize);
    while let Some(&a) = arr.get(right + offset) {
        let b = arr[left + offset];
        if (a < b && !greater) || (a > b && greater) {
            right += offset + 1;
            offset = 0;
            period = right - left;
        } else if a == b {
            if offset + 1 == period { right += offset + 1; offset = 0 } else { offset += 1 }
        } else {
            left = right;
            right += 1;
            offset = 0;
            period = 1;
        }
    }
    (left, period)
}

/// The two-way string search: linear time for every input.
pub fn two_way(h: &[u8], n: &[u8]) -> Option<usize> {
    let m = n.len();
    if m == 0 { return Some(0) }
    if m > h.len() { return None }
    let (cf, pf) = maximal_suffix(n, false);
    let (ct, pt) = maximal_suffix(n, true);
    let (crit, period) = if cf > ct { (cf, pf) } else { (ct, pt) };
    let periodic = n[..crit] == n[period..period + crit];
    let period = if periodic { period } else { crit.max(m - crit) + 1 };
    let (mut pos, mut memory) = (0usize, 0usize);
    while pos + m <= h.len() {
        let start = if periodic { crit.max(memory) } else { crit };
        let mut i = start;
        while i < m && n[i] == h[pos + i] { i += 1 }
        if i < m {
            pos += i - crit + 1;
            if periodic { memory = 0 }
            continue;
        }
        let start = if periodic { memory } else { 0 };
        let mut j = crit;
        while j > start && n[j - 1] == h[pos + j - 1] { j -= 1 }
        if j > start {
            pos += period;
            if periodic { memory = m - period }
            continue;
        }
        return Some(pos);
    }
    None
}

/// How many bytes from the start need no escape in JSON text: all up to a
/// quote, a backslash, a control character or, for `ascii`, a byte of `\x7f`
/// and above. The blocks are fixed arrays, so the compiler tests them at once.
#[inline]
pub fn json_plain(b: &[u8], ascii: bool) -> usize {
    let top = if ascii { 0x7f } else { 0xff };
    let special = |c: u8| (c == b'"') | (c == b'\\') | (c < 32) | (c >= top && ascii);
    let mut i = 0;
    while let Some(block) = b.get(i..i + 16).and_then(|x| <&[u8; 16]>::try_from(x).ok()) {
        let mut any = false;
        for &c in block { any |= special(c) }
        if any { break }
        i += 16;
    }
    while i < b.len() && !special(b[i]) { i += 1 }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    fn naive(h: &[u8], n: &[u8]) -> Option<usize> { if n.is_empty() { return Some(0) } h.windows(n.len()).position(|w| w == n) }
    fn rnaive(h: &[u8], n: &[u8]) -> Option<usize> { if n.is_empty() { return Some(h.len()) } h.windows(n.len()).rposition(|w| w == n) }
    #[test]
    fn searches_agree_with_the_naive_one() {
        let mut seed = 12345u64;
        let mut rnd = |k: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % k };
        for round in 0..20000 {
            let alpha = [2, 3, 4, 26][round % 4];
            let hl = rnd(200) as usize + if round % 7 == 0 { 300 } else { 0 } + if round % 11 == 0 { 600 } else { 0 };
            let nl = rnd(if round % 5 == 0 { 100 } else { 6 }) as usize;
            let h: Vec<u8> = (0..hl).map(|_| b'a' + rnd(alpha) as u8).collect();
            let n: Vec<u8> = (0..nl).map(|_| b'a' + rnd(alpha) as u8).collect();
            assert_eq!(find(&h, &n), naive(&h, &n), "find {h:?} {n:?}");
            assert_eq!(two_way(&h, &n), naive(&h, &n), "two_way {h:?} {n:?}");
            assert_eq!(rfind(&h, &n), rnaive(&h, &n), "rfind {h:?} {n:?}");
            let from = rnd(hl as u64 + 2) as usize;
            let want = if from > h.len() { None } else { naive(&h[from..], &n).map(|p| p + from) };
            assert_eq!(find_from(&h, &n, from), want, "find_from {h:?} {n:?} {from}");
            if !n.is_empty() {
                let mut want = vec![]; let mut at = 0;
                while let Some(p) = naive(&h[at..], &n) { want.push(at + p); at += p + n.len() }
                assert_eq!(count(&h, &n), want.len());
                let mut got = vec![];
                for_each_match(&h, &n, |p| { got.push(p); true });
                assert_eq!(got, want, "matches {h:?} {n:?}");
            }
        }
    }
    #[test]
    fn bytes_are_found() {
        for len in 0..200 { for at in 0..len {
            let mut h = vec![b'a'; len]; h[at] = b'z';
            assert_eq!(find_byte(&h, b'z'), Some(at)); assert_eq!(rfind_byte(&h, b'z'), Some(at)); assert_eq!(count_byte(&h, b'z'), 1);
        } }
    }
    #[test]
    fn hostile_inputs_stay_linear() {
        let h = vec![b'a'; 200_000];
        let mut n = vec![b'a'; 50]; n.push(b'b');
        assert_eq!(find(&h, &n), None);
        assert_eq!(rfind(&h, &n), None);
        let mut n = vec![b'b']; n.extend(vec![b'a'; 50]);
        assert_eq!(rfind(&h, &n), None);
        assert_eq!(count(&h, &vec![b'a'; 40]), 5000);
        let mut n = vec![b'a'; 30]; n.push(b'b'); n.extend(vec![b'a'; 3]);
        assert_eq!(count(&h, &n), 0);
        let h: Vec<u8> = b"ab".repeat(100_000);
        let mut n = b"ab".repeat(40); n.push(b'b');
        assert_eq!(find(&h, &n), None);
        assert_eq!(rfind(&h, &n), None);
        let mut n = b"ab".repeat(40); n.push(b'a');
        assert_eq!(find(&h, &n), Some(0));
        assert_eq!(rfind(&h, &n), rnaive(&h, &n));
    }
}
