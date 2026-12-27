//! The right-click menu of a row: the buttons the row has already, by name (roadmap 1.16, point 2 of #221).
//!
//! A pane marks where a row begins and ends ([`begin`], [`Row::end`]). The icon buttons between are the entries of its
//! menu, others are added with [`Offered::offered`]. An entry presses its button: what the menu does, how it is undone
//! and when it is greyed cannot differ from the row. Where the actions stand elsewhere in the pane and work on the
//! selected row, that part is marked with [`actions`], and the rows open its menu with [`Offered::opens`]: a right
//! click selects the row first.

use egui::{Context, Id, Popup, Rect, Response, SetOpenCommand, Ui};
use std::cell::RefCell;

/// A button of a row, as the menu shows it.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    label: String,
    enabled: bool,
    /// Why it is greyed.
    reason: String,
    /// A switch, and whether it is on.
    on: Option<bool>,
}

/// A row or a part with actions being drawn.
struct Open {
    id: Id,
    layer: egui::LayerId,
    entries: Vec<Entry>,
}

thread_local! {
    /// The rows being drawn, the innermost last.
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

/// The entry chosen in the menu of a row: its place among the entries of the same name, and the pass it was chosen in.
#[derive(Clone, Default)]
struct Pressed {
    label: String,
    nth: usize,
    pass: u64,
}

/// The passes a chosen entry waits for its button: one that is not drawn any more is not pressed later.
const WAITS: u64 = 3;

/// A row being drawn ([`begin`]). Dropped without [`Row::end`] it has no menu.
#[must_use = "a row has a menu once it ends"]
pub struct Row {
    id: Id,
    depth: usize,
    top: f32,
    /// Pressed long on a touch screen, or clicked right, where no button is.
    asked: bool,
}

impl Drop for Row {
    fn drop(&mut self) {
        OPEN.with_borrow_mut(|open| open.truncate(self.depth));
    }
}

fn open(ui: &Ui, id: Id) -> Row {
    let depth = OPEN.with_borrow_mut(|open| {
        open.push(Open { id, layer: ui.layer_id(), entries: Vec::new() });
        open.len() - 1
    });
    Row { id, depth, top: ui.cursor().top(), asked: false }
}

/// A row begins at the cursor of `ui`: before its first cell in a grid, before its `ui.horizontal` elsewhere. `id` names
/// what the row shows (the ID of the object, not its place), once in the pane.
pub fn begin(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug) -> Row {
    let mut row = open(ui, Id::unique(("row_menu", ui.scope_id(), id)));
    // Below the buttons of the row, where it was drawn last; no stop of the Tab key.
    let place = row.id.with("place");
    if let Some(rect) = ui.data(|d| d.get_temp::<Rect>(place)) {
        row.asked = ui.interact(rect, place, egui::Sense::CLICK).secondary_clicked();
    }
    row
}

/// The part of a pane begins whose buttons work on the selected row; `group` names it for [`Offered::opens`].
pub fn actions(ui: &Ui, group: &str) -> Row {
    open(ui, group_id(group))
}

fn group_id(group: &str) -> Id {
    Id::unique(("row_menu_actions", group))
}

impl Row {
    fn entries(&self) -> Vec<Entry> {
        OPEN.with_borrow_mut(|open| open.get_mut(self.depth).map(|o| std::mem::take(&mut o.entries)).unwrap_or_default())
    }

    /// The row is drawn, in a grid after `ui.end_row()`: a right click anywhere on it, over the width of `ui`, opens
    /// its menu. Without a button it has none.
    pub fn end(self, ui: &Ui) {
        let entries = self.entries();
        if entries.is_empty() {
            return;
        }
        let across = ui.max_rect().union(ui.min_rect()).intersect(ui.clip_rect()).x_range();
        let rect = Rect::from_x_y_ranges(across, self.top..=(ui.cursor().top() - ui.spacing().item_spacing.y).max(self.top)).intersect(ui.clip_rect());
        let asked = self.asked || (ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect));
        ui.data_mut(|d| d.insert_temp(self.id.with("place"), rect));
        let response = ui.interact(rect, self.id, egui::Sense::hover());
        menu(&response, asked, self.id, &entries);
    }

    /// [`Row::end`] for what stands beside others in one line of `ui`: `rect` is where it is drawn.
    pub fn end_at(self, ui: &Ui, rect: Rect) {
        let entries = self.entries();
        if entries.is_empty() {
            return;
        }
        let rect = rect.intersect(ui.clip_rect());
        let asked = self.asked || (ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect));
        ui.data_mut(|d| d.insert_temp(self.id.with("place"), rect));
        menu(&ui.interact(rect, self.id, egui::Sense::hover()), asked, self.id, &entries);
    }

    /// The part with the actions is drawn: its buttons are the menu of the rows that open it.
    pub fn end_actions(self, ctx: &Context) {
        let entries = self.entries();
        ctx.data_mut(|d| d.insert_temp(self.id, entries));
    }
}

/// The menu with `entries` at `response`, opened where it was `asked` for; an entry chosen waits for its button in `of`.
fn menu(response: &Response, asked: bool, of: Id, entries: &[Entry]) {
    let ctx = &response.ctx;
    let id = Popup::default_response_id(response);
    let again = id.with("again");
    let mut popup = Popup::context_menu(response).open_memory(asked.then_some(SetOpenCommand::Bool(true)));
    // A right click while the menu is open closes it; the next frame opens it at the new spot.
    if ctx.data_mut(|d| d.remove_temp::<bool>(again)).is_some() {
        popup = popup.open_memory(SetOpenCommand::Bool(true));
    } else if asked && Popup::is_id_open(ctx, id) {
        ctx.data_mut(|d| d.insert_temp(again, true));
        ctx.request_repaint();
    }
    popup.show(|ui| {
        for (i, e) in entries.iter().enumerate() {
            let r = ui.add_enabled(e.enabled, egui::Button::selectable(e.on == Some(true), &e.label));
            let r = if e.reason.is_empty() { r } else { r.on_disabled_hover_text(&e.reason) };
            if r.clicked() {
                let nth = entries[..i].iter().filter(|o| o.label == e.label).count();
                let pass = ui.ctx().cumulative_pass_nr();
                ui.data_mut(|d| {
                    d.insert_temp(of.with("pressed"), Pressed { label: e.label.clone(), nth, pass });
                    d.insert_temp(chosen_id(), pass);
                });
                ui.ctx().request_repaint();
                ui.close();
            }
        }
    });
}

/// The answers of buttons and rows, for the menus of this module.
pub trait Offered {
    /// The menu of the row being drawn has this button as `label`; the icon buttons are in it already.
    #[must_use]
    fn offered(self, label: &str) -> Self;
    /// [`Offered::offered`] for a check box: the entry turns `on` over, and the answer is `changed()`.
    #[must_use]
    fn offered_switch(self, label: &str, on: &mut bool) -> Self;
    /// `on_disabled_hover_text` that the menu shows too, for the button added to it last.
    #[must_use]
    fn refused(self, why: &str) -> Self;
    /// A right click on this row chooses it, unless it is `selected` already, and opens the menu of the part `group`
    /// ([`actions`]).
    #[must_use]
    fn opens(self, group: &str, selected: bool) -> Self;
}

impl Offered for Response {
    fn offered(mut self, label: &str) -> Response {
        let entry = Entry { label: label.to_string(), enabled: self.enabled(), reason: String::new(), on: None };
        let place = OPEN.with_borrow_mut(|open| {
            // What stands in a menu or window of its own is no button of the row.
            let row = open.last_mut().filter(|o| o.layer == self.layer_id)?;
            let nth = row.entries.iter().filter(|e| e.label == entry.label).count();
            row.entries.push(entry);
            Some((row.id.with("pressed"), nth))
        });
        let Some((id, nth)) = place else { return self };
        let now = self.ctx.cumulative_pass_nr();
        let pressed = self.ctx.data_mut(|d| {
            let p = d.get_temp::<Pressed>(id)?;
            let mine = p.label == label && p.nth == nth;
            if mine || now.saturating_sub(p.pass) > WAITS {
                d.remove_temp::<Pressed>(id);
            }
            Some(mine && now.saturating_sub(p.pass) <= WAITS)
        });
        if pressed == Some(true) && self.enabled() {
            press(&mut self);
        }
        self
    }

    fn offered_switch(self, label: &str, on: &mut bool) -> Response {
        let before = self.clicked();
        let mut r = self.offered(label);
        OPEN.with_borrow_mut(|open| {
            if let Some(e) = open.last_mut().filter(|o| o.layer == r.layer_id).and_then(|o| o.entries.last_mut()) {
                e.on = Some(*on);
            }
        });
        if r.clicked() && !before {
            *on = !*on;
            r.mark_changed();
        }
        r
    }

    fn refused(self, why: &str) -> Response {
        OPEN.with_borrow_mut(|open| {
            if let Some(e) = open.last_mut().filter(|o| o.layer == self.layer_id).and_then(|o| o.entries.last_mut()) {
                e.reason = why.to_string();
            }
        });
        self.on_disabled_hover_text(why)
    }

    fn opens(mut self, group: &str, selected: bool) -> Response {
        let group = group_id(group);
        let due = self.id.with("row_menu_due");
        // The actions are those of the row chosen before until it is drawn chosen.
        let now = self.ctx.cumulative_pass_nr();
        let asked = self.ctx.data(|d| d.get_temp::<u64>(due));
        let entries: Vec<Entry> = self.ctx.data(|d| d.get_temp(group)).unwrap_or_default();
        if entries.is_empty() {
            // None yet, or a part that has none for this row.
            if asked.is_some_and(|at| now.saturating_sub(at) <= WAITS) {
                self.ctx.request_repaint();
            }
        } else {
            self.ctx.data_mut(|d| d.remove_temp::<u64>(due));
            menu(&self, asked.is_some_and(|at| now.saturating_sub(at) <= WAITS), group, &entries);
        }
        if self.secondary_clicked() {
            self.ctx.data_mut(|d| d.insert_temp(due, now));
            self.ctx.request_repaint();
            if !selected {
                press(&mut self);
            }
        }
        self
    }
}

fn chosen_id() -> Id {
    Id::unique("row_menu_chosen")
}

/// Whether an entry was chosen in the passes just before: its button is pressed now, although no input came to the view.
pub fn pressing(ctx: &Context) -> bool {
    let now = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<u64>(chosen_id())).is_some_and(|at| now.saturating_sub(at) <= WAITS)
}

/// `response` counts as clicked, as by the Enter key.
fn press(response: &mut Response) {
    response.flags.insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
}

#[cfg(test)]
mod tests;
