use super::*;
use crate::app::tests::opened_demo;
use crate::commands::Cmd;

#[test]
fn the_dialog_opens_for_the_selected_device_and_closes_with_it() {
    let (ctx, mut app) = opened_demo();
    app.editor.selection.clear();
    assert!(!app.cmd_enabled(Cmd::FunctionTexts));
    let page = app.session.page;
    let (id, tag) = app.session.prj.pages[page].symbols.iter().find(|s| s.tag == "-Q1").map(|s| (s.id, s.tag.clone())).unwrap();
    app.editor.selection = [id].into();
    assert!(app.cmd_enabled(Cmd::FunctionTexts));
    app.run(&ctx, Cmd::FunctionTexts);
    let shown = |app: &mut App| super::super::test_steps::texts_seen(&ctx, |ui| app.function_texts_window(&ui.ctx().clone()));
    assert!(shown(&mut app).iter().any(|t| t.contains(&tag)));
    assert_eq!(app.function_texts.as_ref().unwrap().tag, tag);
    app.named_step(&ctx, "rename_device", serde_json::json!({ "tag": tag, "new_tag": "-Q99" })).unwrap();
    shown(&mut app);
    assert!(app.function_texts.is_none());
}
