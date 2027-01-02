//! A station is an affine combination on one indexed triangle. A path may
//! cross primitive or attribute seams without identifying their vertex slots.
use super::*;
use crate::fixed::{Affine, ONE, Q, V3, ZERO, q};
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Input {
    Vertex {
        key: Key,
        vertex: usize,
    },
    Edge {
        key: Key,
        edge: [usize; 2],
        t: Q,
    },
    Face {
        key: Key,
        face: usize,
        barycentric: V3,
    },
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Station {
    pub(super) key: Key,
    pub(super) vertices: [usize; 3],
    #[serde(with = "super::numeric::vector")]
    pub(super) weights: V3,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Chain {
    pub sites: Vec<Station>,
    pub transfer_mm: Q,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    model: String,
    chains: BTreeMap<String, Chain>,
}
fn invalid(s: impl Into<String>) -> Error {
    Error::new("binding_invalid", s)
}
fn eval(g: &Geometry, f: [usize; 3], w: V3) -> V3 {
    let [a, b, c] = f.map(|i| g.points[i]);
    a * w.x + b * w.y + c * w.z
}
fn check(w: V3) -> Result<()> {
    if !w.is_finite()
        || w.min_element() < ZERO
        || w.max_element() > ONE
        || (w.element_sum() - ONE).abs() > (q(1) / q(1000000000000u128))
    {
        return Err(invalid(
            "expected nonnegative barycentric coordinates summing to one",
        ));
    }
    Ok(())
}
impl Input {
    fn resolve(self, rev: &Revision) -> Result<Station> {
        let key = match self {
            Self::Vertex { key, .. } | Self::Edge { key, .. } | Self::Face { key, .. } => key,
        };
        let g = rev.src()?.geometry(key, &rev.changes)?;
        let (vertices, weights) = match self {
            Self::Vertex { vertex, .. } => {
                let f = *g
                    .faces
                    .iter()
                    .find(|f| f.contains(&vertex))
                    .ok_or_else(|| invalid("unknown station vertex"))?;
                (
                    f,
                    V3::from_array(f.map(|i| if i == vertex { ONE } else { ZERO })),
                )
            }
            Self::Edge {
                edge: [a, b], t, ..
            } => {
                if a == b || !(ZERO..=ONE).contains(&t) {
                    return Err(invalid("edge needs distinct endpoints and t in [0,1]"));
                }
                let f = *g
                    .faces
                    .iter()
                    .find(|f| f.contains(&a) && f.contains(&b))
                    .ok_or_else(|| invalid("missing edge"))?;
                (
                    f,
                    V3::from_array(f.map(|i| {
                        if i == a {
                            ONE - t
                        } else if i == b {
                            t
                        } else {
                            ZERO
                        }
                    })),
                )
            }
            Self::Face {
                face, barycentric, ..
            } => (
                *g.faces
                    .get(face)
                    .ok_or_else(|| invalid("unknown station face"))?,
                barycentric,
            ),
        };
        check(weights)?;
        Ok(Station {
            key,
            vertices,
            weights,
        })
    }
}
fn validate_len(chain: &Chain) -> Result<()> {
    if chain.sites.is_empty() || chain.transfer_mm < ZERO {
        return Err(invalid(
            "nonempty stations and nonnegative transfer_mm required",
        ));
    }
    Ok(())
}
impl Revision {
    fn site_check(&self, chain: &Chain) -> Result<()> {
        validate_len(chain)?;
        for s in &chain.sites {
            check(s.weights)?;
            let g = self.src()?.geometry(s.key, &self.changes)?;
            if !g.faces.contains(&s.vertices) {
                return Err(invalid("surface station face missing"));
            }
        }
        Ok(())
    }
    pub(super) fn path_report(&self, id: &str, pose: Option<&glb::Pose>) -> Result<Value> {
        let chain = self
            .paths
            .get(id)
            .ok_or_else(|| invalid(format!("missing path {id}")))?;
        let src = self.src()?;
        let mut geometries = BTreeMap::new();
        let mut xyz = vec![];
        for site in &chain.sites {
            let key = site.key;
            if let std::collections::btree_map::Entry::Vacant(e) = geometries.entry(key) {
                let pair = if let Some(at) = pose {
                    (at.evaluate(src, &self.changes, key)?, Affine::IDENTITY)
                } else {
                    (src.geometry(key, &self.changes)?, src.world(key.node)?)
                };
                e.insert(pair);
            }
            let (g, world) = &geometries[&key];
            if !g.faces.contains(&site.vertices) {
                return Err(invalid("stale path topology"));
            }
            xyz.push(world.transform_point3(eval(g, site.vertices, site.weights)));
        }
        let length = xyz.windows(2).map(|v| v[0].distance(v[1])).sum::<Q>();
        let projected = self
            .view
            .camera
            .as_ref()
            .map(|camera| {
                let p = camera.projection()?;
                xyz.iter()
                    .map(|&v| Ok(p.project(v)?.0))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        Ok(
            json!({"id":id,"pose":pose,"world_mm":xyz,"length_mm":length,"points_px":projected,"sites":chain.sites}),
        )
    }
    pub(super) fn path_document(&self) -> Result<Value> {
        let (bytes, layout) = self.src()?.encode(&self.changes)?;
        let mut chains = self.paths.clone();
        for row in layout["layouts"].as_array().into_iter().flatten() {
            let key: Key = serde_json::from_value(row["key"].clone()).map_err(bad)?;
            for s in chains
                .values_mut()
                .flat_map(|c| &mut c.sites)
                .filter(|s| s.key == key)
            {
                for i in &mut s.vertices {
                    if let Some(n) = row["vertex_remap"].get(i.to_string()) {
                        *i = n.as_u64().unwrap() as usize;
                    }
                }
            }
        }
        Ok(json!({"model":artifact::hash(&bytes),"chains":chains}))
    }
}
impl Session {
    pub(super) fn path_bind(
        &mut self,
        id: String,
        sites: Vec<Input>,
        transfer_mm: Q,
    ) -> Result<Value> {
        redline::id(&id)?;
        if self.current.paths.contains_key(&id) {
            return Err(invalid("duplicate path ID"));
        }
        let chain = Chain {
            sites: sites
                .into_iter()
                .map(|s| s.resolve(&self.current))
                .collect::<Result<Vec<_>>>()?,
            transfer_mm,
        };
        validate_len(&chain)?;
        self.revise().paths.insert(id.clone(), chain);
        self.current.path_report(&id, None)
    }
    pub(super) fn path_load(&mut self, path: &Path) -> Result<Value> {
        let doc: Document =
            serde_json::from_value(strict_json(&crate::script::read(path)?)?).map_err(bad)?;
        let rev = &self.current;
        if !rev.paths.is_empty()
            || !rev.changes.is_empty()
            || doc.model != artifact::hash(&rev.src()?.bytes)
        {
            return Err(invalid("load paths into a fresh matching MGB"));
        }
        for (id, c) in &doc.chains {
            redline::id(id)?;
            rev.site_check(c)?;
        }
        let out = json!({"paths":doc.chains.keys().collect::<Vec<_>>(),"model":doc.model});
        self.revise().paths = doc.chains;
        Ok(out)
    }
    pub(super) fn remap_paths(&mut self, old: &Revision) -> Result<Vec<Value>> {
        let mut paths = self.current.paths.clone();
        let mut changes = vec![];
        for (name, chain) in &mut paths {
            for (index, s) in chain.sites.iter_mut().enumerate() {
                let src = self.current.src()?;
                let key = s.key;
                let new = src.geometry(key, &self.current.changes)?;
                if new.faces.contains(&s.vertices) {
                    continue;
                }
                let before = old.src()?.geometry(key, &old.changes)?;
                let world = src.world(key.node)?;
                let p = old
                    .src()?
                    .world(key.node)?
                    .transform_point3(eval(&before, s.vertices, s.weights));
                let mut candidates = vec![];
                for &f in &new.faces {
                    // An adjacent but unrelated seam must not steal the anchor.
                    if !f.iter().any(|i| s.vertices.contains(i)) {
                        continue;
                    }
                    let [a, b, c] = f.map(|i| world.transform_point3(new.points[i]));
                    let u = b - a;
                    let v = c - a;
                    let n = u.cross(v);
                    let den = n.length_squared();
                    if den == ZERO {
                        return Err(invalid("degenerate transfer face"));
                    }
                    let y = (p - a).cross(v).dot(n) / den;
                    let z = u.cross(p - a).dot(n) / den;
                    let interior = V3::new(ONE - y - z, y, z);
                    // Projection just outside a face (including FLOAT edge
                    // splits) minimizes distance on one of its three edges.
                    let w = if interior.min_element() >= ZERO {
                        interior
                    } else {
                        let vertices = [a, b, c];
                        let mut nearest = (Q::MAX, V3::ZERO);
                        for i in 0..3 {
                            let j = (i + 1) % 3;
                            let edge = vertices[j] - vertices[i];
                            let t = ((p - vertices[i]).dot(edge) / edge.length_squared())
                                .clamp(ZERO, ONE);
                            let d = p.distance_squared(vertices[i] + t * edge);
                            if d < nearest.0 {
                                let mut w = V3::ZERO;
                                w[i] = ONE - t;
                                w[j] = t;
                                nearest = (d, w);
                            }
                        }
                        nearest.1
                    };
                    let q = world.transform_point3(eval(&new, f, w));
                    let distance = q.distance(p);
                    if distance <= chain.transfer_mm {
                        candidates.push((distance, f, w));
                    }
                }
                candidates.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                let Some(&(distance, f, w)) = candidates.first() else {
                    return Err(invalid(format!("lost station {index}"))
                        .part(name)
                        .details(json!({"key":key,"limit_mm":chain.transfer_mm})));
                };
                let support = |face: [usize; 3], weights: V3| {
                    face.into_iter()
                        .zip(weights.to_array())
                        .filter_map(|(i, v)| (v > (q(1) / q(1000000000000u128))).then_some(i))
                        .collect::<BTreeSet<_>>()
                };
                if candidates
                    .iter()
                    .skip(1)
                    .any(|&(d, g, x)| d == distance && support(f, w) != support(g, x))
                {
                    return Err(invalid(format!("ambiguous station {index}")).part(name));
                }
                changes.push(json!({"path":name,"index":index,"before":s,"after":{"vertices":f,"weights":w},"distance_mm":distance}));
                s.vertices = f;
                s.weights = w;
            }
        }
        if !changes.is_empty() {
            Arc::make_mut(&mut self.current).paths = paths;
        }
        Ok(changes)
    }
}
