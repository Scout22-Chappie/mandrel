//! Integer measurements of covered texels. All channels are in UNORM16 codes.
//! The D3D11 dimension bound limits one owner to at most 2^28 samples.
// Native GPU byte order. Use equivalent 8-bit units without quantizing them.
#[derive(Clone, Copy)]
pub struct Samples<'a> {
    pub data: &'a [u8],
    pub wide: bool,
}
impl Samples<'_> {
    pub fn code(self, i: usize) -> u16 {
        if self.wide {
            u16::from_le_bytes([self.data[i * 2], self.data[i * 2 + 1]])
        } else {
            u16::from(self.data[i]) * 257
        }
    }
}

use num_bigint::BigUint;
use num_traits::ToPrimitive;

const UNIT: u128 = 1 << 64;
const LOG: u128 = 1 << 80;

// Normalize into [1,2), then extract binary digits by successive squaring.
// Each truncation loses less than 2^-255 in log-space before division
// by its positional weight. The remaining fraction is below one ulp.
// Therefore log2(x)*LOG is in [lo,lo+2) even at a digit boundary.
fn log_lower(x: u64) -> u128 {
    let exponent = x.ilog2();
    let mut value = BigUint::from(x) << (256 - exponent);
    let mut out = u128::from(exponent);
    for _ in 0..80 {
        value = (&value * &value) >> 256usize;
        out *= 2;
        if value.bits() > 257 {
            out += 1;
            value >>= 1usize;
        }
    }
    out
}

#[derive(Default)]
pub struct Moment {
    pub sum: i128,
    sq: u128,
}
impl Moment {
    pub fn add(&mut self, x: i64) {
        self.sum += i128::from(x);
        self.sq += (x * x) as u128;
    }
    fn spread(&self, n: u64) -> u128 {
        self.sq * u128::from(n) - self.sum.unsigned_abs().pow(2)
    }
    pub fn deviation(&self, n: u64, scale: u128) -> Metric {
        Metric::root(
            self.spread(n),
            self.spread(n),
            (scale * u128::from(n)).pow(2),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Above,
    AtOrBelow,
    Unresolved,
}

pub struct Metric {
    pub lo: u128,
    pub hi: u128,
    pub denominator: u128,
    pub squared: bool,
}
impl Metric {
    fn root(lo: u128, hi: u128, denominator: u128) -> Self {
        Self {
            lo,
            hi,
            denominator,
            squared: true,
        }
    }
    pub fn ratio(num: u64, den: u64) -> Self {
        Self {
            lo: num.into(),
            hi: num.into(),
            denominator: den.into(),
            squared: false,
        }
    }
    pub fn compare(&self, p: u128, q: u128) -> Decision {
        let (p, q) = if self.squared { (p * p, q * q) } else { (p, q) };
        let bound = self.denominator * p;
        if self.lo * q > bound {
            Decision::Above
        } else if self.hi * q <= bound {
            Decision::AtOrBelow
        } else {
            Decision::Unresolved
        }
    }
    pub fn decimal_units(&self, scale: u64) -> u128 {
        let n = BigUint::from(self.lo) * scale;
        if self.squared {
            (n * scale / self.denominator).sqrt()
        } else {
            n / self.denominator
        }
        .to_u128()
        .expect("bounded texture statistic")
    }
}

fn gradient_entropy(hist: &[u64; 16]) -> Metric {
    let count = hist.iter().sum::<u64>();
    if count == 0 {
        return Metric::ratio(0, 1);
    }
    let n = u128::from(count);
    let sum = hist
        .iter()
        .filter(|&&x| x != 0)
        .map(|&x| u128::from(x) * log_lower(x))
        .sum::<u128>();
    let total = n * log_lower(count);
    Metric {
        lo: total.saturating_sub(sum + 2 * n),
        hi: total + 2 * n - sum,
        denominator: n * LOG,
        squared: false,
    }
}

#[derive(Default)]
pub struct Stats {
    pub n: u64,
    pub l: Moment,
    rg: Moment,
    bg: Moment,
    pub r: Moment,
    pub metallic: Moment,
    pub metal_texels: u64,
    pub ao: Moment,
    slope: u128,
    remainders: u64,
    active: u64,
    grad: [u64; 16],
}
impl Stats {
    pub fn sample(&mut self, maps: &[Samples<'_>], k: usize, neighbor: bool) {
        let x = 4 * k;
        let [a, n, orm] = [maps[0], maps[1], maps[2]];
        let [r, g, b] = [0, 1, 2].map(|j| i64::from(a.code(x + j)));
        self.n += 1;
        self.l.add(213 * r + 715 * g + 72 * b);
        self.rg.add(r - g);
        self.bg.add(b - g);
        self.r.add(orm.code(x + 1).into());
        let metal = orm.code(x + 2);
        self.metallic.add(metal.into());
        self.metal_texels += u64::from(metal >= 32768);
        self.ao.add(orm.code(x).into());
        let [dx, dy, dz] = [0, 1, 2].map(|j| 2 * i64::from(n.code(x + j)) - 65535);
        let numer = (dx * dx + dy * dy) as u128;
        let denom = dz.max(514).pow(2) as u128;
        let fixed = numer * UNIT;
        self.slope += fixed / denom;
        self.remainders += u64::from(!fixed.is_multiple_of(denom));
        self.active += u64::from(numer * 1_000_000 > denom * 144);
        if neighbor {
            let step = (0..3)
                .map(|j| a.code(x + j).abs_diff(a.code(x + j - 4)))
                .max()
                .unwrap();
            self.grad[((usize::from(step) + 128) / 257).min(15)] += 1;
        }
    }
    pub fn rms(&self) -> Metric {
        Metric::root(
            self.slope,
            self.slope + u128::from(self.remainders),
            UNIT * u128::from(self.n),
        )
    }
    pub fn measures(
        &self,
        character: bool,
    ) -> [(&'static str, &'static str, Metric, u128, u128); 8] {
        let chroma = self.rg.spread(self.n) + self.bg.spread(self.n);
        [
            ("coverage", "count", Metric::ratio(self.n, 1), 32, 1),
            (
                "base_color",
                "luma_std8",
                self.l.deviation(self.n, 257000),
                if character { 200 } else { 65 },
                100,
            ),
            (
                "base_color",
                "chroma_std8",
                Metric::root(chroma, chroma, (u128::from(self.n) * 257).pow(2)),
                4,
                10,
            ),
            (
                "base_color",
                "gradient_entropy",
                gradient_entropy(&self.grad),
                32,
                100,
            ),
            (
                "tangent_normal",
                "rms_slope",
                self.rms(),
                if character { 12 } else { 6 },
                1000,
            ),
            (
                "tangent_normal",
                "active_fraction",
                Metric::ratio(self.active, self.n),
                if character { 25 } else { 1 },
                1000,
            ),
            ("roughness", "std8", self.r.deviation(self.n, 257), 12, 10),
            ("ao", "std8", self.ao.deviation(self.n, 257), 9, 10),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gradient_bounds_and_known_entropy() {
        let mut hist = [0; 16];
        for bins in [1usize, 2, 4, 8, 16] {
            hist[..bins].fill(37);
            let e = gradient_entropy(&hist);
            let exact = e.denominator * u128::from(bins.ilog2());
            assert!(e.lo <= exact && exact <= e.hi);
        }
        let mut h = [0; 16];
        h[..2].copy_from_slice(&[3, 1]);
        let e = gradient_entropy(&h);
        assert_eq!(e.compare(811278, 1000000), Decision::Above);
        assert_eq!(e.compare(811279, 1000000), Decision::AtOrBelow);
        let scaled = gradient_entropy(&h.map(|v| v * 16384));
        assert_eq!(scaled.decimal_units(1_000_000), 811278);
        assert_eq!(
            gradient_entropy(&[0; 16]).compare(0, 1),
            Decision::AtOrBelow
        );
    }
    #[test]
    fn exact_variance_and_strict_thresholds() {
        for offset in [-32000, 0, 30000] {
            for delta in [1999, 2000, 2001] {
                let mut m = Moment::default();
                for _ in 0..257 {
                    m.add(offset - delta);
                    m.add(offset + delta);
                }
                let verdict = m.deviation(514, 1000).compare(2, 1);
                assert_eq!(
                    verdict,
                    if delta > 2000 {
                        Decision::Above
                    } else {
                        Decision::AtOrBelow
                    }
                );
            }
        }
        let e = Metric::root(35, 37, 1000000);
        assert_eq!(e.compare(6, 1000), Decision::Unresolved);
        assert_eq!(e.compare(7, 1000), Decision::AtOrBelow);
        assert_eq!(e.compare(5, 1000), Decision::Above);
    }
    #[test]
    fn samples_agree_across_depths_and_neighbors() {
        let codes = (0..256)
            .flat_map(|v| [v as u8, 17, 255 - v as u8, 255])
            .collect::<Vec<_>>();
        let wide = codes
            .iter()
            .flat_map(|&v| (257 * u16::from(v)).to_le_bytes())
            .collect::<Vec<_>>();
        let measure = |data: &[u8], wide| {
            let channels = [Samples { data, wide }; 3];
            let mut stats = Stats::default();
            for i in 0..256 {
                stats.sample(&channels, i, i % 16 != 0);
            }
            assert_eq!(stats.grad[1], 240);
            assert_eq!(stats.metal_texels, 128);
            stats
                .measures(true)
                .map(|(_, _, m, _, _)| (m.lo, m.hi, m.denominator))
        };
        assert_eq!(measure(&codes, false), measure(&wide, true));
        let mut changed = wide;
        changed[0] = 1;
        assert_ne!(measure(&codes, false)[1], measure(&changed, true)[1]);
    }
}
