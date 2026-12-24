use super::*;
use crate::engine::op::FieldValue;
use crate::engine::{Object, Place};
use crate::model::{PageKind, TextItem, Wire};

fn wire(id: u64) -> Object {
    Object::Wire(Box::new(Wire { id, ..Default::default() }))
}

fn create(page: u64, id: u64) -> Op {
    Op::Typed(TypedOp::Create { at: Place { parent: page, index: 0 }, object: wire(id) })
}

/// Pages of the ids 100, 200 and 300 with a wire of the next id each.
fn three_pages() -> Project {
    let pages = [100, 200, 300].map(|id| {
        let mut page = Page::new(id, "1", "", PageKind::Schematic);
        page.wires.push(Wire { id: id + 1, ..Default::default() });
        page
    });
    Project { pages: Vec::from(pages).into(), next_id: 400, ..Default::default() }
}

#[test]
fn a_step_on_what_pages_hold_names_them() {
    let prj = three_pages();
    let mut ids = PageIds::default();
    let counter = Op::Typed(TypedOp::set_field(FieldValue::next_id(400), FieldValue::next_id(401)));
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 400), counter.clone()]), Some(vec![1]));
    assert_eq!(ids.pages_of_step(&prj, &[create(300, 400), create(100, 401)]), Some(vec![0, 2]));
    assert_eq!(ids.pages_of_step(&prj, &[counter]), None, "no page");
    assert_eq!(ids.pages_of_step(&prj, &[create(999, 400)]), None, "no such page");
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 101)]), None, "an id of another page");
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 300)]), None, "the id of another page itself");
    let name = Op::Typed(TypedOp::Create { at: Place { parent: crate::engine::PROJECT, index: 0 }, object: Object::Page(Box::default()) });
    assert_eq!(ids.pages_of_step(&prj, &[name]), None, "a page added");
}

#[test]
fn a_changed_page_is_read_again() {
    let mut prj = three_pages();
    let mut ids = PageIds::default();
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 400)]), Some(vec![1]));
    // Written in place by its only owner.
    prj.pages[2].texts.push(TextItem { id: 400, ..Default::default() });
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 400)]), None);
    prj.pages[2].texts.clear();
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 400)]), Some(vec![1]));
    prj.pages.remove(0);
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 101)]), Some(vec![0]), "its page is gone");
    prj.pages[1].id = 200;
    assert_eq!(ids.pages_of_step(&prj, &[create(200, 400)]), None, "an id of a page there twice");
}
