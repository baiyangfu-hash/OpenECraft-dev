//! The current of a motor (NFPA 70, 430.6): that of the table for its horsepower, for the conductors and
//! the protective device; that of its nameplate for the overload protection. NFPA 79 refers to the tables;
//! that 430.6 holds with it too is our reading.

use super::*;
use crate::sizing::voltage::{Sources, Stated, Traced};

/// Up to this speed the nameplate of a motor may be far from the table, rpm (NFPA 70, 430.6(A)(1)).
const SLOW: f32 = 1200.0;

/// W of a horsepower.
const WATTS: f32 = 745.7;

/// The currents of a motor.
#[derive(Clone, Debug, Default)]
pub(in crate::sizing) struct Motor {
    /// What its conductors are sized by, A.
    pub conductor: Option<f32>,
    /// What its protective device is chosen by, A.
    pub device: Option<f32>,
    /// On its nameplate, A.
    pub nameplate: Option<f32>,
    pub hp: Option<f32>,
    /// The voltage its table is read at.
    pub volts: f32,
    /// Where `conductor` is from.
    pub from: String,
    /// Why the current is not surely the one the standard asks for.
    pub open: Option<IssueText>,
}

/// The power a motor states.
struct Power {
    /// `None`: it is in horsepower, but cannot be read.
    hp: Option<f32>,
    /// How far a row of the table may be from it.
    within: f32,
    text: String,
}

impl Power {
    fn of_watts(watts: f32) -> Power {
        let hp = watts / WATTS;
        Power { hp: Some(hp), within: hp * 0.001, text: format!("{} kW", (watts / 10.0).round() / 100.0) }
    }

    /// `10 hp`, `7.5 kW / 10 hp`, `7.5 kW`.
    fn parse(text: &str) -> Option<Power> {
        let lower = text.to_ascii_lowercase();
        if let Some(at) = lower.find("hp") {
            let own = lower[..at].rsplit(['(', ';']).next()?.rsplit(" / ").next()?;
            return Some(Power { hp: horsepower(own), within: 0.01, text: text.trim().into() });
        }
        crate::ratings::watts(text).filter(|w| *w > 0.0).map(Power::of_watts)
    }
}

/// The voltages a text states, each with the highest of its range: `208-230/460 V`.
fn stated_volts(text: &str) -> Vec<(f32, f32)> {
    let Some(end) = text.find('V') else { return Vec::new() };
    let number = |t: &str| t.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect::<String>().parse::<f32>().ok().filter(|u| *u > 0.0);
    let one = |t: &str| {
        let ends: Vec<f32> = t.split(['-', '–']).filter_map(number).collect();
        Some((ends.iter().copied().reduce(f32::min)?, ends.iter().copied().reduce(f32::max)?))
    };
    let text = text[..end].trim_start();
    let text = ["3 x ", "3x", "3~", "3 AC ", "1 x ", "1~"].iter().find_map(|p| text.strip_prefix(p)).unwrap_or(text);
    text.split(['/', ',', ';']).filter_map(one).collect()
}

/// The voltage the table is read at, and why it is not surely that of the motor: that of its circuit, else the one
/// its part states.
fn volts_of(prj: &Project, table: &MotorCurrent, tag: &str, text: &str, sources: &Sources) -> (f32, Option<IssueText>) {
    let stated = stated_volts(text);
    let supply = prj.electrical.supply.voltage;
    // The columns its part allows; a voltage without one stands for itself.
    let mut allowed: Vec<f32> = stated.iter().flat_map(|&(a, b)| [Some(a), Some(b)].into_iter().chain(table.volts.iter().map(move |v| Some(*v).filter(|v| (a..=b).contains(v))))).flatten().map(|v| table.named(v).unwrap_or(v)).collect();
    allowed.sort_by(f32::total_cmp);
    allowed.dedup();
    let lowest = allowed.first().copied().unwrap_or(supply);
    let fits = |t: f32| stated.is_empty() || stated.iter().any(|&(a, b)| t >= a / 1.1 && t <= b * 1.1);
    match sources.of_motor(tag, Stated::parse(text)) {
        Traced::Volts(t) if fits(t) => (t, None),
        Traced::Volts(t) => (t.min(lowest), Some(IssueText::new(tr_const!("{}: not verified, its part is made for {}, but its circuit has {} V"), &[&tag, &text.trim(), &t.round()]))),
        Traced::Against(u) => (lowest, Some(IssueText::new(tr_const!("{}: not verified, the voltage of its circuit is not known: its phases state {} V, the supply of the project is set to {} V: calculated for {} V"), &[&tag, &u, &supply, &lowest]))),
        Traced::Unknown if allowed.len() == 1 => (lowest, None),
        Traced::Unknown => (lowest, Some(IssueText::new(tr_const!("{}: not verified, the voltage of its circuit is not known and its part does not state one alone: calculated for {} V"), &[&tag, &lowest]))),
    }
}

impl Motor {
    pub fn of(prj: &Project, tables: &Tables, tag: &str, kind: FnKind, sources: &Sources) -> Motor {
        let nameplate = motors::motor_current(prj, tag, kind);
        let own = OwnRatings::of(prj, tag, kind);
        let plain = || match own.current {
            Some(_) => tr("rated current set for the device"),
            None => tr("current of the part"),
        };
        let mut out = Motor { conductor: nameplate, nameplate, from: plain().into(), ..Motor::default() };
        let phases = match kind {
            FnKind::Motor3 => 3,
            FnKind::Motor1 => 1,
            // The rules for DC motors are not checked.
            _ => return out,
        };
        out.device = nameplate;
        let Some(table) = tables.motor_table(phases) else { return out };
        let parts = device_parts(prj, tag);
        let provides = |p: &&Cow<Part>| p.functions.iter().any(|f| f.kind == kind);
        let any = parts.iter().any(|p| provides(&p));
        let mut chosen = parts.iter().filter(|p| !any || provides(p));
        let text = chosen.clone().map(|p| p.voltage.as_str()).find(|v| !v.trim().is_empty()).unwrap_or_default();
        let (volts, open) = volts_of(prj, table, tag, text, sources);
        out.volts = volts;
        let power = own.power.map(Power::of_watts).or_else(|| chosen.find_map(|p| Power::parse(&p.power)));
        let name = format!("{}, {}", tables.rules().title(), crate::conductors::table_name(&table.table));
        let Some(power) = power else {
            out.open = nameplate.map(|i| IssueText::new(tr_const!("{}: not verified, its horsepower is missing: calculated with the {} A of its nameplate, not with {}"), &[&tag, &amps(i), &name]));
            return out;
        };
        out.hp = power.hp;
        let Some(listed) = power.hp.and_then(|hp| table.current(hp, volts, power.within)) else {
            if table.largest(volts).zip(power.hp).is_some_and(|(most, hp)| hp > most) {
                out.open = open;
                out.from = nameplate.map(|i| tr_fmt!("{} A of its nameplate, its power is above {}", amps(i), name)).unwrap_or_default();
            } else {
                out.open = Some(match nameplate {
                    Some(i) => IssueText::new(tr_const!("{}: not verified, {} at {} V is not in {}: calculated with the {} A of its nameplate"), &[&tag, &power.text, &volts, &name, &amps(i)]),
                    None => IssueText::new(tr_const!("{}: not verified, {} at {} V is not in {} and its rated current is missing"), &[&tag, &power.text, &volts, &name]),
                });
            }
            return out;
        };
        let speed = crate::properties::number_in_unit(prj, &crate::properties::Object::Device(tag.into()), "device.speed").map(|v| v as f32);
        let slow = speed.filter(|v| *v > 0.0 && *v + 0.5 < SLOW);
        out.open = open;
        out.conductor = Some(nameplate.map_or(listed, |i| i.max(listed)));
        out.device = Some(listed);
        out.from = match (nameplate, slow) {
            (Some(i), Some(speed)) => {
                out.device = Some(listed.min(i));
                tr_fmt!("at {} rpm the larger of its nameplate, {} A, and {}, {} A, for the conductors, the smaller for the protective device", speed.round(), amps(i), name, amps(listed))
            }
            (None, Some(speed)) => {
                out.open = Some(IssueText::new(tr_const!("{}: not verified, its rated current is missing: at {} rpm that of {} may not be enough"), &[&tag, &speed.round(), &name]));
                name
            }
            (Some(i), None) if i > listed + 0.01 => tr_fmt!("{} A of its nameplate, above the {} A of {}, which hold for the protective device", amps(i), amps(listed), name),
            _ => name,
        };
        out
    }
}

#[cfg(test)]
mod tests;
