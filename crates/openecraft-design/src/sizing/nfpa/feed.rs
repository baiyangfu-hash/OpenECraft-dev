//! The loads behind a protective device and what lies beyond each wire to them.

use super::*;
use crate::beyond::{Joints, Paths};
use std::cell::RefCell;

/// A load behind a protective device.
pub(super) struct Load {
    pub tag: String,
    pub kind: Option<FnKind>,
    /// The full-load current and where it is from.
    pub current: Option<(f32, String)>,
    /// The current the protective device of a motor is chosen by.
    device: Option<f32>,
    /// The current on the nameplate of a motor.
    pub nameplate: Option<f32>,
    pub hp: Option<f32>,
    pub volts: f32,
    /// Why the current of a motor is not surely the one the standard asks for.
    pub open: Option<IssueText>,
    /// A motor with both ends of its windings led out (wye-delta).
    pub open_windings: bool,
}

impl Load {
    pub fn new(prj: &Project, tables: &Tables, s: &SymbolInst, kind: Option<FnKind>, sources: &Sources) -> Load {
        let motor = kind.filter(|k| matches!(k, FnKind::Motor3 | FnKind::Motor1 | FnKind::MotorDc)).map(|k| Motor::of(prj, tables, &s.tag, k, sources));
        let windings = |name: &str| s.pins.iter().any(|x| x.eq_ignore_ascii_case(name));
        Load {
            tag: s.tag.clone(),
            kind,
            // A coil draws next to nothing; the current of its part is that of the contacts.
            current: match kind {
                _ if motor.is_some() => motor.as_ref().and_then(|m| Some((m.conductor?, m.from.clone()))),
                Some(FnKind::Coil) => Some((0.0, String::new())),
                // What a contact leads to is not followed: it counts as a load of an unknown current.
                Some(k) if contact(k) => None,
                _ => load_current(prj, &s.tag, kind),
            },
            device: motor.as_ref().and_then(|m| m.device),
            nameplate: motor.as_ref().and_then(|m| m.nameplate),
            hp: motor.as_ref().and_then(|m| m.hp),
            volts: motor.as_ref().map_or(0.0, |m| m.volts),
            open: motor.and_then(|m| m.open),
            open_windings: windings("U2") && windings("W2"),
        }
    }

    pub fn motor(&self) -> bool {
        matches!(self.kind, Some(FnKind::Motor3 | FnKind::Motor1 | FnKind::MotorDc))
    }

    /// The current of its part is what it draws, all of it over its feeding wires.
    pub fn plain(&self) -> bool {
        matches!(self.kind, Some(FnKind::Heater | FnKind::Signal | FnKind::Valve | FnKind::Brake | FnKind::Actuator))
    }

    /// Its circuit is a power circuit.
    pub fn power(&self) -> bool {
        self.kind.is_some_and(crate::ratings::draws_from_mains)
    }

    pub fn amps(&self) -> Option<f32> {
        self.current.as_ref().map(|c| c.0)
    }

    /// The current its protective device is chosen by: of a motor that of the table.
    pub fn device_amps(&self) -> Option<f32> {
        if self.motor() { self.device } else { self.amps() }
    }
}

/// A contact of a control circuit.
fn contact(kind: FnKind) -> bool {
    use FnKind as K;
    matches!(kind, K::No | K::Nc | K::Changeover | K::NoOnDelay | K::NcOnDelay | K::NoOffDelay | K::NcOffDelay | K::PushbuttonNo | K::PushbuttonNc | K::SwitchNo | K::SwitchNc)
}

/// The current of a load that is no motor and where it is from: of a transformer or power supply its input
/// current, otherwise its rated current. The ratings set for the device go before those of its part.
fn load_current(prj: &Project, tag: &str, kind: Option<FnKind>) -> Option<(f32, String)> {
    let parts = device_parts(prj, tag);
    let own = OwnRatings::of(prj, tag, kind.unwrap_or(FnKind::Generic));
    let bare = own.on(None).filter(|_| parts.is_empty());
    let provides = |p: &Part| kind.is_some_and(|k| p.functions.iter().any(|f| f.kind == k));
    let any = parts.iter().any(|p| provides(p));
    let chosen: Vec<Cow<Part>> = parts.into_iter().filter(|p| !any || provides(p)).filter_map(|p| own.on(Some(p))).chain(bare).collect();
    let input = chosen.iter().find_map(|p| p.tech_value("Input current").and_then(parse_current)).map(|i| (i, tr("input current of the part").to_string()));
    if matches!(kind, Some(FnKind::Transformer | FnKind::PowerSupply)) {
        // The current of the part is that of the output.
        let by_va = |p: &Cow<Part>| Some(crate::electrical::value_with_unit(&p.power, "VA")? / parse_voltage(&p.voltage).filter(|u| *u > 0.0)?);
        return input.or_else(|| chosen.iter().find_map(by_va).map(|i| (i, tr("power and voltage of the part").to_string())));
    }
    let from = if own.any() { tr("rated current set for the device") } else { tr("current of the part") };
    let stated = || chosen.iter().filter_map(|p| crate::ratings::stated_current(p)).reduce(f32::max).map(|i| (i, from.to_string()));
    input.or_else(stated)
}

/// A symbol: the page and its index there.
pub(super) type At = (usize, usize);

/// How a load is reached.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Way {
    /// The overload relay or motor protection switch in front of it; none where a way to it has none.
    pub relay: Option<At>,
    /// The last protective device before it.
    pub device: Option<At>,
    /// The tags of the contactors and switches in front of it.
    pub switches: BTreeSet<String>,
}

/// What is fed over a wire. Whatever the walk leaves out makes it [`Fed::unknown`], never "no load".
#[derive(Clone, Default, PartialEq)]
pub(super) struct Fed {
    /// Index into the loads, with the way to each.
    pub loads: BTreeMap<usize, Way>,
    /// The protective devices the wire leads to, not those behind them.
    pub devices: BTreeSet<At>,
    /// There may be more: a second way, another feed, something that cannot be followed.
    pub unknown: bool,
}

impl Fed {
    fn open() -> Fed {
        Fed { unknown: true, ..Fed::default() }
    }

    pub fn add(&mut self, other: &Fed) {
        for (i, w) in &other.loads {
            // Reached on two ways: protected only where both are.
            self.loads.entry(*i).and_modify(|x| {
                x.relay = x.relay.filter(|_| w.relay.is_some());
                x.switches.extend(w.switches.iter().cloned());
            }).or_insert_with(|| w.clone());
        }
        self.devices.extend(&other.devices);
        self.unknown |= other.unknown;
    }

    /// Some load is not behind a protective device of its own.
    pub fn direct(&self) -> bool {
        self.loads.values().any(|w| w.device.is_none())
    }
}

/// Switches the motors behind it on and off.
fn switching(kind: Option<FnKind>) -> bool {
    matches!(kind, Some(FnKind::MainContacts3 | FnKind::MainContacts4 | FnKind::MainContact | FnKind::Disconnector3 | FnKind::Disconnector4 | FnKind::No | FnKind::Nc))
}

/// Page and id of a wire.
type WireAt = (usize, u64);

/// Whether it is known what each wire of a net feeds.
type Known = HashMap<WireAt, bool>;

/// What is fed over each wire of a net; `None`: not known.
pub(super) type Wires = HashMap<(usize, u64), Option<Fed>>;

/// The nets behind a protective device, through the protective devices after it too. Devices that feed the same
/// nets share one: each is another feed for the others.
pub(super) struct Feed {
    /// The nets with a contact on them, which is not followed, and the first of each.
    contacts: BTreeMap<usize, String>,
    /// [`Trees::behind_contacts`].
    switched: RefCell<Option<Rc<Vec<Switched>>>>,
    pub loads: Vec<Load>,
    /// Where the current enters each net from another one.
    entries: HashMap<usize, Vec<PinRef>>,
    /// The load sides of the protective devices that feed the first nets, with their tags.
    feeders: HashMap<PinRef, String>,
    /// The place of each device in `loads`.
    index: HashMap<String, usize>,
    /// What each connection point leads to.
    at: HashMap<PinRef, Fed>,
    /// All that each net feeds, without the feeders.
    whole: HashMap<usize, Fed>,
    /// [`Self::wires`] by net, with the device they were asked for.
    asked: RefCell<HashMap<usize, (String, Rc<Wires>)>>,
    /// Whether what each wire of a net feeds is known; the first wire of a group ([`Trees::groups`]) of which it is not.
    known: RefCell<HashMap<usize, Rc<Known>>>,
    open_groups: RefCell<HashMap<(usize, usize), Option<WireAt>>>,
}

/// A protective device and its connection points on the load side.
pub(super) struct Source<'a> {
    pub symbol: &'a SymbolInst,
    pub pins: Vec<(PinRef, usize)>,
}

impl<'a> Source<'a> {
    pub fn new(prj: &'a Project, nl: &Netlist, (page, sym): At, turned: &FeedSides) -> Source<'a> {
        let symbol = &prj.pages[page].symbols[sym];
        let pins = (0..symbol.pins.len()).filter(|&i| on_line_side(symbol, i, turned) == Some(false));
        Source { symbol, pins: pins.filter_map(|pin| Some((PinRef { page, sym, pin }, *nl.pin_net.get(&(symbol.id, pin))?))).collect() }
    }

    /// The nets it feeds.
    pub fn nets(&self) -> BTreeSet<usize> {
        self.pins.iter().map(|p| p.1).collect()
    }
}

impl Feed {
    /// Behind the nets `starts`, away from the supply. The line side of a device met behind its own load side is a
    /// second way: what is fed there is not known.
    fn new(wiring: &Wiring, starts: &BTreeSet<usize>) -> Feed {
        let Wiring { prj, nl, tables, turned, sources, .. } = *wiring;
        let mut entries: HashMap<usize, Vec<PinRef>> = HashMap::new();
        let mut feeders: HashMap<PinRef, String> = HashMap::new();
        let mut level: HashMap<usize, usize> = starts.iter().map(|n| (*n, 0)).collect();
        let mut order: Vec<usize> = level.keys().copied().collect();
        order.sort_unstable();
        let (mut loads, mut index): (Vec<Load>, HashMap<String, usize>) = (Vec::new(), HashMap::new());
        let mut at: HashMap<PinRef, Fed> = HashMap::new();
        // The passages from net to net away from the device: the point, the net after it, the way.
        let mut contacts: BTreeMap<usize, String> = BTreeMap::new();
        let mut passages: Vec<(usize, PinRef, Option<usize>, Way)> = Vec::new();
        let mut k = 0;
        while k < order.len() {
            let n = order[k];
            k += 1;
            for p in &nl.nets[n].pins {
                let other = &prj.pages[p.page].symbols[p.sym];
                // Where the current comes in by a passage already followed.
                if entries.get(&n).is_some_and(|e| e.contains(p)) {
                    continue;
                }
                let func = prj.symbol(&other.sym).map(|d| other.func(&d));
                let Some(func) = func else {
                    at.entry(*p).or_default().unknown = true;
                    continue;
                };
                if other.tag.is_empty() {
                    // Potentials and junctions feed nothing; a device nobody named may.
                    if func.has_tag() && !func.is_feedthrough() {
                        at.entry(*p).or_default().unknown = true;
                    }
                    continue;
                }
                let kind = kind_of(prj, other);
                let protective = is_protective(prj, other) && !isolates_only(prj, &other.tag);
                let side = on_line_side(other, p.pin, turned);
                if level[&n] == 0 && protective && side == Some(false) {
                    feeders.insert(*p, other.tag.clone());
                    continue;
                }
                let line = side == Some(true);
                let through = if protective {
                    // The supply reaches a protective device at its line side; its load side is another feed.
                    line.then(|| partner_pin(other, p.pin)).flatten()
                } else {
                    conductor_partner(prj, other, p.pin).or_else(|| passes_current(prj, other).then(|| partner_pin(other, p.pin)).flatten())
                };
                let here = (p.page, p.sym);
                let way = Way { relay: matches!(kind, Some(FnKind::Overload | FnKind::MotorProtection)).then_some(here), device: protective.then_some(here), switches: if switching(kind) { BTreeSet::from([other.tag.clone()]) } else { BTreeSet::new() } };
                if let Some((j, m)) = through.and_then(|j| Some((j, *nl.pin_net.get(&(other.id, j))?))) {
                    let next = level[&n] + 1;
                    if let std::collections::hash_map::Entry::Vacant(e) = level.entry(m) {
                        e.insert(next);
                        order.push(m);
                    }
                    // Not back towards the supply, nor across to another phase (reversing contactors).
                    if level[&m] == next {
                        entries.entry(m).or_default().push(PinRef { pin: j, ..*p });
                        passages.push((level[&n], *p, Some(m), way));
                    } else if m != n {
                        // A second way to a net already reached: what it feeds from here is not known.
                        at.entry(*p).or_default().add(&Fed::open());
                    }
                    continue;
                }
                if protective {
                    if line {
                        passages.push((level[&n], *p, None, way));
                    }
                    // No way on from its line side, or met at its load side: it feeds the net too, or is fed from there.
                    at.entry(*p).or_default().unknown = true;
                    continue;
                }
                let feedthrough = func.is_feedthrough() || !func.has_tag();
                let idle = matches!(kind, Some(FnKind::Terminal | FnKind::PlugPin | FnKind::SurgeProtection | FnKind::Meter | FnKind::CurrentTransformer));
                if feedthrough || idle {
                    continue;
                }
                if passes_current(prj, other) || conductor_partner(prj, other, p.pin).is_some() {
                    // The current passes, but where to is not known.
                    at.entry(*p).or_default().unknown = true;
                    continue;
                }
                if kind.is_some_and(contact) {
                    contacts.entry(n).or_insert_with(|| other.tag.clone());
                }
                let i = *index.entry(other.tag.clone()).or_insert_with(|| {
                    loads.push(Load::new(prj, tables, other, kind, sources));
                    loads.len() - 1
                });
                at.entry(*p).or_default().loads.insert(i, Way::default());
            }
        }
        // From the loads towards the device: a point leads to all of the net after it.
        let mut feed = Feed { contacts, switched: RefCell::default(), loads, entries, feeders, index, at, whole: HashMap::new(), asked: RefCell::default(), known: RefCell::default(), open_groups: RefCell::default() };
        passages.sort_by_key(|e| std::cmp::Reverse(e.0));
        for (_, p, after, way) in passages {
            let mut fed = after.map(|m| feed.all_of(nl, m).clone()).unwrap_or_default();
            for w in fed.loads.values_mut() {
                (w.relay, w.device) = (w.relay.or(way.relay), w.device.or(way.device));
                w.switches.extend(way.switches.iter().cloned());
            }
            if let Some(d) = way.device {
                fed.devices = BTreeSet::from([d]);
            }
            feed.at.entry(p).or_default().add(&fed);
        }
        for n in order {
            feed.all_of(nl, n);
        }
        feed
    }

    fn all_of(&mut self, nl: &Netlist, n: usize) -> &Fed {
        self.whole.entry(n).or_insert_with(|| {
            let mut out = Fed::default();
            nl.nets[n].pins.iter().filter_map(|p| self.at.get(p)).for_each(|f| out.add(f));
            out
        })
    }

    /// All that net `n` feeds, seen from `source`.
    pub fn net(&self, nl: &Netlist, n: usize, source: &Source) -> Fed {
        let mut out = self.whole.get(&n).cloned().unwrap_or_default();
        out = self.without(source, out);
        out.unknown |= nl.nets[n].pins.iter().any(|p| self.foreign(p, source));
        out
    }

    /// `fed` without the contacts and the coil of `source` itself.
    pub fn without(&self, source: &Source, mut fed: Fed) -> Fed {
        if let Some(i) = self.index.get(&source.symbol.tag) {
            fed.loads.remove(i);
        }
        fed
    }

    /// What is fed over each wire of net `n`, seen from `source`.
    pub fn wires(&self, n: usize, source: &Source, paths: &Paths) -> Wires {
        let at = |p: PinRef| if self.foreign(&p, source) { Fed::open() } else { self.at.get(&p).cloned().unwrap_or_default() };
        self.beyond(n, source, paths, at, Fed::add)
    }

    /// Another device that feeds the net.
    fn foreign(&self, p: &PinRef, source: &Source) -> bool {
        self.feeders.get(p).is_some_and(|tag| *tag != source.symbol.tag)
    }

    /// The values `at` beyond each wire of net `n`, over all points the current of `source` enters it at.
    fn beyond<T: Clone + Default + PartialEq>(&self, n: usize, source: &Source, paths: &Paths, at: impl Fn(PinRef) -> T, add: impl Fn(&mut T, &T)) -> HashMap<(usize, u64), Option<T>> {
        let mut out: HashMap<(usize, u64), Option<T>> = HashMap::new();
        let own: Vec<PinRef> = source.pins.iter().filter(|p| p.1 == n).map(|p| p.0).collect();
        for from in self.entries.get(&n).unwrap_or(&own) {
            for (wire, fed) in paths.beyond(*from, &at, &add) {
                match out.entry(wire) {
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(fed);
                    }
                    std::collections::hash_map::Entry::Occupied(mut e) => match (e.get_mut(), fed) {
                        (Some(x), Some(fed)) => add(x, &fed),
                        (x, _) => *x = None,
                    },
                }
            }
        }
        out
    }

    /// One wire leads from the device to the net, or the net is entered from another one, the same for all devices.
    fn shares(&self, n: usize, source: &Source) -> bool {
        self.entries.contains_key(&n) || source.pins.iter().filter(|p| p.1 == n).count() == 1
    }

    /// Whether what each wire of net `n` feeds is known ([`Self::shared_wires`]).
    pub fn known(&self, n: usize, source: &Source, paths: &Paths) -> Rc<Known> {
        let find = || {
            // Whether there is something, and something not known.
            let at = |p: PinRef| {
                let foreign = self.foreign(&p, source);
                let fed = self.at.get(&p);
                (foreign || fed.is_some_and(|f| *f != Fed::default()), foreign || fed.is_some_and(|f| f.unknown))
            };
            let found = self.beyond(n, source, paths, at, |a, b| *a = (a.0 | b.0, a.1 | b.1));
            Rc::new(found.into_iter().map(|(w, v)| (w, v.is_some_and(|v| !v.1))).collect::<Known>())
        };
        if self.shares(n, source) { self.known.borrow_mut().entry(n).or_insert_with(find).clone() } else { find() }
    }

    /// The first wire of the group number `i` on net `n` of which it is not known what it feeds.
    pub fn open_in(&self, (n, i): (usize, usize), group: &Group, source: &Source, paths: &Paths) -> Option<(usize, u64)> {
        let find = || {
            let known = self.known(n, source, paths);
            group.wires.iter().find(|w| known.get(w) != Some(&true)).copied()
        };
        if self.shares(n, source) { *self.open_groups.borrow_mut().entry((n, i)).or_insert_with(find) } else { find() }
    }

    /// [`Self::wires`] as one of the devices that feed the net sees them, and whether that is `source`. A wire with a
    /// side without a feeder feeds that side, whichever of them asks; with feeders on both sides it is unknown for
    /// all of them, only the loads known of it are others.
    pub fn shared_wires(&self, n: usize, source: &Source, paths: &Paths) -> (Rc<Wires>, bool) {
        let entered = self.entries.contains_key(&n);
        if !self.shares(n, source) {
            return (Rc::new(self.wires(n, source, paths)), true);
        }
        let mut asked = self.asked.borrow_mut();
        let (tag, wires) = asked.entry(n).or_insert_with(|| (source.symbol.tag.clone(), Rc::new(self.wires(n, source, paths))));
        (wires.clone(), entered || *tag == source.symbol.tag)
    }
}

/// The wires of one size on a net, in their order.
pub(super) struct Group {
    pub size: String,
    /// The loaded cores of their cable.
    pub cores: Option<u32>,
    pub wires: Vec<(usize, u64)>,
}

/// A size of the wires behind contacts, with one of them and its contact.
pub(super) struct Switched {
    pub size: String,
    pub cores: Option<u32>,
    pub at: (usize, u64),
    pub contact: String,
}

/// The nets joined by contacts and pass-through devices, up to the loads and the protective devices.
struct Joined {
    /// The number of the group of each net.
    of: Vec<usize>,
    /// The nets of each group with more than one.
    nets: HashMap<usize, Vec<usize>>,
}

impl Joined {
    fn new(prj: &Project, nl: &Netlist) -> Joined {
        let mut of: Vec<usize> = (0..nl.nets.len()).collect();
        fn root(of: &mut [usize], mut n: usize) -> usize {
            while of[n] != n {
                of[n] = of[of[n]];
                n = of[n];
            }
            n
        }
        for (page, pg) in prj.pages.iter().enumerate().filter(|(_, p)| prj.analysed(p)) {
            for (sym, s) in pg.symbols.iter().enumerate() {
                let switch = kind_of(prj, s).is_some_and(contact);
                if !switch && is_protective(prj, s) {
                    continue;
                }
                for pin in 0..s.pins.len() {
                    let p = PinRef { page, sym, pin };
                    let further: Vec<usize> = match () {
                        _ if switch => draws::beyond(prj, s, p).into_iter().map(|q| q.pin).collect(),
                        _ if passes_current(prj, s) || conductor_partner(prj, s, pin).is_some() => through_partner(prj, s, pin).into_iter().collect(),
                        _ => continue,
                    };
                    for q in further {
                        if let Some((&a, &b)) = nl.pin_net.get(&(s.id, pin)).zip(nl.pin_net.get(&(s.id, q))) {
                            let (a, b) = (root(&mut of, a), root(&mut of, b));
                            of[a.max(b)] = a.min(b);
                        }
                    }
                }
            }
        }
        let mut nets: HashMap<usize, Vec<usize>> = HashMap::new();
        for n in 0..of.len() {
            let r = root(&mut of, n);
            of[n] = r;
            nets.entry(r).or_default().push(n);
        }
        nets.retain(|_, on| on.len() > 1);
        Joined { of, nets }
    }
}

/// The wires of one size on the nets of a group, with the net of each.
struct OnNets {
    size: String,
    cores: Option<u32>,
    wires: Vec<(usize, (usize, u64))>,
}

/// The trees of the nets, kept for the devices one after the other.
#[derive(Default)]
pub(in crate::sizing) struct Trees {
    joints: Option<Joints>,
    nets: HashMap<usize, Rc<Paths>>,
    feeds: HashMap<BTreeSet<usize>, Rc<Feed>>,
    groups: HashMap<usize, Rc<Vec<Group>>>,
    joined: Option<Rc<Joined>>,
    on_nets: HashMap<usize, Rc<Vec<OnNets>>>,
}

impl Trees {
    /// The nets behind a protective device.
    pub(in crate::sizing::nfpa) fn feed(&mut self, wiring: &Wiring, source: &Source) -> Rc<Feed> {
        let starts = source.nets();
        self.feeds.entry(starts.clone()).or_insert_with(|| Rc::new(Feed::new(wiring, &starts))).clone()
    }

    /// The wires behind the contacts of `feed`, one of each size.
    pub(in crate::sizing::nfpa) fn behind_contacts(&mut self, wiring: &Wiring, feed: &Feed, sections: &mut dyn FnMut(usize) -> Rc<Sizes>) -> Rc<Vec<Switched>> {
        if let Some(found) = &*feed.switched.borrow() {
            return found.clone();
        }
        let joined = self.joined.get_or_insert_with(|| Rc::new(Joined::new(wiring.prj, wiring.nl))).clone();
        let mut out: Vec<Switched> = Vec::new();
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        for (n, contact) in &feed.contacts {
            let Some(nets) = joined.nets.get(&joined.of[*n]).filter(|_| seen.insert(joined.of[*n])) else { continue };
            let sizes = match self.on_nets.get(&joined.of[*n]) {
                Some(sizes) => sizes.clone(),
                None => {
                    let sizes = Rc::new(self.on_nets(wiring, nets, sections));
                    self.on_nets.insert(joined.of[*n], sizes.clone());
                    sizes
                }
            };
            for g in sizes.iter().filter(|g| !out.iter().any(|x| x.size == g.size && x.cores == g.cores)).collect::<Vec<_>>() {
                // What the device feeds without a contact is judged already.
                if let Some((_, at)) = g.wires.iter().find(|w| !feed.whole.contains_key(&w.0)) {
                    out.push(Switched { size: g.size.clone(), cores: g.cores, at: *at, contact: contact.clone() });
                }
            }
        }
        feed.switched.borrow_mut().insert(Rc::new(out)).clone()
    }

    fn on_nets(&mut self, wiring: &Wiring, nets: &[usize], sections: &mut dyn FnMut(usize) -> Rc<Sizes>) -> Vec<OnNets> {
        let mut out: Vec<OnNets> = Vec::new();
        let mut places: HashMap<(String, Option<u32>), usize> = HashMap::new();
        for &n in nets {
            for g in self.groups(wiring, n, sections).iter() {
                let i = *places.entry((g.size.clone(), g.cores)).or_insert_with(|| {
                    out.push(OnNets { size: g.size.clone(), cores: g.cores, wires: Vec::new() });
                    out.len() - 1
                });
                // One wire of each net is enough.
                out[i].wires.push((n, g.wires[0]));
            }
        }
        out
    }

    /// The wires of net `n` by their size.
    pub(in crate::sizing::nfpa) fn groups(&mut self, wiring: &Wiring, n: usize, sections: &mut dyn FnMut(usize) -> Rc<Sizes>) -> Rc<Vec<Group>> {
        let make = || {
            let ons: BTreeSet<usize> = wiring.nl.nets[n].wires.iter().filter_map(|w| wiring.open.wire_net.get(&w.1).copied()).collect();
            let mut out: Vec<Group> = Vec::new();
            let mut places: HashMap<(String, Option<u32>), usize> = HashMap::new();
            for on in ons {
                for (wire, size) in sections(on).iter() {
                    let cores = wiring.cores.get(wire).and_then(|c| wiring.counts.get(c.0)).copied();
                    let i = *places.entry((size.clone(), cores)).or_insert_with(|| {
                        out.push(Group { size: size.clone(), cores, wires: Vec::new() });
                        out.len() - 1
                    });
                    out[i].wires.push(*wire);
                }
            }
            Rc::new(out)
        };
        self.groups.entry(n).or_insert_with(make).clone()
    }

    pub fn of(&mut self, prj: &Project, nl: &Netlist, n: usize) -> Rc<Paths> {
        let joints = self.joints.get_or_insert_with(|| Joints::new(prj));
        self.nets.entry(n).or_insert_with(|| Rc::new(Paths::new(prj, joints, &nl.nets[n]))).clone()
    }
}
