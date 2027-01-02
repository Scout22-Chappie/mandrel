//! Pattern space is metric. Only the dressing coordinates follow a guide.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contour {
    start: U,
    segments: Vec<Segment>,
    pitch_mm: Q,
    #[serde(default)]
    zones: Vec<Zone>,
    fit: Option<Fit>,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Fit {
    Horizontal,
    Vertical,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    edge: String,
    to: U,
    controls: Option<[U; 2]>,
    divisions: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Zone {
    min: U,
    max: U,
    pitch_mm: Q,
}

#[derive(Default)]
pub(super) struct Flat {
    pub points: Vec<U>,
    pub start: Vec<V>,
    pub distances: Vec<Q>,
    pub edges: BTreeMap<String, Vec<usize>>,
    pub tris: Vec<[usize; 3]>,
}
impl Flat {
    fn point(&mut self, panel: &Panel, p: U, u: Q, v: Q, dist: Q) -> Result<()> {
        let rows = &panel.rows;
        let j = rows.partition_point(|r| (num(r.at)) < v).max(1);
        let (a, b) = (&rows[j - 1], &rows[j]);
        let t = (v - num(a.at)) / num(b.at - a.at);
        let q = a.sample(u).lerp(b.sample(u), t);
        if !p.is_finite() || !q.is_finite() {
            return Err(bad(format!("{} invalid placement at {p}", panel.id)));
        }
        self.points.push(p * num(1) / num(1000));
        self.start.push(q * num(1) / num(1000));
        self.distances.push(dist);
        Ok(())
    }
}
impl Panel {
    pub(super) fn flatten(&self) -> Result<Flat> {
        use Side::*;
        let [n, m] = self.grid;
        for row in &self.rows {
            if let Guide::Gather {
                along,
                normal,
                pleats_mm,
                ratio,
                ..
            } = &row.guide
                && (!along.is_normalized()
                    || !normal.is_normalized()
                    || along.dot(*normal).abs() > (num(1) / num(1000000u128))
                    || !(MID..ONE).contains(ratio)
                    || pleats_mm.iter().any(|x| *x <= ZERO)
                    || (pleats_mm.iter().copied().sum::<Q>() - self.size_mm.x).abs()
                        > (num(1) / num(1000000u128)))
            {
                return Err(bad(format!(
                    "{} invalid gather frame, ratio or paper width at {}",
                    self.id, row.at
                )));
            }
        }
        if self.size_mm.min_element() <= ZERO
            || !self.size_mm.is_finite()
            || self.rows.first().map(|r| r.at) != Some(0)
            || self.rows.len() < 2
            || self.rows.windows(2).any(|w| w[0].at >= w[1].at)
            || self
                .rows
                .iter()
                .any(|r| matches!(&r.guide,Guide::Rail(p) if p.len()<2))
            || !((num(25) / num(100))..=ONE).contains(&self.elastic_ratio)
            || self
                .channel_mm
                .is_some_and(|s| s <= ZERO || s > self.size_mm.x * num(6) / num(10))
        {
            return Err(bad(format!(
                "{}: invalid paper dimensions, guides or elastic",
                self.id
            )));
        }
        if let Some(c) = &self.contour {
            if [n, m] != [0, 0] || !self.cut.is_empty() || self.channel_mm.is_some() {
                return Err(bad(
                    "contour and grid are mutually exclusive; use a straight band for a channel",
                ));
            }
            return c.mesh(self);
        }
        if !(1..=512).contains(&n)
            || !(1..=512).contains(&m)
            || self.rows.last().unwrap().at != m
            || self
                .cut
                .values()
                .any(|c| matches!(c,Curve::Polyline(p) if p.len()<2))
        {
            return Err(bad(format!("{}: invalid grid", self.id)));
        }
        let mut f = Flat::default();
        let cut = |s, t| self.cut.get(&s).map_or(ZERO, |c| c.eval(t));
        for j in 0..=m {
            let v = num(j) / num(m);
            for i in 0..=n {
                let u = num(i) / num(n);
                let l = cut(Left, v);
                let r = self.size_mm.x + cut(Right, v);
                let lo = cut(Bottom, u);
                let hi = self.size_mm.y + cut(Top, u);
                let p = U::new(l + u * (r - l), lo + v * (hi - lo));
                let a = f.points.len();
                f.point(
                    self,
                    p,
                    u,
                    num(j),
                    (p.x - l).min(r - p.x).min(p.y - lo).min(hi - p.y),
                )?;
                if i < n && j < m {
                    let (b, c, d) = (a + 1, a + n + 2, a + n + 1);
                    f.tris.extend(if (i + j) % 2 == 0 {
                        [[a, b, c], [a, c, d]]
                    } else {
                        [[a, b, d], [b, c, d]]
                    });
                }
            }
        }
        for (name, off, stride, len) in [
            ("left", 0, n + 1, m),
            ("right", n, n + 1, m),
            ("bottom", 0, 1, n),
            ("top", m * (n + 1), 1, n),
        ] {
            f.edges
                .insert(name.into(), (0..=len).map(|i| off + stride * i).collect());
        }
        Ok(f)
    }
}

impl Segment {
    // Sample by arc length so sewing partners retain a uniform stitch pitch
    // even at a tight turn or when a Bezier handle coincides with an endpoint.
    fn samples(&self, p: U) -> Result<Vec<U>> {
        check_id(&self.edge)?;
        let n = self.divisions;
        if !(1..=2048).contains(&n) {
            return Err(bad(format!("{} invalid divisions", self.edge)));
        }
        let Some([a, b]) = self.controls else {
            return Ok((0..n).map(|i| p.lerp(self.to, num(i) / num(n))).collect());
        };
        let eval = |t: Q| {
            let s = ONE - t;
            p * s * s * s + num(3) * s * t * (s * a + t * b) + self.to * t * t * t
        };
        let k = (n * 12).max(96);
        let mut arc = vec![ZERO];
        for i in 1..=k {
            let at = |j: usize| eval(num(j) / num(k));
            arc.push(arc[i - 1] + at(i).distance(at(i - 1)));
        }
        if !arc[k].is_finite() || arc[k] < (num(1) / num(100000u128)) {
            return Err(bad("degenerate cubic"));
        }
        let mut out = vec![p];
        for i in 1..n {
            let d = arc[k] * (num(i) / num(n));
            let j = arc.partition_point(|&x| x < d);
            out.push(eval(
                (num(j - 1) + (d - arc[j - 1]) / (arc[j] - arc[j - 1])) / num(k),
            ));
        }
        Ok(out)
    }
}
fn segments(p: &[U]) -> impl Iterator<Item = (U, U)> + '_ {
    p.iter().copied().zip(p.iter().copied().cycle().skip(1))
}
fn inside(q: U, p: &[U]) -> bool {
    segments(p)
        .filter(|(a, b)| {
            (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) * (b.x - a.x) / (b.y - a.y)
        })
        .count()
        % 2
        == 1
}
fn edge_distance(q: U, p: &[U]) -> Q {
    segments(p)
        .map(|(a, b)| {
            let v = b - a;
            q.distance_squared(a + v * ((q - a).dot(v) / v.length_squared()).clamp(ZERO, ONE))
        })
        .fold(Q::MAX, Q::min)
        .sqrt()
}
fn local(q: U, p: &[U]) -> Q {
    // Span of a scanline in the initial dressing guide (does not change UV).
    let mut lo = Q::MAX;
    let mut hi = -Q::MAX;
    for (a, b) in segments(p) {
        if q.y < a.y.min(b.y) - (num(1) / num(100000000u128))
            || q.y > a.y.max(b.y) + (num(1) / num(100000000u128))
        {
            continue;
        }
        if (a.y - b.y).abs() < (num(1) / num(100000000u128)) {
            lo = lo.min(a.x.min(b.x));
            hi = hi.max(a.x.max(b.x));
        } else {
            let x = a.x + (b.x - a.x) * (q.y - a.y) / (b.y - a.y);
            lo = lo.min(x);
            hi = hi.max(x);
        }
    }
    if hi - lo < (num(1) / num(10000000u128)) {
        MID
    } else {
        ((q.x - lo) / (hi - lo)).clamp(ZERO, ONE)
    }
}
impl Contour {
    fn mesh(&self, panel: &Panel) -> Result<Flat> {
        let pitch = self.pitch_mm;
        if !(MID..=num(1000)).contains(&pitch)
            || self.zones.iter().any(|z| {
                !(MID..pitch).contains(&z.pitch_mm) || (z.max - z.min).min_element() <= ZERO
            })
        {
            return Err(bad("invalid refinement zone or spacing"));
        }
        let mut f = Flat::default();
        let mut q = self.start;
        let mut pts = vec![];
        for line in &self.segments {
            let i = pts.len();
            pts.extend(line.samples(q)?);
            if f.edges
                .insert(line.edge.clone(), (i..=pts.len()).collect())
                .is_some()
            {
                return Err(bad(format!("duplicate edge {}", line.edge)));
            }
            q = line.to;
        }
        let n = pts.len();
        let area2 = segments(&pts).map(|(a, b)| a.perp_dot(b)).sum::<Q>();
        if n < 3
            || q != self.start
            || segments(&pts).any(|(a, b)| {
                !a.is_finite() || a.distance_squared(b) < (num(1) / num(100000000u128))
            })
            || area2.abs() < (num(1) / num(100000000u128))
        {
            return Err(bad(format!(
                "{} requires a closed, nondegenerate contour",
                panel.id
            )));
        }
        for edge in f.edges.values_mut() {
            if *edge.last().unwrap() == n {
                *edge.last_mut().unwrap() = 0
            }
        }
        let rim = pts.clone();
        let min = rim.iter().copied().reduce(U::min).unwrap();
        let max = rim.iter().copied().reduce(U::max).unwrap();
        let mut pitches = vec![pitch];
        pitches.extend(self.zones.iter().map(|z| z.pitch_mm));
        pitches.sort_by(Q::cmp);
        pitches.dedup();
        let spacing = |p: U| {
            self.zones
                .iter()
                .filter(|z| (p - z.min).min_element() >= ZERO && (z.max - p).min_element() >= ZERO)
                .map(|z| z.pitch_mm)
                .fold(pitch, Q::min)
        };
        // Fine zones go first. A deterministic disk exclusion radius handles
        // competing sites at the transition between two lattice spacings.
        let mut bins = BTreeMap::<(i32, i32), Vec<U>>::new();
        for h in pitches {
            let size = (max - min) / h;
            if size.x * size.y > num(1000000) {
                return Err(bad("excessive refinement"));
            }
            for y in 0..=(size.y * (num(116) / num(100))).int() as usize {
                for x in 0..=size.x.int() as usize {
                    let p = min
                        + h * U::new(
                            num(x) + (num(25) / num(100)) + MID * num(y % 2),
                            (num(y) + MID) * num(8660254037844386i64) / num(10000000000000000i64),
                        );
                    if spacing(p) != h
                        || !inside(p, &rim)
                        || edge_distance(p, &rim) < (num(62) / num(100)) * h
                    {
                        continue;
                    }
                    let [i, j] = (p / pitch).to_array().map(|v| v.int() as i32);
                    let b = glam::IVec2::new(i, j);
                    if (-1..=1).any(|j| {
                        (-1..=1).any(|i| {
                            bins.get(&(b.x + i, b.y + j)).is_some_and(|v| {
                                v.iter()
                                    .any(|q| p.distance_squared(*q) < (num(59) / num(100)) * h * h)
                            })
                        })
                    }) {
                        continue;
                    }
                    bins.entry((b.x, b.y)).or_default().push(p);
                    pts.push(p);
                }
            }
        }
        let boundary: BTreeSet<_> = (0..n).map(|i| [i, (i + 1) % n]).collect();
        for pass in 0..=2 {
            let triangles = crate::planar::triangulate(&pts, &boundary)
                .map_err(|e| bad(format!("{}: {e}", panel.id)))?;
            f.tris.clear();
            let mut centers = vec![U::ZERO; pts.len()];
            let mut weights = vec![ZERO; pts.len()];
            for (tri, _) in triangles {
                let [a, b, c] = tri.map(|i| pts[i]);
                let center = (a + b + c) / num(3);
                // Interior sites cannot be connected through a constraint.
                if tri.iter().all(|&i| i < n)
                    && ((0..3).any(|i| {
                        let a = tri[i];
                        let b = tri[(i + 1) % 3];
                        if area2 > ZERO {
                            (b + 1) % n == a
                        } else {
                            (a + 1) % n == b
                        }
                    }) || !inside(center, &rim))
                {
                    continue;
                }
                f.tris.push(tri);
                let mass = (b - a).perp_dot(c - a);
                for i in tri {
                    centers[i] += mass * center;
                    weights[i] += mass;
                }
            }
            if f.tris.len() != 2 * pts.len() - 2 - n {
                return Err(bad(format!("{} invalid planar disk", panel.id)));
            }
            if pass != 2 {
                for i in n..pts.len() {
                    let new = pts[i].lerp(centers[i] / weights[i], num(82) / num(100));
                    if !inside(new, &rim) {
                        return Err(bad("smoothing crossed a concavity"));
                    }
                    pts[i] = new;
                }
            }
        }
        let rotated: Vec<_> = rim.iter().map(|p| U::new(p.y, p.x)).collect();
        for p in pts {
            let mut uv = (p - min) / (max - min);
            match self.fit {
                Some(Fit::Horizontal) => uv.x = local(p, &rim),
                Some(Fit::Vertical) => uv.y = local(U::new(p.y, p.x), &rotated),
                None => (),
            }
            f.point(
                panel,
                p,
                uv.x,
                uv.y * num(panel.rows.last().unwrap().at),
                edge_distance(p, &rim),
            )?;
        }
        Ok(f)
    }
}
