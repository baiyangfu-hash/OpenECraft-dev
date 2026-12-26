//! The wires behind a protective device after NFPA 79 and NFPA 70. A wire has to carry the
//! rating of the device (or a rating one standard size below it), and small conductors have a
//! highest device of their own. In a motor circuit the device only protects against short
//! circuit and may be larger, up to a percentage of the motor current, where an overload relay
//! or a motor protection switch protects the motor and every current is known; the wires then
//! carry 125 % of the largest motor and the other loads. What these rules need and the project
//! does not say is not verified, and so is what is not covered here: taps to a smaller device,
//! drives, conductors inside a wye-delta connection.

use super::*;
use openecraft_i18n::tr;
use crate::conductors::{horsepower, Capacity, Size, Tables};

/// A load behind a protective device.
struct Load {
    tag: String,
    kind: Option<FnKind>,
    /// The full-load current and where it is from.
    current: Option<(f32, String)>,
    /// A motor with both ends of its windings led out (wye-delta).
    open_windings: bool,
}

impl Load {
    fn motor(&self) -> bool {
        matches!(self.kind, Some(FnKind::Motor3 | FnKind::Motor1 | FnKind::MotorDc))
    }

    fn drive(&self) -> bool {
        matches!(self.kind, Some(FnKind::FrequencyConverter | FnKind::SoftStarter))
    }
}

/// How a load is reached from a net.
#[derive(Clone, Default, PartialEq)]
struct Way {
    /// Through an overload relay or a motor protection switch.
    overload: bool,
    /// The last protective device before the load: the page and the index of its symbol.
    device: Option<(usize, usize)>,
}

/// The loads fed over each net behind a protective device: index into the loads, with the way to it.
type Fed = HashMap<usize, BTreeMap<usize, Way>>;

/// Full-load current of a motor or another load: of a motor by its horsepower after the table of
/// NFPA 70 (430.6), otherwise the current of its part.
pub(super) fn load_current(prj: &Project, tables: &Tables, tag: &str, kind: Option<FnKind>) -> Option<(f32, String)> {
    let parts = device_parts(prj, tag);
    let phases = match kind {
        Some(FnKind::Motor3) => 3,
        Some(FnKind::Motor1) => 1,
        _ => 0,
    };
    let providing = |p: &&Cow<Part>| kind.is_some_and(|k| p.functions.iter().any(|f| f.kind == k));
    let chosen: Vec<&Cow<Part>> = if parts.iter().any(|p| providing(&p)) { parts.iter().filter(providing).collect() } else { parts.iter().collect() };
    let by_power = |p: &&Cow<Part>| {
        let hp = p.power.to_ascii_lowercase().contains("hp").then(|| horsepower(&p.power))??;
        let volts = parse_voltage(&p.voltage).unwrap_or(prj.electrical.supply.voltage);
        tables.motor_current(phases, hp, volts).map(|(i, table)| (i, format!("{}, {}", tables.rules().title(), crate::conductors::table_name(table))))
    };
    let stated = || chosen.iter().filter_map(|p| parse_current(&p.current)).reduce(f32::max).map(|i| (i, tr("current of the part").to_string()));
    chosen.iter().find_map(by_power).or_else(stated)
}

/// The nets behind symbol `sym` away from the supply, through the protective devices after it too,
/// and the loads each net feeds.
fn walk(prj: &Project, nl: &Netlist, tables: &Tables, page: usize, sym: usize, turned: &BTreeSet<u64>) -> (Vec<Load>, Fed) {
    let s = &prj.pages[page].symbols[sym];
    let start = (0..s.pins.len()).filter(|&i| on_line_side(s, i, turned) == Some(false)).filter_map(|i| nl.pin_net.get(&(s.id, i)).copied());
    let mut level: HashMap<usize, usize> = start.map(|n| (n, 0)).collect();
    let mut order: Vec<usize> = level.keys().copied().collect();
    order.sort_unstable();
    let (mut loads, mut index): (Vec<Load>, HashMap<&str, usize>) = (Vec::new(), HashMap::new());
    let mut edges: Vec<(usize, usize, Way)> = Vec::new();
    let mut fed: Fed = HashMap::new();
    let mut k = 0;
    while k < order.len() {
        let n = order[k];
        k += 1;
        for p in &nl.nets[n].pins {
            let other = &prj.pages[p.page].symbols[p.sym];
            if other.id == s.id || other.tag.is_empty() {
                continue;
            }
            let kind = kind_of(prj, other);
            let protective = is_protective(prj, other) && !isolates_only(prj, &other.tag);
            let through = if protective {
                // The supply reaches a protective device at its line side; its load side is another feed.
                (on_line_side(other, p.pin, turned) == Some(true)).then(|| partner_pin(other, p.pin)).flatten()
            } else {
                conductor_partner(prj, other, p.pin).or_else(|| passes_current(prj, other).then(|| partner_pin(other, p.pin)).flatten())
            };
            if let Some(m) = through.and_then(|j| nl.pin_net.get(&(other.id, j)).copied()) {
                let next = level[&n] + 1;
                if let std::collections::hash_map::Entry::Vacant(e) = level.entry(m) {
                    e.insert(next);
                    order.push(m);
                }
                // Not back towards the supply, nor across to another phase (reversing contactors).
                if level[&m] == next {
                    let way = Way { overload: matches!(kind, Some(FnKind::Overload | FnKind::MotorProtection)), device: protective.then_some((p.page, p.sym)) };
                    edges.push((n, m, way));
                }
                continue;
            }
            let feedthrough = prj.symbol(&other.sym).is_none_or(|d| other.func(&d).is_feedthrough() || !other.func(&d).has_tag());
            let idle = matches!(kind, Some(FnKind::Terminal | FnKind::PlugPin | FnKind::SurgeProtection | FnKind::Meter | FnKind::CurrentTransformer));
            if protective || feedthrough || idle || passes_current(prj, other) || conductor_partner(prj, other, p.pin).is_some() {
                continue;
            }
            let i = *index.entry(&other.tag).or_insert_with(|| {
                let windings = |name: &str| other.pins.iter().any(|x| x.eq_ignore_ascii_case(name));
                loads.push(Load { tag: other.tag.clone(), kind, current: load_current(prj, tables, &other.tag, kind), open_windings: windings("U2") && windings("W2") });
                loads.len() - 1
            });
            fed.entry(n).or_default().insert(i, Way::default());
        }
    }
    // From the loads towards the device: a net feeds what the nets after it feed.
    edges.sort_by_key(|e| std::cmp::Reverse(level[&e.0]));
    for (n, m, way) in edges {
        let after = fed.get(&m).cloned().unwrap_or_default();
        let here = fed.entry(n).or_default();
        for (load, w) in after {
            let w = Way { overload: w.overload || way.overload, device: w.device.or(way.device) };
            // Reached on two ways: protected only where both are.
            here.entry(load).and_modify(|x| x.overload &= w.overload).or_insert(w);
        }
    }
    (loads, fed)
}

/// The kind of a protective device in the table of motor circuits.
enum Kind {
    Breaker,
    /// By the classes its part states (`Fuse class: J time-delay`); empty: not stated.
    Fuse(&'static [&'static str]),
    /// A motor protection switch: its setting protects the motor.
    MotorSwitch,
}

fn kind(prj: &Project, symbol: &SymbolInst) -> Kind {
    let parts = protective_parts(prj, &symbol.tag, Some(symbol));
    let class = |p: &Part| {
        let text = p.tech_value("Fuse class")?.to_ascii_uppercase().replace("CLASS", " ");
        let slow = !text.contains("NON") && (text.contains("DELAY") || text.contains("DUAL"));
        let has = |c: &str| text.split(|x: char| !x.is_ascii_alphanumeric()).any(|w| w == c);
        Some(match slow {
            true if has("RK5") || text.contains("RK-5") => &["td_rk5", "td"][..],
            true if has("RK1") || text.contains("RK-1") => &["td_rk1", "td"],
            true if has("J") || has("CF") => &["td_j", "td"],
            true if has("CC") => &["td_cc"],
            false if has("J") || has("CF") => &["ntd_j", "ntd"],
            false if has("CC") => &["ntd_cc", "ntd"],
            false if has("T") => &["ntd_t", "ntd"],
            false if text.contains("RK") || has("R") => &["ntd_r", "ntd"],
            _ => return None,
        })
    };
    match parts.first().map(|p| p.1).or_else(|| kind_of(prj, symbol)) {
        Some(FnKind::MotorProtection) => Kind::MotorSwitch,
        Some(FnKind::Fuse | FnKind::Fuse3) => {
            let link = fuse_link(prj, &symbol.tag);
            Kind::Fuse(link.as_deref().and_then(class).or_else(|| parts.iter().find_map(|p| class(&p.0))).unwrap_or(&[]))
        }
        _ => Kind::Breaker,
    }
}

/// The highest protective device of a motor circuit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Limit {
    /// Allowed whatever the project leaves open.
    sure: f32,
    /// Allowed under a condition the project does not state.
    most: f32,
    class_missing: bool,
}

/// The highest device of kind `kind` for one motor of `current` A.
fn motor_limit(tables: &Tables, kind: &Kind, current: f32) -> Option<Limit> {
    let (table, ratings) = (tables.motor_protection.as_ref()?, tables.rules().ratings.as_ref()?);
    let up = |percent: f32, fuse: bool| ratings.at_least(current * percent / 100.0, fuse);
    match kind {
        Kind::MotorSwitch => None,
        Kind::Breaker => {
            let (normal, starting) = table.percent("breaker", current)?;
            let sure = up(normal, false).max(table.breaker_at_least);
            Some(Limit { sure, most: sure.max(current * starting / 100.0), class_missing: false })
        }
        Kind::Fuse([]) => {
            let all: Vec<(f32, f32)> = table.rows.iter().filter(|r| r.key.starts_with("ntd") || r.key.starts_with("td")).filter_map(|r| table.percent(&r.key, current)).collect();
            let (low, high) = (all.iter().map(|x| x.0).reduce(f32::min)?, all.iter().map(|x| x.1).reduce(f32::max)?);
            let sure = up(low, true);
            Some(Limit { sure, most: sure.max(current * high / 100.0), class_missing: true })
        }
        Kind::Fuse(keys) => {
            let (normal, starting) = keys.iter().find_map(|k| table.percent(k, current))?;
            let sure = up(normal, true);
            Some(Limit { sure, most: sure.max(current * starting / 100.0), class_missing: false })
        }
    }
}

/// The highest device `tag` in front of `loads` (NFPA 70, 430.52, 430.53(C) and 430.62(A); NFPA 79,
/// 7.2.10): that of the largest motor and the current of the other loads. `None`: a current is
/// missing, a motor is one the table is not read for (DC), or the device is a motor protection switch.
fn device_limit(prj: &Project, tables: &Tables, symbol: &SymbolInst, loads: &[Load], fed: &BTreeMap<usize, Way>) -> Option<Limit> {
    let currents: Vec<f32> = fed.keys().map(|&i| loads[i].current.as_ref().map(|c| c.0)).collect::<Option<_>>()?;
    if fed.keys().any(|&i| loads[i].kind == Some(FnKind::MotorDc)) {
        return None;
    }
    let total: f32 = currents.iter().sum();
    let each = fed.iter().zip(&currents).filter(|((i, _), _)| loads[**i].motor()).filter_map(|((_, way), current)| {
        let by = way.device.map(|(p, s)| kind(prj, &prj.pages[p].symbols[s])).filter(|k| !matches!(k, Kind::MotorSwitch));
        // Behind a motor protection switch the device in front of it decides.
        let l = motor_limit(tables, &by.unwrap_or_else(|| kind(prj, symbol)), *current)?;
        let others = total - current;
        Some(Limit { sure: l.sure + others, most: l.most + others, ..l })
    });
    each.max_by(|a, b| a.sure.total_cmp(&b.sure))
}

/// The current the wires to `fed` carry at least: 125 % of the largest motor and of the loads
/// that are no motors, 100 % of the other motors (NFPA 70, 430.22 and 430.24; NFPA 79, 12.5.3
/// and 12.5.4); and 125 % of the largest motor alone, which is enough if the others are
/// interlocked with it. `None` without a motor of a known current; loads without one are left out.
fn motor_need(tables: &Tables, loads: &[Load], fed: &BTreeMap<usize, Way>) -> Option<(f32, f32)> {
    let more = tables.motor_conductor.as_ref()?.percent / 100.0;
    let of = |motor: bool| fed.keys().map(|&i| &loads[i]).filter(move |l| l.motor() == motor).filter_map(|l| l.current.as_ref()).map(|c| c.0);
    let largest = of(true).reduce(f32::max)?;
    Some((of(true).sum::<f32>() + largest * (more - 1.0) + of(false).sum::<f32>() * more, largest * more))
}

/// The conductor is protected by a device of `rated` A without the rules for motors.
fn protected(tables: &Tables, c: &Capacity, rated: f32, fuse: bool, sockets: bool) -> bool {
    let Some(r) = tables.rules().ratings.as_ref() else { return false };
    let up = if c.current <= r.next_size_up_to && !sockets { r.at_least(c.current, fuse).min(r.next_size_up_to) } else { 0.0 };
    c.small.is_none_or(|s| rated <= s + 0.01) && rated <= c.current.max(up) + 0.01
}

fn names<'a>(loads: impl Iterator<Item = &'a Load>) -> String {
    let mut tags: Vec<&str> = loads.map(|l| l.tag.as_str()).collect();
    tags.sort_unstable();
    tags.join(", ")
}

/// The wires behind the protective symbol `sym` of page `page`.
#[allow(clippy::too_many_arguments)]
pub(super) fn device(
    prj: &Project,
    nl: &Netlist,
    open: &Netlist,
    tables: &Tables,
    (page, sym): (usize, usize),
    rated: f32,
    turned: &BTreeSet<u64>,
    sections: &mut dyn FnMut(usize) -> Vec<((usize, u64), String)>,
    out: &mut Loading,
) {
    let s = &prj.pages[page].symbols[sym];
    let (loads, fed) = walk(prj, nl, tables, page, sym, turned);
    let nets = protected_nets(prj, nl, page, sym, turned);
    let own = kind(prj, s);
    let (fuse, motor_switch) = (matches!(own, Kind::Fuse(_)), matches!(own, Kind::MotorSwitch));
    let rules = tables.rules();
    // All that the device feeds.
    let mut all: BTreeMap<usize, Way> = BTreeMap::new();
    for n in (0..s.pins.len()).filter_map(|i| nl.pin_net.get(&(s.id, i))).filter(|n| nets.contains(n)) {
        for (i, w) in fed.get(n).into_iter().flatten() {
            all.entry(*i).and_modify(|x| x.overload &= w.overload).or_insert(w.clone());
        }
    }
    let motors = || all.keys().map(|&i| &loads[i]).filter(|l| l.motor());
    let any_motor = motors().next().is_some();
    let sockets = all.keys().filter(|&&i| loads[i].kind == Some(FnKind::SocketOutlet)).count() > 1;
    let limit = if any_motor { device_limit(prj, tables, s, &loads, &all) } else { None };
    // The device may be larger than the wires carry: why it may not, or why that is not known.
    let blind = names(all.keys().map(|&i| &loads[i]).filter(|l| l.current.is_none()));
    let bare = if motor_switch { String::new() } else { names(all.iter().filter(|(i, w)| loads[**i].motor() && !w.overload).map(|(i, _)| &loads[*i])) };
    let dc = names(motors().filter(|l| l.kind == Some(FnKind::MotorDc)));
    // A group of motors behind one device: NFPA 79 has a table by the size of the conductors for it.
    let feeder = all.values().any(|w| w.device.is_some());
    let mut group = tables.group_protection.as_ref().filter(|_| !feeder && motors().count() > 1);
    let larger = any_motor && blind.is_empty() && bare.is_empty() && (motor_switch || limit.is_some_and(|l| rated <= l.sure + 0.01));
    let mut checked: HashSet<usize> = HashSet::new();
    let (mut first, mut thinner) = (None, None);
    for n in nets {
        let here = fed.get(&n);
        let needs = here.and_then(|f| motor_need(tables, &loads, f));
        let need = needs.map(|n| n.0);
        // It carries what it feeds, and the device may be in front of it.
        let fits = |c: &Capacity| need.is_none_or(|n| c.current + 0.01 >= n) && (protected(tables, c, rated, fuse, sockets) || (larger && need.is_some()));
        for (_, wid) in &nl.nets[n].wires {
            let Some(&on) = open.wire_net.get(wid) else { continue };
            if !checked.insert(on) {
                continue;
            }
            for (wire, cs) in sections(on) {
                first.get_or_insert(wire);
                if cs.trim().is_empty() {
                    out.not_verified(IssueText::new(tr_const!("{}: not verified, cross-section of wires behind it missing"), &[&s.tag]), wire);
                    continue;
                }
                let capacity = match Size::parse(&cs) {
                    Some(size) => tables.capacity(prj, size),
                    None => Err(crate::conductors::Gap::Value),
                };
                let c = match capacity {
                    Ok(c) => c,
                    Err(gap @ (crate::conductors::Gap::Insulation | crate::conductors::Gap::Terminals)) => {
                        out.undecided(gap, &s.tag, wire);
                        continue;
                    }
                    Err(gap) => {
                        out.not_verified(IssueText::new(tr_const!("{}: not verified, cross-section {} behind it: {}"), &[&s.tag, &cs, &gap.title()]), wire);
                        continue;
                    }
                };
                group = group.filter(|g| g.rows.iter().any(|r| r.key == c.basis.size && r.values[0].is_some_and(|most| rated <= most)));
                let fed_here = || here.into_iter().flat_map(|f| f.keys()).map(|&i| &loads[i]);
                // Power conductors below 14 AWG have a highest load of their own.
                let power = fed_here().any(|l| l.kind.is_some_and(|k| crate::loads::MAINS_LOADS.contains(&k)));
                let row = tables.small_power.as_ref().filter(|_| power).and_then(|t| Some((t, &t.rows.iter().find(|r| r.key == c.basis.size)?.values)));
                let mut above: Option<IssueText> = None;
                if let Some((table, &[Some(other), Some(slow), Some(slower)])) = row.map(|(t, v)| (t, &v[..])) {
                    let motor = fed_here().any(Load::motor);
                    let most = if motor { slow } else { other };
                    let total: Option<f32> = fed_here().map(|l| l.current.as_ref().map(|c| c.0)).sum();
                    match total {
                        Some(i) if i > most + 0.01 => {
                            above = Some(IssueText::new(
                                tr_const!("Cross-section {} may feed {} A at most, {} behind {} takes {} A ({}, {})"),
                                &[&cs, &amps(most), &names(fed_here()), &s.tag, &amps(i), &tables.title(), &table.table],
                            ));
                        }
                        Some(i) if motor && i > slower + 0.01 => {
                            let text = tr_const!("{}: not verified, {} on {} needs an overload relay of class 10 ({}, {})");
                            out.not_verified(IssueText::new(text, &[&s.tag, &names(fed_here()), &cs, &tables.title(), &table.table]), wire);
                        }
                        None if rated > most + 0.01 => out.not_verified(IssueText::new(tr_const!("{}: not verified, current of {} missing"), &[&s.tag, &names(fed_here().filter(|l| l.current.is_none()))]), wire),
                        _ => {}
                    }
                }
                let enough = need.is_none_or(|x| c.current + 0.01 >= x);
                let covered = protected(tables, &c, rated, fuse, sockets);
                // A setting the project lacks decides.
                let undecided = if above.is_none() && !fits(&c) { tables.undecided(prj, c.basis.size, fits) } else { None };
                if let Some(gap) = undecided {
                    out.undecided(gap, &s.tag, wire);
                    out.sizes.extend(tables.smallest(prj, |_, x| fits(x)).map(|size| (wire, size)));
                    continue;
                }
                if !covered {
                    thinner.get_or_insert(wire);
                }
                if above.is_none() && enough && (covered || (larger && need.is_some())) {
                    continue;
                }
                if above.is_none() && !enough && needs.is_some_and(|n| c.current + 0.01 >= n.1) {
                    let text = tr_const!("{}: not verified, cross-section {} carries {} A: {} need {} A if they run together ({})");
                    out.not_verified(IssueText::new(text, &[&s.tag, &cs, &amps(c.current), &names(fed_here()), &amps(need.unwrap_or(0.0)), &c.basis.text()]), wire);
                    out.sizes.extend(tables.smallest(prj, |_, x| fits(x)).map(|size| (wire, size)));
                    continue;
                }
                if above.is_none() && !enough && fed_here().any(|l| l.open_windings) {
                    out.not_verified(IssueText::new(tr_const!("{}: not verified, conductors of the wye-delta connection of {}"), &[&s.tag, &names(fed_here().filter(|l| l.open_windings))]), wire);
                    continue;
                }
                if above.is_none() && enough {
                    // Only the device is too large for the wire.
                    let open_point = if need.is_some() && !blind.is_empty() {
                        Some(IssueText::new(tr_const!("{}: not verified, current of {} missing"), &[&s.tag, &blind]))
                    } else if need.is_some() && !bare.is_empty() {
                        Some(IssueText::new(tr_const!("{}: not verified, no overload protection found between it and {}"), &[&s.tag, &bare]))
                    } else if need.is_some() && !dc.is_empty() {
                        Some(IssueText::new(tr_const!("{}: not verified, the rules for the DC motor {} are not checked"), &[&s.tag, &dc]))
                    } else if need.is_some() && limit.is_some() {
                        // The device is above the limit of the motor circuit: said once, below.
                        continue;
                    } else if fed_here().any(|l| l.motor()) {
                        Some(IssueText::new(tr_const!("{}: not verified, current of {} missing"), &[&s.tag, &blind]))
                    } else if fed_here().any(Load::drive) {
                        Some(IssueText::new(tr_const!("{}: not verified, the rules for the drive {} are not checked"), &[&s.tag, &names(fed_here().filter(|l| l.drive()))]))
                    } else if protected_ahead(prj, &open.nets[on], &s.tag, turned, wire, c.current) {
                        Some(IssueText::new(tr_const!("{}: not verified, wires {} to a smaller protective device: the rules for taps are not checked"), &[&s.tag, &cs]))
                    } else {
                        None
                    };
                    if let Some(text) = open_point {
                        out.not_verified(text, wire);
                        continue;
                    }
                }
                let mut basis = c.basis.text();
                if let Some((l, (_, from))) = fed_here().filter(|l| l.motor()).find_map(|l| l.current.as_ref().map(|c| (l, c))) {
                    basis.push_str("; ");
                    basis.push_str(&tr_fmt!("current of {}: {}", l.tag, from));
                }
                let text = if let Some(text) = above {
                    text
                } else if !enough {
                    let m = tables.motor_conductor.as_ref().map(|m| if fed_here().count() > 1 { &m.several } else { &m.table });
                    IssueText::new(
                        tr_const!("Cross-section {} carries {} A, {} behind {} needs {} A ({} {}; {})"),
                        &[&cs, &amps(c.current), &names(fed_here()), &s.tag, &amps(need.unwrap_or(0.0)), &tables.standard, &m.map_or("", |m| m), &basis],
                    )
                } else if let Some(small) = c.small.filter(|x| rated > *x + 0.01) {
                    let (title, table) = match &tables.small_power {
                        // NFPA 79 has rows of its own for 16 and 18 AWG, with the same values.
                        Some(t) if t.rows.iter().any(|r| r.key == c.basis.size) => (tables.title(), t.table.as_str()),
                        _ => (rules.title(), rules.small_conductors.as_ref().map_or("", |t| &t.table)),
                    };
                    IssueText::new(tr_const!("Cross-section {} may be protected with {} A at most, {} has {} A ({} {})"), &[&cs, &amps(small), &s.tag, &amps(rated), &title, &table])
                } else {
                    IssueText::new(tr_const!("Cross-section {} carries {} A, less than the {} A of {} ({})"), &[&cs, &amps(c.current), &amps(rated), &s.tag, &basis])
                };
                let same = out.thin.iter_mut().find(|o| o.device == s.tag && o.cross_section == cs && o.text.as_ref() == Some(&text));
                if let Some(o) = same {
                    o.wires.push(wire);
                    continue;
                }
                let size = tables.smallest(prj, |_, x| fits(x));
                out.thin.push(Overload { device: s.tag.clone(), rated, cross_section: cs, ampacity: c.current, target: wire, wires: vec![wire], size, basis, text: Some(text) });
            }
        }
    }
    // 125 % of a motor whose current is not known is not checked, whatever the wires carry.
    let unknown = names(motors().filter(|l| l.current.is_none()));
    if let Some(wire) = first.filter(|_| !unknown.is_empty()) {
        out.not_verified(IssueText::new(tr_const!("{}: not verified, current of {} missing"), &[&s.tag, &unknown]), wire);
    }
    // The device itself, once: that of a feeder may follow the capacity of its conductors (430.62(B)).
    let (Some(l), Some(wire), Some(table)) = (limit, if feeder { thinner } else { first }, tables.motor_protection.as_ref()) else { return };
    if rated <= l.sure + 0.01 {
        return;
    }
    let of = names(motors());
    if let Some(g) = group.filter(|_| rated > l.sure + 0.01) {
        out.not_verified(IssueText::new(tr_const!("{}: not verified, {} A for the motor group {}: the conditions of {}, {} are not checked"), &[&s.tag, &amps(rated), &of, &tables.title(), &crate::conductors::table_name(&g.table)]), wire);
    } else if rated > l.most + 0.01 {
        let text = IssueText::new(tr_const!("{}: {} A is above the {} A allowed for {} ({}, {})"), &[&s.tag, &amps(rated), &amps(l.most), &of, &tables.title(), &crate::conductors::table_name(&table.table)]);
        out.devices.push((text, wire));
    } else if l.class_missing {
        out.not_verified(IssueText::new(tr_const!("{}: not verified, {} A for {}: the fuse class is missing, {} A are allowed for every class ({}, {})"), &[&s.tag, &amps(rated), &of, &amps(l.sure), &tables.title(), &crate::conductors::table_name(&table.table)]), wire);
    } else {
        out.not_verified(
            IssueText::new(tr_const!("{}: not verified, {} A for {}: above {} A only if the motor does not start otherwise ({}, {})"), &[&s.tag, &amps(rated), &of, &amps(l.sure), &tables.title(), &table.starting_table]),
            wire,
        );
    }
}

/// A current as text: 17.5, 20.
pub(super) fn amps(v: f32) -> String {
    format!("{}", (v * 10.0).round() / 10.0)
}
