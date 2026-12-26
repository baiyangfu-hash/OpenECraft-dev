//! What stays with a person (D-H1): releases, approvals and safety sign-offs, and what programs may change of the
//! check settings ([`AgentPolicy`]). One gate for every way in: it compares the project before and after a step, so that
//! the command, plugin, script or tool that made the step does not matter (`docs/architecture/automation.md`,
//! "Sign-offs and check settings").

use crate::engine::Origin;
use crate::error_kind::{coded, ErrorKind};
use crate::history::History;
use crate::inspection::Field;
use crate::model::checks::{Accepted, AgentChange, AgentPolicy, CheckEntry, CheckScheme, CheckSettings};
use crate::model::inspection::{Inspection, TestResult};
use crate::model::revision::{Revision, State};
use crate::model::Project;
use openecraft_i18n::{tr, tr_const, tr_fmt};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The checks whose findings only a person accepts: functional safety, and short circuit with what has to withstand it.
/// The check of the short-circuit current rating (SCCR) goes here when there is one.
pub const SAFETY_CHECKS: &[&str] = &["safety", "short_circuit", "busbar_ratings", "assembly_ratings"];

/// The trade of the [`SAFETY_CHECKS`]: a scheme limited to others does not run them.
pub const SAFETY_TRADE: &str = "electrical";

/// The check of a message code (`check.hash`) or finding key (`check.hash:…`).
fn check_of(code: &str) -> &str {
    code.split(['.', ':']).next().unwrap_or_default()
}

pub fn is_safety(code: &str) -> bool {
    SAFETY_CHECKS.contains(&check_of(code))
}

/// The name of an agent that gave none.
const MCP: &str = "MCP";

/// Who makes a step.
#[derive(Clone, Copy, Default)]
pub struct Maker<'a> {
    pub origin: Origin,
    /// The external plugin or stored script whose command it is.
    pub code: Option<&'a str>,
    /// The front end's name of the program ([`crate::history::Program`]); empty: by its origin.
    pub name: &'a str,
    pub date: &'a str,
    /// Asks the person at the terminal whether to complete what the text names (the command line only).
    pub ask: Option<fn(&str) -> bool>,
}

impl Maker<'_> {
    /// An edit in the editor that no plugin or script made.
    pub fn is_person(&self) -> bool {
        self.origin == Origin::Editor && self.code.is_none()
    }

    fn label(&self) -> String {
        let front = match (self.name.trim(), self.origin) {
            ("", Origin::Mcp) => MCP,
            ("", Origin::Cli) => "command line",
            ("", _) => "",
            (name, _) => name,
        };
        match self.code {
            // Started in the editor by hand or by an event: no agent has to do with it.
            Some(code) if front.is_empty() || matches!(self.origin, Origin::Editor | Origin::Plugin) => code.to_string(),
            Some(code) => format!("{code} ({front})"),
            None if front.is_empty() => "program".into(),
            None => front.to_string(),
        }
    }
}

/// [`settle`] for a step on top of `history`, made by `origin` through the plugin or script `code`.
pub fn settle_step(history: &History, after: &mut Project, origin: Origin, code: Option<&str>, ask: Option<fn(&str) -> bool>) -> Result<(), String> {
    let code = code.or_else(|| history.cause.as_ref().map(|c| c.plugin.as_str()));
    let maker = Maker { origin, code, name: &history.program.name, date: "", ask };
    if maker.is_person() {
        return Ok(());
    }
    let date = history.program.today.map(|today| today()).unwrap_or_default();
    settle(history.committed(), after, &Maker { date: &date, ..maker })
}

/// Refuses the step from `before` to `after` when it completes what stays with a person, or changes check settings its
/// maker may not; else records in `after` what a program changed of them. A step of a person passes as it is.
pub fn settle(before: &Project, after: &mut Project, maker: &Maker) -> Result<(), String> {
    if maker.is_person() {
        return Ok(());
    }
    if let Some(reason) = completed(before, after).or_else(|| not_allowed(before, after, &maker.label())) {
        // The answer of the person at the terminal makes it their step.
        return match maker.ask.filter(|_| maker.origin == Origin::Cli) {
            Some(ask) if ask(&reason) => Ok(()),
            _ => Err(coded(ErrorKind::Refused, reason)),
        };
    }
    if before.check_settings == after.check_settings && rules_of(before) == rules_of(after) {
        return Ok(());
    }
    let changes = check_changes(before, after);
    let by = maker.label();
    let s = &mut after.check_settings;
    for a in s.accepted.iter_mut().filter(|a| is_new(a, &before.check_settings.accepted)) {
        a.user.clone_from(&by);
        if a.date.is_empty() {
            a.date = maker.date.to_string();
        }
    }
    for x in s.suggestions.iter_mut().filter(|x| !before.check_settings.suggestions.contains(x)) {
        (x.by, x.date) = (by.clone(), maker.date.to_string());
    }
    // From the record before, whatever the program wrote there.
    s.agent_changes.clone_from(&before.check_settings.agent_changes);
    s.agent_changes.extend(changes.into_iter().map(|c| AgentChange { by: by.clone(), date: maker.date.to_string(), ..c }));
    Ok(())
}

/// What of the step from `before` to `after` stays with a person: the reason a program may not make it.
pub fn completed(before: &Project, after: &Project) -> Option<String> {
    if before.check_settings.agents != after.check_settings.agents {
        return Some(tr("What programs may change of the check settings is set by a person: in the check settings of the editor").into());
    }
    revisions(before, after).or_else(|| unlocked(before, after)).or_else(|| accepted(before, after)).or_else(|| inspected(&before.inspection, &after.inspection))
}

fn revisions(before: &Project, after: &Project) -> Option<String> {
    fn of(p: &Project, state: State) -> impl Iterator<Item = &Revision> {
        p.revisions.iter().filter(move |r| r.state == state)
    }
    // Shared as long as nobody wrote them.
    let same_pages = |a: &Revision, b: &Revision| Arc::ptr_eq(&a.pages.0, &b.pages.0) || a.pages == b.pages;
    let same = |a: &Revision, b: &Revision| {
        (&a.name, &a.date, &a.author, &a.description, a.round) == (&b.name, &b.date, &b.author, &b.description, b.round) && same_pages(a, b) && (Arc::ptr_eq(&a.project.0, &b.project.0) || a.project == b.project)
    };
    let (was, is): (Vec<_>, Vec<_>) = (of(before, State::Released).collect(), of(after, State::Released).collect());
    if !was.iter().all(|r| is.iter().any(|n| same(r, n))) {
        return Some(tr("A released revision is changed or deleted by a person only: in the Revisions pane of the editor").into());
    }
    if is.len() > was.len() {
        return Some(tr("Releasing a revision is left to a person: release it in the Revisions pane of the editor, then a program can start the next one as a draft").into());
    }
    let reviewed = |r: &Revision| of(after, State::InReview).filter(|n| n.name == r.name && n.round == r.round).all(|n| same_pages(r, n));
    if before.workflow != after.workflow || before.review.approvals != after.review.approvals || !of(before, State::InReview).all(reviewed) {
        return Some(tr("Approvals, the approvers and the pages under review are left to a person: in the Revisions pane of the editor").into());
    }
    if !was.is_empty() && before.info.revision != after.info.revision {
        return Some(tr("The revision index of a project with a released revision is set by its release, which is left to a person").into());
    }
    None
}

/// Released pages without a revision that takes their changes, and protections taken off.
fn unlocked(before: &Project, after: &Project) -> Option<String> {
    let open = after.revisions.iter().any(|r| matches!(r.state, State::Draft | State::InReview));
    let locked: BTreeSet<u64> = if open { BTreeSet::new() } else { before.pages.iter().filter(|p| p.locked && before.subproject_holding(p.id).is_none()).map(|p| p.id).collect() };
    if !locked.is_empty() && after.pages.iter().any(|p| !p.locked && locked.contains(&p.id)) {
        return Some(tr("Released pages are unlocked by a person, or by starting the next revision").into());
    }
    let (was, is) = (&before.protection, &after.protection);
    if was != is && !(was.objects.keys().all(|id| is.objects.contains_key(id)) && was.devices.keys().all(|id| is.devices.contains_key(id))) {
        return Some(tr("A protection is taken off by a person only: in the editor").into());
    }
    None
}

/// The acceptance is not among `before` as it is.
fn is_new(a: &Accepted, before: &[Accepted]) -> bool {
    // `keyed` follows from the checks.
    !before.iter().any(|b| Accepted { keyed: a.keyed, ..b.clone() } == *a)
}

fn accepted(before: &Project, after: &Project) -> Option<String> {
    let (was, is) = (&before.check_settings.accepted, &after.check_settings.accepted);
    if was == is {
        return None;
    }
    let mut new = is.iter().filter(|a| is_new(a, was));
    new.any(|a| is_safety(&a.id)).then(|| tr("A finding of a safety check is accepted by a person only: accept it in the Messages pane of the editor, or suggest it with suggest_check_change").into())
}

/// The answers that are a verdict and the names of who gave them.
fn verdicts(r: &TestResult) -> Vec<&str> {
    Field::ALL.into_iter().filter(|f| f.is_answer() || *f == Field::Tester).map(|f| f.get(r)).collect()
}

fn inspected(before: &Inspection, after: &Inspection) -> Option<String> {
    if before == after {
        return None;
    }
    let (b, a) = (&before.header, &after.header);
    // A renamed device keeps its results.
    let renamed = |was: &TestResult, now: &TestResult| TestResult { circuit: now.circuit.clone(), ..was.clone() } == *now;
    if !b.signed_by.is_empty() || !b.signed_on.is_empty() {
        let kept = a == b && before.sources.len() == after.sources.len() && before.results.len() == after.results.len() && before.results.iter().zip(&after.results).all(|(was, now)| renamed(was, now));
        return (!kept).then(|| tr("The inspection report is signed: a change takes the signature away, which is left to a person").into());
    }
    let named = |h: &crate::model::inspection::Header| (h.signed_by.clone(), h.signed_on.clone(), h.inspector.clone(), h.imd.clone(), h.checks.clone(), h.own_checks.clone());
    let same = |now: &TestResult| match before.result(&now.circuit) {
        Some(was) => verdicts(was) == verdicts(now),
        None => verdicts(now).iter().all(|v| v.is_empty()) || before.results.iter().any(|was| after.result(&was.circuit).is_none() && renamed(was, now)),
    };
    let lost = |was: &TestResult| verdicts(was).iter().any(|v| !v.is_empty()) && after.result(&was.circuit).is_none() && !after.results.iter().any(|now| renamed(was, now));
    if named(b) != named(a) || b.limits != a.limits || !after.results.iter().all(same) || before.results.iter().any(lost) {
        return Some(tr("The inspector, the tester, the answers OK and Not OK, the limits and the signature of the inspection report are left to a person: enter them in the editor. A program fills in the measured values").into());
    }
    None
}

/// Why the setting of the project ([`AgentPolicy`]) does not let a program make the step.
fn not_allowed(before: &Project, after: &Project, by: &str) -> Option<String> {
    let (was, is) = (&before.check_settings, &after.check_settings);
    // A program that ran on a copy has the name of its copy in it.
    let own = |user: &str| user.is_empty() || user == by || user == MCP;
    if was.accepted != is.accepted && is.accepted.iter().any(|a| !own(&a.user) && is_new(a, &was.accepted)) {
        return Some(tr("A program accepts a finding under its own name: leave out user").into());
    }
    match was.agents {
        AgentPolicy::All => None,
        AgentPolicy::SuggestSafety if rules_of(before) != rules_of(after) || (was != is && safety(was) != safety(is)) => {
            Some(tr("This project lets programs only suggest changes of the safety checks and the rule sets: use suggest_check_change, a person confirms it in the check settings of the editor").into())
        }
        AgentPolicy::SuggestSafety => None,
        AgentPolicy::None => (!check_changes(before, after).is_empty()).then(|| tr("This project lets programs change no check settings: use suggest_check_change, a person confirms it in the check settings of the editor").into()),
    }
}

/// The settings in effect for the safety checks.
fn safety(s: &CheckSettings) -> impl PartialEq + use<> {
    let s = upgraded(s);
    let checks: Vec<_> = SAFETY_CHECKS.iter().map(|c| (s.is_enabled(c), s.level(c))).collect();
    let of = |key: &String| is_safety(key);
    let active = s.active();
    let levels: BTreeMap<_, _> = active.map(|a| a.levels.iter().filter(|(k, _)| of(k)).map(|(k, l)| (k.clone(), *l)).collect()).unwrap_or_default();
    let types: BTreeMap<_, _> = active.map(|a| a.types.iter().filter(|(k, _)| of(k)).map(|(k, t)| (k.clone(), *t)).collect()).unwrap_or_default();
    (checks, levels, types, s.keeps_trade(SAFETY_TRADE), s.reopen_changed)
}

fn rules_of(p: &Project) -> (&[String], &[crate::model::rules::RuleSet]) {
    (&p.electrical.standards, &p.electrical.rule_sets)
}

/// With the fields of earlier versions in the scheme, as a command leaves them.
fn upgraded(s: &CheckSettings) -> CheckSettings {
    let mut s = s.clone();
    s.upgrade();
    s
}

const NO_SCHEME: &CheckScheme = &CheckScheme { id: String::new(), name: String::new(), origin: String::new(), description: String::new(), checks: BTreeMap::new(), levels: BTreeMap::new(), types: BTreeMap::new(), trades: Vec::new() };

/// What differs in the check settings and the rule sets, without who and when.
pub fn check_changes(before: &Project, after: &Project) -> Vec<AgentChange> {
    let (was, is) = (upgraded(&before.check_settings), upgraded(&after.check_settings));
    let mut out = Vec::new();
    let mut note = |setting: &str, name: String, before: String, after: String| {
        if before != after {
            out.push(AgentChange { setting: setting.into(), name, before, after, ..AgentChange::default() });
        }
    };
    let in_use = |s: &CheckSettings| s.active().map(|a| a.name.clone()).unwrap_or_default();
    note("scheme_in_use", String::new(), in_use(&was), in_use(&is));
    note("reopen_changed", String::new(), on(was.reopen_changed), on(is.reopen_changed));
    let ids: BTreeSet<&str> = was.schemes.iter().chain(&is.schemes).map(|s| s.id.as_str()).collect();
    for id in ids {
        let find = |s: &'_ CheckSettings| s.schemes.iter().position(|x| x.id == id);
        let (b, a) = (find(&was).map(|i| &was.schemes[i]), find(&is).map(|i| &is.schemes[i]));
        note("scheme", String::new(), b.map(|s| s.name.clone()).unwrap_or_default(), a.map(|s| s.name.clone()).unwrap_or_default());
        // A deleted scheme says nothing about single checks any more.
        let Some(a) = a else { continue };
        let b = b.unwrap_or(NO_SCHEME);
        let of = |name: &str| format!("{name} ({})", a.name);
        let checks: BTreeSet<&String> = b.checks.keys().chain(a.checks.keys()).collect();
        for c in checks {
            note("check", of(c), entry_text(c, b.checks.get(c)), entry_text(c, a.checks.get(c)));
        }
        let levels: BTreeSet<&String> = b.levels.keys().chain(a.levels.keys()).collect();
        for code in levels {
            let text = |s: &CheckScheme| s.levels.get(code).map(|l| l.key().to_string()).unwrap_or_default();
            note("level", of(code), text(b), text(a));
        }
        let types: BTreeSet<&String> = b.types.keys().chain(a.types.keys()).collect();
        for code in types {
            let text = |s: &CheckScheme| s.types.get(code).map(|t| t.key().to_string()).unwrap_or_default();
            note("type", of(code), text(b), text(a));
        }
        note("trades", a.name.clone(), b.trades.join(", "), a.trades.join(", "));
    }
    let (rb, ra) = (&before.electrical, &after.electrical);
    let standards: BTreeSet<&String> = rb.standards.iter().chain(&ra.standards).collect();
    for id in standards {
        note("rule_set", id.clone(), on(rb.standards.contains(id)), on(ra.standards.contains(id)));
    }
    let names: BTreeSet<&str> = rb.rule_sets.iter().chain(&ra.rule_sets).map(|r| r.name.as_str()).collect();
    for name in names {
        let find = |e: &'_ crate::model::electrical::Electrical| e.rule_sets.iter().position(|r| r.name == name);
        let (b, a) = (find(rb).map(|i| &rb.rule_sets[i]), find(ra).map(|i| &ra.rule_sets[i]));
        let state = |r: Option<&crate::model::rules::RuleSet>| r.map(|r| on(r.active)).unwrap_or_default();
        // Other limits or rules under the same name: the set before, so that nothing of it is lost.
        let content = |r: Option<&crate::model::rules::RuleSet>| r.and_then(|r| serde_json::to_string(r).ok()).unwrap_or_default();
        let other = |x: &crate::model::rules::RuleSet, y: &crate::model::rules::RuleSet| crate::model::rules::RuleSet { active: y.active, ..x.clone() } != *y;
        if a.zip(b).is_some_and(|(a, b)| other(a, b)) || (b.is_some() && a.is_none()) {
            note("rule_set", name.to_string(), content(b), content(a));
        } else {
            note("rule_set", name.to_string(), state(b), state(a));
        }
    }
    for a in is.accepted.iter().filter(|a| is_new(a, &was.accepted)) {
        let old = was.accepted.iter().find(|b| b.id == a.id);
        let text = |a: &Accepted| if a.note.is_empty() { a.message.clone() } else { format!("{}: {}", a.message, a.note) };
        out.push(AgentChange { setting: "accepted".into(), name: a.id.clone(), before: old.map(text).unwrap_or_default(), after: text(a), ..AgentChange::default() });
    }
    out
}

fn on(b: bool) -> String {
    if b { "on" } else { "off" }.into()
}

/// What a scheme says about `check`: on or off, its level and its category.
fn entry_text(check: &str, e: Option<&CheckEntry>) -> String {
    let default = CheckEntry { enabled: crate::model::checks::on_by_default(check), ..CheckEntry::default() };
    let e = e.unwrap_or(&default);
    let mut out = on(e.enabled);
    if let Some(l) = e.severity {
        out = format!("{out}, {}", l.key());
    }
    if !e.category.is_empty() {
        out = format!("{out}, {}", e.category);
    }
    out
}

/// The title of the kind of setting of a change ([`AgentChange::setting`]) in the current language.
pub fn setting_title(setting: &str) -> &str {
    match setting {
        "check" => tr(tr_const!("Check")),
        "level" => tr(tr_const!("Message level")),
        "type" => tr(tr_const!("Type of check")),
        "trades" => tr(tr_const!("Trades")),
        "scheme" => tr(tr_const!("Check scheme")),
        "scheme_in_use" => tr(tr_const!("Check scheme in use")),
        "reopen_changed" => tr(tr_const!("Show accepted messages again when their text changes")),
        "rule_set" => tr(tr_const!("Rule set")),
        "accepted" => tr(tr_const!("Accepted message")),
        other => other,
    }
}

/// A change as one line: what, the values, by whom and when.
pub fn change_text(c: &AgentChange) -> String {
    let value = |v: &str| if v.is_empty() { "–".to_string() } else { v.chars().take(120).collect() };
    let what = if c.name.is_empty() { setting_title(&c.setting).to_string() } else { format!("{} {}", setting_title(&c.setting), c.name) };
    tr_fmt!("{}: {} › {}, by {} {}", what, value(&c.before), value(&c.after), c.by, c.date)
}

/// What programs changed of the check settings since the last release: what a person looks at before the next one. All
/// of them when nothing is released, or by a build that kept no project with the release.
pub fn changes_since_release(prj: &Project) -> &[AgentChange] {
    let all = &prj.check_settings.agent_changes;
    let seen = crate::revision::last_released_index(prj).and_then(|i| crate::compare::kept_project(prj, i)).map_or(0, |p| p.check_settings.agent_changes.len());
    &all[seen.min(all.len())..]
}

#[cfg(test)]
mod tests;
