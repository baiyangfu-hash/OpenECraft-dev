//! Cross reference settings: format, structure, interruption points, contact images.

use crate::session::Session;
use openecraft_core::engine::{FieldValue, Op, TypedOp};
use openecraft_core::model::{ContactImageForm, ContactImageOptions, ContactImagePlace, CrossRefs, InterruptionMode, XrefPage, XrefStructure};
use openecraft_core::references;
use openecraft_i18n::tr;

/// The cross reference settings `after` instead of the project's, as an edit that stays open while the user types or
/// clicks: one undo step at the commit after the gesture.
pub fn open_xref(session: &mut Session, after: CrossRefs) -> Result<(), String> {
    if after == session.prj.xref {
        return Ok(());
    }
    // Made from the project's own field: the op fits.
    let op = TypedOp::set_field(FieldValue::xref(session.prj.xref.clone()), FieldValue::xref(after));
    session.apply_ops(vec![Op::Typed(op)]).map_err(|e| e.to_string())
}

pub fn structure_title(s: XrefStructure) -> &'static str {
    match s {
        XrefStructure::Different => tr("When it differs from the page"),
        XrefStructure::Always => tr("Always"),
        XrefStructure::Never => tr("Never"),
    }
}

pub fn page_title(p: XrefPage) -> &'static str {
    match p {
        XrefPage::Full => tr("Full page name"),
        XrefPage::LocalInSection => tr("Number within the section if the target is in the same section"),
    }
}

pub fn interruption_title(m: InterruptionMode) -> &'static str {
    match m {
        InterruptionMode::All => tr("All other points of the name"),
        InterruptionMode::Star => tr("Star: the first point refers to all, the others to it"),
        InterruptionMode::Pairs => tr("Pairs in schematic order (1-2, 3-4 …)"),
        InterruptionMode::Chain => tr("Chain: outgoing points to the next page, incoming points to the previous one"),
    }
}

pub fn display_title(d: references::Display) -> &'static str {
    match d {
        references::Display::Automatic => tr("Automatic"),
        references::Display::Never => tr("Never"),
        references::Display::Always => tr("Always"),
    }
}

/// The display switch of the cross references (`own`: the stored value, empty for
/// none) with `inherit` as the entry of no value. Gives the value picked.
pub fn display_row(ui: &mut egui::Ui, id: &str, own: &str, inherit: &'static str) -> Option<String> {
    ui.horizontal(|ui| {
        ui.label(tr("Cross references"));
        display_field(ui, id, own, inherit)
    })
    .inner
}

/// Only the combo box of [`display_row`], for aligned two-column grids.
pub fn display_field(ui: &mut egui::Ui, id: &str, own: &str, inherit: &'static str) -> Option<String> {
    let title = |v: &str| references::Display::from_code(v).map_or(inherit, display_title);
    let mut chosen = own.to_string();
    egui::ComboBox::from_id_salt(id).selected_text(title(&chosen)).show_ui(ui, |ui| {
        ui.selectable_value(&mut chosen, String::new(), inherit);
        for d in references::Display::ALL {
            ui.selectable_value(&mut chosen, d.code().to_string(), display_title(d));
        }
    })
    .response
    .on_hover_text(tr("Automatic: as the drawing decides; Never: no cross references; Always: also those the function beside it of the same device shows"));
    (chosen != own).then_some(chosen)
}

pub fn contact_image_place_title(p: ContactImagePlace) -> &'static str {
    match p {
        ContactImagePlace::Symbol => tr("Below the symbol"),
        ContactImagePlace::PageBottom => tr("At the bottom of the page"),
        ContactImagePlace::None => tr("No contact image"),
    }
}

pub fn contact_image_form_title(f: ContactImageForm) -> &'static str {
    match f {
        ContactImageForm::Mirror => tr("Contacts with connection points"),
        ContactImageForm::Cross => tr("Cross with cross references"),
        ContactImageForm::Table => tr("Table with cross references"),
    }
}

fn contact_image_flag_title(name: &str) -> (&'static str, &'static str) {
    match name {
        "references_left" => (tr("Cross references on the left"), tr("In rows left of the contacts, upright above them")),
        "upright" => (tr("Arrange vertically"), tr("The contacts stand upright side by side; a table has its headings on the left")),
        "underline_nc" => (tr("Underline normally closed contacts"), tr("Underlines the cross references of normally closed and changeover contacts")),
        "small_texts" => (tr("Small texts"), tr("Smaller cross references and connection point designations")),
        "hide_first_pin" => (tr("Hide the first designation"), tr("Leaves out the first connection point designation of each contact")),
        "hide_second_pin" => (tr("Hide the second designation"), tr("Leaves out the second connection point designation of each contact")),
        _ => (tr("Only placed contacts"), tr("Leaves out the contacts of the parts that are not placed")),
    }
}

/// Does the option change a contact image of the form.
fn flag_applies(name: &str, form: ContactImageForm) -> bool {
    match name {
        "references_left" | "hide_first_pin" | "hide_second_pin" => form == ContactImageForm::Mirror,
        "upright" | "placed_only" => form != ContactImageForm::Cross,
        _ => true,
    }
}

/// Form and options of a contact image: of the project or of one device.
pub fn contact_image_style_ui(ui: &mut egui::Ui, id: &str, form: &mut ContactImageForm, options: &mut ContactImageOptions) {
    ui.horizontal_wrapped(|ui| {
        for f in ContactImageForm::ALL {
            ui.radio_value(form, f, contact_image_form_title(f));
        }
    });
    for (name, field) in ContactImageOptions::FLAGS {
        let (title, hint) = contact_image_flag_title(name);
        ui.add_enabled(flag_applies(name, *form), egui::Checkbox::new(field(options), title)).on_hover_text(hint);
    }
    if *form != ContactImageForm::Table {
        return;
    }
    egui::Grid::new((id, "contact_headings")).num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
        for ((_, field), title) in ContactImageOptions::HEADINGS.into_iter().zip([tr("Heading of main contacts"), tr("Heading of normally open contacts"), tr("Heading of normally closed contacts")]) {
            ui.label(title);
            ui.add(egui::TextEdit::singleline(field(options)).desired_width(60.0)).on_hover_text(tr("Empty: the contact itself"));
            ui.end_row();
        }
    });
}
