//! Compare geometric (not attribute-row) boundaries. Test only exposed edges
//! for hanging vertices, using a sorted range on their dominant coordinate.
use super::*;

type Edge = (V3, V3);
fn boundary(g: &Geometry) -> Result<BTreeSet<Edge>> {
    let mut edges_seen = BTreeMap::<_, (usize, usize)>::new();
    for (id, &f) in g.faces.iter().enumerate() {
        for (i, j) in edges(f) {
            let (a, b) = (g.points[i], g.points[j]);
            let key = if a < b { (a, b) } else { (b, a) };
            let entry = edges_seen.entry(key).or_default();
            if a < b {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
            if entry.0 > 1 || entry.1 > 1 {
                return Err(Error::new(
                    "fillet_topology_invalid",
                    "nonmanifold or equally directed geometric edge",
                )
                .details(json!({"face":id,"edge":[i,j]})));
            }
        }
    }
    Ok(edges_seen
        .into_iter()
        .filter_map(|(e, (a, b))| (a + b == 1).then_some(e))
        .collect())
}
fn interior(a: V3, b: V3, p: V3) -> bool {
    if p == a || p == b || p.min(a.min(b)) != a.min(b) || p.max(a.max(b)) != a.max(b) {
        return false;
    }
    [(0, 1), (1, 2), (2, 0)].into_iter().all(|(i, j)| {
        let uv = |v: V3| V2::new(v[i], v[j]);
        determinant(uv(a), uv(b), uv(p)) == bnum::types::I1024::default()
    })
}
fn hanging(rim: &BTreeSet<Edge>) -> Option<(V3, V3, V3)> {
    let mut points: [Vec<V3>; 3] = std::array::from_fn(|_| vec![]);
    for (k, sorted) in points.iter_mut().enumerate() {
        sorted.extend(rim.iter().flat_map(|&(a, b)| [a, b]));
        sorted.sort_unstable_by_key(|v| (v[k], *v));
        sorted.dedup();
    }
    for &(a, b) in rim {
        let d = (a - b).abs();
        let k = if d.x >= d.y && d.x >= d.z {
            0
        } else if d.y >= d.z {
            1
        } else {
            2
        };
        let sorted = &points[k];
        let start = sorted.partition_point(|v| v[k] <= a[k].min(b[k]));
        for &p in sorted[start..].iter().take_while(|v| v[k] < a[k].max(b[k])) {
            if interior(a, b, p) {
                return Some((a, b, p));
            }
        }
    }
    None
}
fn loops(rim: &BTreeSet<Edge>) -> usize {
    let mut links = BTreeMap::<V3, Vec<V3>>::new();
    for &(a, b) in rim {
        links.entry(a).or_default().push(b);
        links.entry(b).or_default().push(a);
    }
    let mut n = 0;
    while let Some((&start, _)) = links.first_key_value() {
        n += 1;
        let mut stack = vec![start];
        while let Some(v) = stack.pop() {
            if let Some(neighbors) = links.remove(&v) {
                stack.extend(neighbors);
            }
        }
    }
    n
}
pub(super) fn check(before: &Geometry, after: &Geometry) -> Result<()> {
    let next = boundary(after)?;
    if next.is_empty() {
        return Ok(());
    }
    if let Some((a, b, p)) = hanging(&next) {
        return Err(
            Error::new("fillet_topology_invalid", "hanging boundary vertex")
                .details(json!({"edge_mm":[a,b],"point_mm":p})),
        );
    }
    // The old patch may itself be nonmanifold. Its odd-incidence edges
    // still bound the oriented chain after cancelling interior pairs.
    let mut prior = BTreeSet::new();
    for &f in &before.faces {
        for (i, j) in edges(f) {
            let (a, b) = (before.points[i], before.points[j]);
            let e = if a < b { (a, b) } else { (b, a) };
            if !prior.insert(e) {
                prior.remove(&e);
            }
        }
    }
    let (old, new) = (loops(&prior), loops(&next));
    if new > old {
        return Err(
            Error::new("fillet_topology_invalid", "new geometric opening")
                .details(json!({"before_components":old,"after_components":new})),
        );
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn fillet_hanging_boundary_is_not_an_attribute_seam() {
    let a = V3::ZERO;
    let b = V3::new(ONE, TWO, num(3));
    let p = b * MID;
    assert_eq!(
        hanging(&BTreeSet::from([(a, b), (p, V3::X)])),
        Some((a, b, p))
    );
    assert!(hanging(&BTreeSet::from([(a, p), (p, b)])).is_none());
}
