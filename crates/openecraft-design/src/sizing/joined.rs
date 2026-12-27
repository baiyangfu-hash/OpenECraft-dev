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
}

impl<'a> Joined<'a> {
    pub fn new(prj: &'a Project, conns: &[Connection]) -> Joined<'a> {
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
        Joined { prj, ends, named, drawn }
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
}
