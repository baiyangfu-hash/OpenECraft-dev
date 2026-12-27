//! Save as a project folder beside the window (roadmap 3.14).
//!
//! A job of the runner writes the project as it is now into the new folder; the session stays on
//! its place of before until the folder is whole ([`Session::save_as_beside`]). Then it moves there
//! ([`Session::move_to`]).
//!
//! - What the folder of before lacks is folded into it first, as for a Save as on the window's thread.
//! - The edits made meanwhile go into the journal of the folder of before, so that a crash loses none.
//!   At the move they become lines of the journal of the new folder too, and the next fold writes them.
//! - The manifest gets its name at the move ([`NewFolder::finish`]): until then the folder is no project and no other
//!   program opens it. Of one that could not be written whole the files of the job are removed, no others, and the
//!   session stays where it was.
//! - Files another program changed in the folder of before are read first ([`Session::settle_foreign`]), so that the
//!   new folder has them.
//! - The session does not move while an edit is open, a job changes the files of its folder, or it
//!   answers other programs. What replaces or leaves the project waits ([`Session::finish_fold`]).

mod new_folder;

use super::folding::{Folded, Folding};
use super::*;
use new_folder::{NewFolder, Unnamed};
use openecraft_core::engine::Txn;
use openecraft_core::fsys::FileSystem;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often and how long apart the manifest is given its name while another program holds it (a sync client, a virus
/// scanner) or the share does not answer: for a minute between frames, for five seconds where the window waits.
const NAME_TRIES: u32 = 60;
const NAME_AGAIN_MS: u64 = 1_000;
const LEAVING_TRIES: u32 = 20;
const LEAVING_AGAIN: Duration = Duration::from_millis(250);

/// The new folder of a Save as.
pub(super) struct Place {
    manifest: PathBuf,
    folder: Arc<NewFolder>,
    /// The project ID it gets.
    id: String,
    /// The last step of the history the job writes, then the last one in `steps`.
    step: u64,
    /// The steps made since, which the new folder lacks: the log of the history keeps few.
    steps: Vec<(u64, Txn)>,
    /// Some of them are missing here.
    gap: bool,
    naming: Naming,
}

/// The tries to give the manifest its name so far.
#[derive(Default)]
struct Naming {
    tries: u32,
    /// Those where the window waited.
    waited: u32,
    /// When the next one is (milliseconds of the session's clock).
    next: u64,
}

impl Place {
    /// When the manifest is tried again to get its name; 0 before the first try.
    pub(super) fn named_again_at(&self) -> u64 {
        self.naming.next
    }

    /// Takes the steps of `history` made since the last time.
    pub(super) fn note(&mut self, history: &History) {
        let entries = history.log().entries();
        let last = entries.last().map_or(0, |e| e.seq);
        let fresh = &entries[entries.partition_point(|e| e.seq <= self.step)..];
        // The log starts anew with a replacement.
        self.gap |= last < self.step || fresh.first().is_some_and(|e| e.seq > self.step + 1);
        self.steps.extend(fresh.iter().map(|e| (e.seq, local::step_txn(e))));
        self.step = last;
    }
}

/// A Save as asked for.
pub(super) struct Due {
    place: Place,
    /// The fold into the folder of before was started, or was not needed.
    folded: bool,
}

/// Writes `prj` into `folder`, all but the name of its manifest. After an error nothing of it is left.
fn write_new(folder: &Arc<NewFolder>, manifest: &Path, prj: &Project) -> Result<ProjectFolderStore, String> {
    let fs: Fs = folder.clone();
    let dir = manifest.parent().unwrap_or(Path::new(""));
    let free = is_free(&*fs, dir).map_err(|e| openecraft_i18n::tr_fmt!("Cannot read {}: {}", dir.display(), openecraft_i18n::io_error(&e)));
    // One that is not free is refused there.
    free.and_then(|_| ProjectFolderStore::create_in(&fs, manifest, prj)).inspect(|_| folder.set_written()).inspect_err(|_| folder.clear())
}

/// Whether the folder `dir` is empty or missing; an error when it cannot be read.
fn is_free(fs: &dyn FileSystem, dir: &Path) -> std::io::Result<bool> {
    match fs.list(dir) {
        Ok(entries) => Ok(entries.is_empty()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

impl Session {
    /// Saves the project as the project folder of the manifest `path` beside the window; the project
    /// moves there once the folder is written, and [`Session::take_saved_as`] tells what came of it.
    /// False, with nothing done, where the caller has to save itself: without a runner, for another kind of
    /// file or a place where something is already, with an edit open, for a branch, a session that
    /// follows a host, and where files of the folder have to be read or written first.
    pub fn save_as_beside(&mut self, path: &str) -> bool {
        self.take_merged();
        let manifest = PathBuf::from(path);
        let here = self.runner.is_some() && self.on_branch.is_none() && self.guest.is_none() && self.unhosted.is_none();
        let settled = !self.files_held() && !self.lost && self.foreign.is_none() && !self.has_open_ops() && !self.is_saving();
        if !here || !settled || !layout::is_manifest(&manifest) || self.stored_at.as_ref() == Some(&manifest) || !manifest.parent().is_some_and(|dir| is_free(&*self.file_system(), dir).unwrap_or(false)) {
            return false;
        }
        // A project of its own, as `Session::id_for_save` has it.
        let before = &self.prj.info.id;
        let id = if self.file_name.is_none() && !before.is_empty() { before.clone() } else { openecraft_core::uuid::v7() };
        self.saved_as = None;
        let folder = Arc::new(NewFolder::new(self.file_system(), &manifest));
        self.save_as_due = Some(Due { place: Place { manifest, folder, id, step: 0, steps: Vec::new(), gap: false, naming: Naming::default() }, folded: false });
        self.start_save_as();
        true
    }

    /// Starts the Save as asked for once no fold is written and no edit is open.
    pub(super) fn start_save_as(&mut self) {
        if self.folding.is_some() || self.has_open_ops() {
            return;
        }
        let Some(mut due) = self.save_as_due.take() else { return };
        self.feed_journal();
        if !due.folded {
            due.folded = true;
            if self.unfolded() && self.foreign.is_none() {
                self.save_as_due = Some(due);
                self.fold_beside();
                // Written already (a runner without threads), or not started: go on.
                if self.folding.is_none() {
                    self.start_save_as();
                }
                return;
            }
        }
        if self.foreign.is_some() {
            // Where the project may change: [`Session::serve_clients`], [`Session::finish_fold`].
            self.save_as_due = Some(due);
            return;
        }
        let mut place = due.place;
        place.step = self.history.log().entries().last().map_or(0, |e| e.seq);
        let mut prj = self.history.committed().clone();
        prj.info.id.clone_from(&place.id);
        let committed = Arc::new(prj);
        let runner = self.runner.clone().unwrap_or_else(Runner::inline);
        if let Some(drawings) = &self.drawings {
            // The job reads those of the pages not loaded from the folder of before.
            drawings.set_folding(true);
        }
        let (folder, manifest, written) = (place.folder.clone(), place.manifest.clone(), committed.clone());
        let writer = self.writer.lend();
        let lang = openecraft_i18n::lang();
        let job = runner.start("", move |_| {
            let store = openecraft_i18n::with_lang(lang, || write_new(&folder, &manifest, &written));
            let result = store.map(|store| (store, openecraft_core::store::Saved::default(), 0));
            Folded { result: result.map_err(Into::into), seq: None, writer, saved: false }
        });
        self.folding = Some(Folding::of_place(job, committed, self.history.rev, place));
        self.take_folded();
    }

    /// The Save as that waits for the files another program changed, once the fold before it kept them.
    pub(super) fn save_as_for_foreign(&mut self) -> Option<Due> {
        self.save_as_due.take_if(|due| due.folded && self.foreign.is_some())
    }

    /// The Save as `due` goes on after [`Session::settle_foreign`]; it fails when the files could not be read.
    pub(super) fn save_as_settled(&mut self, due: Due) {
        if self.foreign.is_none() || self.has_open_ops() {
            self.save_as_due = Some(due);
            return;
        }
        let file = self.stored_at.as_deref().unwrap_or(Path::new("")).display().to_string();
        let why = self.save_error.clone().unwrap_or_else(|| openecraft_i18n::tr_fmt!("Cannot write {}: {}", file, openecraft_i18n::tr("another program changed it")));
        self.saved_as = Some(Err(why));
    }

    /// The manifest a Save as beside the window writes, until the project moved there.
    pub fn saving_to(&self) -> Option<&Path> {
        let place = self.save_as_due.as_ref().map(|due| &due.place).or_else(|| self.folding.as_ref()?.place());
        place.map(|place| place.manifest.as_path())
    }

    /// Refuses what needs the folder of the project while it is saved to another.
    pub(super) fn not_moving(&self) -> Result<(), String> {
        if self.saving_to().is_some() { Err(openecraft_i18n::tr("The project is being saved.").into()) } else { Ok(()) }
    }

    /// Whether the project may not move to the folder of its Save as now.
    pub(super) fn stays_for_now(&self) -> bool {
        self.serving || self.has_open_ops() || self.files_held()
    }

    /// What came of [`Session::save_as_beside`], once: the file the project is in now, or why it is
    /// still where it was.
    pub fn take_saved_as(&mut self) -> Option<Result<String, String>> {
        self.saved_as.take()
    }

    /// Gives the manifest its name once the job of the Save as wrote everything. False while that has to wait: another
    /// program holds the file (tried again later, `leaving`: after a wait here), or the files written are removed by a
    /// job, since it cannot be done.
    pub(super) fn name_place(&mut self, leaving: bool) -> bool {
        let now = (self.clock)();
        // No wait in the browser, see `replace_in`.
        let tries = if self.fs.is_some() { 1 } else { LEAVING_TRIES };
        let runner = self.runner.clone().unwrap_or_else(Runner::inline);
        let Some((place, job)) = self.folding.as_mut().and_then(Folding::placing) else { return true };
        if !job.is_over() || !place.folder.is_written() {
            return true;
        }
        if !leaving && now < place.naming.next {
            return false;
        }
        let naming = &mut place.naming;
        naming.tries += 1;
        naming.waited += u32::from(leaving);
        let last = if leaving { naming.waited >= tries } else { naming.tries >= NAME_TRIES };
        let why = match place.folder.finish() {
            Ok(()) => return true,
            Err(Unnamed::ForNow(_)) if !last => {
                place.naming.next = now + NAME_AGAIN_MS;
                if leaving {
                    std::thread::sleep(LEAVING_AGAIN);
                }
                return false;
            }
            Err(unnamed) => unnamed.why(),
        };
        // A large project takes a while to remove: beside the window too.
        if let Some(Outcome::Done(folded)) = job.take() {
            let folder = place.folder.clone();
            *job = runner.start("", move |_| {
                folder.clear();
                Folded { result: Err(why.into()), ..folded }
            });
        }
        // Over already with a runner without threads.
        job.is_over()
    }

    /// The job of the Save as is over: the project moves to its folder, or stays with the error.
    pub(super) fn placed(&mut self, place: Place, committed: Arc<Project>, rev: u64, result: Result<(), String>) {
        if let (Err(_), Some(runner)) = (&result, &self.runner) {
            // A job that ended with a panic left its files.
            let folder = place.folder.clone();
            runner.start::<_, ()>("", move |_| folder.clear());
        }
        self.saved_as = Some(match result {
            Ok(()) => {
                let (path, mark) = (place.manifest.display().to_string(), self.file_system().barrier());
                self.move_to(place, committed, rev, mark);
                Ok(path)
            }
            Err(why) if why.is_empty() => Err(openecraft_i18n::tr("Cancelled").into()),
            Err(why) => Err(why),
        });
    }

    /// The project goes on in the folder of `place`, which holds `written`: the project of the revision
    /// `rev`. The steps made since are written into its journal and folded into its files.
    fn move_to(&mut self, mut place: Place, written: Arc<Project>, rev: u64, mark: u64) {
        self.feed_journal();
        if self.unfolded_since != Some(0) {
            // The journal of the folder of before has every step: nothing waits for its files.
            self.unfolded_since = None;
        }
        // With the last steps of its guests.
        self.leave_host();
        place.note(&self.history);
        let same = self.history.rev == rev;
        self.take_project_id(place.id.clone());
        self.file_name = Some(place.manifest.display().to_string());
        self.work_on_copy();
        let mut base = Arc::unwrap_or_clone(written);
        base.go_on_as(&self.prj.working_copy());
        let from = self.drawings.take();
        // Another program may host the folder of a share by now, or do so before this one can: it gets the steps.
        let resend = place.steps.iter().filter(|(_, txn)| local::sent(txn)).map(|(step, txn)| (*step, local::named(txn.clone()))).collect();
        self.attach(from, Some(base), resend);
        // A folder this session wrote first is no older project.
        self.agree_raise();
        if same {
            // The state of the moment: the file system confirms the folder like every fold.
            self.unconfirmed = Some((self.history.state(), mark));
            self.poll_disk();
            return;
        }
        // No state of the project is in the files; the fold compares the whole project.
        self.saved = None;
        if self.guest.is_some() {
            return;
        }
        // Lines without those before them would be replayed over the files after a crash: the folder of before has them all.
        if !place.gap && !place.steps.is_empty() {
            self.record_steps(place.steps, false);
        }
        (self.unfolded_since, self.last_edit) = (Some(0), 0);
        if self.unfolded() {
            self.fold_beside();
        }
    }
}

#[cfg(test)]
mod tests;
