//! What needs the files of a project with its last edits waits for them in the frames (roadmap 3.14): git, the library sync,
//! branches, a copy, a folder to reorganise. The folder is written beside the window meanwhile
//! ([`crate::session::Session::settle`]), and what waits runs once that is over, in the order it was asked for. After a fold
//! that failed it runs too, and tells what it cannot do. Leaving a project comes after all of it, closing drops it
//! ([`App::go_on_leaving`]).

use super::App;
use crate::session::Session;
use openecraft_i18n::tr;

/// What waits for the files of a project.
pub(super) struct AfterFiles {
    project: u32,
    /// What the project showed when it was asked for.
    shown: Shown,
    need: Need,
    /// How often steps made meanwhile were waited for too.
    again: u32,
    run: Box<dyn FnOnce(&mut App, &egui::Context)>,
}

/// So often steps made while it waited are written beside the window too; then what waits writes them itself, so that nobody
/// who goes on editing holds it up.
const AGAIN: u32 = 3;

/// The file and the branch of a project.
type Shown = (Option<String>, Option<String>);

/// What it is, for the views that offer it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Need {
    Reorganize,
    Git,
    Branches,
    /// The sync of the library with a folder that may be that of another open project.
    Library,
    /// Definitions of a file are taken where the history of the project has none newer.
    Import,
    SaveAs,
    /// The files of the project are copied.
    Copy,
    /// Files are read that may be those of any open project.
    Read,
    /// Another project takes the place of this one.
    Open,
}

impl Need {
    /// The files of all open projects are waited for.
    fn of_all(self) -> bool {
        matches!(self, Need::Library | Need::Read | Need::Open)
    }

    /// An edit still open is to be in the files: it ends. Else it goes on.
    fn ends_edit(self) -> bool {
        !matches!(self, Need::Copy | Need::Read)
    }
}

fn shown(session: &Session) -> Shown {
    (session.file_name.clone(), session.branch_name().map(str::to_string))
}

impl App {
    /// Runs `run` on the project in front once the files have its last edits: now, where nothing is left to write or nothing
    /// can be done beside the window.
    pub(super) fn after_files(&mut self, ctx: &egui::Context, need: Need, run: impl FnOnce(&mut App, &egui::Context) + 'static) {
        if need.ends_edit() && self.session.commit(true) {
            self.editor.cancel();
        }
        // What a job or a merge holds the files for is refused, not waited for.
        let ready = self.session.files_held() || if need.of_all() { self.folders_settled() } else { self.session.is_settled() };
        if ready && !self.after_files.iter().any(|a| a.project == self.current) {
            return run(self, ctx);
        }
        self.after_files.push(AfterFiles { project: self.current, shown: shown(&self.session), need, again: 0, run: Box::new(run) });
        ctx.request_repaint();
    }

    /// Whether something of `need` waits for the files of the project in front: it is not offered again meanwhile.
    pub(super) fn waits_for_files(&self, need: Need) -> bool {
        self.after_files.iter().any(|a| a.project == self.current && a.need == need)
    }

    /// Goes on with the first of what waits ([`App::after_files`]).
    pub(super) fn go_on_after_files(&mut self, ctx: &egui::Context) {
        let Some(AfterFiles { project, need, .. }) = self.after_files.first() else { return };
        let (project, need) = (*project, *need);
        if self.session_of(project).is_none_or(|session| shown(session) != self.after_files[0].shown) {
            self.after_files.remove(0);
            self.stop_settling();
            ctx.request_repaint();
            return self.tell_dropped(ctx);
        }
        let ends = |other: u32| other == project && need.ends_edit();
        if !self.settle_folders(ctx, |other| other == project || need.of_all(), ends) {
            return;
        }
        ctx.request_repaint();
        // What was edited since goes too: it is written first.
        let written = !need.ends_edit()
            || self.with_project(project, |app| {
                if app.session.commit(true) {
                    app.editor.cancel();
                }
                app.session.stop_settling();
                app.session.is_settled()
            });
        if !written && self.after_files[0].again < AGAIN {
            self.after_files[0].again += 1;
            return;
        }
        let AfterFiles { run, .. } = self.after_files.remove(0);
        // What it asks for itself waits for what it changes.
        self.stop_settling();
        self.with_project(project, |app| run(app, ctx));
    }

    /// What waited cannot be done any more.
    pub(super) fn tell_dropped(&mut self, ctx: &egui::Context) {
        self.notify_warning(ctx, tr("What waited for the files of the project was not done: another project or branch is shown there now"));
    }

    /// Nothing waits for the project folders any more: folds are made when they are due.
    pub(super) fn stop_settling(&mut self) {
        self.session.stop_settling();
        self.parked.iter_mut().for_each(|p| p.session.stop_settling());
    }
}

#[cfg(test)]
mod tests;
