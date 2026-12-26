use super::*;
use crate::model::checks::Level;
use crate::revision;

fn project() -> Project {
    crate::sample::demo_project()
}

fn agent() -> Maker<'static> {
    Maker { origin: Origin::Mcp, name: "MCP (test)", date: "2026-12-26", ..Maker::default() }
}

/// What `maker` gets for the change `f` of `before`.
fn step(before: &Project, maker: &Maker, f: impl FnOnce(&mut Project)) -> Result<Project, String> {
    let mut after = before.clone();
    f(&mut after);
    settle(before, &mut after, maker).map(|()| after)
}

fn released() -> Project {
    let mut prj = project();
    prj.workflow = Default::default();
    revision::create(&mut prj, "A", "2026-01-01", "Anna", "first", true);
    prj
}

#[test]
fn a_person_does_everything_and_nothing_is_recorded() {
    let prj = released();
    let done = step(&prj, &Maker::default(), |p| {
        revision::delete(p, p.revisions.len() - 1).unwrap();
        p.check_settings.agents = AgentPolicy::None;
        p.check_settings.set_enabled("safety", false);
        p.check_settings.accepted.push(Accepted { id: "safety.1:2:3".into(), user: "Anna".into(), ..Default::default() });
    })
    .unwrap();
    assert!(done.check_settings.agent_changes.is_empty());
}

#[test]
fn a_program_releases_nothing_and_touches_no_release() {
    let prj = released();
    let last = prj.revisions.len() - 1;
    type Edit = fn(&mut Project, usize);
    let edits: [(&str, Edit); 7] = [
        ("release", |p, _| revision::create(p, "B", "", "", "", false)),
        ("delete", |p, i| _ = revision::delete(p, i).unwrap()),
        ("edit", |p, i| revision::edit(p, i, None, Some("Bob"), None).unwrap()),
        ("pages", |p, i| Arc::make_mut(&mut p.revisions[i].pages.0).truncate(1)),
        ("approvers", |p, _| p.workflow.approvers.push("Bob".into())),
        ("index", |p, _| p.info.revision = "Z".into()),
        ("unlock", |p, _| p.pages[0].locked = false),
    ];
    for (name, f) in edits {
        assert!(step(&prj, &agent(), |p| f(p, last)).is_err(), "{name}");
    }
    // Preparing the next one works: a draft that takes the change of a released page.
    let id = prj.pages[0].id;
    let next = step(&prj, &agent(), |p| _ = revision::start_next(p, &[id], "", "").unwrap()).unwrap();
    assert_eq!(next.revisions.last().unwrap().state, State::Draft);
}

#[test]
fn starting_a_revision_where_nothing_is_released_would_release_one() {
    let mut prj = project();
    prj.revisions.clear();
    prj.pages[0].locked = true;
    let id = prj.pages[0].id;
    assert!(step(&prj, &agent(), |p| _ = revision::start_next(p, &[id], "", "").unwrap()).is_err());
}

#[test]
fn approvals_and_the_pages_under_review_stay() {
    let mut prj = project();
    prj.workflow.approvers = vec!["Anna".into()];
    revision::create(&mut prj, "R1", "", "", "", false);
    let i = prj.revisions.len() - 1;
    // Submitting prepares, deciding completes.
    let sent = step(&prj, &agent(), |p| revision::submit(p, i).unwrap()).unwrap();
    assert!(step(&sent, &agent(), |p| revision::decide(p, i, "Anna", "", true, "").unwrap()).is_err());
    assert!(step(&sent, &agent(), |p| Arc::make_mut(&mut p.revisions[i].pages.0).truncate(1)).is_err());
}

#[test]
fn a_protection_is_only_put_on() {
    let prj = project();
    let id = prj.pages[0].id;
    let on = step(&prj, &agent(), |p| _ = p.protection.objects.insert(id, Default::default())).unwrap();
    assert!(step(&on, &agent(), |p| p.protection.objects.clear()).is_err());
}

#[test]
fn safety_findings_are_accepted_by_a_person_and_others_under_the_own_name() {
    let prj = project();
    let accept = |id: &str, user: &str| Accepted { id: id.into(), user: user.into(), note: "checked".into(), ..Default::default() };
    for check in SAFETY_CHECKS {
        assert!(step(&prj, &agent(), |p| p.check_settings.accepted.push(accept(&format!("{check}.1a:2:3"), ""))).is_err(), "{check}");
    }
    let e = step(&prj, &agent(), |p| p.check_settings.accepted.push(accept("wires.1a:2:3", "Anna"))).unwrap_err();
    assert!(e.contains("own name"), "{e}");
    let done = step(&prj, &agent(), |p| p.check_settings.accepted.push(accept("wires.1a:2:3", ""))).unwrap();
    let a = done.check_settings.accepted.last().unwrap();
    assert_eq!((a.user.as_str(), a.date.as_str()), ("MCP (test)", "2026-12-26"));
    assert_eq!(done.check_settings.agent_changes.last().unwrap().setting, "accepted");
    // Applied from a copy an agent without a name worked on.
    let copy = step(&prj, &Maker { name: "", ..agent() }, |p| p.check_settings.accepted.push(accept("wires.1a:2:3", ""))).unwrap();
    let applied = step(&prj, &agent(), |p| *p = copy.clone()).unwrap();
    assert_eq!(applied.check_settings, done.check_settings);
    // Pointed at another finding it is another acceptance.
    assert!(step(&done, &agent(), |p| p.check_settings.accepted.last_mut().unwrap().id = "safety.1a:2:3".into()).is_err());
    // Taken back it counts again: allowed.
    assert!(step(&done, &agent(), |p| p.check_settings.accepted.clear()).is_ok());
}

#[test]
fn the_inspection_report_is_filled_in_but_not_signed() {
    let mut prj = project();
    prj.inspection.results.push(TestResult { circuit: "-F1".into(), polarity: "ok".into(), tester: "Anna".into(), ..Default::default() });
    let edits: [fn(&mut Inspection); 8] = [
        |i| i.header.signed_by = "Anna".into(),
        |i| i.header.signed_on = "2026-12-26".into(),
        |i| i.header.inspector = "Anna".into(),
        |i| _ = i.header.checks.insert("labels".into(), "ok".into()),
        |i| _ = i.header.limits.insert("insulation".into(), 0.1),
        |i| i.results[0].polarity = "failed".into(),
        |i| i.results[0].tester = "Bob".into(),
        |i| i.results.clear(),
    ];
    for (n, f) in edits.into_iter().enumerate() {
        assert!(step(&prj, &agent(), |p| f(&mut p.inspection)).is_err(), "{n}");
    }
    let measured = |p: &mut Project| {
        p.inspection.results[0].insulation = "500".into();
        p.inspection.header.ze = "0.2".into();
    };
    step(&prj, &agent(), measured).unwrap();
    step(&prj, &agent(), |p| p.inspection.results[0].circuit = "-F2".into()).unwrap();
    // Signed: no change, which would take the signature away.
    prj.inspection.header.signed_by = "Anna".into();
    assert!(step(&prj, &agent(), measured).is_err());
    step(&prj, &agent(), |p| p.inspection.results[0].circuit = "-F2".into()).unwrap();
}

#[test]
fn the_setting_decides_about_check_settings() {
    let off = |check: &'static str| move |p: &mut Project| p.check_settings.set_enabled(check, false);
    let mut prj = project();
    // The default records: what, the value before, who and when.
    let done = step(&prj, &agent(), off("safety")).unwrap();
    let c = done.check_settings.agent_changes.iter().find(|c| c.setting == "check").unwrap();
    assert_eq!((c.before.as_str(), c.after.as_str(), c.by.as_str(), c.date.as_str()), ("on", "off", "MCP (test)", "2026-12-26"));
    assert!(c.name.starts_with("safety"));
    assert_eq!(changes_since_release(&done), done.check_settings.agent_changes.as_slice());

    prj.check_settings.agents = AgentPolicy::SuggestSafety;
    step(&prj, &agent(), off("wires")).unwrap();
    let edits: [fn(&mut Project); 7] = [
        |p| p.check_settings.set_enabled("safety", false),
        |p| p.check_settings.set_level("short_circuit.1a", Some(Level::Off)),
        |p| p.check_settings.active_mut().trades = vec!["fluid".into()],
        |p| p.check_settings.active_mut().change("safety", |e| e.severity = Some(Level::Info)),
        |p| p.check_settings.reopen_changed = !p.check_settings.reopen_changed,
        |p| p.electrical.standards.push("x".into()),
        |p| p.electrical.rule_sets.push(crate::model::rules::RuleSet { name: "x".into(), ..Default::default() }),
    ];
    for (n, f) in edits.into_iter().enumerate() {
        assert!(step(&prj, &agent(), f).is_err(), "{n}");
    }
    // A scheme that is not used may switch it off, using it may not.
    let made = step(&prj, &agent(), |p| {
        let mut s = CheckScheme { name: "weak".into(), ..Default::default() };
        s.change("safety", |e| e.enabled = false);
        p.check_settings.add(s);
    })
    .unwrap();
    let id = made.check_settings.find("weak").unwrap().id.clone();
    assert!(step(&made, &agent(), |p| p.check_settings.scheme_id = id).is_err());

    prj.check_settings.agents = AgentPolicy::None;
    assert!(step(&prj, &agent(), off("wires")).is_err());
    assert!(step(&prj, &agent(), |p| p.check_settings.accepted.push(Accepted { id: "wires.1:2:3".into(), ..Default::default() })).is_err());
    step(&prj, &agent(), |p| p.info.name = "other".into()).unwrap();
}

#[test]
fn a_program_changes_neither_the_setting_nor_the_record() {
    let mut prj = project();
    for (from, to) in [(AgentPolicy::None, AgentPolicy::All), (AgentPolicy::All, AgentPolicy::None)] {
        prj.check_settings.agents = from;
        assert!(step(&prj, &agent(), |p| p.check_settings.agents = to).is_err());
        assert!(step(&prj, &agent(), |p| p.check_settings = CheckSettings { agents: to, ..Default::default() }).is_err());
    }
    prj.check_settings.agents = AgentPolicy::All;
    let done = step(&prj, &agent(), |p| p.check_settings.set_enabled("wires", false)).unwrap();
    let cleared = step(&done, &agent(), |p| p.check_settings.agent_changes.clear()).unwrap();
    assert_eq!(cleared.check_settings.agent_changes, done.check_settings.agent_changes);
}

#[test]
fn only_the_command_line_asks() {
    let prj = released();
    let i = prj.revisions.len() - 1;
    let run = |origin, ask: fn(&str) -> bool| step(&prj, &Maker { origin, ask: Some(ask), ..agent() }, |p| _ = revision::delete(p, i).unwrap());
    assert!(run(Origin::Cli, |_| true).is_ok());
    assert!(run(Origin::Cli, |_| false).is_err());
    assert!(run(Origin::Mcp, |_| true).is_err());
    assert!(run(Origin::Plugin, |_| true).is_err());
}

#[test]
fn code_in_the_editor_is_no_person() {
    let prj = released();
    let i = prj.revisions.len() - 1;
    let maker = Maker { code: Some("acme"), ..Maker::default() };
    assert!(step(&prj, &maker, |p| _ = revision::delete(p, i).unwrap()).is_err());
    let done = step(&prj, &maker, |p| p.check_settings.set_enabled("wires", false)).unwrap();
    assert_eq!(done.check_settings.agent_changes[0].by, "acme");
}

#[test]
fn a_project_without_the_setting_lets_programs_change_all() {
    let s: CheckSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(s.agents, AgentPolicy::All);
    assert_eq!(serde_json::to_string(&s).unwrap().contains("agents"), false);
    // One of a newer build is taken strictly.
    let s: CheckSettings = serde_json::from_str(r#"{"agents":"ask_first"}"#).unwrap();
    assert_eq!(s.agents, AgentPolicy::None);
}

#[test]
fn the_record_starts_anew_with_a_release() {
    let prj = project();
    let done = step(&prj, &agent(), |p| p.check_settings.set_enabled("wires", false)).unwrap();
    let mut next = done.clone();
    next.workflow = Default::default();
    revision::create(&mut next, "A", "", "", "", false);
    assert!(changes_since_release(&next).is_empty());
    let more = step(&next, &agent(), |p| p.check_settings.set_enabled("emc", false)).unwrap();
    assert_eq!(changes_since_release(&more).len(), 1);
    assert!(change_text(&changes_since_release(&more)[0]).contains("emc"));
}
