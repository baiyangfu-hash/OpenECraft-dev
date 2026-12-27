use openecraft_core::cable_ends::{connections_of, devices};
use openecraft_core::model::cable_ends::{EndBy, EndRule, EndRules};
use openecraft_core::model::*;
use openecraft_core::netlist::{connections, Netlist};
use openecraft_core::testkit::Kit;
use ConnectionEnd::{Source, Target};

/// A device at the top and one at the bottom, a wire between them on the cable -W1.
fn cable(top: (&str, &str), bottom: (&str, &str)) -> Project {
    let mut k = Kit::new();
    k.cable("-W1", "1 2", "1.5 mm²", 5.0);
    join(&mut k, 60.0, top, bottom);
    k.prj
}

fn join(k: &mut Kit, x: f32, top: (&str, &str), bottom: (&str, &str)) {
    let a = k.sym(top.0, x, 60.0, top.1, "1");
    let b = k.sym(bottom.0, x, 150.0, bottom.1, "1");
    let pins = |id: u64| k.prj.pages[0].symbols.iter().find(|s| s.id == id).unwrap().pins.clone();
    let (p, q) = (pins(a), pins(b));
    let w = k.wire((a, &p[1]), (b, &q[0]));
    k.prj.pages[0].wires.iter_mut().find(|v| v.id == w).unwrap().set_cable("-W1");
}

fn ends(prj: &Project) -> [Vec<String>; 2] {
    let all = connections(prj, &Netlist::build(prj, true), &Netlist::build(prj, false));
    let of = connections_of(prj, &all, "-W1");
    assert!(!of.is_empty());
    devices(prj, &of)
}

fn from_to(from: &str, to: &str) -> [Vec<String>; 2] {
    [vec![from.into()], vec![to.into()]]
}

const COIL: &str = "coil";
const TERM: &str = "term";

#[test]
fn a_terminal_is_the_source_whichever_end_is_drawn_first() {
    assert_eq!(ends(&cable((TERM, "-X1"), (COIL, "-K1"))), from_to("-X1", "-K1"));
    assert_eq!(ends(&cable((COIL, "-K1"), (TERM, "-X1"))), from_to("-X1", "-K1"));
    // Also when its place comes later.
    assert_eq!(ends(&cable((COIL, "+A1-K1"), (TERM, "+B1-X1"))), from_to("+B1-X1", "+A1-K1"));
}

#[test]
fn two_ends_of_a_kind_go_by_place_letters_and_number() {
    let terminals = |a, b| ends(&cable((TERM, a), (TERM, b)));
    assert_eq!(terminals("+B1-X1", "+A1-X9"), from_to("+A1-X9", "+B1-X1"), "the place first");
    assert_eq!(terminals("-X33", "-X4"), from_to("-X4", "-X33"), "numbers by their value");
    assert_eq!(terminals("-X1", "-Y4"), from_to("-Y4", "-X1"), "X is the target of other letters");
    assert_eq!(terminals("-B34", "-A44"), from_to("-A44", "-B34"));
    // A place only one of them has does not order them.
    assert_eq!(terminals("+Z1-X1", "-X2"), from_to("+Z1-X1", "-X2"));
}

#[test]
fn a_changed_table_turns_the_cable_round_and_the_cable_can_exchange_its_ends() {
    let mut prj = cable((TERM, "-X1"), (COIL, "-K1"));
    prj.wire_settings.cable_ends = EndRules(vec![EndRule::new(EndBy::Terminal, "", Target)]);
    assert_eq!(ends(&prj), from_to("-K1", "-X1"));
    prj.wire_settings.cable_ends = EndRules(vec![EndRule::new(EndBy::Letters, "M x", Target)]);
    assert_eq!(ends(&prj), from_to("-K1", "-X1"));
    prj.wire_settings.cable_ends = EndRules(vec![EndRule::new(EndBy::Letters, "K", Source)]);
    assert_eq!(ends(&prj), from_to("-K1", "-X1"));
    prj.cables[0].exchange_ends = true;
    assert_eq!(ends(&prj), from_to("-X1", "-K1"));
}

#[test]
fn without_a_rule_the_source_of_the_first_connection_counts() {
    let mut prj = cable((COIL, "-K1"), (TERM, "-X1"));
    prj.wire_settings.cable_ends = EndRules(Vec::new());
    assert_eq!(ends(&prj), from_to("-K1", "-X1"));
    // An empty table is kept, not taken for a missing one.
    let back: WireSettings = serde_json::from_str(&serde_json::to_string(&prj.wire_settings).unwrap()).unwrap();
    assert_eq!(back.cable_ends, EndRules(Vec::new()));
    assert_eq!(serde_json::from_str::<WireSettings>("{}").unwrap().cable_ends, EndRules::default());
    assert!(WireSettings::default().is_default());
}

#[test]
fn every_connection_runs_from_the_source_to_the_target() {
    let mut k = Kit::new();
    k.cable("-W1", "1 2 3", "1.5 mm²", 5.0);
    join(&mut k, 60.0, (TERM, "-X1"), (COIL, "-K1"));
    join(&mut k, 90.0, (COIL, "-K2"), (TERM, "-X1"));
    // Between other devices: by the rules themselves.
    join(&mut k, 120.0, (COIL, "-K3"), (TERM, "-X2"));
    let list = |v: [&str; 3]| v.map(String::from).to_vec();
    assert_eq!(ends(&k.prj), [vec!["-X1".to_string(), "-X2".into()], list(["-K1", "-K2", "-K3"])]);
}
