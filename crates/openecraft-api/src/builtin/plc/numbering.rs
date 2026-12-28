//! Commands of the numbering with PLC data (roadmap F10.11): the schemes and the run.

use crate::params::Args;
use crate::Ctx;
use openecraft_core::model::plc_hw::numbering::{Beyond, Extent, Group, Numbered, PointNumbering, FIELDS};
use openecraft_core::model::Project;
use openecraft_core::netlist::{connections, Netlist};
use openecraft_core::plc_numbering::{self, Overwrite};
use openecraft_i18n::{tr, tr_fmt};
use serde_json::{json, Value};

pub(super) const GROUPS: &[&str] = Numbered::KEYS;
pub(super) const EXTENTS: &[&str] = Extent::KEYS;

fn scheme_json(s: &PointNumbering) -> Value {
    json!({
        "name": s.name,
        "groups": s.groups.iter().map(|g| json!({ "group": g.of.key(), "extent": g.extent.key(), "format": g.format })).collect::<Vec<_>>(),
        "beyond": s.beyond.iter().map(|b| b.key()).collect::<Vec<_>>(),
        "problem": s.problem(),
    })
}

pub(super) fn list(prj: &Project) -> Value {
    json!({
        "schemes": prj.plc.numbering.iter().map(scheme_json).collect::<Vec<_>>(),
        "placeholders": FIELDS.iter().map(|(name, title)| json!({ "name": name, "title": tr(title) })).collect::<Vec<_>>(),
        "extents": Extent::ALL.iter().map(|e| json!({ "key": e.key(), "title": e.title() })).collect::<Vec<_>>(),
        "beyond": Beyond::ALL.iter().map(|b| json!({ "key": b.key(), "title": b.title() })).collect::<Vec<_>>(),
    })
}

fn not_found(name: &str) -> String {
    crate::coded(crate::ErrorKind::NotFound, tr_fmt!("No numbering scheme {}", name))
}

pub(super) fn set(ctx: &mut Ctx, a: &Args) -> Result<Value, String> {
    ctx.edit(|prj| {
        let name = a.req("name").trim();
        if name.is_empty() {
            return Err(tr_fmt!("Missing parameter: {}", "name"));
        }
        let at = prj.plc.numbering.iter().position(|s| s.name == name);
        if a.flag("remove") {
            prj.plc.numbering.remove(at.ok_or_else(|| not_found(name))?);
            return Ok(list(prj));
        }
        let mut scheme = at.map_or_else(|| PointNumbering { name: name.into(), ..Default::default() }, |i| prj.plc.numbering[i].clone());
        let of = a.str("group").and_then(Numbered::parse).unwrap_or_default();
        let (format, extent) = (a.str("format").map(str::trim), a.str("extent").and_then(Extent::parse));
        if format == Some("") {
            scheme.groups.retain(|g| g.of != of);
        } else if format.is_some() || extent.is_some() {
            if !scheme.groups.iter().any(|g| g.of == of) {
                scheme.groups.push(Group { of, ..Default::default() });
                scheme.groups.sort_by_key(|g| g.of);
            }
            for g in scheme.groups.iter_mut().filter(|g| g.of == of) {
                g.format = format.map_or_else(|| g.format.clone(), str::to_string);
                g.extent = extent.unwrap_or(g.extent);
            }
        }
        if let Some(text) = a.str("beyond") {
            let keys = crate::builtin::common::words(text);
            scheme.beyond = keys.into_iter().map(|k| Beyond::parse(k).ok_or_else(|| tr_fmt!("Unknown value {} for {}", k, "beyond"))).collect::<Result<_, _>>()?;
            scheme.beyond.sort_unstable();
            scheme.beyond.dedup();
        }
        if let Some(problem) = scheme.problem() {
            return Err(problem);
        }
        if let Some(new) = a.str("new_name").map(str::trim).filter(|n| !n.is_empty() && *n != name) {
            if prj.plc.numbering.iter().any(|s| s.name == new) {
                return Err(crate::coded(crate::ErrorKind::NameConflict, tr_fmt!("Numbering scheme {} exists already", new)));
            }
            scheme.name = new.into();
        }
        match at {
            Some(i) => prj.plc.numbering[i] = scheme,
            None => prj.plc.numbering.push(scheme),
        }
        Ok(list(prj))
    })
}

pub(super) fn run(ctx: &mut Ctx, a: &Args) -> Result<Value, String> {
    let prj = ctx.project();
    let scheme = match a.str("scheme").map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => prj.plc.numbering.iter().find(|s| s.name == name).ok_or_else(|| not_found(name))?,
        None => match prj.plc.numbering.as_slice() {
            [one] => one,
            [] => return Err(tr("The project has no scheme for the numbering with PLC data").into()),
            _ => return Err(tr("The project has several numbering schemes: name one").into()),
        },
    };
    let pages = crate::builtin::devices::page_list(prj, a.str("pages"))?;
    let points = a.ids("points");
    let overwrite = a.str("overwrite").and_then(Overwrite::parse).unwrap_or_default();
    let (nl, open) = (Netlist::build(prj, true), Netlist::build(prj, false));
    let rows = plc_numbering::plan(prj, &nl, &connections(prj, &nl, &open), scheme, &pages, &points, overwrite)?;
    let shown = |refused: bool| -> Vec<Value> {
        rows.iter()
            .filter(|r| r.refused.is_empty() != refused)
            .map(|r| {
                let mut v = json!({ "kind": r.of.key(), "tag": r.tag, "old": r.old, "new": r.new, "address": r.address, "page": prj.pages[r.at.0].name, "symbol": r.at.1 });
                if refused {
                    v["reason"] = r.refused.as_str().into();
                }
                v
            })
            .collect()
    };
    let answer = json!({ "scheme": scheme.name, "numbered": shown(false), "refused": shown(true) });
    if !a.flag("dry_run") {
        let mark = a.value("mark").is_none() || a.flag("mark");
        ctx.edit(|prj| {
            plc_numbering::apply(prj, &rows, mark);
            Ok(())
        })?;
    }
    Ok(answer)
}
