use crate::fixed::*;
use crate::{
    cli::Options,
    error::{Error, Result},
    scene::{Part, Scene},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn bad(s: &str) -> Error {
    Error::new("invalid_query", s)
}
fn curvature(p: &Part, face: usize, b: [Q; 3]) -> Q {
    let ids = p.mesh.triangles[face].indices;
    let mut sum = [V3::ZERO; 3];
    let mut area = [ZERO; 3];
    for t in &p.mesh.triangles {
        for (j, &v) in ids.iter().enumerate() {
            if let Some(k) = t.indices.iter().position(|&i| i == v) {
                let mut f = t.indices;
                f.rotate_left(k);
                let [o, a, c] = f.map(|i| world(p, i as usize));
                let cross = (a - o).cross(c - o).length();
                area[j] += cross / q(6);
                sum[j] += ((a - o) * (o - c).dot(a - c) + (c - o) * (o - a).dot(c - a)) / cross;
            }
        }
    }
    (0..3)
        .map(|k| b[k] * sum[k].length() / (q(4) * area[k]))
        .sum()
}
fn rays(s: &Scene, rays: &[(V3, V3, Q)], only: &[String]) -> Result<Vec<Value>> {
    let mut hits = vec![None; rays.len()];
    for id in only {
        part(s, id)?;
    }
    for (i, p) in s.parts.iter().enumerate() {
        if !only.is_empty() && !only.contains(&p.id) {
            continue;
        }
        let tree = crate::contact::query_tree(p);
        for (slot, &(o, d, far)) in hits.iter_mut().zip(rays) {
            tree.layers(o, d, |j, mut b| {
                if p.parity < ZERO {
                    b.swap(1, 2)
                }
                let t = &p.mesh.triangles[j];
                let pos = t.indices.map(|v| world(p, v as usize));
                let point = (0..3).map(|k| pos[k] * b[k]).sum::<V3>();
                let dist = (point - o).dot(d);
                if dist <= far
                    && slot
                        .as_ref()
                        .is_none_or(|&(x, a, c, _, _)| (dist, i, j) < (x, a, c))
                {
                    *slot = Some((dist, i, j, b, point));
                }
            });
        }
    }
    Ok(hits.into_iter().map(|hit|{
        let Some((dist,i,j,b,point))=hit else{return json!({"status":"miss"})};
        let p=&s.parts[i];let t=&p.mesh.triangles[j];
        let nearest=t.indices.into_iter().min_by(|&a,&c|{
            let d=|v:u32|world(p,v as usize).distance_squared(point);
            d(a).cmp(&d(c))
        }).unwrap();
        let normal=(p.normal_matrix*(0..3).map(|k|t.normals[k]*b[k]).sum::<V3>()).normalize();
        let uv=(0..3).map(|k|s.uv.parts[i][j].uv[k]*b[k]).sum::<V2>();
        json!({"status":"hit","part_id":p.id,"distance":dist,"triangle_index":j,"vertices":t.indices,"tag":s.uv.parts[i][j].island,"nearest_vertex":nearest,"barycentric":b,"world_pos":point,"local_pos":(0..3).map(|k|p.mesh.positions[t.indices[k]as usize]*b[k]).sum::<V3>(),"world_normal":normal,"uv":uv,"mean_curvature":curvature(p,j,b)})
    }).collect())
}
pub fn pixels(s: &Scene, opts: &Options, points: Vec<[u32; 2]>) -> Result<Value> {
    if points.is_empty()
        || opts.clip.is_some()
        || opts.motion.is_some()
        || opts.focus.morph.is_some()
        || opts.through_glass
    {
        return Err(bad("expected points on an unclipped still"));
    }
    let (_, _, cams) = crate::camera::layout(s, opts)?;
    let mut batch = vec![];
    for [x, y] in points {
        let cam = cams
            .iter()
            .find(|c| {
                let [i, j, w, h] = c.tile;
                x >= i && y >= j && x < i + w && y < j + h
            })
            .ok_or_else(|| bad("pixel outside view"))?;
        let [i, j, w, h] = cam.tile;

        let at = |z| {
            cam.view_projection.unproject(V3::new(
                (TWO * q(x - i) + ONE) / q(w) - ONE,
                ONE - (TWO * q(y - j) + ONE) / q(h),
                z,
            ))
        };
        let o = at(ZERO)?;
        let d = at(ONE)? - o;
        batch.push((o, d.normalize(), d.length()))
    }
    Ok(json!({"hits":rays(s,&batch,&opts.only)?}))
}
fn part<'a>(s: &'a Scene, id: &str) -> Result<&'a Part> {
    s.parts
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| Error::new("missing_part", id))
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    Ray {
        origin: V3,
        direction: V3,
        part_id: Option<String>,
    },
    Closest {
        a: String,
        b: String,
    },
    Select {
        part_id: String,
        select: Box<crate::edit::Select>,
    },
    Section {
        part_id: String,
        plane: [Q; 4],
    },
}
pub fn query(s: &Scene, q: Query) -> Result<Value> {
    Ok(match q {
        Query::Ray {
            origin,
            direction,
            part_id,
        } => rays(
            s,
            &[(
                origin,
                direction
                    .try_normalize()
                    .ok_or_else(|| bad("zero ray direction"))?,
                Q::MAX,
            )],
            &part_id.into_iter().collect::<Vec<_>>(),
        )?
        .remove(0),
        Query::Closest { a, b } => crate::contact::closest_pair(part(s, &a)?, part(s, &b)?),
        Query::Select { part_id, select } => {
            let p = part(s, &part_id)?;
            let faces = select.faces(&p.mesh, p.world, |i| s.uv.parts[p.owner][i].island)?;
            let mut edges = BTreeSet::new();
            let mut opposite = BTreeMap::new();
            let mut vertices = BTreeSet::new();
            for &i in &faces {
                let mut v = p.mesh.triangles[i].indices;
                for _ in 0..3 {
                    vertices.insert(v[0]);
                    opposite.insert((v[0], v[1]), v[2]);
                    edges.insert([v[0].min(v[1]), v[0].max(v[1])]);
                    v.rotate_left(1)
                }
            }
            // Rotate through the selected fan until the next exposed
            // half-edge. Two islands touching at a vertex stay separate.
            let mut rim: BTreeSet<_> = opposite
                .keys()
                .copied()
                .filter(|&(a, b)| !opposite.contains_key(&(b, a)))
                .collect();
            let mut loops = vec![];
            while let Some(&start) = rim.first() {
                let (mut a, mut b) = start;
                let mut ring = vec![];
                loop {
                    let removed = rim.remove(&(a, b));
                    debug_assert!(removed);
                    ring.push(a);
                    let mut c = opposite[&(a, b)];
                    while let Some(&d) = opposite.get(&(c, b)) {
                        c = d
                    }
                    (a, b) = (b, c);
                    if (a, b) == start {
                        break;
                    }
                }
                loops.push(ring)
            }
            json!({"faces":faces,"vertices":vertices,"edges":edges,"loops":loops})
        }
        Query::Section { part_id, plane } => {
            let [x, y, z, d] = plane;
            let section = crate::section::cut(
                part(s, &part_id)?,
                crate::section::Plane::parse(&format!("{x},{y},{z},{d}"))?,
            )?;
            json!({"loops":section.loops,"segments":section.segments,"area":section.area,"perimeter":section.perimeter})
        }
    })
}

fn world(p: &Part, i: usize) -> V3 {
    p.world.transform_point3(p.mesh.positions[i])
}
