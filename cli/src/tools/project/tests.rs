use super::*;
use crate::testing::*;

#[test]
fn new_project_saves_and_refuses_to_drop_changes() {
    let dir = temp_dir("project-new");
    let file = dir.join("p.oec");
    let mut s = session();
    let info = run(&mut s, "new_project", json!({ "name": "Plant", "path": file.to_str().unwrap() })).unwrap();
    assert_eq!(info["name"], "Plant");
    assert_eq!(info["unsaved"], false);
    assert!(file.exists());

    run(&mut s, "set_project_info", json!({ "company": "ACME", "properties": { "Line": "3" } })).unwrap();
    let err = run(&mut s, "open_project", json!({ "path": file.to_str().unwrap() })).unwrap_err();
    assert!(err.contains("unsaved changes"), "{err}");
    let info = run(&mut s, "open_project", json!({ "path": file.to_str().unwrap(), "discard": true })).unwrap();
    assert_eq!(info["company"], "");

    let demo = run(&mut s, "new_project", json!({ "demo": true })).unwrap();
    assert!(demo["pages"].as_u64().unwrap() > 1);
    assert_eq!(demo["errors"], known_gaps(s.project().unwrap()).0);

    // An existing file is only replaced on request.
    let err = run(&mut s, "new_project", json!({ "name": "Other", "path": file.to_str().unwrap(), "discard": true })).unwrap_err();
    assert!(err.contains("exists already"), "{err}");
    let info = run(&mut s, "new_project", json!({ "name": "Other", "path": file.to_str().unwrap(), "overwrite": true, "discard": true })).unwrap();
    assert_eq!(info["name"], "Other");
}

#[test]
fn renumbering_and_undo() {
    let mut s = session();
    run(&mut s, "new_project", json!({ "demo": true })).unwrap();
    run(&mut s, "renumber_wires", json!({ "overwrite_fixed": true })).unwrap();
    let before = s.project().unwrap().clone();
    run(&mut s, "add_text", json!({ "page": "2", "x": 0, "y": 0, "text": "x" })).unwrap();
    assert_eq!(run(&mut s, "undo", json!({})).unwrap()["undone"], true);
    assert_eq!(s.project().unwrap(), &before);
    assert_eq!(run(&mut s, "redo", json!({})).unwrap()["redone"], true);
    assert_ne!(s.project().unwrap(), &before);
}

#[test]
fn projects_from_templates() {
    let mut s = session();
    let out = run(&mut s, "new_project", json!({ "template": "Machine", "name": "Line 2" })).unwrap();
    assert_eq!(out["name"], "Line 2");
    assert!(s.project().unwrap().pages.len() > 5);
    assert!(run(&mut s, "new_project", json!({ "template": "no-such-template.oec", "discard": true })).is_err());
}

#[test]
fn examples_are_listed_and_opened() {
    let mut s = session();
    let list = run(&mut s, "list_examples", json!({})).unwrap();
    let names: Vec<&str> = list.as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names.first(), Some(&"lamp_circuit"));
    for name in names {
        let info = run(&mut s, "new_project", json!({ "example": name, "discard": true })).unwrap();
        let (errors, warnings) = known_gaps(s.project().unwrap());
        assert_eq!((&info["errors"], &info["warnings"]), (&json!(errors), &json!(warnings)), "{name}");
    }
    let err = run(&mut s, "new_project", json!({ "example": "nothing", "discard": true })).unwrap_err();
    assert!(err.contains("list_examples"), "{err}");
}

#[test]
fn templates_by_name_in_any_case_and_properties_of_any_scalar() {
    let mut s = session();
    let info = run(&mut s, "new_project", json!({ "template": "machine" })).unwrap();
    assert!(info["pages"].as_u64().unwrap() > 1);
    let err = run(&mut s, "new_project", json!({ "template": "nosuch", "discard": true })).unwrap_err();
    assert!(err.contains("give a built-in one (") && err.contains("Machine"), "{err}");
    let info = run(&mut s, "set_project_info", json!({ "properties": { "Customer": 5, "Rated": true, "Line": "3" } })).unwrap();
    assert_eq!(info["properties"], json!({ "Customer": "5", "Line": "3", "Rated": "true", "project.iso_text_heights": "true" }));
    let info = run(&mut s, "set_project_info", json!({ "properties": { "Customer": null, "Line": "" } })).unwrap();
    assert_eq!(info["properties"], json!({ "Rated": "true", "project.iso_text_heights": "true" }));
    assert!(run(&mut s, "set_project_info", json!({ "properties": { "List": [1] } })).is_err());
    assert_eq!(s.project().unwrap().info.properties.len(), 2, "nothing is changed by a refused call");
}

/// The smallest project of Elektroplanung: a project chunk with a name and its end.
fn epr(name: &str) -> Vec<u8> {
    let mut payload = vec![0u8; 152];
    payload[..name.len()].copy_from_slice(name.as_bytes());
    let mut file = b"EP16\x99PRJ".to_vec();
    file.extend(152u16.to_le_bytes());
    file.extend((!152u16).to_le_bytes());
    file.extend(&payload);
    file.extend(payload.iter().map(|b| *b as i32).sum::<i32>().to_le_bytes());
    file.extend(b"\x99END");
    file
}

#[test]
fn projects_of_other_programs_are_imported() {
    let dir = temp_dir("project-import");
    let file = dir.join("Garage.EPR");
    std::fs::write(&file, epr("Garage")).unwrap();
    let mut s = session();
    let info = run(&mut s, "import_project", json!({ "path": file.to_str().unwrap() })).unwrap();
    assert_eq!((&info["name"], &info["importer"], &info["pages"]), (&json!("Garage"), &json!("epr"), &json!(1)));
    assert!(info["not_imported"].as_array().unwrap().is_empty());
    // The import has no file of its own: saving needs a path, and it counts as unsaved.
    assert_eq!(info["unsaved"], true);
    assert!(run(&mut s, "save_project", json!({})).is_err());
    let err = run(&mut s, "import_project", json!({ "path": file.to_str().unwrap() })).unwrap_err();
    assert!(err.contains("unsaved changes"), "{err}");
    let saved = dir.join("garage.oec");
    run(&mut s, "save_project", json!({ "path": saved.to_str().unwrap() })).unwrap();
    assert_eq!(run(&mut s, "open_project", json!({ "path": saved.to_str().unwrap() })).unwrap()["name"], "Garage");

    // Another file, an unknown importer, a file that is no project of the program.
    let other = dir.join("notes.txt");
    std::fs::write(&other, "EP16").unwrap();
    let err = run(&mut s, "import_project", json!({ "path": other.to_str().unwrap() })).unwrap_err();
    assert!(err.contains("epr (.epr)"), "{err}");
    let err = run(&mut s, "import_project", json!({ "path": other.to_str().unwrap(), "importer": "nope" })).unwrap_err();
    assert!(err.contains("nope") && err.contains("epr (.epr)"), "{err}");
    assert!(run(&mut s, "import_project", json!({ "path": other.to_str().unwrap(), "importer": "epr" })).is_err());
    assert_eq!(s.project().unwrap().info.name, "Garage");

    // The parameters of the importer are options.
    let fit = json!({ "path": file.to_str().unwrap(), "options": "fit=true", "discard": true });
    assert_eq!(run(&mut s, "import_project", fit).unwrap()["name"], "Garage");
    let err = run(&mut s, "import_project", json!({ "path": file.to_str().unwrap(), "options": "shrink=true", "discard": true })).unwrap_err();
    assert!(err.contains("shrink"), "{err}");

    // What to know before the import: nothing is imported, the open project stays.
    run(&mut s, "set_project_info", json!({ "name": "Changed" })).unwrap();
    let seen = run(&mut s, "import_project", json!({ "path": file.to_str().unwrap(), "inspect": true })).unwrap();
    assert_eq!((&seen["importer"], &seen["notes"], &seen["parameters"][0]["name"]), (&json!("epr"), &json!([]), &json!("fit")));
    assert_eq!(s.project().unwrap().info.name, "Changed");
}

#[test]
fn a_new_project_without_a_file_extension_is_a_project_folder() {
    let dir = temp_dir("project-new-folder");
    let mut s = session();
    run(&mut s, "new_project", json!({ "name": "Plant", "path": dir.join("plant").to_str().unwrap() })).unwrap();
    assert!(dir.join("plant.oecproj").is_file() || dir.join("plant").join("plant.oecproj").is_file(), "{:?}", std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>()));
}

#[test]
fn new_project_from_the_wizard() {
    let mut s = session();
    let info = run(&mut s, "new_project", json!({ "wizard": { "building": "two_family", "units": 2, "general": true, "operator": "de-stromnetz-berlin", "site": { "street": "Unter den Linden 1" } } })).unwrap();
    assert_eq!(info["name"].as_str(), Some("Unter den Linden 1"));
    assert_eq!(s.project().unwrap().grid.operator, "de-stromnetz-berlin");
    assert_eq!(s.project().unwrap().layout.enclosures.len(), 1);
    assert!(run(&mut s, "new_project", json!({ "wizard": { "units": "many" }, "discard": true })).unwrap_err().contains("wizard"));
}

/// Roadmap 6.3 PR 2: a grid operator profile with a rule-set check, imported from a file,
/// flags the meter cabinet only while its operator is the project's.
#[test]
fn the_checks_of_a_grid_operator_profile_flag_the_cabinet_of_its_operator_only() {
    let mut s = session();
    run(&mut s, "new_project", json!({ "wizard": { "building": "single_family", "mounting": "three_point", "general": true, "operator": "de-avacon" } })).unwrap();
    let message = "Plug-in meters (eHZ) only";
    let check = json!({ "scope": "Enclosure", "when": [{ "field": "meter_places", "op": "AtLeast", "value": "1" }], "require": { "field": "mountings", "op": "NotContains", "value": "three_point" }, "level": "Error", "message": message });
    let file = json!({ "id": "de-local", "name": "Local grid", "country": "DE", "checks": [check] });
    run(&mut s, "import_grid_profiles", json!({ "json": file.to_string() })).unwrap();
    let flagged = |s: &mut crate::session::Session| run(s, "check", json!({})).unwrap().to_string().contains(&format!("{message} (Local grid)"));
    assert!(!flagged(&mut s), "the profile of another operator");
    run(&mut s, "grid_settings", json!({ "operator": "de-local" })).unwrap();
    assert!(flagged(&mut s));
    assert_eq!(run(&mut s, "grid_requirements", json!({})).unwrap()["checks"][0]["check"]["message"], message);
    run(&mut s, "grid_settings", json!({ "operator": "de-avacon" })).unwrap();
    assert!(!flagged(&mut s));
}

/// Answers of the wizard too large for the project are refused as by generate_meter_cabinet; the open project stays.
#[test]
fn new_project_refuses_wizard_numbers_that_are_too_large() {
    let mut s = session();
    run(&mut s, "new_project", json!({ "demo": true })).unwrap();
    let before = s.project().unwrap().clone();
    let e = run(&mut s, "new_project", json!({ "wizard": { "building": "single_family", "operator": "de-bs-netz", "pv_kwp": 1e39 }, "discard": true })).unwrap_err();
    assert_eq!(e, "pv_kwp: 1e+39 is too large");
    assert_eq!(s.project().unwrap(), &before);
}

#[test]
fn opening_a_merged_project_folder_checks_the_project_data() {
    let dir = temp_dir("project-merged");
    let mut s = session();
    let manifest = dir.join("plant").join("plant.oecproj");
    let path = manifest.to_str().unwrap();
    run(&mut s, "new_project", json!({ "demo": true, "path": path })).unwrap();
    let quiet = run(&mut s, "open_project", json!({ "path": path })).unwrap();
    assert!(quiet.get("changed_files").is_none() && quiet.get("data_check").is_none(), "{quiet}");
    // A merge gives a page the id of another one.
    let mut pages: Vec<_> = walk_files(&dir.join("plant").join("pages"));
    pages.sort();
    let id = |text: &str| text.split(',').next().unwrap().to_string();
    let (first, second) = (std::fs::read_to_string(&pages[0]).unwrap(), std::fs::read_to_string(&pages[1]).unwrap());
    std::fs::write(&pages[1], second.replacen(&id(&second), &id(&first), 1)).unwrap();
    let before = folder_bytes(&dir.join("plant"));
    let out = run(&mut s, "open_project", json!({ "path": path })).unwrap();
    assert_eq!(folder_bytes(&dir.join("plant")), before, "the check on open writes nothing into the folder");
    assert_eq!(out["changed_files"].as_array().map(Vec::len), Some(1), "{out}");
    assert_eq!(out["data_check"]["passed"], false, "{out}");
    assert!(out["data_check"]["findings"].as_array().unwrap().iter().any(|f| f["repairable"] == true), "{out}");
    // The open project has no changes: the check repaired nothing.
    assert_eq!(run(&mut s, "project_info", json!({})).unwrap()["unsaved"], false);
    // A half-merged file is named and the project is not opened.
    std::fs::write(&pages[1], format!("        let origin = std::mem::replace(&mut s.origin, openecraft_core::engine::Origin::Editor);
        s.edit_typed("lock_page", |p| {
            let mut next = p.clone();
            next.pages.iter_mut().filter(|p| p.report.is_some()).for_each(|p| p.locked = locked);
            Ok((next, ()))
        })
        .unwrap();
        s.origin = origin;
    };
    lock(&mut s, true);
    for (from, named) in [(0, 1), (4, 0)] {
        let warnings = batch_warnings(&mut s, coils(from, 4));
        assert_eq!(warnings.iter().filter(|w| w.contains("Devices")).count(), named, "{warnings:?}");
        assert!(device_list(&mut s).0, "it stays out of date");
    }
    // Generated once more, the same reason is news again.
    lock(&mut s, false);
    assert_eq!(batch_warnings(&mut s, coils(8, 1)), Vec::<String>::new());
    assert!(!device_list(&mut s).0);
    lock(&mut s, true);
    assert_eq!(batch_warnings(&mut s, coils(9, 4)).len(), 1);
}

#[test]
fn report_pages_deleted_in_a_batch_come_back_and_a_block_never_generated_gets_its_pages() {
    let mut s = with_device_list(true);
    let pages = device_list(&mut s).1;
    let last = s.project().unwrap().pages.iter().rfind(|p| p.report.is_some()).unwrap().name.clone();
    run(&mut s, "batch", json!({ "steps": [{ "command": "delete_page", "args": { "page": last } }, { "command": "set_report_block", "args": { "name": "New", "kind": "device_list", "per_group": false } }] })).unwrap();
    assert_eq!(device_list(&mut s), (false, pages));
    assert!(s.project().unwrap().pages.iter().any(|p| p.report.as_ref().is_some_and(|r| r.block == "New")));
}

/// Roadmap 4.11: new report pages need the right to edit the project; the batch that may only edit pages stands.
#[test]
fn a_batch_without_the_right_to_new_report_pages_names_the_block_once() {
    use openecraft_core::collab::{ProjectRight, Rights};
    let mut s = with_device_list(true);
    coils(0, 4).as_array().unwrap().iter().for_each(|c| _ = run(&mut s, "place_symbol", c["args"].clone()).unwrap());
    s.plugins.set_rights(Rights { project: Some([ProjectRight::View, ProjectRight::EditPages].into()), functions: None });
    for (text, named) in [("One", 1), ("Two", 0)] {
        let warnings = batch_warnings(&mut s, json!([{ "command": "set_page", "args": { "page": "S1", "description": text } }]));
        assert_eq!((warnings.len(), warnings.iter().filter(|w| w.contains("Devices")).count()), (named, named), "{warnings:?}");
        assert!(s.project().unwrap().pages.iter().any(|p| p.name == "S1" && p.description == text));
        assert!(device_list(&mut s).0, "it stays out of date");
    }
}

/// Adds the device -K950 once -K900 is there.
struct Adder;

impl openecraft_api::Plugin for Adder {
    fn info(&self) -> openecraft_api::Info {
        openecraft_api::Info { id: "adder".into(), name: openecraft_api::Text::Borrowed("Adder"), version: "1".into(), description: openecraft_api::Text::Borrowed("") }
    }

    fn register(&self, reg: &mut openecraft_api::Registry) -> Result<(), String> {
        reg.on_change_edit("add", Default::default(), |prj, _| {
            let has = |tag: &str| prj.pages.iter().any(|p| p.symbols.iter().any(|s| s.tag == tag));
            let batch = prj.pages.iter().any(|p| p.name == "S1") && has("-K900");
            Ok(if batch && !has("-K950") { vec![json!({ "command": "place_symbol", "args": { "page": "S1", "symbol": "coil", "x": 200, "y": 160, "tag": "-K950" } })] } else { Vec::new() })
        });
        Ok(())
    }
}

#[test]
fn report_blocks_are_up_to_date_after_the_answer_of_an_event_handler_to_a_batch() {
    let mut s = with_device_list(true);
    s.plugins.add(&Adder, openecraft_api::Origin::BuiltIn).unwrap();
    let answered = |s: &Session| s.project().unwrap().pages.iter().any(|p| p.symbols.iter().any(|y| y.tag == "-K950"));
    let list = |s: &Session| s.project().unwrap().pages.iter().filter(|p| p.report.is_some()).count();
    let (before, pages) = (s.project().unwrap().clone(), list(&s));
    run(&mut s, "batch", json!({ "steps": coils(0, 2) })).unwrap();
    assert!(answered(&s) && !device_list(&mut s).0);
    // Two undo steps: the answer with the pages that follow it, and the batch with its own. Not by the command `undo`,
    // which the handler would answer again.
    assert!(s.undo().unwrap());
    assert!(!answered(&s));
    assert_eq!(list(&s), pages + 1, "the list of the batch");
    assert!(s.undo().unwrap());
    assert!(*s.project().unwrap() == before);
}
