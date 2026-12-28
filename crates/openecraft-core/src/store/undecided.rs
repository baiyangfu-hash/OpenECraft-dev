//! The conflicts of a project folder the user has not decided yet ([`crate::engine::replay::Conflict`]): a file of its own
//! beside the journal, written when they are found, before the fold that counts their lines as done. They outlast a crash,
//! and a version that does not know the file neither applies nor removes them.

use crate::engine::replay::Conflict;
use crate::fsys::FileSystem;
use openecraft_i18n::{io_error, tr_fmt};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

/// The file in the project folder.
pub const FILE: &str = "journal/undecided.json";
/// Where a file that cannot be read is kept.
const DAMAGED: &str = "journal/undecided.damaged.json";
/// The version of the content.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Content<C> {
    v: u32,
    conflicts: C,
}

/// The conflicts that wait in the folder `dir`. An error for a file that cannot be read.
pub fn read(fs: &dyn FileSystem, dir: &Path) -> Result<Vec<Conflict>, String> {
    let path = dir.join(FILE);
    let failed = |e: String| tr_fmt!("Cannot read {}: {}", path.display(), e);
    match fs.stat(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Ok(s) if s.is_special => return Err(failed(io::ErrorKind::InvalidData.to_string())),
        _ => {}
    }
    let bytes = fs.read(&path).map_err(|e| failed(io_error(&e)))?;
    let content: Content<Vec<Conflict>> = serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string()))?;
    Ok(content.conflicts)
}

/// Makes `conflicts` those that wait in the folder `dir`; the file goes with the last one. One that cannot be read is kept
/// beside it.
pub fn write(fs: &dyn FileSystem, dir: &Path, conflicts: &[Conflict]) -> Result<(), String> {
    let path = dir.join(FILE);
    let failed = |e: io::Error| tr_fmt!("Cannot write {}: {}", path.display(), io_error(&e));
    if fs.exists(&path) && read(fs, dir).is_err() {
        fs.rename(&path, &dir.join(DAMAGED)).map_err(failed)?;
    }
    if conflicts.is_empty() {
        return match fs.remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(failed(e)),
            _ => Ok(()),
        };
    }
    let json = serde_json::to_vec(&Content { v: VERSION, conflicts }).map_err(|e| tr_fmt!("Cannot write {}: {}", path.display(), e))?;
    if let Some(parent) = path.parent() {
        fs.create_dir_all(parent).map_err(failed)?;
    }
    fs.save(&path, &json).map_err(failed)
}

#[cfg(test)]
mod tests;
