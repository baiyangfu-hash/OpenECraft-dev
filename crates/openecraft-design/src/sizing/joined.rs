//! The connection points joined with each other by connections, jumpers and terminals, neutral
//! and minus conductors left out.

use super::*;

/// The neutral pole of a switch or residual current device ("N", "N'").
pub(super) fn neutral_pole(s: &SymbolInst, pin: usize) -> bool {
    s.pins.get(pin).is_some_and(|x| x.trim().trim_end_matches('\'').eq_ignore_ascii_case("n"))
}

pub(super) struct Joined<'a> {
    prj: &'a Project,
    ends: HashMap<PinRef, Vec<PinRef>>,
    /// The cable each wire names, and the cables with a drawn or assigned connection.
    named: HashMap<(usize, u64), &'a str>,
    drawn: HashSet<&'a str>,
    turned: &'a FeedSides,
}

impl<'a> Joined<'a> {
    pub fn new(prj: &'a Project, conns: &[Connection], turned: &'a FeedSides) -> Joined<'a> {
        let mut ends: HashMap<PinRef, Vec<PinRef>> = HashMap::new();
        // The neutral and the minus join every circuit: they do not lead to the loads of a cable.
        use crate::model::potentials::PotentialKind::{DcMinus, N};
        let neutral = |name: &str| matches!(crate::potentials::net_kind(prj, name), N | DcMinus);
        for k in conns.iter().filter(|k| !neutral(&k.net) && !neutral(&k.potential)) {
            ends.entry(k.a).or_default().push(k.b);
            ends.entry(k.b).or_default().push(k.a);
        }
        let wires = prj.pages.iter().enumerate().flat_map(|(pi, p)| p.wires.iter().map(move |w| (pi, w)));
        let named: HashMap<(usize, u64), &str> = wires.filter(|(_, w)| !w.cable.is_empty()).map(|(pi, w)| ((pi, w.id), w.cable.as_str())).collect();
        let rows = prj.cables.iter().filter(|c| c.core_rows.iter().any(|r| r.connection.is_some())).map(|c| c.tag.as_str());
        let drawn = named.values().copied().chain(rows).collect();
        Joined { prj, ends, named, drawn, turned }
    }

    /// The drawing does not tell which connections the cable `tag` has (`on`: those it is taken to
    /// have): a wire or a row of its cores names one and no connection does, or theirs run over wires of another cable.
    pub fn untraced(&self, tag: &str, on: &[&Connection]) -> bool {
        let other = |w: &(usize, u64)| self.named.get(w).is_some_and(|c| *c != tag);
        if on.is_empty() { self.drawn.contains(tag) } else { on.iter().filter(|k| !crate::potentials::is_protective(self.prj, &k.net)).any(|k| k.wires.iter().any(other)) }
    }

    /// The connection points a connection leads to from `p`.
    pub fn next(&self, p: PinRef) -> &[PinRef] {
        self.ends.get(&p).map_or(&[], |v| v)
    }

    /// The connection points joined with `from`, itself left out and those of `seen`, which it extends.
    pub fn reach(&self, from: PinRef, seen: &mut HashSet<PinRef>) -> Vec<PinRef> {
        let mut out = Vec::new();
        let mut todo = vec![from];
        while let Some(p) = todo.pop() {
            if !seen.insert(p) {
                continue;
            }
            if p != from {
                out.push(p);
            }
            todo.extend(self.ends.get(&p).into_iter().flatten());
            let s = &self.prj.pages[p.page].symbols[p.sym];
            if self.prj.symbol(&s.sym).is_some_and(|d| s.func(&d).is_feedthrough()) {
                todo.extend((0..s.pins.len()).map(|pin| PinRef { pin, ..p }));
            }
        }
        out
    }

    /// A protective device or a load of the mains joined with the ends of a cable, whose connections are
    /// `on`, over terminals, contactors and switches.
    pub fn load_of(&self, on: &[&Connection]) -> Option<String> {
        let mut seen = HashSet::new();
        let mut todo: Vec<PinRef> = on.iter().filter(|c| !crate::potentials::is_protective(self.prj, &c.net)).map(|c| c.a).collect();
        while let Some(from) = todo.pop() {
            for p in self.reach(from, &mut seen) {
                let s = &self.prj.pages[p.page].symbols[p.sym];
                let line = on_line_side(s, p.pin, self.turned) != Some(false);
                if passes_current(self.prj, s) || conductor_partner(self.prj, s, p.pin).is_some() {
                    todo.extend(through_partner(self.prj, s, p.pin).filter(|_| line && !neutral_pole(s, p.pin)).map(|pin| PinRef { pin, ..p }));
                } else if (line && is_protective(self.prj, s)) || kind_of(self.prj, s).is_some_and(crate::ratings::draws_from_mains) {
                    return Some(s.tag.clone()).filter(|t| !t.is_empty());
                }
            }
        }
        None
    }
}
