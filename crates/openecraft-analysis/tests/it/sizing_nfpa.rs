//! Whole circuits after NFPA 79 and NFPA 70, calculated by hand in the comments.

use openecraft_core::issue::{Severity, Verdict};
use openecraft_core::netlist::{connections, Netlist};
use openecraft_core::parts::FnKind;
use openecraft_core::sizing::{cable_drops, problems, size_wires};
use openecraft_core::testkit::Kit;

/// A US project: 75 °C insulation, terminals for 60 °C, 30 °C ambient, so that the values are those of the tables.
fn us() -> Kit {
    let mut k = Kit::new();
    k.prj.electrical.standards = vec!["nfpa79".into()];
    k.prj.electrical.supply.voltage = 480.0;
    k.prj.electrical.conditions.ambient = 30.0;
    k.prj.electrical.conditions.nfpa.insulation = Some(75);
    k.prj.electrical.conditions.nfpa.terminals = Some(60);
    k
}

fn found(k: &Kit) -> Vec<(Severity, String)> {
    let (nl, open) = (Netlist::build(&k.prj, true), Netlist::build(&k.prj, false));
    problems(&k.prj, &nl, &open, &connections(&k.prj, &nl, &open)).into_iter().map(|i| (i.severity, i.message())).collect()
}

fn size_all(k: &mut Kit, size: &str) {
    k.prj.pages[0].wires.iter_mut().for_each(|w| w.cross_section = size.into());
}

fn set_current(k: &mut Kit, tag: &str, current: &str) {
    let number = k.prj.devices[tag].parts[0].number.clone();
    k.prj.parts.iter_mut().find(|p| p.number == number).unwrap().current = current.into();
}

fn set_tech(k: &mut Kit, tag: &str, data: &str) {
    let number = k.prj.devices[tag].parts[0].number.clone();
    k.prj.parts.iter_mut().find(|p| p.number == number).unwrap().tech_data = data.into();
}

const POLES: [(&str, &str); 3] = [("1", "2"), ("3", "4"), ("5", "6")];

/// Breaker -Q`n`, overload relay -F`n` and motor -M`n` of `hp` at `x`; returns the breaker.
fn branch(k: &mut Kit, n: usize, x: f32, y: f32, hp: &str, breaker: &str) -> u64 {
    let q = k.sym("cb3", x, y, &format!("-Q{n}"), "");
    let f = k.sym("ol3", x, y + 40.0, &format!("-F{n}"), "");
    let m = k.sym("motor3", x, y + 80.0, &format!("-M{n}"), "");
    for ((line, load), u) in POLES.into_iter().zip(["U1", "V1", "W1"]) {
        k.wire((q, load), (f, line));
        k.wire((f, load), (m, u));
    }
    k.part(&format!("-Q{n}"), FnKind::Breaker3, "1 2 3 4 5 6", |p| p.current = breaker.into());
    k.part(&format!("-M{n}"), FnKind::Motor3, "U1 V1 W1", |p| (p.power, p.voltage) = (hp.into(), "460 V".into()));
    q
}

/// The feeder -Q0 of 45 A with the first `count` of three motor branches: 10, 5 and 3 hp.
fn feeder(count: usize) -> Kit {
    let mut k = us();
    let q0 = k.sym("cb3", 60.0, 20.0, "-Q0", "");
    k.part("-Q0", FnKind::Breaker3, "1 2 3 4 5 6", |p| p.current = "45 A".into());
    for (n, x, hp, breaker) in [(1, 60.0, "10 hp", "35 A"), (2, 160.0, "5 hp", "20 A"), (3, 260.0, "3 hp", "15 A")].into_iter().take(count) {
        let q = branch(&mut k, n, x, 60.0 + 7.0 * n as f32, hp, breaker);
        for (line, load) in POLES {
            k.wire((q0, load), (q, line));
        }
    }
    k
}

/// 10 hp at 460 V: 14 A (table 430.250). Conductors 1.25 × 14 = 17.5 A: 14 AWG carries 15 A, 12 AWG
/// 20 A. Inverse time breaker 2.5 × 14 = 35 A; up to 4 × 14 = 56 A if the motor does not start.
#[test]
fn a_motor_branch_at_480_v() {
    let mut k = us();
    branch(&mut k, 1, 100.0, 40.0, "10 hp", "35 A");
    size_all(&mut k, "12 AWG");
    assert_eq!(found(&k), [], "35 A in front of 20 A conductors is right for a motor");
    size_all(&mut k, "14 AWG");
    let thin = found(&k);
    assert!(!thin.is_empty() && thin.iter().all(|i| i.0 == Severity::Error && i.1.starts_with("Cross-section 14 AWG carries 15 A, -M1 behind -Q1 needs 17.5 A (NFPA 79 12.5.3; ")), "{thin:?}");
    assert!(thin[0].1.contains("table 12.5.1: 14 AWG at 75 °C") && thin[0].1.contains("NFPA 70:2026, table 430.250"), "{thin:?}");
    // Sized to the next conductor that fits, in AWG.
    assert_eq!(size_wires(&mut k.prj), 6);
    assert!(k.prj.pages[0].wires.iter().all(|w| w.cross_section == "12 AWG"));
    assert_eq!((found(&k), size_wires(&mut k.prj)), (vec![], 0));
    // 2.5 mm² counts as 14 AWG, 4 mm² as 12 AWG.
    size_all(&mut k, "2.5 mm²");
    assert!(!found(&k).is_empty());
    size_all(&mut k, "4 mm²");
    assert_eq!(found(&k), []);

    set_current(&mut k, "-Q1", "50 A");
    assert_eq!(found(&k), [(Severity::Warning, "-Q1: not verified, 50 A for -M1: above 35 A only if the motor does not start otherwise (NFPA 79:2024, 7.2.10.1.5 to 7.2.10.1.8)".into())]);
    set_tech(&mut k, "-Q1", "Trip type: inverse time");
    set_current(&mut k, "-Q1", "60 A");
    assert_eq!(found(&k), [(Severity::Error, "-Q1: 60 A is above the 56 A allowed for -M1 (NFPA 79:2024, table 7.2.10.1.1, starting duty AC-3 assumed)".into())]);
}

/// 14 AWG for 17.5 A: too thin at 60 °C (15 A), enough at 75 °C (20 A). What decides is told once,
/// not at every wire.
#[test]
fn a_missing_temperature_that_decides_is_told_once() {
    let mut k = us();
    branch(&mut k, 1, 100.0, 40.0, "10 hp", "35 A");
    size_all(&mut k, "14 AWG");
    k.prj.electrical.conditions.nfpa.terminals = None;
    assert_eq!(found(&k), [(Severity::Warning, "Not verified, temperature rating of the terminals missing (Electrical calculations, installation conditions): it decides about -Q1".into())]);
    k.prj.electrical.conditions.nfpa.insulation = None;
    assert_eq!(found(&k), [(Severity::Warning, "Not verified, insulation temperature of the wires missing (Electrical calculations, installation conditions): it decides about -Q1".into())]);
    // 18 AWG is too thin with every insulation, 12 AWG enough with every one.
    size_all(&mut k, "18 AWG");
    assert!(found(&k).iter().all(|i| i.0 == Severity::Error));
    size_all(&mut k, "14 AWG");
    assert_eq!(size_wires(&mut k.prj), 6);
    assert!(k.prj.pages[0].wires.iter().all(|w| w.cross_section == "12 AWG"));
    assert_eq!(found(&k), []);
    // Both kinds of rule sets: NFPA decides and the user is told.
    k.prj.electrical.standards.push("iec60204-1".into());
    assert_eq!(found(&k), [(Severity::Info, "Rule sets of IEC and NFPA are both active: the conductors are sized with NFPA 79:2024".into())]);
}

/// A motor circuit protector trips at once and may be larger: 8 × 14 = 112 A, 11 × 14 = 154 A for some
/// motor designs, but only in a listed combination controller.
#[test]
fn an_instantaneous_trip_breaker_is_no_error() {
    let mut k = us();
    branch(&mut k, 1, 100.0, 40.0, "10 hp", "100 A");
    size_all(&mut k, "12 AWG");
    let only = "only allowed as an instantaneous trip breaker in a listed combination controller";
    let one = |k: &Kit| {
        let mut all = found(k);
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    };
    let (severity, text) = one(&k);
    assert!(severity == Severity::Warning && text.contains(only) && text.contains("up to 112 A ("), "{text}");
    set_current(&mut k, "-Q1", "125 A");
    assert!(one(&k).1.contains("up to 154 A for some motor designs"));
    set_current(&mut k, "-Q1", "160 A");
    assert_eq!(one(&k).0, Severity::Error);
    // Its part says how it trips: one that trips at once never passes as an ordinary breaker.
    set_current(&mut k, "-Q1", "30 A");
    assert_eq!(found(&k), []);
    set_tech(&mut k, "-Q1", "Trip type: instantaneous");
    assert!(one(&k).1.contains(only));
}

/// Motors of 14, 7.6 and 4.8 A behind 45 A: 47.4 A are allowed if they run together, 35 A if not.
#[test]
fn whether_motors_run_together_is_stated_at_the_device_or_the_project() {
    use openecraft_core::properties::{set, Object};
    let mut k = feeder(3);
    let q0 = Object::Device("-Q0".into());
    size_all(&mut k, "10 AWG");
    assert!(found(&k)[0].1.contains("35 A are allowed if they are interlocked"));
    // One answer for the project settles it.
    set(&mut k.prj, &Object::Project, "project.motors_together", "yes").unwrap();
    assert_eq!(found(&k), []);
    // 12 AWG is too thin for the sum, and that is known now.
    size_all(&mut k, "12 AWG");
    let thin = found(&k);
    assert!(!thin.is_empty() && thin.iter().all(|i| i.0 == Severity::Error && i.1.ends_with("; the motors run together, stated for the project)")), "{thin:?}");
    // The device wins. Which of three motors run together is still open for the wires; the limit is 35 A.
    set(&mut k.prj, &q0, "device.motors_together", "no").unwrap();
    let messages = found(&k);
    assert!(messages.iter().all(|i| i.0 == Severity::Warning) && messages.iter().any(|i| i.1.contains("need 29.9 A if they run together")), "{messages:?}");
    assert!(messages.iter().any(|i| i.1.contains("above 35 A only if") && i.1.ends_with("; the motors do not all run together, stated at -Q0)")), "{messages:?}");
    // Of two motors that never run together the larger decides: 17.5 A, 35 A.
    let mut k = feeder(2);
    size_all(&mut k, "12 AWG");
    set_current(&mut k, "-Q0", "35 A");
    assert!(!found(&k).is_empty());
    set(&mut k.prj, &q0, "device.motors_together", "no").unwrap();
    assert_eq!(found(&k), []);
}

/// One motor behind two contactors is one motor, never two: reversing, with two phases crossed.
#[test]
fn a_reversing_motor_counts_once() {
    let mut k = us();
    let q = k.sym("cb3", 100.0, 20.0, "-Q1", "");
    let (k1, k2) = (k.sym("main3", 100.0, 60.0, "-K1", ""), k.sym("main3", 160.0, 63.0, "-K2", ""));
    let f = k.sym("ol3", 100.0, 110.0, "-F1", "");
    let m = k.sym("motor3", 100.0, 150.0, "-M1", "");
    for (((line, load), u), crossed) in POLES.into_iter().zip(["U1", "V1", "W1"]).zip(["5", "3", "1"]) {
        k.wire((q, load), (k1, line));
        k.wire((q, load), (k2, line));
        k.wire((k1, load), (f, line));
        k.wire((k2, load), (f, crossed));
        k.wire((f, load), (m, u));
    }
    k.part("-Q1", FnKind::Breaker3, "1 2 3 4 5 6", |p| p.current = "35 A".into());
    k.part("-M1", FnKind::Motor3, "U1 V1 W1", |p| (p.power, p.voltage) = ("10 hp".into(), "460 V".into()));
    size_all(&mut k, "12 AWG");
    assert_eq!(found(&k), [], "17.5 A, not twice the motor");
}

/// The device may only be larger where something else protects the motor against overload and its
/// current is known.
#[test]
fn a_motor_branch_without_its_data_is_not_verified() {
    let mut k = us();
    branch(&mut k, 1, 100.0, 40.0, "", "35 A");
    size_all(&mut k, "12 AWG");
    assert_eq!(found(&k), [(Severity::Warning, "-Q1: not verified, current of -M1 missing".into())]);
    // Neither where the wires carry the device.
    size_all(&mut k, "6 AWG");
    assert_eq!(found(&k).len(), 1);
    size_all(&mut k, "12 AWG");
    // Without horsepower the current of the part counts: 13 A.
    set_current(&mut k, "-M1", "13 A");
    assert_eq!(found(&k), []);

    let mut k = us();
    let q = k.sym("cb3", 100.0, 40.0, "-Q1", "");
    let m = k.sym("motor3", 100.0, 80.0, "-M1", "");
    for ((_, load), u) in POLES.into_iter().zip(["U1", "V1", "W1"]) {
        k.wire((q, load), (m, u));
    }
    k.part("-Q1", FnKind::Breaker3, "1 2 3 4 5 6", |p| p.current = "35 A".into());
    k.part("-M1", FnKind::Motor3, "U1 V1 W1", |p| p.current = "14 A".into());
    size_all(&mut k, "12 AWG");
    assert_eq!(found(&k), [(Severity::Warning, "-Q1: not verified, no overload protection found between it and -M1".into())]);
}

/// 14 A with fuses: 1.75 × 14 = 24.5 A, the next standard size is 25 A; class CC time-delay and
/// the fast classes 3 × 14 = 42 A, 45 A.
#[test]
fn the_class_of_the_fuses_decides() {
    let mut k = us();
    branch(&mut k, 1, 100.0, 40.0, "10 hp", "25 A");
    size_all(&mut k, "12 AWG");
    let part = k.prj.devices["-Q1"].parts[0].number.clone();
    let fuse = |k: &mut Kit, current: &str, class: &str| {
        let p = k.prj.parts.iter_mut().find(|p| p.number == part).unwrap();
        p.functions[0].kind = FnKind::Fuse3;
        (p.current, p.tech_data) = (current.into(), if class.is_empty() { String::new() } else { format!("Fuse class: {class}") });
    };
    let messages = |k: &Kit| found(k).into_iter().map(|i| i.1).collect::<Vec<_>>();
    fuse(&mut k, "25 A", "");
    assert_eq!(messages(&k), [""; 0], "allowed for every class");
    fuse(&mut k, "45 A", "");
    assert_eq!(messages(&k), ["-Q1: not verified, 45 A for -M1: the fuse class is missing, 25 A are allowed for every class (NFPA 79:2024, table 7.2.10.1.1, starting duty AC-3 assumed)"]);
    fuse(&mut k, "45 A", "CC time-delay");
    assert_eq!(messages(&k), [""; 0]);
    fuse(&mut k, "45 A", "J non-time-delay");
    assert_eq!(messages(&k), [""; 0]);
    fuse(&mut k, "45 A", "J time-delay");
    assert_eq!(messages(&k), ["-Q1: 45 A is above the 31.5 A allowed for -M1 (NFPA 79:2024, table 7.2.10.1.1, starting duty AC-3 assumed)"]);
}

/// A 120 V control circuit: 14 AWG behind 15 A, 16 AWG behind 10 A, 18 AWG behind 7 A (240.4(D)).
#[test]
fn a_control_circuit_at_120_v() {
    let mut k = us();
    let f = k.sym("cb1", 100.0, 40.0, "-F1", "");
    let p = k.sym("lamp", 100.0, 80.0, "-P1", "");
    k.wire((f, "2"), (p, "X1"));
    k.part("-F1", FnKind::Breaker1, "1 2", |p| p.current = "15 A".into());
    size_all(&mut k, "14 AWG");
    assert_eq!(found(&k), []);
    size_all(&mut k, "18 AWG");
    assert_eq!(found(&k), [(Severity::Error, "Cross-section 18 AWG may be protected with 7 A at most, -F1 has 15 A (NFPA 79:2024 12.6.1.1 and 12.6.1.2)".into())]);
    // With 90 °C insulation and terminals 18 AWG carries 14 A: the limit of small conductors stays.
    k.prj.electrical.conditions.nfpa.insulation = Some(90);
    k.prj.electrical.conditions.nfpa.terminals = Some(90);
    set_current(&mut k, "-F1", "10 A");
    assert_eq!(found(&k).len(), 1);
    size_all(&mut k, "16 AWG");
    assert_eq!(found(&k), []);
    // A size, an insulation or a table that is not there is said, never taken from IEC.
    size_all(&mut k, "13 AWG");
    assert_eq!(found(&k), [(Severity::Warning, "-F1: not verified, cross-section 13 AWG behind it: the sizing table has no value for this size, material, installation or temperature".into())]);
    size_all(&mut k, "14 AWG");
    // NFPA 70 has the same limit in 240.4(D), and no value for 18 AWG in a raceway.
    k.prj.electrical.conditions.nfpa.tables = "nfpa70-2026".into();
    set_current(&mut k, "-F1", "20 A");
    assert_eq!(found(&k), [(Severity::Error, "Cross-section 14 AWG may be protected with 15 A at most, -F1 has 20 A (NFPA 70:2026 240.4(D))".into())]);
    k.prj.electrical.conditions.nfpa.tables = "nfpa70-2099".into();
    assert!(found(&k)[0].1.contains("not in this version"));
}

/// Motors of 10, 5 and 3 hp at 460 V: 14, 7.6 and 4.8 A. Feeder conductors 1.25 × 14 + 7.6 + 4.8 =
/// 29.9 A: 12 AWG (20 A) is too thin, 10 AWG carries 30 A. Feeder device: the largest branch device allowed, 35 A,
/// and 12.4 A = 47.4 A (430.62(A)); 56 + 12.4 = 68.4 A where the motor does not start otherwise.
#[test]
fn a_feeder_with_several_motors() {
    let mut k = feeder(3);
    size_all(&mut k, "10 AWG");
    // 45 A: allowed if they run together, not if they are interlocked. Told once.
    assert_eq!(found(&k), [(Severity::Warning, "-Q0: not verified, 45 A for -M1, -M2, -M3: 35 A are allowed if they are interlocked, 47.4 A if they run together (NFPA 79:2024, table 7.2.10.1.1, starting duty AC-3 assumed)".into())]);
    set_current(&mut k, "-Q0", "35 A");
    assert_eq!(found(&k), []);
    set_current(&mut k, "-Q0", "60 A");
    let messages: Vec<String> = found(&k).into_iter().map(|i| i.1).collect();
    assert_eq!(messages, ["-Q0: not verified, 60 A for -M1, -M2, -M3: above 47.4 A only if the motor does not start otherwise (NFPA 79:2024, 7.2.10.1.5 to 7.2.10.1.8)"]);
    set_tech(&mut k, "-Q1", "Trip type: inverse time");
    set_current(&mut k, "-Q0", "70 A");
    assert!(found(&k)[0].1.starts_with("-Q0: 70 A is above the 68.4 A allowed for -M1, -M2, -M3"));
    // Conductors that carry the device may have it (430.62(B)): 4 AWG, 70 A.
    size_all(&mut k, "4 AWG");
    assert_eq!(found(&k), []);
    // 20 A do for the largest motor alone (17.5 A), if the others never run with it.
    size_all(&mut k, "12 AWG");
    set_current(&mut k, "-Q0", "45 A");
    let messages: Vec<(Severity, String)> = found(&k);
    assert_eq!(messages.len(), 2, "the wires and the device: {messages:?}");
    assert!(messages[0].0 == Severity::Warning && messages[0].1.starts_with("-Q0: not verified, cross-section 12 AWG carries 20 A: -M1, -M2, -M3 need 29.9 A if they run together"));
    size_all(&mut k, "14 AWG");
    let mut thin = found(&k);
    thin.retain(|i| i.1.contains("behind -Q0"));
    assert!(!thin.is_empty() && thin.iter().all(|i| i.1.contains("carries 15 A, -M1, -M2, -M3 behind -Q0 needs 29.9 A (NFPA 79 12.5.4; ")), "{thin:?}");
}

/// 14 A over 300 m of 12 AWG: Z = |6.6 + j0.223| = 6.604 Ω/km (table 9), √3 × 14 × 0.3 × 6.604 = 48 V, 10.4 % of 460 V.
/// Over 60 m 2.1 %.
#[test]
fn the_voltage_drop_recommended_is_no_requirement() {
    let mut k = us();
    let x = k.sym("cb3", 100.0, 40.0, "-Q1", "");
    let m = k.sym("motor3", 100.0, 80.0, "-M1", "");
    for (((_, load), u), core) in POLES.into_iter().zip(["U1", "V1", "W1"]).zip(["1", "2", "3"]) {
        k.core((x, load), (m, u), "-W1", core);
    }
    k.cable("-W1", "1 2 3 GNYE", "12 AWG", 300.0);
    k.part("-M1", FnKind::Motor3, "U1 V1 W1", |p| (p.power, p.voltage) = ("10 hp".into(), "460 V".into()));
    let drops = |k: &Kit| {
        let (nl, open) = (Netlist::build(&k.prj, true), Netlist::build(&k.prj, false));
        cable_drops(&k.prj, &connections(&k.prj, &nl, &open)).remove(0)
    };
    let d = drops(&k);
    let (v, pct) = d.drop.unwrap();
    assert!((v - 48.04).abs() < 0.05 && (pct - 10.44).abs() < 0.02, "{v} {pct}");
    assert_eq!((d.current, d.need, d.ampacity, d.carries), (Some(14.0), Some(17.5), Some(20.0), Some(true)));
    assert!(d.basis.contains("table 12.5.1") && d.basis.contains("chapter 9, table 9") && d.basis.contains("table 430.250"), "{}", d.basis);
    let about = |k: &Kit| found(k).into_iter().filter(|i| i.1.starts_with("-W1")).collect::<Vec<_>>();
    assert_eq!(about(&k), [(Severity::Warning, "-W1: voltage drop 48.0 V (10.4 %) above the 3 % NFPA 70 recommends (a recommendation, not a requirement)".into())]);
    assert_eq!(d.verdict(openecraft_core::sizing::drop_limits(&k.prj).0), Some(Verdict::Pass));
    k.prj.cables[0].length = 60.0;
    assert_eq!(about(&k), []);
    // A limit of the customer is one.
    k.prj.electrical.rule_sets.push(openecraft_core::rules::RuleSet { name: "ACME".into(), active: true, limits: openecraft_core::rules::LimitOverrides { voltage_drop: Some(2.0), ..Default::default() }, ..Default::default() });
    assert!(about(&k)[0].1.ends_with("above 2 %"));
    k.prj.cables[0].cross_section = "14 AWG".into();
    assert!(about(&k).iter().any(|i| i.0 == Severity::Error && i.1.starts_with("-W1: 14 AWG carries 15 A, the load -M1 of 14 A needs 17.5 A")));
}

/// What the next steps bring is said, once for each drive and transformer, however large the wires are.
#[test]
fn drives_and_transformers_never_pass_silently() {
    for (symbol, kind, text) in [
        ("vfd", FnKind::FrequencyConverter, "-T1: not verified, conductors of drives are not checked yet (NFPA 70, 430.122)"),
        ("trafo", FnKind::Transformer, "-T1: not verified, the primary and secondary protection of transformers is not checked yet (NFPA 70, 450.5)"),
    ] {
        let mut k = us();
        let f = k.sym("cb1", 100.0, 40.0, "-F1", "");
        let t = k.sym(symbol, 100.0, 100.0, "-T1", "");
        let pin = k.prj.pages[0].symbols.last().unwrap().pins[0].clone();
        k.wire((f, "2"), (t, &pin));
        k.part("-F1", FnKind::Breaker1, "1 2", |p| p.current = "15 A".into());
        k.part("-T1", kind, &pin, |p| p.current = "8 A".into());
        for size in ["6 AWG", "16 AWG"] {
            size_all(&mut k, size);
            assert_eq!(found(&k), [(Severity::Warning, text.into())], "{size}");
        }
    }
}

/// The same circuit after IEC 60204-1: 1.5 mm² carry 13.5 A at 40 °C behind 16 A, 2.5 mm² 18.3 A.
#[test]
fn an_iec_circuit_does_not_change() {
    let mut k = Kit::new();
    branch(&mut k, 1, 100.0, 40.0, "10 hp", "16 A");
    size_all(&mut k, "1.5 mm²");
    assert!(found(&k).iter().all(|i| *i == (Severity::Error, "Cross-section 1.5 mm² carries 13.5 A, less than the 16 A of -Q1".into())));
    assert_eq!(size_wires(&mut k.prj), 6);
    assert!(k.prj.pages[0].wires.iter().all(|w| w.cross_section == "2.5 mm²"));
    assert_eq!(found(&k), []);
}
