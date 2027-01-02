//! Exchange uses MGB as the editable representation. IDs in the scene graph
//! never depend on the order or the layout of the underlying buffer views.
use super::*;
use crate::{
    precision::atomic,
    script::read,
    texel::{Image, Sample},
};
use bnum::types::I256;
mod budget;
mod collider;
pub(crate) mod game;
mod lod;
mod policy;
mod target;
pub(crate) use policy::schema;
mod scene;
pub(in crate::studio) fn mgb_container(doc: Value, data: Vec<u8>) -> Result<Vec<u8>> {
    scene::container(doc, data, true)
}
mod static_mesh;
#[cfg(test)]
mod tests;
mod texture;
mod transaction;
use transaction::Inputs;

fn error(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_exchange", e.to_string())
}
fn unsupported(e: impl std::fmt::Display) -> Error {
    Error::new("unsupported_exchange", e.to_string())
}
const SCENES: &[&str] = &["mgb", "glb", "gltf", "stl", "ply", "obj", "mobj"];
const TEXTURES: &[&str] = &[
    "png", "exr", "tga", "webp", "jpg", "jpeg", "tiff", "bmp", "tif", "hdr", "dds", "ktx2", "basis",
];
fn ext(p: &Path) -> Result<&str> {
    let raw = p
        .extension()
        .and_then(|x| x.to_str())
        .ok_or_else(|| error(format!("missing extension {}", p.display())))?;
    Ok(SCENES
        .iter()
        .chain(TEXTURES)
        .chain(&["json", "mtl", "bin"])
        .copied()
        .find(|x| x.eq_ignore_ascii_case(raw))
        .unwrap_or(raw))
}
fn remove(v: &mut Value, key: &str) {
    v.as_object_mut().unwrap().remove(key);
}
fn list<'a>(v: &'a Value, k: &str) -> Result<&'a [Value]> {
    match v.get(k) {
        Some(a) => Ok(array(a)?),
        None => Ok(&[]),
    }
}
fn take_list(v: &mut Value, k: &str) -> Result<Vec<Value>> {
    match v.get_mut(k).map(Value::take) {
        Some(Value::Array(values)) => Ok(values),
        Some(_) => Err(error(format!("expected {k} array"))),
        None => Ok(Vec::new()),
    }
}
fn push_array(v: &mut Value, k: &str, x: Value) -> usize {
    if v.get(k).is_none() {
        v[k] = json!([])
    }
    push(&mut v[k], x)
}
fn field(v: &Value, k: &str) -> Result<usize> {
    number(&v[k], k)
}
fn slice(d: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    d.get(at..at + len)
        .ok_or_else(|| error(format!("range {at}+{len} outside {} bytes", d.len())))
}
fn relative(path: &Path, name: &str) -> Result<PathBuf> {
    let root = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(error)?;
    let p = Path::new(name);
    if name.contains([':', '\0'])
        || p.components().any(|c| {
            !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err(error(format!(
            "expected a relative resource under {}: {name}",
            root.display()
        )));
    }
    let file = root.join(p).canonicalize().map_err(|e| Error::file(p, e))?;
    if !file.starts_with(root) {
        return Err(error("resource escapes asset directory"));
    }
    Ok(file)
}
#[derive(Default)]
struct Precision {
    total: usize,
    changed: usize,
    max: Q,
    position_max: Q,
    time_max: Q,
    animation_max: Q,
    worst: Option<(usize, usize)>,
}
impl Precision {
    fn encode(&mut self, x: Q, id: usize, index: usize) -> Result<[u8; 4]> {
        let bits = x.encode_component();
        let y = Q::decode_component(bits);
        if !y.is_finite() {
            return Err(error(format!(
                "accessor {id} component {index} outside reversible Q range"
            )));
        }
        let delta = (x - y).abs();
        self.total += 1;
        self.changed += usize::from(delta != ZERO);
        if delta > self.max {
            self.max = delta;
            self.worst = Some((id, index))
        }
        Ok(bits)
    }
    fn include(&mut self, local: &Self) {
        self.changed += local.changed;
        self.total += local.total;
        if local.max > self.max {
            self.max = local.max;
            self.worst = local.worst
        }
    }
    fn report(&self) -> Value {
        json!({"domain":"Q127.128 -> IEEE binary32 -> Q127.128","components":self.total,"rounded":self.changed,"max_absolute":self.max,"max_error_numerator":num_bigint::BigInt::from_signed_bytes_le(&self.max.0.to_le_bytes()).to_string(),"worst_accessor_component":self.worst})
    }
}
fn decode(raw: &[u8]) -> Result<Q> {
    let bits: [u8; 4] = raw.try_into().unwrap();
    let x = Q::decode_component(bits);
    if !x.is_finite() || x.encode_component() != bits && bits != [0, 0, 0, 128] {
        return Err(error(format!(
            "binary32 0x{:08x} not exactly representable in Q127.128",
            u32::from_le_bytes(bits)
        )));
    }
    Ok(x)
}
pub(crate) struct Package {
    pub(crate) files: Vec<(PathBuf, Vec<u8>)>,
    pub(crate) report: Value,
}
impl Package {
    fn new(path: &Path) -> Self {
        Self {
            files: vec![],
            report: json!({"output":path,"losses":[],"loss_ids":[],"counts":{}}),
        }
    }
    fn loss(&mut self, id: &str, msg: impl ToString) {
        let ids = self.report["loss_ids"].as_array_mut().unwrap();
        if !ids.iter().any(|v| v == id) {
            ids.push(json!(id));
        }
        push(&mut self.report["losses"], json!(msg.to_string()));
    }
    fn finish(mut self, path: &Path, data: Vec<u8>) -> Self {
        self.report["format"] = json!(ext(path).ok());
        self.report["bytes"] = json!(data.len());
        self.report["resources"] = json!(self.files.iter().map(|x| &x.0).collect::<Vec<_>>());
        self.files.push((path.into(), data));
        self
    }
    pub(crate) fn publish(self) -> Result<Value> {
        for (p, data) in self.files {
            atomic(&p, &data)?
        }
        Ok(self.report)
    }
}
pub(crate) fn load(path: &Path) -> Result<Vec<u8>> {
    load_with(path, &mut Inputs::default())
}
fn load_with(path: &Path, inputs: &mut Inputs) -> Result<Vec<u8>> {
    let bytes = inputs.read(path)?;
    match ext(path)? {
        "mgb" => Ok(bytes),
        "glb" | "gltf" => scene::import(path, &bytes, inputs),
        "obj" | "stl" | "ply" | "mobj" => static_mesh::import(path, &bytes, inputs),
        x => Err(unsupported(format!("scene input .{x}"))),
    }
}
// A GLB reader has already checked all references and indices. Keep that
// decoded header rather than parsing and checking a second MGB for the job.
fn open_validated(path: &Path, inputs: &mut Inputs) -> Result<Source> {
    if matches!(ext(path)?, "glb" | "gltf") {
        return scene::import_source(path, &inputs.read(path)?, inputs);
    }
    validated(load_with(path, inputs)?)
}
fn validated(bytes: Vec<u8>) -> Result<Source> {
    let src = Source::decode(bytes)?;
    scene::validate(&src)?;
    Ok(src)
}

pub(crate) fn native(
    bytes: Vec<u8>,
    project: &Path,
    path: &Path,
    options: crate::cli::ExportOptions,
) -> Result<Value> {
    let mut inputs = Inputs::tracked();
    let preset = options.preset.as_deref();
    let mut metadata = target::options(options.metadata.as_deref(), &mut inputs)?;
    let mut pkg = encode_scene(
        validated(bytes)?,
        path,
        preset,
        options.strict || options.dry_run,
        &mut metadata,
    )?;
    pkg.report["input"] = json!(project);
    if preset == Some("strataweave") {
        target::attach(&mut pkg, path, metadata, &mut inputs)?;
    }
    // An MCP project created with `new` may not yet have a file.
    let saved = project.try_exists().map_err(|e| Error::file(project, e))?;
    policy::deliver(
        pkg,
        inputs,
        saved.then_some(project),
        options.dry_run,
        options.strict,
        options.allow_loss,
    )
}
pub(crate) fn package(bytes: Vec<u8>, path: &Path) -> Result<Package> {
    package_with(bytes, path, None)
}
pub(crate) fn package_with(bytes: Vec<u8>, path: &Path, preset: Option<&str>) -> Result<Package> {
    encode_scene(validated(bytes)?, path, preset, false, &mut json!({}))
}
fn encode_scene(
    mut src: Source,
    path: &Path,
    preset: Option<&str>,
    inspect_images: bool,
    metadata: &mut Value,
) -> Result<Package> {
    let mut pkg = Package::new(path);
    let output = ext(path)?;
    if !matches!(output, "mgb" | "glb" | "gltf" | "obj" | "ply" | "stl") {
        return Err(unsupported(format!("scene output .{output}")));
    }
    if inspect_images && preset != Some("strataweave") {
        scene::decode_images(&src)?;
    }
    match preset {
        Some("strataweave") if output != "glb" => {
            return Err(error("strataweave requires GLB output"));
        }
        Some("strataweave") | None => {}
        Some(name) => texture::preset(&mut pkg, name, path, &src)?,
    }
    for k in [
        "scenes",
        "nodes",
        "meshes",
        "accessors",
        "materials",
        "skins",
        "animations",
        "images",
    ] {
        pkg.report["counts"][k] = json!(list(&src.doc, k)?.len());
    }
    scene::attributes_report(&src.doc, output, &mut pkg)?;
    if preset == Some("strataweave") {
        target::bindings(&mut src.doc, metadata, &mut pkg.report)?;
    }
    match output {
        "mgb" => Ok(pkg.finish(path, src.bytes)),
        "glb" | "gltf" => scene::export(src, path, pkg),
        _ => static_mesh::export(src, path, pkg),
    }
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Job {
    input: PathBuf,
    output: PathBuf,
    preset: Option<String>,
    metadata: Option<PathBuf>,
    #[serde(default)]
    operations: Vec<texture::Operation>,
    sample: Option<Sample>,
    compression: Option<String>,
}
fn prepare(j: Job, inputs: &mut Inputs, inspect_images: bool) -> Result<Package> {
    const TILE: &str = "<UDIM>";
    if j.metadata.is_some() && j.preset.as_deref() != Some("strataweave") {
        return Err(error("metadata requires preset strataweave"));
    }
    let name = j
        .input
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| error("input filename"))?;
    if let Some((prefix, suffix)) = name.split_once(TILE) {
        let output = j.output.to_str().ok_or_else(|| error("UDIM filename"))?;
        if suffix.contains(TILE) || output.matches(TILE).count() != 1 {
            return Err(error(
                "use one <UDIM> in the input filename and a matching output template",
            ));
        }
        let dir = j
            .input
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tiles = BTreeMap::new();
        for result in std::fs::read_dir(dir).map_err(error)? {
            let file = result.map_err(error)?.file_name();
            let Some(tail) = file.to_str().and_then(|s| s.strip_prefix(prefix)) else {
                continue;
            };
            let Some((id, rest)) = tail.split_at_checked(4) else {
                continue;
            };
            if rest.eq_ignore_ascii_case(suffix)
                && id.bytes().all(|b| b.is_ascii_digit())
                && id >= "1001"
                && tiles.insert(id.to_owned(), dir.join(&file)).is_some()
            {
                return Err(error(format!("duplicate UDIM {id}")));
            }
        }
        if tiles.is_empty() {
            return Err(error(format!("no tiles matching {name}")));
        }
        let mut group = Package::new(&j.output);
        group.report["input"] = json!(j.input);
        for (tile, path) in tiles {
            let mut job = j.clone();
            job.input = path;
            job.output = output.replace(TILE, &tile).into();
            for op in &mut job.operations {
                if let texture::Operation::PackOrm {
                    roughness,
                    metallic,
                } = op
                {
                    for p in [roughness, metallic] {
                        *p = p
                            .to_str()
                            .ok_or_else(|| error("UDIM path"))?
                            .replace(TILE, &tile)
                            .into()
                    }
                }
            }
            let mut part = prepare(job, inputs, inspect_images)?;
            part.report["udim"] = json!(tile);
            for id in part.report["loss_ids"].as_array().unwrap() {
                let ids = group.report["loss_ids"].as_array_mut().unwrap();
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            group.files.append(&mut part.files);
            push_array(&mut group.report, "tiles", part.report);
        }
        return Ok(group);
    }
    if j.output.to_string_lossy().contains(TILE) {
        return Err(error("output <UDIM> requires a matching input template"));
    }
    let mut metadata = target::options(j.metadata.as_deref(), inputs)?;
    let mut pkg = match ext(&j.input).unwrap_or("") {
        fmt if SCENES.contains(&fmt) && !j.input.is_dir() => {
            if !j.operations.is_empty() || j.sample.is_some() || j.compression.is_some() {
                return Err(error("texture options on scene job"));
            }
            let src = open_validated(&j.input, inputs)?;
            let mut p = encode_scene(
                src,
                &j.output,
                j.preset.as_deref(),
                inspect_images,
                &mut metadata,
            )?;
            p.report["units"]["input"] = json!(if matches!(fmt, "obj" | "ply" | "stl") {
                "unitless_assumed_metres"
            } else {
                "metres"
            });
            if matches!(ext(&j.input)?, "glb" | "gltf" | "obj" | "ply" | "stl") {
                p.report["input_precision"] = json!(
                    "decimal values rounded to Q127.128, signed zero normalized; inexact binary input rejected"
                );
            }
            if matches!(ext(&j.input)?, "obj" | "mobj" | "ply" | "stl") {
                p.loss("source_layout", "polygon triangulation and vertex indexing may change; source comments and file layout omitted");
            }
            p
        }
        _ if j.preset.is_some() => return Err(error("presets require a scene")),
        _ => texture::convert(&j, inputs)?,
    };
    pkg.report["input"] = json!(j.input);
    if j.preset.as_deref() == Some("strataweave") {
        target::attach(&mut pkg, &j.output, metadata, inputs)?;
    }
    Ok(pkg)
}
pub(crate) fn run(value: Value) -> Result<Value> {
    policy::run(value, None)
}
pub(crate) fn cli(args: &[String]) -> Result<Value> {
    match args {
        [file] => policy::run(strict_json(&read(file.as_ref())?)?, Some(file.as_ref())),
        [input, flag, output, rest @ ..] if flag == "-o" => {
            let mut request = json!({"jobs":[{"input":input,"output":output}]});
            let mut flags = rest.iter();
            while let Some(k) = flags.next() {
                let key = match k.as_str() {
                    "--preset" | "--metadata" if request["jobs"][0].get(&k[2..]).is_none() => {
                        request["jobs"][0][&k[2..]] = json!(
                            flags
                                .next()
                                .ok_or_else(|| error(format!("expected value for {k}")))?
                        );
                        continue;
                    }
                    "--dry-run" => "dry_run",
                    "--strict" => "strict",
                    "--allow-loss" => "allow_loss",
                    "--no-overwrite" | "--overwrite" => "overwrite",
                    "--atomic-batch" => "atomic_batch",
                    "--resume" => "resume",
                    "--verify-after-write" => "verify_after_write",
                    _ => return Err(error(format!("unexpected convert option {k}"))),
                };
                if request.get(key).is_some() {
                    return Err(error(format!("duplicate convert option {k}")));
                }
                request[key] = json!(k != "--no-overwrite");
            }
            Ok(run(request)?["results"][0].take())
        }
        _ => Err(error(
            "convert INPUT -o OUTPUT [--preset NAME] [--dry-run] [--strict] [--allow-loss] [--no-overwrite] [--atomic-batch] [--resume] [--verify-after-write] or exchange JOB.json",
        )),
    }
}
