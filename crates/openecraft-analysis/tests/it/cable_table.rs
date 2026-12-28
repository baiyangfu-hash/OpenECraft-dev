//! The circuits the walk behind a cable was measured on, in one table: for each cable the current, what is not
//! verified, or why nothing flows. The ordinary ones have to stay without a message.

use openecraft_core::issue::Verdict;
use openecraft_core::model::Project;
use openecraft_core::parts::{FnKind, Part};
use openecraft_core::sizing::{cable_drops, CableDrop, Idle};
use openecraft_core::testkit::Kit;
use FnKind::*;

enum Want {
    /// A, without a message.
    Amps(f32),
    /// A part of the message.
    NotVerified(&'static str),
    Nothing(Idle),
}
use Want::*;

/// Tag (or potential), symbol, function and data (current; voltage; technical data) of its part.
type Device = (&'static str, &'static str, Option<(FnKind, &'static str, &'static str, &'static str)>);

struct Circuit {
    name: &'static str,
    devices: Vec<Device>,
    /// `-F1:2 -M1:U1 -W1.1`: from, to and the core of a cable, if it is one; `~` is the second side of a terminal.
    wires: Vec<&'static str>,
    want: Vec<(&'static str, Want)>,
}

fn drawn(c: &Circuit) -> Project {
    // Placed so that no wire touches a connection point that is not its own.
    (0..200).find_map(|seed| placed(c, seed)).unwrap_or_else(|| panic!("{}: no place", c.name))
}

fn placed(c: &Circuit, seed: usize) -> Option<Project> {
    let mut k = Kit::new();
    let mut ids = Vec::new();
    for (i, (name, sym, part)) in c.devices.iter().enumerate() {
        let (x, y) = (40.0 + 40.0 * i as f32, 40.0 + 4.0 * ((i * i * 31 + i * (7 + seed * 13) + seed) % 60) as f32);
        // The label of a potential or a terminal follows its name.
        let (tag, label) = if name.starts_with('-') { name.split_once('/').unwrap_or((name, "")) } else { ("", name.split('#').next().unwrap()) };
        ids.push(k.sym(sym, x, y, tag, label));
        if let Some((kind, current, voltage, data)) = part {
            k.part(tag, *kind, "", |p: &mut Part| (p.current, p.voltage, p.tech_data) = (current.to_string(), voltage.to_string(), data.to_string()));
        }
    }
    let end = |text: &str| {
        let (name, pin) = text.rsplit_once(':').unwrap_or((text, ""));
        let i = c.devices.iter().position(|d| d.0 == name).unwrap_or_else(|| panic!("{}: {name}", c.name));
        (ids[i], pin.to_string())
    };
    // The other side of a terminal has no designation of its own: named for the drawing, then as it was.
    let terminals: Vec<usize> = (0..k.prj.pages[0].symbols.len()).filter(|&i| k.prj.pages[0].symbols[i].sym == "term").collect();
    terminals.iter().for_each(|&i| k.prj.pages[0].symbols[i].pins[1] = "~".into());
    for wire in &c.wires {
        let f: Vec<&str> = wire.split(' ').collect();
        let (a, b) = (end(f[0]), end(f[1]));
        match f.get(2).and_then(|w| w.split_once('.')) {
            Some((cable, core)) => k.core((a.0, &a.1), (b.0, &b.1), cable, core),
            None => k.wire((a.0, &a.1), (b.0, &b.1)),
        };
    }
    for (cable, _) in &c.want {
        k.cable(cable, "1 2 3 4 5", "10 mm²", 5.0);
    }
    terminals.iter().for_each(|&i| k.prj.pages[0].symbols[i].pins[1] = String::new());
    let page = &k.prj.pages[0];
    let points: Vec<_> = page.symbols.iter().flat_map(|s| (0..s.pins.len()).map(|i| k.prj.symbol(&s.sym).unwrap().pin_world(i, s.pos, s.rot, s.mirror))).collect();
    let touches = page.wires.iter().any(|w| points.iter().any(|&q| !w.a.same(q) && !w.b.same(q) && w.contact_inside(q)));
    (!touches).then_some(k.prj)
}

fn drops(prj: &Project) -> Vec<CableDrop> {
    cable_drops(prj, &openecraft_core::analysis::Analysis::build(prj).connections)
}

const COIL: Option<(FnKind, &str, &str, &str)> = Some((Coil, "9 A (AC-3)", "24 V DC", "Coil power: 3 W"));
const CARD: Option<(FnKind, &str, &str, &str)> = Some((Generic, "", "24 V DC", "Current consumption: 50 mA"));
const VALVE: Option<(FnKind, &str, &str, &str)> = Some((Valve, "", "24 V DC", "Current consumption: 500 mA"));
const SENSOR: Option<(FnKind, &str, &str, &str)> = Some((Sensor, "", "10 - 30 V DC", "Current consumption: 15 mA"));
const SUPPLY: Option<(FnKind, &str, &str, &str)> = Some((PowerSupply, "20 A", "230 V AC / 24 V DC", ""));

fn breaker(a: &'static str) -> Option<(FnKind, &'static str, &'static str, &'static str)> {
    Some((Breaker1, a, "", ""))
}

fn load(kind: FnKind, a: &'static str, v: &'static str) -> Option<(FnKind, &'static str, &'static str, &'static str)> {
    Some((kind, a, v, ""))
}

fn table() -> Vec<Circuit> {
    let mut all = Vec::new();
    let mut add = |name, devices: Vec<Device>, wires: Vec<&'static str>, want: Vec<(&'static str, Want)>| all.push(Circuit { name, devices, wires, want });
    let phases = || vec![("L1", "pot_l1", None), ("L2", "pot_l2", None), ("L3", "pot_l3", None), ("-F1", "cb3", Some((Breaker3, "32 A", "", "")))];
    let infeed = ["L1 -F1:1", "L2 -F1:3", "L3 -F1:5"];
    let motor = |a| load(Motor3, a, "400 V AC");
    add(
        "motor with contactor and overload relay",
        [phases(), vec![("-Q1", "main3", None), ("-F2", "ol3", Some((Overload, "7 - 10 A", "", ""))), ("-M1", "motor3", motor("9 A"))]].concat(),
        [&infeed[..], &["-F1:2 -Q1:1 -W1.1", "-F1:4 -Q1:3 -W1.2", "-F1:6 -Q1:5 -W1.3", "-Q1:2 -F2:1", "-Q1:4 -F2:3", "-Q1:6 -F2:5", "-F2:2 -M1:U1 -W2.1", "-F2:4 -M1:V1 -W2.2", "-F2:6 -M1:W1 -W2.3"]].concat(),
        vec![("-W1", Amps(9.0)), ("-W2", Amps(9.0))],
    );
    add(
        "motor behind a converter",
        [phases(), vec![("-T1", "vfd", load(FrequencyConverter, "10 A", "400 V AC")), ("-M1", "motor3", motor("8 A"))]].concat(),
        [&infeed[..], &["-F1:2 -T1:L1 -W1.1", "-F1:4 -T1:L2 -W1.2", "-F1:6 -T1:L3 -W1.3", "-T1:U -M1:U1 -W2.1", "-T1:V -M1:V1 -W2.2", "-T1:W -M1:W1 -W2.3"]].concat(),
        vec![("-W1", Amps(10.0)), ("-W2", Amps(8.0))],
    );
    for (name, rated, m, want) in [("soft starter larger than its motor", "25 A", "9 A", 9.0), ("soft starter smaller than its motor", "16 A", "20 A", 20.0)] {
        add(
            name,
            [phases(), vec![("-T1", "softstarter", load(SoftStarter, rated, "400 V AC")), ("-M1", "motor3", motor(m))]].concat(),
            [&infeed[..], &["-F1:2 -T1:1L1 -W1.1", "-F1:4 -T1:3L2 -W1.2", "-F1:6 -T1:5L3 -W1.3", "-T1:2T1 -M1:U1 -W2.1", "-T1:4T2 -M1:V1 -W2.2", "-T1:6T3 -M1:W1 -W2.3"]].concat(),
            vec![("-W1", Amps(want)), ("-W2", Amps(want))],
        );
    }
    add(
        "star-delta starter",
        [phases(), vec![("-Q1", "main3", None), ("-Q2", "main3", None), ("-Q3", "main3", None), ("-X1/1", "term", None), ("-X1/2", "term", None), ("-X1/3", "term", None), ("-M1", "motor3_6", motor("20 A"))]].concat(),
        [
            &infeed[..],
            &["-F1:2 -X1/1 -W1.1", "-F1:4 -X1/2 -W1.2", "-F1:6 -X1/3 -W1.3", "-X1/1 -Q1:1", "-X1/2 -Q1:3", "-X1/3 -Q1:5", "-X1/1 -Q2:1", "-X1/2 -Q2:3", "-X1/3 -Q2:5"],
            &["-Q1:2 -M1:U1", "-Q1:4 -M1:V1", "-Q1:6 -M1:W1", "-Q2:2 -M1:W2", "-Q2:4 -M1:U2", "-Q2:6 -M1:V2", "-M1:W2 -Q3:1", "-M1:U2 -Q3:3", "-M1:V2 -Q3:5", "-Q3:2 -Q3:4", "-Q3:4 -Q3:6"],
        ]
        .concat(),
        vec![("-W1", Amps(20.0))],
    );
    add(
        "coil of the catalog behind a breaker and a push button",
        vec![("+24V", "pot_24", None), ("0V", "pot_0v", None), ("-F1", "cb1", breaker("6 A")), ("-X1/1", "term", None), ("-X1/2", "term", None), ("-S1", "pb_no", None), ("-K1", "coil", COIL)],
        vec!["+24V -F1:1", "-F1:2 -X1/1", "-X1/1:~ -S1:13 -W1.1", "-S1:14 -X1/2 -W1.2", "-X1/2:~ -K1:A1", "-K1:A2 0V"],
        vec![("-W1", Amps(0.125))],
    );
    add(
        "coil whose circuit gives no voltage, its part one of the contacts",
        vec![("-F1", "cb1", breaker("6 A")), ("-X1/1", "term", None), ("-K1", "coil", Some((Coil, "", "690 V AC", "Coil power: 12 W")))],
        vec!["-F1:2 -X1/1 -W1.1", "-X1/1 -K1:A1"],
        vec![("-W1", NotVerified("the voltage of -K1 is missing"))],
    );
    add(
        "coil for a range of voltages",
        vec![("-F1", "cb1", breaker("6 A")), ("-X1/1", "term", None), ("-K1", "coil", Some((Coil, "", "690 V AC", "Coil voltage: 24...60 V\nCoil power: 12 W")))],
        vec!["-F1:2 -X1/1 -W1.1", "-X1/1 -K1:A1"],
        vec![("-W1", Amps(0.5))],
    );
    add(
        "inputs of a card",
        vec![("+24V", "pot_24", None), ("+24V#2", "pot_24", None), ("0V", "pot_0v", None), ("-X1/1", "term", None), ("-X1/2", "term", None), ("-B1", "limit", None), ("-A1", "plcbox_di8", CARD)],
        vec!["+24V -X1/1", "-X1/1:~ -B1:13 -W1.1", "-B1:14 -X1/2 -W1.2", "-X1/2:~ -A1:0", "+24V#2 -A1:L+", "-A1:M 0V"],
        vec![("-W1", Nothing(Idle::Signals))],
    );
    add(
        "outputs of a card",
        vec![("+24V", "pot_24", None), ("0V", "pot_0v", None), ("0V#2", "pot_0v", None), ("-F1", "cb1", breaker("6 A")), ("-X1/1", "term", None), ("-A1", "plcbox_do8", CARD), ("-Y1", "valve", VALVE), ("-Y2", "valve", VALVE)],
        vec!["+24V -F1:1", "-F1:2 -X1/1 -W1.1", "-X1/1 -A1:L+", "-A1:M 0V", "-A1:0 -Y1:A1 -W2.1", "-Y1:A2 0V#2", "-A1:1 -Y2:A1", "-Y2:A2 -Y1:A2"],
        vec![("-W1", Amps(1.05)), ("-W2", Amps(0.5))],
    );
    add(
        "outputs of a card with a supply of their own",
        vec![("+24V", "pot_24", None), ("+24V#2", "pot_24", None), ("-F1", "cb1", breaker("6 A")), ("-F2", "cb1", breaker("6 A")), ("-X1/1", "term", None), ("-A1", "plcbox_do8", CARD), ("-A1/1L+", "term", None), ("-Y1", "valve", VALVE)],
        vec!["+24V -F1:1", "+24V#2 -F2:1", "-F1:2 -X1/1 -W1.1", "-X1/1 -A1:L+", "-F2:2 -A1/1L+", "-A1:0 -Y1:A1"],
        vec![("-W1", NotVerified("-A1 may be fed over it"))],
    );
    add(
        "sensor without a drawn plus",
        vec![("-T1", "psu", SUPPLY), ("-F3", "cb1", breaker("2 A")), ("-X1/1", "term", None), ("-X1/2", "term", None), ("-X1/3", "term", None), ("-B1", "box2", SENSOR), ("-A1", "plcbox_di8", CARD)],
        vec!["-T1:L+ -F3:1", "-F3:2 -X1/1", "-T1:M -X1/2", "-X1/3 -A1:0", "-X1/1:~ -B1:1 -W1.1", "-X1/2:~ -B1:2 -W1.2", "-X1/3:~ -B1:3 -W1.3"],
        vec![("-W1", Amps(0.015))],
    );
    add(
        "lighting behind a switch",
        vec![("L1", "pot_l1", None), ("N", "pot_n", None), ("-F1", "cb1", breaker("10 A")), ("-S1", "key_no", None), ("-E1", "lamp", Some((Signal, "", "230 V AC", "Current consumption: 0.5 A")))],
        vec!["L1 -F1:1", "-F1:2 -S1:13 -W1.1", "-S1:14 -E1:X1 -W2.1", "-E1:X2 N -W2.2"],
        vec![("-W1", Amps(0.5)), ("-W2", Amps(0.5))],
    );
    let outlet = || ("-X1", "socket", load(SocketOutlet, "16 A", "230 V AC"));
    let rcd = || ("-F1", "rcd2", Some((ResidualCurrent, "40 A", "", "")));
    add(
        "outlet behind the residual current device and the breaker",
        vec![("L1", "pot_l1", None), ("N", "pot_n", None), rcd(), ("-F2", "cb1", breaker("16 A")), outlet()],
        vec!["L1 -F1:1", "N -F1:3", "-F1:2 -F2:1", "-F2:2 -X1:L -W1.1", "-F1:4 -X1:N -W1.2"],
        vec![("-W1", Amps(16.0))],
    );
    add(
        "outlet behind the breaker and the residual current device",
        vec![("L1", "pot_l1", None), ("N", "pot_n", None), rcd(), ("-F2", "cb1", breaker("16 A")), outlet()],
        vec!["L1 -F2:1", "-F2:2 -F1:1", "N -F1:3", "-F1:2 -X1:L -W1.1", "-F1:4 -X1:N -W1.2"],
        vec![("-W1", Amps(16.0))],
    );
    let two = |a| vec![("L1", "pot_l1", None), ("L2", "pot_l2", None), ("N", "pot_n", None), ("-F1", "cb2", Some((Breaker2, "16 A", "", ""))), ("-Q1", "swdisc2", None), ("-E1", "heater", load(Heater, a, "230 V AC")), ("-E2", "heater", load(Heater, a, "230 V AC"))];
    let poles = ["L1 -F1:1", "L2 -F1:3", "-F1:2 -Q1:1 -W1.1", "-F1:4 -Q1:3 -W1.2", "-Q1:2 -E1:1", "-Q1:4 -E2:1"];
    add("two poles, a load on each", two("10 A"), poles.to_vec(), vec![("-W1", Amps(10.0))]);
    add("two poles, a load from each to the neutral", two("12 A"), [&poles[..], &["-E1:2 N", "-E2:2 N"]].concat(), vec![("-W1", Amps(12.0))]);
    add(
        "plus and minus of a power supply in two cables",
        vec![("-T1", "psu", SUPPLY), ("-E1", "box1", load(Generic, "18 A", "24 V DC"))],
        vec!["-T1:L+ -E1:1 -W1.1", "-E1:2 -T1:M -W2.1"],
        vec![("-W1", Amps(18.0)), ("-W2", Amps(18.0))],
    );
    add(
        "minus of several loads in a cable of its own",
        vec![("-T1", "psu", SUPPLY), ("-E1", "box1", load(Generic, "9 A", "24 V DC")), ("-E2", "box1", load(Generic, "9 A", "24 V DC")), ("-X1/1", "term", None), ("-X1/2", "term", None)],
        vec!["-T1:L+ -X1/1 -W1.1", "-X1/1:~ -E1:1", "-X1/1:~ -E2:1", "-E1:2 -X1/2:~", "-E2:2 -X1/2:~", "-X1/2 -T1:M -W2.1"],
        vec![("-W1", Amps(18.0)), ("-W2", NotVerified("only return conductors"))],
    );
    add(
        "drawing without a potential",
        vec![("-F1", "cb1", breaker("16 A")), ("-E1", "heater", load(Heater, "10 A", "230 V AC"))],
        vec!["-F1:2 -E1:1 -W1.1"],
        vec![("-W1", Amps(10.0))],
    );
    add(
        "box with a consumption and a load behind it",
        vec![("L1", "pot_l1", None), ("-F1", "cb1", breaker("40 A")), ("-Z1", "box1", Some((Generic, "", "230 V AC", "Current consumption: 20 mA"))), ("-E1", "heater", load(Heater, "30 A", "230 V AC"))],
        vec!["L1 -F1:1", "-F1:2 -Z1:1 -W1.1", "-Z1:2 -E1:1"],
        vec![("-W1", Amps(30.02))],
    );
    add(
        "protective conductor alone, and a cable that ends at terminals",
        vec![("PE", "pot_pe", None), ("L1", "pot_l1", None), ("-F1", "cb1", breaker("6 A")), ("-X1/1", "term", None), ("-X1/PE", "term", None), ("-M1", "motor3", motor("9 A"))],
        vec!["PE -X1/PE", "-X1/PE:~ -M1:PE -W1.1", "L1 -F1:1", "-F1:2 -X1/1 -W2.1"],
        vec![("-W1", Nothing(Idle::Protective)), ("-W2", Nothing(Idle::End))],
    );
    add(
        "load without data",
        vec![("L1", "pot_l1", None), ("-F1", "cb1", breaker("16 A")), ("-E1", "heater", load(Heater, "", ""))],
        vec!["L1 -F1:1", "-F1:2 -E1:1 -W1.1"],
        vec![("-W1", NotVerified("rated current of the load -E1 missing"))],
    );
    all
}

#[test]
fn every_circuit_of_the_table_gives_what_it_says() {
    let mut wrong = Vec::new();
    for c in table() {
        let prj = drawn(&c);
        let found = drops(&prj);
        for (cable, want) in &c.want {
            let d = found.iter().find(|d| d.cable == *cable).unwrap();
            let missing: Vec<String> = d.missing().iter().map(|t| t.text()).collect();
            let right = match want {
                Amps(i) => d.current.is_some_and(|x| (x - i).abs() < 0.006) && missing.is_empty() && d.verdict(4.0) == Some(Verdict::Pass),
                NotVerified(text) => d.verdict(4.0) == Some(Verdict::NotVerified) && missing.len() == 1 && missing[0].contains(text),
                Nothing(why) => d.idle == Some(*why) && d.verdict(4.0).is_none(),
            };
            if !right {
                wrong.push(format!("{} {cable}: {:?} A of {}, idle {:?}, {missing:?}", c.name, d.current, d.load, d.idle));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn no_connected_cable_is_left_without_a_word() {
    let mut projects: Vec<(String, Project)> = table().iter().map(|c| (c.name.to_string(), drawn(c))).collect();
    projects.push(("demo".into(), openecraft_core::sample::demo_project()));
    projects.extend(openecraft_core::sample::EXAMPLES.iter().map(|e| (e.key.to_string(), (e.build)())));
    let mut silent = Vec::new();
    for (name, prj) in &projects {
        let conns = openecraft_core::analysis::Analysis::build(prj).connections;
        for d in cable_drops(prj, &conns).iter().filter(|d| conns.iter().any(|c| c.cable == d.cable)) {
            // One of the three: a current, a message or why nothing flows, and that never beside one of the others.
            let said = d.current.is_some() || !d.missing().is_empty();
            if said == d.idle.is_some() {
                silent.push(format!("{name} {}: {:?} A, idle {:?}, {:?}", d.cable, d.current, d.idle, d.missing().iter().map(|t| t.text()).collect::<Vec<_>>()));
            }
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}
