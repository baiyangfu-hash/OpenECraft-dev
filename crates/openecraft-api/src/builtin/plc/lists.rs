//! The import `plc_list` (F10.7): an assignment list changed in the PLC tool, compared with the points of the project
//! (`openecraft_core::plc::lists`) and taken over row by row.

use crate::params::{optional, Args, Kind, Param};
use crate::Registry;
use openecraft_core::interchange::{self, Action, FieldChange, Proposal, Row};
use openecraft_core::model::Project;
use openecraft_core::plc::lists::{self, MatchBy, Outcome};
use openecraft_i18n::{tr_const, tr_fmt};

/// Address, name and text as the properties of a point are called.
const FIELDS: [&str; 3] = ["plc.address", "plc.symbolic", "function.function_text"];

const MATCH: Param = optional("match", Kind::Str, tr_const!("What finds the point of a row: address (default) takes over names and comments, name takes over addresses and comments"));
const STATION: Param = optional("station", Kind::Str, tr_const!("Only the points of this PLC station and its remote stations (default: all)"));

pub(super) fn register(reg: &mut Registry) {
    reg.own_merger(
        "plc_list",
        tr_const!("PLC assignment list (.csv, .sdf): name, address, comment"),
        &["csv", "sdf"],
        vec![MATCH, STATION],
        |prj, an, bytes, a| {
            let list = lists::read(&String::from_utf8_lossy(bytes))?;
            Ok(proposal(lists::plan(prj, &an.netlist, &list, match_by(a)?, station(prj, a)?), list.unread))
        },
        |prj, an, p, a| {
            let chosen: Vec<_> = p.rows.iter().filter(|r| r.action == Action::Change).map(|r| {
                (r.key.clone(), FIELDS.map(|f| r.changes.iter().find(|c| c.field == f && !c.conflict).map(|c| c.new.clone())))
            }).collect();
            let station = station(prj, a)?;
            lists::apply(prj, &an.netlist, station, &chosen).map(|_| ())
        },
    );
}

fn match_by(a: &Args) -> Result<MatchBy, String> {
    match a.str("match").map(str::trim).unwrap_or_default() {
        "" | "address" => Ok(MatchBy::Address),
        "name" => Ok(MatchBy::Name),
        other => Err(crate::coded(crate::ErrorKind::OutOfRange, tr_fmt!("A list is matched by address or name, not by {}", other))),
    }
}

fn station(prj: &Project, a: &Args) -> Result<Option<u64>, String> {
    let name = a.str("station").map(str::trim).filter(|n| !n.is_empty());
    name.map(|n| prj.plc.station(n).map(|s| s.id).ok_or_else(|| crate::coded(crate::ErrorKind::NotFound, tr_fmt!("No station {}", n)))).transpose()
}

fn proposal(plan: lists::Plan, unread: Vec<String>) -> Proposal {
    let rows = plan.entries.into_iter().map(|e| {
        let mut row = Row { kind: interchange::Kind::PlcPoint, key: e.key, foreign: String::new(), action: Action::Unchanged, object: e.symbol, matched: None, changes: Vec::new(), reason: String::new(), records_key: false };
        match e.outcome {
            Outcome::Change { before, after } => {
                row.action = Action::Change;
                row.changes = FIELDS.into_iter().zip(before.into_iter().zip(after)).filter(|(_, (old, new))| old != new)
                    .map(|(field, (old, new))| FieldChange { field: field.into(), old, new, conflict: false }).collect();
            }
            Outcome::Refused(why) => (row.action, row.reason) = (Action::Ambiguous, why),
            Outcome::Missing => row.action = Action::Missing,
            Outcome::Unchanged => {}
        }
        row
    });
    Proposal { system: "plc".into(), rows: rows.collect(), ignored: unread.into_iter().collect(), notes: plan.notes, ..Default::default() }
}

#[cfg(test)]
mod tests;
