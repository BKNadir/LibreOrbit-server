//! Python's `random` module (the Mersenne Twister and the methods OpenOrbit uses), giving the same numbers as CPython for
//! the same seed. The game seeds it from the clock, so the sequences only matter for comparisons: with the same seed and
//! the same calls in the same order, a ported function draws exactly what OpenOrbit draws.

const N: usize = 624;
const M: usize = 397;

/// A random generator equal to `random.Random`.
#[derive(Clone)]
pub struct Random {
    mt: [u32; N],
    index: usize,
    /// `gauss` draws two numbers at a time: the second one waits here.
    spare: Option<f64>,
}

impl std::fmt::Debug for Random {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Random {{ index: {} }}", self.index)
    }
}

impl Default for Random {
    /// Seeded from the clock (like `random.seed()` without urandom).
    fn default() -> Self {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Random::from_seed_u128(t)
    }
}

impl Random {
    fn init_genrand(s: u32) -> [u32; N] {
        let mut mt = [0u32; N];
        mt[0] = s;
        for i in 1..N {
            mt[i] = 1812433253u32
                .wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        mt
    }

    fn init_by_array(key: &[u32]) -> Random {
        let mut mt = Self::init_genrand(19650218);
        let (mut i, mut j) = (1usize, 0usize);
        let mut k = N.max(key.len());
        while k > 0 {
            mt[i] = (mt[i] ^ (mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_mul(1664525))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= N {
                mt[0] = mt[N - 1];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
            k -= 1;
        }
        k = N - 1;
        while k > 0 {
            mt[i] = (mt[i] ^ (mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_mul(1566083941))
                .wrapping_sub(i as u32);
            i += 1;
            if i >= N {
                mt[0] = mt[N - 1];
                i = 1;
            }
            k -= 1;
        }
        mt[0] = 0x8000_0000;
        Random {
            mt,
            index: N,
            spare: None,
        }
    }

    /// `random.Random(n)` for a non-negative integer (Python uses the absolute value).
    pub fn new(seed: i64) -> Random {
        Self::from_seed_u128(u128::from(seed.unsigned_abs()))
    }

    /// `random.Random(s)` for a string (seed version 2: the UTF-8 bytes followed by their SHA-512, read as a big-endian
    /// integer).
    pub fn from_str_seed(s: &str) -> Random {
        use sha2::{Digest, Sha512};
        let mut bytes = s.as_bytes().to_vec();
        bytes.extend_from_slice(&Sha512::digest(s.as_bytes()));
        // 32-bit words, least significant first, without the leading zero words of the integer
        let mut key: Vec<u32> = bytes
            .rchunks(4)
            .map(|c| c.iter().fold(0u32, |a, &b| (a << 8) | u32::from(b)))
            .collect();
        while key.len() > 1 && key.last() == Some(&0) {
            key.pop();
        }
        Self::init_by_array(&key)
    }

    fn from_seed_u128(mut n: u128) -> Random {
        let mut key = Vec::new();
        while n > 0 {
            key.push(n as u32);
            n >>= 32;
        }
        if key.is_empty() {
            key.push(0);
        }
        Self::init_by_array(&key)
    }

    fn next_u32(&mut self) -> u32 {
        if self.index >= N {
            for kk in 0..N {
                let y = (self.mt[kk] & 0x8000_0000) | (self.mt[(kk + 1) % N] & 0x7fff_ffff);
                let mag = if y & 1 == 1 { 0x9908_b0df } else { 0 };
                self.mt[kk] = self.mt[(kk + M) % N] ^ (y >> 1) ^ mag;
            }
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    /// `random()`: a float in [0, 1) with 53 random bits.
    pub fn random(&mut self) -> f64 {
        let a = self.next_u32() >> 5;
        let b = self.next_u32() >> 6;
        (f64::from(a) * 67108864.0 + f64::from(b)) * (1.0 / 9007199254740992.0)
    }

    /// `gauss(mu, sigma)`.
    pub fn gauss(&mut self, mu: f64, sigma: f64) -> f64 {
        let z = self.spare.take().unwrap_or_else(|| {
            let angle = self.random() * std::f64::consts::TAU;
            let radius = (-2.0 * (1.0 - self.random()).ln()).sqrt();
            self.spare = Some(angle.sin() * radius);
            angle.cos() * radius
        });
        mu + z * sigma
    }

    /// `normalvariate(mu, sigma)` (Kinderman and Monahan).
    pub fn normalvariate(&mut self, mu: f64, sigma: f64) -> f64 {
        let magic = 4.0 * (-0.5f64).exp() / 2f64.sqrt();
        loop {
            let u1 = self.random();
            let u2 = 1.0 - self.random();
            let z = magic * (u1 - 0.5) / u2;
            if z * z / 4.0 <= -u2.ln() {
                return mu + z * sigma;
            }
        }
    }

    /// `lognormvariate(mu, sigma)`.
    pub fn lognormvariate(&mut self, mu: f64, sigma: f64) -> f64 {
        self.normalvariate(mu, sigma).exp()
    }

    /// `gammavariate(alpha, 1.0)` for alpha > 1 (Cheng).
    fn gamma(&mut self, alpha: f64) -> f64 {
        assert!(alpha > 1.0, "gamma: only for alpha > 1");
        let ainv = (2.0 * alpha - 1.0).sqrt();
        let bbb = alpha - 4f64.ln();
        let ccc = alpha + ainv;
        loop {
            let u1 = self.random();
            if !(1e-7 < u1 && u1 < 0.9999999) {
                continue;
            }
            let u2 = 1.0 - self.random();
            let v = (u1 / (1.0 - u1)).ln() / ainv;
            let x = alpha * v.exp();
            let z = u1 * u1 * u2;
            let r = bbb + ccc * v - x;
            if r + 1.0 + 4.5f64.ln() - 4.5 * z >= 0.0 || r >= z.ln() {
                return x;
            }
        }
    }

    /// `betavariate(alpha, beta)` for parameters above 1.
    pub fn betavariate(&mut self, alpha: f64, beta: f64) -> f64 {
        let y = self.gamma(alpha);
        if y == 0.0 {
            return 0.0;
        }
        y / (y + self.gamma(beta))
    }

    /// `getrandbits(k)` for k <= 64.
    pub fn getrandbits(&mut self, k: u32) -> u64 {
        assert!(k <= 64, "getrandbits: at most 64 bits");
        if k == 0 {
            return 0;
        }
        if k <= 32 {
            return u64::from(self.next_u32() >> (32 - k));
        }
        let lo = u64::from(self.next_u32());
        let hi = u64::from(self.next_u32() >> (64 - k));
        lo | (hi << 32)
    }

    /// `_randbelow(n)`: an integer in [0, n).
    pub fn randbelow(&mut self, n: u64) -> u64 {
        if n == 0 {
            return 0;
        }
        let k = 64 - n.leading_zeros();
        loop {
            let r = self.getrandbits(k);
            if r < n {
                return r;
            }
        }
    }

    /// `randrange(start, stop)`.
    pub fn randrange(&mut self, start: i64, stop: i64) -> i64 {
        assert!(stop > start, "empty range for randrange");
        start + self.randbelow((stop - start) as u64) as i64
    }

    /// `randint(a, b)`: both ends included.
    pub fn randint(&mut self, a: i64, b: i64) -> i64 {
        self.randrange(a, b + 1)
    }

    /// `uniform(a, b)`.
    pub fn uniform(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.random()
    }

    /// `triangular(low, high, mode)`.
    pub fn triangular(&mut self, low: f64, high: f64, mode: f64) -> f64 {
        let u = self.random();
        let c = (mode - low) / (high - low);
        if u > c {
            high + (low - high) * ((1.0 - u) * (1.0 - c)).sqrt()
        } else {
            low + (high - low) * (u * c).sqrt()
        }
    }

    /// `choice(seq)`.
    pub fn choice<'a, T>(&mut self, seq: &'a [T]) -> &'a T {
        assert!(!seq.is_empty(), "choice from an empty sequence");
        &seq[self.randbelow(seq.len() as u64) as usize]
    }

    /// `shuffle(x)`.
    pub fn shuffle<T>(&mut self, x: &mut [T]) {
        for i in (1..x.len()).rev() {
            let j = self.randbelow(i as u64 + 1) as usize;
            x.swap(i, j);
        }
    }

    /// `sample(population, k)`: `k` distinct elements, drawn exactly like CPython (`setsize` decides between the
    /// partial shuffle of a copy and the set-based selection).
    pub fn sample<T: Clone>(&mut self, population: &[T], k: usize) -> Vec<T> {
        let n = population.len();
        assert!(k <= n, "sample larger than population or is negative");
        let setsize = if k > 5 {
            21 + 4usize.pow(((k as f64 * 3.0).ln() / 4f64.ln()).ceil() as u32)
        } else {
            21
        };
        let mut result = Vec::with_capacity(k);
        if n <= setsize {
            let mut pool = population.to_vec();
            for i in 0..k {
                let j = self.randbelow((n - i) as u64) as usize;
                result.push(pool[j].clone());
                pool[j] = pool[n - i - 1].clone();
            }
        } else {
            let mut selected = std::collections::HashSet::with_capacity(k);
            for _ in 0..k {
                let mut j = self.randbelow(n as u64) as usize;
                while !selected.insert(j) {
                    j = self.randbelow(n as u64) as usize;
                }
                result.push(population[j].clone());
            }
        }
        result
    }

    /// `choices(population, weights, k=k)`: `k` draws with `bisect_right` over the accumulated weights.
    pub fn choices<T: Clone>(&mut self, population: &[T], weights: &[f64], k: usize) -> Vec<T> {
        assert_eq!(
            population.len(),
            weights.len(),
            "choices: weights and population differ in length"
        );
        let n = population.len();
        if n == 0 {
            return Vec::new();
        }
        let mut cum = Vec::with_capacity(n);
        let mut acc = 0.0;
        for w in weights {
            acc += *w;
            cum.push(acc);
        }
        let total = cum[n - 1];
        assert!(total > 0.0, "choices: total of weights must be > 0");
        (0..k)
            .map(|_| {
                let x = self.random() * total;
                // bisect_right(cum, x, 0, n - 1)
                let (mut lo, mut hi) = (0usize, n - 1);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if x < cum[mid] {
                        hi = mid;
                    } else {
                        lo = mid + 1;
                    }
                }
                population[lo].clone()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Random;

    #[test]
    fn string_seeds() {
        // r = random.Random('2026-11-19:3'); [r.random() for _ in range(2)]; random.Random('2026-11-19:10').choice(range(17))
        let mut r = Random::from_str_seed("2026-11-19:3");
        assert_eq!(r.random(), 0.4436923381830429);
        assert_eq!(r.random(), 0.6306404996600221);
        let v: Vec<i32> = (0..17).collect();
        assert_eq!(*Random::from_str_seed("2026-11-19:10").choice(&v), 6);
        assert_eq!(Random::from_str_seed("").random(), 0.9602256525641875);
    }

    #[test]
    fn same_as_cpython() {
        // python3 -c "import random; r = random.Random(42); print([r.random() for _ in range(3)], r.randint(1, 6),
        //             r.getrandbits(40), r.uniform(5, 9))"
        let mut r = Random::new(42);
        assert_eq!(r.random(), 0.6394267984578837);
        assert_eq!(r.random(), 0.025010755222666936);
        assert_eq!(r.random(), 0.27502931836911926);
        assert_eq!(r.randint(1, 6), 2);
        assert_eq!(r.getrandbits(40), 808053162473);
        assert_eq!(r.uniform(5.0, 9.0), 5.4099807046860295);
        let mut r = Random::new(0);
        assert_eq!(r.random(), 0.8444218515250481);
        // r = random.Random(2**40 + 7); x = list(range(10)); r.shuffle(x); r.choice('abcdef'); r.randrange(-5, 1000); r.getrandbits(64)
        let mut r = Random::new((1 << 40) + 7);
        let mut x: Vec<i32> = (0..10).collect();
        r.shuffle(&mut x);
        assert_eq!(x, [0, 5, 2, 3, 6, 1, 8, 4, 7, 9]);
        assert_eq!(*r.choice(&['a', 'b', 'c', 'd', 'e', 'f']), 'd');
        assert_eq!(r.randrange(-5, 1000), 448);
        assert_eq!(r.getrandbits(64), 15927155559309870078);
    }

    #[test]
    fn sample_and_choices() {
        // python3: r = random.Random(42); r.sample(list(range(20)), 5)
        let v: Vec<i32> = (0..20).collect();
        assert_eq!(Random::new(42).sample(&v, 5), [3, 0, 8, 7, 16]);
        // r = random.Random(42); r.choices((0, 1, 2), (6, 3, 1), k=6)
        assert_eq!(
            Random::new(42).choices(&[0i64, 1, 2], &[6.0, 3.0, 1.0], 6),
            [1, 0, 0, 0, 1, 1]
        );
        // r = random.Random(7); r.sample(list(range(100)), 3) — the set-based branch
        let w: Vec<i32> = (0..100).collect();
        assert_eq!(Random::new(7).sample(&w, 3), [41, 19, 50]);
        // r = random.Random(7); r.choices(list('abcd'), (1, 2, 3, 4), k=8)
        assert_eq!(
            Random::new(7).choices(&['a', 'b', 'c', 'd'], &[1.0, 2.0, 3.0, 4.0], 8),
            ['c', 'b', 'd', 'a', 'c', 'c', 'a', 'c']
        );
        // r = random.Random(3); r.sample(list(range(6)), 3)
        assert_eq!(Random::new(3).sample(&[0, 1, 2, 3, 4, 5], 3), [1, 4, 5]);
    }
}
