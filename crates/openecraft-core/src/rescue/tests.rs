use super::*;
use crate::document::Document;
use crate::model::{Page, PageKind};
use crate::sample::demo_project;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openecraft-rescue-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The demo with an embedded file and a revision, which a project folder keeps in files of their own.
fn project() -> Project {
    let mut prj = demo_project();
    let id = prj.new_id();
    let mut doc = Page::new(id, "8", "Data sheet", PageKind::Document);
    *doc.graphics_mut().document_mut() = Some(Document::new("sheet.pdf", b"%PDF-1.4 test"));
    prj.pages.push(doc);
    prj.normalize();
    prj.sync_device_ids();
    prj.cables[0].length = 77.125;
    crate::revision::add_checkpoint(&mut prj, "R1", "2026-12-28", "Ann", "").unwrap();
    prj.cables[0].length = 78.125;
    prj
}

/// Every file below `dir` that holds the length, with `null` in its place.
fn damage(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
        if entry.is_dir() {
            damage(&entry);
        } else if let Ok(text) = std::fs::read_to_string(&entry) {
            if entry.extension().is_some_and(|e| e == "json" || e == "oec") && text.contains("78.125") {
                std::fs::write(&entry, text.replace("78.125", "null")).unwrap();
            }
        }
    }
}

/// The copy of a project that cannot be opened has everything the original has: drawings, embedded files, revisions.
#[test]
fn a_project_that_cannot_be_opened_is_copied_whole() {
    let prj = project();
    for name in ["Plant/Plant.oecproj", "Plant.oec"] {
        let dir = temp_dir(&name.replace('/', "-"));
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        projects::write_new(&path, &prj, &Default::default(), &[]).unwrap();
        let path = if path.is_file() { path } else { std::fs::read_dir(dir.join("Plant")).unwrap().flatten().map(|e| e.path()).find(|p| crate::store::layout::is_manifest(p)).unwrap() };
        // As it opens and is copied before it is damaged.
        let sound = dir.join("Sound.oec");
        projects::write_new(&sound, &projects::peek_path(&path).unwrap().0, &Default::default(), &[]).unwrap();
        let original = projects::peek_path(&sound).unwrap().0.to_json();
        std::fs::remove_file(sound).unwrap();
        damage(&dir);
        let e = projects::peek_path(&path).err().unwrap();
        assert!(e.contains("cables[0].length") && e.contains(&prj.cables[0].tag), "{e}");
        let rescue = Rescue::of_path(&path).unwrap().unwrap();
        assert_eq!(rescue.asked().iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["cables[0].length"], "{name}");
        for to in ["Copy.oec", "Copy.oecz"] {
            let to = dir.join(to);
            assert!(rescue.write(&BTreeMap::new(), "Ann", "2026-12-28", &to).unwrap_err().contains("cables[0].length") && !to.exists());
            let lines = rescue.write(&[("cables[0].length".to_string(), 78.125)].into(), "Ann", "2026-12-28", &to).unwrap();
            assert_eq!(lines.len(), 1);
            let (mut copy, ..) = projects::peek_path(&to).unwrap();
            assert!(copy.info.properties.remove(crate::model::unreadable::copy::NOTE).unwrap().contains("entered by Ann"));
            let copied = copy.to_json();
            assert!(copied.contains("sheet.pdf") && copy.revisions.len() == 1 && copy.revisions[0].pages.0.len() == prj.revisions[0].pages.0.len());
            for (at, (a, b)) in original.lines().zip(copied.lines()).enumerate() {
                assert_eq!(a, b, "{name} line {at}");
            }
            assert_eq!(original.len(), copied.len());
            assert!(rescue.write(&[("cables[0].length".to_string(), 78.125)].into(), "Ann", "", &to).is_err(), "never over a file");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_sound_project_and_one_damaged_otherwise_are_no_rescue() {
    let dir = temp_dir("otherwise");
    let path = dir.join("Plant.oec");
    std::fs::write(&path, demo_project().to_json()).unwrap();
    assert!(Rescue::of_path(&path).unwrap().is_none() && Rescue::of_project(&demo_project()).unwrap().is_none());
    std::fs::write(&path, "{ \"pages\": 7 }").unwrap();
    assert!(Rescue::of_path(&path).is_err() && Rescue::of_path(&dir.join("gone.oec")).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// A program completes no sign-off with a copy: over a released revision it makes none, a person does; and what it enters for
/// the safety checks is recorded as its change.
#[test]
fn a_copy_of_a_program_leaves_sign_offs_to_a_person() {
    let mut prj = demo_project();
    prj.electrical.supply.voltage = f32::INFINITY;
    let values: BTreeMap<_, _> = [("electrical.supply.voltage".to_string(), 400.0)].into();
    let rescue = |prj: &Project| Rescue::of_project(prj).unwrap().unwrap();
    let (copy, _) = rescue(&prj).by_program("MCP".into()).copy(&values, "MCP", "2026-12-28").unwrap();
    let changes = &copy.check_settings.agent_changes;
    assert!(changes.iter().any(|c| c.safety && c.by == "MCP" && c.name.contains("supply.voltage") && c.after == "400.0"), "{changes:?}");
    assert!(rescue(&prj).copy(&values, "Ann", "").unwrap().0.check_settings.agent_changes.is_empty(), "a person");
    // The revision holds a copy of the number.
    prj.electrical.supply.voltage = 400.0;
    prj.pages[0].scale = f32::NAN;
    crate::revision::create(&mut prj, "A", "2026-12-28", "Ann", "", false);
    prj.revisions[0].state = crate::model::revision::State::Released;
    let missing = rescue(&prj);
    assert!(missing.missing().iter().any(|m| m.path.starts_with("revisions[0]")), "{:?}", missing.missing());
    let values: BTreeMap<_, _> = [("pages[0].scale".to_string(), 1.0)].into();
    let e = missing.by_program("MCP".into()).copy(&values, "MCP", "").unwrap_err();
    assert!(e.contains("released revision") && e.contains("Rescue copy") && crate::error_kind::kind_of(&e) == ErrorKind::Refused, "{e}");
    assert!(rescue(&prj).copy(&values, "Ann", "").is_ok(), "a person");
}
