//! Library items of the project sent back to a master library (roadmap 3.8 PR 3,
//! `docs/roadmap/plans/3-8-master-data-sync.md`): the mirror of a sync ([`super::library_sync`]). [`plan`] is
//! that rule with the master as the side that takes. Only an item newer in the project, or one the
//! master does not have, can be sent ([`Case::sendable`]); one that is newer in the master, changed on both sides or
//! removed on a side stays as it is there and is reported. An item is never removed from the master.
//!
//! What a sync takes for newer is not enough here, since the master is everybody's: a state the master had before
//! ([`Case::Earlier`]: an undone sync) and an item changed outside the master's history are sent only when named, and
//! nothing is sent while the history or a folder of the master cannot be read whole ([`SendPlan::unsure`]) or the
//! master is a project of another file format ([`fits`]).
//!
//! [`send`] writes into another folder, so it is no undo step of the project. It holds [`LOCK`] in the
//! master's folder and reads the master under it: of two people who send at once the second one finds the
//! items of the first and is judged by them. Every file is written beside its place before the first one takes its
//! place, so a folder that cannot be written is left as it was; right before each takes its place the lock and the file
//! there are looked at again. An item takes the file of another one only after that one is in its new file ([`order`]);
//! for items that swap their files the contents before are kept beside them ([`KEPT`]) until all are in place.
//! The revisions follow the items into the master's `history/`, after them: a line without its item would make
//! the master look newer than the project. Lines a stopped send left out are added by the next one.
//!
//! The master may be a project someone has open. Its save journal (`store::fold`) belongs to that program and is not
//! used here; it reads the files sent as those of any other program (`store::library_watch`).

use super::history::{self, Entry, Synced, Writer};
use super::layout::{self, Manifest, FOLDER_LAYOUT};
use super::library_sync::{self, Row, Side};
use crate::fsys::{self, FileSystem, Fs, Lock};
use crate::storage::canonical::canonical;
use crate::storage::library::{self, Item};
use crate::storage::{self, Files};
use openecraft_i18n::{io_error, tr, tr_fmt};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The command of the entries a send leaves in the master's history.
pub const COMMAND: &str = "publish_library";
/// The lock file held in the master's folder while items are sent (not in git).
pub const LOCK: &str = "journal/library.lock";
/// The end of the names of the files a send writes beside their places: its own, so that the next send can remove those a
/// stopped one left without touching the temporary files of other programs.
const TMP: &str = ".send.tmp";
/// The end of the names of the contents kept while items swap their files. Never removed by another send.
const KEPT: &str = ".kept.tmp";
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
    /// The project went back to a state the master had and went on from (an undone sync, an edit taken back).
    #[serde(rename = "earlier_state")]
    Earlier,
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
        matches!(self, Case::Newer | Case::Earlier | Case::New)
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
    /// The master's state is in no revision of its history: changed by hand, by an older version or from a copy.
    pub outside: bool,
    /// Why the item cannot be sent although its case could.
    pub blocked: Option<String>,
}

impl SendRow {
    /// `<kind>:<key>`, of a standard other than General `<standard>:<kind>:<key>`.
    pub fn name(&self) -> String {
        self.row.name()
    }

    pub fn sendable(&self) -> bool {
        self.case.sendable() && self.blocked.is_none()
    }

    /// Sent when nothing is named: an item the master has in an older revision. A new one is named by the user, since a
    /// project holds items that are of no use to the others; so are those that take a state of the master away
    /// ([`SendRow::warning`]).
    pub fn by_default(&self) -> bool {
        self.case == Case::Newer && self.row.by_default && self.blocked.is_none() && !self.outside
    }

    /// What the user has to know before the item is sent.
    pub fn warning(&self) -> Option<String> {
        if !self.sendable() {
            None
        } else if self.outside {
            Some(tr_fmt!("{} was changed in the master library outside its history (by hand, by an older version or from a copy): sending it overwrites that state", self.name()))
        } else {
            (self.case == Case::Earlier).then(|| tr_fmt!("{}: the master library had this state before and went on from it. Sending it takes the item back for everyone", self.name()))
        }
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
    /// Why nothing can be sent now: what cannot be read of the master could be a newer state.
    pub unsure: Option<String>,
}

/// The rule of a send of the project's items to `master` ([`Case`]).
pub fn plan(project: &Side, master: &Side) -> SendPlan {
    let sync = library_sync::plan(master, project);
    let same = sync.rows.iter().filter(|r| r.case == library_sync::Case::Same).count();
    let mut gaps = master.history.check(&[]);
    gaps.extend(master.unlisted.clone());
    let unsure = (!gaps.is_empty()).then(|| tr_fmt!("Nothing can be sent: the master library cannot be read whole, and what is missing could be a newer state ({})", gaps.join("; ")));
    let filed: BTreeSet<(String, String)> = project.files.iter().filter_map(|(rel, content)| library::item_of_file(rel, content)).map(|i| (i.kind, i.key)).collect();
    let row = |row: Row| {
        let mut case = Case::of(row.case)?;
        let chain = row.project_id.as_ref().map(|id| master.history.chain(&row.kind, id)).unwrap_or_default();
        if case == Case::Newer && row.source_hash.as_deref().is_some_and(|hash| chain.contains(hash)) {
            case = Case::Earlier;
        }
        let there = master.items.iter().find(|i| i.kind == row.kind && Some(&i.id) == row.project_id.as_ref());
        let outside = there.is_some_and(|i| master.history.of(i).outside);
        let no_file = || (!filed.contains(&(row.kind.clone(), row.key.clone()))).then(|| tr_fmt!("{} cannot be sent: the project keeps it in no file of its own (its key or file name is not unique)", row.name()));
        let blocked = if case.sendable() { unsure.clone().or_else(no_file) } else { None };
        Some(SendRow { case, outside, blocked, row })
    };
    SendPlan { rows: sync.rows.into_iter().filter_map(row).collect(), same, unsure }
}

/// The names of the items a send of `names` (none: [`SendRow::by_default`]) would write, and what the user is told of them.
pub fn preview(project: &Side, master: &Side, plan: &SendPlan, names: Option<&BTreeSet<String>>) -> (BTreeSet<String>, Vec<String>) {
    let mut notes = Vec::new();
    let changes = select(project, master, plan, names, &mut notes);
    (changes.iter().map(|c| c.row.name()).collect(), notes)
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

impl Change<'_> {
    /// The place it takes, as Windows and macOS compare names: without case.
    fn place(&self) -> String {
        self.rel.to_lowercase()
    }

    /// The place it had.
    fn former(&self) -> Option<String> {
        self.old.as_ref().map(|(rel, _)| rel.to_lowercase())
    }
}

/// Sends the items `names` ([`SendRow::name`]; none: [`SendRow::by_default`]) of `project` to the master library in `dir`,
/// with a line of `writer` in its history. An item named that the master no longer lets in is kept and noted.
pub fn send(fs: &Fs, dir: &Path, project: &Side, names: Option<&BTreeSet<String>>, mut writer: Writer) -> Result<Sent, String> {
    storage::refuse_links(&**fs, dir, ["journal", history::DIR])?;
    let lock = lock(fs, dir, &writer)?;
    fits(&**fs, dir)?;
    let mut done = Sent::default();
    leftovers(&**fs, dir, project.standard(), &mut done.notes);
    // What a stopped send left may be why the folder cannot be read: told with the error.
    let master = library_sync::side_of(&**fs, dir, project.standard()).map_err(|e| [&[e][..], &done.notes].concat().join("; "))?;
    done.plan = plan(project, &master);
    for row in done.plan.rows.iter().filter(|r| !r.sendable() && names.is_some_and(|n| n.contains(&r.name()))) {
        match &row.blocked {
            // Told once, by the plan.
            Some(why) if done.plan.unsure.as_ref() == Some(why) => {}
            Some(why) => done.notes.push(why.clone()),
            None => done.notes.push(tr_fmt!("{} was not sent: the master library has another state of it now", row.name())),
        }
    }
    let changes = select(project, &master, &done.plan, names, &mut done.notes);
    let written = if changes.is_empty() { Vec::new() } else { write(&**fs, dir, &changes, &|| lock.held(), &mut done.notes)? };
    let (mut old, mut new, mut synced) = (Vec::<Item>::new(), Vec::<Item>::new(), Vec::<Synced>::new());
    for c in written.iter().map(|i| &changes[*i]) {
        old.extend(c.old.as_ref().and_then(|(rel, content)| library::item_of_file(rel, content)));
        new.extend(library::item_of_file(&c.rel, &c.content));
        synced.push(library_sync::synced(&master, project, c.row));
        done.sent.insert(c.row.name());
    }
    let mut entries = history::revisions(&old, &new);
    if done.plan.unsure.is_none() {
        let missing = missing_lines(project, &master);
        if !missing.is_empty() {
            done.notes.push(tr_fmt!("The missing history of {} library items was added to the master library", missing.len()));
        }
        for (entry, lines) in missing {
            entries.push(entry);
            synced.push(lines);
        }
    }
    writer.sync_command = COMMAND;
    writer.note_sync(synced);
    writer.record(fs, dir, "library", entries);
    writer.close();
    done.notes.extend(writer.take_notes().iter().map(history::Note::message));
    Ok(done)
}

/// The lines the master's history lacks of the items that are the same on both sides: a send that stopped between the
/// item and its lines. Without them a later sync takes the item for one changed on both sides.
fn missing_lines(project: &Side, master: &Side) -> Vec<(Entry, Synced)> {
    let has = |side: &Side, kind: &str, id: &str, hash: &str| side.history.revisions(kind, id).iter().any(|r| r.hash.as_deref() == Some(hash));
    let rows = library_sync::plan(master, project).rows;
    let missing = rows.iter().filter(|r| r.case == library_sync::Case::Same).filter_map(|r| {
        let (id, source, hash) = (r.project_id.as_ref()?, r.source_id.as_ref()?, r.source_hash.as_ref()?);
        if has(master, &r.kind, id, hash) || !has(project, &r.kind, source, hash) {
            return None;
        }
        let prev = master.history.revisions(&r.kind, id).last().and_then(|last| last.hash.clone()).into_iter().collect();
        let key = r.project_key.as_ref().unwrap_or(&r.key).clone();
        let entry = Entry { standard: r.standard.clone(), kind: r.kind.clone(), id: id.clone(), key, hash: Some(hash.clone()), prev };
        Some((entry, library_sync::synced(master, project, r)))
    });
    missing.collect()
}

/// Refuses a master that is a project of another file format than this version writes: the programs that still read an
/// older one take its files for what they were in that format and would misread the items; a newer one has a form this
/// version does not know. A folder without a manifest states no format.
fn fits(fs: &dyn FileSystem, dir: &Path) -> Result<(), String> {
    let cannot_read = |path: &Path, e: &io::Error| tr_fmt!("Cannot read {}: {}", fsys::display_path(path), io_error(e));
    for entry in fs.list(dir).map_err(|e| cannot_read(dir, &e))?.into_iter().filter(|e| !e.stat.is_dir && layout::is_manifest(&e.path)) {
        let bytes = fs.read(&entry.path).map_err(|e| cannot_read(&entry.path, &e))?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| tr_fmt!("Not a valid project file: {}", format!("{}: {e}", fsys::display_path(&entry.path))))?;
        let own = (FOLDER_LAYOUT, crate::model::FORMAT);
        if manifest.layout > own.0 || manifest.format > own.1 {
            return Err(tr_fmt!("Nothing can be sent: the master library {} was written by a newer version", fsys::display_path(&entry.path)));
        }
        if (manifest.layout, manifest.format) != own {
            return Err(tr_fmt!("Nothing can be sent: the master library {} has an older file format, and older programs that still read it would misread the items. Open it with this version and save it first", fsys::display_path(&entry.path)));
        }
    }
    Ok(())
}

/// Removes the files a stopped send left beside their places and names the contents it kept ([`KEPT`]). Under the lock:
/// no other send is writing.
fn leftovers(fs: &dyn FileSystem, dir: &Path, standard: &str, notes: &mut Vec<String>) {
    let mut stack = vec![dir.join(library::DIR).join(standard)];
    while let Some(at) = stack.pop() {
        for entry in fs.list(&at).unwrap_or_default() {
            if entry.stat.is_dir {
                stack.push(entry.path);
            } else if entry.name.ends_with(TMP) {
                let _ = fs.remove_file(&entry.path);
            } else if let Some((place, _)) = entry.name.strip_suffix(KEPT).and_then(|n| n.rsplit_once('.')) {
                notes.push(tr_fmt!("{} holds the former content of {}, kept by a send that was stopped: compare them, then remove it", fsys::display_path(&entry.path), place));
            }
        }
    }
}

/// `path` with the number of this send and `end` after its name.
fn beside(path: &Path, nonce: u64, end: &str) -> PathBuf {
    let mut name = path.to_path_buf().into_os_string();
    name.push(format!(".{nonce:016x}{end}"));
    PathBuf::from(name)
}

/// Takes [`LOCK`], waiting a moment for another sender; an old one is taken over.
fn lock(fs: &Fs, dir: &Path, writer: &Writer) -> Result<Lock, String> {
    let path = dir.join(LOCK);
    let failed = |e: &io::Error| tr_fmt!("Nothing was sent: {} cannot be written ({})", fsys::display_path(dir), io_error(e));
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
        // Looked at once: a lock that is not old now does not become so while it is waited for.
        if tried.is_zero() && left_behind(&**fs, &path) {
            fs.remove_file(&path).map_err(|e| failed(&e))?;
        } else if tried >= WAIT {
            let holder = Lock::holder(&**fs, &path).unwrap_or_default();
            return Err(tr_fmt!("Nothing was sent: {} is sending library items to this master library right now ({}). Try again in a moment", holder, fsys::display_path(&path)));
        } else {
            std::thread::sleep(STEP);
        }
        tried += STEP;
    }
}

/// Whether the lock file `path` is older than [`STALE`] by the clock of the disk or server it is on, which dates a file
/// made now: the clock of this computer may be wrong. The lock is read again at the end, so that one another waiter
/// took over meanwhile is not taken for the old one.
fn left_behind(fs: &dyn FileSystem, path: &Path) -> bool {
    let dated = |path: &Path| fs.stat(path).ok().and_then(|s| s.modified);
    let (Ok(before), Some(made)) = (fs.read(path), dated(path)) else { return false };
    let probe = beside(path, fs.nonce(), TMP);
    if fs.create_new(&probe, b"").is_err() {
        return false;
    }
    let now = dated(&probe);
    let _ = fs.remove_file(&probe);
    let old = now.and_then(|now| now.duration_since(made).ok()).is_some_and(|age| age > STALE);
    old && dated(path) == Some(made) && fs.read(path).is_ok_and(|now| now == before)
}

/// The items `names` (none: [`SendRow::by_default`]) as the master gets them. One that has no place there is left out and
/// noted, the others go.
fn select<'a>(project: &Side, master: &Side, plan: &'a SendPlan, names: Option<&BTreeSet<String>>, notes: &mut Vec<String>) -> Vec<Change<'a>> {
    let chosen: Vec<&SendRow> = plan.rows.iter().filter(|r| r.sendable() && names.map_or_else(|| r.by_default(), |n| n.contains(&r.name()))).collect();
    let (ours, theirs) = (filed(&master.files), filed(&project.files));
    let mut out: Vec<Change> = Vec::new();
    for r in chosen {
        match change(&ours, &theirs, &r.row) {
            Ok(c) => {
                notes.extend(r.warning());
                out.push(c);
            }
            Err(why) => notes.push(why),
        }
    }
    // One left out keeps its file and key, which others may have counted on.
    while let Some((i, why)) = no_place(master, &out) {
        out.remove(i);
        notes.push(why);
    }
    out
}

/// The items of `files` with their paths and contents.
fn filed(files: &Files) -> Vec<(Item, &String, &Vec<u8>)> {
    files.iter().filter_map(|(rel, content)| Some((library::item_of_file(rel, content)?, rel, content))).collect()
}

/// The file of the item `row` as the master gets it: under its own ID, in its own file unless the key changed.
fn change<'a>(ours: &[(Item, &String, &Vec<u8>)], theirs: &[(Item, &String, &Vec<u8>)], row: &'a Row) -> Result<Change<'a>, String> {
    let (_, rel, content) = theirs.iter().find(|(i, ..)| i.kind == row.kind && i.key == row.key).ok_or_else(|| tr_fmt!("{} cannot be sent: the project keeps it in no file of its own (its key or file name is not unique)", row.name()))?;
    let old = ours.iter().find(|(i, ..)| i.kind == row.kind && Some(&i.id) == row.project_id.as_ref());
    let content = match &row.project_id {
        Some(id) if row.source_id.as_ref() != Some(id) => {
            let mut envelope: Value = serde_json::from_slice(content).map_err(|e| e.to_string())?;
            envelope["id"] = json!(id);
            canonical(&envelope)?
        }
        _ => content.to_vec(),
    };
    let rel = old.filter(|(i, ..)| i.key == row.key).map_or(rel, |(_, rel, _)| rel).to_string();
    Ok(Change { row, old: old.map(|(_, rel, content)| (rel.to_string(), content.to_vec())), rel, content })
}

/// The first of `changes` whose key or file an item of the master has that stays, or another one sent.
fn no_place(master: &Side, changes: &[Change]) -> Option<(usize, String)> {
    let sent: BTreeSet<(&str, &str)> = changes.iter().filter_map(|c| Some((c.row.kind.as_str(), c.row.project_id.as_deref()?))).collect();
    let left: BTreeSet<String> = changes.iter().filter_map(Change::former).collect();
    let taken: BTreeSet<String> = master.files.keys().map(|rel| rel.to_lowercase()).filter(|rel| !left.contains(rel)).collect();
    changes.iter().enumerate().find_map(|(i, c)| {
        let place = c.place();
        if c.row.held_by.as_deref().is_some_and(|h| !sent.contains(&(c.row.kind.as_str(), h))) {
            Some((i, tr_fmt!("{} cannot be sent: another item of the master library has this key (send that item too, or rename this one)", c.row.name())))
        } else if taken.contains(&place) || c.former().as_ref() != Some(&place) && changes.iter().enumerate().any(|(j, d)| j != i && d.place() == place) {
            Some((i, tr_fmt!("{} cannot be sent: another item of the master library has its file {}", c.row.name(), c.rel)))
        } else {
            None
        }
    })
}

/// The order `changes` take their places in: one that goes into the file of another only after that one. Those that wait
/// for each other in a circle (a swap) are one group.
fn order(changes: &[Change]) -> Vec<Vec<usize>> {
    let owner: BTreeMap<String, usize> = changes.iter().enumerate().filter_map(|(i, c)| Some((c.former()?, i))).collect();
    let mut left: BTreeSet<usize> = (0..changes.len()).collect();
    let mut out = Vec::new();
    while let Some(first) = left.first().copied() {
        // Each waits for one at most: the way ends at one that waits for none, or comes back to itself.
        let mut way = vec![first];
        let group = loop {
            let at = way[way.len() - 1];
            match owner.get(&changes[at].place()).copied().filter(|next| *next != at && left.contains(next)) {
                None => break vec![at],
                Some(next) => match way.iter().position(|i| *i == next) {
                    Some(start) => break way.split_off(start),
                    None => way.push(next),
                },
            }
        };
        for i in &group {
            left.remove(i);
        }
        out.push(group);
    }
    out
}

/// The files of the master while a send writes them: what each place has to hold, and the files of the send beside them.
struct Places<'a> {
    fs: &'a dyn FileSystem,
    dir: &'a Path,
    changes: &'a [Change<'a>],
    /// The content of every place as this send read or wrote it last; none: no file.
    holds: BTreeMap<String, Option<&'a [u8]>>,
    nonce: u64,
}

/// Why a file did not take its place.
type Stop = (PathBuf, String);

/// Writes the files of `changes`: all beside their places first, then each into its place. Gives those that took theirs;
/// an error leaves every file as it was.
fn write(fs: &dyn FileSystem, dir: &Path, changes: &[Change], held: &dyn Fn() -> bool, notes: &mut Vec<String>) -> Result<Vec<usize>, String> {
    let mut holds: BTreeMap<String, Option<&[u8]>> = changes.iter().map(|c| (c.place(), None)).collect();
    holds.extend(changes.iter().filter_map(|c| c.old.as_ref()).map(|(rel, content)| (rel.to_lowercase(), Some(content.as_slice()))));
    let mut places = Places { fs, dir, changes, holds, nonce: fs.nonce() };
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let failed = |(path, why): Stop| tr_fmt!("Nothing was sent: {} cannot be written ({})", fsys::display_path(&path), why);
    let made = places.stage(&mut staged).map_err(failed).and_then(|()| places.unchanged());
    if let Err(e) = made {
        clear(fs, staged.iter().map(|(tmp, _)| tmp));
        return Err(e);
    }
    let mut written: Vec<usize> = Vec::new();
    let mut stopped = None;
    for group in order(changes) {
        if let Err(stop) = places.group(&group, &staged, held, notes) {
            stopped = Some(stop);
            break;
        }
        written.extend(&group);
        places.leave_former(&written, false, notes);
    }
    clear(fs, staged.iter().enumerate().filter(|(i, _)| !written.contains(i)).map(|(_, (tmp, _))| tmp));
    places.leave_former(&written, true, notes);
    match stopped {
        Some(stop) if written.is_empty() => Err(failed(stop)),
        Some((path, why)) => {
            notes.push(tr_fmt!("Only {} of {} items were sent: {} cannot be written ({})", written.len(), changes.len(), fsys::display_path(&path), why));
            Ok(written)
        }
        None => Ok(written),
    }
}

impl Places<'_> {
    /// Writes every file beside its place; `staged` names them with their places, also after an error.
    fn stage(&self, staged: &mut Vec<(PathBuf, PathBuf)>) -> Result<(), Stop> {
        for c in self.changes {
            let path = fsys::written_path(self.fs, &self.dir.join(&c.rel));
            if let Some(parent) = path.parent() {
                self.fs.create_dir_all(parent).map_err(|e| (parent.to_path_buf(), io_error(&e)))?;
            }
            let tmp = beside(&path, self.nonce, TMP);
            staged.push((tmp.clone(), path.clone()));
            create(self.fs, &tmp, &c.content).map_err(|e| (path, io_error(&e)))?;
        }
        Ok(())
    }

    /// Whether the place `rel` holds what this send last read or wrote there.
    fn as_read(&self, rel: &str) -> bool {
        match (self.holds.get(&rel.to_lowercase()).copied().flatten(), self.fs.read(&self.dir.join(rel))) {
            (Some(content), Ok(now)) => content == now,
            (None, Err(e)) => e.kind() == ErrorKind::NotFound,
            _ => false,
        }
    }

    /// An error when a file is no longer as the plan read it: an open project of the master saved it, or a sync client.
    fn unchanged(&self) -> Result<(), String> {
        let mut rels = self.changes.iter().flat_map(|c| c.old.iter().map(|(rel, _)| rel).chain([&c.rel]));
        match rels.find(|rel| !self.as_read(rel)) {
            Some(rel) => Err(tr_fmt!("Nothing was sent: another program changed {} in the master library meanwhile. Try again", rel)),
            None => Ok(()),
        }
    }

    /// Puts the files of `group` ([`order`]) into their places, all or, after an error, none.
    fn group(&mut self, group: &[usize], staged: &[(PathBuf, PathBuf)], held: &dyn Fn() -> bool, notes: &mut Vec<String>) -> Result<(), Stop> {
        // In a circle each takes the file of the next before that one has its own: the contents stay beside them.
        let mut kept: Vec<PathBuf> = Vec::new();
        if group.len() > 1 {
            for (rel, content) in group.iter().filter_map(|i| self.changes[*i].old.as_ref()) {
                let path = beside(&self.dir.join(rel), self.nonce, KEPT);
                kept.push(path.clone());
                if let Err(e) = create(self.fs, &path, content) {
                    clear(self.fs, kept.iter());
                    return Err((path, io_error(&e)));
                }
            }
        }
        let before = self.holds.clone();
        let mut placed: Vec<usize> = Vec::new();
        for i in group {
            if let Err(why) = self.place(*i, &staged[*i], held) {
                if self.put_back(&placed, &before) {
                    clear(self.fs, kept.iter());
                } else {
                    let paths: Vec<String> = kept.iter().map(|p| fsys::display_path(p).to_string()).collect();
                    notes.push(tr_fmt!("Library items of the master library could not be put back: their former contents are in {}", paths.join(", ")));
                }
                self.holds = before;
                return Err((staged[*i].1.clone(), why));
            }
            placed.push(*i);
        }
        clear(self.fs, kept.iter());
        Ok(())
    }

    /// Moves the file of the change `i` into its place, tried again while another program holds it. The lock and the
    /// files it takes the place of are looked at right before.
    fn place(&mut self, i: usize, (tmp, path): &(PathBuf, PathBuf), held: &dyn Fn() -> bool) -> Result<(), String> {
        let c = &self.changes[i];
        let mut wait = Duration::from_millis(20);
        let mut tries = 0;
        loop {
            if !held() {
                return Err(tr("another sender took over the lock").to_string());
            }
            if !self.as_read(&c.rel) {
                return Err(tr("another program changed it").to_string());
            }
            let Err(e) = self.fs.rename(tmp, path) else { break };
            // A share may lose the answer of a move it made.
            let there = self.fs.read(path);
            if there.as_ref().is_ok_and(|now| *now == c.content) {
                let _ = self.fs.remove_file(tmp);
                break;
            }
            tries += 1;
            if tries >= TRIES || e.kind() == ErrorKind::NotFound && there.is_ok() {
                return Err(io_error(&e));
            }
            std::thread::sleep(wait);
            wait *= 2;
        }
        self.holds.insert(c.place(), Some(&c.content));
        Ok(())
    }

    /// Gives the places of the changes `placed` their contents `before` back, those that still hold what was sent.
    fn put_back(&self, placed: &[usize], before: &BTreeMap<String, Option<&[u8]>>) -> bool {
        let back = |i: &usize| {
            let c = &self.changes[*i];
            let path = self.dir.join(&c.rel);
            let Some(content) = before.get(&c.place()).copied().flatten() else { return false };
            let tmp = beside(&path, self.nonce, TMP);
            let moved = self.as_read(&c.rel) && create(self.fs, &tmp, content).and_then(|()| self.fs.rename(&tmp, &path)).is_ok();
            if !moved {
                let _ = self.fs.remove_file(&tmp);
            }
            moved || self.fs.read(&path).is_ok_and(|now| now == content)
        };
        placed.iter().map(back).fold(true, |all, one| all && one)
    }

    /// Removes the files the items `written` had under their former keys, unless another item has the place now or, before
    /// the `last` one is written, is going to take it.
    fn leave_former(&mut self, written: &[usize], last: bool, notes: &mut Vec<String>) {
        let taken: BTreeSet<String> = self.changes.iter().enumerate().filter(|(i, _)| !last || written.contains(i)).map(|(_, c)| c.place()).collect();
        for (rel, _) in written.iter().filter_map(|i| self.changes[*i].old.as_ref()) {
            let place = rel.to_lowercase();
            if taken.contains(&place) || self.holds.get(&place).is_none_or(Option::is_none) {
                continue;
            }
            let path = self.dir.join(rel);
            let removed = if self.as_read(rel) { self.fs.remove_file(&path).map_err(|e| io_error(&e)) } else { Err(tr("another program changed it").to_string()) };
            if let Err(why) = removed {
                notes.push(tr_fmt!("Cannot remove {}: {}", fsys::display_path(&path), why));
            }
            // Told once.
            self.holds.insert(place, None);
        }
    }
}

/// Makes the file `path` and hands it to the disk.
fn create(fs: &dyn FileSystem, path: &Path, content: &[u8]) -> io::Result<()> {
    fs.create_new(path, content)?;
    fs.flush(path).or_else(|e| if fsys::flush_unsupported(&e) { Ok(()) } else { Err(e) })
}

fn clear<'a>(fs: &dyn FileSystem, files: impl Iterator<Item = &'a PathBuf>) {
    for path in files {
        let _ = fs.remove_file(path);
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
    fits(fs, &sides.0)?;
    Ok(sides)
}

/// The answer of the tool `publish_library`: every item that is not the same on both sides with whether it was sent (in
/// a dry run: would be).
pub fn answer(plan: &SendPlan, target: &Path, dry_run: bool, sent: &BTreeSet<String>, notes: &[String]) -> Value {
    let rows: Vec<Value> = plan
        .rows
        .iter()
        .map(|r| {
            let mut v = json!({ "name": r.name(), "kind": r.row.kind, "key": r.row.key, "case": r.case, "project_changed": r.project_changed(), "master_changed": r.master_changed(), "sent": sent.contains(&r.name()) });
            if let Some(key) = &r.row.project_key {
                v["master_key"] = json!(key);
            }
            if r.outside {
                v["outside_history"] = json!(true);
            }
            if let Some(why) = r.blocked.as_ref().filter(|why| plan.unsure.as_ref() != Some(why)) {
                v["blocked"] = json!(why);
            }
            v
        })
        .collect();
    let count = rows.iter().filter(|r| r["sent"] == true).count();
    let notes: Vec<&String> = plan.unsure.iter().chain(notes).collect();
    json!({ "target": fsys::display_path(target), "dry_run": dry_run, "sent": count, "kept": rows.len() - count, "same": plan.same, "items": rows, "notes": notes })
}

#[cfg(test)]
mod tests;
