use super::*;

/// A version of an item in the model of [`no_state_is_replaced_unasked_by_one_not_made_from_it`]: what it was really
/// made from, which the rule has to find out from the lines alone.
#[derive(Clone)]
struct Version {
    content: &'static str,
    number: usize,
    /// The versions it was made from, itself included.
    made_from: BTreeSet<usize>,
    /// Their contents in order, its own last.
    contents: Vec<&'static str>,
}

/// One item in the project (its undo steps) and in the master, with their histories.
#[derive(Clone)]
struct Model {
    project: Vec<Version>,
    ours: Vec<Step<'static>>,
    master: Version,
    theirs: Vec<Step<'static>>,
    /// The contents the project had in turn, since the master last had one from it.
    held: Vec<&'static str>,
    /// The versions and lines made so far.
    count: usize,
}

#[derive(Default)]
struct Seen {
    histories: usize,
    sent: usize,
    returned: usize,
    /// Those in which a sync takes the master's state unasked, and those in which the project went back to its own.
    taken: usize,
    kept: usize,
}

impl Model {
    /// With the line that made the item, or without: it is older than the history.
    fn new(born: bool) -> Model {
        let first = Version { content: "a", number: 0, made_from: BTreeSet::from([0]), contents: vec!["a"] };
        let line = Step { line: ("master", 0), hash: Some("a"), prev: Vec::new() };
        let lines = if born { vec![line] } else { Vec::new() };
        Model { project: vec![first.clone()], ours: lines.clone(), master: first, theirs: lines, held: vec!["a"], count: 0 }
    }

    fn edited(&mut self, from: &Version, content: &'static str) -> Version {
        self.count += 1;
        let mut next = Version { content, number: self.count, ..from.clone() };
        next.made_from.insert(self.count);
        next.contents.push(content);
        next
    }

    fn line(&mut self, copy: &'static str, hash: &'static str, prev: &'static str) -> Step<'static> {
        self.count += 1;
        Step { line: (copy, self.count as u64), hash: Some(hash), prev: vec![prev] }
    }

    fn now(&self) -> &Version {
        &self.project[self.project.len() - 1]
    }

    /// The master's state is the one the project went on from, or the same content reached over the same contents.
    fn built_on_the_master(&self) -> bool {
        let (now, there) = (self.now(), &self.master);
        let earlier = &there.contents[..there.contents.len() - 1];
        now.made_from.contains(&there.number) || now.contents.iter().enumerate().any(|(i, c)| *c == there.content && earlier.iter().all(|e| *e == there.content && !earlier.iter().any(|o| o != e) || now.contents[..i].contains(e)))
    }

    /// The master really went on from the project's content, and the project had none of the contents after it: it would
    /// have gone back from that one. A content of its own that it left for this one is no decision against the master.
    fn takes_nothing_from_the_project(&self) -> bool {
        let (now, there) = (self.now().content, &self.master.contents);
        there.iter().rposition(|c| *c == now).is_some_and(|at| self.held.iter().all(|h| *h == now || !there[at..].contains(h)))
    }

    /// Every way to go on with up to `edits` steps of the project and `master` of the master.
    fn go_on(&self, edits: usize, master: usize, seen: &mut Seen) {
        seen.histories += 1;
        let (now, there) = (self.now().content, self.master.content);
        if master > 0 {
            for content in ["a", "b", "c"].into_iter().filter(|c| *c != there) {
                let mut next = self.clone();
                next.master = next.edited(&self.master, content);
                let line = next.line("master", content, there);
                next.theirs.push(line);
                next.go_on(edits, master - 1, seen);
            }
        }
        let standing = if now == there { Standing::Uncertain } else { standing(now, there, &self.ours, &self.theirs, Replaced::Master) };
        let taken = if now == there { Standing::Uncertain } else { super::standing(there, now, &self.theirs, &self.ours, Replaced::Project) };
        if taken == Standing::Builds {
            seen.taken += 1;
            assert!(self.takes_nothing_from_the_project(), "{there} made over {:?} replaces {now} of a project that had {:?}\nproject {:#?}\nmaster {:#?}", self.master.contents, self.held, self.ours, self.theirs);
        }
        seen.kept += usize::from(taken == Standing::Returned);
        if standing == Standing::Builds {
            seen.sent += 1;
            assert!(self.built_on_the_master(), "{now} made over {:?} replaces {there} made over {:?}\nproject {:#?}\nmaster {:#?}", self.now().contents, self.master.contents, self.ours, self.theirs);
        }
        seen.returned += usize::from(standing == Standing::Returned);
        if edits == 0 {
            return;
        }
        for content in ["a", "b", "c"].into_iter().filter(|c| *c != now) {
            let mut next = self.clone();
            let version = next.edited(self.now(), content);
            next.project.push(version);
            next.held.push(content);
            let line = next.line("project", content, now);
            next.ours.push(line);
            next.go_on(edits - 1, master, seen);
        }
        if self.project.len() > 1 {
            let mut next = self.clone();
            next.project.pop();
            next.held.push(next.now().content);
            let line = next.line("project", next.now().content, now);
            next.ours.push(line);
            next.go_on(edits - 1, master, seen);
        }
        if now == there {
            return;
        }
        let missing = |of: &[Step<'static>], there: &[Step<'static>]| of.iter().filter(|s| !there.iter().any(|t| t.line == s.line)).cloned().collect::<Vec<_>>();
        // The master's state taken, by default or by name.
        let mut next = self.clone();
        next.ours.extend(missing(&self.theirs, &self.ours));
        let line = next.line("project", there, now);
        next.ours.push(line);
        next.project.push(self.master.clone());
        next.held.push(there);
        next.go_on(edits - 1, master, seen);
        // The project's state sent, unasked or by name.
        if standing != Standing::Returned {
            let mut next = self.clone();
            next.theirs.extend(missing(&self.ours, &self.theirs));
            let line = next.line("sender", now, there);
            next.theirs.push(line);
            next.master = self.now().clone();
            next.held = vec![now];
            next.go_on(edits - 1, master, seen);
        }
    }
}

#[test]
fn no_state_is_replaced_unasked_by_one_not_made_from_it() {
    let mut seen = Seen::default();
    for born in [true, false] {
        Model::new(born).go_on(4, 4, &mut seen);
    }
    let Seen { histories, sent, returned, taken, kept } = seen;
    assert!(histories > 10_000 && sent > 0 && returned > 0 && taken > 0 && kept > 0, "{histories} histories, {sent} sent, {returned} returned, {taken} taken, {kept} kept");
}

#[test]
fn everyday_changes_are_sent_and_taken_unasked() {
    for (way, sent) in [("b", true), ("bc", true), ("b<c", true), ("Bsc", true), ("b>c", true), ("Bs>c", true), ("Bs<", false), ("Bs<c", false), ("b>A", false), ("b>Ac", false), ("b<bc", false), ("bB", false), ("Bb", false), ("cB", false)] {
        let m = walk(way);
        let (now, there) = (m.now().content, m.master.content);
        assert_eq!(now != there && standing(now, there, &m.ours, &m.theirs, Replaced::Master) == Standing::Builds, sent, "{way} >");
    }
    for (way, taken) in [("B", true), ("BC", true), ("BsC", true), ("Bs<sC", true), ("c<B", true), ("cBsD", true), ("b>C", true), ("Bs<b>C", true), ("Bs<C", false), ("Bs<dC", false), ("cB", false), ("Bs<", false), ("BsAC", false), ("b>c", false)] {
        let m = walk(way);
        let (now, there) = (m.now().content, m.master.content);
        assert_eq!(now != there && standing(there, now, &m.theirs, &m.ours, Replaced::Project) == Standing::Builds, taken, "{way} s");
    }
}

/// The histories after the steps `way`, from the state `a` on both sides. Letters: the project's edit to that state; `<` undo,
/// `s` the master's state taken, `>` sent; capitals: an edit of the master.
fn walk(way: &str) -> Model {
    let mut m = Model::new(true);
    for step in way.chars() {
        let (now, there) = (m.now().content, m.master.content);
        match step {
            '<' => {
                m.project.pop();
                let line = m.line("project", m.now().content, now);
                m.ours.push(line);
            }
            's' => {
                m.ours.extend(m.theirs.iter().filter(|s| !m.ours.iter().any(|t| t.line == s.line)).cloned().collect::<Vec<_>>());
                let line = m.line("project", there, now);
                m.ours.push(line);
                m.project.push(m.master.clone());
            }
            '>' => {
                m.theirs.extend(m.ours.iter().filter(|s| !m.theirs.iter().any(|t| t.line == s.line)).cloned().collect::<Vec<_>>());
                if now != there {
                    let line = m.line("sender", now, there);
                    m.theirs.push(line);
                }
                m.master = m.now().clone();
            }
            _ => {
                let content = ["a", "b", "c", "d"].into_iter().find(|c| c.contains(step.to_ascii_lowercase())).unwrap();
                if step.is_ascii_uppercase() {
                    m.master = m.edited(&m.master.clone(), content);
                    let line = m.line("master", content, there);
                    m.theirs.push(line);
                } else {
                    let next = m.edited(&m.now().clone(), content);
                    m.project.push(next);
                    let line = m.line("project", content, now);
                    m.ours.push(line);
                }
            }
        }
    }
    m
}
