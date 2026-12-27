use super::*;
use crate::macros::MacroRepresentation;
use crate::model::panel::{PanelItem, PanelMacro};
use crate::model::SymbolInst;

fn window() -> Macro {
    let symbols = vec![SymbolInst { id: 1, sym: "coil".into(), tag: "-K1".into(), ..Default::default() }];
    Macro { clip: Clip { symbols, ..Default::default() }, ..Default::default() }
}

#[test]
fn the_macro_of_a_part_gives_its_device_the_part_as_it_is_now() {
    let mut part = Part { number: "P".into(), description: "old".into(), ..Default::default() };
    let mut m = window();
    let other = Part { number: "Q".into(), native_macro: Some(serde_json::json!({}).into()), ..Default::default() };
    m.clip.parts = vec![part.clone(), other];
    set(&mut part, Some(m)).unwrap();
    // The part itself and the macros of others are not in it.
    let stored = part.native_macro.clone().unwrap();
    assert_eq!((stored["name"].as_str(), stored["clip"]["parts"].as_array().unwrap().len()), (Some("P"), 1));
    assert!(stored["clip"]["parts"][0].get("native_macro").is_none());
    part.description = "new".into();
    let clip = schematic(&part).unwrap().clip;
    assert_eq!(clip.devices["-K1"].parts[0].number, "P");
    assert_eq!(clip.parts.iter().map(|p| p.description.as_str()).collect::<Vec<_>>(), ["", "new"]);
    set(&mut part, None).unwrap();
    assert!(of_part(&part).is_none());
    part.native_macro = Some(serde_json::json!({ "clip": 3 }).into());
    assert!(of_part(&part).is_none(), "one that cannot be read is none");
}

#[test]
fn a_macro_that_does_not_fit_the_part_is_refused() {
    let mut part = Part { number: "P".into(), ..Default::default() };
    assert!(set(&mut part, Some(Macro::default())).is_err());
    assert!(set(&mut part, Some(Macro { kind: MacroKind::Page, ..window() })).is_err());
    let panel = |number: &str| {
        let items = vec![PanelItem { id: 1, part: number.into(), ..Default::default() }];
        MacroRepresentation { kind: PANEL_2D.into(), panel: Some(PanelMacro { items, ..Default::default() }), ..Default::default() }
    };
    assert!(set(&mut part, Some(Macro { representations: vec![panel("Q")], ..window() })).is_err());
    assert_eq!(part.native_macro, None);
    // A 3D macro alone draws nothing on a page.
    set(&mut part, Some(Macro { representations: vec![panel("P")], ..Default::default() })).unwrap();
    assert!(schematic(&part).is_none() && of_part(&part).is_some());
}
