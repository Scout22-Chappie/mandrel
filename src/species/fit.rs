use super::*;
use crate::fixed::{V3 as V, *};
use crate::mesh::Mesh;

pub(super) fn eyelid(mesh: &Mesh, pts: &[V3], center: V3, r: Q) -> Result<[Q; 5]> {
    // The complete membrane, including the swept rim, must stay on the globe.
    // A frontal disc test alone lets a moving plane retreat outside the socket.
    let mut lo = Q::MAX;
    let mut hi = ZERO;
    for (i, p) in pts.iter().enumerate() {
        let radial = (p.distance(center) - r) * q(1000);
        if !((q(5) / q(100))..=(q(35) / q(10))).contains(&radial) {
            return Err(fail(format!(
                "corneal shell vertex {i}: offset {radial} mm outside 0.05..3.5"
            )));
        }
        lo = lo.min(radial);
        hi = hi.max(radial);
    }
    let (mut aspect, mut shrink, mut stretch) = (ZERO, ONE, ONE);
    for (i, t) in mesh.triangles.iter().enumerate() {
        let [a, b, c] = t.indices.map(|v| pts[v as usize]);
        let area = (b - a).cross(c - a).length();
        let [u, v, w] = t.indices.map(|v| mesh.positions[v as usize]);
        let ratio = area / (v - u).cross(w - u).length();
        let shape = a
            .distance_squared(b)
            .max(b.distance_squared(c))
            .max(c.distance_squared(a))
            / area;
        if !((q(55) / q(100))..=(q(165) / q(100))).contains(&ratio) || shape > q(14) {
            return Err(fail(format!(
                "eyelid triangle {i}: edge/altitude {shape}, area ratio {ratio}"
            )));
        }
        aspect = aspect.max(shape);
        shrink = shrink.min(ratio);
        stretch = stretch.max(ratio);
    }
    Ok([lo, hi, aspect, shrink, stretch])
}

// Use fixed area quantiles on the bind-facing side. Never reselect the
// samples after deformation, or a lifting section can silently disappear.
pub(super) struct Contact {
    pub i: usize,
    pub j: usize,
    limit: Q,
    peak: Q,
    span: Q,
    samples: Vec<([u32; 3], [Q; 3])>,
}
impl Contact {
    pub fn new(i: usize, j: usize, limit: Q, mesh: &Mesh, base: &Solid) -> Result<Self> {
        let mut total = ZERO;
        let mut faces = vec![];
        for t in &mesh.triangles {
            let [a, b, c] = t.indices.map(|k| mesh.positions[k as usize]);
            let n = (b - a).cross(c - a);
            if mesh.support.is_some() {
                if t.panel != 2 {
                    continue;
                }
            } else {
                let mid = (a + b + c) / q(3);
                let (_, out) = base.signed_distance(mid);
                if n.dot(out) >= ZERO {
                    continue;
                }
            }
            total += n.length();
            faces.push((total, t.indices));
        }
        if faces.is_empty() {
            return Err(Error::new("floating_mount", "no facing contact surface"));
        }
        let mut samples = Vec::with_capacity(384);
        for k in 0..384 {
            let a = (q(k) + MID) / q(384) * total;
            let f = faces[faces.partition_point(|p| p.0 < a)].1;
            let u = ((q(k) + MID) * (q(754877666) / q(1000000000)))
                .fract()
                .sqrt();
            let v = ((q(k) + MID) * (q(569840296) / q(1000000000))).fract();
            samples.push((f, [ONE - u, u * (ONE - v), u * v]));
        }
        Ok(Self {
            i,
            j,
            limit,
            peak: ZERO,
            span: ZERO,
            samples,
        })
    }
    pub fn measure(
        &mut self,
        pt: &[V3],
        part: &Solid,
        base: &Solid,
        phase: Option<Q>,
    ) -> Result<()> {
        let mut gaps: Vec<_> = self
            .samples
            .iter()
            .map(|&(ix, bary)| {
                let [a, b, c] = ix.map(|v| pt[v as usize]);
                let p: V = a * bary[0] + b * bary[1] + c * bary[2];
                p.distance(base.closest_surface(p)) * q(1000)
            })
            .collect();
        let k = (gaps.len() * 85).div_ceil(100) - 1;
        let p85 = *gaps.select_nth_unstable_by(k, Q::cmp).1;
        let gap = part.separation(base, (self.limit + (q(1) / q(10))) * (q(1) / q(1000))) * q(1000);
        if p85 > self.limit || gap > self.limit {
            return Err(Error::new(
                "floating_mount",
                format!(
                    "phase {phase:?}, min {gap:.3} mm, contact P85 {p85:.3} mm > {} mm",
                    self.limit
                ),
            ));
        }
        self.span = self.span.max(p85);
        self.peak = self.peak.max(gap);
        Ok(())
    }
    pub fn report(&self, s: &Scene) -> Value {
        json!({"part":s.parts[self.i].id,"base":s.parts[self.j].id,"peak_gap_mm":self.peak,"peak_p85_mm":self.span,"max_mm":self.limit,"samples":self.samples.len()})
    }
}
