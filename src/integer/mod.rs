//! Exact lattice geometry. World distances are integral nanometres.
//! Quotients must be integral at a storage boundary. Predicates never round.
mod camera;
mod curve;
mod fit;
pub(crate) mod model;
mod outline;
mod raster;
#[cfg(test)]
mod tests;
mod texture;
use crate::{
    adapter::Adapter,
    error::{Error, Result},
};
use num_bigint::BigInt as Z;
use num_traits::{Signed, ToPrimitive, Zero};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
};

type Point = [i64; 3];
type Face = [usize; 3];
pub(crate) const FORMAT: &str = "mandrel-nm-1";
fn bad(msg: impl Into<String>) -> Error {
    Error::new("invalid_integer_asset", msg)
}
fn limit(msg: impl Into<String>) -> Error {
    Error::new("resource_limit", msg)
}

pub(crate) mod input;
use input::parse;
pub(crate) fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let data = std::fs::read(path).map_err(|e| Error::file(path, e))?;
    parse(&data).map_err(|mut e| {
        e.message = format!("{}: {}", path.display(), e.message);
        e
    })
}
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mesh {
    pub(crate) id: String,
    pub(crate) rgb: [u8; 3],
    pub(crate) vertices_nm: Vec<Point>,
    pub(crate) faces: Vec<Face>,
}
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Asset {
    pub(crate) format: String,
    pub(crate) parts: Vec<Mesh>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    part_id: String,
    matrix: [[i64; 3]; 3],
    divisor: i64,
    offset_nm: Point,
    max_displacement_nm: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    source: Option<PathBuf>,
    #[serde(default)]
    extrude: Vec<model::Prism>,
    #[serde(default)]
    solids: Vec<model::Solid>,
    separate: Option<model::Separate>,
    fit: Option<fit::Fit>,
    #[serde(default)]
    edits: Vec<Edit>,
    save: Option<PathBuf>,
    render: Option<raster::View>,
}
fn sub(a: Point, b: Point) -> [Z; 3] {
    std::array::from_fn(|i| Z::from(a[i]) - b[i])
}
fn cross(a: &[Z; 3], b: &[Z; 3]) -> [Z; 3] {
    std::array::from_fn(|i| {
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        &a[j] * &b[k] - &a[k] * &b[j]
    })
}
fn dot(a: &[Z; 3], b: &[Z; 3]) -> Z {
    (0..3).map(|i| &a[i] * &b[i]).sum()
}
fn vector(a: Point) -> [Z; 3] {
    a.map(Z::from)
}
impl Mesh {
    fn inspect(&self) -> Result<Value> {
        let v = &self.vertices_nm;
        if self.id.trim().is_empty() || self.faces.is_empty() {
            return Err(bad("nonempty id and faces required"));
        }
        let mut incident = vec![false; v.len()];
        let mut edges = BTreeMap::<_, (usize, i64)>::new();
        let mut seen = BTreeSet::new();
        let mut volume = Z::zero();
        for (index, &f) in self.faces.iter().enumerate() {
            if f.iter().any(|&i| i >= v.len()) {
                return Err(bad(format!("face {index} index out of bounds")));
            }
            let [a, b, c] = f.map(|i| v[i]);
            let n = cross(&sub(b, a), &sub(c, a));
            if n.iter().all(Zero::is_zero) {
                return Err(bad(format!("degenerate face {index}")));
            }
            let mut key = f;
            key.sort_unstable();
            if !seen.insert(key) {
                return Err(bad(format!("duplicate face {index}")));
            }
            volume += dot(&vector(a), &n);
            for i in 0..3 {
                let (x, y) = (f[i], f[(i + 1) % 3]);
                incident[x] = true;
                let pair = edges.entry([x.min(y), x.max(y)]).or_default();
                pair.0 += 1;
                pair.1 += if x < y { 1 } else { -1 };
            }
        }
        if let Some(i) = incident.iter().position(|&u| !u) {
            return Err(bad(format!("unused vertex {i}")));
        }
        let min: Point = std::array::from_fn(|i| v.iter().map(|p| p[i]).min().unwrap());
        let max: Point = std::array::from_fn(|i| v.iter().map(|p| p[i]).max().unwrap());
        let boundary = edges.values().filter(|p| p.0 == 1).count();
        let nonmanifold = edges.values().filter(|p| p.0 > 2).count();
        let winding = edges.values().filter(|p| p.0 == 2 && p.1 != 0).count();
        Ok(
            json!({"id":self.id,"vertices":v.len(),"faces":self.faces.len(),"bounds_nm":[min,max],
            "boundary_edges":boundary,"nonmanifold_edges":nonmanifold,"inconsistent_edges":winding,
            "signed_volume_times_six_nm3":(boundary+nonmanifold+winding==0).then(||volume.to_string())}),
        )
    }
    fn transform(&mut self, e: &Edit) -> Result<Value> {
        let m = e.matrix.map(vector);
        let det = dot(&m[0], &cross(&m[1], &m[2]));
        if e.divisor <= 0 || det.is_zero() || e.max_displacement_nm.is_some_and(|x| x < 0) {
            return Err(bad(
                "singular matrix, nonpositive divisor or negative budget",
            ));
        }
        let mut peak = Z::zero();
        for (index, p) in self.vertices_nm.iter_mut().enumerate() {
            let before = *p;
            let a = vector(before);
            for (k, out) in p.iter_mut().enumerate() {
                let n = dot(&a, &m[k]);
                if !(&n % e.divisor).is_zero() {
                    return Err(Error::new(
                        "off_lattice",
                        format!("vertex {index}, axis {k}"),
                    ));
                }
                *out = (n / e.divisor + e.offset_nm[k]).to_i64().ok_or_else(|| {
                    Error::new("coordinate_overflow", format!("vertex {index}, axis {k}"))
                })?;
            }
            let d = sub(*p, before);
            peak = peak.max(dot(&d, &d));
        }
        if let Some(b) = e.max_displacement_nm
            && peak > Z::from(b) * b
        {
            return Err(
                Error::new("displacement_exceeded", "squared distance exceeds budget")
                    .details(json!({"peak_nm2":peak.to_string(),"limit_nm":b})),
            );
        }
        if det.is_negative() {
            for f in &mut self.faces {
                f.swap(1, 2);
            }
        }
        Ok(
            json!({"part_id":self.id,"peak_nm2":peak.to_string(),"winding_reversed":det.is_negative()}),
        )
    }
}
impl Asset {
    pub(crate) fn inspect(&self) -> Result<Vec<Value>> {
        if self.format != FORMAT || self.parts.is_empty() {
            return Err(bad("expected mandrel-nm-1 and nonempty parts"));
        }
        let mut ids = BTreeSet::new();
        self.parts
            .iter()
            .map(|m| {
                if !ids.insert(&m.id) {
                    return Err(bad("duplicate id").part(&m.id));
                }
                m.inspect().map_err(|e| e.part(&m.id))
            })
            .collect()
    }
}
pub fn error_value(error: Error) -> Value {
    let mut report = json!({"code":error.code,"message":error.message});
    if let Some(id) = error.part_id {
        report["part_id"] = Value::String(id);
    }
    if let Some(v) = error.details {
        report["details"] = *v;
    }
    if let Some(hr) = error.hresult {
        report["hresult"] = Value::String(hr);
    }
    if !error.debug_messages.is_empty() {
        report["debug_messages"] = json!(error.debug_messages);
    }
    report
}
// New outputs only. Never truncate an input through a symlink or hard link.
pub(crate) fn publish(files: &[(&Path, &[u8])], check: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut created = vec![];
    let result = (|| {
        for &(path, data) in files {
            let mut f = std::fs::File::create_new(path).map_err(|e| Error::file(path, e))?;
            created.push(path);
            f.write_all(data)
                .and_then(|()| f.sync_all())
                .map_err(|e| Error::file(path, e))?;
        }
        check()
    })();
    if let Err(cause) = result {
        let mut failed = vec![];
        for path in created {
            if let Err(e) = std::fs::remove_file(path) {
                failed.push(format!("{}: {e}", path.display()));
            }
        }
        if !failed.is_empty() {
            return Err(
                Error::new("rollback_failed", failed.join(", ")).details(error_value(cause))
            );
        }
        return Err(cause);
    }
    Ok(())
}
pub fn run(args: &[String]) -> Result<Value> {
    if args == ["--version"] {
        return Ok(json!({"name":"Mandrel","version":env!("CARGO_PKG_VERSION"),"format":FORMAT}));
    }
    if let [op, file] = args
        && op == "curves"
    {
        return curve::check(read(Path::new(file))?);
    }
    if let [op, file] = args
        && op == "outline"
    {
        return outline::check(read(Path::new(file))?);
    }
    if let [op, file] = args
        && op == "texture"
    {
        return texture::measure(read(Path::new(file))?);
    }
    let [file] = args else {
        return Err(Error::new("invalid_arguments", "mandrel integer job.json"));
    };
    let job: Job = read(Path::new(file))?;
    let mut a: Asset = match job.source {
        Some(path) => read(&path)?,
        None => Asset {
            format: FORMAT.into(),
            parts: vec![],
        },
    };
    for p in job.extrude {
        a.parts.push(p.build()?);
    }
    for solid in job.solids {
        a.parts.push(solid.build()?);
    }
    let mut parts = a.inspect()?;
    let mut edits = vec![];
    for e in &job.edits {
        let i = a
            .parts
            .iter()
            .position(|m| m.id == e.part_id)
            .ok_or_else(|| bad("missing edit target").part(&e.part_id))?;
        let m = &mut a.parts[i];
        edits.push(m.transform(e).map_err(|err| err.part(&e.part_id))?);
        parts[i] = m.inspect().map_err(|err| err.part(&e.part_id))?;
    }
    if let Some(fit) = job.fit {
        if job.separate.is_some() {
            return Err(bad(
                "separate and fit require separate jobs to avoid invalidating constraints",
            ));
        }
        edits.push(fit.apply(&mut a)?);
        parts = a.inspect()?;
    }
    if let Some(s) = job.separate {
        edits.push(s.apply(&mut a)?);
        parts = a.inspect()?;
    }
    let image = job.render.map(|view| raster::draw(&a, view)).transpose()?;
    let mut files = vec![];
    let serialized;
    if let Some(path) = &job.save {
        serialized = serde_json::to_vec(&a).expect("integer asset");
        files.push((path.as_path(), serialized.as_slice()));
    }
    if let Some((_, path, data)) = &image {
        files.push((path.as_path(), data.as_slice()));
    }
    publish(&files, || {
        if let Some(path) = &job.save {
            let b: Asset = read(path)?;
            if a != b {
                return Err(Error::new(
                    "post_save_mismatch",
                    "integer asset reload differs",
                ));
            }
            parts = b.inspect()?;
        }
        if let Some((_, path, data)) = &image
            && std::fs::read(path).map_err(|e| Error::file(path, e))? != *data
        {
            return Err(Error::new(
                "post_save_mismatch",
                "PNG differs from D3D readback encoding",
            ));
        }
        Ok(())
    })?;
    let mut report = json!({"product":"Mandrel","version":env!("CARGO_PKG_VERSION"),"format":FORMAT,
        "save":job.save,"reloaded":job.save.is_some(),"quality_status":"not_checked"});
    report["parts"] = Value::Array(parts);
    report["edits"] = Value::Array(edits);
    report["render"] = image.map_or(Value::Null, |v| v.0);
    Ok(report)
}
