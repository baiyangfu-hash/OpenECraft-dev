use serde_json::json;

#[test]
fn the_table_commands_make_typed_steps_that_undo() {
    use crate::builtin::step_testing::{setup, step};
    use openecraft_core::model::{Cable, SymbolInst};
    let (p, prj) = setup();
    let word = prj.pages.iter().flat_map(|pg| &pg.texts).find(|t| !t.text.is_empty()).unwrap().text.clone();
    step(&p, &prj, "replace_text", json!({ "find": word, "replace": "Changed", "kinds": "text" }), true, &[]);
    step(&p, &prj, "table_replace", json!({ "table": "devices", "column": "Description", "replace": "Motor" }), true, &[]);
    let mut cabled = openecraft_core::model::Project::default();
    cabled.cables.push(Cable { id: 10, tag: "-Shared".into(), ..Default::default() });
    cabled.pages[0].symbols = vec![SymbolInst { id: 11, sym: "coil".into(), tag: "-Shared".into(), ..Default::default() }];
    step(&p, &cabled, "table_set", json!({ "table": "cables", "key": "10", "column": "Cable", "value": "-W20" }), true, &[]);
}

#[test]
fn table_replace_leaves_out_what_a_working_section_keeps() {
    use crate::builtin::testing::run;
    use openecraft_core::model::SymbolInst;
    use openecraft_core::{collab::held, forms::{ReportRoot, ViewDef}};
    let mut s = crate::builtin::testing::new_session();
    let prj = s.project_mut().unwrap();
    *prj = openecraft_core::model::Project::default();
    prj.pages[0].symbols = [(11, "-K1"), (12, "-K2")].map(|(id, tag)| SymbolInst { id, sym: "coil".into(), tag: tag.into(), ..Default::default() }).into();
    prj.next_id = 100;
    prj.forms.view_defs.push(ViewDef { name: "Kept".into(), root: ReportRoot::Device, filter: "device.tag = \"-K2\"".into(), working_section: true, ..Default::default() });
    prj.sync_device_ids();
    let limit = held::take(prj, "sub", "Kept").unwrap();
    held::hold(&mut prj.subprojects, limit);
    let done = run(&mut s, "table_replace", json!({ "table": "devices", "column": "Description", "replace": "Motor" })).unwrap();
    assert_eq!((&done["changed"], &done["kept_by_working_sections"]), (&json!(1), &json!(1)), "{done}");
    assert!(done["kept_because"].as_str().unwrap().contains("Kept (sub)"), "{done}");
    assert!(!s.project_mut().unwrap().devices.get("-K2").is_some_and(|d| d.description == "Motor"));
}
