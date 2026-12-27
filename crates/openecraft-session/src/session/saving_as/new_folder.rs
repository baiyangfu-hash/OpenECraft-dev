//! The folder a Save as writes, as a file system for its job ([`NewFolder`]).

use openecraft_core::fsys::{Entry, FileSystem, Fs, Stat};
use openecraft_core::store::fold::Retry;
use openecraft_i18n::{io_error, tr_fmt};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The file system of the job: it notes what the job makes, refuses to change what somebody else made, and keeps the
/// manifest under another name until the project moves ([`NewFolder::finish`]). No program can open the folder before,
/// and [`NewFolder::clear`] removes what the job wrote and nothing else.
#[derive(Debug)]
pub(super) struct NewFolder {
    fs: Fs,
    manifest: PathBuf,
    aside: PathBuf,
    made: Mutex<Made>,
}

#[derive(Debug, Default)]
struct Made {
    /// The files, each with the hash of its content.
    files: HashMap<PathBuf, u64>,
    folders: Vec<PathBuf>,
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn occupied(path: &Path) -> io::Error {
    io::Error::new(ErrorKind::AlreadyExists, format!("{}: exists", path.display()))
}

impl NewFolder {
    pub(super) fn new(fs: Fs, manifest: &Path) -> NewFolder {
        let mut aside = manifest.as_os_str().to_owned();
        aside.push(".saving");
        NewFolder { fs, manifest: manifest.to_path_buf(), aside: aside.into(), made: Mutex::default() }
    }

    fn made(&self) -> MutexGuard<'_, Made> {
        self.made.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn at<'a>(&'a self, path: &'a Path) -> &'a Path {
        if path == self.manifest { &self.aside } else { path }
    }

    fn is_made(&self, path: &Path) -> bool {
        self.made().files.contains_key(path)
    }

    /// Whether nothing is at `path`; an error when that cannot be told.
    fn is_vacant(&self, path: &Path) -> io::Result<bool> {
        match self.fs.stat(path) {
            Ok(_) => Ok(false),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(self.fs.link_target(path).is_none()),
            Err(e) => Err(e),
        }
    }

    /// Notes the file `path` after a write of `bytes`; one that stopped half-way with the part that is there.
    fn note(&self, path: &Path, bytes: &[u8], written: io::Result<()>) -> io::Result<()> {
        match &written {
            Ok(()) => _ = self.made().files.insert(path.to_path_buf(), hash(bytes)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => {
                if let Some(part) = self.fs.read(path).ok().filter(|part| bytes.starts_with(part)) {
                    self.made().files.insert(path.to_path_buf(), hash(&part));
                }
            }
        }
        written
    }

    /// Makes the folder a project: the manifest gets its name, unless something has it by now.
    pub(super) fn finish(&self, retry: &Retry) -> Result<(), String> {
        let failed = |e: io::Error| tr_fmt!("Cannot write {}: {}", self.manifest.display(), io_error(&e));
        if !self.is_vacant(&self.manifest).map_err(failed)? {
            return Err(failed(occupied(&self.manifest)));
        }
        retry.run(|| self.fs.rename(&self.aside, &self.manifest)).map_err(failed)?;
        if let Some(dir) = self.manifest.parent() {
            _ = self.fs.flush(dir);
        }
        Ok(())
    }

    /// Removes the files the job wrote that still have its content, and the folders it made that are empty then.
    pub(super) fn clear(&self) {
        let Made { files, folders } = std::mem::take(&mut *self.made());
        for (path, written) in files {
            if self.fs.link_target(&path).is_none() && self.fs.read(&path).is_ok_and(|bytes| hash(&bytes) == written) {
                _ = self.fs.remove_file(&path);
            }
        }
        // Those inside others were made after them.
        for folder in folders.iter().rev() {
            if self.fs.list(folder).is_ok_and(|entries| entries.is_empty()) {
                _ = self.fs.remove_dir(folder);
            }
        }
    }
}

impl FileSystem for NewFolder {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.fs.read(self.at(path))
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let path = self.at(path);
        let written = if self.is_made(path) { self.fs.write(path, bytes) } else { self.fs.create_new(path, bytes) };
        self.note(path, bytes, written)
    }
    fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let path = self.at(path);
        self.note(path, bytes, self.fs.create_new(path, bytes))
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (self.at(from), self.at(to));
        if !self.is_made(to) && !self.is_vacant(to)? {
            return Err(occupied(to));
        }
        self.fs.rename(from, to)?;
        let mut made = self.made();
        let moved = |path: &Path| path.strip_prefix(from).ok().map(|rest| if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) });
        made.files = std::mem::take(&mut made.files).into_iter().filter(|(path, _)| path != to).map(|(path, hash)| (moved(&path).unwrap_or(path), hash)).collect();
        for folder in &mut made.folders {
            if let Some(new) = moved(folder) {
                *folder = new;
            }
        }
        Ok(())
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let path = self.at(path);
        if !self.is_made(path) && !self.is_vacant(path)? {
            return Err(occupied(path));
        }
        self.fs.remove_file(path)?;
        self.made().files.remove(path);
        Ok(())
    }
    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        if !self.made().folders.iter().any(|folder| folder == path) && !self.is_vacant(path)? {
            return Err(occupied(path));
        }
        self.fs.remove_dir(path)?;
        self.made().folders.retain(|folder| folder != path);
        Ok(())
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        // Held to the end: another thread of the job making the same folder waits.
        let mut made = self.made();
        let mut missing = Vec::new();
        for folder in path.ancestors().filter(|folder| !folder.as_os_str().is_empty()) {
            if !self.is_vacant(folder)? {
                break;
            }
            missing.push(folder.to_path_buf());
        }
        self.fs.create_dir_all(path)?;
        made.folders.extend(missing.into_iter().rev());
        Ok(())
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let mut entries = self.fs.list(dir)?;
        for entry in entries.iter_mut().filter(|entry| entry.path == self.aside) {
            entry.name = self.manifest.file_name().unwrap_or_default().to_string_lossy().into_owned();
            entry.path.clone_from(&self.manifest);
        }
        Ok(entries)
    }
    fn stat(&self, path: &Path) -> io::Result<Stat> {
        self.fs.stat(self.at(path))
    }
    fn flush(&self, path: &Path) -> io::Result<()> {
        self.fs.flush(self.at(path))
    }
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.fs.canonicalize(self.at(path))
    }
    fn link_target(&self, path: &Path) -> Option<PathBuf> {
        self.fs.link_target(self.at(path))
    }
    fn id(&self) -> u64 {
        self.fs.id()
    }
    fn hold(&self, path: &Path) -> io::Result<Box<dyn Send>> {
        let vacant = self.is_vacant(path)?;
        let held = self.fs.hold(path)?;
        if vacant && self.fs.exists(path) {
            self.made().files.insert(path.to_path_buf(), hash(&[]));
        }
        Ok(held)
    }
    fn try_hold(&self, path: &Path) -> io::Result<Option<Box<dyn Send>>> {
        let vacant = self.is_vacant(path)?;
        let held = self.fs.try_hold(path)?;
        if vacant && self.fs.exists(path) {
            self.made().files.insert(path.to_path_buf(), hash(&[]));
        }
        Ok(held)
    }
    fn is_held(&self, path: &Path) -> bool {
        self.fs.is_held(path)
    }
    fn nonce(&self) -> u64 {
        self.fs.nonce()
    }
    fn now(&self) -> std::time::SystemTime {
        self.fs.now()
    }
    fn barrier(&self) -> u64 {
        self.fs.barrier()
    }
    fn durable(&self, mark: u64) -> io::Result<bool> {
        self.fs.durable(mark)
    }
}
