//! The wiring order of a net (roadmap F06.13): which of its connection points are joined one to another, stored at a
//! definition point on the net ([`ConnDef::order`]). It counts before directed connection symbols, drawn wire targets and the
//! order of the drawing.

use super::{chained_pins, pin_designation, Connection, Net, PinRef};
use crate::model::connection::{Index, PinKey};
use crate::model::{ConnDef, Project};

fn key(prj: &Project, p: PinRef) -> PinKey {
    PinKey(prj.pages[p.page].symbols[p.sym].id, p.pin)
}

/// The definition point that says how `net` is wired: of several the first ([`crate::wirenum::points_in`]).
pub fn point_of<'a>(prj: &Project, index: &Index<'a>, net: &Net) -> Option<&'a ConnDef> {
    crate::wirenum::points_in(prj, index, net).into_iter().find(|c| !c.order.is_empty())
}

/// The connection points `usual` of a net in the order of `point`; those it leaves out follow as they are.
pub fn ordered(prj: &Project, point: &ConnDef, usual: Vec<PinRef>) -> Vec<PinRef> {
    let mut out: Vec<PinRef> = point.order.iter().filter_map(|k| usual.iter().copied().find(|p| key(prj, *p) == *k)).collect();
    out.extend(usual.into_iter().filter(|p| !point.order.contains(&key(prj, *p))));
    out
}

/// The pairs `points` are joined in: one to the next, or with `star` the first to every other.
pub fn pairs(points: &[PinRef], star: bool) -> Vec<[PinRef; 2]> {
    match points {
        [first, rest @ ..] if star => rest.iter().map(|p| [*first, *p]).collect(),
        _ => points.windows(2).map(|w| [w[0], w[1]]).collect(),
    }
}

/// How `net` is wired now, for showing and changing it: its connection points in their order and whether all are joined to the
/// first. Without an order of its own, the order its `connections` run in where they form one chain, else that of the drawing.
pub fn current(prj: &Project, connections: &[Connection], net: &Net) -> (Vec<PinRef>, bool) {
    let usual = chained_pins(prj, net);
    let index = Index::new(prj, net.wires.iter().map(|w| w.0));
    if let Some(c) = point_of(prj, &index, net) {
        return (ordered(prj, c, usual), c.star);
    }
    let joined: Vec<[PinRef; 2]> = connections.iter().map(|c| [c.a, c.b]).filter(|[a, b]| usual.contains(a) && usual.contains(b)).collect();
    let next = |at: PinRef, from: Option<PinRef>| joined.iter().filter_map(|&[a, b]| if a == at { Some(b) } else if b == at { Some(a) } else { None }).filter(|p| Some(*p) != from).collect::<Vec<_>>();
    if let Some(&hub) = usual.iter().find(|p| usual.len() > 3 && next(**p, None).len() == usual.len() - 1) {
        return ([hub].into_iter().chain(usual.iter().copied().filter(|p| *p != hub)).collect(), true);
    }
    let Some(&start) = usual.iter().find(|p| next(**p, None).len() == 1) else { return (usual, false) };
    let (mut chain, mut from) = (vec![start], None);
    while let [p] = next(chain[chain.len() - 1], from)[..] {
        if chain.contains(&p) {
            break;
        }
        from = chain.last().copied();
        chain.push(p);
    }
    if chain.len() == usual.len() { (chain, false) } else { (usual, false) }
}

/// The connection point of `net` a text names: its designation (`-K1:A1`), or `<symbol id>:<pin index>` where several share one.
pub fn named(prj: &Project, net: &Net, text: &str) -> Option<PinKey> {
    let pins = chained_pins(prj, net);
    let by_name = pins.iter().copied().find(|p| pin_designation(prj, *p) == text);
    by_name.or_else(|| pins.iter().copied().find(|p| text.parse::<PinKey>().is_ok_and(|k| k == key(prj, *p)))).map(|p| key(prj, p))
}
