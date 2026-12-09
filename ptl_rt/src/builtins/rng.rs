//! Philox4x32-10. An indexed word has no dependence on scheduling or worker count.
//! Tensor callers reserve words on the owning stream, then use `word_at` in workers.
use crate::{Fault, RtResult};
#[derive(Clone, Debug, Default)]
pub struct Philox {
    seed: u64,
    position: u128,
    spare: Option<f64>,
}
impl Philox {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            position: 0,
            spare: None,
        }
    }
    pub fn seed(&mut self, seed: u64) {
        *self = Self::new(seed);
    }
    pub fn seed_value(&self) -> u64 {
        self.seed
    }
    pub fn position(&self) -> u128 {
        self.position
    }
    pub fn reserve(&mut self, words: u128) -> RtResult<u128> {
        let start = self.position;
        self.position = start
            .checked_add(words)
            .ok_or_else(|| Fault::out_of_range("RNG stream exhausted"))?;
        Ok(start)
    }
    pub fn word_at(seed: u64, position: u128) -> u32 {
        let block = position / 4;
        let mut c = [
            block as u32,
            (block >> 32) as u32,
            (block >> 64) as u32,
            (block >> 96) as u32,
        ];
        let mut k = [seed as u32, (seed >> 32) as u32];
        for _ in 0..10 {
            let a = 0xD2511F53u64 * c[0] as u64;
            let b = 0xCD9E8D57u64 * c[2] as u64;
            c = [
                (b >> 32) as u32 ^ c[1] ^ k[0],
                b as u32,
                (a >> 32) as u32 ^ c[3] ^ k[1],
                a as u32,
            ];
            k[0] = k[0].wrapping_add(0x9E3779B9);
            k[1] = k[1].wrapping_add(0xBB67AE85);
        }
        c[(position % 4) as usize]
    }
    pub fn next_word(&mut self) -> RtResult<u32> {
        let p = self.reserve(1)?;
        Ok(Self::word_at(self.seed, p))
    }
    pub fn random(&mut self) -> RtResult<f64> {
        let a = (self.next_word()? >> 5) as u64;
        let b = (self.next_word()? >> 6) as u64;
        Ok(((a << 26) | b) as f64 / 9007199254740992.0)
    }
    pub fn below(&mut self, bound: u128) -> RtResult<u64> {
        if bound == 0 || bound > (1u128 << 64) {
            return Err(Fault::out_of_range("invalid RNG bound"));
        }
        let limit = (1u128 << 64) / bound * bound;
        loop {
            let n = ((self.next_word()? as u64) << 32) | self.next_word()? as u64;
            if (n as u128) < limit {
                return Ok((n as u128 % bound) as u64);
            }
        }
    }
    pub fn randint(&mut self, a: i64, b: i64) -> RtResult<i64> {
        if b < a {
            return Err(Fault::out_of_range("empty range for randint"));
        }
        Ok((a as i128 + self.below((b as i128 - a as i128 + 1) as u128)? as i128) as i64)
    }
    pub fn gauss(&mut self, mu: f64, sigma: f64) -> RtResult<f64> {
        let z = if let Some(z) = self.spare.take() {
            z
        } else {
            let angle = self.random()? * std::f64::consts::TAU;
            let radius = (-2.0 * (1.0 - self.random()?).ln()).sqrt();
            self.spare = Some(angle.sin() * radius);
            angle.cos() * radius
        };
        super::finite(mu + sigma * z, &[mu, sigma])
    }
}
