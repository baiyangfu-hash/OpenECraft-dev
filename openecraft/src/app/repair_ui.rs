//! The repair of a project folder that did not open (roadmap 3.17b): `store::repair` plans it
//! in a job beside the window, a question lists what it will do, and only *Repair project
//! folder* changes files. The files it changes are copied beside the folder first. A folder
//! another program has open is not repaired: the question says so and plans again on demand.

use super::files::AfterReading;
use super::{App, Replace};
use crate::io::{self, Purpose};
use crate::jobs::Job;
use egui::RichText;
use openecraft_core::error_kind::{kind_of, ErrorKind};
use openecraft_core::store::repair::{self, Plan, Repaired, Source};
use openecraft_i18n::{tr, tr_fmt};
use std::path::{Path, PathBuf};

/// An error with its kind, which only the thread that made it knows (`error_kind`).
type Failed = (ErrorKind, String);

/// A project folder that did not open and its repair.
pub(super) struct Repair {
    /// The manifest.
    name: String,
    /// Why the folder did not open.
    error: String,
    then: Then,
    step: Step,
}

/// Where the repaired project opens.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// In place of the project `target` (none: the one in front).
    Replace { target: Option<u32> },
    NewWindow,
    /// In place of the copy kept of the last session, which was read again at the start.
    Reopened,
}

enum Step {
    /// None: there is nothing to tell but that the folder did not open.
    Planning(Job<Option<Result<Plan, Failed>>>),
    Ask(Plan),
    /// Another program has the folder open, as the text says.
    Blocked(String),
    Applying { job: Job<Result<PathBuf, Failed>>, complete: bool },
}

impl Repair {
    /// Whether a question waits for its answer, or for the repair agreed to.
    pub(super) fn asks(&self) -> bool {
        !matches!(self.step, Step::Planning(_))
    }
}

fn coded(e: String) -> Failed {
    (kind_of(&e), e)
}

fn plan_job(ctx: &egui::Context, name: &str) -> Step {
    let path = PathBuf::from(name);
    Step::Planning(Job::start(tr("Reading the project folder").to_string(), ctx, move || path.is_file().then(|| repair::plan(&path).map_err(coded))))
}

/// Whether the repaired project has everything that was saved.
fn complete(plan: &Plan) -> bool {
    plan.files.iter().all(|f| f.source != Source::Lost && f.as_saved == Some(true))
}

/// What becomes of a file, in a few words.
fn outcome(f: &Repaired) -> &'static str {
    match (f.source, f.as_saved) {
        (Source::Lost, _) => tr("Cannot be recovered"),
        (_, Some(true)) => tr("Restored as it was last saved"),
        (_, Some(false)) => tr("Restored, but later changes are missing"),
        (_, None) => tr("Restored; whether later changes are missing is not known"),
    }
}

/// What the repair will do.
fn plan_text(ui: &mut egui::Ui, plan: &Plan) {
    ui.label(tr_fmt!("The repair takes the damaged files from the backup of {} and makes the changes kept in the history after it again:", plan.backup));
    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
        for f in &plan.files {
            let text = format!("{}: {}", f.file, outcome(f));
            if f.source == Source::Lost || f.as_saved == Some(false) {
                ui.colored_label(crate::style::error(), text);
            } else {
                ui.label(text);
            }
            ui.label(RichText::new(&f.damage).weak());
        }
    });
    for note in &plan.notes {
        ui.label(note);
    }
    if plan.files.iter().any(|f| f.source == Source::Lost) {
        ui.label(tr("What cannot be recovered is missing from the project afterwards; what is left of it stays in the copies."));
    }
    ui.label(tr("Every file the repair changes is copied beside the project folder first. All other files stay as they are."));
}

impl App {
    /// The project folder of the manifest `name` did not open (`error`, told already): looks
    /// beside the window whether it can be repaired and then asks.
    pub(super) fn offer_repair(&mut self, ctx: &egui::Context, name: String, error: String, then: &AfterReading) {
        let folder = openecraft_ui::io::has_file_system() && openecraft_core::store::layout::is_manifest(Path::new(&name));
        if !folder || self.repair.as_ref().is_some_and(|r| matches!(r.step, Step::Applying { .. })) {
            return;
        }
        let then = match then {
            AfterReading::Loaded { new_window: true, .. } => Then::NewWindow,
            AfterReading::Loaded { target, .. } => Then::Replace { target: *target },
            AfterReading::Reopened { .. } => Then::Reopened,
        };
        let step = plan_job(ctx, &name);
        self.repair = Some(Repair { name, error, then, step });
    }

    /// Goes on with a repair planned or made beside the window.
    pub(super) fn poll_repair(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.repair else { return };
        match &r.step {
            Step::Planning(job) => {
                let Some(planned) = job.take() else { return };
                match planned.unwrap_or_else(|e| Some(Err((ErrorKind::Failed, e)))) {
                    Some(Ok(plan)) => r.step = Step::Ask(plan),
                    Some(Err((ErrorKind::Locked, e))) => r.step = Step::Blocked(e),
                    // The message that the folder did not open says it all: a newer format, no folder.
                    Some(Err((ErrorKind::NeedsUpgrade, _))) | None => self.repair = None,
                    Some(Err((_, e))) => {
                        let text = tr_fmt!("{} cannot be repaired from its backup.", io::short_name(&r.name));
                        self.repair = None;
                        self.notify_failure(ctx, text, e);
                    }
                }
            }
            Step::Applying { job, complete } => {
                let (Some(applied), complete) = (job.take(), *complete) else { return };
                match applied.unwrap_or_else(|e| Err((ErrorKind::Failed, e))) {
                    Ok(kept) => {
                        let Some(Repair { name, then, .. }) = self.repair.take() else { return };
                        self.notify_ok(ctx, tr_fmt!("{} was repaired. The files as they were: {}", io::short_name(&name), openecraft_core::fsys::display_path(&kept)));
                        self.open_repaired(ctx, name, then, complete);
                    }
                    Err((ErrorKind::Locked, e)) => r.step = Step::Blocked(e),
                    Err((_, e)) => {
                        let text = tr_fmt!("{} could not be repaired.", io::short_name(&r.name));
                        self.repair = None;
                        self.notify_failure(ctx, text, e);
                    }
                }
            }
            Step::Ask(_) | Step::Blocked(_) => {}
        }
    }

    /// Opens the repaired project where it was asked for; unsaved changes of the project it
    /// replaces are asked about.
    fn open_repaired(&mut self, ctx: &egui::Context, name: String, then: Then, complete: bool) {
        match then {
            Then::NewWindow => {
                if let Err(e) = self.io.open_path(&name, Purpose::ProjectInWindow) {
                    self.notify_failure(ctx, tr_fmt!("{} could not be opened as an OpenECraft project.", io::short_name(&name)), e);
                }
                return;
            }
            Then::Replace { target } => {
                if let Some(p) = target.filter(|p| self.session_of(*p).is_some()) {
                    self.bring_to_front(p);
                }
            }
            Then::Reopened => {
                self.bring_to_front(crate::projects::MAIN);
                // The copy of the last session may be the only one of what the repair could not bring back.
                if !complete && self.session.file_name.is_none() {
                    self.session.mark_unsaved();
                }
            }
        }
        self.request_replace(ctx, Replace::Path(name));
    }

    /// The question about the repair of a project folder that did not open. Cancel leaves the
    /// folder as it is.
    pub(super) fn repair_window(&mut self, ctx: &egui::Context) {
        let Some(r) = self.repair.as_mut().filter(|r| r.asks()) else { return };
        let (mut go, mut cancel) = (false, false);
        egui::Modal::new(egui::Id::unique("repair_project_folder")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(tr("Repair project folder"));
            ui.label(RichText::new(&r.name).weak());
            ui.label(&r.error);
            ui.add_space(8.0);
            let button = match &r.step {
                Step::Ask(plan) => {
                    plan_text(ui, plan);
                    if r.then == Then::Reopened && !complete(plan) {
                        ui.label(tr("The copy of the last session stays open until you agree to replace it."));
                    }
                    tr("Repair project folder")
                }
                Step::Blocked(why) => {
                    ui.label(why);
                    tr("Try again")
                }
                Step::Planning(_) | Step::Applying { .. } => {
                    ui.label(tr("Repairing the project folder"));
                    ui.add(egui::ProgressBar::new(0.0).animate(true));
                    return;
                }
            };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go = ui.button(button).clicked();
                cancel = ui.button(tr("Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if cancel {
            self.repair = None;
        } else if go {
            self.agree_repair(ctx);
        }
    }

    /// The button of the question: makes the repair shown, or plans it again for a folder
    /// another program had open.
    fn agree_repair(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.repair else { return };
        r.step = match &r.step {
            Step::Ask(plan) => {
                let (plan, complete) = (plan.clone(), complete(plan));
                Step::Applying { job: Job::start(tr("Repairing the project folder").to_string(), ctx, move || plan.apply().map_err(coded)), complete }
            }
            Step::Blocked(_) => plan_job(ctx, &r.name),
            Step::Planning(_) | Step::Applying { .. } => return,
        };
    }
}

#[cfg(test)]
mod tests;
