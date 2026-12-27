//! The rated current and power of a device as the calculations use them: the values set for the device
//! (`device.rated_current`, `device.rated_power`), as the properties show them before the data of its parts,
//! otherwise the data of the part. A device has one set of them, those of its leading function ([`rank`]): a circuit
//! breaker's are not those of its motor operator, a motor's not those of its brake, a contactor's or an illuminated
//! push button's not those of its lamp.

use crate::functions::kind_of;
use crate::issue::{Issue, IssueText, Severity};
use crate::loads::{demand, output_voltage, parse_apparent, parse_power, MAINS_LOADS};
use crate::model::*;
use crate::parts::{FnKind, Part};
use crate::properties::{self, Object, Origin};
use crate::sizing::{device_parts, parse_current, parse_voltage, part, PROTECTIVE};
use openecraft_i18n::tr_const;
use std::borrow::Cow;

const CURRENT: &str = "device.rated_current";
const POWER: &str = "device.rated_power";
const SETTING: &str = "device.current_setting";

/// Loads of a control voltage whose rated current and power are what they draw, not what their contacts carry.
pub(crate) const DC_LOADS: [FnKind; 6] = [FnKind::MotorDc, FnKind::Heater, FnKind::Valve, FnKind::Brake, FnKind::Actuator, FnKind::Signal];

/// The number of a rated value (in SI) a calculation can use.
fn usable(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

fn own(prj: &Project, tag: &str, key: &str) -> Option<f32> {
    let object = Object::Device(tag.into());
    // Most devices have none: the levels before and after the part are asked first, the part costs a search.
    let db = &prj.property_db;
    let set = || properties::stored(prj, &object, key).is_some() || db.project_defaults.contains_key(key) || db.functions.iter().any(|f| f.defaults.contains_key(key));
    if tag.is_empty() || !set() {
        return None;
    }
    let (text, origin) = properties::get_origin(prj, &object, key);
    usable(&text).filter(|_| origin != Origin::Part)
}

/// Rated current set for the device itself, A.
pub fn own_current(prj: &Project, tag: &str) -> Option<f32> {
    own(prj, tag, CURRENT)
}

/// The current a protective device or an overload relay is set to by hand, A: its current setting, else the rated
/// current set for the device. What of it counts the part tells ([`settle`]).
pub(crate) fn hand_set(prj: &Project, tag: &str) -> Option<f32> {
    let object = Object::Device(tag.into());
    properties::stored(prj, &object, SETTING).and_then(|t| usable(&t)).or_else(|| own_current(prj, tag))
}

/// Why a current set by hand does not count as it is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Conflict {
    /// The part cannot be set (a fuse link, a circuit breaker of characteristic B, C, D, K or Z), or not that high:
    /// its rated current counts.
    Part { set: f32, part: String, rated: f32 },
    /// Outside the setting range of the part: the nearest end of it counts.
    Range { set: f32, part: String, low: f32, high: f32 },
    /// The part does not tell whether it can be set (no characteristic, no setting range): the larger current counts.
    Larger { set: f32, part: String, rated: f32 },
    /// The part can be set but states one current only, the top of its setting range: nothing is known.
    Unknown { set: f32, rated: f32 },
}

/// The currents, A, a protective part or overload relay can be set to, with `set` by hand for its device: one value
/// where it is set or cannot be. The one place that weighs a value set by hand against the part, for the sizing, the
/// short circuit and the loads alike.
pub(crate) fn settle(p: &Part, kind: FnKind, set: Option<f32>) -> (Option<(f32, f32)>, Option<Conflict>) {
    let Some(high) = parse_current(&p.current) else { return (set.map(|s| (s, s)), None) };
    let low = lowest(&p.current).filter(|l| *l < high);
    let Some(set) = set else { return (Some((low.unwrap_or(high), high)), None) };
    let near = |x: f32| (set - x).abs() <= 0.005 * x;
    let part = p.number.clone();
    match low {
        _ if near(high) => (Some((high, high)), None),
        Some(low) if set > high || (set < low && !near(low)) => {
            let end = set.clamp(low, high);
            (Some((end, end)), Some(Conflict::Range { set, part, low, high }))
        }
        Some(_) => (Some((set, set)), None),
        None if crate::protection::is_fixed(p, kind) => (Some((high, high)), Some(Conflict::Part { set, part, rated: high })),
        None if !crate::protection::is_adjustable(p, kind) => {
            let larger = set.max(high);
            (Some((larger, larger)), Some(Conflict::Larger { set, part, rated: high }))
        }
        None if set > high => (Some((high, high)), Some(Conflict::Part { set, part, rated: high })),
        None => (None, Some(Conflict::Unknown { set, rated: high })),
    }
}

/// The lowest value of a setting range ("2.5 - 4 A" → 2.5, "4 A" → 4).
fn lowest(text: &str) -> Option<f32> {
    let range = &text[..text.find('A')?];
    range.replace(',', ".").split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|x| x.parse::<f32>().ok()).reduce(f32::min)
}

/// The protective part `p` with the current that counts for it ([`settle`]); none where it is not known.
pub(crate) fn settled<'a>(p: Cow<'a, Part>, kind: FnKind, set: Option<f32>) -> Cow<'a, Part> {
    if set.is_none() {
        return p;
    }
    let mut out = p.into_owned();
    out.current = settle(&out, kind, set).0.map(|x| format!("{} A", x.1)).unwrap_or_default();
    Cow::Owned(out)
}

/// The conflicts of the current set by hand for a device with its protective parts and overload relays.
fn conflicts(prj: &Project, tag: &str) -> Vec<Conflict> {
    let Some(set) = hand_set(prj, tag) else { return Vec::new() };
    let relays = device_parts(prj, tag).into_iter().filter(|p| p.functions.iter().any(|f| f.kind == FnKind::Overload)).map(|p| (p, FnKind::Overload));
    let parts = crate::sizing::protecting_parts(prj, tag, None).into_iter().chain(relays);
    parts.filter_map(|(p, k)| settle(&p, k, Some(set)).1).collect()
}

/// A device set by hand to a current of which its part does not tell whether it can be set to it.
pub(crate) fn unsettled(prj: &Project, tag: &str) -> Option<IssueText> {
    conflicts(prj, tag).into_iter().find_map(|c| match c {
        Conflict::Unknown { set, rated } => Some(IssueText::new(tr_const!("{}: not verified, {} A set, but its part states {} A only and no setting range"), &[&tag, &set, &rated])),
        _ => None,
    })
}

/// Keeps the symbols of the devices for a calculation that asks for the ratings of many, when any device has some.
pub(crate) fn keep_symbols(prj: &Project) -> Option<properties::KeptDeviceSymbols<'_>> {
    let ids = [CURRENT, POWER].map(|k| properties::def(prj, k).map(|d| d.id));
    let used = ids.into_iter().flatten().any(|p| prj.property_rows.has_prop(p))
        || [CURRENT, POWER].iter().any(|k| prj.property_db.project_defaults.contains_key(*k))
        || prj.property_db.functions.iter().any(|f| [CURRENT, POWER].iter().any(|k| f.defaults.contains_key(*k)))
        || prj.devices.values().any(|d| [CURRENT, POWER].iter().any(|k| d.values.contains_key(*k)));
    used.then(|| properties::keep_device_symbols(prj))
}

/// The order in which the functions of a device lead it: what protects, the motors, the other loads of the mains, DC
/// motors, the other loads of a control voltage, contactors and switches (rated by their contacts, not by a lamp in
/// them), lamps, the rest.
fn rank(kind: FnKind) -> u8 {
    match kind {
        FnKind::Overload => 0,
        k if PROTECTIVE.contains(&k) => 0,
        FnKind::Motor3 | FnKind::Motor1 => 1,
        k if MAINS_LOADS.contains(&k) => 2,
        FnKind::MotorDc => 3,
        FnKind::Valve | FnKind::Brake | FnKind::Actuator => 4,
        FnKind::MainContact | FnKind::MainContacts3 | FnKind::MainContacts4 => 5,
        FnKind::Coil | FnKind::PushbuttonNo | FnKind::PushbuttonNc | FnKind::SwitchNo | FnKind::SwitchNc => 5,
        FnKind::Signal => 6,
        _ => 7,
    }
}

/// The device is drawn with a function of this kind.
pub(crate) fn drawn_as(prj: &Project, tag: &str, kind: FnKind) -> bool {
    properties::placed_symbols(prj, tag).into_iter().any(|s| kind_of(prj, s) == Some(kind))
}

/// The ratings set for a device, for its function of the kind asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnRatings {
    kind: FnKind,
    /// A.
    pub current: Option<f32>,
    /// W; the apparent power (VA) of a transformer.
    pub power: Option<f32>,
}

impl OwnRatings {
    /// Those of the device `tag` for its function `kind`: none when another function leads the device.
    pub fn of(prj: &Project, tag: &str, kind: FnKind) -> OwnRatings {
        let found = OwnRatings { kind, current: own(prj, tag, CURRENT), power: own(prj, tag, POWER) };
        if found.any() && properties::placed_symbols(prj, tag).into_iter().filter_map(|s| kind_of(prj, s)).any(|k| rank(k) < rank(kind)) {
            return OwnRatings { kind, current: None, power: None };
        }
        found
    }

    /// One of the two is set.
    pub fn any(&self) -> bool {
        self.current.is_some() || self.power.is_some()
    }

    /// The part with these ratings in place of its own, a part without any other data for a device without one. With
    /// one of the two set for a load, the other follows it: in proportion to the part's, by the output voltage of a
    /// power supply, else the part's is dropped, so that it is not taken for the device's.
    pub fn on<'a>(&self, part: Option<Cow<'a, Part>>) -> Option<Cow<'a, Part>> {
        if !self.any() {
            return part;
        }
        let mut p = part.unwrap_or_default().into_owned();
        let (amps, watts, va) = (parse_current(&p.current), parse_power(&p.power), parse_apparent(&p.power));
        let related = DC_LOADS.contains(&self.kind) || matches!(self.kind, FnKind::Motor3 | FnKind::Motor1 | FnKind::FrequencyConverter | FnKind::SoftStarter | FnKind::PowerSupply);
        let out = output_voltage(&p.voltage).filter(|u| *u > 0.0 && self.kind == FnKind::PowerSupply);
        // Rounded: the current is shown in messages.
        let follow = |of: Option<f32>, own: f32, part: Option<f32>| Some((of? * own / part.filter(|v| *v > 0.0)? * 1000.0).round() / 1000.0);
        if let Some(i) = self.current {
            p.current = format!("{i} A");
        }
        if let Some(w) = self.power {
            p.power = format!("{w} {}", if self.kind == FnKind::Transformer { "VA" } else { "W" });
        }
        match (self.current, self.power) {
            (Some(i), None) if related => match (follow(watts.or(va), i, amps).or(out.map(|u| u * i)), watts) {
                (Some(w), None) if va.is_some() && amps.is_some() => p.power = format!("{w} VA"),
                (Some(w), _) => p.power = format!("{w} W"),
                (None, _) if self.kind != FnKind::PowerSupply => p.power.clear(),
                _ => {}
            },
            (None, Some(w)) if related => match follow(amps, w, watts.or(va)).or(out.map(|u| w / u)) {
                Some(i) => p.current = format!("{i} A"),
                None if self.kind != FnKind::PowerSupply => p.current.clear(),
                None => {}
            },
            _ => {}
        }
        Some(Cow::Owned(p))
    }
}

/// A function that draws its power from the mains.
pub(crate) fn draws_from_mains(kind: FnKind) -> bool {
    MAINS_LOADS.contains(&kind)
}

/// Current of a load given by its power, A, at the voltage of its part, else that of the supply (`potential`, the
/// one of its conductor, for a load that is not three-phase).
pub(crate) fn current_of(prj: &Project, p: &Part, kind: FnKind, potential: Option<f32>) -> Option<f32> {
    let supply = &prj.electrical.supply;
    let three_phase = matches!(kind, FnKind::Motor3 | FnKind::FrequencyConverter | FnKind::SoftStarter);
    let u = parse_voltage(&p.voltage).or(if three_phase { Some(supply.voltage) } else { potential }).unwrap_or_else(|| supply.u0()).max(1.0);
    demand(p, kind, u, three_phase).map(|(_, va)| va / (if three_phase { 3f32.sqrt() } else { 1.0 } * u))
}

/// The main part of the device `tag`: the one with the role, whatever its place in the
/// list, else the first that is not an accessory.
pub(crate) fn main_part<'a>(prj: &'a Project, tag: &str) -> Option<Cow<'a, Part>> {
    let rows = &prj.devices.get(tag)?.parts;
    let find = |main: bool| rows.iter().filter(|r| !main || r.role.is_main()).filter_map(|r| part(prj, &r.number)).find(|p| !p.accessory);
    find(true).or_else(|| find(false))
}

/// The part of a device with a function of this kind, otherwise its main part, otherwise its first one.
pub fn part_of<'a>(prj: &'a Project, tag: &str, kind: FnKind) -> Option<Cow<'a, Part>> {
    let mut parts = device_parts(prj, tag);
    if let Some(i) = parts.iter().position(|p| p.functions.iter().any(|f| f.kind == kind)) {
        return Some(parts.swap_remove(i));
    }
    main_part(prj, tag).or_else(|| parts.into_iter().next())
}

/// [`part_of`] with the ratings set for the device ([`OwnRatings::on`]).
pub fn rated_part<'a>(prj: &'a Project, tag: &str, kind: FnKind) -> Option<Cow<'a, Part>> {
    OwnRatings::of(prj, tag, kind).on(part_of(prj, tag, kind))
}

/// Check messages: ratings set for a device that are no number above 0, which the calculations cannot use, and
/// currents its protective parts cannot be set to.
pub(crate) fn problems(prj: &Project) -> Vec<Issue> {
    let mut out = Vec::new();
    for tag in prj.devices.keys() {
        let object = Object::Device(tag.clone());
        for key in [CURRENT, POWER] {
            let Some(text) = properties::stored(prj, &object, key).filter(|t| usable(t).is_none()) else { continue };
            let target = prj.pages.iter().enumerate().find_map(|(pi, pg)| pg.symbols.iter().find(|s| s.tag == *tag).map(|s| (pi, s.id)));
            out.push(if key == CURRENT {
                crate::issue!(Severity::Warning, target, "{}: the rated current \"{}\" set for the device is no number above 0, the calculations take that of its part", tag, text)
            } else {
                crate::issue!(Severity::Warning, target, "{}: the rated power \"{}\" set for the device is no number above 0, the calculations take that of its part", tag, text)
            });
        }
        let target = || prj.pages.iter().enumerate().find_map(|(pi, pg)| pg.symbols.iter().find(|s| s.tag == *tag).map(|s| (pi, s.id)));
        if let Some(text) = properties::stored(prj, &object, SETTING).filter(|t| usable(t).is_none()) {
            out.push(crate::issue!(Severity::Warning, target(), "{}: the current setting \"{}\" of the device is no number above 0, the calculations leave it out", tag, text));
        }
        for c in conflicts(prj, tag) {
            match c {
                Conflict::Part { set, part, rated } => {
                    out.push(crate::issue!(Severity::Warning, target(), "{}: {} A set for the device, but its part {} is rated {} A and cannot be set to that: the calculations take {} A", tag, set, part, rated, rated));
                }
                Conflict::Larger { set, part, rated } => {
                    let larger = set.max(rated);
                    out.push(crate::issue!(Severity::Warning, target(), "{}: {} A set for the device, but its part {} states {} A and not whether it can be set: the calculations take the larger, {} A", tag, set, part, rated, larger));
                }
                Conflict::Range { set, part, low, high } => {
                    out.push(crate::issue!(Severity::Warning, target(), "{}: {} A set for the device, outside the setting range {} - {} A of its part {}: the calculations take {} A", tag, set, low, high, part, set.clamp(low, high)));
                }
                // Not verified, which the checks that need the current say.
                Conflict::Unknown { .. } => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
