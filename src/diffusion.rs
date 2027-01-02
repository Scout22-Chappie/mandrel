//! Screen-independent surface diffusion of key irradiance on the posed mesh.
//! Solve (M + r² L) u = M E for each wavelength band. Lumped mass is
//! in mm². The cotangent stiffness matrix acts on shared vertices across
//! charts, never on unrelated parts or neighboring pixels.
use crate::fixed::*;
use crate::{
    error::{Error, Result},
    scene::Part,
};

struct Edge(usize, usize, Q);
fn solve(mass: &[Q], edges: &[Edge], light: &[Q], radius: Q) -> Result<Vec<Q>> {
    let scale = radius * radius;
    let mut diag = mass.to_vec();
    for &Edge(i, j, c) in edges {
        diag[i] += c * scale;
        diag[j] += c * scale;
    }
    let apply = |x: &[Q], out: &mut [Q]| {
        for i in 0..out.len() {
            out[i] = x[i] * mass[i]
        }
        for &Edge(i, j, c) in edges {
            let q = (x[i] - x[j]) * c * scale;
            out[i] += q;
            out[j] -= q;
        }
    };
    let n = mass.len();
    let mut x = light.to_vec();
    let mut ap = vec![ZERO; n];
    apply(&x, &mut ap);
    let mut r: Vec<_> = (0..n).map(|i| mass[i] * light[i] - ap[i]).collect();
    let mut p: Vec<_> = (0..n).map(|i| r[i] / diag[i]).collect();
    let dot = |x: &[Q], y: &[Q]| x.iter().zip(y).map(|(&a, &b)| a * b).sum::<Q>();
    let mut norm = dot(&r, &p);
    let tol = norm * (q(1) / q(10000000000u128));
    for _ in 0..512 {
        if !norm.is_finite() || norm < ZERO {
            return Err(Error::new(
                "diffusion_failed",
                format!("invalid residual at radius {radius}"),
            ));
        }
        if norm <= tol {
            return Ok(x);
        }
        apply(&p, &mut ap);
        let alpha = norm / dot(&p, &ap);
        let mut next = ZERO;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
            next += r[i] * r[i] / diag[i];
        }
        for i in 0..n {
            p[i] = r[i] / diag[i] + next / norm * p[i]
        }
        norm = next;
    }
    Err(Error::new(
        "diffusion_failed",
        format!("radius {radius} mm, residual {norm}, tolerance {tol}"),
    ))
}

pub fn transport(part: &Part, radii: [Q; 3]) -> Result<Vec<[Q; 3]>> {
    let pos: Vec<_> = part.positions().map(|p| p * q(1000)).collect();
    let n = pos.len();
    let mut mass = vec![ZERO; n];
    let mut normal = vec![V3::ZERO; n];
    let mut edges = Vec::with_capacity(3 * part.mesh.triangles.len());
    for t in &part.mesh.triangles {
        let mut face = t.indices.map(|k| k as usize);
        let [a, b, c] = face.map(|i| pos[i]);
        let cross = (b - a).cross(c - a) * part.parity;
        let area = cross.length();
        for _ in 0..3 {
            let [i, j, k] = face;
            let cot = (pos[j] - pos[i]).dot(pos[k] - pos[i]) / area;
            edges.push(Edge(j, k, MID * cot));
            normal[i] += cross;
            mass[i] += area / q(6);
            face.rotate_left(1)
        }
    }
    let sun = V3::new(-(q(46) / q(100)), q(84) / q(100), q(62) / q(100)).normalize();
    let light: Vec<_> = normal
        .iter()
        .map(|n| n.normalize().dot(sun).max(ZERO))
        .collect();
    let mut result = vec![[ZERO; 3]; n];
    for (channel, r) in radii.into_iter().enumerate() {
        let band = solve(&mass, &edges, &light, r).map_err(|e| e.part(&part.id))?;
        for (c, x) in result.iter_mut().zip(band) {
            c[channel] = x
        }
    }
    Ok(result)
}
#[test]
fn heat_conserves_flux_across_a_fold() {
    let edges = [Edge(0, 1, ONE), Edge(1, 2, MID)];
    let mass = [ONE, TWO, q(3)];
    let red = solve(&mass, &edges, &[ONE, ZERO, ZERO], q(18) / q(10)).unwrap();
    let blue = solve(&mass, &edges, &[ONE, ZERO, ZERO], q(35) / q(100)).unwrap();
    assert!(red[0] < blue[0] && red[2] > blue[2] && blue[2] > ZERO);
    assert!((red[0] + TWO * red[1] + q(3) * red[2] - ONE).abs() < (q(1) / q(10000000000u128)));
    assert_eq!(
        solve(&mass, &edges, &[q(4) / q(10); 3], ONE).unwrap(),
        vec![q(4) / q(10); 3]
    );
}
