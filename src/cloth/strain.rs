//! F = [x1-x0, x2-x0] [u1-u0, u2-u0]^-1 in the original yarn frame.
use super::*;

pub(super) struct Yarn {
    ids: [usize; 3],
    grad: [Q; 3],
    target: Q,
}
fn gradients([p, q, r]: [U; 3]) -> [[Q; 3]; 2] {
    let (u, v) = (q - p, r - p);
    let det = u.perp_dot(v);
    [
        [(u.y - v.y) / det, v.y / det, -u.y / det],
        [(v.x - u.x) / det, -v.x / det, u.x / det],
    ]
}
pub(super) fn constraints(cells: &[Cell]) -> Vec<Yarn> {
    cells
        .iter()
        .flat_map(|c| {
            gradients(c.uv).map(|g| {
                let t = g.into_iter().map(Q::abs).fold(ZERO, Q::max).recip();
                Yarn {
                    ids: c.ids,
                    grad: g.map(|k| k * t),
                    target: if c.elastic {
                        (num(112) / num(100)) * t
                    } else {
                        t
                    },
                }
            })
        })
        .collect()
}
impl Yarn {
    // Tension only. Negative strain is free to wrinkle under the elastic
    // and bending energies. This is the inextensible second phase.
    #[inline]
    pub(super) fn project(&self, x: &mut [V], w: &[Q], bound: Q) -> Q {
        let [a, b, c] = self.ids;
        let [i, j, k] = self.grad;
        let d = (x[b] - x[a]) * j + (x[c] - x[a]) * k;
        let max = bound * self.target;
        if d.length_squared() <= max * max {
            return ZERO;
        }
        let length = d.length();
        let inv = i * i * w[a] + j * j * w[b] + k * k * w[c];
        if inv > ZERO {
            let dz = d * ((max / length - ONE) * (num(128) / num(100)) / inv);
            x[a] += w[a] * i * dz;
            x[b] += w[b] * j * dz;
            x[c] += w[c] * k * dz;
        }
        length / self.target - ONE
    }
}

fn dist(mut v: Vec<Q>) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_unstable_by(Q::cmp);
    let at = |q: Q| v[(q * num(v.len())).ceil().int() as usize - 1];
    json!({"samples":v.len(),"p50":at(MID),"p95":at(num(95)/num(100)),"p99":at(num(99)/num(100)),"peak":v.last()})
}
/// Measure the final mesh after shell rounding and storage conversion.
/// Both sides have independent UV charts but share the same midsurface.
pub(crate) fn audit(p: &Part, f: &FabricData) -> Result<(Q, Value)> {
    let mut main = vec![];
    let mut elastic = vec![];
    let mut all = vec![];
    let mut peak = ZERO;
    let mut worst = Value::Null;
    let mut axis = [vec![], vec![]];
    for (k, &panel) in f.face_panels.iter().enumerate() {
        let [a, b, c] = p.mesh.triangles[k * 2].indices.map(|i| {
            let i = i as usize;
            (p.mesh.positions[i] + p.mesh.positions[i + f.count]) * MID
        });
        let paper = f.yarn[k * 2].map(U::from);
        for (j, [_, u, v]) in gradients(paper).into_iter().enumerate() {
            let ratio = ((b - a) * u + (c - a) * v).length();
            if !ratio.is_finite() {
                return Err(bad("undefined yarn stretch").part(&p.id));
            }
            let e = (ratio - ONE).max(ZERO);
            all.push(e);
            if f.stretchable[panel as usize] {
                elastic.push(e);
                continue;
            }
            axis[j].push(e);
            main.push(e);
            if e > peak {
                peak = e;
                worst = json!({"triangle":k*2,"panel":f.report["panels"][panel as usize],"axis":(["weft","warp"][j]),"position_mm":(a+b+c)*(num(1000)/num(3))});
            }
        }
    }
    let [weft, warp] = axis;
    let result = json!({"all":dist(all),"main":dist(main),"elastic":dist(elastic),"warp":dist(warp),"weft":dist(weft),"worst":worst,"limit":ONE/num(10)});
    Ok((peak, result))
}
