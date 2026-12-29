//! Values of a rescue copy nobody could tell: kept in the check settings, and a finding of the checks until each is entered,
//! so that a check that is silent without the value never looks passed.

use super::Project;
use crate::model::checks::UnknownValue;
use serde_json::Value;

/// The steps to the place `path` of `project` that hold when lists change: an entry by its id, its part number or
/// pin, or the two types it coordinates where only it has them, else by its place.
pub fn steps_to(project: &Value, path: &str) -> Vec<String> {
    let (mut at, mut out) = (Some(project), Vec::new());
    for step in super::steps(path) {
        out.push(match (&step, at) {
            (super::Step::Index(i), Some(Value::Array(list))) => {
                let own = list.get(*i).and_then(key).filter(|own| list.iter().filter(|v| key(v).as_ref() == Some(own)).count() == 1);
                own.unwrap_or_else(|| i.to_string())
            }
            (super::Step::Index(i), _) => i.to_string(),
            (super::Step::Field(name), _) => name.clone(),
        });
        at = at.and_then(|v| step.of(v));
    }
    out
}

/// What names the entry `v` of a list: `key=value`, several on lines of their own.
fn key(v: &Value) -> Option<String> {
    let named = |key: &str| v.get(key).filter(|v| v.as_u64().is_some_and(|n| n > 0) || v.as_str().is_some_and(|s| !s.is_empty())).map(|v| format!("{key}={}", text(v)));
    let both = || Some(format!("{}\n{}", named("upstream")?, named("downstream")?));
    ["id", "number", "pin"].into_iter().find_map(named).or_else(both)
}

fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

fn step<'a>(v: &'a Value, step: &str) -> Option<&'a Value> {
    match v {
        Value::Array(list) if step.contains('=') => {
            let has = |v: &Value| step.lines().filter_map(|line| line.split_once('=')).all(|(key, own)| v.get(key).is_some_and(|v| text(v) == own));
            list.iter().find(|v| has(v))
        }
        Value::Array(list) => list.get(step.parse::<usize>().ok()?),
        _ => v.get(step),
    }
}

/// Whether nobody entered the value yet: the object is there and holds what the copy put in, or nothing.
pub fn is_unknown(prj: &Project, value: &UnknownValue) -> bool {
    let Some((name, way)) = value.at.split_first() else { return false };
    // Only the field it stands in is written as JSON, of the pages and parts only the one named.
    let one = way.first().and_then(|first| first.split_once('='));
    let (root, way) = match (name.as_str(), one) {
        ("parts", Some(("number", number))) => (prj.parts.iter().find(|p| p.number == number).map(serde_json::to_value), &way[1..]),
        ("pages", Some(("id", id))) => (prj.pages.iter().find(|pg| pg.id.to_string() == id).map(|pg| crate::model::graphics_apart(|| serde_json::to_value(pg))), &way[1..]),
        ("electrical", _) => (Some(serde_json::to_value(&prj.electrical)), way),
        ("cables", _) => (Some(serde_json::to_value(&prj.cables)), way),
        ("layout", _) => (Some(serde_json::to_value(&prj.layout)), way),
        _ => (Some(serde_json::to_value(prj)), &value.at[..]),
    };
    let (Some(Ok(root)), Some((field, way))) = (root, way.split_last()) else { return false };
    let mut object = &root;
    for (i, name) in way.iter().enumerate() {
        object = match (step(object, name), object) {
            (Some(Value::Null), _) | (None, Value::Array(_)) => return false,
            (Some(next), _) => next,
            // A group of fields with their defaults is not written, an empty list neither: its entry is gone. The transformer is
            // a group there may be none of.
            (None, _) => return name != "transformer" && !way[i + 1..].iter().any(|step| step.contains('=') || step.parse::<usize>().is_ok()),
        };
    }
    step(object, field).is_none_or(|now| now.is_null() || now.as_f64() == Some(value.value))
}

/// The values of rescue copies nobody entered yet.
pub fn unknown(prj: &Project) -> impl Iterator<Item = &UnknownValue> {
    prj.check_settings.unknown_values.iter().filter(|value| is_unknown(prj, value))
}

#[cfg(test)]
mod tests;
