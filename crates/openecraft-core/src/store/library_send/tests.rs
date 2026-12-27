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

/// What a call of a [`Faulty`] file system does.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// Fails without an effect.
    Refused,
    /// Takes effect, and the answer is lost.
    Lost,
}

type Hook = Box<dyn FnMut(&str, &str) -> Fault + Send>;

/// A memory file system whose calls that read, change or list files ask `hook` first, with the name of the call and the
/// path (`/` separated; of a move the new one).
struct Faulty {
    inner: Arc<MemoryFs>,
    hook: Mutex<Hook>,
}

impl std::fmt::Debug for Faulty {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Faulty")
    }
}

impl Faulty {
    fn shared(inner: &Arc<MemoryFs>, hook: impl FnMut(&str, &str) -> Fault + Send + 'static) -> Fs {
        Arc::new(Faulty { inner: inner.clone(), hook: Mutex::new(Box::new(hook)) })
    }

    fn call<T>(&self, name: &str, path: &Path, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let fault = (self.hook.lock().unwrap())(name, &path.to_string_lossy().replace('\\', "/"));
        match fault {
            Fault::None => f(),
            Fault::Refused => Err(ErrorKind::PermissionDenied.into()),
            Fault::Lost => f().and(Err(ErrorKind::TimedOut.into())),
        }
    }
}

impl FileSystem for Faulty {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.call("read", path, || self.inner.read(path))
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write(path, bytes)
    }
    fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.call("create", path, || self.inner.create_new(path, bytes))
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.call("rename", to, || self.inner.rename(from, to))
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.call("remove", path, || self.inner.remove_file(path))
    }
    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_dir(path)
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir_all(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        self.call("list", dir, || self.inner.list(dir))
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

    /// The newer items of the master taken into the project of `who`, as a sync by the front ends does.
    fn sync(&self, who: &str) {
        let before = self.load(who);
        let (_, ours, theirs) = library_sync::sides(&*self.fs, &before, Some(&self.dir(who)), &self.dir("master"), GENERAL).unwrap();
        let (after, notes) = library_sync::apply(&before, &ours, &theirs, &library_sync::plan(&ours, &theirs), |r| r.by_default).unwrap().unwrap();
        let mut writer = self.writer(who);
        writer.note_sync(notes);
        let mut store = ProjectFolderStore::open_in(&self.fs, &self.manifest(who)).unwrap();
        store.load().unwrap();
        store.commit_with(&Changeset::between(Some(&before), &after).unwrap(), Some(&mut writer)).unwrap();
    }

    fn file_of(&self, who: &str, key: &str) -> PathBuf {
        let side = library_sync::side_of(&*self.fs, &self.dir(who), GENERAL).unwrap();
        let rel = side.files.iter().find(|(rel, c)| library::item_of_file(rel, c).is_some_and(|i| i.key == key)).unwrap().0;
        self.dir(who).join(rel)
    }

    /// The files of `user:x` and `user:y`.
    fn files_of(&self, who: &str) -> [PathBuf; 2] {
        ["user:x", "user:y"].map(|key| self.file_of(who, key))
    }

    /// The number of lines sends left in the master's history.
    fn sends(&self) -> usize {
        history::library(&*self.fs, &self.dir("master")).items.values().flatten().filter(|r| r.command == COMMAND).count()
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
    // The clock of this computer does not make the lock old, that of the disk does.
    let mut ahead = f.writer("ann");
    ahead.now_ms = || 4_000_000_000_000;
    assert!(send(&f.fs, &f.dir("master"), &f.sides("ann").0, None, ahead).is_err());
    f.memory.advance(STALE + Duration::from_secs(1));
    assert_eq!(f.send("ann", &[]).unwrap().sent.len(), 1);
    drop(held);
}

#[test]
fn a_lock_another_waiter_took_over_meanwhile_is_not_taken_for_the_old_one() {
    let f = Folders::new("two-waiters");
    f.rename("ann", "user:x", "X 1");
    let path = f.dir("master").join(LOCK);
    let _old = Lock::take(&f.fs, &path, "gone").unwrap();
    f.memory.advance(STALE + Duration::from_secs(1));
    // While ann looks at the old lock, ben takes it over.
    let (memory, lock, mut done) = (f.memory.clone(), path.clone(), false);
    let fs = Faulty::shared(&f.memory, move |call, at| {
        if call == "create" && at.contains("library.lock.") && !done {
            done = true;
            memory.remove_file(&lock).unwrap();
            memory.create_new(&lock, b"ben\n1").unwrap();
        }
        Fault::None
    });
    let error = f.send_on(&fs, "ann", &[]).unwrap_err();
    assert!(error.contains("ben"), "{error}");
    assert_eq!(f.memory.read(&path).unwrap(), b"ben\n1");
}

#[test]
fn a_lost_lock_or_a_file_changed_between_two_items_ends_the_send_there() {
    for lost in [true, false] {
        let f = Folders::new("between");
        f.rename("ann", "user:x", "X 1");
        f.rename("ann", "user:y", "Y 1");
        let files = f.files_of("master").map(|path| (path.clone(), f.memory.read(&path).unwrap()));
        let (memory, lock, mut moved) = (f.memory.clone(), f.dir("master").join(LOCK), 0);
        // When the lock is looked at for the second item: it went to ben, or someone saved that item's file.
        let old = files.clone();
        let fs = Faulty::shared(&f.memory, move |call, at| {
            if call == "rename" && at.contains("/library/") {
                moved += 1;
            } else if call == "read" && at.ends_with("library.lock") && moved == 1 {
                moved += 1;
                if lost {
                    memory.write(&lock, b"ben\n1").unwrap();
                } else {
                    let (path, _) = old.iter().find(|(path, content)| memory.read(path).unwrap() == *content).unwrap();
                    memory.write(path, b"{\"theirs\": true}").unwrap();
                }
            }
            Fault::None
        });
        let done = f.send_on(&fs, "ann", &[]).unwrap();
        assert!(done.sent.len() == 1 && done.notes.iter().any(|n| n.contains("Only 1 of 2")), "{done:?}");
        let theirs = files.iter().filter(|(path, _)| f.memory.read(path).unwrap() == b"{\"theirs\": true}").count();
        assert_eq!(theirs, usize::from(!lost), "what the other program wrote stays");
    }
}

#[test]
fn an_earlier_state_of_the_master_goes_back_only_when_named() {
    let f = Folders::new("earlier");
    // The master went from "user:x" to "X 1"; ben takes that and goes back.
    f.rename("ann", "user:x", "X 1");
    f.send("ann", &[]).unwrap();
    f.sync("ben");
    assert_eq!(name(&f.load("ben"), "user:x").as_deref(), Some("X 1"));
    f.rename("ben", "user:x", "user:x");
    assert_eq!(f.case("ben", "user:x"), Some(Case::Earlier));
    assert!(f.send("ben", &[]).unwrap().sent.is_empty());
    assert_eq!(name(&f.load("master"), "user:x").as_deref(), Some("X 1"));
    let done = f.send("ben", &["symbol:user:x"]).unwrap();
    assert!(done.sent.len() == 1 && done.notes.len() == 1, "{done:?}");
    assert_eq!(name(&f.load("master"), "user:x").as_deref(), Some("user:x"));
}

#[test]
fn a_master_that_cannot_be_read_whole_gets_nothing_also_when_named() {
    let f = Folders::new("unsure");
    f.rename("ben", "user:y", "Y ben");
    f.send("ben", &[]).unwrap();
    f.rename("ann", "user:x", "X 1");
    let names: &[&str] = &["symbol:user:x"];
    let segment = f.master_files().into_keys().find(|p| p.extension().is_some_and(|e| e == "jsonl") && p.starts_with(f.dir("master").join(history::DIR))).unwrap();
    let whole = f.memory.read(&segment).unwrap();
    for line in ["{\"v\": 1, \"copy\": \"c\", \"se\n", "{\"v\": 99, \"copy\": \"c\", \"seq\": 1}\n"] {
        f.memory.write(&segment, &[whole.as_slice(), line.as_bytes()].concat()).unwrap();
        for named in [&[][..], names] {
            let done = f.send("ann", named).unwrap();
            assert!(done.sent.is_empty() && done.plan.unsure.is_some(), "{done:?}");
        }
    }
    f.memory.write(&segment, &whole).unwrap();
    // A folder of the history or of the library that cannot be listed.
    for folder in ["master/history", "master/library/general/symbol"] {
        let fs = Faulty::shared(&f.memory, move |call, at| if call == "list" && at.ends_with(folder) { Fault::Refused } else { Fault::None });
        let done = f.send_on(&fs, "ann", names).unwrap();
        assert!(done.sent.is_empty() && done.plan.unsure.is_some(), "{folder}: {done:?}");
    }
    assert_eq!(name(&f.load("master"), "user:x").as_deref(), Some("user:x"));
    assert_eq!(f.send("ann", names).unwrap().sent.len(), 1);
}

#[test]
fn an_item_changed_outside_the_masters_history_is_overwritten_only_when_named() {
    let f = Folders::new("outside");
    f.rename("ann", "user:x", "X 1");
    f.send("ann", &[]).unwrap();
    f.rename("ann", "user:x", "X 2");
    // The file of "X 2" copied into the master by hand.
    let (from, to) = (f.file_of("ann", "user:x"), f.file_of("master", "user:x"));
    f.memory.write(&to, &f.memory.read(&from).unwrap()).unwrap();
    f.rename("ann", "user:x", "X 3");
    let (ours, master) = f.sides("ann");
    let row = plan(&ours, &master).rows.into_iter().find(|r| r.row.key == "user:x").unwrap();
    assert!(row.case == Case::Newer && row.outside && !row.by_default() && row.sendable(), "{row:?}");
    assert!(f.send("ann", &[]).unwrap().sent.is_empty());
    let done = f.send("ann", &["symbol:user:x"]).unwrap();
    assert!(done.sent.len() == 1 && done.notes.iter().any(|n| n.contains("outside")), "{done:?}");
}

/// The side of a project in which `user:x` and `user:y` have each other's key, so that each takes the other's file.
fn swap(master: &Side) -> Side {
    let mut project = master.clone();
    let of = |key: &str| {
        let (rel, content) = master.files.iter().find(|(rel, c)| library::item_of_file(rel, c).is_some_and(|i| i.kind == "symbol" && i.key == key)).unwrap();
        (rel.clone(), serde_json::from_slice::<Value>(content).unwrap())
    };
    let ((rel_x, x), (rel_y, y)) = (of("user:x"), of("user:y"));
    for (rel, mut item, key) in [(rel_y, x, "user:y"), (rel_x, y, "user:x")] {
        item["key"] = json!(key);
        item["item"]["key"] = json!(key);
        item["item"]["name"] = json!(format!("moved to {key}"));
        project.files.insert(rel, canonical(&item).unwrap());
    }
    project.items = library::items_of(&project.files).unwrap().items.into_iter().filter(|i| i.standard == GENERAL).collect();
    project
}

#[test]
fn items_that_swap_their_files_all_arrive_or_none_and_a_crash_leaves_the_contents() {
    let f = Folders::new("swap");
    let (_, master) = f.sides("ann");
    let project = swap(&master);
    let rows: Vec<Row> = library_sync::plan(&master, &project).rows.into_iter().filter(|r| r.case != library_sync::Case::Same).collect();
    let (ours, theirs) = (filed(&master.files), filed(&project.files));
    let changes: Vec<Change> = rows.iter().map(|r| change(&ours, &theirs, r).unwrap()).collect();
    assert_eq!((changes.len(), order(&changes).len()), (2, 1), "one group");
    assert!(no_place(&master, &changes).is_none());
    let dir = f.dir("master");
    let before = f.master_files();
    let second = {
        let group = order(&changes).remove(0);
        changes[group[1]].rel.clone()
    };

    // The second cannot take its place: the first is put back.
    let refused = second.clone();
    let fs = Faulty::shared(&f.memory, move |call, at| if call == "rename" && at.ends_with(&refused) { Fault::Refused } else { Fault::None });
    assert!(write(&*fs, &dir, &changes, &|| true, &mut Vec::new()).is_err());
    assert_eq!(f.master_files(), before);

    // The program stops there: every content is still in the folder, and the next send names it.
    let mut dead = false;
    let fs = Faulty::shared(&f.memory, move |call, at| {
        dead |= call == "rename" && at.ends_with(&second);
        if dead { Fault::Refused } else { Fault::None }
    });
    assert!(write(&*fs, &dir, &changes, &|| true, &mut Vec::new()).is_err());
    let now = f.master_files();
    for (path, content) in &before {
        assert!(now.values().any(|c| c == content), "{} is lost", path.display());
    }
    let done = f.send("ann", &[]).unwrap();
    assert_eq!(done.notes.iter().filter(|n| n.contains(KEPT)).count(), 2, "{done:?}");
    assert!(f.master_files().keys().all(|p| !p.to_string_lossy().ends_with(TMP)), "the other files of the stopped send are gone");
    for (path, content) in &before {
        f.memory.write(path, content).unwrap();
    }
    for path in f.master_files().into_keys().filter(|p| !before.contains_key(p)) {
        f.memory.remove_file(&path).unwrap();
    }

    let mut notes = Vec::new();
    assert_eq!(write(&*f.fs, &dir, &changes, &|| true, &mut notes).unwrap().len(), 2);
    let after = f.master_files();
    assert!(notes.is_empty() && after.len() == before.len(), "{notes:?}");
    for c in &changes {
        assert_eq!(after[&dir.join(&c.rel)], c.content);
    }
}

#[test]
fn an_item_takes_the_file_of_another_only_after_that_one_moved() {
    let row = |i: usize| Row { standard: GENERAL.into(), kind: "symbol".into(), key: format!("k{i}"), case: library_sync::Case::SourceNewer, project_id: Some(format!("{i}")), source_id: None, project_key: None, project_hash: None, source_hash: None, project_changed: None, source_changed: None, proposed: None, held_by: None, moves: None, by_default: true };
    let rows: Vec<Row> = (0..3).map(row).collect();
    let of = |i: usize, old: &str, rel: &str| Change { row: &rows[i], old: Some((old.into(), Vec::new())), rel: rel.into(), content: Vec::new() };
    assert_eq!(order(&[of(0, "a", "b"), of(1, "b", "c"), of(2, "c", "d")]), [vec![2], vec![1], vec![0]]);
    assert_eq!(order(&[of(0, "a", "b"), of(1, "b", "c"), of(2, "c", "b2")]), [vec![2], vec![1], vec![0]]);
    assert_eq!(order(&[of(0, "a", "a"), of(1, "b", "C"), of(2, "c", "b")]), [vec![0], vec![1, 2]]);
}

#[test]
fn a_move_whose_answer_is_lost_counts_as_made() {
    let f = Folders::new("lost");
    f.rename("ann", "user:x", "X 1");
    let mut lost = false;
    let fs = Faulty::shared(&f.memory, move |call, at| {
        if call == "rename" && at.contains("/library/") && !lost {
            lost = true;
            return Fault::Lost;
        }
        Fault::None
    });
    let done = f.send_on(&fs, "ann", &[]).unwrap();
    assert_eq!((done.sent.len(), done.notes), (1, Vec::new()));
    assert_eq!(name(&f.load("master"), "user:x").as_deref(), Some("X 1"));
    assert_eq!(f.case("ann", "user:x"), None);
    assert!(f.sends() == 1 && f.master_files().keys().all(|p| !p.to_string_lossy().ends_with(TMP)));
}

#[test]
fn the_next_send_adds_the_lines_a_stopped_one_left_out() {
    let f = Folders::new("lines");
    f.rename("ann", "user:x", "X 1");
    // Everything of the history is refused: the item is there, its lines are not.
    let fs = Faulty::shared(&f.memory, |call, at| if call == "create" && at.contains("history") { Fault::Refused } else { Fault::None });
    let done = f.send_on(&fs, "ann", &[]).unwrap();
    assert!(done.sent.len() == 1 && !done.notes.is_empty() && f.sends() == 0, "{done:?}");
    let done = f.send("ann", &[]).unwrap();
    assert!(done.sent.is_empty() && done.notes.len() == 1, "{done:?}");
    assert_eq!(f.sends(), 1);
    assert_eq!(f.send("ann", &[]).unwrap().notes, Vec::<String>::new(), "once");
    // Others see an item newer in the master, not one changed on both sides.
    f.sync("ben");
    assert_eq!(name(&f.load("ben"), "user:x").as_deref(), Some("X 1"));
}

#[test]
fn an_item_that_cannot_be_sent_does_not_keep_the_others_back() {
    let f = Folders::new("no-file");
    f.rename("ann", "user:x", "X 1");
    f.rename("ann", "user:y", "Y 1");
    let (mut ours, master) = f.sides("ann");
    ours.files.retain(|rel, content| library::item_of_file(rel, content).is_none_or(|i| i.key != "user:y"));
    let p = plan(&ours, &master);
    assert!(p.rows.iter().any(|r| r.row.key == "user:y" && r.blocked.is_some()), "listed with the reason");
    let done = send(&f.fs, &f.dir("master"), &ours, None, f.writer("ann")).unwrap();
    assert_eq!(done.sent, BTreeSet::from(["symbol:user:x".to_string()]));
}

#[test]
fn a_master_of_another_file_format_is_refused() {
    let f = Folders::new("format");
    f.rename("ann", "user:x", "X 1");
    let ours = f.sides("ann").0;
    let whole: Value = serde_json::from_slice(&f.memory.read(&f.manifest("master")).unwrap()).unwrap();
    for (field, value) in [("layout", FOLDER_LAYOUT - 1), ("layout", FOLDER_LAYOUT + 1), ("format", 11), ("format", 99_991_231)] {
        let mut other = whole.clone();
        other[field] = json!(value);
        f.memory.write(&f.manifest("master"), other.to_string().as_bytes()).unwrap();
        let before = f.master_files();
        assert!(send(&f.fs, &f.dir("master"), &ours, None, f.writer("ann")).is_err(), "{field} {value}");
        assert!(sides(&*f.fs, &f.load("ann"), Some(&f.dir("ann")), &f.dir("master"), GENERAL).is_err());
        assert_eq!(f.master_files(), before);
    }
    // A library folder that is no project states no format.
    f.memory.remove_file(&f.manifest("master")).unwrap();
    assert_eq!(send(&f.fs, &f.dir("master"), &ours, None, f.writer("ann")).unwrap().sent.len(), 1);
}

#[test]
fn a_folder_that_cannot_be_written_says_so_and_stays_as_it_was() {
    // The lock, the second item's content, and the place of the first one.
    for (refused, at_once) in [("journal/", true), ("library/general/symbol/", true), ("library/general/symbol/", false)] {
        let f = Folders::new("refused");
        f.rename("ann", "user:x", "X 1");
        f.rename("ann", "user:y", "Y 1");
        let before = f.master_files();
        let on = Arc::new(AtomicBool::new(true));
        let (still, refused_call) = (on.clone(), if at_once { "create" } else { "rename" });
        let fs = Faulty::shared(&f.memory, move |call, at| if still.load(Ordering::SeqCst) && call == refused_call && at.contains(refused) { Fault::Refused } else { Fault::None });
        let error = f.send_on(&fs, "ann", &[]).unwrap_err();
        assert!(error.contains("Nothing was sent"), "{error}");
        assert_eq!(f.master_files(), before, "{refused} {at_once}");
        // The same send goes once the folder can be written.
        on.store(false, Ordering::SeqCst);
        assert_eq!(f.send_on(&fs, "ann", &[]).unwrap().sent.len(), 2);
    }
}

#[test]
fn a_file_changed_after_it_was_read_ends_the_send() {
    let f = Folders::new("meanwhile");
    f.rename("ann", "user:x", "X 1");
    let (ours, master) = f.sides("ann");
    let p = plan(&ours, &master);
    let changes = select(&ours, &master, &p, None, &mut Vec::new());
    f.rename("master", "user:x", "X master");
    let before = f.master_files();
    let error = write(&*f.fs, &f.dir("master"), &changes, &|| true, &mut Vec::new()).unwrap_err();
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
