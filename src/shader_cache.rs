//! Device-independent shader bytes. One writer per stripe, atomic publication,
//! bounded FIFO memory and disk stores. A disk hit is always disassembled.
use crate::digest::sha256 as digest;
use crate::{
    error::{Error, Result},
    perf,
};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

type Key = [u8; 32];
const ITEM: usize = 8 << 20;
const RAM: usize = 32 << 20;
const DISK: u64 = 256 << 20;

fn io(e: std::io::Error) -> Error {
    Error::new("shader_cache_io", e.to_string())
}

// Keep read-only handles without write/delete sharing while using a compiler
// identity. A new process hashes the actual binaries again, including DLLs.
struct Identity {
    path: PathBuf,
    _file: File,
    hash: Key,
}
fn identity(path: &Path) -> Result<Key> {
    static TOOLS: Mutex<Vec<Identity>> = Mutex::new(Vec::new());
    let mut tools = TOOLS.lock().expect("compiler identities");
    if let Some(tool) = tools.iter().find(|t| t.path == path) {
        return Ok(tool.hash);
    }
    let mut file = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|e| Error::file(path, e))?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).map_err(io)?;
    let hash = digest(&data)?;
    if tools.len() == 8 {
        tools.remove(0);
    }
    tools.push(Identity {
        path: path.into(),
        _file: file,
        hash,
    });
    Ok(hash)
}
fn key(fields: &[&[u8]], tools: &[&Path]) -> Result<Key> {
    let mut hashes = Vec::new();
    hashes.extend(digest(include_bytes!("shader_cache.rs"))?);
    hashes.extend((fields.len() as u64).to_le_bytes());
    for data in fields {
        hashes.extend(digest(data)?)
    }
    for path in tools {
        hashes.extend(identity(path)?)
    }
    digest(&hashes)
}
fn lock(path: &Path) -> Result<File> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| Error::file(path, e))?;
    f.lock().map_err(io)?;
    Ok(f)
}
fn checked(key: Key, data: &[u8]) -> Result<&[u8]> {
    if data.len() <= 64
        || data.len() > ITEM + 64
        || data[..32] != key
        || digest(&data[..data.len() - 32])? != data[data.len() - 32..]
    {
        return Err(Error::new(
            "shader_cache_integrity",
            "invalid shader cache entry, remove the affected .bin file",
        ));
    }
    Ok(&data[32..data.len() - 32])
}
fn publish(dir: &Path, path: &Path, key: Key, code: &[u8]) -> Result<()> {
    let _guard = lock(&dir.join("publish.lock"))?;
    let mut entries = Vec::new();
    let mut size = (code.len() + 64) as u64;
    for row in fs::read_dir(dir).map_err(io)? {
        let row = row.map_err(io)?;
        let name = row.file_name();
        if name
            .to_str()
            .and_then(|s| s.strip_suffix(".bin"))
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            let meta = row.metadata().map_err(io)?;
            size += meta.len();
            entries.push((meta.modified().map_err(io)?, row.path(), meta.len()));
        }
    }
    entries.sort_unstable();
    for (_, old, len) in entries {
        if size <= DISK {
            break;
        }
        fs::remove_file(old).map_err(io)?;
        size -= len;
    }
    let mut data = Vec::with_capacity(code.len() + 64);
    data.extend(key);
    data.extend(code);
    data.extend(digest(&data)?);
    let temp = dir.join("publish.tmp");
    let mut file = File::create(&temp).map_err(io)?;
    file.write_all(&data).map_err(io)?;
    file.sync_all().map_err(io)?;
    drop(file);
    fs::rename(temp, path).map_err(io)
}
type Entries = VecDeque<(Key, Vec<u8>)>;
static MEMORY: Mutex<Entries> = Mutex::new(VecDeque::new());
fn resident(k: Key) -> Option<Vec<u8>> {
    MEMORY
        .lock()
        .expect("shader bytes")
        .iter()
        .find(|e| e.0 == k)
        .map(|e| e.1.clone())
}
pub fn get(
    fields: &[&[u8]],
    tools: &[&Path],
    build: impl FnOnce() -> Result<Vec<u8>>,
    audit: impl FnOnce(&[u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    let k = key(fields, tools)?;
    // Only audited, immutable process-owned bytes can take this path.
    if let Some(code) = resident(k) {
        perf::event("shader_memory_hit", 1);
        return Ok(code);
    }
    static DIRECTORY: LazyLock<PathBuf> = LazyLock::new(|| {
        std::env::var_os("MANDREL_SHADER_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir)
                    .join("Mandrel/shaders")
            })
    });
    let dir = DIRECTORY.as_path();
    fs::create_dir_all(dir).map_err(io)?;
    let name = k.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let path = dir.join(format!("{name}.bin"));
    let _stripe = lock(&dir.join(format!("{}.lock", k[0] % 64)))?;
    if let Some(code) = resident(k) {
        perf::event("shader_memory_hit", 1);
        return Ok(code);
    }
    let code = match File::open(&path) {
        Ok(f) => {
            let mut data = Vec::new();
            f.take(ITEM as u64 + 65)
                .read_to_end(&mut data)
                .map_err(io)?;
            let bytes = checked(k, &data).map_err(|mut e| {
                e.message = format!("{}: {}", path.display(), e.message);
                e
            })?;
            audit(bytes)?;
            perf::event("shader_disk_hit", 1);
            bytes.to_vec()
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let _time = perf::span("shader_compile_ns");
            let code = build()?;
            audit(&code)?;
            if code.len() <= ITEM {
                publish(dir, &path, k, &code)?
            }
            code
        }
        Err(e) => return Err(Error::file(&path, e)),
    };
    if code.len() <= ITEM {
        let mut mem = MEMORY.lock().expect("shader bytes");
        let mut size = mem.iter().map(|e| e.1.len()).sum::<usize>() + code.len();
        while size > RAM || mem.len() >= 64 {
            size -= mem.pop_front().expect("nonempty").1.len();
        }
        mem.push_back((k, code.clone()));
    }
    Ok(code)
}

#[test]
fn perf_cache_integrity_and_identity() {
    let a = key(&[b"a", b"bc"], &[]).unwrap();
    let b = key(&[b"ab", b"c"], &[]).unwrap();
    assert_ne!(a, b);
    let mut data = a.to_vec();
    data.extend(b"payload");
    data.extend(digest(&data).unwrap());
    assert_eq!(checked(a, &data).unwrap(), b"payload");
    assert!(checked(b, &data).is_err());
    for i in 0..data.len() {
        let mut corrupt = data.clone();
        corrupt[i] ^= 1;
        assert!(checked(a, &corrupt).is_err());
    }
    assert!(checked(a, &data[..20]).is_err());
}
