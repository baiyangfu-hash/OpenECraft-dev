//! File › Rescue copy: a copy of a project that cannot be saved or opened for numbers no file can hold (`core::rescue`).

use egui::RichText;
use openecraft_core::model::unreadable::copy::Rule;
use openecraft_core::rescue::Rescue;
use openecraft_i18n::{tr, tr_fmt};
use std::collections::BTreeMap;

/// The dialog: the project to copy and the values typed for the numbers it needs.
pub struct RescueUi {
    rescue: Rescue,
    /// The name of the project or of its file.
    name: String,
    /// The text typed for each field a value is needed for.
    typed: BTreeMap<String, String>,
}

/// What the dialog is to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Stay,
    Save,
    Close,
}

impl RescueUi {
    pub fn new(rescue: Rescue, name: String) -> RescueUi {
        let typed = rescue.asked().into_iter().map(|m| (m.path.clone(), String::new())).collect();
        RescueUi { rescue, name, typed }
    }

    pub fn rescue(&self) -> &Rescue {
        &self.rescue
    }

    /// The file the copy is saved as, by the extension `ext`.
    pub fn file_name(&self, ext: &str) -> String {
        openecraft_core::projects::file_name(&tr_fmt!("{} copy", self.name), ext)
    }

    /// The values typed; none while one is missing or no number.
    pub fn values(&self) -> Option<BTreeMap<String, f64>> {
        self.typed.iter().map(|(path, text)| Some((path.clone(), number(text)?))).collect()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Step {
        let mut step = Step::Stay;
        ui.label(tr_fmt!("{} holds numbers no file can hold. The copy is a new project; the original stays as it is.", self.name));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            if !self.typed.is_empty() {
                ui.label(RichText::new(tr("Values only you can tell")).strong()).on_hover_text(tr("A made-up value here could let a check pass that must not"));
                for (path, text) in &mut self.typed {
                    let place = self.rescue.missing().iter().find(|m| m.path == *path).map_or(path.as_str(), |m| m.place.as_str());
                    ui.horizontal(|ui| {
                        ui.add(openecraft_ui::ui_kit::text_field(ui, text, 90.0));
                        ui.label(place);
                    });
                    if !text.trim().is_empty() && number(text).is_none() {
                        ui.colored_label(crate::style::lock(), tr("Not a number"));
                    }
                }
                ui.add_space(4.0);
            }
            for (rule, title) in [(Rule::NotSet, tr("Not set in the copy")), (Rule::Default, tr("The default of the field in the copy"))] {
                let places: Vec<&str> = self.rescue.missing().iter().filter(|m| m.rule == rule).map(|m| m.place.as_str()).collect();
                if !places.is_empty() {
                    ui.label(RichText::new(title).strong());
                    places.into_iter().for_each(|place| _ = ui.label(place));
                    ui.add_space(4.0);
                }
            }
        });
        ui.label(RichText::new(tr("The list stays in the copy, as the project property \"Replaced values\".")).weak());
        ui.horizontal(|ui| {
            if ui.add_enabled(self.values().is_some(), egui::Button::new(tr("Save copy…"))).clicked() {
                step = Step::Save;
            }
            if ui.button(tr("Cancel")).clicked() {
                step = Step::Close;
            }
        });
        step
    }

    /// Types `text` for the field `path`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_value(&mut self, path: &str, text: &str) {
        self.typed.insert(path.into(), text.into());
    }
}

/// A number as typed, with a point or a comma.
fn number(text: &str) -> Option<f64> {
    text.trim().replace(',', ".").parse::<f64>().ok().filter(|v| (*v as f32).is_finite())
}

#[cfg(test)]
mod tests;
