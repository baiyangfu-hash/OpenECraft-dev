use super::*;
use crate::model::{Cable, Page, PageKind, Part, SymbolInst};

fn project() -> Project {
    let mut prj = Project::default();
    let mut page = Page::new(7, "2", "Motor", PageKind::Schematic);
    page.symbols.push(SymbolInst { id: 9, sym: "coil".into(), tag: "-K1".into(), ..Default::default() });
    prj.pages.insert(0, page);
    prj.sync_device_ids();
    prj.cables.push(Cable { tag: "-W1".into(), length: 5.0, ..Default::default() });
    prj.parts.push(Part { number: "P-1".into(), price: 12.5, width: 22.5, ..Default::default() });
    prj
}

/// The text of `prj` with `value` in place of the value at `pointer`.
fn with(prj: &Project, pointer: &str, value: Value) -> String {
    let mut json: Value = serde_json::from_str(&prj.to_json()).unwrap();
    *json.pointer_mut(pointer).unwrap_or_else(|| panic!("{pointer}")) = value;
    json.to_string()
}

/// The error of a file names the field and the objects it belongs to.
#[test]
fn a_file_without_a_number_is_refused_with_field_and_object() {
    let prj = project();
    for (pointer, path, objects) in [("/pages/0/symbols/0/pos/x", "pages[0].symbols[0].pos.x", "2, -K1"), ("/cables/0/length", "cables[0].length", "-W1"), ("/parts/0/width", "parts[0].width", "P-1")] {
        let text = with(&prj, pointer, Value::Null);
        let e = Project::read_json(&text).unwrap_err();
        assert!(e.contains(&format!("{path} ({objects})")), "{e}");
        let place = Place::not_read(&text).unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        for (at, holds) in [("/pages/0", pointer.starts_with("/pages")), ("/cables", pointer.starts_with("/cables")), ("/parts/0", pointer.starts_with("/parts"))] {
            assert_eq!(place.is_in(file.pointer(at).unwrap().to_string().as_bytes()), holds, "{pointer} in {at}");
        }
    }
}

/// A place without a name on the way is found by the field, with or without the field of the project before it.
#[test]
fn a_number_of_the_settings_is_found_in_their_file() {
    let mut prj = project();
    prj.electrical.supply.voltage = 230.0;
    let text = with(&prj, "/electrical/supply/voltage", Value::Null);
    assert!(Project::read_json(&text).unwrap_err().contains("electrical.supply.voltage"));
    let place = Place::not_read(&text).unwrap();
    assert!(place.is_in(br#"{"supply":{"voltage":null}}"#) && place.is_in(br#"{"project":{"electrical":{"supply":{"voltage":null}}}}"#));
    assert!(!place.is_in(br#"{"supply":{"voltage":230}}"#) && !place.is_in(br#"{"voltage":null}"#) && !place.is_in(b"{"));
}

/// Prices and machine times say "unknown" with 0: the file is read, and the user is told.
#[test]
fn a_price_that_is_no_number_is_read_as_unknown_and_told() {
    let mut prj = project();
    prj.parts[0].prices.insert("CHF".into(), Default::default());
    prj.layout.manufacturing.feedback.push(Default::default());
    for (pointer, path) in [("/parts/0/price", "parts[0].price (P-1)"), ("/parts/0/prices/CHF/price", "parts[0].prices.CHF.price (P-1)"), ("/layout/manufacturing/feedback/0/time", "layout.manufacturing.feedback[0].time")] {
        for odd in [Value::Null, serde_json::json!(1e39)] {
            let (read, notes) = Project::read_json_told(&with(&prj, pointer, odd)).unwrap();
            assert!(notes.len() == 1 && notes[0].contains(path), "{notes:?}");
            assert!(read.checked_json().is_ok(), "{pointer}");
        }
    }
    // Beside another place that is missing the file stays refused, with that place.
    let mut json: Value = serde_json::from_str(&with(&prj, "/parts/0/price", Value::Null)).unwrap();
    json["cables"][0]["length"] = Value::Null;
    assert!(Project::read_json(&json.to_string()).unwrap_err().contains("cables[0].length"));
    assert_eq!(Project::read_json_told(&prj.to_json()).unwrap().1, Vec::<String>::new());
}

/// No text of a project is given to a writer that could not be read again; one read back is the project.
#[test]
fn a_number_that_is_not_finite_is_never_written() {
    let odd: [(&str, fn(&mut Project, f32)); 4] = [
        ("pages[0].symbols[0].pos.x (2, -K1)", |p, v| p.pages[0].symbols[0].pos.x = v),
        ("cables[0].length (-W1)", |p, v| p.cables[0].length = v),
        ("electrical.supply.voltage", |p, v| p.electrical.supply.voltage = v),
        // An optional number would be read back as "not set" without a word.
        ("electrical.rule_sets[0].limits.voltage_drop", |p, v| {
            p.electrical.rule_sets = vec![Default::default()];
            p.electrical.rule_sets[0].limits.voltage_drop = Some(v);
        }),
    ];
    for (place, set) in odd {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut prj = project();
            set(&mut prj, v);
            let e = prj.checked_json().unwrap_err();
            assert!(e.contains(place), "{e}");
        }
    }
    let mut prj = project();
    prj.parts[0].price = f32::NAN;
    let read = Project::read_json(&prj.checked_json().unwrap()).unwrap();
    assert_eq!((read.parts[0].price, read.parts[0].width), (0.0, 22.5));
}

/// A number too large for its field, which the reader of a tagged value takes as infinite, opens and is told.
#[test]
fn a_number_too_large_for_its_field_is_told_on_opening_and_not_saved() {
    let mut prj = project();
    let line = openecraft_parts::Prim2d::Line { a: [0.0; 2], b: [1.0; 2] };
    prj.parts[0].model_2d = Some(openecraft_parts::Shared::new(openecraft_parts::Model2d { prims: vec![line], ..Default::default() }));
    let (read, notes) = Project::read_json_told(&with(&prj, "/parts/0/model_2d/prims/0/b/1", serde_json::json!(1e39))).unwrap();
    assert!(notes.len() == 1 && notes[0].contains("parts[0].model_2d.prims[0].b[1] (P-1)"), "{notes:?}");
    assert!(read.checked_json().unwrap_err().contains("P-1"));
}

#[test]
fn a_text_is_looked_through_only_for_numbers_too_large() {
    for text in ["1e39", "3.5E+38", "[1.2e100]", "1e038", "1000000000000000000000000000000000000000"] {
        assert!(may_be_too_large(text), "{text}");
    }
    // Wherever it stands in the blocks the text is read in.
    for before in 0..130 {
        let at = |text: &str| format!("{}{text}{}", " ".repeat(before), "e ".repeat(40));
        assert!(may_be_too_large(&at("1e39")) && may_be_too_large(&at(&"1".repeat(39))), "{before}");
        assert!(!may_be_too_large(&at("1e36")), "{before}");
        assert!(!may_be_too_large(&at(&"1".repeat(38)).replace('e', "x")), "{before}");
    }
    for text in ["1e30", "12.5e-39", "\"name39\"", "one e39", "123456789012345678901234567890", ""] {
        assert!(!may_be_too_large(text), "{text}");
    }
}

/// The copy the program keeps for itself holds the work of the user with such a number too.
#[test]
fn a_text_for_the_program_itself_keeps_a_number_no_file_can_hold() {
    let mut prj = project();
    (prj.cables[0].length, prj.pages[0].symbols[0].pos.y, prj.parts[0].width) = (f32::INFINITY, f32::NAN, 23.0);
    let text = prj.json_with_odd().unwrap();
    assert!(Project::read_json(&text).is_err(), "no other reader takes it for a project file");
    let back = Project::from_json_with_odd(&text).unwrap();
    assert!(back.cables[0].length.is_infinite() && back.pages[0].symbols[0].pos.y.is_infinite());
    assert_eq!((back.parts[0].width, back.pages[0].symbols[0].tag.as_str()), (23.0, "-K1"));
    // A wider field would not give it back.
    prj.layout.plot.reference = Some(crate::model::panel::GeoReference { easting: f64::NAN, ..Default::default() });
    assert!(prj.json_with_odd().is_none());
}

#[test]
fn numbers_calculations_take_are_found_wherever_they_stand() {
    let mut prj = project();
    // Only drawn, or a copy.
    let line = openecraft_parts::Prim2d::Line { a: [0.0; 2], b: [f32::NAN; 2] };
    prj.parts[0].model_2d = Some(openecraft_parts::Shared::new(openecraft_parts::Model2d { prims: vec![line], ..Default::default() }));
    prj.pages[0].texts.push(crate::model::TextItem { angle: f32::NAN, ..Default::default() });
    assert_eq!(calculated_with(&prj), Vec::<String>::new());
    prj.cables[0].length = f32::INFINITY;
    prj.electrical.supply.voltage = f32::NAN;
    prj.parts[0].width = f32::INFINITY;
    prj.parts[0].mounting_data.power_loss = f32::NAN;
    prj.pages[0].scale = f32::INFINITY;
    prj.pages[0].symbols[0].pos.x = f32::NAN;
    prj.pages[0].wires.push(crate::model::Wire { id: 11, length: f32::NAN, bend: Some([crate::geom::p(f32::NAN, 0.0); 2]), ..Default::default() });
    let found = calculated_with(&prj);
    for place in ["cables[0].length (-W1)", "electrical.supply.voltage", "parts[0].width (P-1)", "parts[0].mounting_data.power_loss (P-1)", "pages[0].scale (2)", "pages[0].symbols[0].pos (2, -K1)", "pages[0].wires[0] (2, 11)", "pages[0].wires[0].length (2, 11)"] {
        assert!(found.iter().any(|f| f == place), "{place}: {found:?}");
    }
    assert_eq!(found.len(), 8, "{found:?}");
}
