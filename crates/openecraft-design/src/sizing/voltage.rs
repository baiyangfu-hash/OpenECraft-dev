//! The voltage a load is at: what lies between its own connection points, each traced back to its source, together
//! with the voltage its data state.

use super::*;
use crate::model::potentials::PotentialKind;

/// Traced and stated voltage agree where they differ by no more.
const AGREE: f32 = 1.1;

/// Where a net gets its voltage from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Feeder<'a> {
    Phase(&'a str),
    Neutral(&'a str),
    Plus(&'a str),
    Minus(&'a str),
    /// The plus and the minus of a power supply no potential is drawn at.
    Output(&'a str),
    OutputMinus(&'a str),
    /// An end of the secondary of a transformer, a conductor from a converter or a soft starter to its motor.
    End(&'a str, usize),
}

/// What feeds each net, over terminals, contacts, protective and pass-through devices up to the next source.
pub(super) struct Sources<'a> {
    prj: &'a Project,
    nl: &'a Netlist,
    all: Vec<Feeder<'a>>,
    /// Of each net the positions in `all`; several behind a changeover contact or a reversing contactor.
    of: HashMap<usize, Vec<usize>>,
    /// The phases with a potential in the project.
    phases: usize,
}

/// What the drawing tells of the voltage at a load.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Traced {
    Volts(f32),
    /// The phases state this voltage, which does not fit the supply of the project.
    Against(f32),
    /// Not both sides, or potentials without a voltage.
    Unknown,
}

/// The voltage between two sources that belong together.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Between {
    Volts(f32),
    /// [`Traced::Against`].
    Against(f32),
}

/// What the voltage stated at a phase is.
enum Meant {
    /// Between two phases.
    Line,
    ToNeutral,
    /// Neither, by the supply of the project.
    Against,
}

/// What the data of a load state of its voltage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stated {
    One(f32),
    /// A range or several voltages: the lowest and the highest.
    Within(f32, f32),
}

impl Stated {
    /// `230 V AC`, `10 - 30 V DC`, `100-240 V`, `3 x 230/400 V`.
    pub fn parse(text: &str) -> Option<Stated> {
        let mut text = text.trim();
        for phases in ["3 x ", "3x", "3~", "3 AC ", "1 x "] {
            text = text.strip_prefix(phases).unwrap_or(text).trim_start();
        }
        let volts = text.find('V')?;
        let numbers: Vec<f32> = text[..volts].split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).flat_map(|t| t.split("...")).filter_map(|t| t.trim_matches(['.', ',']).replace(',', ".").parse().ok()).filter(|u| *u > 0.0).collect();
        match numbers[..] {
            [] => None,
            [one] => Some(Stated::One(one)),
            _ => Some(Stated::Within(numbers.iter().copied().fold(f32::MAX, f32::min), numbers.iter().copied().fold(0.0, f32::max))),
        }
    }

    fn highest(self) -> f32 {
        match self {
            Stated::One(u) | Stated::Within(_, u) => u,
        }
    }
}

/// The voltage a load is calculated with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Volts {
    /// The one its power is divided by, and what the current is multiplied with after that.
    divide: f32,
    factor: f32,
    /// The one its voltage drop is a part of.
    pub at: f32,
}

impl Volts {
    /// The current of a power, A.
    pub fn current(&self, by: impl Fn(f32) -> Option<f32>) -> Option<f32> {
        by(self.divide).map(|i| i * self.factor)
    }
}

/// Traced and stated voltage together. A resistor (`resistor`) takes its power at the stated voltage, less at a lower
/// one; everything else the same power, more current at a lower one.
fn settle(traced: Traced, stated: Option<Stated>, resistor: bool) -> Result<Volts, Open> {
    let same = |u: f32| Volts { divide: u, factor: 1.0, at: u };
    match (traced, stated) {
        (Traced::Against(u), _) => Err(Open::Supply { stated: u.round() as u16 }),
        (Traced::Volts(t), None) => Ok(same(t)),
        (Traced::Volts(t), Some(s)) if t > s.highest() * AGREE => Err(Open::Above { at: t.round() as u16, rated: s.highest().round() as u16 }),
        (Traced::Volts(t), Some(Stated::One(s))) if resistor => Ok(Volts { divide: s, factor: (t / s).max(1.0), at: t.min(s) }),
        (Traced::Volts(t), Some(Stated::One(s))) => Ok(same(t.min(s))),
        (Traced::Volts(t), Some(Stated::Within(_, high))) => Ok(same(t.min(high))),
        (Traced::Unknown, Some(Stated::One(s) | Stated::Within(s, _))) => Ok(same(s)),
        (Traced::Unknown, None) => Err(Open::Voltage),
    }
}

impl<'a> Sources<'a> {
    pub fn new(prj: &'a Project, nl: &'a Netlist) -> Sources<'a> {
        let mut out = Sources { prj, nl, all: Vec::new(), of: HashMap::new(), phases: 0 };
        // The nets a source is drawn at, which no other passes.
        let mut start: HashMap<usize, Feeder<'a>> = HashMap::new();
        for (i, n) in nl.nets.iter().enumerate().filter(|(_, n)| n.named) {
            let name = crate::potentials::common_name(prj, n).unwrap_or(&n.name);
            let source = match crate::potentials::net_kind(prj, name) {
                PotentialKind::L => Feeder::Phase(name),
                PotentialKind::N => Feeder::Neutral(name),
                PotentialKind::DcPlus => Feeder::Plus(name),
                PotentialKind::DcMinus => Feeder::Minus(name),
                PotentialKind::Pe if name.contains("PEN") => Feeder::Neutral(name),
                _ => continue,
            };
            start.insert(i, source);
        }
        out.phases = start.values().filter(|s| matches!(s, Feeder::Phase(_))).collect::<HashSet<_>>().len();
        for s in prj.pages.iter().filter(|p| prj.analysed(p)).flat_map(|p| &p.symbols).filter(|s| !s.tag.is_empty()) {
            for pin in 0..s.pins.len() {
                if let (Some(source), Some(&n)) = (out.at_output(s, pin), nl.pin_net.get(&(s.id, pin))) {
                    start.entry(n).or_insert(source);
                }
            }
        }
        let mut nets: Vec<(usize, Feeder<'a>)> = start.iter().map(|(n, s)| (*n, s.clone())).collect();
        nets.sort_by_key(|x| x.0);
        let mut by_source: HashMap<Feeder<'a>, Vec<usize>> = HashMap::new();
        for (n, source) in nets {
            let of = by_source.entry(source.clone()).or_default();
            if of.is_empty() {
                out.all.push(source);
            }
            of.push(n);
        }
        for i in 0..out.all.len() {
            let mut todo = by_source.remove(&out.all[i]).unwrap_or_default();
            let first: HashSet<usize> = todo.iter().copied().collect();
            let mut seen = HashSet::new();
            while let Some(n) = todo.pop() {
                if !seen.insert(n) {
                    continue;
                }
                out.of.entry(n).or_default().push(i);
                for p in &nl.nets[n].pins {
                    #[cfg(test)]
                    draws::tests::step(1);
                    let s = &prj.pages[p.page].symbols[p.sym];
                    let further = if crate::ratings::is_contact(prj, s) {
                        draws::beyond(prj, s, *p)
                    } else if passes_current(prj, s) || is_protective(prj, s) || conductor_partner(prj, s, p.pin).is_some() {
                        through_partner(prj, s, p.pin).map(|pin| PinRef { pin, ..*p }).into_iter().collect()
                    } else {
                        continue;
                    };
                    let nets = further.into_iter().filter_map(|q| nl.pin_net.get(&(s.id, q.pin)).copied());
                    todo.extend(nets.filter(|m| !start.contains_key(m) || first.contains(m)));
                }
            }
        }
        out
    }

    /// The points are fed apart: each behind a protective device the other is not behind (`behind`: those of each net; a
    /// main breaker is in front of both), or by different sources.
    pub fn fed_apart(&self, points: &[PinRef], behind: &HashMap<usize, BTreeSet<u64>>) -> bool {
        let nets: Vec<usize> = points.iter().filter_map(|p| self.nl.pin_net.get(&(self.prj.pages[p.page].symbols[p.sym].id, p.pin)).copied()).collect();
        nets.iter().enumerate().any(|(i, a)| nets[i + 1..].iter().any(|b| {
            let devices = behind.get(a).zip(behind.get(b)).is_some_and(|(x, y)| !x.is_subset(y) && !y.is_subset(x));
            let sources = self.of.get(a).zip(self.of.get(b)).is_some_and(|(x, y)| x.iter().all(|s| !y.contains(s)));
            a != b && (devices || sources)
        }))
    }

    /// The source the connection point of a device is, which needs no potential.
    fn at_output(&self, s: &'a SymbolInst, pin: usize) -> Option<Feeder<'a>> {
        let name = s.pins[pin].trim();
        if supply_minus(self.prj, s, pin) {
            return Some(Feeder::OutputMinus(&s.tag));
        }
        if supply_output(self.prj, s, pin) {
            let direct = kind_of(self.prj, s) == Some(FnKind::PowerSupply) && name != "L";
            return Some(if direct { Feeder::Output(&s.tag) } else { Feeder::End(&s.tag, pin) });
        }
        (name.starts_with("2.") && kind_of(self.prj, s) == Some(FnKind::Transformer)).then_some(Feeder::End(&s.tag, pin))
    }

    fn stated_at(&self, name: &str) -> Option<f32> {
        self.prj.potential(name).and_then(|d| parse_voltage(&d.voltage)).filter(|u| *u > 0.0)
    }

    /// The voltage a power supply, a transformer or a converter gives.
    fn given(&self, tag: &str) -> Option<f32> {
        let parts = device_parts(self.prj, tag);
        // A converter or a soft starter gives no more than it is fed with.
        let drive = parts.iter().any(|p| p.functions.iter().any(|f| matches!(f.kind, FnKind::FrequencyConverter | FnKind::SoftStarter)));
        if drive {
            return parts.iter().find_map(|p| Some(Stated::parse(&p.voltage)?.highest().min(self.prj.electrical.supply.voltage)));
        }
        parts.iter().find_map(|p| crate::loads::output_voltage(&p.voltage)).or_else(|| parts.iter().find_map(|p| Some(Stated::parse(&p.voltage)?.highest())))
    }

    /// The voltage a neutral conductor of the project states.
    fn at_neutral(&self) -> Option<f32> {
        self.prj.potentials.iter().filter(|d| d.kind == PotentialKind::N).find_map(|d| self.stated_at(&d.name))
    }

    /// How the voltage `u` a phase states is meant, where no neutral conductor tells it: by the supply of the project.
    fn meant(&self, u: f32) -> Meant {
        let supply = &self.prj.electrical.supply;
        let near = |to: f32| (u / to).max(to / u) <= AGREE;
        // On a supply of two phases against a neutral between them; the preset one says nothing about that.
        let half = self.phases <= 2 && near(supply.voltage / 2.0) && supply.voltage != crate::electrical::Supply::default().voltage;
        match () {
            () if near(supply.voltage) => Meant::Line,
            () if half => Meant::ToNeutral,
            // 240 V on the preset 400 V: without a third phase the reading with more current.
            () if near(supply.u0()) && self.phases == 2 => Meant::Line,
            () if near(supply.u0()) => Meant::ToNeutral,
            () => Meant::Against,
        }
    }

    /// Between two phases: as they state it; where that is the voltage to the neutral, the line voltage of the supply.
    fn line(&self, a: &str, b: &str) -> Option<Between> {
        let u = self.stated_at(a)?.min(self.stated_at(b)?);
        let supply = self.prj.electrical.supply.voltage;
        let meant = match self.at_neutral() {
            // A neutral conductor that states less than the phases tells that they state the line voltage.
            Some(n) if u > n * AGREE => Meant::Line,
            Some(_) if [3f32.sqrt(), 2.0].iter().any(|k| (u * k / supply).max(supply / (u * k)) <= AGREE) => Meant::ToNeutral,
            Some(_) => Meant::Against,
            None => self.meant(u),
        };
        Some(match meant {
            Meant::Line => Between::Volts(u),
            Meant::ToNeutral => Between::Volts(supply),
            Meant::Against => Between::Against(u),
        })
    }

    fn to_neutral(&self, phase: &str, neutral: &str) -> Option<Between> {
        let l = match (self.stated_at(phase), self.stated_at(neutral)) {
            (Some(l), Some(n)) => return Some(Between::Volts(l.min(n))),
            (None, n) => return n.map(Between::Volts),
            (Some(l), None) => l,
        };
        Some(match self.meant(l) {
            Meant::Line => Between::Volts(if self.phases == 2 { l / 2.0 } else { l / 3f32.sqrt() }),
            Meant::ToNeutral => Between::Volts(l),
            Meant::Against => Between::Against(l),
        })
    }

    /// The voltage between two sources, `None` where they do not belong together.
    fn between(&self, a: &Feeder, b: &Feeder) -> Option<Between> {
        use Feeder::*;
        let supply = self.prj.electrical.supply.voltage;
        let volts = match (a, b) {
            (Phase(x), Phase(y)) if x != y => return self.line(x, y),
            (Phase(l), Neutral(n)) | (Neutral(n), Phase(l)) => return self.to_neutral(l, n),
            // A control circuit of alternating voltage with `0V`, not the mains.
            (Phase(l), Minus(_)) | (Minus(_), Phase(l)) => self.stated_at(l).filter(|u| (u / supply).max(supply / u) > AGREE),
            (Plus(x), Minus(_) | OutputMinus(_)) | (Minus(_) | OutputMinus(_), Plus(x)) => self.stated_at(x),
            (Output(t), Minus(_) | OutputMinus(_)) | (Minus(_) | OutputMinus(_), Output(t)) => self.given(t),
            (End(t, x), End(o, y)) if t == o && x != y => self.given(t),
            // The other end of the secondary is drawn as a potential.
            (End(t, _), Neutral(_) | Minus(_)) | (Neutral(_) | Minus(_), End(t, _)) => self.given(t),
            _ => None,
        };
        volts.map(Between::Volts)
    }

    /// What lies between the point `at` of the device `tag`, where the current enters it, and its other points: another
    /// supply of the device (`+24V` at a start input) tells nothing about this one.
    fn traced(&self, tag: &str, at: (u64, usize), points: &[(u64, usize)]) -> Traced {
        let own = |s: &Feeder| matches!(s, Feeder::Output(t) | Feeder::OutputMinus(t) | Feeder::End(t, _) if *t == tag);
        let feeders = |p: &(u64, usize)| -> Vec<&Feeder<'a>> { self.nl.pin_net.get(p).and_then(|n| self.of.get(n)).into_iter().flatten().map(|&i| &self.all[i]).filter(|s| !own(s)).collect() };
        let here = feeders(&at);
        let others: Vec<Vec<&Feeder>> = points.iter().filter(|p| **p != at).map(feeders).filter(|s| !s.is_empty()).collect();
        let phases = |on: &[&Feeder]| !on.is_empty() && on.iter().all(|s| matches!(s, Feeder::Phase(_)));
        let several = |other: &Vec<&Feeder>| phases(&here) && phases(other) && here.iter().any(|x| other.iter().any(|y| x != y));
        // On several phases at once it takes the line voltage, also with a neutral beside them.
        let on_phases = others.iter().any(several);
        let mut found: Vec<Between> = Vec::new();
        for other in others.iter().filter(|o| !on_phases || several(o)) {
            found.extend(here.iter().flat_map(|x| other.iter().map(move |y| (x, y))).filter_map(|(x, y)| self.between(x, y)));
        }
        if let Some(Between::Against(stated)) = found.iter().find(|b| matches!(b, Between::Against(_))) {
            return Traced::Against(*stated);
        }
        let lowest = found.iter().filter_map(|b| if let Between::Volts(u) = b { Some(*u) } else { None }).reduce(f32::min);
        // A plus states its voltage against its minus; a phase alone has two meanings.
        let alone = || {
            let volts = |s: &&Feeder| match s {
                Feeder::Plus(x) => self.stated_at(x),
                Feeder::Output(t) => self.given(t),
                _ => None,
            };
            here.iter().all(|s| matches!(s, Feeder::Plus(_) | Feeder::Output(_))).then(|| here.iter().filter_map(volts).reduce(f32::min)).flatten()
        };
        lowest.or_else(alone).map_or(Traced::Unknown, Traced::Volts)
    }

    /// The voltage of the load `s` of the kind, by its connection points and what its data state. `three`: it is
    /// connected to three phases. The current enters it at `pin`.
    pub fn of_load(&self, s: &SymbolInst, pin: usize, kind: FnKind, stated: Option<Stated>, three: bool) -> Result<Volts, Open> {
        let prj = self.prj;
        let drawn_as_points = |s: &SymbolInst| prj.symbol(&s.sym).is_some_and(|d| matches!(s.func(&d), Func::Terminal | Func::Plug(_) | Func::Connection));
        // Of a contactor the points of the coil, not those of its contacts.
        let alike = |o: &&SymbolInst| if drawn_as_points(s) { drawn_as_points(o) } else { kind_of(prj, o) == kind_of(prj, s) };
        // What a power supply gives at its output is not what it is fed with.
        let points: Vec<(u64, usize)> = crate::ratings::placed_symbols(prj, &s.tag).into_iter().filter(alike).flat_map(|o| (0..o.pins.len()).filter(|&i| self.at_output(o, i).is_none()).map(|i| (o.id, i))).collect();
        let traced = self.traced(&s.tag, (s.id, pin), &points);
        // Three elements in star state the voltage of one of them: 230 V on 400 V, its nominal voltage.
        let stated = match (traced, stated) {
            (Traced::Volts(t), Some(Stated::One(u))) if kind == FnKind::Heater && three && (u * 3f32.sqrt() / t - 1.0).abs() <= 0.1 => Some(Stated::One(t)),
            (Traced::Unknown, Some(Stated::One(u))) if kind == FnKind::Heater && three && (u - prj.electrical.supply.u0()).abs() <= 0.1 * u => Some(Stated::One(u * 3f32.sqrt())),
            (_, stated) => stated,
        };
        settle(traced, stated, matches!(kind, FnKind::Heater | FnKind::Signal))
    }
}
