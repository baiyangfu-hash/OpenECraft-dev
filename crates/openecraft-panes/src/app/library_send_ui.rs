//! Send back… in the *Synchronize library* dialog (roadmap 3.8 PR 3): the library items of the project
//! sent to the folder the dialog compares with, by the rule of `openecraft_core::store::library_send`. The
//! items newer in the project are chosen, a new one only by the user; one the other folder has in a newer or another
//! state is shown and cannot be chosen. Undo of the project does not reach that folder, and the view says so. The
//! choices ([`SendDialog`]) are kept apart from the drawing.

use super::library_items_ui::time_text;
use super::library_sync_ui::{diff_body, folder_of, writes, SyncDialog};
use crate::session::Session;
use openecraft_core::engine::Origin;
use openecraft_core::fsys::Fs;
use openecraft_core::model::standards::GENERAL;
use openecraft_core::store::library_send::{self, Case, SendPlan, SendRow, Sent};
use openecraft_core::store::library_sync::{self, Field, Side};
use openecraft_i18n::{tr, tr_fmt};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The plan of a send and what the user chose.
pub struct SendDialog {
    fs: Fs,
    pub target: PathBuf,
    pub plan: SendPlan,
    project: Side,
    master: Side,
    /// The names of the items to send ([`SendRow::name`]).
    chosen: BTreeSet<String>,
    /// The writes of the project the plan was made for.
    made: (u64, u64),
    /// The row whose diff is shown, with the fields sending it changes there.
    pub shown: Option<(String, Option<Vec<Field>>)>,
}

impl SendDialog {
    /// The plan of a send of the session's project to the folder the sync `dialog` compares with; none for the folder of
    /// the project itself.
    pub fn read(dialog: &SyncDialog, session: &mut Session) -> Result<SendDialog, String> {
        session.fold_now();
        let folder = folder_of(session);
        let (target, project, master) = library_send::sides(&**dialog.fs(), &session.prj, folder.as_deref(), &dialog.source, dialog.standard())?;
        let plan = library_send::plan(&project, &master);
        let chosen = plan.rows.iter().filter(|r| r.by_default()).map(SendRow::name).collect();
        Ok(SendDialog { fs: dialog.fs().clone(), target, plan, project, master, chosen, made: writes(session), shown: None })
    }

    pub fn is_chosen(&self, row: &SendRow) -> bool {
        self.chosen.contains(&row.name())
    }

    /// Sends the row of the name `name` or leaves it out; one that cannot be sent stays out.
    pub fn choose(&mut self, name: &str, send: bool) {
        if !send {
            self.chosen.remove(name);
        } else if self.plan.rows.iter().any(|r| r.case.sendable() && r.name() == name) {
            self.chosen.insert(name.to_string());
        }
    }

    /// The number of rows chosen.
    pub fn count(&self) -> usize {
        self.chosen.len()
    }

    /// Shows what sending the row of the name `name` changes.
    pub fn show(&mut self, name: &str) {
        let row = self.plan.rows.iter().find(|r| r.name() == name);
        self.shown = row.map(|r| (r.name(), library_sync::item_diff(&self.master, &self.project, &r.row)));
    }

    /// Writes the chosen items into the folder. When the project changed since the plan was made, nothing is sent.
    pub fn send(&self, session: &Session) -> Result<Sent, String> {
        if writes(session) != self.made {
            return Err(super::stale_list().to_string());
        }
        let mut writer = session.writer.beside();
        writer.set_origin(Origin::Editor);
        library_send::send(&self.fs, &self.target, &self.project, Some(&self.chosen), writer)
    }
}

/// The case of a row as shown.
pub fn case_text(case: Case) -> &'static str {
    match case {
        Case::Newer => tr("Newer in the project"),
        Case::New => tr("Only in the project"),
        Case::NewerInMaster => tr("Newer in the target"),
        Case::BothChanged => tr("Changed on both sides"),
        Case::NoHistory => tr("Changed on both sides, no history"),
        Case::RemovedInMaster => tr("Removed in the target"),
        Case::RemovedInProject => tr("Removed in the project"),
    }
}

/// What a click asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendAction {
    Send,
    /// Back to the sync.
    Back,
}

/// The body of the view.
pub fn library_send_body(d: &mut SendDialog, error: Option<&str>, ui: &mut egui::Ui) -> Option<SendAction> {
    let mut action = None;
    ui.label(tr_fmt!("Target: {}", d.target.display()));
    if d.master.standard() != GENERAL {
        ui.label(tr_fmt!("Standard: {}", d.master.standard()));
    }
    ui.colored_label(ui.visuals().warn_fg_color, tr("The items are written into this folder for everyone who uses it. Undo does not take them back there."));
    if let Some(e) = error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    ui.weak(tr_fmt!("{} library items are the same on both sides.", d.plan.same));
    ui.separator();
    let rows = d.plan.rows.clone();
    if rows.is_empty() {
        ui.label(tr("Nothing to send: the target has every library item of the project as it is."));
    } else {
        let height = if d.shown.is_some() { (ui.available_height() - 40.0) * 0.5 } else { ui.available_height() - 40.0 };
        egui::ScrollArea::vertical().id_salt("library_send_rows").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("library_send_grid").striped(true).num_columns(6).show(ui, |ui| {
                for title in [tr("Send"), tr("Kind"), tr("Key"), tr("Case"), tr("Project"), tr("Target folder")] {
                    ui.strong(title);
                }
                ui.end_row();
                for r in &rows {
                    let name = r.name();
                    let mut send = d.is_chosen(r);
                    let hover = if r.case.sendable() { tr("Chosen: the item is written into the target with its revisions") } else { tr("The target's state is never overwritten: synchronize the item first") };
                    if ui.add_enabled(r.case.sendable(), egui::Checkbox::without_text(&mut send)).on_hover_text(hover).on_disabled_hover_text(hover).changed() {
                        d.choose(&name, send);
                    }
                    ui.label(&r.row.kind);
                    let selected = d.shown.as_ref().is_some_and(|(n, _)| *n == name);
                    let key = ui.selectable_label(selected, &r.row.key);
                    if key.clicked() {
                        d.show(&name);
                    }
                    if r.case.sendable() {
                        ui.label(case_text(r.case));
                    } else {
                        ui.colored_label(ui.visuals().warn_fg_color, case_text(r.case));
                    }
                    ui.label(r.project_changed().map(time_text).unwrap_or_default());
                    ui.label(r.master_changed().map(time_text).unwrap_or_default());
                    ui.end_row();
                }
            });
        });
    }
    if let Some((name, fields)) = &d.shown {
        ui.separator();
        diff_body(ui, name, fields.as_deref(), [tr("Target folder"), tr("Project")]);
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.add_enabled(d.count() > 0, egui::Button::new(tr("Send"))).clicked() {
            action = Some(SendAction::Send);
        }
        ui.weak(tr_fmt!("{} of {} items chosen", d.count(), rows.len()));
        if ui.button(tr("Back")).clicked() {
            action = Some(SendAction::Back);
        }
    });
    action
}

#[cfg(test)]
mod tests;
