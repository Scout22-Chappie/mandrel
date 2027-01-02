//! A synchronized intent record owns one staging tree per target directory.
//! P: preparing, no destination touched; C: committing, roll back in reverse;
//! D: all writes verified, only garbage collection remains. Never follow a
//! path from a journal unless it belongs to this freshly computed plan.
use super::*;
use std::io::{Seek, Write};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: PathBuf,
    old: Option<Stamp>,
    new: Stamp,
    reuse: bool,
}
pub(super) struct Transaction {
    pub id: String,
    log: PathBuf,
    roots: BTreeSet<PathBuf>,
}
fn move_new(from: &Path, to: &Path) -> Result<()> {
    // MoveFileW never replaces a concurrent writer's output. Both names
    // are on the same volume, and the HSTRINGs outlive the call.
    unsafe {
        MoveFileW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
        )
    }
    .map_err(|e| Error::file(to, e))
}
fn state(log: &mut File, phase: u8) -> Result<()> {
    log.rewind()
        .and_then(|()| log.write_all(&[phase]))
        .and_then(|()| log.sync_all())
        .map_err(error)
}
fn remove_file(path: &Path) -> Result<()> {
    if exists(path)? {
        fs::remove_file(path).map_err(|e| Error::file(path, e))?;
    }
    Ok(())
}
impl Transaction {
    pub fn new(files: &[Artifact]) -> Result<Self> {
        let paths: Vec<_> = files.iter().map(|f| &f.path).collect();
        let id = format!(
            "{:016x}",
            fingerprint(&serde_json::to_vec(&paths).map_err(error)?)
        );
        let log = paths[0].with_file_name(format!(".mandrel-exchange-{id}.journal"));
        let roots = paths.iter().map(|path| Self::root(path, &id)).collect();
        Ok(Self { id, log, roots })
    }
    fn root(path: &Path, id: &str) -> PathBuf {
        path.with_file_name(format!(".mandrel-exchange-{id}.stage"))
    }
    fn location(&self, path: &Path, which: &str) -> PathBuf {
        Self::root(path, &self.id)
            .join(which)
            .join(path.file_name().unwrap())
    }
    fn failure(&self, code: &'static str, cause: &Error, status: &str) -> Error {
        Error::new(code,format!("{}: {}",self.log.display(),cause.message)).details(json!({
            "journal":self.log,"rollback_status":status,"cause":cause,
            "suggestions":["Keep the original input and output set. Resolve filesystem conflicts and rerun with resume=true."]
        }))
    }
    fn cleanup(&self, entries: &[Entry]) -> Result<()> {
        for entry in entries {
            for which in ["new", "old"] {
                remove_file(&self.location(&entry.path, which))?;
            }
        }
        for root in &self.roots {
            for dir in [root.join("new"), root.join("old"), root.clone()] {
                if exists(&dir)? {
                    fs::remove_dir(&dir).map_err(|e| Error::file(&dir, e))?;
                }
            }
        }
        remove_file(&self.log)
    }
    fn restore(&self, entry: &Entry) -> Result<()> {
        if entry.reuse {
            return Ok(());
        }
        let path = &entry.path;
        let backup = self.location(path, "old");
        let staged = self.location(path, "new");
        if let Some(old) = entry.old {
            if !exists(&backup)? {
                // Either untouched or already restored in a previous attempt.
                if Stamp::file(path)? == old {
                    return Ok(());
                }
                return Err(Error::file(
                    path,
                    "backup missing and previous content changed",
                ));
            }
            if Stamp::file(&backup)? != old {
                return Err(Error::file(&backup, "backup fingerprint mismatch"));
            }
        } else if exists(&staged)? {
            return Ok(());
        }
        if exists(path)? {
            if Stamp::file(path)? != entry.new {
                return Err(Error::file(path, "refusing to remove changed output"));
            }
            remove_file(path)?;
        }
        if entry.old.is_some() {
            move_new(&backup, path)?;
        }
        Ok(())
    }
    fn rollback(&self, entries: &[Entry]) -> Result<()> {
        let mut failed = vec![];
        for entry in entries.iter().rev() {
            if let Err(e) = self.restore(entry) {
                failed.push(e.message);
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(Error::new("rollback_failed", failed.join("; ")))
        }
    }
    pub fn recover(&self, files: &[Artifact], resume: bool) -> Result<&'static str> {
        if !exists(&self.log)? {
            return Ok("not_needed");
        }
        if !resume {
            return Err(self.failure(
                "exchange_recovery",
                &error("interrupted or active exchange transaction"),
                "pending",
            ));
        }
        let recover = || -> Result<_> {
            let mut log = File::options()
                .read(true)
                .write(true)
                .open(&self.log)
                .map_err(error)?;
            log.try_lock().map_err(error)?;
            let mut raw = Vec::new();
            log.read_to_end(&mut raw).map_err(error)?;
            let (&phase, bytes) = raw
                .split_first()
                .ok_or_else(|| error("empty exchange journal"))?;
            let entries: Vec<Entry> = serde_json::from_slice(bytes).map_err(error)?;
            if entries.len() != files.len()
                || entries
                    .iter()
                    .zip(files)
                    .any(|(e, f)| e.path.as_os_str() != f.path.as_os_str() || e.new != f.stamp)
            {
                return Err(error(
                    "journal destinations or content differ from the computed plan",
                ));
            }
            for root in &self.roots {
                for dir in [root.clone(), root.join("old"), root.join("new")] {
                    if exists(&dir)? && !dir.is_dir() {
                        return Err(Error::file(&dir, "invalid stage directory"));
                    }
                }
            }
            let status = match phase {
                b'P' => "discarded_stage",
                b'C' => {
                    self.rollback(&entries)?;
                    state(&mut log, b'P')?;
                    "rolled_back"
                }
                b'D' => "finished_cleanup",
                _ => return Err(error("invalid exchange journal phase")),
            };
            self.cleanup(&entries)?;
            Ok(status)
        };
        recover().map_err(|e| self.failure("exchange_recovery", &e, "pending"))
    }
    fn stage(&self, files: &[Artifact]) -> Result<()> {
        for root in &self.roots {
            for dir in [root.clone(), root.join("new"), root.join("old")] {
                fs::create_dir(&dir).map_err(|e| Error::file(&dir, e))?;
            }
        }
        for f in files {
            let path = self.location(&f.path, "new");
            let mut file = File::create_new(&path).map_err(|e| Error::file(&path, e))?;
            file.write_all(&f.data)
                .and_then(|()| file.sync_all())
                .map_err(|e| Error::file(&path, e))?;
        }
        // Reopen only when the complete package is present: .gltf resolves
        // the staged .bin, and OBJ its generated MTL and image references.
        for f in files {
            verify(&self.location(&f.path, "new"), &f.data, true)?;
        }
        Ok(())
    }
    fn publish(&self, files: &[Artifact], entries: &[Entry], readback: bool) -> Result<()> {
        for e in entries.iter().filter(|e| !e.reuse) {
            if let Some(old) = e.old {
                let backup = self.location(&e.path, "old");
                move_new(&e.path, &backup)?;
                if Stamp::file(&backup)? != old {
                    return Err(Error::file(&backup, "output changed since preflight"));
                }
            }
            move_new(&self.location(&e.path, "new"), &e.path)?;
        }
        for f in files.iter().filter(|f| readback || f.reuse) {
            verify(&f.path, &f.data, false)?;
        }
        Ok(())
    }
    pub fn commit(&self, files: &[Artifact], readback: bool, overwrite: bool) -> Result<()> {
        for root in &self.roots {
            if exists(root)? {
                return Err(Error::file(root, "unowned exchange stage exists"));
            }
        }
        let mut entries = Vec::with_capacity(files.len());
        for f in files {
            let old = if !f.reuse && existing_file(&f.path)? {
                if !overwrite {
                    return Err(Error::file(&f.path, "output appeared after preflight"));
                }
                Some(Stamp::file(&f.path)?)
            } else {
                None
            };
            entries.push(Entry {
                path: f.path.clone(),
                old,
                new: f.stamp,
                reuse: f.reuse,
            });
        }
        let data = serde_json::to_vec(&entries).map_err(error)?;
        let mut log = File::create_new(&self.log).map_err(|e| Error::file(&self.log, e))?;
        log.try_lock().map_err(|e| Error::file(&self.log, e))?;
        let mut committing = false;
        let result = (|| {
            log.write_all(b"P")
                .and_then(|()| log.write_all(&data))
                .and_then(|()| log.sync_all())
                .map_err(|e| Error::file(&self.log, e))?;
            self.stage(files)?;
            state(&mut log, b'C')?;
            committing = true;
            self.publish(files, &entries, readback)?;
            state(&mut log, b'D')
        })();
        if let Err(cause) = result {
            if committing
                && let Err(e) = self.rollback(&entries).and_then(|()| state(&mut log, b'P'))
            {
                let err = Error::new(
                    "rollback_failed",
                    format!("{}; {}", cause.message, e.message),
                );
                return Err(self.failure("rollback_failed", &err, "pending"));
            }
            let rollback = if committing {
                "rolled_back"
            } else {
                "not_written"
            };
            self.cleanup(&entries)
                .map_err(|e| self.failure("exchange_cleanup", &e, rollback))?;
            return Err(Error::new(cause.code, &cause.message)
                .details(json!({"rollback_status":rollback,"cause":cause})));
        }
        self.cleanup(&entries)
            .map_err(|e| self.failure("exchange_cleanup", &e, "committed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_commit_recovers_backup_and_removes_new_output() {
        let dir = std::env::temp_dir().join(format!(
            "mandrel-journal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let original = b"prior bytes";
        let files: Vec<_> = ["existing.json", "new.json"]
            .into_iter()
            .map(|name| Artifact {
                path: dir.join(name),
                data: b"{}".to_vec(),
                stamp: Stamp::new(b"{}"),
                job: 0,
                reuse: false,
            })
            .collect();
        let tx = Transaction::new(&files).unwrap();
        fs::write(&files[0].path, original).unwrap();
        let entries: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(i, f)| Entry {
                path: f.path.clone(),
                old: (i == 0).then(|| Stamp::new(original)),
                new: f.stamp,
                reuse: false,
            })
            .collect();
        tx.stage(&files).unwrap();
        let mut log = File::create_new(&tx.log).unwrap();
        log.write_all(b"C").unwrap();
        log.write_all(&serde_json::to_vec(&entries).unwrap())
            .unwrap();
        log.sync_all().unwrap();
        drop(log);
        tx.publish(&files, &entries, true).unwrap();
        // Simulate a process exit before the committed marker. A later
        // user edit must not be removed by an unattended recovery attempt.
        fs::write(&files[1].path, b"user change").unwrap();
        assert!(tx.recover(&files, true).is_err());
        assert_eq!(read(&files[1].path).unwrap(), b"user change");
        assert_eq!(read(&files[0].path).unwrap(), original);
        fs::write(&files[1].path, &files[1].data).unwrap();
        assert_eq!(tx.recover(&files, true).unwrap(), "rolled_back");
        assert_eq!(read(&files[0].path).unwrap(), original);
        assert!(!files[1].path.exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
