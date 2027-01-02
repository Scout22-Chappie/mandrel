use super::*;
use features::{Component, Feature};
use metrics::Skin;
use motion::Frame;

pub(super) struct Binding<'a> {
    pub target: Option<usize>,
    pub name: &'a str,
    pub stream: Stream<'a>,
}

pub(super) struct Surface<'a> {
    pub mesh: usize,
    pub primitive: usize,
    pub attributes: Vec<Binding<'a>>,
    pub faces: Vec<[usize; 3]>,
    pub features: Vec<Feature>,
    pub components: Vec<Component>,
    pub frames: Vec<Frame>,
    pub incident: Vec<Vec<usize>>,
    original_normals: Vec<V3>,
    pub original_faces: Vec<[usize; 3]>,
    used: Vec<bool>,
    // Circular lists of original rows represented by each live vertex. Swap
    // two links to join clusters without moving or duplicating their members.
    pub next: Vec<usize>,
    pub points: Vec<V3>,
    rounded: Option<Vec<V3>>,
    pub uv: Vec<Vec<V2>>,
    pub deformation: Vec<usize>,
    pub skin: Skin,
}

pub(super) fn xyz(s: &Stream<'_>, i: usize) -> Result<V3> {
    if !s.is_continuous() {
        return Ok(V3::from_slice(&s.values(s.row(i))?));
    }
    let row = s.row(i);
    let p = V3::from_array(std::array::from_fn(|k| {
        Q(I256::from_le_bytes(
            row[k * 32..(k + 1) * 32].try_into().unwrap(),
        ))
    }));
    if !p.is_finite() {
        return Err(error(format!("nonfinite POSITION {i}")));
    }
    Ok(p)
}

fn normal(points: &[V3], [a, b, c]: [usize; 3]) -> Option<V3> {
    let n = (points[b] - points[a]).cross(points[c] - points[a]);
    if !n.is_finite() || n == V3::ZERO {
        return None;
    }
    // Keep fourth-degree crease comparisons inside the working Q range.
    let m = n.abs().max_element();
    Some(if m < ONE / num(65536) || m > num(65536) {
        n / m
    } else {
        n
    })
}
pub(super) fn contour(a: V3, b: V3) -> u8 {
    // Classify nearly axis-parallel faces consistently despite binary32 noise.
    let classify = |n: V3| {
        let tolerance = n.abs().max_element() / num(4096);
        n.to_array()
            .map(|x| if x.abs() <= tolerance { ZERO } else { x })
    };
    let (a, b) = (classify(a), classify(b));
    let mut mask = 0;
    for k in 0..3 {
        if a[k].cmp(&ZERO) != b[k].cmp(&ZERO) {
            mask |= 1 << k;
        }
    }
    mask
}
pub(super) fn crease(a: V3, b: V3) -> bool {
    let d = a.dot(b);
    d <= ZERO || TWO * d * d <= a.length_squared() * b.length_squared()
}
pub(super) fn uv_orientation(uv: &[V2], [a, b, c]: [usize; 3]) -> std::cmp::Ordering {
    determinant(uv[a], uv[b], uv[c]).cmp(&Default::default())
}
fn replace(f: [usize; 3], a: usize, b: usize) -> [usize; 3] {
    f.map(|i| if i == a { b } else { i })
}

impl<'a> Surface<'a> {
    pub(super) fn new(
        src: &'a Source,
        mesh: usize,
        primitive: usize,
        p: &'a Value,
    ) -> Result<Self> {
        if p.get("mode").is_some_and(|mode| mode != 4) {
            return Err(unsupported("generate-lod requires TRIANGLES"));
        }
        let pos = src.stream(field(&p["attributes"], "POSITION")?)?;
        let mut points = Vec::with_capacity(pos.count);
        let mut rounded = None;
        for i in 0..pos.count {
            let v = xyz(&pos, i)?;
            let out = if pos.is_continuous() {
                V3::from_array(
                    v.to_array()
                        .map(|x| Q::decode_component(x.encode_component())),
                )
            } else {
                v
            };
            if !out.is_finite() {
                return Err(error(format!(
                    "POSITION {i} cannot be delivered in binary32"
                )));
            }
            if out != v && rounded.is_none() {
                rounded = Some(points.clone());
            }
            points.push(v);
            if let Some(delivered) = &mut rounded {
                delivered.push(out);
            }
        }
        let mut attributes = vec![];
        let mut deformation = vec![];
        let mut uv = vec![];
        for (k, attrs) in std::iter::once(&p["attributes"])
            .chain(list(p, "targets")?)
            .enumerate()
        {
            for (name, v) in attrs.as_object().unwrap() {
                let s = src.stream(number(v, "attribute")?)?;
                if k == 0 && name.starts_with("TEXCOORD_") {
                    if s.components != 2 {
                        return Err(error(format!("expected VEC2 {name}")));
                    }
                    let mut coords = Vec::with_capacity(s.count);
                    for i in 0..s.count {
                        let mut value = V2::from_slice(&s.values(s.row(i))?);
                        if s.is_continuous() {
                            value = V2::from_array(
                                value
                                    .to_array()
                                    .map(|x| Q::decode_component(x.encode_component())),
                            );
                        }
                        coords.push(value);
                    }
                    uv.push(coords);
                }
                if k > 0 || name.starts_with("JOINTS_") || name.starts_with("WEIGHTS_") {
                    deformation.push(attributes.len());
                }
                attributes.push(Binding {
                    target: k.checked_sub(1),
                    name,
                    stream: s,
                });
            }
        }
        let skin = Skin::read(src, &attributes, pos.count)?;
        let mut next: Vec<_> = (0..pos.count).collect();
        let mut faces = vec![];
        if let Some(indices) = p.get("indices") {
            let s = src.stream(number(indices, "indices")?)?;
            faces.reserve(s.count / 3);
            for t in 0..s.count / 3 {
                faces.push(std::array::from_fn(|j| {
                    let mut b = [0; 4];
                    b[..s.size].copy_from_slice(s.row(3 * t + j));
                    u32::from_le_bytes(b) as usize
                }));
            }
        } else {
            // Recover adjacency in triangle soup only across byte-identical
            // rows of *every* base and morph stream. Never weld an indexed seam.
            let mut ids = BTreeMap::new();
            faces.reserve(pos.count / 3);
            for t in 0..pos.count / 3 {
                faces.push(std::array::from_fn(|j| {
                    let id = 3 * t + j;
                    let row = attributes
                        .iter()
                        .map(|a| a.stream.row(id))
                        .collect::<Vec<_>>();
                    let root = *ids.entry(row).or_insert(id);
                    next.swap(root, id);
                    root
                }));
            }
        }
        let mut incident = vec![vec![]; pos.count];
        let mut normals = Vec::with_capacity(faces.len());
        for (t, &face) in faces.iter().enumerate() {
            let n = normal(&points, face)
                .ok_or_else(|| error(format!("degenerate or out-of-range triangle {t}")))?;
            if let Some(delivered) = &rounded
                && normal(delivered, face).is_none_or(|after| after.dot(n) <= ZERO)
            {
                return Err(error(format!("binary32 collapses or flips triangle {t}")));
            }
            normals.push(n);
            for id in face {
                incident[id].push(t);
            }
        }
        let mut result = Self {
            mesh,
            primitive,
            attributes,
            faces,
            incident,
            points,
            rounded,
            uv,
            deformation,
            skin,
            features: vec![Feature::default(); pos.count],
            used: vec![false; pos.count],
            frames: vec![],
            components: vec![],
            original_normals: vec![],
            original_faces: vec![],
            next,
        };
        result.protect(&normals)?;
        result.original_normals = normals;
        Ok(result)
    }

    pub(super) fn delivered(&self) -> &[V3] {
        self.rounded.as_deref().unwrap_or(&self.points)
    }

    // Project only onto surviving contour segments incident on the actual
    // representative. A nearby but unrelated edge must not hide a lost detail.
    pub(super) fn projected_error(&self, v: usize, b: usize, axis: usize) -> Result<I512> {
        let p = self.delivered();
        let mut d = self.points[v] - p[b];
        d[axis] = ZERO;
        let mut best = distance_squared(d, V3::ZERO)?;
        if best == I512::default() {
            return Ok(best);
        }
        for &t in &self.incident[b] {
            let f = self.faces[t];
            for c in f {
                if c == b {
                    continue;
                }
                if let Some(&j) = self.incident[b]
                    .iter()
                    .find(|&&j| j != t && self.faces[j].contains(&c))
                    && (j < t
                        || contour(normal(p, f).unwrap(), normal(p, self.faces[j]).unwrap())
                            & (1 << axis)
                            == 0)
                {
                    continue;
                }
                let mut e = p[c] - p[b];
                e[axis] = ZERO;
                let length = e.length_squared();
                if length > ZERO {
                    let along = d.dot(e).clamp(ZERO, length) / length;
                    best = best.min(distance_squared(d, e * along)?);
                }
            }
        }
        Ok(best)
    }

    pub(super) fn candidates(
        &mut self,
        id: usize,
        limit: Option<I512>,
        out: &mut Vec<Candidate>,
        rejected: &mut Rejections,
    ) -> Result<()> {
        self.used.fill(false);
        for &face in &self.faces {
            if face[0] == usize::MAX {
                continue;
            }
            // An oriented manifold presents each interior edge once in each
            // direction. Along a split seam the other chart supplies the reverse.
            for i in 0..3 {
                let (a, b) = (face[i], face[(i + 1) % 3]);
                let mut score = ZERO;
                let mut check = |x: usize, y: usize| -> Result<Option<&'static str>> {
                    let feature = &self.features[x];
                    if let Some(lock) = feature.lock {
                        return Ok(Some(lock));
                    }
                    if self.features[y].lock == Some("non_manifold") {
                        return Ok(Some("non_manifold"));
                    }
                    if feature.contour & !self.features[y].contour != 0 {
                        return Ok(Some("silhouette"));
                    }
                    match self.rank(x, y, limit)? {
                        Ok(cost) => score += cost,
                        Err(reason) => return Ok(Some(reason)),
                    }
                    Ok(None)
                };
                let mut failure = check(a, b)?;
                if failure.is_none()
                    && let Some(x) = self.features[a].twin
                {
                    failure = match self.features[b].twin {
                        Some(y) => check(x, y)?,
                        None => Some("split_seam"),
                    };
                }
                if let Some(reason) = failure {
                    *rejected.entry(reason).or_default() += 1;
                } else if !score.is_finite() {
                    return Err(error("LOD edge cost outside Q range"));
                } else {
                    out.push((score, id, a, b));
                }
            }
        }
        Ok(())
    }

    fn smooth_border(&self, a: usize, b: usize) -> bool {
        // The second boundary neighbour c is unique on a manifold open fan.
        let ring = &self.incident[a];
        let Some(c) = ring.iter().flat_map(|&t| self.faces[t]).find(|&v| {
            v != a && v != b && ring.iter().filter(|&&t| self.faces[t].contains(&v)).count() == 1
        }) else {
            return false;
        };
        let straight = |u: V3, v: V3| {
            let d = u.dot(v);
            d > ZERO && num(5) * d * d >= num(4) * u.length_squared() * v.length_squared()
        };
        let p = self.delivered();
        if !straight(p[a] - p[c], p[b] - p[a]) {
            return false;
        }
        for uv in &self.uv {
            let (u, v) = (uv[a] - uv[c], uv[b] - uv[a]);
            if (u != V2::ZERO || v != V2::ZERO) && !straight(u.extend(ZERO), v.extend(ZERO)) {
                return false;
            }
        }
        self.frames.iter().all(|frame| match frame {
            Frame::Deformed { points: p, .. } => straight(p[a] - p[c], p[b] - p[a]),
            Frame::Rigid(_) => true,
        })
    }

    fn admissible(&self, a: usize, b: usize, seam: bool) -> std::result::Result<(), &'static str> {
        let mut shared = self.incident[a]
            .iter()
            .map(|&t| self.faces[t])
            .filter(|f| f.contains(&b));
        let mut other = || shared.next()?.into_iter().find(|&v| v != a && v != b);
        let Some(c) = other() else {
            return Err("link_condition");
        };
        let d = other();
        if d == Some(c) || d.is_some() == seam || shared.next().is_some() {
            return Err("link_condition");
        }
        if std::iter::once(c)
            .chain(d)
            .any(|v| self.incident[v].len() == 1 || self.features[v].lock == Some("non_manifold"))
        {
            return Err("link_condition");
        }
        if seam && !self.smooth_border(a, b) {
            return Err("seam_corner");
        }
        let component = &self.components[self.features[a].component];
        let removed = if seam
            && self.features[self.features[a].twin.unwrap()].component != self.features[a].component
        {
            1
        } else {
            2
        };
        if component.remaining < component.floor + removed {
            return Err("component_floor");
        }
        if !seam && self.features[a].contour != 0 {
            let mut incident = self.incident[a]
                .iter()
                .filter(|&&t| self.faces[t].contains(&b));
            let (t, u) = (*incident.next().unwrap(), *incident.next().unwrap());
            if self.features[a].contour
                & !contour(self.original_normals[t], self.original_normals[u])
                != 0
            {
                return Err("silhouette");
            }
        }
        let points = self.delivered();
        for &t in &self.incident[a] {
            let f = self.faces[t];
            if f.contains(&b) {
                continue;
            }
            let g = replace(f, a, b);
            for &j in &self.incident[b] {
                let h = self.faces[j];
                if g.iter()
                    .any(|&v| v != b && v != c && Some(v) != d && h.contains(&v))
                    || g.iter().all(|v| h.contains(v))
                {
                    return Err("link_condition");
                }
            }
            let old = normal(points, f).unwrap();
            let Some(new) = normal(points, g) else {
                return Err("degenerate_face");
            };
            if old.dot(new) <= ZERO || crease(self.original_normals[t], new) {
                return Err("face_turn");
            }
            if contour(old, new) & !self.features[a].contour != 0 {
                return Err("silhouette");
            }
            if self
                .uv
                .iter()
                .any(|uv| uv_orientation(uv, f) != uv_orientation(uv, g))
            {
                return Err("uv_flip");
            }
            for frame in &self.frames {
                if let Frame::Deformed { points: p, .. } = frame {
                    let Some(after) = normal(p, g) else {
                        return Err("pose_flip");
                    };
                    if [f, self.original_faces[t]]
                        .into_iter()
                        .any(|before| normal(p, before).is_none_or(|n| n.dot(after) <= ZERO))
                    {
                        return Err("pose_flip");
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn collapse(&mut self, a: usize, b: usize, rejected: &mut Rejections) -> bool {
        if self.used[a] || self.used[b] {
            return false;
        }
        let pair = self.features[a].twin.zip(self.features[b].twin);
        if let Some((x, y)) = pair {
            if self.used[x] || self.used[y] {
                return false;
            }
            // Do not let two edits interact through the same triangle.
            if self.incident[a]
                .iter()
                .chain(&self.incident[b])
                .any(|&t| self.faces[t].contains(&x) || self.faces[t].contains(&y))
            {
                *rejected.entry("split_seam").or_default() += 1;
                return false;
            }
        }
        for (x, y) in std::iter::once((a, b)).chain(pair) {
            if let Err(reason) = self.admissible(x, y, pair.is_some()) {
                *rejected.entry(reason).or_default() += 1;
                return false;
            }
        }
        for (x, y) in std::iter::once((a, b)).chain(pair) {
            self.contract(x, y);
        }
        true
    }

    fn contract(&mut self, a: usize, b: usize) {
        self.used[a] = true;
        self.used[b] = true;
        for t in std::mem::take(&mut self.incident[a]) {
            let f = self.faces[t];
            if f.contains(&b) {
                for v in f {
                    if v != a {
                        self.incident[v].retain(|&i| i != t);
                    }
                }
                self.faces[t] = [usize::MAX; 3];
                self.components[self.features[a].component].remaining -= 1;
            } else {
                self.faces[t] = replace(f, a, b);
                self.incident[b].push(t);
            }
        }
        self.next.swap(a, b);
    }
}
