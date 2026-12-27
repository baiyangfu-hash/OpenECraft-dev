use super::*;
use crate::engine::Origin;
use crate::fsys::{Entry, MemoryFs, Stat};
use crate::model::symlib::UserSymbol;
use crate::model::Project;
use crate::sample::demo_project;
use crate::store::history::Name;
use crate::store::layout::ProjectFolderStore;
use crate::store::{Changeset, ProjectStore};
use crate::working_copy::Computer;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const GENERAL: &str = library::STANDARD;

/// A memory file system that refuses to make files below `library/` whose path ends with `refused` while `on`: their
/// content beside the place with `at_once`, else the move into it.
#[derive(Debug)]
struct Refusing {
    inner: Arc<MemoryFs>,
    refused: &'static str,
    at_once: bool,
    on: AtomicBool,
}

impl Refusing {
    fn check(&self, path: &Path, refused: bool) -> io::Result<()> {
        let path = path.to_string_lossy().replace('\\', "/");
        if refused && self.on.load(Ordering::SeqCst) && path.contains(self.refused) {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

impl FileSystem for Refusing {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.inner.read(path)
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write(path, bytes)
    }
    fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.check(path, self.at_once)?;
        self.inner.create_new(path, bytes)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.check(to, !self.at_once)?;
        self.inner.rename(from, to)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }
    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_dir(path)
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir_all(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        self.inner.list(dir)
    }
    fn stat(&self, path: &Path) -> io::Result<Stat> {
        self.inner.stat(path)
    }
    fn flush(&self, path: &Path) -> io::Result<()> {
        self.inner.flush(path)
    }
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.canonicalize(path)
    }
    fn id(&self) -> u64 {
        self.inner.id()
    }
}

/// Copies of one project folder with the symbols `user:x` and `user:y`: the master and those of two people.
struct Folders {
    memory: Arc<MemoryFs>,
    fs: Fs,
    rec: Arc<Mutex<Computer>>,
    root: PathBuf,
}

impl Folders {
    fn new(name: &str) -> Folders {
        let memory = MemoryFs::shared();
        let fs: Fs = memory.clone();
        let root = PathBuf::from(format!("/mem/send-{name}"));
        let mut prj = demo_project();
        for key in ["user:x", "user:y"] {
            prj.symbols.push(UserSymbol { key: key.into(), name: key.into(), ..Default::default() });
        }
        let f = Folders { memory, fs, rec: Arc::default(), root };
        ProjectFolderStore::create_in(&f.fs, &f.manifest("master"), &prj).unwrap();
        for to in ["ann", "ben"] {
            for p in f.memory.files() {
                if let Ok(rel) = p.strip_prefix(f.dir("master")) {
                    let target = f.dir(to).join(rel);
                    f.fs.create_dir_all(target.parent().unwrap()).unwrap();
                    f.fs.write(&target, &f.memory.read(&p).unwrap()).unwrap();
                }
            }
        }
        f
    }

    fn dir(&self, who: &str) -> PathBuf {
        self.root.join(who)
    }

    fn manifest(&self, who: &str) -> PathBuf {
        self.dir(who).join("Plant.oecproj")
    }

    fn load(&self, who: &str) -> Project {
        ProjectFolderStore::open_in(&self.fs, &self.manifest(who)).unwrap().load().unwrap().project
    }

    fn writer(&self, who: &str) -> Writer {
        let mut w = Writer::new(Origin::Cli, Name::Session(who.into())).with_record(self.rec.clone());
        w.now_ms = || 1_000;
        w.author = who.into();
        w
    }

    /// An edit of the folder of `who`, saved with its revision.
    fn edit(&self, who: &str, f: impl FnOnce(&mut Project)) {
        let before = self.load(who);
        let mut after = before.clone();
        f(&mut after);
        after.follow_library_ids(&before);
        let mut store = ProjectFolderStore::open_in(&self.fs, &self.manifest(who)).unwrap();
        store.load().unwrap();
        store.commit_with(&Changeset::between(Some(&before), &after).unwrap(), Some(&mut self.writer(who))).unwrap();
    }

    fn rename(&self, who: &str, key: &str, name: &str) {
        self.edit(who, |p| p.symbols.iter_mut().find(|s| s.key == key).unwrap().name = name.into());
    }

    fn sides(&self, who: &str) -> (Side, Side) {
        let (dir, ours, theirs) = sides(&*self.fs, &self.load(who), Some(&self.dir(who)), &self.dir("master"), GENERAL).unwrap();
        assert_eq!(dir, self.dir("master"));
        (ours, theirs)
    }

    fn case(&self, who: &str, key: &str) -> Option<Case> {
        let (ours, theirs) = self.sides(who);
        plan(&ours, &theirs).rows.iter().find(|r| r.row.key == key).map(|r| r.case)
    }

    fn send(&self, who: &str, names: &[&str]) -> Result<Sent, String> {
        self.send_on(&self.fs, who, names)
    }

    fn send_on(&self, fs: &Fs, who: &str, names: &[&str]) -> Result<Sent, String> {
        let names: BTreeSet<String> = names.iter().map(|n| n.to_string()).collect();
        send(fs, &self.dir("master"), &self.sides(who).0, (!names.is_empty()).then_some(&names), self.writer(who))
    }

    /// The files of the master, without the lock and record files of the journal folder.
    fn master_files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        self.memory.files().into_iter().filter(|p| p.starts_with(self.dir("master"))).map(|p| (p.clone(), self.memory.read(&p).unwrap())).collect()
    }
}

fn name(prj: &Project, key: &str) -> Option<String> {
    prj.symbols.iter().find(|s| s.key == key).map(|s| s.name.clone())
}

#[test]
fn a_newer_item_reaches_the_master_with_its_revisions_and_another_project_from_there() {
    let f = Folders::new("newer");
    f.rename("ann", "user:x", "X 1");
    f.rename("ann", "user:x", "X 2");
    assert_eq!(f.case("ann", "user:x"), Some(Case::Newer));
    let done = f.send("ann", &[]).unwrap();
    assert_eq!((done.sent, done.notes), (BTreeSet::from(["symbol:user:x".to_string()]), Vec::<String>::new()));
    let master = f.load("master");
    assert_eq!((name(&master, "user:x").as_deref(), name(&master, "user:y").as_deref()), (Some("X 2"), Some("user:y")));

    // Both revisions, then the entry of the send in the name of the sender.
    let id = library::items(&master).unwrap().items.into_iter().find(|i| i.key == "user:x").unwrap().id;
    let history = history::library(&*f.fs, &f.dir("master"));
    let revisions = history.revisions("symbol", &id);
    assert_eq!(revisions.len(), 3, "{revisions:?}");
    let last = revisions.last().unwrap();
    assert_eq!((last.command.as_str(), last.author.as_str()), (COMMAND, "ann"));
    assert!(!f.fs.exists(&f.dir("master").join(LOCK)), "the lock is let go");

    // Nothing more to send, and the project of someone else gets it as newer in the source.
    assert_eq!(f.case("ann", "user:x"), None);
    assert_eq!(f.send("ann", &[]).unwrap().sent.len(), 0);
    let (_, ben, theirs) = library_sync::sides(&*f.fs, &f.load("ben"), Some(&f.dir("ben")), &f.dir("master"), GENERAL).unwrap();
    let rows = library_sync::plan(&ben, &theirs).rows;
    let row = rows.iter().find(|r| r.key == "user:x").unwrap();
    assert!(row.case == library_sync::Case::SourceNewer && row.by_default, "{row:?}");
}

#[test]
fn a_newer_or_other_state_of_the_master_is_never_overwritten_also_when_named() {
    let f = Folders::new("kept");
    // x went on in the master, y on both sides.
    f.rename("ben", "user:x", "X ben");
    f.rename("ben", "user:y", "Y ben");
    f.send("ben", &[]).unwrap();
    f.rename("ann", "user:y", "Y ann");
    assert_eq!((f.case("ann", "user:x"), f.case("ann", "user:y")), (Some(Case::NewerInMaster), Some(Case::BothChanged)));
    let before = f.master_files();
    let done = f.send("ann", &["symbol:user:x", "symbol:user:y"]).unwrap();
    assert!(done.sent.is_empty() && done.notes.len() == 2, "{done:?}");
    assert_eq!(f.master_files(), before);
}

#[test]
fn a_new_item_is_sent_when_named_and_a_removed_one_stays_in_the_master() {
    let f = Folders::new("new");
    f.edit("ann", |p| p.symbols.push(UserSymbol { key: "user:new".into(), name: "New".into(), ..Default::default() }));
    f.edit("ann", |p| p.symbols.retain(|s| s.key != "user:x"));
    assert_eq!(f.case("ann", "user:new"), Some(Case::New));
    assert!(f.send("ann", &[]).unwrap().sent.is_empty(), "not without being named");
    let done = f.send("ann", &["symbol:user:new"]).unwrap();
    assert_eq!(done.sent.len(), 1, "{done:?}");
    let master = f.load("master");
    assert_eq!((name(&master, "user:new").as_deref(), name(&master, "user:x").as_deref()), (Some("New"), Some("user:x")));
    // One the master removed does not come back.
    f.edit("master", |p| p.symbols.retain(|s| s.key != "user:new"));
    assert_eq!(f.case("ann", "user:new"), Some(Case::RemovedInMaster));
    assert!(f.send("ann", &["symbol:user:new"]).unwrap().sent.is_empty());
    assert_eq!(name(&f.load("master"), "user:new"), None);
}

#[test]
fn of_two_who_send_the_same_item_the_second_is_judged_by_the_first() {
    let f = Folders::new("same-item");
    f.rename("ann", "user:x", "X ann");
    f.rename("ben", "user:x", "X ben");
    // Both made their plan before either sent.
    assert_eq!((f.case("ann", "user:x"), f.case("ben", "user:x")), (Some(Case::Newer), Some(Case::Newer)));
    assert_eq!(f.send("ann", &["symbol:user:x"]).unwrap().sent.len(), 1);
    let second = f.send("ben", &["symbol:user:x"]).unwrap();
    assert!(second.sent.is_empty() && second.notes.len() == 1, "{second:?}");
    assert_eq!(name(&f.load("master"), "user:x").as_deref(), Some("X ann"));
}

#[test]
fn two_who_send_at_once_lose_nothing() {
    let f = Folders::new("at-once");
    f.rename("ann", "user:x", "X ann");
    f.rename("ben", "user:y", "Y ben");
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        for who in ["ann", "ben"] {
            let (f, start) = (&f, &start);
            s.spawn(move || {
                start.wait();
                assert_eq!(f.send(who, &[]).unwrap().sent.len(), 1, "{who}");
            });
        }
    });
    let master = f.load("master");
    assert_eq!((name(&master, "user:x").as_deref(), name(&master, "user:y").as_deref()), (Some("X ann"), Some("Y ben")));
    let history = history::library(&*f.fs, &f.dir("master"));
    let sends = history.items.values().flatten().filter(|r| r.command == COMMAND).count();
    assert_eq!((sends, history.damaged), (2, 0));
}

#[test]
fn a_locked_folder_names_who_holds_it_and_a_lock_left_behind_is_taken_over() {
    let f = Folders::new("locked");
    f.rename("ann", "user:x", "X 1");
    let held = Lock::take(&f.fs, &f.dir("master").join(LOCK), "ben").unwrap();
    let before = f.master_files();
    let error = f.send("ann", &[]).unwrap_err();
    assert!(error.contains("ben") && error.contains("library.lock"), "{error}");
    assert_eq!(f.master_files(), before);
    let mut late = f.writer("ann");
    late.now_ms = || 4_000_000_000_000;
    assert_eq!(send(&f.fs, &f.dir("master"), &f.sides("ann").0, None, late).unwrap().sent.len(), 1);
    drop(held);
}

#[test]
fn a_folder_that_cannot_be_written_says_so_and_stays_as_it_was() {
    // The lock, the second item's content, and the place of the first one.
    for (refused, at_once) in [("journal/", true), ("library/general/symbol/", true), ("library/general/symbol/", false)] {
        let f = Folders::new("refused");
        f.rename("ann", "user:x", "X 1");
        f.rename("ann", "user:y", "Y 1");
        let before = f.master_files();
        let refusing = Arc::new(Refusing { inner: f.memory.clone(), refused, at_once, on: true.into() });
        let fs: Fs = refusing.clone();
        let error = f.send_on(&fs, "ann", &[]).unwrap_err();
        assert!(error.contains("Nothing was sent"), "{error}");
        assert_eq!(f.master_files(), before, "{refused} {at_once}");
        // The same send goes once the folder can be written.
        refusing.on.store(false, Ordering::SeqCst);
        assert_eq!(f.send_on(&fs, "ann", &[]).unwrap().sent.len(), 2);
    }
}

#[test]
fn a_file_changed_after_it_was_read_ends_the_send() {
    let f = Folders::new("meanwhile");
    f.rename("ann", "user:x", "X 1");
    let (ours, master) = f.sides("ann");
    let p = plan(&ours, &master);
    let changes = changes(&ours, &master, p.rows.iter().filter(|r| r.by_default()).map(|r| &r.row).collect()).unwrap();
    f.rename("master", "user:x", "X master");
    let before = f.master_files();
    let error = write(&*f.fs, &f.dir("master"), &changes, &mut Vec::new()).unwrap_err();
    assert!(error.contains("meanwhile"), "{error}");
    assert_eq!(f.master_files(), before);
}

#[test]
fn an_item_renamed_in_the_project_leaves_no_file_of_its_former_key() {
    let f = Folders::new("renamed");
    f.edit("ann", |p| p.symbols.iter_mut().find(|s| s.key == "user:x").unwrap().key = "user:renamed".into());
    let done = f.send("ann", &[]).unwrap();
    assert_eq!(done.sent.len(), 1, "{done:?}");
    let master = f.load("master");
    assert_eq!((name(&master, "user:x"), name(&master, "user:renamed").as_deref()), (None, Some("user:x")));
}

#[test]
fn the_folder_of_the_project_itself_is_refused() {
    let f = Folders::new("own");
    assert!(sides(&*f.fs, &f.load("ann"), Some(&f.dir("ann")), &f.dir("ann"), GENERAL).is_err());
}
