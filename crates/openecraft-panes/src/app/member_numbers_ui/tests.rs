use super::*;
use crate::app::engineering::steps::{engineering_step, Step};
use crate::app::engineering::{strips_pane, EngineeringUi};
use crate::app::plugs_ui::{plugs_pane, PlugsUi};
use crate::session::Session;
use openecraft_api::Plugins;
use openecraft_core::{plugs, strips};

fn frame<T>(ctx: &egui::Context, events: Vec<egui::Event>, modifiers: egui::Modifiers, mut pane: impl FnMut(&mut egui::Ui) -> T) -> T {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 900.))), events, modifiers, ..Default::default() };
    let mut out = None;
    ctx.run_ui(input, |ui| out = Some(pane(ui))).drop_without_applying_deltas();
    out.unwrap()
}

/// The marks of the rows as clicks on their boxes set them.
#[test]
fn a_click_with_shift_marks_the_rows_between() {
    let ctx = egui::Context::default();
    let mut st = NumberingUi::default();
    let rows = [1, 2, 3, 4, 5];
    let mut at = std::collections::BTreeMap::new();
    let mut draw = |st: &mut NumberingUi, events: Vec<egui::Event>, modifiers| {
        frame(&ctx, events, modifiers, |ui| {
            for id in rows {
                let top = ui.cursor().min;
                st.mark(ui, &rows, id);
                at.insert(id, top + egui::vec2(8.0, 8.0));
            }
        });
        at.clone()
    };
    draw(&mut st, vec![], Default::default());
    let mut click = |st: &mut NumberingUi, id: u64, modifiers: egui::Modifiers| {
        let pos = draw(st, vec![], modifiers)[&id];
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
        draw(st, vec![egui::Event::PointerMoved(pos), button(true)], modifiers);
        draw(st, vec![button(false)], modifiers);
    };
    click(&mut st, 2, Default::default());
    assert_eq!(st.ids(), [2]);
    click(&mut st, 4, egui::Modifiers::SHIFT);
    assert_eq!(st.ids(), [2, 3, 4]);
    click(&mut st, 3, Default::default());
    assert_eq!(st.ids(), [2, 4]);
    // Rows that are gone lose their marks.
    st.keep(&[1, 2]);
    assert_eq!(st.ids(), [2]);
}

#[test]
fn the_number_button_of_the_strip_pane_numbers_the_marked_terminals_in_one_step() {
    let ctx = egui::Context::default();
    let plugins = Plugins::new(Vec::<String>::new());
    let mut session = Session::new(openecraft_core::sample::demo_project(), None);
    session.refresh(&plugins, false);
    let ids: Vec<u64> = strips::terminals(&session.prj, "-X1").iter().map(|t| t.id).collect();
    let mut st = EngineeringUi { strip: "-X1".into(), ..Default::default() };
    st.numbering.open = true;
    st.numbering.rule.start = 20;
    st.numbering.marked = [ids[1], ids[2]].into();
    let out = crate::app::testkit::click(&ctx, tr("Assign numbers"), Default::default(), &mut |ui| strips_pane(&mut session, &plugins, &mut st, true, ui));
    let [step @ Step::Number { .. }] = out.steps.as_slice() else { panic!("{:?}", out.steps) };
    let rev = session.history.rev;
    let message = engineering_step(&mut session, &plugins, &Default::default(), &mut Default::default(), step.clone()).unwrap();
    assert_eq!(message.as_deref(), Some("-X1: 2 terminals renumbered"));
    let labels = |s: &Session| strips::terminals(&s.prj, "-X1").into_iter().map(|t| t.label).collect::<Vec<_>>();
    assert_eq!(labels(&session), ["1", "20", "21", "PE"]);
    assert_eq!(session.history.rev, rev + 1);
    session.undo();
    assert_eq!(labels(&session), ["1", "2", "3", "PE"]);
}

#[test]
fn the_number_button_of_the_plug_pane_numbers_both_sides_of_a_coupled_plug() {
    let ctx = egui::Context::default();
    let plugins = Plugins::new(Vec::<String>::new());
    let mut session = Session::new(openecraft_core::sample::example("connector_handling").unwrap(), None);
    session.refresh(&plugins, false);
    let mut st = PlugsUi { plug: "-X2".into(), ..Default::default() };
    st.numbering.open = true;
    st.numbering.rule = Numbering { start: 11, letters: Letters::Replace, ..Default::default() };
    let out = crate::app::testkit::click(&ctx, tr("Assign numbers"), Default::default(), &mut |ui| plugs_pane(&mut session, &plugins, &mut st, ui));
    assert_eq!(out.error, None);
    let pins = plugs::designations(&session.prj, "-X2");
    assert!(!pins.is_empty() && pins.iter().enumerate().all(|(n, l)| *l == (n + 11).to_string()), "{pins:?}");
    let mates = plugs::designations(&session.prj, "-X3");
    assert!(pins.iter().all(|l| mates.contains(l)), "{mates:?}");
}

/// Roadmap F08.12: the marked rows go to the end in one step.
#[test]
fn the_marked_rows_move_together() {
    let ctx = egui::Context::default();
    let plugins = Plugins::new(Vec::<String>::new());
    let mut session = Session::new(openecraft_core::sample::demo_project(), None);
    session.refresh(&plugins, false);
    let ids: Vec<u64> = strips::terminals(&session.prj, "-X1").iter().map(|t| t.id).collect();
    let mut st = EngineeringUi { strip: "-X1".into(), ..Default::default() };
    st.numbering.marked = [ids[0], ids[2]].into();
    let out = crate::app::testkit::click(&ctx, tr("Marked rows to the end"), Default::default(), &mut |ui| strips_pane(&mut session, &plugins, &mut st, true, ui));
    let [step @ Step::MoveMarked { .. }] = out.steps.as_slice() else { panic!("{:?}", out.steps) };
    let rev = session.history.rev;
    engineering_step(&mut session, &plugins, &Default::default(), &mut Default::default(), step.clone()).unwrap();
    assert_eq!(strips::terminals(&session.prj, "-X1").iter().map(|t| t.id).collect::<Vec<_>>(), [ids[1], ids[3], ids[0], ids[2]]);
    assert_eq!(session.history.rev, rev + 1);
}
