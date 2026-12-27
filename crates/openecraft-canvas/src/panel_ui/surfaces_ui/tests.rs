use super::*;
use openecraft_core::panel::{Enclosure, ItemKind};

/// A cabinet with an accessory further right on its plate than a side of it is deep.
fn cabinet() -> Project {
    let mut prj = Project { next_id: 100, ..Default::default() };
    let item = PanelItem { id: 1, kind: ItemKind::Accessory, x: 400.0, y: 100.0, w: 60.0, h: 40.0, d: 20.0, ..Default::default() };
    prj.layout.enclosures.push(Enclosure { id: 9, name: "+C1".into(), width: 600.0, height: 800.0, depth: 300.0, items: vec![item], ..Default::default() });
    prj
}

/// The texts of the section, drawn open.
fn texts(ctx: &egui::Context, ui: &mut PanelUi, prj: &mut Project) -> Vec<String> {
    let mut out = ctx.run_ui(egui::RawInput::default(), |x| ui.surfaces_section(x, prj, 0));
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect()
}

#[test]
fn an_exchange_shows_the_other_surface_and_lists_what_does_not_fit_until_it_is_put_right() {
    let ctx = egui::Context::default();
    ctx.all_styles_mut(|s| s.animation_time = 0.0);
    let (mut ui, mut prj) = (PanelUi::default(), cabinet());
    let before = prj.clone();
    assert!(texts(&ctx, &mut ui, &mut prj).iter().any(|t| t.contains("Mounting surfaces")));
    assert_eq!(prj, before);
    ui.exchange_surface(&mut prj, 0, Face::Left, false);
    assert_eq!((ui.face, prj.layout.enclosures[0].items[0].face), (Face::Left, Face::Left));
    let listed = |ui: &PanelUi| ui.exchange.done.as_ref().unwrap().misfits.len();
    assert_eq!(listed(&ui), 1);
    // Open the section: the list is read again once the item was moved.
    let id = ui.exchange.done.as_ref().unwrap().ids.clone();
    assert_eq!(id, vec![1]);
    prj.layout.enclosures[0].items[0].x = 100.0;
    prj.layout.enclosures[0].items[0].y = 200.0;
    assert!(surfaces::misfits(&prj, 0, &id).is_empty());
    // The other surface is the one it came from: a second exchange takes it back.
    ui.exchange_surface(&mut prj, 0, Face::Plate, true);
    assert_eq!((ui.face, prj.layout.enclosures[0].items[0].face, listed(&ui)), (Face::Plate, Face::Plate, 0));
    ui.exchange_surface(&mut prj, 0, Face::Plate, true);
    assert!(!ui.status.is_empty() && prj.layout.enclosures[0].items[0].face == Face::Plate);
}
