//! Total weight of an enclosure (roadmap F24B.6): its own parts (the body and the
//! components of its system, [`components`]; none for an open mounting assembly or a
//! room) and what is mounted in it, in kg as the parts store their weight. Devices count
//! with the parts the bill of materials gives them ([`strips::device_parts`]: a terminal
//! strip its terminals, end plates, end brackets and jumpers), once per device however
//! many items show it; accessories and mounting plates count their part; rails, ducts
//! and busbars their cut length, by the metre for a part sold by the metre
//! (`quantity_unit` "m") or else by pieces of the part's width (its length), fractions
//! included. Every item counts, also those left out of the bill of materials: they weigh
//! all the same. A part without a weight (0) or not found counts as 0 and is listed, so
//! is an item without a part and an enclosure whose body has no part. The copper bars
//! made for the enclosure count with their developed length, section and holes; the
//! routed wires and cables with their length in it ([`add_connections`]). Not counted:
//! fastening hardware, rail standoffs, busbar holders, tubes and what is not routed;
//! a device placed in several enclosures counts in full in each.

use super::{components, item_name, part_by_number, positions, Enclosure, ItemKind, PanelItem, Role, RoutedWire, V3};
use crate::manufacturing::bars::{CopperBar, CopperBarExt, FlatHole};
use crate::model::routing3d::RouteKind;
use crate::model::Project;
use crate::netlist::Connection;
use crate::parts::Part;
use crate::routing3d::Routing;
use crate::strips;
use std::collections::{BTreeSet, HashMap};

/// Density of copper, kg/mm³ (8.93 g/cm³).
const COPPER: f32 = 8.93e-6;

/// The weight of an enclosure, kg.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weight {
    /// The enclosure's own parts: body, walls, plinth, ….
    pub own: f32,
    /// The parts mounted in it.
    pub mounted: f32,
    /// The copper bars made for it ([`CopperBar`]).
    pub bars: f32,
    /// The routed wires and cables in it ([`add_connections`]).
    pub connections: f32,
    /// Wires and cables in it whose weight is not known: how many, and their length in it in metres.
    pub unweighed: (usize, f32),
    /// Part numbers without a weight, each once.
    pub without_weight: Vec<String>,
    /// Devices and items without a part, each once (device tag or what the item is).
    pub without_part: Vec<String>,
}

impl Weight {
    pub fn total(&self) -> f32 {
        self.own + self.mounted + self.bars + self.connections
    }
}

fn once(list: &mut Vec<String>, name: &str) {
    if !list.iter().any(|n| n == name) {
        list.push(name.to_string());
    }
}

/// How many times the item `it` weighs what its part `part` does: a rail, duct or busbar by its cut length, in metres for a
/// part sold by the metre (or without a length), else in pieces of the part's length; anything else once.
pub fn pieces(part: Option<&Part>, it: &PanelItem) -> f32 {
    match part {
        _ if !it.kind.is_profile() => 1.0,
        Some(p) if p.quantity_unit != "m" && p.width > 0.0 => it.length() / p.width,
        _ => it.length() / 1000.0,
    }
}

/// The weight of the enclosure `e` of `prj`.
pub fn enclosure_weight(prj: &Project, e: &Enclosure) -> Weight {
    let mut w = Weight::default();
    let add = |w: &mut Weight, own: bool, number: &str, qty: f32| {
        if qty <= 0.0 {
            return;
        }
        match part_by_number(prj, number).map(|p| p.weight).filter(|kg| *kg > 0.0) {
            Some(kg) if own => w.own += kg * qty,
            Some(kg) => w.mounted += kg * qty,
            None => once(&mut w.without_weight, number),
        }
    };
    if !e.is_assembly() && !e.is_room() {
        let own = components(e);
        // A body without a part weighs nothing: the enclosure is named like an item without a part.
        if !own.iter().any(|c| c.role == Role::Body && !c.part.is_empty()) {
            once(&mut w.without_part, &e.name);
        }
        for c in own.iter().filter(|c| !c.part.is_empty()) {
            add(&mut w, true, &c.part, c.count as f32);
        }
    }
    // The parts an item or the enclosure itself stands for are weighed there, not again with the device.
    let mut physical: BTreeSet<(&str, &str)> = e.items.iter().filter(|i| i.kind != ItemKind::Device).map(|i| (i.tag.as_str(), i.part.as_str())).collect();
    if !e.is_assembly() && !e.is_room() {
        physical.insert((e.device_tag.as_str(), e.part.as_str()));
    }
    let _strips = strips::keep_strips(prj, &e.items.iter().filter(|i| i.kind == ItemKind::Device).map(|i| i.tag.as_str()).collect());
    let mut devices: Vec<&str> = Vec::new();
    for it in &e.items {
        let item = |w: &mut Weight, qty: f32| match it.part.is_empty() {
            true => once(&mut w.without_part, &item_name(e, it.id)),
            false => add(w, false, &it.part, qty),
        };
        match it.kind {
            ItemKind::Device => match prj.devices.get(&it.tag).filter(|d| !d.parts.is_empty()) {
                Some(_) if devices.contains(&it.tag.as_str()) => {}
                Some(_) => {
                    devices.push(&it.tag);
                    let tag = it.tag.as_str();
                    for (part, qty) in strips::device_parts(prj, tag, strips::is_strip(prj, tag), &|n| physical.contains(&(tag, n))) {
                        add(&mut w, false, &part, qty);
                    }
                }
                None => item(&mut w, 1.0),
            },
            ItemKind::Rail | ItemKind::Duct | ItemKind::Busbar => item(&mut w, pieces(part_by_number(prj, &it.part).as_deref(), it)),
            ItemKind::Accessory | ItemKind::MountingPlate => item(&mut w, 1.0),
            ItemKind::Cutout => {}
        }
    }
    for b in prj.layout.manufacturing.bars.iter().filter(|b| b.enclosure == e.name) {
        match bar_weight(prj, b) {
            Some(kg) => w.bars += kg,
            None => once(&mut w.without_weight, &b.name),
        }
    }
    w
}

/// What the bars of `b` weigh together, kg; none for a bar without a section or a length.
fn bar_weight(prj: &Project, b: &CopperBar) -> Option<f32> {
    let flat = b.flat(&prj.layout.manufacturing.bar_rules);
    // A slot is a round hole with a rectangle between its halves.
    let hole = |h: &FlatHole| std::f32::consts::PI * h.diameter * h.diameter / 4.0 + (h.length() - h.diameter) * h.diameter;
    let area = flat.length * b.width - flat.holes.iter().map(hole).sum::<f32>();
    let kg = area * b.thickness * COPPER * b.count.max(1) as f32;
    (kg.is_finite() && kg > 0.0).then_some(kg)
}

/// What a wire or cable weighs.
#[derive(Clone, Copy)]
enum Mass {
    PerMetre(f32),
    /// Sold by the piece: the whole of it.
    Piece(f32),
}

/// Adds the weight of the routed wires and cables to `all`, the weights of the enclosures by index. Each counts in an
/// enclosure with its length there; nothing is estimated: without the weight of its part it is counted in
/// [`Weight::unweighed`]. A wire weighs what the part of its definition point does and is as long as the point says, else
/// as routed; a cable its property `cable.weight` (kg/km), else its part. The wires of a harness with a part of its own
/// are left out.
pub fn add_connections(prj: &Project, conns: &[Connection], wiring: &[RoutedWire], routing: &Routing, all: &mut [Weight]) {
    let mut add = |shares: &[(usize, f32)], metres: f32, part: &str, mass: Option<Mass>| {
        let whole: f32 = shares.iter().map(|s| s.1).sum();
        if whole <= 0.0 || !metres.is_finite() {
            return;
        }
        for &(ei, share) in shares.iter().filter(|s| s.1 > 0.0 && prj.layout.enclosures.get(s.0).is_some_and(|e| !e.is_room())) {
            let Some(w) = all.get_mut(ei) else { continue };
            let share = share / whole;
            match mass {
                Some(Mass::PerMetre(kg)) => w.connections += kg * metres * share,
                Some(Mass::Piece(kg)) => w.connections += kg * share,
                None => {
                    w.unweighed.0 += 1;
                    w.unweighed.1 += metres * share;
                    if !part.is_empty() {
                        once(&mut w.without_weight, part);
                    }
                }
            }
        }
    };
    let part_mass = |number: &str, metered: bool| {
        let p = part_by_number(prj, number).filter(|p| p.weight > 0.0)?;
        Some(if metered || p.quantity_unit == "m" { Mass::PerMetre(p.weight) } else { Mass::Piece(p.weight) })
    };
    let mut named = single_wires(prj, conns);
    for w in wiring.iter().filter(|w| w.cable.is_empty() && w.length > 0.0) {
        let c = named.get_mut(&ends(&w.from, &w.to)).and_then(Vec::pop);
        if c.is_some_and(|c| in_made_harness(prj, c)) {
            continue;
        }
        let (part, set) = c.map_or(("", 0.0), |c| (c.part.as_str(), c.length));
        add(&wire_shares(w), if set > 0.0 { set } else { w.length / 1000.0 }, part, part_mass(part, false));
    }
    let pos = positions(&prj.layout);
    for i in routing.items.iter().filter(|i| i.kind == RouteKind::Cable && i.core.is_none() && i.routed()) {
        let Some(c) = prj.cable(&i.key) else { continue };
        let own = c.values.get("cable.weight").and_then(|v| v.trim().replace(',', ".").parse::<f32>().ok()).filter(|v| *v > 0.0 && v.is_finite());
        // The bill of materials takes the metres of a cable with a length, whatever its part is sold by.
        let mass = own.map(|v| Mass::PerMetre(v / 1000.0)).or_else(|| part_mass(&c.part, c.length > 0.0));
        add(&cable_shares(prj, &pos, &i.stretches(), i.enclosures.first().copied()), i.length / 1000.0, &c.part, mass);
    }
}

fn ends(a: &str, b: &str) -> (String, String) {
    if a <= b { (a.into(), b.into()) } else { (b.into(), a.into()) }
}

fn in_made_harness(prj: &Project, c: &Connection) -> bool {
    !c.harness.is_empty() && prj.harnesses.iter().any(|h| h.tag == c.harness && !h.part.is_empty())
}

/// The connections made with single wires by their ends, the last of parallel ones first out; empty where none says more
/// of its wire than the wiring does.
fn single_wires<'a>(prj: &Project, conns: &'a [Connection]) -> HashMap<(String, String), Vec<&'a Connection>> {
    let mut out: HashMap<_, Vec<&Connection>> = HashMap::new();
    let single = |c: &&Connection| c.cable.is_empty() && c.joint.is_empty();
    if conns.iter().filter(single).any(|c| !c.part.is_empty() || c.length > 0.0 || in_made_harness(prj, c)) {
        for c in conns.iter().rev().filter(single) {
            let [a, b] = [c.a, c.b].map(|p| crate::netlist::pin_designation(prj, p));
            out.entry(ends(&a, &b)).or_default().push(c);
        }
    }
    out
}

/// The enclosures a wire runs through with its length in each: the stretches on the plates of the further ones, the rest
/// (its ends, the reserve) in the first.
fn wire_shares(w: &RoutedWire) -> Vec<(usize, f32)> {
    let legs: Vec<(usize, f32)> = w.legs.iter().map(|l| (l.enclosure, l.route.plate_length.max(0.0))).collect();
    let rest = (w.length - legs.iter().map(|l| l.1).sum::<f32>()).max(0.0);
    std::iter::once((w.enclosure, rest)).chain(legs).collect()
}

/// The enclosures a cable with these stretches ([`crate::routing3d::RoutedItem::stretches`]) and this first enclosure runs through, with the
/// length of its way in each; a room is one of them.
fn cable_shares(prj: &Project, pos: &[V3], stretches: &[(Option<usize>, &[V3])], first: Option<usize>) -> Vec<(usize, f32)> {
    let mut out: Vec<(usize, f32)> = Vec::new();
    for (leg, points) in stretches {
        let Some(start) = leg.or(first) else { continue };
        let lineup = super::lineup_of(&prj.layout, start);
        for s in points.windows(2) {
            let length = (0..3).map(|k| (s[1][k] - s[0][k]).powi(2)).sum::<f32>().sqrt();
            let (from, to) = (s[0][0].min(s[1][0]), s[0][0].max(s[1][0]));
            // A stretch across the walls of a line-up is shared by the widths it crosses.
            let within = |k: usize| (to.min(pos[k][0] + prj.layout.enclosures[k].width) - from.max(pos[k][0])).max(0.0);
            if to - from > 0.01 && lineup.iter().any(|&k| within(k) > 0.0) {
                out.extend(lineup.iter().map(|&k| (k, length * within(k) / (to - from))));
            } else {
                let at = lineup.iter().copied().find(|&k| (pos[k][0]..=pos[k][0] + prj.layout.enclosures[k].width).contains(&from));
                out.push((at.unwrap_or(start), length));
            }
        }
    }
    let mut by: Vec<(usize, f32)> = Vec::new();
    for (k, l) in out.into_iter().filter(|s| s.1 > 0.0) {
        match by.iter_mut().find(|b| b.0 == k) {
            Some(b) => b.1 += l,
            None => by.push((k, l)),
        }
    }
    by
}

#[cfg(test)]
mod tests;
