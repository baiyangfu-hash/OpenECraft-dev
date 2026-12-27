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
fn a_connection_is_tracked_over_the_pages() {
    use crate::builtin::testing::*;
    let mut s = new_session();
    for (symbol, tag, y) in [("coil", "-K1", 40), ("coil", "-K2", 80)] {
        run(&mut s, "place_symbol", json!({ "page": "1", "symbol": symbol, "x": 100, "y": y, "tag": tag })).unwrap();
    }
    let wire = run(&mut s, "add_wire", json!({ "page": "1", "points": [[100, 44], [100, 76]] })).unwrap()["ids"][0].clone();
    for extent in ["net", "signal", "potential"] {
        let t = run(&mut s, "track_connection", json!({ "wire": wire, "extent": extent })).unwrap();
        assert_eq!((t["extent"].as_str(), &t["pages"][0]["wires"]), (Some(extent), &json!([wire])), "{t}");
        assert_eq!(t["points"], json!(["-K1:A2", "-K2:A1"]));
    }
    assert!(run(&mut s, "track_connection", json!({ "wire": wire, "extent": "all" })).unwrap_err().contains("net, signal or potential"));
    assert_eq!(run(&mut s, "track_connection", json!({ "wire": 999_999 })).unwrap_err(), "No wire with id 999999");
}
