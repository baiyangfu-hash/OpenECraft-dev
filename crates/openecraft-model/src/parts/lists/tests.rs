use super::*;

fn acc(number: &str) -> Part {
    Part { number: number.into(), accessory: true, ..Default::default() }
}

fn component(number: &str, quantity: f32) -> Component {
    Component { number: number.into(), quantity }
}

/// Two main parts that require the same list, which holds two of `A`.
fn project(complete: bool) -> (Project, String) {
    let mut prj = Project::default();
    prj.parts.extend([Part { number: "M1".into(), ..Default::default() }, Part { number: "M2".into(), ..Default::default() }, acc("A"), acc("B"), acc("C")]);
    let edit = ListEdit { name: Some("Contacts".into()), parts: Some(vec![component("A", 2.0)]), complete: Some(complete) };
    let key = set_accessory_list(&mut prj, &PartsDb::default(), None, edit).unwrap();
    for main in ["M1", "M2"] {
        set_part_accessory(&mut prj, &PartsDb::default(), main, &key, Some(true)).unwrap();
    }
    (prj, key)
}

fn rows(prj: &Project, tag: &str) -> Vec<(String, u32)> {
    prj.devices[tag].parts.iter().map(|r| (r.number.clone(), r.count)).collect()
}

fn row(number: &str, count: u32) -> (String, u32) {
    (number.into(), count)
}

#[test]
fn a_list_two_parts_share_is_edited_once() {
    let (mut prj, key) = project(true);
    let db = PartsDb::default();
    assign_part(&mut prj, &db, "-K1", "M1", 1).unwrap();
    assert_eq!(rows(&prj, "-K1"), [row("M1", 1), row("A", 2)]);
    set_accessory_list(&mut prj, &db, Some(&key), ListEdit { parts: Some(vec![component("A", 2.0), component("B", 1.0)]), ..Default::default() }).unwrap();
    for (tag, main) in [("-K2", "M1"), ("-K3", "M2")] {
        assign_part(&mut prj, &db, tag, main, 1).unwrap();
        assert_eq!(rows(&prj, tag), [row(main, 1), row("A", 2), row("B", 1)]);
        assert_eq!(prj.devices[tag].parts[2].accessory_of, prj.devices[tag].parts[0].id);
        assert!(missing_required_accessories(&prj, None, tag).is_empty());
    }
    // The device there before gets nothing by itself; what it lacks is known.
    assert_eq!(rows(&prj, "-K1").len(), 2);
    assert_eq!(missing_required_accessories(&prj, None, "-K1")[0].number, "B");
}

#[test]
fn of_a_required_list_to_choose_from_one_accessory_is_enough() {
    let (mut prj, key) = project(false);
    let db = PartsDb::default();
    set_accessory_list(&mut prj, &db, Some(&key), ListEdit { parts: Some(vec![component("A", 1.0), component("B", 1.0)]), ..Default::default() }).unwrap();
    assign_part(&mut prj, &db, "-K1", "M1", 1).unwrap();
    assert_eq!(rows(&prj, "-K1"), [row("M1", 1)], "none is chosen for the user");
    let missing = missing_required_accessories(&prj, None, "-K1");
    assert_eq!(missing.iter().map(|m| (m.number.as_str(), m.choose)).collect::<Vec<_>>(), [(key.as_str(), true)]);
    let offered: Vec<String> = accessory_choices(&prj, None, "-K1").into_iter().map(|(p, _)| p.number).collect();
    assert_eq!(offered, [key.as_str(), "A", "B"]);
    super::super::add_accessory(&mut prj, &db, "-K1", "B", 1).unwrap();
    assert!(missing_required_accessories(&prj, None, "-K1").is_empty());
    // The whole list adds what is not there yet.
    super::super::add_accessory(&mut prj, &db, "-K1", &key, 1).unwrap();
    assert_eq!(rows(&prj, "-K1"), [row("M1", 1), row("B", 1), row("A", 1)]);
    assert!(accessory_choices(&prj, None, "-K1").is_empty());
}

#[test]
fn a_part_of_the_database_brings_its_lists_with_their_accessories() {
    let (prj, key) = project(true);
    let mut db = PartsDb::default();
    prj.parts.iter().for_each(|p| db.upsert(p.clone()));
    let mut new = Project::default();
    assign_part(&mut new, &db, "-K1", "M1", 1).unwrap();
    assert_eq!(rows(&new, "-K1"), [row("M1", 1), row("A", 2)]);
    assert!(new.parts.iter().any(|p| p.number == key && p.is_accessory_list()));
    // A second unit of the part adds no further accessories.
    assign_part(&mut new, &db, "-K1", "M1", 1).unwrap();
    assert_eq!(rows(&new, "-K1").len(), 2);
    crate::settings::set(&mut new, crate::settings::SKIP_REQUIRED_ACCESSORIES, "true").unwrap();
    assign_part(&mut new, &db, "-K2", "M1", 1).unwrap();
    assert_eq!(rows(&new, "-K2"), [row("M1", 1)]);
}

#[test]
fn what_no_list_or_accessory_can_hold_is_refused() {
    let (mut prj, key) = project(true);
    let db = PartsDb::default();
    let before = prj.clone();
    let named = |name: &str, parts: &[&str]| ListEdit { name: Some(name.into()), parts: Some(parts.iter().map(|n| component(n, 1.0)).collect()), complete: None };
    assert!(set_accessory_list(&mut prj, &db, None, named(" contacts", &[])).is_err(), "the name is taken");
    assert!(set_accessory_list(&mut prj, &db, None, named("", &[])).is_err());
    assert!(set_accessory_list(&mut prj, &db, None, named("Other", &["M1"])).is_err(), "no accessory");
    assert!(set_accessory_list(&mut prj, &db, None, named("Other", &["NONE"])).is_err());
    assert!(set_accessory_list(&mut prj, &db, Some("M1"), named("Other", &[])).is_err());
    assert!(set_part_accessory(&mut prj, &db, "A", "B", None).is_err(), "an accessory holds none");
    assert!(set_part_accessory(&mut prj, &db, &key, "B", None).is_err());
    assert!(assign_part(&mut prj, &db, "-K1", &key, 1).is_err(), "a list is no part of a device");
    assert!(remove_part_accessory(&mut prj, "M1", "B").is_err());
    assert_eq!(prj, before);
    remove_part_accessory(&mut prj, "M1", &key).unwrap();
    assert!(prj.parts[0].accessories.is_empty() && prj.parts[0].required_accessories.is_empty());
}
