use super::*;
use crate::icons::{self, Icon};
use egui::{pos2, Event, PointerButton, Pos2, RawInput, Vec2};

/// One frame of `draw` with `events`, 0.4 s after the last: the texts drawn, with their places.
fn frame(ctx: &Context, events: Vec<Event>, draw: &mut dyn FnMut(&mut Ui)) -> Vec<(String, Rect)> {
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.0))), events, time: Some(ctx.input(|i| i.time) + 0.4), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| draw(ui));
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect()
}

fn click(ctx: &Context, pos: Pos2, button: PointerButton, draw: &mut dyn FnMut(&mut Ui)) -> Vec<(String, Rect)> {
    let event = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
    frame(ctx, vec![Event::PointerMoved(pos)], draw);
    frame(ctx, vec![event(true)], draw);
    frame(ctx, vec![event(false)], draw);
    frame(ctx, Vec::new(), draw);
    frame(ctx, Vec::new(), draw)
}

fn at(texts: &[(String, Rect)], text: &str) -> Pos2 {
    texts.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("{text} is not among {texts:?}")).1.center()
}

fn has(texts: &[(String, Rect)], text: &str) -> bool {
    texts.iter().any(|(t, _)| t == text)
}

/// Three rows in a grid with a text field, a button to delete and one greyed with a reason; what was pressed.
fn rows(names: &mut Vec<String>, pressed: &mut Vec<String>, ui: &mut Ui) {
    egui::Grid::new("rows").show(ui, |ui| {
        let mut gone = None;
        for (i, name) in names.iter_mut().enumerate() {
            let row = begin(ui, name.as_str());
            ui.label(name.as_str());
            ui.text_edit_singleline(&mut String::new());
            if icons::button(ui, Icon::Delete, "Delete row").clicked() {
                gone = Some(i);
            }
            if ui.add_enabled(false, egui::Button::new("…")).offered("Lock row").refused("Not now").clicked() {
                pressed.push("lock".into());
            }
            ui.end_row();
            row.end(ui);
        }
        if let Some(i) = gone {
            pressed.push(names.remove(i));
        }
    });
}

#[test]
fn a_right_click_anywhere_on_a_row_lists_its_buttons_and_an_entry_presses_the_one_of_that_row() {
    let ctx = Context::default();
    let (mut names, mut pressed) = (vec!["One".to_string(), "Two".into(), "Three".into()], Vec::new());
    let mut draw = |ui: &mut Ui| rows(&mut names, &mut pressed, ui);
    frame(&ctx, Vec::new(), &mut draw);
    let texts = frame(&ctx, Vec::new(), &mut draw);
    assert!(!has(&texts, "Delete row"));
    let two = at(&texts, "Two");
    // On the label, on the text field, and on the row beside its cells.
    for x in [two.x, two.x + 120.0, 580.0] {
        let shown = click(&ctx, pos2(x, two.y), PointerButton::Secondary, &mut draw);
        assert!(has(&shown, "Delete row") && has(&shown, "Lock row"), "at {x}: {shown:?}");
        let shown = click(&ctx, pos2(590.0, 590.0), PointerButton::Primary, &mut draw);
        assert!(!has(&shown, "Delete row"), "closed");
    }
    let shown = click(&ctx, two, PointerButton::Secondary, &mut draw);
    click(&ctx, at(&shown, "Lock row"), PointerButton::Primary, &mut draw);
    let shown = click(&ctx, two, PointerButton::Secondary, &mut draw);
    let shown = click(&ctx, at(&shown, "Delete row"), PointerButton::Primary, &mut draw);
    assert!(!has(&shown, "Delete row") && !has(&shown, "Two"));
    assert_eq!((names, pressed), (vec!["One".to_string(), "Three".into()], vec!["Two".to_string()]), "once, and the greyed one never");
}

#[test]
fn a_right_click_on_a_row_selects_it_and_shows_the_actions_on_the_selection() {
    let ctx = Context::default();
    let (mut selected, mut renamed) = (None, Vec::new());
    let mut draw = |ui: &mut Ui| {
        for name in ["One", "Two"] {
            if ui.selectable_label(selected == Some(name), name).opens("names", selected == Some(name)).clicked() {
                // As a row that toggles.
                selected = if selected == Some(name) { None } else { Some(name) };
            }
        }
        let part = actions(ui, "names");
        if let Some(name) = selected {
            if ui.button(format!("Rename {name}")).offered("Rename").clicked() {
                renamed.push(name);
            }
        }
        part.end_actions(ui.ctx());
    };
    let texts = frame(&ctx, Vec::new(), &mut draw);
    let (one, two) = (at(&texts, "One"), at(&texts, "Two"));
    for (at_row, name) in [(two, "Rename Two"), (two, "Rename Two"), (one, "Rename One")] {
        let shown = click(&ctx, at_row, PointerButton::Secondary, &mut draw);
        assert!(has(&shown, name), "a row selected stays selected: {shown:?}");
        click(&ctx, at(&shown, "Rename"), PointerButton::Primary, &mut draw);
    }
    assert_eq!(renamed, ["Two", "Two", "One"]);
}

#[test]
fn an_entry_of_a_row_that_is_gone_is_not_pressed_later() {
    let ctx = Context::default();
    let (mut shown, mut pressed) = (true, 0);
    let mut draw = |ui: &mut Ui, shown: bool| {
        if shown {
            let row = begin(ui, 1);
            ui.horizontal(|ui| {
                ui.label("Row");
                pressed += usize::from(icons::button(ui, Icon::Delete, "Delete row").clicked());
            });
            row.end(ui);
        }
    };
    let texts = frame(&ctx, Vec::new(), &mut |ui| draw(ui, shown));
    let menu = click(&ctx, at(&texts, "Row"), PointerButton::Secondary, &mut |ui| draw(ui, shown));
    let pos = at(&menu, "Delete row");
    let event = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&ctx, vec![Event::PointerMoved(pos)], &mut |ui| draw(ui, shown));
    frame(&ctx, vec![event(true)], &mut |ui| draw(ui, shown));
    frame(&ctx, vec![event(false)], &mut |ui| draw(ui, shown));
    shown = false;
    for _ in 0..5 {
        frame(&ctx, Vec::new(), &mut |ui| draw(ui, shown));
    }
    shown = true;
    for _ in 0..3 {
        frame(&ctx, Vec::new(), &mut |ui| draw(ui, shown));
    }
    assert_eq!(pressed, 0);
}

/// A check box is a switch in the menu; rows beside each other in one line each have their own menu.
#[test]
fn a_switch_is_turned_over_and_rows_in_one_line_have_their_own_menus() {
    let ctx = Context::default();
    let (mut on, mut changes) = ([false, false], 0);
    let mut draw = |ui: &mut Ui| {
        ui.horizontal(|ui| {
            for (i, on) in on.iter_mut().enumerate() {
                let row = begin(ui, i);
                let name = ui.label(format!("Row {i}")).rect;
                let r = ui.checkbox(on, "").offered_switch(&format!("Shown {i}"), on);
                changes += usize::from(r.changed());
                row.end_at(ui, name.union(r.rect));
            }
        });
    };
    frame(&ctx, Vec::new(), &mut draw);
    let texts = frame(&ctx, Vec::new(), &mut draw);
    let texts = click(&ctx, at(&texts, "Row 1"), PointerButton::Secondary, &mut draw);
    assert!(has(&texts, "Shown 1") && !has(&texts, "Shown 0"), "{texts:?}");
    click(&ctx, at(&texts, "Shown 1"), PointerButton::Primary, &mut draw);
    assert_eq!((on, changes), ([false, true], 1));
    assert!(pressing(&ctx));
}
