//! Project files (`.oec`) that another program changed since this one read them: noticed by the hash of the content
//! before a save takes the place of the file, and not written over unless the user says so. What the other program wrote
//! is kept beside the file then. Project folders and split projects know their files themselves (`store`).

use crate::archive;
use crate::engine::journal::utc_time;
use crate::error_kind::{coded, ErrorKind};
use crate::fsys;
use openecraft_i18n::{io_error, tr_fmt};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A project file as this program last read or wrote it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenFile {
    path: PathBuf,
    /// BLAKE3 of the content.
    hash: String,
}

impl SeenFile {
    pub fn of(path: &Path, content: &[u8]) -> SeenFile {
        SeenFile { path: path.to_path_buf(), hash: hash(content) }
    }

    /// Whether this is the file `path`, also under another name of it.
    pub fn is_for(&self, path: &Path) -> bool {
        let real = |path: &Path| std::fs::canonicalize(path).ok();
        self.path == path || real(path).is_some_and(|path| real(&self.path) == Some(path))
    }
}

fn hash(content: &[u8]) -> String {
    blake3::hash(content).to_hex().to_string()
}

/// A project file after a save.
#[derive(Debug, PartialEq)]
pub struct Written {
    pub seen: SeenFile,
    /// Where the content another program had written is kept, which this save wrote over.
    pub kept: Option<PathBuf>,
    /// The file another program had removed is there again.
    pub gone: bool,
}

impl Written {
    /// What the user has to know of the save.
    pub fn note(&self) -> Option<String> {
        let name = self.seen.path.display();
        match &self.kept {
            Some(kept) => Some(tr_fmt!("{} was written over; what another program had written to it is kept in {}", name, kept.display())),
            None => self.gone.then(|| tr_fmt!("{} was gone, another program had removed or renamed it: it was written again", name)),
        }
    }
}

/// A look at the file: its content (none: it is not there) and what tells whether it changed after that.
struct Look {
    content: Option<Vec<u8>>,
    stat: Option<(u64, SystemTime)>,
}

fn stat(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn look(path: &Path) -> std::io::Result<Look> {
    let stat = stat(path);
    match std::fs::read(path) {
        Ok(content) => Ok(Look { content: Some(content), stat }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Look { content: None, stat: None }),
        Err(e) => Err(e),
    }
}

/// The error for the file `path` that another program changed.
fn changed(path: &Path) -> String {
    let when = stat(path).and_then(|(_, time)| time.duration_since(UNIX_EPOCH).ok()).map(|t| utc_time(t.as_millis() as u64));
    let when = when.and_then(|t| t.get(..16).map(|t| t.replace('T', " "))).unwrap_or_else(|| "?".into());
    coded(ErrorKind::ChangedElsewhere, tr_fmt!("{} was changed by another program ({} UTC) after it was opened here and was not written over", path.display(), when))
}

/// Writes the project file `path` (`fsys::save_file`). `seen`: the file as this program knows it, when `path` is the file
/// of the project; if another program changed it since, it is not written, an error of the kind
/// [`ErrorKind::ChangedElsewhere`], or with `overwrite` what that program wrote is kept beside it first. Without `seen` the
/// user chose the file to be written over. A file rewritten in a newer format is kept (D-R5). `before` runs once the file
/// may be written and before it is.
pub fn write(path: &Path, content: &[u8], seen: Option<&SeenFile>, overwrite: bool, before: impl FnOnce() -> Result<(), String>) -> Result<Written, String> {
    let cannot = |e: &std::io::Error| tr_fmt!("Cannot write {}: {}", path.display(), io_error(e));
    let seen = seen.filter(|seen| seen.is_for(path));
    let first = match look(path) {
        Ok(look) => look,
        Err(e) if seen.is_some() => return Err(tr_fmt!("Cannot read {}: {}", path.display(), io_error(&e))),
        Err(_) => Look { content: None, stat: None },
    };
    if let Some(now) = &first.content {
        archive::refuse_newer_file(now)?;
    }
    let others = |now: &Option<Vec<u8>>| seen.is_some_and(|seen| now.as_ref().is_some_and(|now| now != content && hash(now) != seen.hash));
    if others(&first.content) && !overwrite {
        return Err(changed(path));
    }
    before()?;
    let gone = seen.is_some() && first.content.is_none();
    let (mut kept, mut refused) = (None, None);
    let saved = fsys::save_file_if(path, content, |target| {
        if seen.is_none() {
            return Ok(());
        }
        // Changed while the new content was written.
        let now = if stat(target) == first.stat { first } else { look(target)? };
        if !others(&now.content) {
            return Ok(());
        }
        if !overwrite {
            refused = Some(changed(target));
            return Err(std::io::ErrorKind::Other.into());
        }
        kept = Some(fsys::keep_replaced(target, now.content.as_deref().unwrap_or_default())?);
        Ok(())
    });
    if let Err(e) = saved {
        return Err(refused.unwrap_or_else(|| cannot(&e)));
    }
    Ok(Written { seen: SeenFile::of(path, content), kept, gone })
}

#[cfg(test)]
mod tests;
