//! Selections live in one source primitive and one element domain. Boolean
//! operators run before conversion to an editable vertex region.
use super::*;
use crate::fit::Projection;
use crate::material::{extend_fingerprint, fingerprint};
use selection::Coverage;
use std::cell::OnceCell;

pub(super) const OPS: &[&str] = &[
    "selector_frame",
    "selector_query",
    "selector_apply",
    "selector_list",
];
const PAGE: usize = 256;
const MAX_PAGE: usize = 4096;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    #[serde(rename = "selector_frame")]
    Frame {
        camera: Option<Value>,
        size: Option<[usize; 2]>,
    },
    #[serde(rename = "selector_query")]
    Query {
        key: Option<Key>,
        domain: Option<Domain>,
        #[serde(default, deserialize_with = "expression")]
        expr: Option<Box<Expr>>,
        selection_ref: Option<String>,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    #[serde(rename = "selector_apply")]
    Apply {
        key: Option<Key>,
        domain: Option<Domain>,
        #[serde(default, deserialize_with = "expression")]
        expr: Option<Box<Expr>>,
        selection_ref: Option<String>,
        save_as: Option<String>,
        #[serde(default)]
        fixed: Vec<usize>,
        #[serde(default)]
        lock_boundary: bool,
        limit: Option<usize>,
    },
    #[serde(rename = "selector_list")]
    List {
        selection_ref: Option<String>,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
}

fn expression<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Box<Expr>>, D::Error> {
    use serde::de::Error;
    // Reject excessive nesting before recursively deserializing the enum.
    fn depth_ok(v: &Value, n: usize) -> bool {
        n <= 54
            && match v {
                Value::Object(o) => o.values().all(|x| depth_ok(x, n + 1)),
                Value::Array(a) => a.iter().all(|x| depth_ok(x, n + 1)),
                _ => true,
            }
    }
    let v = Value::deserialize(d)?;
    if !depth_ok(&v, 0) {
        return Err(D::Error::custom("selector expression too deep"));
    }
    serde_json::from_value(v)
        .map(Some)
        .map_err(D::Error::custom)
}

#[derive(Deserialize, Serialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Domain {
    #[default]
    Vertex,
    Edge,
    Face,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Expr {
    All {},
    Object {
        node: Option<usize>,
        name: Option<String>,
        ancestor: Option<usize>,
        tag: Option<String>,
        material: Option<usize>,
        material_name: Option<String>,
        base_color: Option<[Q; 4]>,
    },
    Region {
        name: Option<String>,
    },
    Saved {
        selection_ref: String,
    },
    Vertices {
        ids: Vec<usize>,
    },
    Faces {
        ids: Vec<usize>,
    },
    Edges {
        pairs: Vec<[usize; 2]>,
    },
    Loop {
        vertices: Vec<usize>,
    },
    Boundary {},
    NonManifold {},
    Isolated {},
    Bounds {
        min_mm: V3,
        max_mm: V3,
    },
    Distance {
        from_mm: V3,
        range_mm: [Q; 2],
    },
    NearObject {
        key: Key,
        range_mm: [Q; 2],
    },
    Normal {
        direction: V3,
        min_dot: Q,
    },
    Area {
        range_mm2: [Q; 2],
    },
    Length {
        range_mm: [Q; 2],
    },
    Curvature {
        range: [Q; 2],
    },
    Screen {
        frame: Box<Frame>,
        shape: Shape,
        #[serde(default)]
        visibility: Visibility,
    },
    Union {
        items: Vec<Self>,
    },
    Intersect {
        items: Vec<Self>,
    },
    Difference {
        base: Box<Self>,
        subtract: Box<Self>,
    },
    Invert {
        input: Box<Self>,
    },
    Filter {
        input: Box<Self>,
        by: Box<Self>,
    },
    Adjacent {
        input: Box<Self>,
    },
    Expand {
        input: Box<Self>,
        steps: usize,
    },
    Shrink {
        input: Box<Self>,
        steps: usize,
    },
    Connected {
        input: Box<Self>,
        within: Option<Box<Self>>,
    },
}

#[derive(Serialize)]
pub(super) struct Saved {
    key: Key,
    domain: Domain,
    expr: Box<Expr>,
    source: String,
    topology: Option<String>,
    locks: Locks,
}
#[derive(Default, Serialize)]
struct Locks {
    fixed: BTreeSet<usize>,
    boundary: bool,
    thickness: Vec<Thickness>,
}
impl Locks {
    fn inherit(&mut self, r: &Region) {
        self.fixed.extend(r.selected.difference(&r.free));
        self.add_thickness(&r.thickness);
    }
    fn add_thickness(&mut self, rules: &[Thickness]) {
        for rule in rules {
            if !self
                .thickness
                .iter()
                .any(|t| t.pair == rule.pair && t.range_mm == rule.range_mm)
            {
                self.thickness.push(rule.clone());
            }
        }
    }
}

// The mesh is transformed in-place. Adjacency and edge incidences are built
// only for operations which need them, not for a plain space or object query.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Element {
    Vertex(usize),
    Edge([usize; 2]),
    Face(usize),
}
use Element::{Edge, Face, Vertex};
type Set = BTreeSet<Element>;
fn pair(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}
fn sides(f: [usize; 3]) -> [[usize; 2]; 3] {
    edges(f).map(|(a, b)| pair(a, b))
}
struct Graph {
    incident: BTreeMap<[usize; 2], Vec<usize>>,
    links: Vec<Vec<usize>>,
}
struct Mesh {
    key: Key,
    g: Geometry,
    domain: Domain,
    graph: OnceCell<Graph>,
}
impl Mesh {
    fn new(rev: &Revision, key: Key, domain: Domain) -> Result<Self> {
        let src = rev.src()?;
        let mut g = src.geometry(key, &rev.changes)?;
        let world = src.world(key.node)?;
        for p in &mut g.points {
            *p = world.transform_point3(*p);
            if !p.is_finite() {
                return Err(bad("world coordinate overflow"));
            }
        }
        Ok(Self {
            key,
            g,
            domain,
            graph: OnceCell::new(),
        })
    }
    fn graph(&self) -> &Graph {
        self.graph.get_or_init(|| {
            let mut incident = BTreeMap::<_, Vec<_>>::new();
            for (i, &f) in self.g.faces.iter().enumerate() {
                for e in sides(f) {
                    incident.entry(e).or_default().push(i);
                }
            }
            let mut links = vec![vec![]; self.g.points.len()];
            for &[a, b] in incident.keys() {
                links[a].push(b);
                links[b].push(a);
            }
            Graph { incident, links }
        })
    }
    fn vertices(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.g.points.len()).filter(|i| !self.g.removed.contains(i))
    }
    fn indices(&self, set: &Set) -> BTreeSet<usize> {
        let mut ids = BTreeSet::new();
        for &e in set {
            match e {
                Vertex(i) => {
                    ids.insert(i);
                }
                Edge(p) => ids.extend(p),
                Face(i) => ids.extend(self.g.faces[i]),
            }
        }
        ids
    }
    fn elements(
        &self,
        domain: Domain,
        mut take: impl FnMut(Element) -> Result<bool>,
    ) -> Result<Set> {
        let mut set = Set::new();
        let mut test = |e| -> Result<()> {
            if take(e)? {
                set.insert(e);
            }
            Ok(())
        };
        match domain {
            Domain::Vertex => self.vertices().map(Vertex).try_for_each(&mut test)?,
            Domain::Edge => self
                .graph()
                .incident
                .keys()
                .copied()
                .map(Edge)
                .try_for_each(&mut test)?,
            Domain::Face => (0..self.g.faces.len()).map(Face).try_for_each(&mut test)?,
        }
        Ok(set)
    }
    fn all(&self) -> Result<Set> {
        self.elements(self.domain, |_| Ok(true))
    }
    // Incidence conversion is existential: e.g. an edge selector in face
    // domain returns the faces that use those edges, never unrelated chords.
    fn convert(&self, from: Domain, set: Set) -> Result<Set> {
        if from == self.domain || set.is_empty() {
            return Ok(set);
        }
        match (from, self.domain) {
            (_, Domain::Vertex) => Ok(self.indices(&set).into_iter().map(Vertex).collect()),
            (Domain::Vertex, _) => self.elements(self.domain, |e| {
                Ok(match e {
                    Edge(p) => p.iter().any(|&i| set.contains(&Vertex(i))),
                    Face(i) => self.g.faces[i].iter().any(|&v| set.contains(&Vertex(v))),
                    _ => unreachable!(),
                })
            }),
            (Domain::Face, Domain::Edge) => {
                let mut out = Set::new();
                for e in set {
                    if let Face(i) = e {
                        out.extend(sides(self.g.faces[i]).map(Edge));
                    }
                }
                Ok(out)
            }
            (Domain::Edge, Domain::Face) => {
                let mut out = Set::new();
                for e in set {
                    if let Edge(p) = e {
                        out.extend(self.graph().incident[&p].iter().copied().map(Face));
                    }
                }
                Ok(out)
            }
            _ => unreachable!(),
        }
    }
    fn neighbors(&self, e: Element, mut visit: impl FnMut(Element)) {
        let graph = self.graph();
        match e {
            Vertex(i) => graph.links[i].iter().copied().map(Vertex).for_each(visit),
            Edge(p) => {
                for i in p {
                    for &j in &graph.links[i] {
                        let x = Edge(pair(i, j));
                        if x != e {
                            visit(x);
                        }
                    }
                }
            }
            Face(i) => {
                for p in sides(self.g.faces[i]) {
                    for &j in &graph.incident[&p] {
                        if j != i {
                            visit(Face(j));
                        }
                    }
                }
            }
        }
    }
    fn grow(&self, mut set: Set, steps: usize, within: Option<&Set>) -> Set {
        if let Some(mask) = within {
            set.retain(|e| mask.contains(e));
        }
        let mut todo = std::collections::VecDeque::from_iter(set.iter().copied());
        for _ in 0..steps {
            if todo.is_empty() {
                break;
            }
            for _ in 0..todo.len() {
                let e = todo.pop_front().unwrap();
                self.neighbors(e, |x| {
                    if within.is_none_or(|m| m.contains(&x)) && set.insert(x) {
                        todo.push_back(x);
                    }
                });
            }
        }
        set
    }
    fn center(&self, e: Element) -> Result<V3> {
        let p = &self.g.points;
        let q = match e {
            Vertex(i) => p[i],
            Edge([a, b]) => p[a] * MID + p[b] * MID,
            Face(i) => {
                let [a, b, c] = self.g.faces[i];
                (p[a] + p[b] + p[c]) / num(3)
            }
        };
        if !q.is_finite() {
            return Err(bad("element center overflow"));
        }
        Ok(q)
    }
    fn face_normal(&self, i: usize) -> Result<V3> {
        normal(&self.g.points, self.g.faces[i])
            .try_normalize()
            .ok_or_else(|| bad(format!("undefined face normal {} on {:?}", i, self.key)))
    }
    fn topology(&self) -> String {
        let mut h = fingerprint(&[]);
        for i in [
            self.g.points.len(),
            self.g.removed.len(),
            self.g.faces.len(),
        ]
        .iter()
        .chain(&self.g.removed)
        .chain(self.g.faces.iter().flatten())
        {
            h = extend_fingerprint(h, &(*i as u64).to_le_bytes());
        }
        format!("{h:016x}")
    }
}

fn interval([a, b]: [Q; 2]) -> Result<std::ops::RangeInclusive<Q>> {
    if a < ZERO || b < a {
        return Err(bad("expected ascending nonnegative range"));
    }
    Ok(a..=b)
}
fn measured(x: Q) -> Result<Q> {
    if !x.is_finite() {
        return Err(bad("selector measurement overflow"));
    }
    Ok(x)
}
fn unique(ids: &[usize]) -> Result<()> {
    if ids.is_empty() || ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
        return Err(bad("expected distinct nonempty indices"));
    }
    Ok(())
}

// A source change can renumber nodes even if two instances have exactly the
// same topology. Never redirect an old key after replacement or compaction.
fn unresolved(key: Key, source: &glb::Source, reason: &str) -> Error {
    let candidates = source.doc["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, n)| n.get("mesh").is_some())
        .take(32)
        .map(|(i, n)| json!({"node":i,"name":n["name"]}))
        .collect::<Vec<_>>();
    Error::new("unresolved",reason).details(json!({"status":"unresolved","key":key,
        "candidates":candidates,"rebind":"query the current primitive and save an explicit replacement with a new save_as",
        "query":{"op":"selector_query","expr":{"kind":"all"}}}))
}
struct Scene<'a> {
    rev: &'a Revision,
    src: &'a glb::Source,
    hash: OnceCell<String>,
    surfaces: BTreeMap<Key, crate::contact::Solid>,
    screen: Option<Screen>,
}
impl<'a> Scene<'a> {
    fn new(rev: &'a Revision) -> Result<Self> {
        Ok(Self {
            rev,
            src: rev.src()?,
            hash: OnceCell::new(),
            surfaces: BTreeMap::new(),
            screen: None,
        })
    }
    fn source_hash(&self) -> &str {
        self.hash.get_or_init(|| artifact::hash(&self.src.bytes))
    }
    fn saved(&self, name: &str) -> Result<&'a Saved> {
        let s = self
            .rev
            .selectors
            .get(name)
            .ok_or_else(|| bad(format!("unknown selection_ref {name}")))?;
        if self.source_hash() != s.source {
            return Err(unresolved(s.key, self.src, "source binding changed"));
        }
        Ok(s)
    }
    fn keys(&self) -> Result<Vec<Key>> {
        // Material transparency is not an error for non-visibility operations.
        let doc = &self.src.doc;
        let mut keys = vec![];
        for (node, n) in doc["nodes"]
            .as_array()
            .ok_or_else(|| bad("missing nodes"))?
            .iter()
            .enumerate()
        {
            if let Some(id) = n.get("mesh") {
                let id = id.as_u64().ok_or_else(|| bad("invalid mesh"))? as usize;
                let p = doc["meshes"][id]["primitives"]
                    .as_array()
                    .ok_or_else(|| bad("missing primitives"))?;
                keys.extend((0..p.len()).map(|primitive| Key { node, primitive }));
            }
        }
        if keys.is_empty() {
            return Err(bad("no mesh primitives"));
        }
        Ok(keys)
    }
    fn surface(&mut self, key: Key) -> Result<&crate::contact::Solid> {
        if let std::collections::btree_map::Entry::Vacant(e) = self.surfaces.entry(key) {
            let mesh = Mesh::new(self.rev, key, Domain::Face)?;
            if mesh.g.faces.is_empty() {
                return Err(bad("near_object needs a nonempty target"));
            }
            for i in 0..mesh.g.faces.len() {
                mesh.face_normal(i)?;
            }
            e.insert(crate::contact::Solid::indexed(
                &mesh.g.points,
                mesh.g.faces.into_iter().enumerate(),
                ONE,
            ));
        }
        Ok(&self.surfaces[&key])
    }
}

struct Eval<'a> {
    mesh: &'a Mesh,
    locks: Locks,
    indexed: bool,
    explicit_key: bool,
    remaining: usize,
}
impl Eval<'_> {
    fn bind(&mut self, s: &Saved, scene: &Scene<'_>) -> Result<()> {
        if self.mesh.key != s.key || self.mesh.domain != s.domain {
            return Err(bad("selection_ref key/domain mismatch"));
        }
        if let Some(h) = &s.topology
            && *h != self.mesh.topology()
        {
            return Err(unresolved(
                s.key,
                scene.src,
                "indexed selector topology changed",
            ));
        }
        self.locks.fixed.extend(&s.locks.fixed);
        self.locks.boundary |= s.locks.boundary;
        self.locks.add_thickness(&s.locks.thickness);
        Ok(())
    }
    fn eval(&mut self, scene: &mut Scene<'_>, expr: &Expr, depth: usize) -> Result<Set> {
        if depth > 24 || self.remaining == 0 {
            return Err(bad("selector budget exceeded (24 levels, 256 expressions)"));
        }
        self.remaining -= 1;
        let m = self.mesh;
        let k = m.key;
        let g = &m.g;
        let src = scene.src;
        let doc = &src.doc;
        if matches!(
            expr,
            Expr::Vertices { .. } | Expr::Edges { .. } | Expr::Faces { .. } | Expr::Loop { .. }
        ) {
            if !self.explicit_key {
                return Err(bad("source indices require a key"));
            }
            self.indexed = true;
        }
        let mut child = |x: &Expr| self.eval(scene, x, depth + 1);
        match expr {
            Expr::All {} => m.all(),
            Expr::Object {
                node,
                name,
                ancestor,
                tag,
                material,
                material_name,
                base_color,
            } => {
                if node.is_none()
                    && name.is_none()
                    && ancestor.is_none()
                    && tag.is_none()
                    && material.is_none()
                    && material_name.is_none()
                    && base_color.is_none()
                {
                    return Err(bad("object needs at least one criterion"));
                }
                let n = &doc["nodes"][k.node];
                let mesh =
                    &doc["meshes"][n["mesh"].as_u64().ok_or_else(|| bad("invalid mesh"))? as usize];
                let prim = &mesh["primitives"][k.primitive];
                let id = prim
                    .get("material")
                    .map(|v| {
                        v.as_u64()
                            .map(|x| x as usize)
                            .ok_or_else(|| bad("invalid material"))
                    })
                    .transpose()?;
                let mat = id.map_or(&Value::Null, |i| &doc["materials"][i]);
                if id.is_some() && mat.is_null() {
                    return Err(bad("missing material"));
                }
                if node.is_some_and(|i| doc["nodes"][i].is_null())
                    || material.is_some_and(|i| doc["materials"][i].is_null())
                {
                    return Err(bad("unknown node or material"));
                }
                let mut ok = node.is_none_or(|i| i == k.node)
                    && name.as_deref().is_none_or(|s| n["name"] == s)
                    && material.is_none_or(|i| Some(i) == id)
                    && material_name.as_deref().is_none_or(|s| mat["name"] == s)
                    && tag.as_deref().is_none_or(|s| {
                        [n, mesh, prim, mat].iter().any(|x| {
                            x["extras"]["tags"]
                                .as_array()
                                .is_some_and(|a| a.iter().any(|v| v == s))
                        })
                    });
                if let Some(color) = base_color {
                    let actual: [Q; 4] = mat["pbrMetallicRoughness"]
                        .get("baseColorFactor")
                        .map(|v| serde_json::from_value(v.clone()).map_err(bad))
                        .transpose()?
                        .unwrap_or([ONE; 4]);
                    if actual
                        .iter()
                        .chain(color)
                        .any(|v| !(ZERO..=ONE).contains(v))
                    {
                        return Err(bad("base_color outside 0..1"));
                    }
                    ok &= actual == *color;
                }
                if let Some(root) = ancestor {
                    if doc["nodes"][*root].is_null() {
                        return Err(bad("unknown ancestor"));
                    }
                    let mut todo = vec![*root];
                    let mut seen = BTreeSet::new();
                    while let Some(i) = todo.pop() {
                        let node = &doc["nodes"][i];
                        if node.is_null() || !seen.insert(i) {
                            return Err(bad("invalid node hierarchy"));
                        }
                        if let Some(children) = node.get("children") {
                            for v in children.as_array().ok_or_else(|| bad("invalid children"))? {
                                todo.push(v.as_u64().ok_or_else(|| bad("invalid child"))? as usize);
                            }
                        }
                    }
                    ok &= seen.contains(&k.node);
                }
                if ok { m.all() } else { Ok(Set::new()) }
            }
            Expr::Region { name } => {
                let r = match name {
                    Some(n) => scene.rev.selections.get(n),
                    None => scene.rev.region.as_ref(),
                }
                .ok_or_else(|| bad("missing current or named region"))?;
                if r.key != k {
                    return Ok(Set::new());
                }
                if r.selected
                    .iter()
                    .any(|i| *i >= g.points.len() || g.removed.contains(i))
                {
                    return Err(unresolved(k, scene.src, "region no longer resolves"));
                }
                self.indexed = true;
                self.locks.inherit(r);
                m.convert(
                    Domain::Vertex,
                    r.selected.iter().copied().map(Vertex).collect(),
                )
            }
            Expr::Saved { selection_ref } => {
                let saved = scene.saved(selection_ref)?;
                if !self.explicit_key && saved.key != k {
                    return Ok(Set::new());
                }
                self.bind(saved, scene)?;
                let previous = self.explicit_key;
                self.explicit_key = true;
                let result = self.eval(scene, &saved.expr, depth + 1);
                self.explicit_key = previous;
                result
            }
            Expr::Vertices { ids } => {
                unique(ids)?;
                if ids
                    .iter()
                    .any(|i| *i >= g.points.len() || g.removed.contains(i))
                {
                    return Err(bad("unknown vertex"));
                }
                m.convert(Domain::Vertex, ids.iter().copied().map(Vertex).collect())
            }
            Expr::Faces { ids } => {
                unique(ids)?;
                if ids.iter().any(|&i| i >= g.faces.len()) {
                    return Err(bad("unknown face"));
                }
                m.convert(Domain::Face, ids.iter().copied().map(Face).collect())
            }
            Expr::Loop { .. } | Expr::Edges { .. } => {
                let mut set = Set::new();
                let mut add = |a, b| -> Result<()> {
                    let p = pair(a, b);
                    if a == b || !m.graph().incident.contains_key(&p) || !set.insert(Edge(p)) {
                        return Err(bad(format!("missing or repeated edge {p:?}")));
                    }
                    Ok(())
                };
                if let Expr::Loop { vertices } = expr {
                    unique(vertices)?;
                    if vertices.len() < 3 {
                        return Err(bad("loop needs at least three vertices"));
                    }
                    for i in 0..vertices.len() {
                        add(vertices[i], vertices[(i + 1) % vertices.len()])?;
                    }
                } else if let Expr::Edges { pairs } = expr {
                    if pairs.is_empty() {
                        return Err(bad("empty edges"));
                    }
                    for &[a, b] in pairs {
                        add(a, b)?;
                    }
                }
                m.convert(Domain::Edge, set)
            }
            Expr::Boundary {}
            | Expr::NonManifold {}
            | Expr::Length { .. }
            | Expr::Curvature { .. } => {
                let range = match expr {
                    Expr::Length { range_mm } => interval(*range_mm)?,
                    Expr::Curvature { range } if range[1] <= TWO => interval(*range)?,
                    Expr::Curvature { .. } => {
                        return Err(bad("curvature is 1-cos(dihedral), range 0..2"));
                    }
                    _ => ZERO..=ZERO,
                };
                let mut set = Set::new();
                for (&p, faces) in &m.graph().incident {
                    let yes = match expr {
                        Expr::Boundary {} => faces.len() == 1,
                        Expr::NonManifold {} => faces.len() > 2,
                        Expr::Length { .. } => {
                            range.contains(&measured(g.points[p[0]].distance(g.points[p[1]]))?)
                        }
                        _ => {
                            if let &[a, b] = faces.as_slice() {
                                let dot = measured(m.face_normal(a)?.dot(m.face_normal(b)?))?
                                    .clamp(-ONE, ONE);
                                range.contains(&(ONE - dot))
                            } else {
                                false
                            }
                        }
                    };
                    if yes {
                        set.insert(Edge(p));
                    }
                }
                m.convert(Domain::Edge, set)
            }
            Expr::Isolated {} => m.convert(
                Domain::Vertex,
                m.vertices()
                    .filter(|&i| m.graph().links[i].is_empty())
                    .map(Vertex)
                    .collect(),
            ),
            Expr::Bounds { min_mm, max_mm } => {
                if (0..3).any(|i| min_mm[i] > max_mm[i]) {
                    return Err(bad("reversed bounds"));
                }
                m.elements(m.domain, |e| {
                    let p = m.center(e)?;
                    Ok((0..3).all(|i| (min_mm[i]..=max_mm[i]).contains(&p[i])))
                })
            }
            Expr::Distance { from_mm, range_mm } => {
                let r = interval(*range_mm)?;
                m.elements(m.domain, |e| {
                    Ok(r.contains(&measured(m.center(e)?.distance(*from_mm))?))
                })
            }
            Expr::NearObject { key, range_mm } => {
                let r = interval(*range_mm)?;
                let target = scene.surface(*key)?;
                m.elements(m.domain, |e| {
                    let p = m.center(e)?;
                    Ok(r.contains(&measured(p.distance(target.closest_surface(p)))?))
                })
            }
            Expr::Normal { direction, min_dot } => {
                let dir = direction
                    .try_normalize()
                    .ok_or_else(|| bad("invalid normal direction"))?;
                if !(-ONE..=ONE).contains(min_dot) {
                    return Err(bad("min_dot outside -1..1"));
                }
                let mut set = Set::new();
                for i in 0..g.faces.len() {
                    if measured(m.face_normal(i)?.dot(dir))?.clamp(-ONE, ONE) >= *min_dot {
                        set.insert(Face(i));
                    }
                }
                m.convert(Domain::Face, set)
            }
            Expr::Area { range_mm2 } => {
                let range = interval(*range_mm2)?;
                let mut set = Set::new();
                for (i, &f) in g.faces.iter().enumerate() {
                    if range.contains(&measured(normal(&g.points, f).length() * MID)?) {
                        set.insert(Face(i));
                    }
                }
                m.convert(Domain::Face, set)
            }
            Expr::Screen {
                frame,
                shape,
                visibility,
            } => scene.screen(frame)?.select(m, shape, *visibility),
            Expr::Union { items } | Expr::Intersect { items } => {
                if items.len() < 2 {
                    return Err(bad("set operation needs at least two items"));
                }
                let mut set = child(&items[0])?;
                for item in &items[1..] {
                    let other = child(item)?;
                    if matches!(expr, Expr::Union { .. }) {
                        set.extend(other);
                    } else {
                        set.retain(|e| other.contains(e));
                    }
                }
                Ok(set)
            }
            Expr::Difference { base, subtract } => {
                let mut set = child(base)?;
                let other = child(subtract)?;
                set.retain(|e| !other.contains(e));
                Ok(set)
            }
            Expr::Filter { input, by } => {
                let mut set = child(input)?;
                let mask = child(by)?;
                set.retain(|e| mask.contains(e));
                Ok(set)
            }
            Expr::Invert { input } => {
                let set = child(input)?;
                m.elements(m.domain, |e| Ok(!set.contains(&e)))
            }
            Expr::Adjacent { input } => {
                let set = child(input)?;
                let mut out = Set::new();
                for &e in &set {
                    m.neighbors(e, |n| {
                        if !set.contains(&n) {
                            out.insert(n);
                        }
                    });
                }
                Ok(out)
            }
            Expr::Expand { input, steps } | Expr::Shrink { input, steps } => {
                if *steps == 0 {
                    return Err(bad("steps must be positive"));
                }
                let mut set = child(input)?;
                if matches!(expr, Expr::Expand { .. }) {
                    return Ok(m.grow(set, *steps, None));
                }
                let mut rim = Set::new();
                for &e in &set {
                    m.neighbors(e, |n| {
                        if !set.contains(&n) {
                            rim.insert(e);
                        }
                    });
                }
                for _ in 0..*steps {
                    if rim.is_empty() {
                        break;
                    }
                    for e in &rim {
                        set.remove(e);
                    }
                    let mut next = Set::new();
                    for e in rim {
                        m.neighbors(e, |n| {
                            if set.contains(&n) {
                                next.insert(n);
                            }
                        });
                    }
                    rim = next;
                }
                Ok(set)
            }
            Expr::Connected { input, within } => {
                let set = child(input)?;
                let mask = within.as_deref().map(child).transpose()?;
                Ok(m.grow(set, usize::MAX, mask.as_ref()))
            }
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    revision: String,
    camera_id: String,
    size: [usize; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    camera: Option<Value>,
}
#[derive(Serialize, Deserialize, Copy, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Visibility {
    #[default]
    Visible,
    Occluded,
    Through,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Shape {
    Viewport {},
    Rectangle { corners_px: [V2; 2] },
    Polygon { points_px: Vec<V2> },
    Stroke { points_px: Vec<V2>, radius_px: Q },
    Pixel { px: [usize; 2] },
    Mask { pixels: Vec<[usize; 2]> },
}

// Hash the immutable input once and stream sparse changes in source order.
// In particular a sub-storage-unit move must invalidate old screen input.
struct Stamp(u64);
impl Stamp {
    fn bytes(&mut self, b: &[u8]) {
        self.0 = extend_fingerprint(self.0, b);
    }
    fn index(&mut self, i: usize) {
        self.bytes(&(i as u64).to_le_bytes());
    }
    fn point(&mut self, p: V3) {
        for q in p.to_array() {
            self.bytes(&q.0.to_le_bytes());
        }
    }
    fn row(&mut self, name: &str, data: &[u8]) {
        self.index(name.len());
        self.bytes(name.as_bytes());
        self.index(data.len());
        self.bytes(data);
    }
    fn finish(self) -> String {
        format!("{:016x}", self.0)
    }
}
struct Screen {
    frame: Frame,
    c: Projection,
    coverage: Coverage,
}
impl Scene<'_> {
    fn revision(&self) -> String {
        let mut h = Stamp(fingerprint(self.source_hash().as_bytes()));
        for (k, p) in &self.rev.changes {
            h.index(k.node);
            h.index(k.primitive);
            h.index(p.positions.len());
            for (&i, &v) in &p.positions {
                h.index(i);
                h.point(v);
            }
            h.index(p.faces.len());
            for (&i, f) in &p.faces {
                h.index(i);
                for &j in f {
                    h.index(j);
                }
            }
            h.index(p.rows.len());
            for (name, rows) in &p.rows {
                h.index(rows.len());
                for (&i, bytes) in rows {
                    h.index(i);
                    h.row(name, bytes);
                }
            }
            let t = &p.topology;
            h.index(t.removed.len());
            for &i in &t.removed {
                h.index(i);
            }
            h.index(t.added.len());
            for v in &t.added {
                h.point(v.point);
                h.index(v.rows.len());
                for (name, bytes) in &v.rows {
                    h.row(name, bytes);
                }
            }
            if let Some(faces) = &t.faces {
                h.index(faces.len() + 1);
                for &i in faces.iter().flatten() {
                    h.index(i);
                }
            } else {
                h.index(0);
            }
        }
        h.finish()
    }
    fn frame(
        &self,
        camera: Option<Value>,
        size: Option<[usize; 2]>,
    ) -> Result<(Frame, Projection)> {
        let view = &self.rev.view;
        let (c, size, calibrated) = match (&camera, size) {
            (None, None) => {
                let camera = view.camera()?;
                (
                    camera.projection()?,
                    view.reference()?.size,
                    camera.calibrated,
                )
            }
            (Some(value), Some(size)) if view.camera.is_none() && view.image.is_none() => {
                let cam: Camera = serde_json::from_value(value.clone()).map_err(bad)?;
                (cam.projection()?, size, cam.calibrated)
            }
            _ => {
                return Err(bad(
                    "use the locked reference camera, or supply both camera and size in a session without a reference",
                ));
            }
        };
        if size.contains(&0) || size.iter().any(|&x| x > 1_000_000_000) {
            return Err(bad("invalid selector frame dimensions"));
        }
        let revision = self.revision();
        let mut h = Stamp(fingerprint(revision.as_bytes()));
        h.index(size[0]);
        h.index(size[1]);
        h.index(usize::from(calibrated));
        h.index(usize::from(c.perspective));
        for p in [
            c.origin,
            c.right,
            c.down,
            c.back,
            V3::new(c.principal.x, c.principal.y, c.focal),
        ] {
            h.point(p);
        }
        if let Some(image) = &view.image {
            h.row(&image.id, image.fingerprint.as_bytes());
        }
        if let Some(camera) = &camera {
            h.bytes(&serde_json::to_vec(camera).map_err(bad)?);
        }
        Ok((
            Frame {
                revision,
                camera_id: h.finish(),
                size,
                camera,
            },
            c,
        ))
    }
    fn screen(&mut self, frame: &Frame) -> Result<&Screen> {
        if self.screen.as_ref().is_none_or(|s| &s.frame != frame) {
            let stale = || {
                Error::new("stale_selector_frame","scene, camera or dimensions changed; obtain a fresh selector_frame")
                .details(json!({"actual":frame,"expected_revision":self.revision(),"refresh":{"op":"selector_frame"}}))
            };
            let size = frame.camera.as_ref().map(|_| frame.size);
            let (expected, c) = self
                .frame(frame.camera.clone(), size)
                .map_err(|_| stale())?;
            if *frame != expected {
                return Err(stale());
            }
            self.screen = Some(Screen {
                frame: expected,
                coverage: Coverage::new(self.rev, &c)?,
                c,
            });
        }
        Ok(self.screen.as_ref().unwrap())
    }
}
impl Screen {
    fn select(&self, m: &Mesh, shape: &Shape, visibility: Visibility) -> Result<Set> {
        let [w, h] = self.frame.size;
        let points = match shape {
            Shape::Pixel { px } => Some(std::slice::from_ref(px)),
            Shape::Mask { pixels } => Some(pixels.as_slice()),
            _ => None,
        };
        if let Some(pixels) = points {
            if pixels.is_empty() || pixels.len() > 1_048_576 {
                return Err(bad("mask needs 1..1048576 active pixels"));
            }
            let mut set = Set::new();
            let mut hits = vec![];
            for &[x, y] in pixels {
                if x >= w || y >= h {
                    return Err(bad("pixel outside selector frame"));
                }
                let p = V2::new(num(x) + MID, num(y) + MID);
                hits.clear();
                let mut nearest = Q::MAX;
                self.coverage.hits(p, |key, i, d| {
                    nearest = nearest.min(d);
                    if key == m.key {
                        hits.push((i, d));
                    }
                })?;
                for &(i, d) in &hits {
                    let hidden = nearest < measured(d - selection::depth_tolerance())?;
                    if visibility == Visibility::Through
                        || hidden == (visibility == Visibility::Occluded)
                    {
                        set.insert(Face(i));
                    }
                }
            }
            return m.convert(Domain::Face, set);
        }
        let valid = |p: &V2| p.min_element() >= ZERO && p.x <= num(w) && p.y <= num(h);
        match shape {
            Shape::Rectangle { corners_px: [a, b] }
                if !valid(a) || !valid(b) || a.x == b.x || a.y == b.y =>
            {
                return Err(bad("invalid screen rectangle"));
            }
            Shape::Polygon { points_px } => {
                if !points_px.iter().all(valid) {
                    return Err(bad("polygon outside selector frame"));
                }
                redline::simple(points_px, true)?;
            }
            Shape::Stroke {
                points_px,
                radius_px,
            } if !(1..=8192).contains(&points_px.len())
                || !points_px.iter().all(valid)
                || *radius_px <= ZERO
                || points_px.windows(2).any(|p| p[0] == p[1]) =>
            {
                return Err(bad(
                    "stroke needs distinct adjacent points and positive radius_px",
                ));
            }
            _ => {}
        }
        m.elements(m.domain, |e| {
            let p = m.center(e)?;
            let q = self.c.project(p)?.0;
            if !q.is_finite() {
                return Err(bad("screen projection overflow"));
            }
            if q.min_element() < ZERO || q.x >= num(w) || q.y >= num(h) {
                return Ok(false);
            }
            let hit = match shape {
                Shape::Viewport {} => true,
                Shape::Rectangle { corners_px: [a, b] } => {
                    (q - (*a).min(*b)).min_element() >= ZERO
                        && ((*a).max(*b) - q).min_element() >= ZERO
                }
                Shape::Polygon { points_px } => {
                    redline::inside(q, points_px)
                        || subpixel::segments(points_px, true)
                            .any(|(a, b)| redline::intersects(q, q, a, b))
                }
                Shape::Stroke {
                    points_px,
                    radius_px,
                } => {
                    q.distance(points_px[0]) <= *radius_px
                        || points_px
                            .windows(2)
                            .any(|p| q.distance(subpixel::nearest(q, p[0], p[1]).0) <= *radius_px)
                }
                _ => unreachable!(),
            };
            if !hit || visibility == Visibility::Through {
                return Ok(hit);
            }
            let depth = measured(self.c.back.dot(self.c.origin - p))?;
            Ok(self.coverage.occluded(q, depth)? == (visibility == Visibility::Occluded))
        })
    }
}

fn page_size(limit: Option<usize>) -> Result<usize> {
    let n = limit.unwrap_or(PAGE);
    if !(1..=MAX_PAGE).contains(&n) {
        return Err(bad("selector limit outside 1..4096"));
    }
    Ok(n)
}
fn next(offset: usize, limit: usize, count: usize) -> Option<usize> {
    let end = offset.saturating_add(limit);
    (end < count).then_some(end)
}
fn result(m: &Mesh, set: &Set, offset: usize, limit: usize) -> Value {
    let elements = set
        .iter()
        .skip(offset)
        .take(limit)
        .map(|e| match e {
            Vertex(i) | Face(i) => json!(i),
            Edge(p) => json!(p),
        })
        .collect::<Vec<_>>();
    json!({"key":m.key,"domain":m.domain,"count":set.len(),"elements":elements,"offset":offset,
        "next_offset":next(offset,limit,set.len())})
}
struct Request {
    key: Option<Key>,
    domain: Option<Domain>,
    expr: Option<Box<Expr>>,
    selection_ref: Option<String>,
}
struct Apply {
    save_as: Option<String>,
    fixed: Vec<usize>,
    lock_boundary: bool,
}
impl Request {
    fn execute(
        self,
        session: &mut Session,
        apply: Option<Apply>,
        offset: usize,
        limit: usize,
    ) -> Result<Value> {
        let mut scene = Scene::new(&session.current)?;
        let (key, domain, expr, saved) = match (self.expr, self.selection_ref.as_deref()) {
            (Some(x), None) => (self.key, self.domain.unwrap_or_default(), Some(x), None),
            (None, Some(name)) => {
                let s = scene.saved(name)?;
                (
                    Some(self.key.unwrap_or(s.key)),
                    self.domain.unwrap_or(s.domain),
                    None,
                    Some(s),
                )
            }
            _ => return Err(bad("provide exactly one of expr and selection_ref")),
        };
        let input = match &expr {
            Some(x) => x.as_ref(),
            None => saved.unwrap().expr.as_ref(),
        };
        let Some(key) = key else {
            if apply.is_some() {
                return Err(bad("selector_apply requires key or selection_ref"));
            }
            let keys = scene.keys()?;
            let mut matches = vec![];
            let mut count = 0;
            for key in keys {
                let mesh = Mesh::new(scene.rev, key, domain)?;
                let mut ev = Eval {
                    mesh: &mesh,
                    locks: Locks::default(),
                    indexed: false,
                    explicit_key: false,
                    remaining: 256,
                };
                let set = ev.eval(&mut scene, input, 1)?;
                if set.is_empty() {
                    continue;
                }
                if count >= offset && matches.len() < limit {
                    let n = &scene.src.doc["nodes"][key.node];
                    matches.push(json!({"key":key,"name":n["name"],"count":set.len()}));
                }
                count += 1;
            }
            return Ok(
                json!({"domain":domain,"matches":matches,"count":count,"offset":offset,
                "next_offset":next(offset,limit,count)}),
            );
        };
        let mesh = Mesh::new(scene.rev, key, domain)?;
        let mut ev = Eval {
            mesh: &mesh,
            locks: Locks::default(),
            indexed: false,
            explicit_key: true,
            remaining: 256,
        };
        if let Some(s) = saved {
            ev.bind(s, &scene)?;
        }
        let set = ev.eval(&mut scene, input, 1)?;
        let mut out = result(&mesh, &set, offset, limit);
        if let Some(name) = self.selection_ref {
            out["selection_ref"] = json!(name);
        }
        let Some(apply) = apply else {
            return Ok(out);
        };
        if set.is_empty() {
            return Err(bad("selector_apply matched no elements"));
        }
        if let Some(name) = &apply.save_as {
            redline::id(name)?;
            if saved.is_some() || scene.rev.selectors.contains_key(name) {
                return Err(bad("save_as needs a new ID and an expression"));
            }
        }
        let vertices = mesh.indices(&set);
        let mut locks = ev.locks;
        if let Some(old) = scene.rev.region.as_ref().filter(|r| r.key == key) {
            locks.inherit(old);
        }
        if !apply.fixed.is_empty() {
            unique(&apply.fixed)?;
            if apply.fixed.iter().any(|i| !vertices.contains(i)) {
                return Err(bad("fixed must be selected"));
            }
            locks.fixed.extend(apply.fixed);
        }
        locks.boundary |= apply.lock_boundary;
        let mut region = mesh.g.select(
            key,
            vertices.into_iter().collect(),
            locks.fixed.iter().copied().collect(),
            locks.boundary,
        )?;
        region.thickness.clone_from(&locks.thickness);
        out["vertex_count"] = json!(region.selected.len());
        out["editable_count"] = json!(region.free.len());
        out["selected"] = json!(region.selected.iter().take(limit).collect::<Vec<_>>());
        out["editable"] = json!(region.free.iter().take(limit).collect::<Vec<_>>());
        if let Some(name) = apply.save_as {
            let indexed = ev.indexed || !locks.fixed.is_empty() || !locks.thickness.is_empty();
            let definition = Saved {
                key,
                domain,
                expr: expr.unwrap(),
                source: scene.source_hash().to_owned(),
                topology: indexed.then(|| mesh.topology()),
                locks,
            };
            out["selection_ref"] = json!(name);
            let rev = session.revise();
            rev.selectors.insert(name, Arc::new(definition));
            rev.region = Some(region);
        } else {
            session.revise().region = Some(region);
        }
        Ok(out)
    }
}
impl Op {
    pub(super) fn run(self, session: &mut Session) -> Result<Value> {
        match self {
            Self::Frame { camera, size } => {
                let (frame, _) = Scene::new(&session.current)?.frame(camera, size)?;
                Ok(
                    json!({"frame":frame,"origin":"top_left","pixel_center":[MID,MID],"pose":"source"}),
                )
            }
            Self::Query {
                key,
                domain,
                expr,
                selection_ref,
                offset,
                limit,
            } => Request {
                key,
                domain,
                expr,
                selection_ref,
            }
            .execute(session, None, offset, page_size(limit)?),
            Self::Apply {
                key,
                domain,
                expr,
                selection_ref,
                save_as,
                fixed,
                lock_boundary,
                limit,
            } => Request {
                key,
                domain,
                expr,
                selection_ref,
            }
            .execute(
                session,
                Some(Apply {
                    save_as,
                    fixed,
                    lock_boundary,
                }),
                0,
                page_size(limit)?,
            ),
            Self::List {
                selection_ref,
                offset,
                limit,
            } => {
                let n = page_size(limit)?;
                let refs = &session.current.selectors;
                if let Some(name) = selection_ref {
                    let s = refs
                        .get(&name)
                        .ok_or_else(|| bad("unknown selection_ref"))?;
                    return Ok(json!({"selection_ref":name,"definition":s}));
                }
                let names=refs.iter().skip(offset).take(n).map(|(name,s)|json!({
                    "selection_ref":name,"key":s.key,"domain":s.domain,"indexed":s.topology.is_some()
                })).collect::<Vec<_>>();
                Ok(
                    json!({"selectors":names,"count":refs.len(),"offset":offset,"next_offset":next(offset,n,refs.len())}),
                )
            }
        }
    }
}

pub(super) fn describe(name: &str) -> Value {
    let key = json!({"node":0,"primitive":0});
    let (description, example, output) = match name {
        "selector_frame" => (
            "Bind image selection to the locked reference or an explicit camera and [width,height] on the current source scene.",
            json!({"op":name,"size":[512,512],"camera":{"calibrated":true,"target_mm":[0,0,0],"principal_px":[256,256],"yaw_deg":0,"pitch_deg":0,"roll_deg":0,"lens":{"kind":"ortho","px_per_mm":1}}}),
            json!({"frame":{"type":"object"},"origin":{"const":"top_left"},"pose":{"const":"source"}}),
        ),
        "selector_query" => (
            "Re-evaluate expr or selection_ref without changing the active region. Without key, page matching primitives; with key, page elements.",
            json!({"op":name,"key":key,"domain":"edge","expr":{"kind":"union","items":[{"kind":"boundary"},{"kind":"curvature","range":[1,2]}]}}),
            json!({"matches":{"type":"array"},"elements":{"type":"array"},"count":{"type":"integer"},"next_offset":{"type":["integer","null"]}}),
        ),
        "selector_apply" => (
            "Set the active editable region from expr and key or re-evaluate selection_ref. Optionally save the expression under a new ID.",
            json!({"op":name,"key":key,"domain":"face","expr":{"kind":"area","range_mm2":[0,10000]},"save_as":"small"}),
            json!({"elements":{"type":"array"},"selected":{"type":"array"},"editable":{"type":"array"},"vertex_count":{"type":"integer"},"editable_count":{"type":"integer"},"selection_ref":{"type":"string"}}),
        ),
        "selector_list" => (
            "List selector IDs or inspect the stored definition by selection_ref, including unresolved bindings.",
            json!({"op":name}),
            json!({"selectors":{"type":"array"},"definition":{"type":"object"}}),
        ),
        _ => unreachable!(),
    };
    json!({"description":description,"inputSchema":{"type":"object","properties":{"op":{"const":name}}},
        "outputSchema":{"type":"object","properties":output},"example":example,
        "preconditions":"Studio source triangle geometry; screen visibility requires an opaque, projectable scene",
        "asset_types":["mgb","glb","gltf","obj","stl","ply","native_open"],
        "changes_topology":false,"undoable":name=="selector_apply","affects_attributes":false,
        "limits":{"depth":24,"expressions":256,"default_page":PAGE,"max_page":MAX_PAGE,"max_mask_pixels":1048576},
        "defaults":{"domain":"vertex","visibility":"visible","offset":0},
        "units":{"area":"mm²","distance":"mm","length":"mm","curvature":"1 - dot of adjacent unit normals","screen":"px"},
        "error_codes":["invalid_studio","unresolved","stale_selector_frame","visibility_unresolved","invalid_fit"],
        "documentation":"acceptance/universal/selection.md"})
}
