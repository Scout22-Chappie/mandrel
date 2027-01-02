//! Build the complete output set from the real encoders, not filename
//! predictions. Files keep their final basenames inside per-directory stages.
use super::*;
use crate::material::{extend_fingerprint, fingerprint};
use policy::Batch;
use std::{
    fs::{self, File},
    io::Read,
    os::windows::{fs::MetadataExt, io::AsRawHandle},
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetDiskFreeSpaceExW, GetFileInformationByHandle, MoveFileW,
        },
    },
    core::HSTRING,
};
mod journal;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    bytes: u64,
    fingerprint: u64,
}
impl Stamp {
    fn new(data: &[u8]) -> Self {
        Self {
            bytes: data.len() as u64,
            fingerprint: fingerprint(data),
        }
    }
    fn file(path: &Path) -> Result<Self> {
        let mut f = File::open(path).map_err(|e| Error::file(path, e))?;
        let mut stamp = Self::new(&[]);
        let mut buf = [0; 65536];
        loop {
            let n = f.read(&mut buf).map_err(|e| Error::file(path, e))?;
            if n == 0 {
                return Ok(stamp);
            }
            stamp.bytes += n as u64;
            stamp.fingerprint = extend_fingerprint(stamp.fingerprint, &buf[..n]);
        }
    }
    fn report(self, path: &Path) -> Value {
        json!({"path":path,"bytes":self.bytes,"fingerprint":format!("{:016x}",self.fingerprint)})
    }
}

// Only batch conversions need dependency fingerprints. Studio open and
// verification use the same readers without hashing assets a second time.
#[derive(Default)]
pub(super) struct Inputs(Option<BTreeMap<PathBuf, Stamp>>);
impl Inputs {
    pub(super) fn tracked() -> Self {
        Self(Some(BTreeMap::new()))
    }
    pub(super) fn read(&mut self, path: &Path) -> Result<Vec<u8>> {
        let data = read(path)?;
        if let Some(files) = &mut self.0 {
            let digest = Stamp::new(&data);
            if files
                .insert(path.to_owned(), digest)
                .is_some_and(|old| old != digest)
            {
                return Err(Error::file(path, "input changed during conversion"));
            }
        }
        Ok(data)
    }
}

fn absolute(path: &Path) -> Result<PathBuf> {
    path.canonicalize().map_err(|e| Error::file(path, e))
}
fn key(path: &Path) -> String {
    path.as_os_str().to_string_lossy().to_lowercase()
}
fn destination(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or_else(|| Error::file(path, "output name"))?;
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    if name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*".contains(c))
        || matches!(stem.as_str(), "CON" | "AUX" | "PRN" | "NUL")
        || (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
        || name.to_ascii_lowercase().starts_with(".mandrel-exchange-")
    {
        return Err(Error::file(path, "invalid or reserved Windows output name"));
    }
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = absolute(parent)?;
    if !dir.is_dir() {
        return Err(Error::file(parent, "expected output directory"));
    }
    Ok(dir.join(name))
}
fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta)
            if meta.file_attributes()
                & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT.0
                != 0 =>
        {
            Err(Error::file(path, "refusing output reparse point"))
        }
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error::file(path, e)),
    }
}
fn existing_file(path: &Path) -> Result<bool> {
    if !exists(path)? {
        return Ok(false);
    }
    if !path.is_file() {
        return Err(Error::file(path, "output exists and is not a regular file"));
    }
    let f = File::open(path).map_err(|e| Error::file(path, e))?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: f stays live and info has storage for the complete result.
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut info) }
        .map_err(|e| Error::file(path, e))?;
    if info.nNumberOfLinks > 1 {
        return Err(Error::file(path, "refusing hard-linked output"));
    }
    Ok(true)
}
fn check_space(files: &[Artifact]) -> Result<()> {
    let mut volumes = BTreeMap::new();
    for file in files {
        let dir = file.path.parent().unwrap();
        let volume = dir.components().next().unwrap();
        let (_, total) = volumes.entry(volume).or_insert((dir, 0u64));
        *total = total.saturating_add(file.stamp.bytes.next_multiple_of(4096));
    }
    for (_, (dir, required)) in volumes {
        let mut free = 0;
        // SAFETY: dir is a valid NUL-terminated absolute path; free is writable.
        unsafe {
            GetDiskFreeSpaceExW(&HSTRING::from(dir.as_os_str()), Some(&mut free), None, None)
        }
        .map_err(|e| Error::file(dir, e))?;
        if free < required {
            return Err(Error::new(
                "exchange_space",
                format!("{}: need {required} bytes, {free} available", dir.display()),
            ));
        }
    }
    Ok(())
}
fn identical(path: &Path, data: &[u8]) -> Result<bool> {
    let mut file = File::open(path).map_err(|e| Error::file(path, e))?;
    if file.metadata().map_err(|e| Error::file(path, e))?.len() != data.len() as u64 {
        return Ok(false);
    }
    let mut buf = [0; 65536];
    for chunk in data.chunks(buf.len()) {
        file.read_exact(&mut buf[..chunk.len()])
            .map_err(|e| Error::file(path, e))?;
        if &buf[..chunk.len()] != chunk {
            return Ok(false);
        }
    }
    Ok(true)
}
fn verify(path: &Path, data: &[u8], decode: bool) -> Result<()> {
    if !identical(path, data)? {
        return Err(Error::new(
            "exchange_verification",
            format!("{}: byte mismatch", path.display()),
        ));
    }
    if decode {
        match ext(path)? {
            "bin" | "mtl" => {} // resolved and parsed through the primary asset
            "json" => {
                strict_json(data)?;
            }
            f if SCENES.contains(&f) => {
                let src = Source::open(path)?;
                if f == "mgb" {
                    scene::validate(&src)?;
                }
            }
            _ => {
                texture::load_image(path, &mut Inputs::default())?;
            }
        }
    }
    Ok(())
}
struct Artifact {
    path: PathBuf,
    data: Vec<u8>,
    stamp: Stamp,
    job: usize,
    reuse: bool,
}
#[derive(Default)]
pub(super) struct Plan {
    protected: BTreeSet<String>,
    outputs: BTreeSet<String>,
    failed_outputs: BTreeSet<String>,
    files: Vec<Artifact>,
    pub output_bytes: u64,
}
impl Plan {
    pub fn new(control: Option<&Path>) -> Result<Self> {
        let mut plan = Self::default();
        if let Some(path) = control {
            plan.protected.insert(key(&absolute(path)?));
        }
        Ok(plan)
    }
    // Do not silently consume a stale artifact when a producer failed and
    // continue_on_error was requested on an ordered pipeline.
    pub fn block_failed(&mut self, report: &Value) {
        let paths = std::iter::once(&report["output"]).chain(
            report["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| &v["path"]),
        );
        for name in paths.filter_map(Value::as_str) {
            if let Ok(path) = destination(Path::new(name)) {
                self.failed_outputs.insert(key(&path));
            }
        }
    }
    pub fn add(
        &mut self,
        batch: &Batch,
        job: usize,
        inputs: Inputs,
        files: Vec<(PathBuf, Vec<u8>)>,
        report: &mut Value,
    ) -> Result<()> {
        let mut dependencies = vec![];
        for (path, stamp) in inputs.0.unwrap() {
            let name = key(&absolute(&path)?);
            if batch.independent() && self.outputs.contains(&name) {
                return Err(Error::new(
                    "exchange_collision",
                    format!("{}: batch input collides with an output", path.display()),
                ));
            }
            if self.failed_outputs.contains(&name) {
                return Err(Error::file(&path, "input belongs to a failed job"));
            }
            self.protected.insert(name);
            dependencies.push(stamp.report(&path));
        }
        report["inputs"] = Value::Array(dependencies);
        let mut reserved = BTreeSet::new();
        let mut prepared = Vec::with_capacity(files.len());
        let mut total = 0u64;
        for (path, data) in files {
            let dest = destination(&path)?;
            let name = if exists(&dest)? {
                key(&absolute(&dest)?)
            } else {
                key(&dest)
            };
            if self.protected.contains(&name)
                || self.outputs.contains(&name)
                || !reserved.insert(name)
            {
                return Err(Error::new(
                    "exchange_collision",
                    format!(
                        "{}: output collides with an input or another output",
                        path.display()
                    ),
                ));
            }
            let stamp = Stamp::new(&data);
            total = total
                .checked_add(stamp.bytes)
                .ok_or_else(|| error("output size overflow"))?;
            push_array(report, "files", stamp.report(&path));
            let data = if batch.dry_run && !batch.resume {
                Vec::new()
            } else {
                data
            };
            prepared.push(Artifact {
                path: dest,
                data,
                stamp,
                job,
                reuse: false,
            });
        }
        report["total_bytes"] = json!(total);
        let bytes = self
            .output_bytes
            .checked_add(total)
            .ok_or_else(|| error("batch size overflow"))?;
        if batch.max_output_bytes.is_some_and(|limit| bytes > limit) {
            return Err(
                Error::new("exchange_budget", format!("output requires {bytes} bytes"))
                    .details(json!({"actual":bytes,"max_output_bytes":batch.max_output_bytes})),
            );
        }
        for name in reserved {
            self.failed_outputs.remove(&name);
            self.outputs.insert(name);
        }
        self.output_bytes = bytes;
        self.files.append(&mut prepared);
        Ok(())
    }
    pub fn deliver(&mut self, batch: &Batch, reports: &mut [Value]) -> Result<()> {
        let mut files = std::mem::take(&mut self.files);
        let staged =
            batch.atomic_batch || batch.verify_after_write || batch.resume || !batch.overwrite;
        let txn = journal::Transaction::new(&files)?;
        let recovery = txn.recover(&files, batch.resume && !batch.dry_run)?;
        for file in &mut files {
            if existing_file(&file.path)? {
                file.reuse = batch.resume && identical(&file.path, &file.data)?;
                if !file.reuse && !batch.overwrite {
                    return Err(Error::new(
                        "exchange_exists",
                        format!("{} already exists", file.path.display()),
                    ));
                }
                if !file.reuse
                    && file
                        .path
                        .metadata()
                        .map_err(|e| Error::file(&file.path, e))?
                        .permissions()
                        .readonly()
                {
                    return Err(Error::file(&file.path, "read-only output"));
                }
            }
        }
        let all_reused = files.iter().all(|f| f.reuse);
        if !all_reused {
            check_space(&files)?;
        }
        if !batch.dry_run {
            if all_reused {
                if batch.verify_after_write || batch.atomic_batch {
                    for file in &files {
                        verify(&file.path, &file.data, true)?;
                    }
                }
            } else if staged {
                txn.commit(&files, batch.verify_after_write, batch.overwrite)?;
            } else {
                for (i, file) in files.iter().enumerate() {
                    if let Err(e) = atomic(&file.path, &file.data) {
                        return Err(e.details(json!({"rollback_status":if i==0 {"not_written"} else {"earlier_files_retained"},
                            "published":files[..i].iter().map(|f|&f.path).collect::<Vec<_>>()})));
                    }
                }
            }
        }
        let mut written = BTreeSet::new();
        for file in &files {
            if !file.reuse {
                written.insert(file.job);
            }
        }
        for (i, report) in reports.iter_mut().enumerate() {
            let skipped = !written.contains(&i);
            report["status"] = json!(if batch.dry_run {
                "planned"
            } else if skipped {
                "skipped"
            } else {
                "written"
            });
            report["verification"] = json!(if batch.dry_run {
                "not_written"
            } else if batch.verify_after_write || staged && !all_reused || batch.atomic_batch {
                "verified"
            } else if skipped {
                "byte_identical"
            } else {
                "not_requested"
            });
            report["preflight"] = json!({"space":if all_reused{"not_required"}else{"available_at_preflight"},
                "max_output_bytes":batch.max_output_bytes,"overwrite":batch.overwrite,"byte_identical":skipped});
            if staged {
                report["transaction"] = json!({"id":txn.id,"recovery":recovery,"staged":!all_reused && !batch.dry_run,
                    "final_readback":batch.verify_after_write && !batch.dry_run});
            }
        }
        Ok(())
    }
}
