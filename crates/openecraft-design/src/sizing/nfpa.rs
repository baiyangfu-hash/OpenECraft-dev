//! The wires behind a protective device after NFPA 79 and NFPA 70. A wire has to carry the
//! rating of the device (or a rating one standard size below it), and small conductors have a
//! highest device of their own. In a motor circuit the device only protects against short
//! circuit and may be larger, up to a percentage of the motor current, where an overload relay
//! or a motor protection switch protects the motor and every current is known; the wires then
//! carry 125 % of the largest motor and the other loads. What these rules need and the project
//! does not say is not verified, and so is what is not covered here: taps to a smaller device,
//! drives, transformers, conductors inside a wye-delta connection.

use super::*;
use openecraft_i18n::tr;
use crate::conductors::{horsepower, Capacity, MotorProtection, Size, Tables};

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

    /// The rules for a drive or a transformer are not checked yet.
    fn unchecked(&self) -> Option<IssueText> {
        unchecked(&self.tag, self.kind)
    }
}

/// What is not checked yet about a device of the kind: the conductors of a drive, the protection of
/// a transformer.
pub(super) fn unchecked(tag: &str, kind: Option<FnKind>) -> Option<IssueText> {
    match kind? {
        FnKind::FrequencyConverter | FnKind::SoftStarter => Some(IssueText::new(tr_const!("{}: not verified, conductors of drives are not checked yet (NFPA 70, 430.122)"), &[&tag])),
        FnKind::Transformer => Some(IssueText::new(tr_const!("{}: not verified, the primary and secondary protection of transformers is not checked yet (NFPA 70, 450.5)"), &[&tag])),
        _ => None,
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

/// Whether the motors behind the protective device `tag` run together, as the project states it: at
/// the device, else for the whole project (`true`: at the device).
fn together(prj: &Project, tag: &str) -> Option<(bool, bool)> {
    use crate::properties::{get, Object};
    let stated = |object: Object, key: &str| match get(prj, &object, key).as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };
    let device = stated(Object::Device(tag.into()), "device.motors_together").map(|v| (v, true));
    device.or_else(|| stated(Object::Project, "project.motors_together").map(|v| (v, false)))
}

/// How a circuit breaker trips, as its part states it (`Trip type`).
#[derive(Clone, Copy, PartialEq)]
enum Trip {
    Inverse,
    Instantaneous,
    Unknown,
}

/// The kind of a protective device in the table of motor circuits.
enum Kind {
    Breaker(Trip),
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
        _ => {
            let stated = parts.iter().find_map(|p| p.0.tech_value("Trip type")).unwrap_or_default().to_ascii_lowercase();
            Kind::Breaker(match () {
                _ if stated.contains("inverse") || stated.contains("thermal") => Trip::Inverse,
                _ if stated.contains("instantaneous") || stated.contains("magnetic") => Trip::Instantaneous,
                _ => Trip::Unknown,
            })
        }
    }
}

/// The highest protective device of a motor circuit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Limit {
    /// Allowed whatever the project leaves open.
    sure: f32,
    /// Allowed for the largest motor alone, if the other loads never run with it.
    alone: f32,
    /// Allowed under a condition the project does not state.
    most: f32,
    doubt: Doubt,
    /// Allowed for an instantaneous trip breaker in a listed combination controller: for every
    /// motor, and for the designs that allow more.
    instantaneous: Option<(f32, f32)>,
}

/// What a device above [`Limit::sure`] depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Doubt {
    /// The motor does not start with less.
    Start,
    /// The class of the fuses.
    Class,
}

/// The highest device of kind `kind` for one motor of `current` A.
fn motor_limit(tables: &Tables, kind: &Kind, current: f32) -> Option<Limit> {
    let (table, ratings) = (tables.motor_protection.as_ref()?, tables.rules().ratings.as_ref()?);
    let up = |percent: f32, fuse: bool| ratings.at_least(current * percent / 100.0, fuse);
    match kind {
        Kind::MotorSwitch => None,
        Kind::Breaker(trip) => {
            let (normal, starting) = table.percent("breaker", current)?;
            let sure = up(normal, false).max(table.breaker_at_least);
            // NFPA 79 leaves the designs with more to NFPA 70.
            let more = || tables.rules().motor_protection.as_ref().and_then(MotorProtection::instantaneous).map(|x| x.1);
            let instantaneous = table.instantaneous().filter(|_| *trip != Trip::Inverse).map(|(all, some)| (current * all / 100.0, current * more().unwrap_or(some) / 100.0));
            let limit = Limit { sure, alone: sure, most: sure.max(current * starting / 100.0), doubt: Doubt::Start, instantaneous };
            // Such a breaker is never allowed without the combination controller.
            Some(if *trip == Trip::Instantaneous { Limit { sure: 0.0, alone: 0.0, most: 0.0, ..limit } } else { limit })
        }
        Kind::Fuse([]) => {
            let all: Vec<(f32, f32)> = table.rows.iter().filter(|r| r.key.starts_with("ntd") || r.key.starts_with("td")).filter_map(|r| table.percent(&r.key, current)).collect();
            let (low, high) = (all.iter().map(|x| x.0).reduce(f32::min)?, all.iter().map(|x| x.1).reduce(f32::max)?);
            let sure = up(low, true);
            Some(Limit { sure, alone: sure, most: sure.max(current * high / 100.0), doubt: Doubt::Class, instantaneous: None })
        }
        Kind::Fuse(keys) => {
            let (normal, starting) = keys.iter().find_map(|k| table.percent(k, current))?;
            let sure = up(normal, true);
            Some(Limit { sure, alone: sure, most: sure.max(current * starting / 100.0), doubt: Doubt::Start, instantaneous: None })
        }
    }
}

/// The highest device `tag` in front of `loads` (NFPA 70, 430.52, 430.53(C) and 430.62(A); NFPA 79,
/// 7.2.10): that of the largest motor and the current of the other loads. `None`: a current is
/// missing, a motor is one the table is not read for (DC), or the device is a motor protection switch.
fn device_limit(prj: &Project, tables: &Tables, symbol: &SymbolInst, together: Option<bool>, loads: &[Load], fed: &BTreeMap<usize, Way>) -> Option<Limit> {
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
        // Interlocked: the largest motor alone. Not stated: both limits.
        let (others, alone) = match together {
            Some(true) => (others, l.sure + others),
            Some(false) => (0.0, l.sure),
            None => (others, l.sure),
        };
        Some(Limit { sure: l.sure + others, alone, most: l.most + others, instantaneous: l.instantaneous.map(|(a, b)| (a + others, b + others)), ..l })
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

/// A protective device with what it feeds and the reasons that decide about its rating.
struct Circuit<'a> {
    tables: &'a Tables,
    tag: &'a str,
    rated: f32,
    loads: Vec<Load>,
    /// All loads of the device.
    all: BTreeMap<usize, Way>,
    fuse: bool,
    /// Several socket outlets: the next standard rating is not allowed.
    sockets: bool,
    /// Other protective devices follow.
    feeder: bool,
    limit: Option<Limit>,
    /// Several motors: they run together or not, and it is stated at the device, not for the project.
    together: Option<(bool, bool)>,
    /// Loads without a current, motors without overload protection, DC motors.
    blind: String,
    bare: String,
    dc: String,
    /// The device may be larger than the wires carry: a motor circuit with all it needs.
    larger: bool,
}

/// The loads of a net.
type Here<'a> = Option<&'a BTreeMap<usize, Way>>;

impl<'a> Circuit<'a> {
    fn new(prj: &'a Project, tables: &'a Tables, s: &'a SymbolInst, rated: f32, loads: Vec<Load>, all: BTreeMap<usize, Way>) -> Circuit<'a> {
        let own = kind(prj, s);
        let motor_switch = matches!(own, Kind::MotorSwitch);
        let some = |f: &dyn Fn(&Load, &Way) -> bool| names(all.iter().filter(|(i, w)| f(&loads[**i], w)).map(|(i, _)| &loads[*i]));
        let blind = some(&|l, _| l.current.is_none());
        let bare = some(&|l, w| l.motor() && !w.overload && !motor_switch);
        let dc = some(&|l, _| l.kind == Some(FnKind::MotorDc));
        let motors = all.keys().any(|&i| loads[i].motor());
        let several = all.keys().filter(|&&i| loads[i].motor()).count() > 1;
        let together = if several { together(prj, &s.tag) } else { None };
        // One motor with other loads: nothing is interlocked.
        let runs = if several { together.map(|t| t.0) } else { Some(true) };
        let limit = if motors { device_limit(prj, tables, s, runs, &loads, &all) } else { None };
        Circuit {
            tables,
            tag: &s.tag,
            rated,
            fuse: matches!(own, Kind::Fuse(_)),
            sockets: all.keys().filter(|&&i| loads[i].kind == Some(FnKind::SocketOutlet)).count() > 1,
            feeder: all.values().any(|w| w.device.is_some()),
            larger: motors && blind.is_empty() && bare.is_empty() && (motor_switch || limit.is_some_and(|l| rated <= l.sure + 0.01)),
            limit,
            together,
            blind,
            bare,
            dc,
            loads,
            all,
        }
    }

    fn motors(&self) -> impl Iterator<Item = &Load> {
        self.all.keys().map(|&i| &self.loads[i]).filter(|l| l.motor())
    }

    fn fed(&self, here: Here<'a>) -> impl Iterator<Item = &Load> {
        here.into_iter().flat_map(|f| f.keys()).map(|&i| &self.loads[i])
    }

    fn covered(&self, c: &Capacity) -> bool {
        protected(self.tables, c, self.rated, self.fuse, self.sockets)
    }

    /// A conductor carries what it feeds (`need`, of motors), and the device may be in front of it.
    fn fits(&self, c: &Capacity, need: Option<f32>) -> bool {
        need.is_none_or(|n| c.current + 0.01 >= n) && (self.covered(c) || (self.larger && need.is_some()))
    }

    /// Power conductors below 14 AWG have a highest load of their own: above it (`Err`), or what
    /// is not known about it.
    fn small_power(&self, here: Here<'a>, size: Size, cs: &str) -> Result<Option<IssueText>, IssueText> {
        let power = self.fed(here).any(|l| l.kind.is_some_and(|k| crate::loads::MAINS_LOADS.contains(&k)));
        let Some(table) = self.tables.small_power.as_ref().filter(|_| power) else { return Ok(None) };
        let Some(&[Some(other), Some(class_10), Some(class_20)]) = table.rows.iter().find(|r| r.key == size).map(|r| &r.values[..]) else { return Ok(None) };
        let motor = self.fed(here).any(Load::motor);
        let most = if motor { class_10 } else { other };
        let total: Option<f32> = self.fed(here).map(|l| l.current.as_ref().map(|c| c.0)).sum();
        let source = self.tables.title();
        match total {
            Some(i) if i > most + 0.01 => Err(IssueText::new(
                tr_const!("Cross-section {} may feed {} A at most, {} behind {} takes {} A ({}, {})"),
                &[&cs, &amps(most), &names(self.fed(here)), &self.tag, &amps(i), &source, &table.table],
            )),
            Some(i) if motor && i > class_20 + 0.01 => {
                Ok(Some(IssueText::new(tr_const!("{}: not verified, {} on {} needs an overload relay of class 10 ({}, {})"), &[&self.tag, &names(self.fed(here)), &cs, &source, &table.table])))
            }
            None if self.rated > most + 0.01 => {
                Ok(Some(IssueText::new(tr_const!("{}: not verified, current of {} missing"), &[&self.tag, &names(self.fed(here).filter(|l| l.current.is_none()))])))
            }
            _ => Ok(None),
        }
    }

    /// Why it is not known whether the device may be larger than a wire carries (`motors`: the
    /// wire feeds motors of a known current).
    fn open_point(&self, here: Here<'a>, motors: bool) -> Option<IssueText> {
        let blind = || IssueText::new(tr_const!("{}: not verified, current of {} missing"), &[&self.tag, &self.blind]);
        if motors {
            return match () {
                _ if !self.blind.is_empty() => Some(blind()),
                _ if !self.bare.is_empty() => Some(IssueText::new(tr_const!("{}: not verified, no overload protection found between it and {}"), &[&self.tag, &self.bare])),
                _ if !self.dc.is_empty() => Some(IssueText::new(tr_const!("{}: not verified, the rules for the DC motor {} are not checked"), &[&self.tag, &self.dc])),
                _ => None,
            };
        }
        if self.fed(here).any(Load::motor) {
            return Some(blind());
        }
        self.fed(here).find_map(Load::unchecked)
    }

    /// The statement about the motors a result rests on, as a further part of its basis.
    fn statement(&self) -> String {
        match self.together {
            Some((true, true)) => tr_fmt!("; the motors run together, stated at {}", self.tag),
            Some((false, true)) => tr_fmt!("; the motors do not all run together, stated at {}", self.tag),
            Some((true, false)) => tr("; the motors run together, stated for the project").into(),
            Some((false, false)) => tr("; the motors do not all run together, stated for the project").into(),
            None => String::new(),
        }
    }

    /// What is wrong with a wire of the size `cs`, and what its capacity rests on.
    fn finding(&self, here: Here<'a>, c: &Capacity, cs: &str, need: Option<f32>) -> (IssueText, String) {
        let mut basis = c.basis.text();
        if let Some((l, (_, from))) = self.fed(here).filter(|l| l.motor()).find_map(|l| l.current.as_ref().map(|c| (l, c))) {
            basis.push_str("; ");
            basis.push_str(&tr_fmt!("current of {}: {}", l.tag, from));
        }
        basis.push_str(&self.statement());
        let text = if let Some(need) = need.filter(|n| c.current + 0.01 < *n) {
            let rule = self.tables.motor_conductor.as_ref().map_or("", |m| if self.fed(here).count() > 1 { &m.several } else { &m.table });
            IssueText::new(
                tr_const!("Cross-section {} carries {} A, {} behind {} needs {} A ({} {}; {})"),
                &[&cs, &amps(c.current), &names(self.fed(here)), &self.tag, &amps(need), &self.tables.standard, &rule, &basis],
            )
        } else if let Some(small) = c.small.filter(|x| self.rated > *x + 0.01) {
            let rules = self.tables.rules();
            let (title, table) = match &self.tables.small_power {
                // NFPA 79 has rows of its own for 16 and 18 AWG, with the same values.
                Some(t) if t.rows.iter().any(|r| r.key == c.basis.size) => (self.tables.title(), t.table.as_str()),
                _ => (rules.title(), rules.small_conductors.as_ref().map_or("", |t| &t.table)),
            };
            IssueText::new(tr_const!("Cross-section {} may be protected with {} A at most, {} has {} A ({} {})"), &[&cs, &amps(small), &self.tag, &amps(self.rated), &title, &table])
        } else {
            IssueText::new(tr_const!("Cross-section {} carries {} A, less than the {} A of {} ({})"), &[&cs, &amps(c.current), &amps(self.rated), &self.tag, &basis])
        };
        (text, basis)
    }

    /// The device itself against its motors: too large (`Err`), or what is not known about it.
    /// `group`: NFPA 79 allows it for a motor group by the size of the conductors.
    fn too_large(&self, group: Option<&crate::conductors::GroupProtection>) -> Result<Option<IssueText>, IssueText> {
        let (Some(l), Some(table)) = (self.limit, self.tables.motor_protection.as_ref()) else { return Ok(None) };
        if self.rated <= l.alone + 0.01 {
            return Ok(None);
        }
        // The duty is not in the project, and the columns differ by it.
        let name = |table: &str| {
            let name = crate::conductors::table_name(table);
            let name = self.tables.duty().map_or_else(|| name.clone(), |duty| tr_fmt!("{}, starting duty {} assumed", name, duty));
            name + &self.statement()
        };
        let (of, source, rated) = (names(self.motors()), self.tables.title(), amps(self.rated));
        if self.rated <= l.sure + 0.01 {
            let text = tr_const!("{}: not verified, {} A for {}: {} A are allowed if they are interlocked, {} A if they run together ({}, {})");
            Ok(Some(IssueText::new(text, &[&self.tag, &rated, &of, &amps(l.alone), &amps(l.sure), &source, &name(&table.table)])))
        } else if let Some(g) = group {
            let text = tr_const!("{}: not verified, {} A for the motor group {}: the conditions of {}, {} are not checked");
            Ok(Some(IssueText::new(text, &[&self.tag, &rated, &of, &source, &crate::conductors::table_name(&g.table)])))
        } else if self.rated > l.most.max(l.instantaneous.map_or(0.0, |i| i.1)) + 0.01 {
            let most = l.most.max(l.instantaneous.map_or(0.0, |i| i.1));
            Err(IssueText::new(tr_const!("{}: {} A is above the {} A allowed for {} ({}, {})"), &[&self.tag, &rated, &amps(most), &of, &source, &name(&table.table)]))
        } else if let Some((all, some)) = l.instantaneous.filter(|_| self.rated > l.most + 0.01) {
            let text = if self.rated > all + 0.01 {
                tr_const!("{}: not verified, {} A for {}: only allowed as an instantaneous trip breaker in a listed combination controller, up to {} A for some motor designs ({}, {})")
            } else {
                tr_const!("{}: not verified, {} A for {}: only allowed as an instantaneous trip breaker in a listed combination controller, up to {} A ({}, {})")
            };
            let up_to = if self.rated > all + 0.01 { some } else { all };
            Ok(Some(IssueText::new(text, &[&self.tag, &rated, &of, &amps(up_to), &source, &name(&table.table)])))
        } else if l.doubt == Doubt::Class {
            let text = tr_const!("{}: not verified, {} A for {}: the fuse class is missing, {} A are allowed for every class ({}, {})");
            Ok(Some(IssueText::new(text, &[&self.tag, &rated, &of, &amps(l.sure), &source, &name(&table.table)])))
        } else {
            let text = tr_const!("{}: not verified, {} A for {}: above {} A only if the motor does not start otherwise ({}, {})");
            Ok(Some(IssueText::new(text, &[&self.tag, &rated, &of, &amps(l.sure), &source, &(table.starting_table.clone() + &self.statement())])))
        }
    }
}

/// The capacity of a wire of the size `cs`; what is missing is told.
fn capacity_of(prj: &Project, tables: &Tables, tag: &str, cs: &str, wire: (usize, u64), out: &mut Loading) -> Option<Capacity> {
    if cs.trim().is_empty() {
        out.not_verified(IssueText::new(tr_const!("{}: not verified, cross-section of wires behind it missing"), &[&tag]), wire);
        return None;
    }
    match Size::parse(cs).ok_or(Gap::Value).and_then(|size| tables.capacity(prj, size)) {
        Ok(c) => return Some(c),
        Err(gap @ (Gap::Insulation | Gap::Terminals)) => out.undecided(gap, tag, wire),
        Err(gap) => out.not_verified(IssueText::new(tr_const!("{}: not verified, cross-section {} behind it: {}"), &[&tag, &cs, &gap.title()]), wire),
    }
    None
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
    let mut all: BTreeMap<usize, Way> = BTreeMap::new();
    for n in (0..s.pins.len()).filter_map(|i| nl.pin_net.get(&(s.id, i))).filter(|n| nets.contains(n)) {
        for (i, w) in fed.get(n).into_iter().flatten() {
            all.entry(*i).and_modify(|x| x.overload &= w.overload).or_insert(w.clone());
        }
    }
    let circuit = Circuit::new(prj, tables, s, rated, loads, all);
    let mut group = tables.group_protection.as_ref().filter(|_| !circuit.feeder && circuit.motors().count() > 1);
    let mut checked: HashSet<usize> = HashSet::new();
    let (mut first, mut thinner) = (None, None);
    for n in nets {
        let here = fed.get(&n);
        let needs = here.and_then(|f| motor_need(tables, &circuit.loads, f));
        // Two motors that do not run together, and nothing else: the larger one decides.
        let pair = circuit.together.is_some_and(|t| !t.0) && circuit.fed(here).count() == 2 && circuit.fed(here).all(Load::motor);
        let needs = needs.map(|n| if pair { (n.1, n.1) } else { n });
        let need = needs.map(|n| n.0);
        let ons: Vec<usize> = nl.nets[n].wires.iter().filter_map(|w| open.wire_net.get(&w.1).copied()).filter(|on| checked.insert(*on)).collect();
        for (on, (wire, cs)) in ons.into_iter().flat_map(|on| sections(on).into_iter().map(move |w| (on, w))) {
            first.get_or_insert(wire);
            let Some(c) = capacity_of(prj, tables, &s.tag, &cs, wire, out) else { continue };
            group = group.filter(|g| g.rows.iter().any(|r| r.key == c.basis.size && r.values[0].is_some_and(|most| rated <= most)));
            let small = circuit.small_power(here, c.basis.size, &cs);
            let fits = circuit.fits(&c, need);
            let size = || tables.smallest(prj, |_, x| circuit.fits(x, need));
            let (text, basis) = match small {
                Err(text) => (text, c.basis.text()),
                Ok(small) => {
                    if let Some(text) = small {
                        out.not_verified(text, wire);
                    }
                    if fits {
                        if !circuit.covered(&c) {
                            thinner.get_or_insert(wire);
                        }
                        continue;
                    }
                    // A setting the project lacks decides.
                    if let Some(gap) = tables.undecided(prj, c.basis.size, |c| circuit.fits(c, need)) {
                        out.undecided(gap, &s.tag, wire);
                        out.sizes.extend(size().map(|size| (wire, size)));
                        continue;
                    }
                    if !circuit.covered(&c) {
                        thinner.get_or_insert(wire);
                    }
                    let stated = circuit.together.map(|t| t.0);
                    if let Some((need, alone)) = needs.filter(|n| c.current + 0.01 < n.0) {
                        let open_windings = names(circuit.fed(here).filter(|l| l.open_windings));
                        if c.current + 0.01 >= alone && stated != Some(true) && circuit.fed(here).filter(|l| l.motor()).count() > 1 {
                            let text = tr_const!("{}: not verified, cross-section {} carries {} A: {} need {} A if they run together ({})");
                            out.not_verified(IssueText::new(text, &[&s.tag, &cs, &amps(c.current), &names(circuit.fed(here)), &amps(need), &c.basis.text()]), wire);
                            out.sizes.extend(size().map(|size| (wire, size)));
                            continue;
                        }
                        if !open_windings.is_empty() {
                            out.not_verified(IssueText::new(tr_const!("{}: not verified, conductors of the wye-delta connection of {}"), &[&s.tag, &open_windings]), wire);
                            continue;
                        }
                    } else {
                        // Only the device is too large for the wire.
                        let tap = || {
                            (need.is_none() && protected_ahead(prj, &open.nets[on], &s.tag, turned, wire, c.current))
                                .then(|| IssueText::new(tr_const!("{}: not verified, wires {} to a smaller protective device: the rules for taps are not checked"), &[&s.tag, &cs]))
                        };
                        if let Some(text) = circuit.open_point(here, need.is_some()).or_else(tap) {
                            out.not_verified(text, wire);
                            continue;
                        }
                        // Above the limit of the motor circuit: said once, below.
                        if need.is_some() && circuit.limit.is_some() {
                            continue;
                        }
                    }
                    circuit.finding(here, &c, &cs, need)
                }
            };
            match out.thin.iter_mut().find(|o| o.device == s.tag && o.cross_section == cs && o.text.as_ref() == Some(&text)) {
                Some(o) => o.wires.push(wire),
                None => out.thin.push(Overload { device: s.tag.clone(), rated, cross_section: cs, ampacity: c.current, target: wire, wires: vec![wire], size: size(), basis, text: Some(text) }),
            }
        }
    }
    // 125 % of a motor whose current is not known is not checked, whatever the wires carry.
    let unknown = names(circuit.motors().filter(|l| l.current.is_none()));
    if let Some(wire) = first.filter(|_| !unknown.is_empty()) {
        out.not_verified(IssueText::new(tr_const!("{}: not verified, current of {} missing"), &[&s.tag, &unknown]), wire);
    }
    // The device itself, once: that of a feeder may follow the capacity of its conductors (430.62(B)).
    let Some(wire) = (if circuit.feeder { thinner } else { first }) else { return };
    match circuit.too_large(group) {
        Err(text) => out.devices.push((text, wire)),
        Ok(Some(text)) => out.not_verified(text, wire),
        Ok(None) => {}
    }
}

/// A current as text: 17.5, 20.
pub(super) fn amps(v: f32) -> String {
    format!("{}", (v * 10.0).round() / 10.0)
}
