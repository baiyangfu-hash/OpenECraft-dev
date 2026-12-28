use super::*;
use crate::model::{Cable, Page, PageKind, Part, SymbolInst};
use serde_json::json;

fn project() -> Project {
    let mut prj = Project::default();
    let mut page = Page::new(7, "2", "Motor", PageKind::Schematic);
    page.symbols.push(SymbolInst { id: 9, sym: "coil".into(), tag: "-K1".into(), ..Default::default() });
    prj.pages.insert(0, page);
    prj.cables.push(Cable { tag: "-W1".into(), length: 5.0, diameter: 9.0, ..Default::default() });
    prj.parts.push(Part { number: "P-1".into(), width: 22.5, ..Default::default() });
    prj.sync_device_ids();
    prj
}

fn odd() -> Project {
    let mut prj = project();
    prj.pages[0].symbols[0].pos.x = f32::NAN;
    prj.electrical.supply.voltage = f32::INFINITY;
    prj.electrical.supply.ik_min = f32::NAN;
    prj.electrical.supply.rated_current = f32::NAN;
    prj.cables[0].length = f32::NAN;
    prj.cables[0].diameter = f32::NAN;
    prj
}

fn values(of: &[(&str, f64)]) -> BTreeMap<String, f64> {
    of.iter().map(|(path, v)| (path.to_string(), *v)).collect()
}

/// Nothing a check could pass with is made up: it is asked for, and without it there is no copy.
#[test]
fn a_copy_asks_for_what_has_no_not_set() {
    let damaged = Damaged::of_project(&odd()).unwrap().unwrap();
    let asked: Vec<&str> = damaged.asked().iter().map(|m| m.path.as_str()).collect();
    assert_eq!(asked, ["cables[0].length", "electrical.supply.voltage", "electrical.supply.rated_current"]);
    let e = damaged.copy(&values(&[("cables[0].length", 5.0)]), "Ann", "2026-12-28").unwrap_err();
    assert!(e.contains("electrical.supply.voltage") && e.contains("rated_current") && !e.contains("-W1"), "{e}");
    let all = [("cables[0].length", 5.0), ("electrical.supply.voltage", 400.0), ("electrical.supply.rated_current", 63.0)];
    let (copy, lines) = damaged.copy(&values(&all), "Ann", "2026-12-28").unwrap();
    assert_eq!((copy.electrical.supply.voltage, copy.electrical.supply.rated_current, copy.cables[0].length), (400.0, 63.0, 5.0));
    assert_eq!((copy.electrical.supply.ik_min, copy.cables[0].diameter), (0.0, 0.0));
    assert_eq!(lines.len(), 6);
    // The list stays in the copy, with who entered what.
    let kept = Project::read_json(&copy.checked_json().unwrap()).unwrap().info.properties[NOTE].clone();
    assert!(kept.starts_with("2026-12-28\n") && lines.iter().all(|line| kept.contains(line)), "{kept}");
    assert!(kept.contains("electrical.supply.voltage: 400, entered by Ann") && kept.contains("cables[0].diameter (-W1): not set") && kept.contains("-K1"), "{kept}");
    // Everything else is as it was.
    let mut same = odd();
    (same.electrical, same.cables, same.info) = (copy.electrical.clone(), copy.cables.clone(), copy.info.clone());
    same.pages[0].symbols[0].pos.x = 0.0;
    same.normalize();
    assert!(same.pages == copy.pages && same.parts == copy.parts);
    for wrong in [("cables[1].length", 5.0), ("electrical.supply.voltage", 1e39), ("electrical.supply.voltage", f64::NAN)] {
        let mut all = values(&all);
        all.insert(wrong.0.into(), wrong.1);
        assert!(damaged.copy(&all, "Ann", "").is_err(), "{wrong:?}");
    }
    assert!(Damaged::of_project(&project()).unwrap().is_none());
}

/// A file that cannot be opened gives the same copy: every place is found, not only the first.
#[test]
fn a_file_that_cannot_be_opened_is_copied() {
    let mut prj = project();
    let line = openecraft_parts::Prim2d::Line { a: [1.0; 2], b: [2.0; 2] };
    prj.parts[0].model_2d = Some(openecraft_parts::Shared::new(openecraft_parts::Model2d { prims: vec![line], ..Default::default() }));
    let mut file: Value = serde_json::from_str(&prj.to_json()).unwrap();
    for (pointer, odd) in [("/pages/0/symbols/0/pos/x", json!(null)), ("/cables/0/length", json!(null)), ("/parts/0/width", json!(1e39)), ("/parts/0/price", json!(null)), ("/parts/0/model_2d/prims/0/a", json!([null, null])), ("/parts/0/model_2d/prims/0/b/1", json!(1e39))] {
        *file.pointer_mut(pointer).unwrap() = odd;
    }
    let text = file.to_string();
    assert!(Project::read_json(&text).is_err());
    let damaged = Damaged::of_file(&text).unwrap().unwrap();
    assert_eq!(damaged.asked().iter().map(|m| m.path.as_str()).collect::<Vec<_>>().len(), 2, "{:?}", damaged.missing);
    assert_eq!(damaged.missing.len(), 6, "{:?}", damaged.missing);
    let (copy, _) = damaged.copy(&values(&[("cables[0].length", 5.0), ("parts[0].width", 22.5)]), "", "").unwrap();
    assert!(copy.parts[0].width == 22.5 && Project::read_json(&copy.checked_json().unwrap()).is_ok());
    assert!(copy.info.properties[NOTE].contains("entered by unknown"));
    assert!(Damaged::of_file(&project().to_json()).unwrap().is_none());
    // Damaged in another way.
    file["pages"] = json!("none");
    assert!(Damaged::of_file(&file.to_string()).is_err() && Damaged::of_file("{").is_err());
}

/// The copy of a page in a revision takes the value of the page.
#[test]
fn a_revision_takes_the_value_of_what_it_copied() {
    assert_eq!(own("revisions[0].pages[1].scale"), "pages[1].scale");
    assert_eq!(own("revisions[0].project.electrical.supply.voltage"), "electrical.supply.voltage");
    assert_eq!((rule("revisions[2].pages[1].symbols[0].pos.x"), rule("revisions[2].name")), (Rule::Default, Rule::Ask));
    let missing = |path: &str| Missing { path: path.into(), place: path.into(), rule: rule(path) };
    let mut damaged = Damaged { project: Value::Null, missing: vec![missing("pages[1].scale"), missing("revisions[0].pages[1].scale")] };
    assert_eq!(damaged.asked().iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["pages[1].scale"]);
    damaged.missing.remove(0);
    assert_eq!(damaged.asked().len(), 1, "the page itself was corrected");
}

/// A renamed field would silently be asked for or, worse, be another one: the names are those of the file.
#[test]
fn the_fields_with_a_rule_are_fields_of_the_file() {
    let mut prj = project();
    prj.electrical.coordination.push(Default::default());
    prj.electrical.supply.transformer = Some(Default::default());
    prj.electrical.coordination[0].selectivity = 1.0;
    prj.pages[0].wires.push(crate::model::Wire { id: 11, length: 2.0, ..Default::default() });
    prj.layout.manufacturing.feedback.push(Default::default());
    prj.parts[0].prices.insert("CHF".into(), Default::default());
    prj.parts[0].connection_points.push(openecraft_parts::ConnectionPoint { min_cross_section: 1.0, max_cross_section: 4.0, ..Default::default() });
    prj.parts[0].mounting_data.power_loss = 7.5;
    let json = serde_json::to_value(&prj).unwrap();
    let mut numbers = Vec::new();
    fn all(v: &Value, path: String, found: &mut Vec<String>) {
        match v {
            Value::Array(list) => list.iter().for_each(|v| all(v, format!("{path}[0]"), found)),
            Value::Object(map) => map.iter().for_each(|(key, v)| all(v, format!("{path}.{key}"), found)),
            Value::Number(_) => found.push(path.trim_start_matches('.').to_string()),
            _ => {}
        }
    }
    all(&json, String::new(), &mut numbers);
    let named: Vec<String> = numbers.iter().filter(|path| rule(path) == Rule::NotSet).map(|path| if path.contains(".prices.") { "parts.prices.price".into() } else { field(path) }).collect();
    let lost: Vec<&&str> = NOT_SET.iter().filter(|of| !named.iter().any(|path| path == **of)).collect();
    assert!(lost.is_empty(), "{lost:?}");
}
