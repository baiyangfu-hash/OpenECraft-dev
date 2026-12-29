//! A copy of a project that holds numbers no file can (`model::unreadable`): of the open project, whose save is refused, or
//! of a project file, archive or folder that cannot be opened. The original is only read.

use crate::model::unreadable::copy::{Damaged, Missing};
use crate::error_kind::{coded, ErrorKind};
use crate::model::Project;
use crate::projects;
use crate::signoff;
use crate::storage::Joined;
use openecraft_i18n::tr_fmt;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A project to copy without the numbers that are missing.
pub struct Rescue {
    damaged: Damaged,
    /// The project of files, which name the embedded files.
    joined: Option<Joined>,
    /// The manifest of the project folder the project is in.
    folder: Option<PathBuf>,
    /// The program that makes the copy, unless it is a person ([`Rescue::by_program`]).
    program: Option<String>,
}

impl Rescue {
    /// The copy is made by the program `name`: what it enters is judged as a step of it ([`signoff::settle_file`]). A released
    /// revision, an approval or a signature over a number that is missing is left to a person, and what the safety checks
    /// work with is recorded as changed by the program.
    pub fn by_program(self, name: String) -> Rescue {
        Rescue { program: Some(name), ..self }
    }

    /// Of the open project; none when it can be saved.
    pub fn of_project(prj: &Project) -> Result<Option<Rescue>, String> {
        Ok(Damaged::of_project(prj)?.map(|damaged| Rescue { damaged, joined: None, folder: None, program: None }))
    }

    /// Of the project at `path`; none when it opens and can be saved, an error when it is damaged in another way.
    pub fn of_path(path: &Path) -> Result<Option<Rescue>, String> {
        if crate::store::is_split_index(path) || crate::store::layout::is_manifest(path) {
            return Rescue::read(path, &[]);
        }
        Rescue::read(path, &std::fs::read(path).map_err(|e| tr_fmt!("Cannot read {}: {}", path.display(), openecraft_i18n::io_error(&e)))?)
    }

    /// [`Rescue::of_path`] of a project file or archive with the content `bytes`; a folder is read from the disk.
    pub fn read(path: &Path, bytes: &[u8]) -> Result<Option<Rescue>, String> {
        let folder = crate::store::is_split_index(path) || crate::store::layout::is_manifest(path);
        let (error, joined) = match crate::storage::broken(|| if folder { projects::peek_path(path) } else { projects::read_file(path, bytes) }) {
            Ok((prj, ..)) => return Rescue::of_project(&prj),
            Err(failed) => failed,
        };
        let damaged = match &joined {
            Some(joined) => joined.reading(|| Damaged::of_file(&joined.text)),
            // A project file; files that cannot be put together are damaged in another way.
            None if folder => return Err(error),
            None => Damaged::of_file(&String::from_utf8_lossy(bytes)),
        };
        let folder = crate::store::layout::is_manifest(path).then(|| path.to_path_buf());
        Ok(damaged.map_err(|_| error)?.map(|damaged| Rescue { damaged, joined, folder, program: None }))
    }

    /// The numbers that are missing.
    pub fn missing(&self) -> &[Missing] {
        &self.damaged.missing
    }

    /// Those a value has to be given for.
    pub fn asked(&self) -> Vec<&Missing> {
        self.damaged.asked()
    }

    /// Writes the copy as the new project `to` ([`Damaged::copy`]) and returns what stands in it for the missing numbers.
    pub fn write(&self, values: &BTreeMap<String, f64>, by: &str, date: &str, to: &Path) -> Result<Vec<String>, String> {
        if to.exists() {
            return Err(tr_fmt!("{} exists already: choose a new file for the copy", to.display()));
        }
        let (prj, lines) = self.copy(values, by, date)?;
        projects::write_new(to, &prj, &crate::archive::ArchiveOptions { date: date.into(), ..Default::default() }, &[])?;
        // Nobody is told of a copy that does not open.
        projects::peek_path(to).map_err(|e| tr_fmt!("The copy {} cannot be opened: {}", to.display(), e))?;
        Ok(lines)
    }

    /// The copy, and what stands in it for the missing numbers.
    pub fn copy(&self, values: &BTreeMap<String, f64>, by: &str, date: &str) -> Result<(Project, Vec<String>), String> {
        let copy = || {
            let (mut prj, lines) = self.damaged.copy(values, by, date)?;
            if let Some(program) = &self.program {
                signoff::settle_file(&self.damaged.original()?, &mut prj, program, date).map_err(|why| coded(ErrorKind::Refused, tr_fmt!("{}. A person makes this copy in the editor (File › Rescue copy)", why)))?;
            }
            Ok::<_, String>((prj, lines))
        };
        let (mut prj, lines) = match &self.joined {
            Some(joined) => joined.reading(copy)?,
            None => copy()?,
        };
        if let Some(manifest) = &self.folder {
            crate::store::layout::fill_revisions(&crate::fsys::Native, manifest, &mut prj);
            // A copy elsewhere has no other place to read them from.
            if let Some(r) = prj.revisions.iter().find(|r| (!r.snapshot.is_empty() && r.pages.0.is_empty()) || (!r.project_snapshot.is_empty() && r.project.is_default())) {
                return Err(tr_fmt!("The revision {} cannot be read: a copy would lack it. Put back its files first.", r.name));
            }
        }
        Ok((prj, lines))
    }
}

#[cfg(test)]
mod tests;
