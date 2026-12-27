//! Library items of the project sent back to a master library (roadmap 3.8 PR 3,
//! `docs/roadmap/plans/3-8-master-data-sync.md`): the mirror of a sync ([`super::library_sync`]). [`plan`] is
//! that rule with the master as the side that takes. Only an item newer in the project, or one the
//! master does not have, can be sent ([`Case::sendable`]); one that is newer in the master, changed on both sides or
//! removed on a side stays as it is there and is reported. An item is never removed from the master.
//!
//! [`send`] writes into another folder, so it is no undo step of the project. It holds [`LOCK`] in the
//! master's folder and reads the master under it: of two people who send at once the second one finds the
//! items of the first and is judged by them. Every file is written beside its place before the first one takes its
//! place, so a folder that cannot be written is left as it was. A file another program changed meanwhile ends the send.
//! The revisions follow the items into the master's `history/`, after them: a line without its item would make
//! the master look newer than the project.
//!
//! The master may be a project someone has open. Its save journal (`store::fold`) belongs to that program and is not
//! used here; it reads the files sent as those of any other program (`store::library_watch`).

use super::history::{self, Synced, Writer};
use super::library_sync::{self, Row, Side};
use crate::fsys::{self, FileSystem, Fs, Lock};
use crate::storage::canonical::canonical;
use crate::storage::library::{self, Item};
use crate::storage::{self, Files};
use openecraft_i18n::{io_error, tr, tr_fmt};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// The command of the entries a send leaves in the master's history.
pub const COMMAND: &str = "publish_library";
/// The lock file held in the master's folder while items are sent (not in git).
pub const LOCK: &str = "journal/library.lock";
/// How long the lock of another sender is waited for.
const WAIT: Duration = Duration::from_secs(3);
/// The age after which a lock counts as left by a program that stopped.
const STALE: Duration = Duration::from_secs(600);
/// The pause between two tries of a held lock.
const STEP: Duration = Duration::from_millis(50);
/// How often the place of a file is tried that another program (a virus scanner) holds for a moment.
const TRIES: u32 = 5;

/// The case of an item of the project towards the master.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Case {
    /// The project went on from the master's revision.
    Newer,
    /// The master does not have it.
    New,
    /// The master went on from the project's revision.
    NewerInMaster,
    BothChanged,
    /// Different on both sides and neither has revisions.
    NoHistory,
    /// The master removed it.
    RemovedInMaster,
    /// The project removed it; the master keeps it.
    RemovedInProject,
}

impl Case {
    pub fn sendable(self) -> bool {
        matches!(self, Case::Newer | Case::New)
    }

    /// The case of the row of a sync whose taking side is the master; none: nothing to send.
    fn of(case: library_sync::Case) -> Option<Case> {
        use library_sync::Case as Sync;
        Some(match case {
            Sync::SourceNewer => Case::Newer,
            Sync::New => Case::New,
            Sync::OlderInSource => Case::NewerInMaster,
            Sync::BothChanged => Case::BothChanged,
            Sync::NoHistory => Case::NoHistory,
            Sync::RemovedInProject => Case::RemovedInMaster,
            Sync::RemovedInSource => Case::RemovedInProject,
            Sync::Same | Sync::Pinned => return None,
        })
    }
}

/// One item of the project that is not the same in the master.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendRow {
    pub case: Case,
    /// The row of the sync with the master as the taking side: its `project_*` are the master's, its `source_*` the project's.
    pub row: Row,
}

impl SendRow {
    /// `<kind>:<key>`, of a standard other than General `<standard>:<kind>:<key>`.
    pub fn name(&self) -> String {
        self.row.name()
    }

    /// Sent when nothing is named: an item the master has in an older revision. A new one is named by the user, since a
    /// project holds items that are of no use to the others.
    pub fn by_default(&self) -> bool {
        self.case == Case::Newer && self.row.by_default
    }

    pub fn project_changed(&self) -> Option<&str> {
        self.row.source_changed.as_deref()
    }

    pub fn master_changed(&self) -> Option<&str> {
        self.row.project_changed.as_deref()
    }
}

/// What a send to a master would do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SendPlan {
    pub rows: Vec<SendRow>,
    /// The number of items that are the same on both sides.
    pub same: usize,
}

/// The rule of a send of the project's items to `master` ([`Case`]).
pub fn plan(project: &Side, master: &Side) -> SendPlan {
    let sync = library_sync::plan(master, project);
    let same = sync.rows.iter().filter(|r| r.case == library_sync::Case::Same).count();
    SendPlan { rows: sync.rows.into_iter().filter_map(|row| Some(SendRow { case: Case::of(row.case)?, row })).collect(), same }
}

/// What a send did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// The plan made under the lock.
    pub plan: SendPlan,
    /// The names of the items written.
    pub sent: BTreeSet<String>,
    /// What the user is told: items kept meanwhile, a history that could not be written.
    pub notes: Vec<String>,
}

/// The file of one item to send.
struct Change<'a> {
    row: &'a Row,
    /// The master's file of the item: its path and content.
    old: Option<(String, Vec<u8>)>,
    rel: String,
    content: Vec<u8>,
}

/// Sends the items `names` ([`SendRow::name`]; none: [`SendRow::by_default`]) of `project` to the master library in `dir`,
/// with a line of `writer` in its history. An item named that the master no longer lets in is kept and noted.
pub fn send(fs: &Fs, dir: &Path, project: &Side, names: Option<&BTreeSet<String>>, mut writer: Writer) -> Result<Sent, String> {
    storage::refuse_links(&**fs, dir, ["journal", history::DIR])?;
    let _lock = lock(fs, dir, &writer)?;
    let master = library_sync::side_of(&**fs, dir, project.standard())?;
    let mut done = Sent { plan: plan(project, &master), ..Sent::default() };
    let chosen = |r: &SendRow| r.case.sendable() && names.map_or_else(|| r.by_default(), |n| n.contains(&r.name()));
    let changes = changes(project, &master, done.plan.rows.iter().filter(|r| chosen(r)).map(|r| &r.row).collect())?;
    for row in done.plan.rows.iter().filter(|r| !r.case.sendable() && names.is_some_and(|n| n.contains(&r.name()))) {
        done.notes.push(tr_fmt!("{} was not sent: the master library has another state of it now", row.name()));
    }
    if changes.is_empty() {
        return Ok(done);
    }
    let written = write(&**fs, dir, &changes, &mut done.notes)?;
    let (mut old, mut new, mut synced) = (Vec::<Item>::new(), Vec::<Item>::new(), Vec::<Synced>::new());
    for c in &changes[..written] {
        old.extend(c.old.as_ref().and_then(|(rel, content)| library::item_of_file(rel, content)));
        new.extend(library::item_of_file(&c.rel, &c.content));
        synced.push(library_sync::synced(&master, project, c.row));
        done.sent.insert(c.row.name());
    }
    writer.sync_command = COMMAND;
    writer.note_sync(synced);
    writer.record(fs, dir, "library", history::revisions(&old, &new));
    writer.close();
    done.notes.extend(writer.take_notes().iter().map(history::Note::message));
    Ok(done)
}

/// Takes [`LOCK`], waiting a moment for another sender; an old one is taken over.
fn lock(fs: &Fs, dir: &Path, writer: &Writer) -> Result<Lock, String> {
    let path = dir.join(LOCK);
    let failed = |e: &std::io::Error| tr_fmt!("Nothing was sent: {} cannot be written ({})", fsys::display_path(dir), io_error(e));
    if let Some(parent) = path.parent() {
        fs.create_dir_all(parent).map_err(|e| failed(&e))?;
    }
    let holder = if writer.author.is_empty() { "OpenECraft" } else { &writer.author };
    let mut tried = Duration::ZERO;
    loop {
        match Lock::take(fs, &path, holder) {
            Ok(lock) => return Ok(lock),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed(&e)),
        }
        let modified = fs.stat(&path).ok().and_then(|s| s.modified).and_then(|m| m.duration_since(UNIX_EPOCH).ok());
        if modified.is_some_and(|m| u128::from((writer.now_ms)()) > m.as_millis() + STALE.as_millis()) {
            fs.remove_file(&path).map_err(|e| failed(&e))?;
            continue;
        }
        if tried >= WAIT {
            let holder = Lock::holder(&**fs, &path).unwrap_or_default();
            return Err(tr_fmt!("Nothing was sent: {} is sending library items to this master library right now ({}). Try again in a moment", holder, fsys::display_path(&path)));
        }
        std::thread::sleep(STEP);
        tried += STEP;
    }
}

/// The files of the items `rows` as the master gets them: under its own ID, in its own file unless the key changed.
fn changes<'a>(project: &Side, master: &Side, rows: Vec<&'a Row>) -> Result<Vec<Change<'a>>, String> {
    let of = |files: &Files| -> Vec<(Item, String, Vec<u8>)> { files.iter().filter_map(|(rel, content)| Some((library::item_of_file(rel, content)?, rel.clone(), content.clone()))).collect() };
    let theirs: BTreeMap<(String, String), (String, Vec<u8>)> = of(&project.files).into_iter().map(|(i, rel, content)| ((i.kind, i.key), (rel, content))).collect();
    let ours: BTreeMap<(String, String), (String, String, Vec<u8>)> = of(&master.files).into_iter().map(|(i, rel, content)| ((i.kind, i.id), (i.key, rel, content))).collect();
    let sent: BTreeSet<(&str, &str)> = rows.iter().filter_map(|r| Some((r.kind.as_str(), r.project_id.as_deref()?))).collect();
    let mut out: Vec<Change> = Vec::new();
    for row in &rows {
        if row.held_by.as_deref().is_some_and(|h| !sent.contains(&(row.kind.as_str(), h))) {
            return Err(tr_fmt!("{} cannot be sent: another item of the master library has this key (send that item too, or rename this one)", row.name()));
        }
        let (rel, content) = theirs.get(&(row.kind.clone(), row.key.clone())).ok_or_else(|| tr_fmt!("{} cannot be sent: the project keeps it in no file of its own (its key or file name is not unique)", row.name()))?;
        let old = row.project_id.as_ref().and_then(|id| ours.get(&(row.kind.clone(), id.clone())));
        let content = match &row.project_id {
            Some(id) if row.source_id.as_ref() != Some(id) => {
                let mut envelope: Value = serde_json::from_slice(content).map_err(|e| e.to_string())?;
                envelope["id"] = json!(id);
                canonical(&envelope)?
            }
            _ => content.clone(),
        };
        let rel = old.filter(|(key, ..)| *key == row.key).map_or(rel, |(_, rel, _)| rel).clone();
        out.push(Change { row, old: old.map(|(_, rel, content)| (rel.clone(), content.clone())), rel, content });
    }
    // The place of an item that stays is no place for another one; Windows and macOS compare names without case.
    let left: BTreeSet<String> = out.iter().filter_map(|c| c.old.as_ref()).map(|(rel, _)| rel.to_lowercase()).collect();
    let taken: BTreeSet<String> = master.files.keys().map(|rel| rel.to_lowercase()).filter(|rel| !left.contains(rel)).collect();
    if let Some(c) = out.iter().find(|c| taken.contains(&c.rel.to_lowercase())) {
        return Err(tr_fmt!("{} cannot be sent: another item of the master library has its file {}", c.row.name(), c.rel));
    }
    Ok(out)
}

/// Writes the files of `changes`: all beside their places first, then each into its place. Gives how many took theirs; an
/// error leaves every file as it was.
fn write(fs: &dyn FileSystem, dir: &Path, changes: &[Change], notes: &mut Vec<String>) -> Result<usize, String> {
    let failed = |path: &Path, e: &std::io::Error| tr_fmt!("Nothing was sent: {} cannot be written ({})", fsys::display_path(path), io_error(e));
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let made = stage(fs, dir, changes, &mut staged).map_err(|(path, e)| failed(&path, &e)).and_then(|()| unchanged(fs, dir, changes));
    if let Err(e) = made {
        clear(fs, &staged);
        return Err(e);
    }
    let mut written = 0;
    for (tmp, path) in &staged {
        if let Err(e) = place(fs, tmp, path) {
            clear(fs, &staged[written..]);
            if written == 0 {
                return Err(failed(path, &e));
            }
            notes.push(tr_fmt!("Only {} of {} items were sent: {} cannot be written ({})", written, changes.len(), fsys::display_path(path), io_error(&e)));
            break;
        }
        written += 1;
    }
    // The file of an item under its former key goes, unless another item has its place now.
    let places: BTreeSet<String> = changes[..written].iter().map(|c| c.rel.to_lowercase()).collect();
    for (rel, _) in changes[..written].iter().filter_map(|c| c.old.as_ref()).filter(|(rel, _)| !places.contains(&rel.to_lowercase())) {
        if let Err(e) = fs.remove_file(&dir.join(rel)) {
            notes.push(tr_fmt!("Cannot remove {}: {}", fsys::display_path(&dir.join(rel)), io_error(&e)));
        }
    }
    Ok(written)
}

/// Writes every file beside its place; `staged` names them with their places, also after an error.
fn stage(fs: &dyn FileSystem, dir: &Path, changes: &[Change], staged: &mut Vec<(PathBuf, PathBuf)>) -> Result<(), (PathBuf, std::io::Error)> {
    let nonce = fs.nonce();
    for c in changes {
        let path = fsys::written_path(fs, &dir.join(&c.rel));
        if let Some(parent) = path.parent() {
            fs.create_dir_all(parent).map_err(|e| (parent.to_path_buf(), e))?;
        }
        let mut tmp = path.clone().into_os_string();
        tmp.push(format!(".{nonce:016x}.tmp"));
        let tmp = PathBuf::from(tmp);
        staged.push((tmp.clone(), path.clone()));
        fs.create_new(&tmp, &c.content).and_then(|()| fs.flush(&tmp).or_else(|e| if fsys::flush_unsupported(&e) { Ok(()) } else { Err(e) })).map_err(|e| (path, e))?;
    }
    Ok(())
}

/// An error when a file is no longer as the plan read it: an open project of the master saved it, or a sync client.
fn unchanged(fs: &dyn FileSystem, dir: &Path, changes: &[Change]) -> Result<(), String> {
    let olds: BTreeMap<String, &Vec<u8>> = changes.iter().filter_map(|c| c.old.as_ref()).map(|(rel, content)| (rel.to_lowercase(), content)).collect();
    for rel in changes.iter().flat_map(|c| c.old.iter().map(|(rel, _)| rel).chain([&c.rel])) {
        let same = match (olds.get(&rel.to_lowercase()), fs.read(&dir.join(rel))) {
            (Some(old), Ok(now)) => **old == now,
            (None, Err(e)) => e.kind() == ErrorKind::NotFound,
            _ => false,
        };
        if !same {
            return Err(tr_fmt!("Nothing was sent: another program changed {} in the master library meanwhile. Try again", rel));
        }
    }
    Ok(())
}

/// Moves a file into its place, tried again while another program holds it.
fn place(fs: &dyn FileSystem, tmp: &Path, path: &Path) -> std::io::Result<()> {
    let mut wait = Duration::from_millis(20);
    for _ in 1..TRIES {
        match fs.rename(tmp, path) {
            Err(e) if e.kind() != ErrorKind::NotFound => std::thread::sleep(wait),
            done => return done,
        }
        wait *= 2;
    }
    fs.rename(tmp, path)
}

fn clear(fs: &dyn FileSystem, staged: &[(PathBuf, PathBuf)]) {
    for (tmp, _) in staged {
        let _ = fs.remove_file(tmp);
    }
}

/// The two sides of a send of the items of `standard` of the project `prj` (in the folder `folder`) to the library in
/// `target` (a folder or a file in it): the master's folder, the project's side and the master's.
pub fn sides(fs: &dyn FileSystem, prj: &crate::model::Project, folder: Option<&Path>, target: &Path, standard: &str) -> Result<(PathBuf, Side, Side), String> {
    let sides = library_sync::sides(fs, prj, folder, target, standard)?;
    let place = |dir: &Path| fs.canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if folder.is_some_and(|own| place(own) == place(&sides.0)) {
        return Err(tr("The project cannot send its library items to its own folder").to_string());
    }
    Ok(sides)
}

/// The answer of the tool `publish_library`: every item that is not the same on both sides with whether it was sent (in
/// a dry run: would be).
pub fn answer(plan: &SendPlan, target: &Path, dry_run: bool, sent: &dyn Fn(&SendRow) -> bool, notes: &[String]) -> Value {
    let rows: Vec<Value> = plan
        .rows
        .iter()
        .map(|r| {
            let mut v = json!({ "name": r.name(), "kind": r.row.kind, "key": r.row.key, "case": r.case, "project_changed": r.project_changed(), "master_changed": r.master_changed(), "sent": sent(r) });
            if let Some(key) = &r.row.project_key {
                v["master_key"] = json!(key);
            }
            v
        })
        .collect();
    let count = rows.iter().filter(|r| r["sent"] == true).count();
    json!({ "target": fsys::display_path(target), "dry_run": dry_run, "sent": count, "kept": rows.len() - count, "same": plan.same, "items": rows, "notes": notes })
}

#[cfg(test)]
mod tests;
