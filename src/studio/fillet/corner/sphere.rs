//! Refine the actual spherical triangles, not just their circular sections.
//! One split per undirected edge; both faces see the same midpoint and the
//! incident surface consumes the same split history when the edge is a rim.
use super::*;

type Tri = [usize; 3];
fn longest(patch: &MeshPatch, g: &Geometry, f: Tri) -> [usize; 2] {
    edges(f)
        .into_iter()
        .map(|(a, b)| pair(a, b))
        .max_by_key(|&[a, b]| (patch.point(g, a).distance_squared(patch.point(g, b)), a, b))
        .unwrap()
}

pub(super) fn refine(
    g: &Geometry,
    d: &Disk<'_>,
    opt: &Options,
    out: &mut Solution,
    s: Ball,
    limit: Q,
) -> Result<()> {
    let max = opt.max_segments.unwrap_or(1024);
    let first = g.points.len();
    let mut rails = BTreeMap::new();
    let mut counts = Vec::new();
    for terminal in &d.terminals {
        let station = counts.len();
        counts.push(terminal.ids.len() - 1);
        for ab in terminal.ids.windows(2) {
            rails.insert(pair(ab[0], ab[1]), station);
        }
    }
    let mut ancestry = Vec::new();
    loop {
        let mut marked = BTreeSet::new();
        for &f in &out.patch.faces {
            let p = f.map(|v| out.patch.point(g, v));
            let error = sag(p, s);
            if !error.is_finite() {
                return Err(unsolved("undefined spherical sag"));
            }
            if error <= limit && opt.max_edge_mm.is_none() {
                continue;
            }
            let long = longest(&out.patch, g, f);
            let [u, v] = long;
            if error > limit
                || opt
                    .max_edge_mm
                    .is_some_and(|max| out.patch.point(g, u).distance(out.patch.point(g, v)) > max)
            {
                if p.iter()
                    .any(|&x| (x.distance(s.center) - s.radius).abs() > limit)
                {
                    return Err(Error::new(
                        "fillet_precision_exceeded",
                        "locked spherical boundary exceeds chord tolerance",
                    )
                    .details(json!({"vertices":f,"error_mm":error,"allowed_mm":limit})));
                }
                marked.insert(long);
            }
        }
        if marked.is_empty() {
            out.parents = ancestry;
            return Ok(());
        }
        if ancestry.is_empty() {
            ancestry = (0..out.patch.faces.len()).collect();
        }
        if out.patch.added.len() + marked.len() > 1_000_000
            || out.splits.len() + marked.len() > max.saturating_mul(max).saturating_mul(d.ids.len())
        {
            return Err(Error::new(
                "fillet_budget_exceeded",
                "spherical subdivision exceeds sample budget",
            ));
        }
        let mut mid = BTreeMap::new();
        for [a, b] in marked {
            let x = out.patch.point(g, a);
            let y = out.patch.point(g, b);
            let p = s.center + unit(x.lerp(y, MID) - s.center, a)? * s.radius;
            if p == x || p == y {
                return Err(Error::new(
                    "fillet_precision_exceeded",
                    "spherical split smaller than coordinate precision",
                ));
            }
            let v = first + out.patch.added.len();
            if let Some(i) = rails.remove(&[a, b]) {
                counts[i] += 1;
                if counts[i] > max {
                    return Err(Error::new("fillet_budget_exceeded","adaptive corner rim exceeds max_segments").details(json!({"edge":[a,b],"terminal":i,"required_segments_at_least":counts[i],"max_segments":max})));
                }
                rails.insert(pair(a, v), i);
                rails.insert(pair(b, v), i);
            }
            out.patch.added.push((p, [a, b, a], [MID, MID, ZERO]));
            out.splits.push([a, b, v]);
            mid.insert([a, b], v);
        }
        let mut faces = Vec::with_capacity(out.patch.faces.len() + 2 * mid.len());
        let mut owners = Vec::with_capacity(faces.capacity());
        for (&f, &parent) in out.patch.faces.iter().zip(&ancestry) {
            super::adaptive::children(f, &mid, &mut faces, |v| out.patch.point(g, v));
            owners.resize(faces.len(), parent);
        }
        out.patch.faces = faces;
        ancestry = owners;
    }
}
