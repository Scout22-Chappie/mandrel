//! Signed Q127.128 arithmetic for native construction. Products and quotients
//! use 512-bit intermediates. The most negative code is reserved for undefined
//! results, propagated to the responsible operation's error boundary.
use bnum::{
    cast::As,
    n,
    types::{I256, I512, I1024},
};
use std::{fmt, iter::Sum, ops::*, str::FromStr};
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Default, Hash)]
pub struct Q(pub I256);
pub const ZERO: Q = Q(n!(0I256));
pub const ONE: Q = Q(n!(0x100000000000000000000000000000000I256));
pub const TWO: Q = Q(n!(0x200000000000000000000000000000000I256));
pub const MID: Q = Q(n!(0x80000000000000000000000000000000I256));
// Machin formula 16 atan(1/5) - 4 atan(1/239), nearest Q127.128.
pub const PI: Q = Q(n!(0x3243f6a8885a308d313198a2e03707345I256));
pub const TAU: Q = Q(n!(0x6487ed5110b4611a62633145c06e0e689I256));
pub const RIGHT: Q = Q(n!(0x1921fb54442d18469898cc51701b839a2I256));
pub const INVALID: Q = Q(I256::MIN);
pub fn q<T: TryInto<i128>>(x: T) -> Q {
    let Ok(x) = x.try_into() else {
        return INVALID;
    };
    let raw = x.as_::<I256>();
    let value = raw << 128u32;
    if value >> 128u32 == raw {
        Q(value)
    } else {
        INVALID
    }
}

impl Q {
    fn narrow(value: I512) -> Self {
        let x = value.as_::<I256>();
        if x.as_::<I512>() == value {
            Self(x)
        } else {
            INVALID
        }
    }
    pub fn is_finite(self) -> bool {
        self != INVALID
    }
    pub fn abs(self) -> Self {
        if self < ZERO { -self } else { self }
    }
    pub fn signum(self) -> Self {
        if self == INVALID {
            INVALID
        } else if self < ZERO {
            -ONE
        } else {
            ONE
        }
    }
    pub fn floor(self) -> Self {
        Self((self.0 >> 128u32) << 128u32)
    }
    pub fn int(self) -> i128 {
        (self.0 >> 128u32).as_()
    }
    pub fn fract(self) -> Self {
        self - self.floor()
    }
    pub fn sqrt(self) -> Self {
        if self < ZERO {
            return INVALID;
        }
        if self == ZERO || self == ONE {
            return self;
        }
        let x = self.0.as_::<I512>() << 128u32;
        let s = x.isqrt();
        Self((s + I512::from(x - s * s > s)).as_())
    }
    pub fn hypot(self, rhs: Self) -> Self {
        let (x, y) = (self.abs(), rhs.abs());
        let (a, b) = (x.max(y), x.min(y));
        if b == INVALID {
            return INVALID;
        }
        if a == ZERO {
            return ZERO;
        }
        let t = b / a;
        a * (ONE + t * t).sqrt()
    }
    pub fn to_radians(self) -> Self {
        (self / q(180)) * PI
    }
    pub fn to_degrees(self) -> Self {
        self * q(180) / PI
    }
    pub fn sin_cos(self) -> (Self, Self) {
        if !self.is_finite() {
            return (INVALID, INVALID);
        }
        if self == ZERO {
            return (ZERO, ONE);
        }
        let mut x = self % TAU;
        if x > PI {
            x -= TAU;
        } else if x < -PI {
            x += TAU;
        }
        let flip = x.abs() > RIGHT;
        if flip {
            x = x.signum() * PI - x;
        }
        let swap = x.abs() > RIGHT * MID;
        let t = if swap { RIGHT - x.abs() } else { x.abs() };
        let squared = -(t * t);
        let (mut s, mut c, mut ds, mut dc) = (t, ONE, t, ONE);
        for i in 1..=24 {
            let k = i * 2;
            ds = ds * squared / q(k * (k + 1));
            dc = dc * squared / q(k * (k - 1));
            s += ds;
            c += dc;
            if ds == ZERO && dc == ZERO {
                break;
            }
        }
        if swap {
            std::mem::swap(&mut s, &mut c);
        }
        (s * x.signum(), if flip { -c } else { c })
    }
    pub fn sin(self) -> Self {
        self.sin_cos().0
    }
    pub fn cos(self) -> Self {
        self.sin_cos().1
    }
    pub fn tan(self) -> Self {
        let (s, c) = self.sin_cos();
        s / c
    }
    pub fn atan2(self, x: Self) -> Self {
        if !self.is_finite() || !x.is_finite() {
            return INVALID;
        }
        if self == ZERO {
            return if x < ZERO { PI } else { ZERO };
        }
        let (a, b) = (self.abs(), x.abs());
        let mut t = a.min(b) / a.max(b);
        // Two successive angle bisections keep the series argument below 1/5.
        for _ in 0..2 {
            t = t / (ONE + (ONE + t * t).sqrt());
        }
        let square = -(t * t);
        let mut sum = t;
        for i in 1..=32 {
            t *= square;
            let term = t / q(2 * i + 1);
            sum += term;
            if term == ZERO {
                break;
            }
        }
        sum *= q(4);
        if a > b {
            sum = RIGHT - sum;
        }
        if x < ZERO {
            sum = PI - sum;
        }
        sum * self.signum()
    }
    pub fn asin(self) -> Self {
        self.atan2((ONE - self * self).sqrt())
    }
    pub fn acos(self) -> Self {
        (ONE - self * self).sqrt().atan2(self)
    }
    pub fn exp(self) -> Self {
        if self == INVALID {
            return INVALID;
        }
        if self < q(-90) {
            return ZERO;
        }
        if self > q(89) {
            return INVALID;
        }
        let mut x = self;
        let mut shifts = 0;
        while x.abs() > MID {
            x *= MID;
            shifts += 1;
        }
        let mut r = ONE;
        let mut term = ONE;
        for i in 1..=40 {
            term = term * x / q(i);
            r += term;
            if term == ZERO {
                break;
            }
        }
        for _ in 0..shifts {
            r *= r;
        }
        r
    }
    pub fn lerp(self, other: Self, t: Self) -> Self {
        self + (other - self) * t
    }
}
impl Add for Q {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        if self == INVALID || b == INVALID {
            return INVALID;
        }
        self.0.checked_add(b.0).map_or(INVALID, Self)
    }
}
impl Neg for Q {
    type Output = Self;
    fn neg(self) -> Self {
        self.0.checked_neg().map_or(INVALID, Self)
    }
}
impl Sub for Q {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        self + (-b)
    }
}
impl Mul for Q {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        if self == INVALID || b == INVALID {
            return INVALID;
        }
        if self == ZERO || b == ZERO {
            return ZERO;
        }
        if b == ONE {
            return self;
        }
        if self == ONE {
            return b;
        }
        if b == -ONE {
            return -self;
        }
        if self == -ONE {
            return -b;
        }
        // The unsigned product is exactly 512 bits. Bits 128..382 hold
        // the magnitude and bit 127 rounds halfway values away from zero.
        let (low, high) = self.0.unsigned_abs().widening_mul(b.0.unsigned_abs());
        if high.leading_zeros() < 129 {
            return INVALID;
        }
        let magnitude = (high << 128u32) | (low >> 128u32);
        let rounded = (magnitude + ((low >> 127u32) & bnum::types::U256::from(true))).as_::<I256>();
        if rounded.is_negative() {
            return INVALID;
        }
        Self(if self.0.is_negative() != b.0.is_negative() {
            -rounded
        } else {
            rounded
        })
    }
}
impl Div for Q {
    type Output = Self;
    fn div(self, b: Self) -> Self {
        if self == INVALID || b == INVALID || b == ZERO {
            return INVALID;
        }
        if self == ZERO || b == ONE {
            return self;
        }
        if b == -ONE {
            return -self;
        }
        // For |b.raw|=d*2^128, cancel the common factor exactly.
        // floor((|a|+d/2)/d) is unchanged by flooring d/2 first.
        // |a|<2^255 and d<2^127, so the biased magnitude fits U256.
        if b.0.trailing_zeros() >= 128 {
            let d = b.0.unsigned_abs() >> 128u32;
            let n = self.0.unsigned_abs() + (d >> 1u32);
            let magnitude = if d.is_power_of_two() {
                n >> d.trailing_zeros()
            } else {
                n / d
            };
            let result = magnitude.as_::<I256>();
            return Self(if (self < ZERO) != (b < ZERO) {
                -result
            } else {
                result
            });
        }
        let divisor = b.0.abs().as_::<I512>();
        let magnitude = ((self.0.abs().as_::<I512>() << 128u32) + (divisor >> 1u32)) / divisor;
        Self::narrow(if (self < ZERO) != (b < ZERO) {
            -magnitude
        } else {
            magnitude
        })
    }
}
impl Rem for Q {
    type Output = Self;
    fn rem(self, b: Self) -> Self {
        if self == INVALID || b == INVALID || b == ZERO {
            INVALID
        } else {
            Self(self.0 % b.0)
        }
    }
}
macro_rules! assign{
    ($($tr:ident $name:ident $op:tt),*)=>{$(impl $tr for Q{fn $name(&mut self,b:Self){*self=*self $op b;}})*};
}
assign!(AddAssign add_assign +,SubAssign sub_assign -,MulAssign mul_assign *,DivAssign div_assign /);
impl Sum for Q {
    fn sum<I: Iterator<Item = Self>>(i: I) -> Self {
        i.fold(ZERO, Add::add)
    }
}

impl FromStr for Q {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        use num_bigint::BigInt;
        let (mantissa, exp) = match s.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i32>().map_err(|_| "invalid exponent")?),
            None => (s, 0),
        };
        if exp.unsigned_abs() > 4096 || mantissa.len() > 4096 {
            return Err("number exceeds decimal budget");
        }
        let negative = mantissa.starts_with('-');
        let unsigned = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
        let (integer, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        let digits = format!("{integer}{fraction}");
        if digits.is_empty() || !digits.bytes().all(|v| v.is_ascii_digit()) {
            return Err("invalid decimal");
        }
        let mut value = digits.parse::<BigInt>().map_err(|_| "invalid decimal")? << 128usize;
        let places = fraction.len() as i32 - exp;
        let power = BigInt::from(10).pow(places.unsigned_abs());
        if places > 0 {
            let rounded = (&value + (&power >> 1usize)) / power;
            if rounded == BigInt::ZERO && value != BigInt::ZERO {
                return Err("below fixed resolution");
            }
            value = rounded;
        } else {
            value *= power;
        }
        if negative {
            value = -value;
        }
        let raw = I256::from_le_slice(&value.to_signed_bytes_le()).ok_or("fixed overflow")?;
        if raw == INVALID.0 {
            return Err("reserved fixed code");
        }
        Ok(Self(raw))
    }
}
impl fmt::Display for Q {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == INVALID {
            return f.write_str("undefined");
        }
        if *self < ZERO {
            f.write_str("-")?;
        }
        let a = self.abs();
        write!(f, "{}", a.int())?;
        let mut rem = a.fract().0;
        if rem != n!(0I256) {
            f.write_str(".")?;
            while rem != n!(0I256) {
                rem *= n!(10I256);
                write!(f, "{}", (rem >> 128u32).as_::<u8>())?;
                rem &= ONE.0 - n!(1I256);
            }
        }
        Ok(())
    }
}
impl fmt::Debug for Q {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

macro_rules! vector {
    ($name:ident,$n:literal,$($c:ident),+) => {
        #[derive(Clone,Copy,Default,PartialEq,Eq,Debug,PartialOrd,Ord)]
        pub struct $name{$(pub $c:Q),+}
        impl $name{
            pub const ZERO:Self=Self{$($c:ZERO),+};
            pub const fn new($($c:Q),+)->Self{Self{$($c),+}}
            pub fn from_array([$($c),+]:[Q;$n])->Self{Self{$($c),+}}
            pub fn from_slice(a:&[Q])->Self {Self::from_array(a[..$n].try_into().unwrap())}
            pub fn to_array(self)->[Q;$n]{[$(self.$c),+]}
            pub fn is_finite(self)->bool{true$(&&self.$c.is_finite())+}
            pub fn dot(self,b:Self)->Q{ZERO$(+self.$c*b.$c)+}
            pub fn length_squared(self)->Q{self.dot(self)}
            pub fn length(self)->Q{self.length_squared().sqrt()}
            pub fn distance_squared(self,b:Self)->Q{(self-b).length_squared()}
            pub fn normalize(self)->Self{self/self.length()}
            pub fn lerp(self,b:Self,t:Q)->Self{self+(b-self)*t}
        }
        impl Add for $name{type Output=Self;fn add(self,b:Self)->Self{Self{$($c:self.$c+b.$c),+}}}
        impl Sub for $name{type Output=Self;fn sub(self,b:Self)->Self{Self{$($c:self.$c-b.$c),+}}}
        impl Neg for $name{type Output=Self;fn neg(self)->Self{Self{$($c:-self.$c),+}}}
        impl Mul for $name{type Output=Self;fn mul(self,b:Self)->Self{Self{$($c:self.$c*b.$c),+}}}
        impl Div for $name{type Output=Self;fn div(self,b:Self)->Self{Self{$($c:self.$c/b.$c),+}}}
        impl Mul<Q> for $name{type Output=Self;fn mul(self,b:Q)->Self{Self{$($c:self.$c*b),+}}}
        impl Mul<$name> for Q{type Output=$name;fn mul(self,b:$name)->$name{b*self}}
        impl Div<Q> for $name{type Output=Self;fn div(self,b:Q)->Self{Self{$($c:self.$c/b),+}}}
        impl AddAssign for $name{fn add_assign(&mut self,b:Self){*self=*self+b;}}
        impl SubAssign for $name{fn sub_assign(&mut self,b:Self){*self=*self-b;}}
        impl MulAssign<Q> for $name{fn mul_assign(&mut self,b:Q){*self=*self*b;}}
        impl DivAssign<Q> for $name{fn div_assign(&mut self,b:Q){*self=*self/b;}}
        impl<'de> serde::Deserialize<'de> for $name{
            fn deserialize<D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error>{Ok(Self::from_array(<[Q;$n]>::deserialize(d)?))}
        }
        impl Sum for $name{fn sum<I:Iterator<Item=Self>>(i:I)->Self{i.fold(Self::ZERO,Add::add)}}

    }
}
macro_rules! spatial_vector {
    ($name:ident,$($c:ident),+) => {
        impl $name{
            pub fn splat(v:Q)->Self{Self{$($c:v),+}}
            pub fn distance(self,b:Self)->Q{(self-b).length()}
            pub fn try_normalize(self)->Option<Self>{let v=self.normalize();v.is_finite().then_some(v)}
            pub fn abs(self)->Self{Self{$($c:self.$c.abs()),+}}
            pub fn min(self,b:Self)->Self{Self{$($c:self.$c.min(b.$c)),+}}
            pub fn max(self,b:Self)->Self{Self{$($c:self.$c.max(b.$c)),+}}
            pub fn min_element(self)->Q{self.to_array().into_iter().min().unwrap()}
            pub fn max_element(self)->Q{self.to_array().into_iter().max().unwrap()}
        }
    }
}
spatial_vector!(V2, x, y);
spatial_vector!(V3, x, y, z);
vector!(V2, 2, x, y);
vector!(V3, 3, x, y, z);
vector!(V4, 4, x, y, z, w);
impl V2 {
    pub const X: Self = Self::new(ONE, ZERO);
    pub const Y: Self = Self::new(ZERO, ONE);
    pub fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }
    pub fn perp_dot(self, b: Self) -> Q {
        self.perp().dot(b)
    }
    pub fn rotate(self, b: Self) -> Self {
        self * b.x + self.perp() * b.y
    }
    pub fn from_angle(a: Q) -> Self {
        let (s, c) = a.sin_cos();
        Self::new(c, s)
    }
    pub fn extend(self, z: Q) -> V3 {
        V3::new(self.x, self.y, z)
    }
}
impl V3 {
    pub const X: Self = Self::new(ONE, ZERO, ZERO);
    pub const Y: Self = Self::new(ZERO, ONE, ZERO);
    pub const Z: Self = Self::new(ZERO, ZERO, ONE);
    pub fn abs_diff_eq(self, b: Self, limit: Q) -> bool {
        (self - b).abs().max_element() <= limit
    }
    pub fn angle_between(self, other: Self) -> Q {
        if self == Self::ZERO || other == Self::ZERO {
            return INVALID;
        }
        self.cross(other).length().atan2(self.dot(other))
    }
    pub fn truncate(self) -> V2 {
        V2::new(self.x, self.y)
    }
    pub fn cross(self, b: Self) -> Self {
        Self::new(
            self.y * b.z - self.z * b.y,
            self.z * b.x - self.x * b.z,
            self.x * b.y - self.y * b.x,
        )
    }
    pub fn project_onto(self, b: Self) -> Self {
        b * (self.dot(b) / b.length_squared())
    }
}
impl Index<usize> for V3 {
    type Output = Q;
    fn index(&self, k: usize) -> &Q {
        match k {
            0 => &self.x,
            1 => &self.y,
            2 => &self.z,
            _ => panic!("axis {k}"),
        }
    }
}

pub fn radial(i: u32, n: u32) -> V3 {
    let (s, c) = (TAU * q(i) / q(n)).sin_cos();
    V3::new(c, ZERO, s)
}
// Differences need 257 bits and a determinant up to 514.
pub fn determinant(a: V2, b: V2, c: V2) -> I1024 {
    // If |coordinate| < 2^253, differences are < 2^254, products
    // < 2^508 and their difference < 2^509. Keep the original full
    // determinant for all other inputs, including the reserved code.
    if [a, b, c].into_iter().all(|p| {
        p.x.0.unsigned_abs().leading_zeros() >= 3 && p.y.0.unsigned_abs().leading_zeros() >= 3
    }) {
        let diff = |v: Q, u: Q| v.0.as_::<I512>() - u.0.as_::<I512>();
        return (diff(b.x, a.x) * diff(c.y, a.y) - diff(b.y, a.y) * diff(c.x, a.x)).as_();
    }
    let diff = |v: Q, u: Q| v.0.as_::<I1024>() - u.0.as_::<I1024>();
    diff(b.x, a.x) * diff(c.y, a.y) - diff(b.y, a.y) * diff(c.x, a.x)
}
pub fn intersect(a: V2, b: V2, c: V2, d: V2) -> bool {
    let between = |a: I1024, b: I1024| {
        a == n!(0I1024) || b == n!(0I1024) || a.is_negative() != b.is_negative()
    };
    let lo = a.min(b);
    let hi = a.max(b);
    c.x.min(d.x) <= hi.x
        && c.y.min(d.y) <= hi.y
        && c.x.max(d.x) >= lo.x
        && c.y.max(d.y) >= lo.y
        && between(determinant(a, b, c), determinant(a, b, d))
        && between(determinant(c, d, a), determinant(c, d, b))
}
pub fn simple_loop(p: &[V2]) -> crate::error::Result<()> {
    let bad = |message: String| crate::error::Error::new("invalid_polygon", message);
    let n = p.len();
    if n < 3 || p.iter().any(|v| !v.is_finite()) {
        return Err(bad("need three finite points".into()));
    }
    for i in 0..n {
        let a = p[i];
        let b = p[(i + 1) % n];
        for j in i + 2..n {
            if (j + 1) % n == i {
                continue;
            }
            let c = p[j];
            let d = p[(j + 1) % n];
            if intersect(a, b, c, d) {
                return Err(bad(format!(
                    "edges {i}-{} and {j}-{} intersect",
                    (i + 1) % n,
                    (j + 1) % n
                )));
            }
        }
    }
    let mut area = n!(0I1024);
    for i in 1..n - 1 {
        area = area
            .checked_add(determinant(p[0], p[i], p[i + 1]))
            .ok_or_else(|| bad("area overflow".into()))?;
    }
    if area <= n!(0I1024) {
        return Err(bad("expected positive area (CCW)".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_integers_and_decimal_boundaries() {
        for s in ["0.125", "-2.5", "10000000000000000001", "1e-31", "-0.00012"] {
            let x = s.parse::<Q>().unwrap();
            assert_eq!(x.to_string().parse::<Q>().unwrap(), x);
        }
        let a = "10000000000000000001".parse::<Q>().unwrap();
        assert_eq!(a - q(10000000000000000000u64), ONE);
        assert_eq!((q(3) * q(3) + q(4) * q(4)).sqrt(), q(5));
        assert_eq!((q(1) / q(0)), INVALID);
        assert_eq!((-ONE).sqrt(), INVALID);
        assert_eq!((q(1u64 << 63) * q(1u64 << 63)) * TWO, INVALID);
        for s in [".", "2e-60", "1e50", "nan", "1.2.3", "e123"] {
            assert!(s.parse::<Q>().is_err(), "{s}");
        }
    }
    #[test]
    fn periodic_and_inverse_laws() {
        let eps = ONE / q(10u128.pow(30));
        assert!(((PI / q(6)).sin() - MID).abs() < eps);
        for i in -180i32..=180 {
            let a = q(i).to_radians();
            let (s, c) = a.sin_cos();
            assert!((s * s + c * c - ONE).abs() < eps);
            assert!(((a + TAU).cos() - c).abs() < eps);
            if i.abs() < 180 {
                assert!((s.atan2(c) - a).abs() < eps);
            }
        }
        assert!(
            (ONE.exp() - "2.7182818284590452353602874713526625".parse::<Q>().unwrap()).abs() < eps
        );
    }
}

impl V3 {
    pub fn rotate(self, axis: Self, radians: Q) -> Self {
        let (s, c) = radians.sin_cos();
        self * c + axis.cross(self) * s + axis * (axis.dot(self) * (ONE - c))
    }
    pub fn transport(self, from: Self, to: Self) -> Self {
        let v = from.cross(to);
        self + v.cross(self) + v.cross(v.cross(self)) / (ONE + from.dot(to))
    }
    pub fn is_normalized(self) -> bool {
        self.is_finite() && (self.length_squared() - ONE).abs() <= ONE / q(5000)
    }
}
impl Q {
    pub fn ceil(self) -> Self {
        -(-self).floor()
    }
}

impl Q {
    /// Shortest decimal scale that round-trips to this exact fixed value.
    pub fn compact(self) -> String {
        use num_bigint::BigInt;
        if !self.is_finite() || self.fract() == ZERO {
            return self.to_string();
        }
        let mut scaled = BigInt::from_signed_bytes_le(&self.0.abs().to_le_bytes());
        let midpoint = BigInt::from(1) << 127usize;
        for places in 1..=39 {
            scaled *= 10;
            let integer = (&scaled + &midpoint) >> 128usize;
            let mut text = format!("{:0width$}", integer, width = places + 1);
            text.insert(text.len() - places, '.');
            if self < ZERO {
                text.insert(0, '-');
            }
            if text.parse::<Self>() == Ok(self) {
                return text;
            }
        }
        unreachable!("39 decimal places resolve 128 binary fractional bits")
    }
}

impl Q {
    pub const MAX: Self = Self(I256::MAX);
    pub fn powi(self, k: i32) -> Self {
        let mut n = k.unsigned_abs();
        let mut x = if k < 0 { ONE / self } else { self };
        let mut y = ONE;
        while n > 0 {
            if n & 1 != 0 {
                y *= x;
            }
            n >>= 1;
            if n > 0 {
                x *= x;
            }
        }
        y
    }
}
impl IndexMut<usize> for V3 {
    fn index_mut(&mut self, i: usize) -> &mut Q {
        match i {
            0 => &mut self.x,
            1 => &mut self.y,
            2 => &mut self.z,
            _ => panic!("axis {i}"),
        }
    }
}
impl From<[Q; 3]> for V3 {
    fn from(x: [Q; 3]) -> Self {
        Self::from_array(x)
    }
}
impl V3 {
    pub const AXES: [Self; 3] = [Self::X, Self::Y, Self::Z];
    pub fn min_position(self) -> usize {
        if self.x <= self.y && self.x <= self.z {
            0
        } else if self.y <= self.z {
            1
        } else {
            2
        }
    }
    pub fn max_position(self) -> usize {
        (-self).min_position()
    }
    pub fn signum(self) -> Self {
        Self::from_array(self.to_array().map(Q::signum))
    }
    pub fn normalize_or_zero(self) -> Self {
        if self == Self::ZERO {
            Self::ZERO
        } else {
            self.normalize()
        }
    }
    pub fn any_orthonormal_vector(self) -> Self {
        self.cross(Self::AXES[self.abs().min_position()])
            .normalize()
    }
    pub fn ceil(self) -> Self {
        Self::from_array(self.to_array().map(Q::ceil))
    }
    pub fn element_product(self) -> Q {
        self.x * self.y * self.z
    }
}
impl fmt::Display for V3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{},{},{}]", self.x, self.y, self.z)
    }
}
impl Add<Q> for V3 {
    type Output = Self;
    fn add(self, t: Q) -> Self {
        self + Self::splat(t)
    }
}
impl Sub<Q> for V3 {
    type Output = Self;
    fn sub(self, t: Q) -> Self {
        self - Self::splat(t)
    }
}

#[derive(Copy, Clone)]
pub struct Rotation(pub [V3; 3]);
impl Rotation {
    pub fn xyz(x: Q, y: Q, z: Q) -> Self {
        Self(V3::AXES.map(|v| v.rotate(V3::Z, z).rotate(V3::Y, y).rotate(V3::X, x)))
    }
    pub fn inverse(self, v: V3) -> V3 {
        V3::from_array(self.0.map(|a| a.dot(v)))
    }
}
impl Mul<V3> for Rotation {
    type Output = V3;
    fn mul(self, v: V3) -> V3 {
        self.0[0] * v.x + self.0[1] * v.y + self.0[2] * v.z
    }
}

impl V3 {
    pub fn extend(self, w: Q) -> V4 {
        V4::new(self.x, self.y, self.z, w)
    }
    pub fn element_sum(self) -> Q {
        self.x + self.y + self.z
    }
}
impl V4 {
    pub fn truncate(self) -> V3 {
        V3::new(self.x, self.y, self.z)
    }
}
impl Q {
    pub fn round(self) -> Self {
        if self < ZERO {
            -(-self + MID).floor()
        } else {
            (self + MID).floor()
        }
    }
    pub fn log2(self) -> Self {
        if self <= ZERO {
            return INVALID;
        }
        let e = 127 - self.0.leading_zeros() as i32;
        let mut t = if e >= 0 {
            Self(self.0 >> (e as u32))
        } else {
            Self(self.0 << ((-e) as u32))
        };
        let mut y = q(e);
        let mut place = MID;
        for _ in 0..128 {
            t *= t;
            if t >= TWO {
                t *= MID;
                y += place;
            }
            if t == ONE {
                break;
            }
            place *= MID;
        }
        y
    }
    /// Positive rational power, rounded only after taking the integer root.
    pub fn pow_ratio(self, p: u32, d: u32) -> Self {
        use num_bigint::BigUint;
        if self < ZERO || d == 0 {
            return INVALID;
        }
        let a = BigUint::from_bytes_le(&self.0.to_le_bytes()).pow(p) << (128 * d);
        let mut root = integer_root(&(&a >> (128 * p)), d);
        if ((&root * 2u32 + 1u32).pow(d) << (128 * p)) <= (a << d) {
            root += 1u32;
        }
        let mut bytes = root.to_bytes_le();
        if bytes.len() > 32 {
            return INVALID;
        }
        bytes.resize(32, 0);
        let raw = I256::from_le_bytes(bytes.try_into().unwrap());
        if raw.is_negative() {
            INVALID
        } else {
            Self(raw)
        }
    }
}

#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub struct Matrix3(pub [V3; 3]);
impl Matrix3 {
    pub const IDENTITY: Self = Self(V3::AXES);
    pub const ZERO: Self = Self([V3::ZERO; 3]);
    pub fn from_cols(a: V3, b: V3, c: V3) -> Self {
        Self([a, b, c])
    }
    pub fn determinant(self) -> Q {
        let [a, b, c] = self.0;
        a.dot(b.cross(c))
    }
    pub fn solve(self, p: V3) -> V3 {
        let [a, b, c] = self.0;
        V3::new(p.dot(b.cross(c)), p.dot(c.cross(a)), p.dot(a.cross(b))) / self.determinant()
    }
}
impl Mul<Q> for Matrix3 {
    type Output = Self;
    fn mul(self, x: Q) -> Self {
        Self(self.0.map(|c| c * x))
    }
}
impl Mul<V3> for Matrix3 {
    type Output = V3;
    fn mul(self, x: V3) -> V3 {
        let [a, b, c] = self.0;
        a * x.x + b * x.y + c * x.z
    }
}
impl Add for Matrix3 {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] + b.0[i]))
    }
}
impl AddAssign for Matrix3 {
    fn add_assign(&mut self, b: Self) {
        *self = *self + b;
    }
}

impl Index<usize> for V2 {
    type Output = Q;
    fn index(&self, i: usize) -> &Q {
        match i {
            0 => &self.x,
            1 => &self.y,
            _ => panic!("axis {i}"),
        }
    }
}
impl Q {
    pub const ULP: Self = Self(n!(1I256));
    pub fn next_down(self) -> Self {
        self - Self::ULP
    }
    pub fn next_up(self) -> Self {
        self + Self::ULP
    }
}

impl V2 {
    pub fn angle_to(self, b: Self) -> Q {
        self.perp_dot(b).atan2(self.dot(b))
    }
}
impl Matrix3 {
    pub fn transpose(self) -> Self {
        Self(std::array::from_fn(|i| {
            V3::from_array(self.0.map(|v| v[i]))
        }))
    }
    pub fn inverse(self) -> Self {
        let [a, b, c] = self.0;
        let det = self.determinant();
        Self([b.cross(c) / det, c.cross(a) / det, a.cross(b) / det]).transpose()
    }
}
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub struct Affine {
    pub basis: Matrix3,
    pub origin: V3,
}
impl Affine {
    pub fn from_translation(origin: V3) -> Self {
        Self {
            basis: Matrix3::IDENTITY,
            origin,
        }
    }
    pub fn from_axis_angle(axis: V3, t: Q) -> Self {
        Self {
            basis: Matrix3(V3::AXES.map(|v| v.rotate(axis, t))),
            origin: V3::ZERO,
        }
    }
    pub fn transform_point3(self, p: V3) -> V3 {
        self.basis * p + self.origin
    }
    pub fn transform_vector3(self, v: V3) -> V3 {
        self.basis * v
    }
    pub fn inverse(self) -> Self {
        let basis = self.basis.inverse();
        Self {
            basis,
            origin: basis * (-self.origin),
        }
    }
    pub fn abs_diff_eq(self, b: Self, limit: Q) -> bool {
        let equal = |a: V3, b: V3| (a - b).abs().max_element() <= limit;
        equal(self.origin, b.origin)
            && self
                .basis
                .0
                .into_iter()
                .zip(b.basis.0)
                .all(|(x, y)| equal(x, y))
    }
}
impl Mul for Affine {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self {
            basis: Matrix3(b.basis.0.map(|v| self.basis * v)),
            origin: self.transform_point3(b.origin),
        }
    }
}

impl Q {
    pub fn recip(self) -> Self {
        ONE / self
    }
}
impl V2 {
    pub fn floor(self) -> Self {
        Self::new(self.x.floor(), self.y.floor())
    }
}
impl V3 {
    pub fn clamp_length_max(self, b: Q) -> Self {
        if self.length_squared() > b * b {
            self.normalize() * b
        } else {
            self
        }
    }
}
impl Rotation {
    // Relative axis from the skew part. At 180 degrees use the
    // nonzero column of R+I with greatest norm instead.
    fn delta(self, b: Self) -> (V3, Q) {
        let [x, y, z] = V3::AXES.map(|v| b * self.inverse(v));
        let skew = V3::new(y.z - z.y, z.x - x.z, x.y - y.x);
        let cosine = x.x + y.y + z.z - ONE;
        if let Some(axis) = skew.try_normalize() {
            (axis, skew.length().atan2(cosine))
        } else if cosine < ZERO {
            let axis = [x + V3::X, y + V3::Y, z + V3::Z]
                .into_iter()
                .max_by_key(|v| v.length_squared())
                .unwrap();
            (axis.normalize(), PI)
        } else {
            (V3::X, ZERO)
        }
    }
    pub fn quaternion(self) -> V4 {
        let (axis, angle) = Self(V3::AXES).delta(self);
        let (s, c) = (angle * MID).sin_cos();
        (axis * s).extend(c)
    }
    pub fn angle_between(self, b: Self) -> Q {
        self.delta(b).1
    }
    pub fn slerp(self, b: Self, t: Q) -> Self {
        if t == ZERO {
            return self;
        }
        if t == ONE {
            return b;
        }
        let (axis, a) = self.delta(b);
        Self(self.0.map(|v| v.rotate(axis, a * t)))
    }
}

impl fmt::Display for V2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{},{}]", self.x, self.y)
    }
}

pub fn aspect_ratio([a, b, c]: [V3; 3]) -> Q {
    a.distance_squared(b)
        .max(b.distance_squared(c))
        .max(c.distance_squared(a))
        / (b - a).cross(c - a).length()
}

#[cfg(test)]
mod properties {
    use super::*;
    use num_bigint::BigInt;
    #[test]
    fn integer_products_quotients_and_storage() {
        let encode = |x: Q| BigInt::from_signed_bytes_le(&x.0.to_le_bytes());
        let round = |a: BigInt, b: BigInt| {
            let sign = a.sign() * b.sign();
            BigInt::from_biguint(
                sign,
                (a.magnitude() + (b.magnitude() >> 1usize)) / b.magnitude(),
            )
        };
        let mut state = 0xED0B_42B3_8067_CB59u64;
        for _ in 0..512 {
            let mut random = || {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                q(state as i64) / q(1000003)
            };
            let (a, b) = (random(), random());
            assert_eq!(encode(a * b), round(encode(a) * encode(b), encode(ONE)));
            assert_eq!(encode(a / b), round(encode(a) << 128usize, encode(b)));
            assert_eq!(a.compact().parse::<Q>(), Ok(a));
        }
        assert_eq!(q(u128::MAX), INVALID);
        assert_eq!(Q::MAX + Q::ULP, INVALID);
        assert_eq!(q(1i128 << 100) * q(1i128 << 29), INVALID);
        assert_eq!(Q::ULP.compact().parse(), Ok(Q::ULP));
        assert_eq!(Q::MAX.compact().parse(), Ok(Q::MAX));
        assert_eq!((ONE / q(10)).compact(), "0.1");
        assert_eq!(q(8).log2(), q(3));
        assert_eq!(MID.log2(), -ONE);
        assert_eq!(q(81).pow_ratio(1, 4), q(3));
    }
    #[test]
    fn rotated_rigid_frame_and_analytic_half_turn() {
        let start = Rotation(V3::AXES);
        let end = Rotation([-V3::X, V3::Y, -V3::Z]);
        let m = start.slerp(end, MID);
        assert!((m * V3::X + V3::Z).length() < ONE / q(1u64 << 36));
        for a in [-127, -20, 0, 50, 129] {
            let r = Rotation::xyz(q(a).to_radians(), q(30).to_radians(), q(-40).to_radians());
            let t = Affine {
                basis: Matrix3(r.0),
                origin: V3::new(q(13), q(7), q(-2)),
            };
            let id = t * t.inverse();
            assert!(id.abs_diff_eq(Affine::from_translation(V3::ZERO), ONE / q(1u64 << 52)));
        }
    }
}

impl Sub for Matrix3 {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] - b.0[i]))
    }
}
impl Matrix3 {
    pub fn rotation_x(a: Q) -> Self {
        Self(Rotation::xyz(a, ZERO, ZERO).0)
    }
}
impl V3 {
    pub fn reject_from_normalized(self, n: Self) -> Self {
        self - n * self.dot(n)
    }
}

impl Affine {
    pub const IDENTITY: Self = Self {
        basis: Matrix3::IDENTITY,
        origin: V3::ZERO,
    };
    pub fn from_scale(v: V3) -> Self {
        Self {
            basis: Matrix3([V3::X * v.x, V3::Y * v.y, V3::Z * v.z]),
            origin: V3::ZERO,
        }
    }
    pub fn placement(offset: V3, degrees: V3) -> Self {
        let [x, y, z] = degrees.to_array().map(Q::to_radians);
        Self::from_translation(offset)
            * Self::from_axis_angle(V3::Z, z)
            * Self::from_axis_angle(V3::Y, y)
            * Self::from_axis_angle(V3::X, x)
    }
}

impl Affine {
    pub fn columns(self) -> [Q; 16] {
        let [a, b, c] = self.basis.0;
        [
            a.x,
            a.y,
            a.z,
            ZERO,
            b.x,
            b.y,
            b.z,
            ZERO,
            c.x,
            c.y,
            c.z,
            ZERO,
            self.origin.x,
            self.origin.y,
            self.origin.z,
            ONE,
        ]
    }
}

// Exact floor of the positive nth root. Start above the root using
// only bit length. Newton steps decrease until the integer floor is
// reached, regardless of optional features of the bigint dependency.
pub(crate) fn integer_root(n: &num_bigint::BigUint, degree: u32) -> num_bigint::BigUint {
    use num_bigint::BigUint;
    assert!(degree != 0);
    if degree == 1 || n.bits() == 0 {
        return n.clone();
    }
    if n.bits() <= u64::from(degree) {
        return BigUint::from(1u32);
    }
    let mut upper = BigUint::from(1u32) << n.bits().div_ceil(u64::from(degree));
    loop {
        let next = (&upper * (degree - 1) + n / upper.pow(degree - 1)) / degree;
        if next >= upper {
            return upper;
        }
        upper = next;
    }
}

#[test]
fn root_integer_boundaries() {
    use num_bigint::BigUint;
    for degree in [1, 2, 3, 5, 12, 31] {
        assert_eq!(
            integer_root(&BigUint::from(0u8), degree),
            BigUint::from(0u8)
        );
        for shift in [0u32, 1, 15, 31, 63, 64, 127, 255] {
            let base = (BigUint::from(1u8) << shift) + 17u32;
            let perfect = base.pow(degree);
            for n in [&perfect - 1u32, perfect.clone(), &perfect + 1u32] {
                let root = integer_root(&n, degree);
                assert!(root.pow(degree) <= n && (root + 1u32).pow(degree) > n);
            }
        }
    }
}

#[cfg(test)]
mod perf_differential {
    use super::*;
    fn original(a: Q, b: Q, product: bool) -> Q {
        if a == INVALID || b == INVALID || (!product && b == ZERO) {
            return INVALID;
        }
        let (x, y) = (a.0.abs().as_::<I512>(), b.0.abs().as_::<I512>());
        let n = if product {
            (x * y + (n!(1I512) << 127u32)) >> 128u32
        } else {
            ((x << 128u32) + (y >> 1u32)) / y
        };
        Q::narrow(if (a < ZERO) != (b < ZERO) { -n } else { n })
    }
    #[test]
    fn perf_exact_paths() {
        let cases = [
            ZERO,
            ONE,
            -ONE,
            TWO,
            -TWO,
            MID,
            -MID,
            Q::ULP,
            -Q::ULP,
            Q::MAX,
            -Q::MAX,
            INVALID,
            Q(n!(3I256)),
            -Q(n!(3I256)),
            q(1i128 << 126),
            q(i128::MAX),
            q(-37),
        ];
        let mut state = 0x89235baca923u64;
        let mut random = || {
            let mut bytes = [0; 32];
            for word in bytes.as_chunks_mut::<8>().0 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                word.copy_from_slice(&state.to_le_bytes());
            }
            Q(I256::from_le_bytes(bytes))
        };
        for i in 0..4096 {
            let a = if i < cases.len() { cases[i] } else { random() };
            for b in cases.into_iter().chain([random(), q(random().int())]) {
                assert_eq!(a * b, original(a, b, true));
                assert_eq!(a / b, original(a, b, false));
            }
            let mut point = || V2::new(random(), random());
            for shift in [0u32, 4, 128] {
                let [x, y, z] = [point(), point(), point()]
                    .map(|p| V2::new(Q(p.x.0 >> shift), Q(p.y.0 >> shift)));
                let d = |x: Q, y: Q| x.0.as_::<I1024>() - y.0.as_::<I1024>();
                assert_eq!(
                    determinant(x, y, z),
                    d(y.x, x.x) * d(z.y, x.y) - d(y.y, x.y) * d(z.x, x.x)
                );
            }
        }
    }
    #[test]
    fn perf_integer_timing() {
        if !*crate::perf::ENABLED {
            return;
        }
        use std::hint::black_box;
        for i in 0..21 {
            for reference in [i % 2 == 0, i % 2 != 0] {
                let _t = crate::perf::span(if reference {
                    "division_reference_ns"
                } else {
                    "division_ns"
                });
                for j in 1..10001 {
                    let a = black_box(Q::MAX - q(j));
                    let b = black_box(q(j % 300 + 1));
                    black_box(if reference {
                        original(a, b, false)
                    } else {
                        a / b
                    });
                }
            }
        }
    }
}
