//! The loads a cable carries: what hangs on the side of each core the current flows to, over
//! terminals, further cables, contacts, contactors, relays and switches, with the core it was found on.

use super::*;
use super::joined::{neutral_pole, Joined};

/// A load behind a cable.
#[derive(Clone, Debug)]
pub(super) struct Draw<'a> {
    pub tag: &'a str,
    /// A.
    pub current: f32,
    pub voltage: Option<f32>,
    /// It runs with the others and is added; else the current is only what the device can carry (a socket outlet, the
    /// contacts of a relay): the largest of them counts.
    pub added: bool,
    /// A socket outlet: the protective device in front limits what it adds to the others.
    pub outlet: bool,
    /// The current is not what it draws but what its contacts carry, or what a source gives at most: what flows is
    /// not known, and not more.
    pub bound: bool,
    /// It may be the source of the cable, not a load.
    pub source: bool,
    /// The cable that ends at it: the cable itself, or one behind a junction box.
    pub by: &'a str,
    /// The cores of the cable that lead to it.
    pub cores: BTreeSet<&'a str>,
}

/// What the walk behind a cable finds.
#[derive(Clone, Debug, Default)]
pub(super) struct Found<'a> {
    pub draws: Vec<Draw<'a>>,
    /// A load whose parts state no rated current.
    pub silent: Option<&'a str>,
    /// A protective device it feeds: the loads behind it are not followed.
    pub device: Option<&'a str>,
    /// A load of the control voltage whose parts do not state what it draws.
    pub unstated: Option<&'a str>,
    /// Loads on both sides, and the drawing does not tell which of them the cable feeds.
    pub undirected: bool,
    /// The rated current of the protective device in front of a core, A.
    pub ahead: BTreeMap<&'a str, f32>,
}

impl<'a> Found<'a> {
    /// The draws that count on the core with the highest `value(draw, current)` together, each with the current it
    /// counts with, and that value: all that run at once and the largest of the others. A socket outlet adds no more
    /// than the protective device in front leaves beside the loads that are added; those are never limited.
    pub fn highest(&self, value: impl Fn(&Draw<'a>, f32) -> f32) -> (Vec<(&Draw<'a>, f32)>, f32) {
        let cores: BTreeSet<&str> = self.draws.iter().flat_map(|d| d.cores.iter().copied()).collect();
        let mut out = (Vec::new(), 0.0);
        for core in cores {
            let on = |added: bool| self.draws.iter().filter(move |d| d.added == added && d.cores.contains(core));
            let mut counted: Vec<(&Draw, f32)> = on(true).map(|d| (d, d.current)).collect();
            let fixed: f32 = counted.iter().map(|x| x.1).sum();
            let left = self.ahead.get(core).map(|rated| (rated - fixed).max(0.0));
            let limited = |d: &Draw| left.filter(|_| d.outlet).map_or(d.current, |left| d.current.min(left));
            counted.extend(on(false).map(|d| (d, limited(d))).filter(|x| x.1 > 0.0).reduce(|a, b| if value(b.0, b.1) > value(a.0, a.1) { b } else { a }));
            let sum: f32 = counted.iter().map(|(d, i)| value(d, *i)).sum();
            if out.0.is_empty() || sum > out.1 {
                out = (counted, sum);
            }
        }
        out
    }

    fn take(&mut self, other: Found<'a>) {
        self.silent = self.silent.or(other.silent);
        self.device = self.device.or(other.device);
        self.unstated = self.unstated.or(other.unstated);
        self.undirected |= other.undirected;
        self.ahead.extend(other.ahead);
        for d in other.draws {
            // One device reached twice (a reversing pair, star-delta, several cores) counts once on a core.
            match self.draws.iter_mut().find(|x| x.tag == d.tag) {
                Some(x) => x.cores.extend(d.cores),
                None => self.draws.push(d),
            }
        }
    }
}

/// Where the current comes from.
struct Feed {
    /// The rated current of the protective device, A.
    rated: Option<f32>,
    /// The neutral pole of a switch or a device: the conductor is the neutral one.
    neutral: bool,
}

/// The walk behind a side with whether it met the neutral connection point of a load.
trait With<'a> {
    fn with(self, core: &'a str, rated: Option<f32>) -> Self;
}

impl<'a> With<'a> for (Found<'a>, bool) {
    fn with(mut self, core: &'a str, rated: Option<f32>) -> Self {
        self.0.ahead.extend(rated.map(|r| (core, r)));
        self
    }
}

/// The connection point of a load for the neutral conductor: "N", "ACin-N".
fn neutral_pin(s: &SymbolInst, pin: usize) -> bool {
    neutral_pole(s, pin) || s.pins.get(pin).is_some_and(|x| x.trim().ends_with("-N"))
}

pub(super) struct Search<'a> {
    prj: &'a Project,
    conns: &'a [Connection],
    joined: &'a Joined<'a>,
    turned: &'a FeedSides,
    /// The connections as they are drawn, without bridges.
    open: &'a Netlist,
    /// The nets of `open` a phase or a plus is drawn on.
    supplied: HashSet<usize>,
}

/// The connections of one core between the same points: the walk behind the cable does not go back over them.
type Cut = HashSet<(PinRef, PinRef)>;

impl<'a> Search<'a> {
    pub fn new(prj: &'a Project, conns: &'a [Connection], joined: &'a Joined<'a>, turned: &'a FeedSides, open: &'a Netlist) -> Search<'a> {
        let mut out = Search { prj, conns, joined, turned, open, supplied: HashSet::new() };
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
            [&c.net, &c.potential].iter().any(|n| matches!(crate::potentials::net_kind(prj, n), N | DcMinus))
        };
        let mut starts: Vec<&'a Connection> = live.iter().copied().filter(|c| !returns(c)).collect();
        if starts.is_empty() {
            starts = live;
        }
        let mut cores: Vec<(&'a str, Found<'a>, bool)> = Vec::new();
        for c in &starts {
            let cut: Cut = on.iter().filter(|k| [(c.a, c.b), (c.b, c.a)].contains(&(k.a, k.b))).flat_map(|k| [(k.a, k.b), (k.b, k.a)]).collect();
            let side = |from: PinRef, fed: bool| self.walk(from, &cut, tag, &c.core, fed);
            let drawn = self.drawn_side(c);
            let from = |p: PinRef| if drawn == Some(p) { Some(Feed { rated: None, neutral: false }) } else { self.fed_from(p, &cut, c) };
            let (from_a, from_b) = (from(c.a), from(c.b));
            let neutral = [&from_a, &from_b].into_iter().flatten().any(|f| f.neutral);
            let (found, of_loads) = match (from_a, from_b) {
                (Some(feed), None) => side(c.b, true).with(&c.core, feed.rated),
                (None, Some(feed)) => side(c.a, true).with(&c.core, feed.rated),
                // Where the drawing does not tell the direction, the side whose draws are known, else that draws more.
                _ => {
                    let ((a, na), (b, nb)) = (side(c.a, false), side(c.b, false));
                    let weight = |f: &Found| (f.draws.iter().any(|d| !d.bound), f.highest(|_, i| i).1);
                    let known = weight(&a).0 && weight(&b).0;
                    let (more, mut less) = if weight(&a) > weight(&b) { (a, b) } else { (b, a) };
                    less.draws.clear();
                    let mut both = more;
                    both.undirected = known;
                    both.take(less);
                    (both, na || nb)
                }
            };
            match cores.iter_mut().find(|x| x.0 == c.core) {
                Some(x) => {
                    x.1.take(found);
                    x.2 |= neutral || of_loads;
                }
                None => cores.push((&c.core, found, neutral || of_loads)),
            }
        }
        // A neutral conductor without the name of one joins the loads of all phases; the others lead to its own.
        if cores.iter().any(|c| !c.2) {
            cores.retain(|c| !c.2);
        }
        // One that only its colour tells counts where it leads to a load no other core does.
        for at in (0..cores.len()).rev().filter(|_| cores.len() > 1).collect::<Vec<_>>() {
            let elsewhere = |tag: &str| cores.iter().enumerate().any(|(i, c)| i != at && c.1.draws.iter().any(|d| d.tag == tag));
            if matches!(cores[at].0, "BU" | "N") && cores[at].1.draws.iter().all(|d| elsewhere(d.tag)) {
                cores.remove(at);
            }
        }
        let mut out = Found::default();
        cores.into_iter().for_each(|c| out.take(c.1));
        out
    }

    /// The current comes from this side: a potential, or the load side of a protective device (with its rated current),
    /// a contactor or a switch.
    fn fed_from(&self, from: PinRef, cut: &Cut, c: &Connection) -> Option<Feed> {
        let own = c.wires.first().and_then(|w| self.open.wire_net.get(&w.1));
        let mut seen = HashSet::new();
        let mut todo = vec![from];
        while let Some(p) = todo.pop() {
            if !seen.insert(p) {
                continue;
            }
            let s = &self.prj.pages[p.page].symbols[p.sym];
            let through = passes_current(self.prj, s) || is_protective(self.prj, s) || conductor_partner(self.prj, s, p.pin).is_some();
            // The outgoing neutral pole has no number: `N'`.
            let out = on_line_side(s, p.pin, self.turned) == Some(false) || (neutral_pole(s, p.pin) && s.pins[p.pin].trim().ends_with('\''));
            // On the net of the cable itself the wires tell the side ([`Search::drawn_side`]).
            let net = self.open.pin_net.get(&(s.id, p.pin)).filter(|n| Some(*n) != own);
            if net.is_some_and(|n| self.supplied.contains(n)) || (through && out) {
                return Some(Feed { rated: protective_current(self.prj, &s.tag).filter(|_| is_protective(self.prj, s)), neutral: through && neutral_pole(s, p.pin) });
            }
            self.joints(p, cut, &mut todo);
            if crate::ratings::is_contact(self.prj, s) {
                todo.extend((0..s.pins.len()).filter(|i| *i != p.pin).map(|pin| PinRef { pin, ..p }));
            }
        }
        None
    }

    /// The symbol of a phase or a plus, or a cross-reference to one: the current comes from there.
    fn feeds(&self, p: PinRef) -> bool {
        use crate::model::potentials::PotentialKind::{DcPlus, L};
        let s = &self.prj.pages[p.page].symbols[p.sym];
        let func = self.prj.symbol(&s.sym).map(|d| s.func(&d));
        matches!(func, Some(Func::Potential | Func::Interruption)) && matches!(crate::potentials::net_kind(self.prj, &s.label), L | DcPlus)
    }

    /// The end of the connection on whose side of its wires the potential that feeds it is drawn.
    fn drawn_side(&self, c: &Connection) -> Option<PinRef> {
        let net = *self.open.wire_net.get(&c.wires.first()?.1).filter(|n| self.supplied.contains(n))?;
        let net = &self.open.nets[net];
        let wire = c.wires.iter().find(|w| self.prj.pages[w.0].wires.iter().any(|x| x.id == w.1 && x.cable == c.cable)).or(c.wires.first())?;
        crate::wirenum::cut(self.prj, net, *wire)?.into_iter().flat_map(|(a, b)| [(a.clone(), b.clone()), (b, a)]).find_map(|(feeding, fed)| {
            let end = [c.a, c.b].into_iter().find(|p| feeding.contains(p) && !fed.contains(p))?;
            (feeding.iter().any(|p| self.feeds(*p)) && !fed.iter().any(|p| self.feeds(*p))).then_some(end)
        })
    }

    /// The points joined with `p` by connections not in `cut` and in a terminal.
    fn joints(&self, p: PinRef, cut: &Cut, todo: &mut Vec<PinRef>) {
        todo.extend(self.joined.next(p).iter().copied().filter(|q| !cut.contains(&(p, *q))));
        let s = &self.prj.pages[p.page].symbols[p.sym];
        if self.prj.symbol(&s.sym).is_some_and(|d| s.func(&d).is_feedthrough()) {
            todo.extend((0..s.pins.len()).filter(|i| *i != p.pin).map(|pin| PinRef { pin, ..p }));
        }
    }

    fn walk(&self, from: PinRef, cut: &Cut, tag: &'a str, core: &'a str, fed: bool) -> (Found<'a>, bool) {
        let prj = self.prj;
        let (mut out, mut neutral) = (Found::default(), false);
        let mut seen: HashSet<PinRef> = HashSet::new();
        let mut todo: Vec<(PinRef, &'a str)> = vec![(from, tag)];
        let (mut cables, mut boxes, mut next): (Vec<&str>, Vec<&str>, Vec<PinRef>) = (vec![tag], Vec::new(), Vec::new());
        let end = |tag: &str, key: &str| prj.cables.iter().find(|c| c.tag == tag).and_then(|c| c.own(prj, key)).map(|v| v.into_owned());
        while let Some((p, by)) = todo.pop() {
            if !seen.insert(p) {
                continue;
            }
            let s = &prj.pages[p.page].symbols[p.sym];
            // A junction box is no load (its rating is that of its terminals): a cable ending at it carries the loads
            // of the cables starting there, as far as the cables know their source and target
            // (`place_installation`; a cable drawn in the schematic passes on none). Which core leads to them is not
            // told: they count on each.
            if matches!(s.sym.as_str(), "jbox" | "jbox3" | "inst_junction") {
                if s.tag.is_empty() || end(by, "cable.target").as_deref() != Some(s.tag.as_str()) || boxes.contains(&s.tag.as_str()) {
                    continue;
                }
                boxes.push(&s.tag);
                let at_box = |c: &&'a Connection| [c.a, c.b].iter().any(|q| prj.pages[q.page].symbols[q.sym].tag == s.tag);
                let leaving: Vec<&'a str> = self.conns.iter().filter(at_box).map(|c| c.cable.as_str()).filter(|t| !t.is_empty()).collect();
                for t in leaving {
                    if cables.contains(&t) || end(t, "cable.source").as_deref() != Some(s.tag.as_str()) {
                        continue;
                    }
                    cables.push(t);
                    todo.extend(self.conns.iter().filter(|c| c.cable == t && !crate::potentials::is_protective(prj, &c.net)).flat_map(|c| [(c.a, t), (c.b, t)]));
                }
                continue;
            }
            self.joints(p, cut, &mut next);
            // The current passes a contactor, an overload relay or a switch to the load behind it.
            let line = on_line_side(s, p.pin, self.turned);
            let passes = passes_current(prj, s) || conductor_partner(prj, s, p.pin).is_some();
            if passes {
                next.extend(through_partner(prj, s, p.pin).filter(|_| line != Some(false) && !neutral_pole(s, p.pin)).map(|pin| PinRef { pin, ..p }));
            }
            let contact = !passes && crate::ratings::is_contact(prj, s);
            if contact {
                next.extend((0..s.pins.len()).filter(|i| *i != p.pin).map(|pin| PinRef { pin, ..p }));
            }
            todo.extend(next.drain(..).map(|q| (q, by)));
            if passes || contact {
                continue;
            }
            if is_protective(prj, s) {
                if line == Some(true) {
                    out.device.get_or_insert(&s.tag);
                }
                continue;
            }
            let func = prj.symbol(&s.sym).map(|d| s.func(&d));
            let measuring = matches!(kind_of(prj, s), Some(FnKind::Meter | FnKind::CurrentTransformer));
            if measuring || func.is_some_and(|f| f.is_feedthrough() || !f.has_tag()) || out.draws.iter().any(|d| d.tag == s.tag) {
                continue;
            }
            neutral |= neutral_pin(s, p.pin);
            self.load(s, tag, by, core, fed, &mut out);
        }
        (out, neutral)
    }

    /// Adds what the device of the symbol `s` draws.
    fn load(&self, s: &'a SymbolInst, tag: &str, by: &'a str, core: &'a str, fed: bool, out: &mut Found<'a>) {
        let prj = self.prj;
        // The parts providing the function at the cable (the motor operator on a
        // circuit breaker, not the breaker), all parts if none does.
        let parts = device_parts(prj, &s.tag);
        let kind = kind_of(prj, s);
        let provides = |p: &Part| kind.is_some_and(|k| p.functions.iter().any(|f| f.kind == k));
        let any = parts.iter().any(|p| provides(p));
        let own = OwnRatings::of(prj, &s.tag, kind.unwrap_or(FnKind::Generic));
        // A device without parts by the ratings set for it.
        let bare = own.on(None).filter(|_| parts.is_empty());
        let chosen: Vec<Cow<Part>> = parts.into_iter().filter(|p| !any || provides(p)).filter_map(|p| own.on(Some(p))).chain(bare).collect();
        let potential = self.potential(tag);
        // By the power set for the device; a heater draws its power at its voltage, on three phases it is less.
        let by_power = |p: &Part| own.power.is_some() || (kind == Some(FnKind::Heater) && parse_voltage(&p.voltage).is_some());
        let rated = |p: &Part| crate::protection::stated_current(p).or_else(|| kind.filter(|_| by_power(p)).and_then(|k| crate::ratings::current_of(prj, p, k, potential)));
        let mains = kind.is_some_and(crate::ratings::draws_from_mains);
        let highest = chosen.iter().filter_map(|p| Some((rated(p)?, parse_voltage(&p.voltage)))).reduce(|a, b| if b.0 > a.0 { b } else { a });
        // What a device of the control voltage draws, not what its contacts carry.
        let own_voltage = potential.or_else(|| chosen.iter().find_map(|p| parse_voltage(&p.voltage)));
        let drawn = kind.filter(|_| !mains).and_then(|k| crate::ratings::draws_at(prj, &s.tag, k, own_voltage));
        // A converter on a side that is not known to be fed may be the source: it gives no more than its rating.
        let source = !fed && matches!(kind, Some(FnKind::PowerSupply | FnKind::Transformer | FnKind::FrequencyConverter | FnKind::SoftStarter));
        // The rated current of a power supply is that of its output: at its input the one of its power.
        let supply = matches!(kind, Some(FnKind::PowerSupply | FnKind::Transformer));
        let u = potential.unwrap_or_else(|| prj.electrical.supply.u0());
        let input = kind.filter(|_| supply && !source && u > 60.0).and_then(|k| chosen.iter().filter_map(|p| crate::loads::demand(p, k, u, false)).map(|x| x.1 / u).reduce(f32::max));
        let outlet = kind == Some(FnKind::SocketOutlet);
        let (current, voltage, added, bound) = match (highest, drawn.or(input)) {
            (_, Some(i)) => (i, if mains { Some(u) } else { own_voltage }, true, false),
            (Some((i, own)), None) => (i, if supply { Some(u) } else { own }, mains && !outlet && !supply && !source, !outlet && (supply || source || !mains)),
            (None, None) => {
                if mains {
                    out.silent.get_or_insert(&s.tag);
                } else if kind.is_some_and(crate::ratings::draws_control) {
                    out.unstated.get_or_insert(&s.tag);
                }
                return;
            }
        };
        out.draws.push(Draw { tag: &s.tag, current, voltage, added, outlet, bound, source, by, cores: BTreeSet::from([core]) });
    }

    /// The voltage of the first potential on the cable `tag` that states one.
    pub fn potential(&self, tag: &str) -> Option<f32> {
        self.conns.iter().filter(|c| c.cable == tag).find_map(|c| self.prj.potential(&c.net).and_then(|d| parse_voltage(&d.voltage)))
    }
}
