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
    let content: Content<Vec<Conflict>> = crate::finite::read_with_odd(&bytes).map_err(|e| failed(e.to_string()))?;
    Ok(content.conflicts)
}

/// Adds the conflicts `found` to those that wait in the folder `dir`: before the fold that counts their lines as done.
pub fn add(fs: &dyn FileSystem, dir: &Path, found: &[Conflict]) -> Result<(), String> {
    settle(fs, dir, &[], found)
}

/// Makes the conflicts `now` wait in the folder `dir` in place of `before`, those the session knew there; what another
/// program added stays. After the write that holds what was decided. The file goes with the last one.
pub fn settle(fs: &dyn FileSystem, dir: &Path, before: &[Conflict], now: &[Conflict]) -> Result<(), String> {
    let has = |list: &[Conflict], c: &Conflict| list.iter().any(|l| l.is(c));
    let there = read(fs, dir);
    let old = there.as_deref().unwrap_or_default();
    let mut all: Vec<Conflict> = old.iter().filter(|c| !has(before, c) || has(now, c)).cloned().collect();
    for c in now {
        if !has(&all, c) {
            all.push(Conflict { ours: None, ..c.clone() });
        }
    }
    if there.is_ok() && all.len() == old.len() && all.iter().all(|c| has(old, c)) { Ok(()) } else { write(fs, dir, &all) }
}

/// Makes `conflicts` those that wait in the folder `dir`. A file that cannot be read is kept beside it.
fn write(fs: &dyn FileSystem, dir: &Path, conflicts: &[Conflict]) -> Result<(), String> {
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
    let json = json(conflicts).map_err(|e| tr_fmt!("Cannot write {}: {}", path.display(), e))?;
    if let Some(parent) = path.parent() {
        fs.create_dir_all(parent).map_err(failed)?;
    }
    fs.save(&path, &json).map_err(failed)
}

/// The content of the file. A number an object holds that no file can is written too large for its field, as in a line of the
/// journal ([`crate::engine::journal::Line::to_json`]); an error when it would not come back.
fn json(conflicts: &[Conflict]) -> Result<Vec<u8>, String> {
    let content = Content { v: VERSION, conflicts };
    let plain = serde_json::to_vec(&content).map_err(|e| e.to_string())?;
    let Some(odd) = crate::finite::json_with_odd(&content) else { return Ok(plain) };
    let text = odd.to_string().into_bytes();
    let back: Content<Vec<Conflict>> = crate::finite::read_with_odd(&text).map_err(|e| e.to_string())?;
    if serde_json::to_vec(&back).is_ok_and(|back| back == plain) { Ok(text) } else { Err("it does not read back as written".into()) }
}

#[cfg(test)]
mod tests;
