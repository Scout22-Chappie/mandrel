//! SVG geometry in original image pixels. Curve sampling uses transformed
//! control polygons or a bound on speed in the ellipse parameter.
use super::*;
#[derive(Copy, Clone)]
pub(super) struct Map {
    x: V2,
    y: V2,
    shift: V2,
}
impl Map {
    pub const IDENTITY: Self = Self {
        x: V2::X,
        y: V2::Y,
        shift: V2::ZERO,
    };
    fn vector(self, p: V2) -> V2 {
        self.x * p.x + self.y * p.y
    }
    fn point(self, p: V2) -> V2 {
        self.shift + self.vector(p)
    }
    fn then_local(self, b: Self) -> Self {
        Self {
            x: self.vector(b.x),
            y: self.vector(b.y),
            shift: self.point(b.shift),
        }
    }
    pub fn transform(&mut self, input: &str) -> Result<()> {
        let mut s = Cursor(input.trim());
        while !s.0.is_empty() {
            let (name, tail) =
                s.0.split_once('(')
                    .ok_or_else(|| bad("expected SVG transform"))?;
            s.0 = tail.trim_start();
            let mut args = Vec::new();
            while !s.0.starts_with(')') {
                if args.len() == 6 {
                    return Err(bad("too many transform arguments"));
                }
                args.push(s.number()?);
            }
            s.advance(1);
            let mut m = Self::IDENTITY;
            match (name.trim(), args.as_slice()) {
                ("matrix", &[a, b, c, d, e, f]) => {
                    m.x = V2::new(a, b);
                    m.y = V2::new(c, d);
                    m.shift = V2::new(e, f);
                }
                ("translate", &[x]) => m.shift.x = x,
                ("translate", &[x, y]) => m.shift = V2::new(x, y),
                ("scale", &[u]) => {
                    m.x.x = u;
                    m.y.y = u;
                }
                ("scale", &[x, y]) => {
                    m.x.x = x;
                    m.y.y = y;
                }
                ("rotate", &[a, ..]) if args.len() == 1 || args.len() == 3 => {
                    let (sin, cos) = a.to_radians().sin_cos();
                    m.x = V2::new(cos, sin);
                    m.y = V2::new(-sin, cos);
                    if args.len() == 3 {
                        let center = V2::from_slice(&args[1..]);
                        m.shift = center - m.vector(center);
                    }
                }
                ("skewX", &[a]) => m.y.x = a.to_radians().tan(),
                ("skewY", &[a]) => m.x.y = a.to_radians().tan(),
                _ => return Err(bad("unknown SVG transform or argument count")),
            }
            *self = self.then_local(m);
            if ![self.x, self.y, self.shift].iter().all(|v| v.is_finite()) {
                return Err(bad("transform outside fixed range"));
            }
        }
        Ok(())
    }
}
struct Cursor<'a>(&'a str);
impl Cursor<'_> {
    fn advance(&mut self, count: usize) {
        self.0 = self.0[count..].trim_start();
        if let Some(rest) = self.0.strip_prefix(',') {
            self.0 = rest.trim_start();
        }
    }
    fn flag(&mut self) -> Result<bool> {
        let value = match self.0.as_bytes().first() {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return Err(bad("expected SVG arc flag")),
        };
        self.advance(1);
        Ok(value)
    }
    fn number(&mut self) -> Result<Q> {
        let s = self.0.as_bytes();
        let mut i = usize::from(matches!(s.first(), Some(b'+' | b'-')));
        while s.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if s.get(i) == Some(&b'.') {
            i += 1;
            while s.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        if matches!(s.get(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(s.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            while s.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        let n = self.0[..i].parse().map_err(bad)?;
        self.advance(i);
        Ok(n)
    }
    fn pair(&mut self) -> Result<V2> {
        Ok(V2::new(self.number()?, self.number()?))
    }
}
fn sample(out: &mut Vec<V2>, length: Q, end: V2, f: impl Fn(Q) -> V2) -> Result<()> {
    if !length.is_finite() || length > num(65536 - out.len()) {
        return Err(bad("oversized SVG curve"));
    }
    let n = length.ceil().int();
    for i in 1..n {
        out.push(f(num(i) / num(n)))
    }
    if n > 0 {
        out.push(end)
    }
    Ok(())
}
fn arc(
    out: &mut Vec<V2>,
    m: Map,
    a: V2,
    b: V2,
    r: V2,
    rot: Q,
    [large, sweep]: [bool; 2],
) -> Result<()> {
    if a == b {
        return Ok(());
    }
    if r.min_element() == ZERO {
        out.push(m.point(b));
        return Ok(());
    }
    let (sn, cs) = rot.to_radians().sin_cos();
    let x = V2::new(cs, sn);
    let y = V2::new(-sn, cs);
    let h = (a - b) * MID;
    let p = V2::new(x.dot(h), y.dot(h)) / r;
    let len = p.length();
    if !len.is_finite() || len <= ZERO {
        return Err(bad("unresolved elliptical arc"));
    }
    let u = p / len.max(ONE);
    let z = (ONE - u.length_squared()).max(ZERO).sqrt() * if large == sweep { -ONE } else { ONE };
    let v = V2::new(-u.y, u.x).normalize() * z;
    let radii = r * len.max(ONE);
    let major = m.vector(x * radii.x);
    let minor = m.vector(y * radii.y);
    let center = m.point((a + b) * MID) + major * v.x + minor * v.y;
    let start = u - v;
    let mut da = start.angle_to(-u - v);
    if sweep && da < ZERO {
        da += TAU
    }
    if !sweep && da > ZERO {
        da -= TAU
    }
    let angle = start.y.atan2(start.x);
    sample(
        out,
        da.abs() * (major.length() + minor.length()),
        m.point(b),
        |t| {
            let (s, c) = (angle + t * da).sin_cos();
            center + major * c + minor * s
        },
    )
}

pub(super) fn path(input: &str, m: Map) -> Result<Vec<V2>> {
    let mut s = Cursor(input.trim());
    let mut out = Vec::new();
    let mut pos = V2::ZERO;
    let mut cmd = 0;
    let mut first = V2::ZERO;
    let mut cubic = None;
    let mut quadratic = None;
    while !s.0.is_empty() {
        let byte = s.0.as_bytes()[0];
        if byte.is_ascii_alphabetic() {
            cmd = byte;
            s.advance(1);
        }
        let op = cmd.to_ascii_uppercase();
        if out.is_empty() && op != b'M' {
            return Err(bad("missing initial M"));
        }
        let origin = if cmd.is_ascii_lowercase() {
            pos
        } else {
            V2::ZERO
        };
        let last_c = cubic.take().unwrap_or(pos);
        let last_q = quadratic.take().unwrap_or(pos);
        let end = match op {
            b'M' => {
                if !out.is_empty() {
                    return Err(bad("one continuous subpath per id"));
                }
                first = origin + s.pair()?;
                cmd = if cmd == b'M' { b'L' } else { b'l' };
                first
            }
            b'L' => origin + s.pair()?,
            b'H' => V2::new(origin.x + s.number()?, pos.y),
            b'V' => V2::new(pos.x, origin.y + s.number()?),
            b'Z' => {
                cmd = 0;
                first
            }
            b'C' | b'S' | b'Q' | b'T' => {
                let (b, c, d) = if matches!(op, b'C' | b'S') {
                    let b = if op == b'C' {
                        origin + s.pair()?
                    } else {
                        pos * TWO - last_c
                    };
                    let c = origin + s.pair()?;
                    cubic = Some(c);
                    (b, c, origin + s.pair()?)
                } else {
                    let mid = if op == b'Q' {
                        origin + s.pair()?
                    } else {
                        pos * TWO - last_q
                    };
                    quadratic = Some(mid);
                    let d = origin + s.pair()?;
                    (pos.lerp(mid, TWO / num(3)), d.lerp(mid, TWO / num(3)), d)
                };
                let [a, b, c, z] = [pos, b, c, d].map(|p| m.point(p));
                sample(
                    &mut out,
                    a.distance(b) + b.distance(c) + c.distance(z),
                    z,
                    |t| {
                        let r = ONE - t;
                        a * r.powi(3)
                            + num(3) * b * t * r * r
                            + num(3) * c * t * t * r
                            + z * t.powi(3)
                    },
                )?;
                d
            }
            b'A' => {
                let radii = s.pair()?.abs();
                let angle = s.number()?;
                let large = s.flag()?;
                let sweep = s.flag()?;
                let d = origin + s.pair()?;
                arc(&mut out, m, pos, d, radii, angle, [large, sweep])?;
                d
            }
            _ => return Err(bad("invalid SVG command")),
        };
        if matches!(op, b'M' | b'L' | b'H' | b'V' | b'Z') {
            out.push(m.point(end))
        }
        if out.len() > 65536 {
            return Err(bad("path exceeds 65536 samples"));
        }
        pos = end;
    }
    if out.is_empty() || !out.iter().all(|p| p.is_finite()) {
        return Err(bad("empty or out-of-range SVG path"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equivalents_and_transform_order() {
        let mut m = Map::IDENTITY;
        m.transform("translate(13 -7) scale(2, 3)").unwrap();
        let p = path("m2,1 3 0v5h-3z", m).unwrap();
        assert_eq!(p, path("M17-4H23V11H17Z", Map::IDENTITY).unwrap());
        for (a, b) in [
            ("M.1,2q1-2 2 0t2 0", "M1e-1,2 Q1.1 0 2.1 2 3.1 4 4.1 2"),
            (
                "M0 0 c1 2 3 4 5 6 s1 1 2 2",
                "M0 0 C1 2 3 4 5 6 7 8 6 7 7 8",
            ),
        ] {
            assert_eq!(path(a, m).unwrap(), path(b, m).unwrap())
        }
        for text in [
            "",
            "M0",
            "L0 0",
            "M0 0 M0 0",
            "M0. 0 Z3",
            "M0 0 L1e+ 5",
            "M0 0 A2 3 0 2 1 4 5",
            "M0 0 Q50000 4 0 0",
        ] {
            assert!(path(text, Map::IDENTITY).is_err(), "{text}")
        }
    }
    #[test]
    fn elliptical_arc_respects_sweep_and_radii() {
        for sweep in [0, 1] {
            let p = path(&format!("M-8,0 A4,2 0 0 {sweep} 8,0"), Map::IDENTITY).unwrap();
            assert_eq!(p.last(), Some(&(V2::X * num(8))));
            for v in &p[1..p.len() - 1] {
                assert!((v.x * v.x + num(4) * v.y * v.y - num(64)).abs() < num(65536) * Q::ULP);
                assert_eq!(v.y < ZERO, sweep == 1);
            }
        }
    }
}
