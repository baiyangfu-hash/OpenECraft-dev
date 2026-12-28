use super::*;
use crate::session::folding::{gated, names, open, rarely, rename_page, threads};
use openecraft_core::store::fold;
use std::time::{Duration, Instant};

/// Frames of the editor until nothing is left to wait for.
fn until_settled(s: &mut Session) {
    let start = Instant::now();
    while !s.settle() {
        assert!(start.elapsed() < Duration::from_secs(30), "waited in vain");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Another program has the turn of the folder: what leaves the project waits in the frames, not on the window's thread.
#[test]
fn the_window_does_not_wait_for_the_lock_before_the_project_is_left() {
    let dir = std::env::temp_dir().join(format!("openecraft-session-settle-turn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let manifest = dir.join("plant.oecproj");
    ProjectFolderStore::create(&manifest, &openecraft_core::sample::demo_project()).unwrap();
    let load = || ProjectFolderStore::open(&manifest).unwrap().load().unwrap().project;
    let mut s = Session::new(Project::default(), None);
    s.replace(load(), Some(manifest.display().to_string()), None);
    s.set_runner(Some(threads()));
    rarely(&mut s);
    assert!(s.is_settled());
    let held = fold::turn(&openecraft_core::fsys::Native, &dir).unwrap();
    rename_page(&mut s, 0, "First");
    assert!(!s.is_settled() && !s.settle() && s.folding.is_some());
    rename_page(&mut s, 1, "Meanwhile");
    assert!(!s.settle());
    drop(held);
    until_settled(&mut s);
    assert!(!s.dirty() && !s.leaves_unsaved());
    assert_eq!(names(&load()), ["First", "Meanwhile"]);
    // A job that rewrites the folder starts without a fold.
    let writes = s.store_writes();
    let hold = s.hold_files().unwrap();
    assert_eq!(s.store_writes(), writes);
    assert!(!s.is_settled(), "leaving waits for that job");
    drop(hold);
    assert!(s.is_settled());
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// It failed beside the window: what asks next is not made to wait for another try, the last one is made on leaving.
#[test]
fn a_fold_that_failed_is_not_tried_again_on_the_windows_thread() {
    let (gated, mut s) = gated();
    s.set_clock(|| 1);
    rarely(&mut s);
    gated.set(|g| g.full = true);
    rename_page(&mut s, 0, "First");
    until_settled(&mut s);
    assert!(s.folder_failed() && s.dirty() && s.leaves_unsaved());
    gated.set(|g| g.full = false);
    let writes = s.store_writes();
    assert!(!s.fold_committed());
    assert_eq!(s.store_writes(), writes);
    s.keep_committed();
    assert!(s.store_writes() == writes && s.needs_copy(), "the copy stored has it");
    drop(s);
    assert_eq!(names(&open(gated.fs.clone()).prj)[0], "First");
}

#[test]
fn a_session_without_a_folder_or_a_runner_has_nothing_to_wait_for() {
    let mut s = Session::new(openecraft_core::sample::demo_project(), None);
    s.set_runner(Some(threads()));
    rename_page(&mut s, 0, "First");
    assert!(s.is_settled() && s.dirty());
    let (_gated, mut s) = gated();
    rarely(&mut s);
    s.set_runner(None);
    rename_page(&mut s, 0, "First");
    assert!(s.is_settled() && s.fold_committed());
}
