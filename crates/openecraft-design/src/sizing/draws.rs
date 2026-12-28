//! The loads a cable carries: what hangs on the side of each core the current flows to, over
//! terminals, further cables, contacts, contactors, relays and switches, with the core it was found on.
//!
//! Every connection point the walk reaches is judged ([`End`]): passed on, a load with a current, known to draw
//! nothing, or not judged ([`Open`]), which makes the cable *Not verified* and names the device. What a new kind of
//! function is has to be said in [`Search::judge`], what is behind a load in [`Onward::of`]: neither `match` has a default.

use super::*;
use super::joined::{neutral_pole, Joined};
use std::cell::{OnceCell, RefCell};

/// A load behind a cable.
#[derive(Clone, Debug)]
pub(super) struct Draw<'a> {
    pub tag: &'a str,
    /// A.
    pub current: f32,
    pub voltage: Option<f32>,
    /// A socket outlet: the current is what it can carry, the largest of them counts, at most with what the
    /// protective device in front leaves beside the others. Everything else is added.
    pub outlet: bool,
    /// The current is not what it draws but what its contacts carry, or what a source gives at most: what flows is
    /// not known, and not more.
    pub bound: bool,
    /// It may be the source of the cable, not a load.
    pub source: bool,
    /// The cable that ends at it: the cable itself, or one behind a junction box.
    pub by: &'a str,
    /// The cores of the cable that lead to it.
    pub cores: BTreeSet<Core<'a>>,
}

/// A conductor of a cable: its core, one without a name by the net it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Core<'a> {
    Named(&'a str),
    Net(usize),
}

/// Why a device is not judged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Open {
    /// A load of the mains whose parts state no rated current.
    Unrated,
    /// What it draws is not stated.
    Unstated,
    /// The power of its coil is stated, but no voltage of the coil or of its circuit.
    Voltage,
    /// What is behind it is not followed: a protective device, a device whose other end is not known.
    Behind,
}

/// What a connection point the walk reaches is.
enum End<'a> {
    /// The current goes on, at the connection points the walk takes next.
    Passed,
    Load(Draw<'a>),
    /// Known to draw nothing over the cable.
    Nothing,
    Open(Open),
}

/// Why nothing flows over a cable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Idle {
    /// Only its protective conductor is connected.
    Protective,
    /// It leads to inputs, sources and instruments that draw no load current.
    Signals,
    /// Nothing is connected behind it.
    End,
}

impl Idle {
    pub fn title(self) -> &'static str {
        openecraft_i18n::tr(match self {
            Idle::Protective => tr_const!("Protective conductor only"),
            Idle::Signals => tr_const!("Signals only"),
            Idle::End => tr_const!("Nothing connected"),
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Idle::Protective => "protective_conductor",
            Idle::Signals => "signals",
            Idle::End => "nothing_connected",
        }
    }
}

/// What the walk behind a cable finds.
#[derive(Clone, Debug, Default)]
pub(super) struct Found<'a> {
    pub draws: Vec<Draw<'a>>,
    /// The devices that are not judged; without a name those without a designation.
    pub open: BTreeSet<(Open, &'a str)>,
    /// Loads on both sides, and the drawing does not tell which of them the cable feeds.
    pub undirected: bool,
    /// The loads of the other side of a cable whose feed side the drawing does not tell, or only the designation of a
    /// contactor or a protective device no potential feeds: the cable has to be enough for them too.
    pub against: Vec<Draw<'a>>,
    /// The feed side is assumed: no potential tells it.
    pub assumed: bool,
    /// The rated current of the protective device in front of a core, A.
    pub ahead: BTreeMap<Core<'a>, f32>,
    /// It reached something that draws nothing.
    pub signals: bool,
    /// Nothing but return conductors is connected: the currents that come back over them are not followed.
    pub returning: bool,
    /// Nothing but protective conductors is connected.
    pub protective: bool,
}

impl<'a> Found<'a> {
    /// The draws that count on the core with the highest `value(draw, current)` together, each with the current it
    /// counts with, and that value: all but the socket outlets, and the largest of those. An outlet adds no more
    /// than the protective device in front leaves beside the other loads; those are never limited.
    pub fn highest(&self, value: impl Fn(&Draw<'a>, f32) -> f32) -> (Vec<(&Draw<'a>, f32)>, f32) {
        let cores: BTreeSet<Core> = self.draws.iter().flat_map(|d| d.cores.iter().copied()).collect();
        let mut out = (Vec::new(), 0.0);
        for core in cores {
            let on = |outlet: bool| self.draws.iter().filter(move |d| d.outlet == outlet && d.cores.contains(&core));
            let mut counted: Vec<(&Draw, f32)> = on(false).map(|d| (d, d.current)).collect();
            let fixed: f32 = counted.iter().map(|x| x.1).sum();
            let left = self.ahead.get(&core).map(|rated| (rated - fixed).max(0.0));
            let limited = |d: &Draw| left.map_or(d.current, |left| d.current.min(left));
            counted.extend(on(true).map(|d| (d, limited(d))).filter(|x| x.1 > 0.0).reduce(|a, b| if value(b.0, b.1) > value(a.0, a.1) { b } else { a }));
            let sum: f32 = counted.iter().map(|(d, i)| value(d, *i)).sum();
            if out.0.is_empty() || sum > out.1 {
                out = (counted, sum);
            }
        }
        out
    }

    /// The devices not judged for a reason, by name.
    pub fn named(&self, why: Open) -> Option<String> {
        let of = || self.open.iter().filter(|o| o.0 == why).map(|o| o.1);
        let tags: Vec<&str> = of().filter(|t| !t.is_empty()).collect();
        of().next().map(|_| shortened(&tags))
    }

    fn is_empty(&self) -> bool {
        self.draws.is_empty() && self.open.is_empty()
    }

    /// Why no current flows where nothing is found; for the connected cores of a cable there is always one of the three:
    /// a load, a device not judged or this.
    pub fn idle(&self) -> Option<Idle> {
        (self.is_empty() && self.against.is_empty() && !self.returning).then_some(if self.protective {
            Idle::Protective
        } else if self.signals {
            Idle::Signals
        } else {
            Idle::End
        })
    }

    fn take(&mut self, other: Found<'a>) {
        self.open.extend(other.open);
        self.undirected |= other.undirected;
        self.assumed |= other.assumed;
        self.signals |= other.signals;
        self.ahead.extend(other.ahead);
        add(&mut self.draws, other.draws);
        add(&mut self.against, other.against);
    }
}

/// One device reached twice (a reversing pair, star-delta, several cores) counts once on a core.
fn add<'a>(to: &mut Vec<Draw<'a>>, draws: Vec<Draw<'a>>) {
    for d in draws {
        match to.iter_mut().find(|x| x.tag == d.tag) {
            Some(x) => x.cores.extend(d.cores),
            None => to.push(d),
        }
    }
}

/// Where the current comes from.
struct Feed {
    /// The rated current of the protective device, A.
    rated: Option<f32>,
    /// The neutral pole of a switch or a device: the conductor is the neutral one.
    neutral: bool,
    /// The drawing tells it: a potential feeds the device. Else its odd side is taken to be the line side.
    known: bool,
    /// A protective device is in front.
    protected: bool,
}

/// The walk behind a side with whether it met the neutral connection point of a load.
trait With<'a> {
    fn with(self, core: Core<'a>, rated: Option<f32>) -> Self;
}

impl<'a> With<'a> for (Found<'a>, bool) {
    fn with(mut self, core: Core<'a>, rated: Option<f32>) -> Self {
        self.0.ahead.extend(rated.map(|r| (core, r)));
        self
    }
}

/// The connection point of a load for the return conductor: "N", "ACin-N", "-", "BAT-", "M".
fn neutral_pin(s: &SymbolInst, pin: usize) -> bool {
    let name = point_name(s, pin);
    neutral_pole(s, pin) || name == "N" || name.ends_with("-N") || name.ends_with('-') || name == "M"
}

/// The designation of a connection point, that of a terminal, plug pin or device connection point its label.
fn point_name(s: &SymbolInst, pin: usize) -> &str {
    let own = s.pins.get(pin).map_or("", |x| x.trim());
    if own.is_empty() { s.label.trim() } else { own }
}

/// The designation of a conductor that supplies a device: `L`, `L1`, `L+`, `+`, `ACin-L`, `U`.
fn supplies(name: &str) -> bool {
    (name.starts_with('L') && designated(name)) || name.ends_with("-L") || ["L+", "+", "DC+", "V+", "BAT+", "U", "V", "W", "U1", "V1", "W1"].contains(&name)
}

/// Instruments the current of the circuit passes; the others measure a voltage.
const AMMETERS: [&str; 2] = ["ammeter", "ammeter_reactive"];

/// Components with two ends the current passes, in series with a load.
const IN_SERIES: [&str; 10] = ["res", "inductor", "ntc", "ldr", "diode", "zener", "varistor", "cap", "cap_pol", "led"];

/// Those of them that carry no load current across the supply: suppressors, smoothing.
const SUPPRESSORS: [&str; 5] = ["diode", "zener", "varistor", "cap", "cap_pol"];

/// A cable between the points of one walk: where it starts, on what core, and the other end of the connection.
struct Start<'a, 'c> {
    at: PinRef,
    other: PinRef,
    cut: &'c Cut,
    tag: &'a str,
    core: Core<'a>,
    /// The drawing tells that the current comes from the other end.
    fed: bool,
}

pub(super) struct Search<'a> {
    prj: &'a Project,
    /// The connections of each cable, in their order.
    cables: HashMap<&'a str, OfCable<'a>>,
    /// The cables with a connection at each junction box.
    boxes: HashMap<&'a str, BTreeSet<&'a str>>,
    /// The first cable of each designation.
    defined: HashMap<&'a str, &'a Cable>,
    joined: &'a Joined<'a>,
    turned: &'a FeedSides,
    nl: &'a Netlist,
    /// The connections as they are drawn, without bridges.
    open: &'a Netlist,
    /// The nets of `open` a phase or a plus is drawn on.
    supplied: HashSet<usize>,
    /// The nets of `nl` with the minus of a power supply on them, also where no potential is drawn.
    minus: HashSet<usize>,
    /// The nets of `nl` with their phase.
    mains: OnceCell<BTreeMap<usize, String>>,
    /// The symbols of each device.
    places: OnceCell<HashMap<&'a str, Vec<(usize, usize)>>>,
    /// The devices whose outputs are followed right now, so that two that feed each other end.
    within: RefCell<Vec<&'a str>>,
}

/// Where the current of a load goes on to.
enum Onward {
    /// Its own current is all there is: it feeds nothing, or its rating contains what it feeds.
    Ends,
    /// The current of what is behind it flows through it: its own rating is a limit, no load.
    Series,
    /// It may switch or supply further loads at other connection points, which its consumption does not contain.
    Feeds,
}

impl Onward {
    /// No default: of a new kind it has to be said here.
    fn of(kind: FnKind) -> Onward {
        match kind {
            // What they take at the input, by their rating, contains what they give at the output.
            FnKind::PowerSupply | FnKind::Transformer | FnKind::FrequencyConverter => Onward::Ends,
            FnKind::SoftStarter => Onward::Series,
            FnKind::Generic | FnKind::PlcInput | FnKind::PlcAnalogInput | FnKind::PlcOutput | FnKind::PlcAnalogOutput => Onward::Feeds,
            // The walk itself goes on through them ([`Search::judge`]).
            FnKind::MainContacts3 | FnKind::MainContacts4 | FnKind::MainContact | FnKind::Overload | FnKind::Disconnector3 | FnKind::Disconnector4 | FnKind::ResidualCurrent => Onward::Ends,
            FnKind::Breaker1 | FnKind::Breaker2 | FnKind::Breaker3 | FnKind::Breaker4 | FnKind::MotorProtection | FnKind::Fuse | FnKind::Fuse3 => Onward::Ends,
            FnKind::No | FnKind::Nc | FnKind::Changeover | FnKind::NoOnDelay | FnKind::NcOnDelay | FnKind::NoOffDelay | FnKind::NcOffDelay => Onward::Ends,
            FnKind::PushbuttonNo | FnKind::PushbuttonNc | FnKind::SwitchNo | FnKind::SwitchNc | FnKind::Sensor | FnKind::SensorNc | FnKind::Terminal | FnKind::PlugPin => Onward::Ends,
            // They have no output for a load.
            FnKind::Motor3 | FnKind::Motor1 | FnKind::MotorDc | FnKind::Heater | FnKind::SocketOutlet | FnKind::Valve | FnKind::Brake | FnKind::Actuator | FnKind::Signal | FnKind::Coil => Onward::Ends,
            FnKind::Transmitter | FnKind::Battery | FnKind::PvGenerator | FnKind::DirectionalValve | FnKind::Cylinder | FnKind::Pump | FnKind::FluidComponent => Onward::Ends,
            FnKind::SurgeProtection | FnKind::Thermistor | FnKind::CurrentTransformer | FnKind::Meter => Onward::Ends,
        }
    }
}

/// What a connection point of a device is joined with.
#[derive(PartialEq)]
enum Joint {
    /// The point the current enters the device at.
    Same,
    /// Another way to a source.
    Supply,
    Free,
}

/// What the walks ask of a cable again and again, found once.
#[derive(Default)]
struct OfCable<'a> {
    conns: Vec<&'a Connection>,
    potential: OnceCell<Option<f32>>,
    /// That of the circuit in front of it.
    circuit: OnceCell<Option<f32>>,
    cores: OnceCell<usize>,
}

/// The symbols of a junction box: a cable goes on there with the cables that start at it.
fn is_box(s: &SymbolInst) -> bool {
    matches!(s.sym.as_str(), "jbox" | "jbox3" | "inst_junction")
}

/// The connections of one core between the same points: the walk behind the cable does not go back over them.
type Cut = HashSet<(PinRef, PinRef)>;

impl<'a> Search<'a> {
    pub fn new(prj: &'a Project, conns: &'a [Connection], joined: &'a Joined<'a>, turned: &'a FeedSides, nl: &'a Netlist, open: &'a Netlist) -> Search<'a> {
        let mut cables: HashMap<&'a str, OfCable<'a>> = HashMap::new();
        conns.iter().for_each(|c| cables.entry(&c.cable).or_default().conns.push(c));
        let symbol = |p: PinRef| &prj.pages[p.page].symbols[p.sym];
        let tags: HashSet<&'a str> = prj.pages.iter().flat_map(|p| &p.symbols).filter(|s| is_box(s)).map(|s| s.tag.as_str()).collect();
        let mut boxes: HashMap<&'a str, BTreeSet<&'a str>> = HashMap::new();
        for c in conns.iter().filter(|c| !tags.is_empty() && !c.cable.is_empty()) {
            for tag in [c.a, c.b].map(|p| symbol(p).tag.as_str()).into_iter().filter(|t| tags.contains(t)) {
                boxes.entry(tag).or_default().insert(&c.cable);
            }
        }
        let mut defined: HashMap<&'a str, &'a Cable> = HashMap::new();
        prj.cables.iter().for_each(|c| _ = defined.entry(&c.tag).or_insert(c));
        let of_supplies = prj.pages.iter().filter(|p| prj.analysed(p)).flat_map(|p| &p.symbols).flat_map(|s| (0..s.pins.len()).filter(|&i| supply_minus(prj, s, i)).map(|i| (s.id, i)));
        let minus = of_supplies.filter_map(|at| nl.pin_net.get(&at).copied()).collect();
        let mut out = Search { prj, cables, boxes, defined, joined, turned, nl, open, supplied: HashSet::new(), minus, mains: OnceCell::new(), places: OnceCell::new(), within: RefCell::default() };
        out.supplied = open.nets.iter().enumerate().filter(|(_, n)| n.pins.iter().any(|p| out.feeds(*p))).map(|x| x.0).collect();
        out
    }

    /// The loads behind the cable `tag` with the connections `on`.
    pub fn behind(&self, tag: &'a str, on: &[&'a Connection]) -> Found<'a> {
        let prj = self.prj;
        // What only the protective conductor reaches (a residual current device on the PE rail) draws no current.
        let live: Vec<&'a Connection> = on.iter().copied().filter(|c| !crate::potentials::is_protective(prj, &c.net)).collect();
        // The return conductors join the loads of every circuit; the others lead to the same ones.
        let returns = |c: &Connection| {
            use crate::model::potentials::PotentialKind::{DcMinus, N};
            self.on_minus(c.a) || [&c.net, &c.potential].iter().any(|n| matches!(crate::potentials::net_kind(prj, n), N | DcMinus))
        };
        let mut starts: Vec<&'a Connection> = live.iter().copied().filter(|c| !returns(c)).collect();
        let (protective, returning) = (live.is_empty(), !live.is_empty() && starts.is_empty());
        if starts.is_empty() {
            starts = live;
        }
        let mut cores: Vec<(Core<'a>, Found<'a>, bool)> = Vec::new();
        for c in &starts {
            let cut: Cut = on.iter().filter(|k| [(c.a, c.b), (c.b, c.a)].contains(&(k.a, k.b))).flat_map(|k| [(k.a, k.b), (k.b, k.a)]).collect();
            let core = self.core(c);
            let side = |at: PinRef, fed: bool| self.walk(Start { at, other: if at == c.a { c.b } else { c.a }, cut: &cut, tag, core, fed });
            let drawn = self.drawn_side(c);
            let from = |p: PinRef| if drawn == Some(p) { Some(Feed { rated: None, neutral: false, known: true, protected: false }) } else { self.fed_from(p, &cut, c) };
            let (from_a, from_b) = (from(c.a), from(c.b));
            let neutral = [&from_a, &from_b].into_iter().flatten().any(|f| f.neutral);
            // Of two sides that seem to feed it the one the drawing tells, else the one with a protective device.
            let (from_a, from_b) = match (from_a, from_b) {
                (Some(a), Some(b)) if (a.known, a.protected) > (b.known, b.protected) => (Some(a), None),
                (Some(a), Some(b)) if (b.known, b.protected) > (a.known, a.protected) => (None, Some(b)),
                both => both,
            };
            let told = [&from_a, &from_b].into_iter().flatten().any(|f| f.known);
            let (found, of_loads) = match (from_a, from_b) {
                (Some(feed), None) => self.behind_feed(feed, core, side(c.b, true), || side(c.a, false)),
                (None, Some(feed)) => self.behind_feed(feed, core, side(c.a, true), || side(c.b, false)),
                // Where the drawing does not tell the direction, the side whose draws are known, else that draws more.
                _ => {
                    let ((a, na), (b, nb)) = (side(c.a, false), side(c.b, false));
                    let weight = |f: &Found| (f.draws.iter().any(|d| !d.bound), f.highest(|_, i| i).1);
                    let known = weight(&a).0 && weight(&b).0;
                    let (more, mut less) = if weight(&a) > weight(&b) { (a, b) } else { (b, a) };
                    let mut both = more;
                    both.against = std::mem::take(&mut less.draws);
                    // Fed from both sides it is not assumed.
                    both.assumed = !told;
                    both.undirected = known;
                    both.take(less);
                    (both, na || nb)
                }
            };
            match cores.iter_mut().find(|x| x.0 == core) {
                Some(x) => {
                    x.1.take(found);
                    x.2 |= neutral || of_loads;
                }
                None => cores.push((core, found, neutral || of_loads)),
            }
        }
        // A neutral conductor without the name of one joins the loads of all phases; the others lead to its own.
        if cores.iter().any(|c| !c.2) {
            cores.retain(|c| !c.2);
        }
        // One that only its colour tells counts where it leads to a load no other core does.
        for at in (0..cores.len()).rev().filter(|_| cores.len() > 1).collect::<Vec<_>>() {
            let elsewhere = |tag: &str| cores.iter().enumerate().any(|(i, c)| i != at && c.1.draws.iter().any(|d| d.tag == tag));
            let judged = cores[at].1.open.iter().all(|o| elsewhere(o.1) || cores.iter().enumerate().any(|(i, c)| i != at && c.1.open.contains(o)));
            if matches!(cores[at].0, Core::Named("BU" | "N")) && judged && cores[at].1.draws.iter().all(|d| elsewhere(d.tag)) {
                cores.remove(at);
            }
        }
        let mut out = Found::default();
        cores.into_iter().for_each(|c| out.take(c.1));
        out.protective = protective;
        out.returning = returning && out.is_empty() && out.against.is_empty();
        out
    }

    /// What is behind a cable fed from one side; where only a designation tells that side, with the loads of the other.
    fn behind_feed(&self, feed: Feed, core: Core<'a>, behind: (Found<'a>, bool), other: impl FnOnce() -> (Found<'a>, bool)) -> (Found<'a>, bool) {
        let mut behind = behind;
        if !feed.known {
            let other = other();
            if behind.0.is_empty() {
                behind = other;
            } else {
                behind.0.against = other.0.draws;
            }
            behind.0.assumed = true;
        }
        behind.with(core, feed.rated)
    }

    /// The conductor of a connection of a cable.
    pub fn core(&self, c: &'a Connection) -> Core<'a> {
        let net = || c.wires.first().and_then(|w| self.open.wire_net.get(&w.1)).or_else(|| self.open.pin_net.get(&(self.symbol(c.a).id, c.a.pin)));
        if c.core.is_empty() { net().map_or(Core::Named(""), |n| Core::Net(*n)) } else { Core::Named(&c.core) }
    }

    fn symbol(&self, p: PinRef) -> &'a SymbolInst {
        &self.prj.pages[p.page].symbols[p.sym]
    }

    /// The current comes from this side: a potential, or the load side of a protective device, a contactor or a
    /// switch, with the rated current of the protective device in front of it, over what else is between them.
    fn fed_from(&self, from: PinRef, cut: &Cut, c: &Connection) -> Option<Feed> {
        let own = c.wires.first().and_then(|w| self.open.wire_net.get(&w.1));
        let (mut found, mut bare): (Option<Feed>, bool) = (None, false);
        let mut seen = HashSet::new();
        let mut todo = vec![from];
        while let Some(p) = todo.pop() {
            if !seen.insert(p) {
                continue;
            }
            let s = self.symbol(p);
            #[cfg(test)]
            tests::step(1);
            let protective = is_protective(self.prj, s) && !isolates_only(self.prj, &s.tag);
            let partner = through_partner(self.prj, s, p.pin);
            let through = passes_current(self.prj, s) || protective || conductor_partner(self.prj, s, p.pin).is_some();
            let neutral = through && neutral_pole(s, p.pin);
            let line = on_line_side(s, p.pin, self.turned);
            // The outgoing neutral pole has no number: `N'`.
            let out = through && (line == Some(false) || (neutral && s.pins[p.pin].trim().ends_with('\'')));
            // On the net of the cable itself the wires tell the side ([`Search::drawn_side`]).
            let net = self.open.pin_net.get(&(s.id, p.pin)).filter(|n| Some(*n) != own);
            let supplied = net.is_some_and(|n| self.supplied.contains(n));
            if supplied || out {
                let known = supplied || neutral || self.turned.knows(s);
                let feed = found.get_or_insert(Feed { rated: None, neutral, known, protected: false });
                feed.known |= known;
                if out && protective {
                    feed.protected = true;
                    match protective_current(self.prj, &s.tag) {
                        Some(rated) => feed.rated = Some(feed.rated.map_or(rated, |x| x.max(rated))),
                        None => bare = true,
                    }
                    continue;
                }
                bare |= supplied || partner.is_none();
                if supplied {
                    continue;
                }
                todo.extend(partner.map(|pin| PinRef { pin, ..p }));
            }
            self.joints(p, cut, &mut todo);
            if crate::ratings::is_contact(self.prj, s) {
                todo.extend(beyond(self.prj, s, p));
            } else if through && line.is_none() && !neutral {
                todo.extend(partner.map(|pin| PinRef { pin, ..p }));
            }
        }
        // One way without a protective device limits nothing.
        found.map(|f| Feed { rated: f.rated.filter(|_| !bare), ..f })
    }

    /// The symbol of a phase or a plus, a cross-reference to one, or the output of a power supply: the current comes
    /// from there.
    fn feeds(&self, p: PinRef) -> bool {
        use crate::model::potentials::PotentialKind::{DcPlus, L};
        let s = self.symbol(p);
        let func = self.prj.symbol(&s.sym).map(|d| s.func(&d));
        (matches!(func, Some(Func::Potential | Func::Interruption)) && matches!(crate::potentials::net_kind(self.prj, &s.label), L | DcPlus)) || supply_output(self.prj, s, p.pin)
    }

    /// The end of the connection on whose side of its wires the potential that feeds it is drawn.
    fn drawn_side(&self, c: &Connection) -> Option<PinRef> {
        let net = *self.open.wire_net.get(&c.wires.first()?.1).filter(|n| self.supplied.contains(n))?;
        let net = &self.open.nets[net];
        let wire = c.wires.iter().find(|w| self.prj.pages[w.0].wires.iter().any(|x| x.id == w.1 && x.cable == c.cable)).or(c.wires.first())?;
        // The other pages are joined with this one by the names of potentials, which are on it too, or at interruption
        // points of another name: only for those the whole net counts.
        let on_page = |p: &PinRef| p.page == wire.0;
        let elsewhere = |p: &PinRef| on_page(p) && !self.feeds(*p) && self.prj.symbol(&self.symbol(*p).sym).is_some_and(|d| self.symbol(*p).func(&d).is_interruption());
        let of_page = (!net.pins.iter().any(elsewhere)).then(|| Net { pins: net.pins.iter().copied().filter(on_page).collect(), wires: net.wires.iter().copied().filter(|w| w.0 == wire.0).collect(), ..Default::default() });
        let net = of_page.as_ref().unwrap_or(net);
        #[cfg(test)]
        tests::step(net.pins.len() * net.wires.len());
        crate::wirenum::cut(self.prj, net, *wire)?.into_iter().flat_map(|(a, b)| [(a.clone(), b.clone()), (b, a)]).find_map(|(feeding, fed)| {
            let end = [c.a, c.b].into_iter().find(|p| feeding.contains(p) && !fed.contains(p))?;
            (feeding.iter().any(|p| self.feeds(*p)) && !fed.iter().any(|p| self.feeds(*p))).then_some(end)
        })
    }

    /// The point is on the minus of a power supply, which joins the loads of all its circuits.
    fn on_minus(&self, p: PinRef) -> bool {
        self.nl.pin_net.get(&(self.symbol(p).id, p.pin)).is_some_and(|n| self.minus.contains(n))
    }

    /// The points joined with `p` by connections not in `cut` and in a terminal.
    fn joints(&self, p: PinRef, cut: &Cut, todo: &mut Vec<PinRef>) {
        if self.on_minus(p) {
            return;
        }
        todo.extend(self.joined.next(p).iter().copied().filter(|q| !cut.contains(&(p, *q))));
        let s = self.symbol(p);
        if self.prj.symbol(&s.sym).is_some_and(|d| s.func(&d).is_feedthrough()) {
            todo.extend(others(s, p));
        }
    }

    /// What is joined with `from` over devices of every kind the current passes, whatever their feed side.
    fn flood(&self, from: PinRef, cut: &Cut) -> HashSet<PinRef> {
        let (mut seen, mut todo) = (HashSet::new(), vec![from]);
        while let Some(p) = todo.pop() {
            if !seen.insert(p) {
                continue;
            }
            #[cfg(test)]
            tests::step(1);
            self.onward_points(self.symbol(p), p, cut, &mut todo);
        }
        seen
    }

    /// The points the point `p` of the symbol `s` is joined with, over a device the current passes too.
    fn onward_points(&self, s: &SymbolInst, p: PinRef, cut: &Cut, todo: &mut Vec<PinRef>) {
        self.joints(p, cut, todo);
        if crate::ratings::is_contact(self.prj, s) {
            todo.extend(beyond(self.prj, s, p));
        } else if passes_current(self.prj, s) || is_protective(self.prj, s) || conductor_partner(self.prj, s, p.pin).is_some() {
            todo.extend(through_partner(self.prj, s, p.pin).map(|pin| PinRef { pin, ..p }));
        }
    }

    fn walk(&self, from: Start<'a, '_>) -> (Found<'a>, bool) {
        let at = from.at;
        self.walk_on(from, vec![at], HashSet::new())
    }

    /// The walk from the points `first` without those `seen`.
    fn walk_on(&self, from: Start<'a, '_>, first: Vec<PinRef>, mut seen: HashSet<PinRef>) -> (Found<'a>, bool) {
        let (mut out, mut neutral) = (Found::default(), false);
        let mut todo: Vec<(PinRef, &'a str)> = first.into_iter().map(|p| (p, from.tag)).collect();
        let (mut cables, mut boxes, mut next): (Vec<&str>, Vec<&str>, Vec<PinRef>) = (vec![from.tag], Vec::new(), Vec::new());
        // What the other end of the cable is joined with: a device no potential feeds with an end there is another
        // way to the source, not one to a load.
        let before = OnceCell::new();
        while let Some((p, by)) = todo.pop() {
            if !seen.insert(p) {
                continue;
            }
            #[cfg(test)]
            tests::step(1);
            let s = self.symbol(p);
            if is_box(s) {
                if !boxes.contains(&s.tag.as_str()) && !self.junction_box(&s.tag, by, &mut cables, &mut todo) {
                    out.open.insert((Open::Behind, &s.tag));
                }
                boxes.push(&s.tag);
                continue;
            }
            self.joints(p, from.cut, &mut next);
            let end = self.judge(s, p, by, &from, &|q| before.get_or_init(|| self.flood(from.other, from.cut)).contains(&q), &mut next);
            todo.extend(next.drain(..).map(|q| (q, by)));
            if let Some(motor) = self.behind_starter(s, p, &from).filter(|_| !matches!(end, End::Passed | End::Nothing)) {
                out.take(motor);
                continue;
            }
            match end {
                End::Passed => {}
                End::Nothing => out.signals = true,
                End::Load(d) => {
                    neutral |= neutral_pin(s, p.pin);
                    out.take(self.with_onward(s, p, d, &from));
                }
                End::Open(why) => {
                    neutral |= neutral_pin(s, p.pin);
                    out.open.insert((if s.tag.is_empty() { Open::Unrated } else { why }, &s.tag));
                }
            }
        }
        (out, neutral)
    }

    /// The draw `own` of the device of the symbol `s` entered at `p`, with what the device feeds itself.
    fn with_onward(&self, s: &'a SymbolInst, p: PinRef, own: Draw<'a>, from: &Start<'a, '_>) -> Found<'a> {
        let drawn_as_points = self.prj.symbol(&s.sym).is_some_and(|d| matches!(s.func(&d), Func::Terminal | Func::Plug(_) | Func::Connection));
        let kind = if drawn_as_points { self.inlet(s, true) } else { kind_of(self.prj, s) }.unwrap_or(FnKind::Generic);
        let alone = |own: Draw<'a>| Found { draws: vec![own], ..Default::default() };
        if neutral_pin(s, p.pin) || self.within.borrow().contains(&s.tag.as_str()) {
            return alone(own);
        }
        match Onward::of(kind) {
            Onward::Ends => alone(own),
            // The motor behind it is not known ([`Self::behind_starter`]): what it can carry at most is no load.
            Onward::Series => alone(Draw { bound: true, ..own }),
            Onward::Feeds => {
                self.within.borrow_mut().push(&s.tag);
                let mut fed = Found::default();
                let mut second_supply = false;
                let points = self.outputs(&s.tag);
                let card = points.iter().chain([&p]).any(|q| self.is_card(self.symbol(*q)));
                let connected = |q: PinRef| self.nl.pin_net.get(&(self.symbol(q).id, q.pin)).map(|&n| &self.nl.nets[n]).is_some_and(|n| !n.wires.is_empty());
                for q in points.into_iter().filter(|q| *q != p) {
                    let t = self.symbol(q);
                    let supply = card && connected(q) && supplies(point_name(t, q.pin).trim_start_matches(|c: char| c.is_ascii_digit()));
                    match self.joint(q, p, from) {
                        Joint::Same => {}
                        // An input of a card with its sensor, or a supply beside the one over this cable.
                        Joint::Supply => second_supply |= supply || !card,
                        // What feeds this supply is not told.
                        Joint::Free if supply => second_supply = true,
                        Joint::Free => fed.take(self.behind_point(q, p, from)),
                    }
                }
                self.within.borrow_mut().pop();
                let mut out = alone(own);
                if second_supply && !fed.is_empty() {
                    // Which of the supplies its loads draw from is not told.
                    out.open.insert((Open::Behind, &s.tag));
                } else {
                    out.take(fed);
                }
                out
            }
        }
    }

    /// The known loads behind a soft starter entered at `p`: their current flows through it, its rating is only a limit.
    fn behind_starter(&self, s: &'a SymbolInst, p: PinRef, from: &Start<'a, '_>) -> Option<Found<'a>> {
        if kind_of(self.prj, s) != Some(FnKind::SoftStarter) || self.within.borrow().contains(&s.tag.as_str()) {
            return None;
        }
        let pin = through_partner(self.prj, s, p.pin)?;
        self.within.borrow_mut().push(&s.tag);
        let behind = self.behind_point(PinRef { pin, ..p }, p, from);
        self.within.borrow_mut().pop();
        (!behind.draws.is_empty() && behind.open.is_empty()).then_some(behind)
    }

    /// The voltage of the circuit the cable is part of, V: of the first potential or power supply on the way back to
    /// its source, over protective devices and contacts, as [`Self::fed_from`] goes.
    fn circuit_voltage(&self, from: &Start<'a, '_>) -> Option<f32> {
        let of = self.cables.get(from.tag)?;
        *of.circuit.get_or_init(|| self.voltage_ahead(from.other, from.cut).or_else(|| self.voltage_ahead(from.at, from.cut)))
    }

    fn voltage_ahead(&self, from: PinRef, cut: &Cut) -> Option<f32> {
        use crate::model::potentials::PotentialKind::{DcPlus, L};
        let (mut seen, mut todo) = (HashSet::new(), VecDeque::from([from]));
        let mut next = Vec::new();
        while let Some(p) = todo.pop_front() {
            if !seen.insert(p) {
                continue;
            }
            #[cfg(test)]
            tests::step(1);
            let s = self.symbol(p);
            if supply_output(self.prj, s, p.pin) {
                let part = crate::ratings::rated_part(self.prj, &s.tag, FnKind::PowerSupply);
                return part.and_then(|p| crate::loads::output_voltage(&p.voltage).or_else(|| parse_voltage(&p.voltage)));
            }
            let net = self.open.pin_net.get(&(s.id, p.pin)).map(|&n| &self.open.nets[n]);
            let name = net.map(|n| crate::potentials::common_name(self.prj, n).unwrap_or(&n.name));
            if let Some(d) = name.and_then(|n| self.prj.potential(n)).filter(|d| matches!(d.kind, L | DcPlus)) {
                return parse_voltage(&d.voltage);
            }
            self.onward_points(s, p, cut, &mut next);
            todo.extend(next.drain(..));
        }
        None
    }

    /// The symbol is that of a PLC card or a point of one.
    fn is_card(&self, s: &SymbolInst) -> bool {
        let key = crate::symbols::iec_equivalent(&s.sym).unwrap_or(&s.sym);
        key.starts_with("plcbox") || matches!(kind_of(self.prj, s), Some(FnKind::PlcInput | FnKind::PlcAnalogInput | FnKind::PlcOutput | FnKind::PlcAnalogOutput))
    }

    /// The connection points of a device, over all its symbols, at which it may feed a load or take a second supply:
    /// none of its contacts, coils and inputs, no return and no protective conductor.
    fn outputs(&self, tag: &str) -> Vec<PinRef> {
        let places = self.places.get_or_init(|| {
            let mut places: HashMap<&'a str, Vec<(usize, usize)>> = HashMap::new();
            for (page, p) in self.prj.pages.iter().enumerate().filter(|(_, p)| self.prj.analysed(p)) {
                p.symbols.iter().enumerate().filter(|(_, s)| !s.tag.is_empty() && !s.is_placement()).for_each(|(sym, s)| places.entry(&s.tag).or_default().push((page, sym)));
            }
            places
        });
        let mut out = Vec::new();
        for &(page, sym) in places.get(tag).into_iter().flatten() {
            let s = &self.prj.pages[page].symbols[sym];
            let points = match self.prj.symbol(&s.sym).map(|d| s.func(&d)) {
                Some(Func::Terminal | Func::Plug(_) | Func::Connection) => true,
                Some(Func::Main { .. } | Func::Auxiliary | Func::Plc) => matches!(kind_of(self.prj, s), None | Some(FnKind::Generic | FnKind::PlcOutput | FnKind::PlcAnalogOutput)),
                Some(Func::Aux(_) | Func::Junction | Func::Interruption | Func::Potential | Func::Graphic | Func::Overview) | None => false,
            };
            let input = |pin: usize| crate::symbols::iec_equivalent(&s.sym).unwrap_or(&s.sym) == "plcbox_di8" && s.pins[pin].trim().parse::<u32>().is_ok();
            let returning = |pin: usize| neutral_pin(s, pin) || point_name(s, pin).eq_ignore_ascii_case("PE") || self.returns(PinRef { page, sym, pin });
            out.extend((0..s.pins.len()).filter(|&pin| points && !input(pin) && !returning(pin)).map(|pin| PinRef { page, sym, pin }));
        }
        out
    }

    /// What the point `q` of a device is joined with, over contacts and whatever else passes the current; `p` is the
    /// point the current enters the device at. It ends at the first source.
    fn joint(&self, q: PinRef, p: PinRef, from: &Start) -> Joint {
        let net = |p: PinRef| self.open.pin_net.get(&(self.symbol(p).id, p.pin));
        if net(q).is_some() && net(q) == net(p) {
            return Joint::Same;
        }
        let (mut seen, mut todo) = (HashSet::new(), vec![q]);
        let mut supply = false;
        while let Some(at) = todo.pop() {
            if at == p {
                return Joint::Same;
            }
            if !seen.insert(at) {
                continue;
            }
            let s = self.symbol(at);
            #[cfg(test)]
            tests::step(1);
            // Back at the end of the cable: over the same core, whose net may name the potential at its other end.
            if at == from.at {
                return Joint::Same;
            }
            if at == from.other || net(at).filter(|n| Some(*n) != net(from.at)).is_some_and(|n| self.supplied.contains(n)) {
                // The points found already may still lead to `p`; none behind the source does.
                supply = true;
                continue;
            }
            self.onward_points(s, at, from.cut, &mut todo);
        }
        if supply { Joint::Supply } else { Joint::Free }
    }

    /// The loads behind the output `q` of a device the current enters at `p`.
    fn behind_point(&self, q: PinRef, p: PinRef, from: &Start<'a, '_>) -> Found<'a> {
        let mut first = Vec::new();
        self.joints(q, from.cut, &mut first);
        self.walk_on(Start { at: q, other: p, cut: from.cut, tag: from.tag, core: from.core, fed: true }, first, HashSet::from([q])).0
    }

    /// A junction box is no load (its rating is that of its terminals): a cable ending at it carries the loads
    /// of the cables starting there, as far as the cables know their source and target (`place_installation`). Which
    /// core leads to them is not told: they count on each. Returns whether it is known which cables start there.
    fn junction_box(&self, tag: &str, by: &str, cables: &mut Vec<&'a str>, todo: &mut Vec<(PinRef, &'a str)>) -> bool {
        let end = |cable: &str, key: &str| self.defined.get(cable).and_then(|c| c.own(self.prj, key)).is_some_and(|t| t.as_ref() == tag);
        if tag.is_empty() || !end(by, "cable.target") {
            // The cable starts there: that is where it is fed.
            return !tag.is_empty() && end(by, "cable.source");
        }
        let mut known = true;
        for &t in self.boxes.get(tag).into_iter().flatten() {
            if cables.contains(&t) || end(t, "cable.target") {
                continue;
            }
            if !end(t, "cable.source") {
                known = false;
                continue;
            }
            cables.push(t);
            todo.extend(self.conns(t).iter().filter(|c| !crate::potentials::is_protective(self.prj, &c.net)).flat_map(|c| [(c.a, t), (c.b, t)]));
        }
        known
    }

    /// What the connection point `p` of the symbol `s` is for the current that comes over the cable. `before`: a point
    /// is joined with the end the current comes from. The points it goes on at are added to `next`.
    fn judge(&self, s: &'a SymbolInst, p: PinRef, by: &'a str, from: &Start<'a, '_>, before: &dyn Fn(PinRef) -> bool, next: &mut Vec<PinRef>) -> End<'a> {
        let prj = self.prj;
        match prj.symbol(&s.sym).map(|d| s.func(&d)) {
            // Passed on by [`Search::joints`]; the netlist joins what a junction or an interruption point does.
            Some(Func::Junction | Func::Interruption) => return End::Passed,
            Some(func @ (Func::Terminal | Func::Plug(_) | Func::Connection)) => match self.inlet(s, func == Func::Connection) {
                None => return End::Passed,
                Some(kind) => {
                    let name = point_name(s, p.pin);
                    return match (supplies(name) || neutral_pin(s, p.pin) || name.is_empty(), from.fed) {
                        (true, _) => self.load(s, kind, by, from),
                        // Another point of it that the supply reaches: an input or an auxiliary supply.
                        (false, true) => End::Open(Open::Unstated),
                        // No supply reaches it: the devices at both ends exchange signals or data.
                        (false, false) => End::Nothing,
                    };
                }
            },
            // Where the current comes from; a drawing without connection points of its own.
            Some(Func::Potential | Func::Graphic | Func::Overview) => return End::Nothing,
            Some(Func::Main { .. } | Func::Aux(_) | Func::Auxiliary | Func::Plc) => {}
            None => return End::Open(Open::Behind),
        }
        let kind = kind_of(prj, s).unwrap_or(FnKind::Generic);
        let partner = through_partner(prj, s, p.pin).map(|pin| PinRef { pin, ..p });
        let protective = is_protective(prj, s) && !isolates_only(prj, &s.tag);
        // The current passes a contactor, an overload relay, a switch or a meter to the load behind it.
        if protective || passes_current(prj, s) || conductor_partner(prj, s, p.pin).is_some() {
            if neutral_pole(s, p.pin) {
                return End::Nothing;
            }
            let Some(q) = partner else { return End::Open(Open::Behind) };
            // Reached at its load side: another way to the source. Where no potential tells the side, only where that
            // way leads to where the current came from.
            let back = match self.turned.faces_supply(s, p.pin) {
                Some(faces) => !faces,
                None => on_line_side(s, p.pin, self.turned) == Some(false) && before(q),
            };
            if back {
                return End::Nothing;
            }
            if protective {
                return End::Open(Open::Behind);
            }
            next.push(q);
            return End::Passed;
        }
        if crate::ratings::is_contact(prj, s) {
            next.extend(beyond(prj, s, p));
            // An electronic sensor takes its supply over the same conductors: three of them, or stated.
            let sensor = matches!(kind, FnKind::Sensor | FnKind::SensorNc) && s.pins.len() > 2;
            return match crate::ratings::consumption_at(prj, &s.tag, self.potential(from.tag)).filter(|_| sensor) {
                Some(i) => {
                    let draw = self.draw(s, by, from, i, false);
                    let own = || device_parts(prj, &s.tag).iter().find_map(|p| parse_voltage(&p.voltage).or_else(|| lowest_voltage(&p.voltage)));
                    End::Load(Draw { voltage: draw.voltage.or_else(|| self.circuit_voltage(from)).or_else(own), ..draw })
                }
                None if sensor => End::Open(Open::Unstated),
                None if s.pins.len() < 2 => End::Open(Open::Behind),
                None => End::Passed,
            };
        }
        // Reached at its output: another source, no load.
        if matches!(kind, FnKind::PowerSupply | FnKind::FrequencyConverter | FnKind::SoftStarter) && (supply_output(prj, s, p.pin) || supply_minus(prj, s, p.pin)) {
            return End::Nothing;
        }
        let key = crate::symbols::iec_equivalent(&s.sym).unwrap_or(&s.sym);
        let across = || others(s, p).any(|q| neutral_pin(s, q.pin) || self.returns(q));
        match kind {
            FnKind::MainContacts3 | FnKind::MainContacts4 | FnKind::MainContact | FnKind::Overload | FnKind::Disconnector3 | FnKind::Disconnector4 | FnKind::ResidualCurrent => End::Open(Open::Behind),
            FnKind::Breaker1 | FnKind::Breaker2 | FnKind::Breaker3 | FnKind::Breaker4 | FnKind::MotorProtection | FnKind::Fuse | FnKind::Fuse3 => End::Open(Open::Behind),
            FnKind::No | FnKind::Nc | FnKind::Changeover | FnKind::NoOnDelay | FnKind::NcOnDelay | FnKind::NoOffDelay | FnKind::NcOffDelay => End::Open(Open::Behind),
            FnKind::PushbuttonNo | FnKind::PushbuttonNc | FnKind::SwitchNo | FnKind::SwitchNc | FnKind::Sensor | FnKind::SensorNc => End::Open(Open::Behind),
            FnKind::Motor3 | FnKind::Motor1 | FnKind::Heater | FnKind::FrequencyConverter | FnKind::SoftStarter | FnKind::PowerSupply | FnKind::Transformer | FnKind::SocketOutlet => self.load(s, kind, by, from),
            FnKind::MotorDc | FnKind::Valve | FnKind::Brake | FnKind::Actuator | FnKind::Signal | FnKind::Coil | FnKind::Transmitter => self.load(s, kind, by, from),
            FnKind::Battery | FnKind::PvGenerator => self.load(s, kind, by, from),
            // Of the fluid and process functions only what has a drive or a coil of its own is wired.
            FnKind::DirectionalValve | FnKind::Cylinder | FnKind::Pump | FnKind::FluidComponent => self.load(s, kind, by, from),
            // An arrester conducts only an overvoltage; the current of a thermistor and of the secondary of a current
            // transformer comes from the device that measures.
            FnKind::SurgeProtection | FnKind::Thermistor | FnKind::CurrentTransformer => End::Nothing,
            // An input takes the signal of a sensor, some mA; an output is a source.
            FnKind::PlcInput | FnKind::PlcAnalogInput | FnKind::PlcOutput | FnKind::PlcAnalogOutput => End::Nothing,
            FnKind::Terminal | FnKind::PlugPin => End::Passed,
            FnKind::Meter if AMMETERS.contains(&key) => {
                next.extend(others(s, p));
                End::Passed
            }
            // Across the supply it measures the voltage.
            FnKind::Meter if across() => End::Nothing,
            FnKind::Meter => End::Open(Open::Behind),
            // The points of a card for its signals; at the others it is supplied.
            FnKind::Generic if key.starts_with("plcbox") && s.pins.get(p.pin).is_some_and(|x| x.trim().parse::<u32>().is_ok()) => End::Nothing,
            FnKind::Generic if key == "earth_electrode" || (SUPPRESSORS.contains(&key) && others(s, p).any(|q| self.returns(q))) => End::Nothing,
            FnKind::Generic if IN_SERIES.contains(&key) && s.pins.len() == 2 && !others(s, p).any(|q| self.returns(q)) => {
                next.extend(others(s, p));
                End::Passed
            }
            FnKind::Generic => self.load(s, kind, by, from),
        }
    }

    /// The kind of load a device is that is drawn as its terminals, plug pins or connection points (`own`: as the
    /// latter, which are no connector). None for a connector, a terminal strip and what only switches or protects.
    fn inlet(&self, s: &SymbolInst, own: bool) -> Option<FnKind> {
        let load = |k: &FnKind| crate::ratings::draws_from_mains(*k) || crate::ratings::draws_control(*k) || matches!(k, FnKind::Battery | FnKind::PvGenerator);
        let other = |k: &FnKind| matches!(k, FnKind::Generic | FnKind::Meter | FnKind::Transmitter | FnKind::DirectionalValve | FnKind::Cylinder | FnKind::Pump | FnKind::FluidComponent);
        let parts = device_parts(self.prj, &s.tag);
        let kinds: Vec<FnKind> = parts.iter().flat_map(|p| p.functions.iter().map(|f| f.kind)).collect();
        if !own && kinds.iter().any(|k| matches!(k, FnKind::Terminal | FnKind::PlugPin)) {
            return None;
        }
        kinds.iter().find(|k| load(k)).or_else(|| kinds.iter().find(|k| other(k))).copied().or(own.then_some(FnKind::Generic))
    }

    /// The connection point is on a return conductor: the neutral, the minus, the protective conductor.
    fn returns(&self, p: PinRef) -> bool {
        use crate::model::potentials::PotentialKind::{DcMinus, Pe, N};
        self.on_minus(p) || self.nl.pin_net.get(&(self.symbol(p).id, p.pin)).map(|&n| &self.nl.nets[n]).is_some_and(|n| matches!(crate::potentials::net_kind(self.prj, crate::potentials::common_name(self.prj, n).unwrap_or(&n.name)), N | DcMinus | Pe))
    }

    /// The phases a device is connected to: as the potentials tell, else three where three of its conductors are live.
    fn phases(&self, tag: &str) -> usize {
        let mains = self.mains.get_or_init(|| crate::electrical::mains(self.prj, self.nl));
        let mut live = BTreeSet::new();
        debug_assert!(crate::ratings::device_symbols_kept(self.prj), "every load goes through all symbols");
        for s in crate::ratings::placed_symbols(self.prj, tag) {
            for (i, pin) in s.pins.iter().enumerate() {
                let Some(&n) = self.nl.pin_net.get(&(s.id, i)) else { continue };
                let net = &self.nl.nets[n];
                let returning = neutral_pin(s, i) || pin.trim().eq_ignore_ascii_case("PE") || {
                    use crate::model::potentials::PotentialKind::{DcMinus, Pe, N};
                    matches!(crate::potentials::net_kind(self.prj, crate::potentials::common_name(self.prj, net).unwrap_or(&net.name)), N | DcMinus | Pe)
                };
                if !returning && (net.pins.len() > 1 || !net.wires.is_empty()) {
                    live.insert(n);
                }
            }
        }
        let known: BTreeSet<&String> = live.iter().filter_map(|n| mains.get(n)).collect();
        if known.is_empty() && live.len() == 3 { 3 } else { known.len() }
    }

    fn draw(&self, s: &'a SymbolInst, by: &'a str, from: &Start<'a, '_>, current: f32, bound: bool) -> Draw<'a> {
        Draw { tag: &s.tag, current, voltage: self.potential(from.tag), outlet: false, bound, source: false, by, cores: BTreeSet::from([from.core]) }
    }

    /// What the device of the symbol `s` draws: as its data state it, else what it can carry at most.
    fn load(&self, s: &'a SymbolInst, kind: FnKind, by: &'a str, from: &Start<'a, '_>) -> End<'a> {
        let prj = self.prj;
        let mains = crate::ratings::draws_from_mains(kind);
        if s.tag.is_empty() {
            return End::Open(Open::Unrated);
        }
        // The parts providing the function at the cable (the motor operator on a
        // circuit breaker, not the breaker), all parts if none does.
        let parts = device_parts(prj, &s.tag);
        let provides = |p: &Part| kind != FnKind::Generic && p.functions.iter().any(|f| f.kind == kind);
        let any = parts.iter().any(|p| provides(p));
        let own = OwnRatings::of(prj, &s.tag, kind);
        // A device without parts by the ratings set for it.
        let bare = own.on(None).filter(|_| parts.is_empty());
        let chosen: Vec<Cow<Part>> = parts.into_iter().filter(|p| !any || provides(p)).filter_map(|p| own.on(Some(p))).chain(bare).collect();
        let potential = self.potential(from.tag);
        let phases = if crate::ratings::draws_control(kind) { 0 } else { self.phases(&s.tag) };
        let volts = |p: &Part| parse_voltage(&p.voltage).or_else(|| lowest_voltage(&p.voltage));
        // By the power set for the device; a heater draws its power at its voltage, on three phases it is less.
        let by_power = |p: &Part| own.power.is_some() || (kind == FnKind::Heater && parse_voltage(&p.voltage).is_some()) || (kind == FnKind::Generic && potential.is_some());
        let rated = |p: &Part| crate::ratings::stated_current(p).or_else(|| crate::ratings::current_of(prj, p, kind, potential, phases >= 3).filter(|_| by_power(p)));
        let highest = chosen.iter().filter_map(|p| Some((rated(p)?, volts(p)))).reduce(|a, b| if b.0 > a.0 { b } else { a });
        // A converter or a store on a side that is not known to be fed may be the source: it gives no more than its rating.
        let source = !from.fed && matches!(kind, FnKind::PowerSupply | FnKind::Transformer | FnKind::FrequencyConverter | FnKind::SoftStarter);
        // The rated current of a power supply is that of its output: at its input the one of its power.
        let supply = matches!(kind, FnKind::PowerSupply | FnKind::Transformer);
        let u = potential.unwrap_or_else(|| prj.electrical.supply.u0());
        let line = if phases >= 2 { prj.electrical.supply.voltage } else { u };
        // An inverter with the connection points of one side only: its rating is that of this side.
        let one_sided = |p: &Part| p.functions.iter().any(|f| f.kind == kind && !f.pins.is_empty() && f.pins.split_whitespace().all(|x| ["L", "L1", "L2", "L3", "N", "PE"].contains(&x)));
        let input = chosen.iter().filter(|p| supply && !source && u > 60.0 && !one_sided(p)).filter_map(|p| crate::ratings::input_current(p, kind, line, phases >= 3)).reduce(f32::max);
        // What a device of the control voltage draws, not what its contacts carry.
        // The voltage of a part with a coil may be that of its contacts.
        let contacts = kind == FnKind::Coil || chosen.iter().any(|p| p.functions.iter().any(|f| f.kind == FnKind::Coil));
        let coil = contacts || matches!(kind, FnKind::Valve | FnKind::Brake);
        let own_voltage = crate::ratings::coil_voltage(prj, &s.tag).filter(|_| coil).or(potential).or_else(|| if mains { None } else { self.circuit_voltage(from) }).or_else(|| chosen.iter().filter(|p| !contacts || of_coil_alone(p)).find_map(|p| volts(p)));
        let drawn = if mains { None } else { crate::ratings::draws_at(prj, &s.tag, kind, own_voltage).or_else(|| crate::ratings::consumption_at(prj, &s.tag, own_voltage)) };
        if !mains && drawn.is_none() && own_voltage.is_none() && crate::ratings::draws_at(prj, &s.tag, kind, Some(1.0)).is_some() {
            return End::Open(Open::Voltage);
        }
        let outlet = kind == FnKind::SocketOutlet;
        let (current, voltage, bound) = match (highest, drawn.or(input)) {
            (_, Some(i)) => (i, if mains { Some(line) } else { own_voltage }, false),
            (Some((i, own)), None) => (i, if supply { Some(u) } else { own }, !outlet && (supply || source || !mains)),
            (None, None) => return End::Open(if mains { Open::Unrated } else { Open::Unstated }),
        };
        // A part for several voltages (`3 x 230/400 V`): that of the phases it is connected to.
        let voltage = voltage.or((phases > 0 && chosen.iter().any(|p| !p.voltage.trim().is_empty())).then_some(line));
        End::Load(Draw { voltage, outlet, bound, source, ..self.draw(s, by, from, current, bound) })
    }

    /// The voltage of the first potential on the cable `tag` that states one.
    pub fn potential(&self, tag: &str) -> Option<f32> {
        let of = self.cables.get(tag)?;
        *of.potential.get_or_init(|| of.conns.iter().find_map(|c| self.prj.potential(&c.net).and_then(|d| parse_voltage(&d.voltage))))
    }

    /// The connections of the cable `tag`.
    pub fn conns(&self, tag: &str) -> &[&'a Connection] {
        let on: &[&'a Connection] = self.cables.get(tag).map_or(&[], |of| &of.conns);
        #[cfg(test)]
        tests::step(on.len());
        on
    }

    /// How many cores of the cable `tag` are connected, the protective conductor left out.
    pub fn live_cores(&self, tag: &str) -> usize {
        let count = |of: &OfCable<'a>| of.conns.iter().filter(|c| !crate::potentials::is_protective(self.prj, &c.net)).map(|c| self.core(c)).collect::<BTreeSet<Core>>().len();
        self.cables.get(tag).map_or(0, |of| *of.cores.get_or_init(|| count(of)))
    }
}

/// The connection points the current goes on to in a contact: the numbered partner of a pole (1 → 2, 3 → 4), so that
/// the poles of a switch stay apart. All others for a changeover contact, a sensor (its numbers name no poles) and
/// where the designations tell none.
fn beyond(prj: &Project, s: &SymbolInst, p: PinRef) -> Vec<PinRef> {
    let changeover = prj.symbol(&s.sym).is_some_and(|d| s.func(&d) == Func::Aux(ContactKind::Changeover));
    let joined = changeover || matches!(kind_of(prj, s), Some(FnKind::Changeover | FnKind::Sensor | FnKind::SensorNc));
    match partner_pin(s, p.pin).filter(|_| !joined && s.pins.len() > 2) {
        Some(pin) => vec![PinRef { pin, ..p }],
        None => others(s, p).collect(),
    }
}

/// The voltage of a contactor that cannot be that of its contacts: main contacts are not made for 24 V.
fn of_coil_alone(p: &Part) -> bool {
    let main = |k: FnKind| matches!(k, FnKind::MainContact | FnKind::MainContacts3 | FnKind::MainContacts4);
    p.functions.iter().any(|f| main(f.kind)) && parse_voltage(&p.voltage).is_some_and(|u| [12.0, 24.0, 48.0].contains(&u))
}

/// The other connection points of the symbol of `p`.
fn others(s: &SymbolInst, p: PinRef) -> impl Iterator<Item = PinRef> {
    (0..s.pins.len()).filter(move |i| *i != p.pin).map(move |pin| PinRef { pin, ..p })
}

#[cfg(test)]
mod tests;
