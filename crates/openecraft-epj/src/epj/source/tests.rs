use super::*;

const SHOWN: &str = "<O4 A1=\"4/1\" A47=\"1\" A1101=\"1\">\r\n  <P11 P11016=\"Form\" P11999=\"a &amp; ä\"/>\n </O4>";
const LAYOUT: &str = r#"<O4 A1="4/2" A47="8" A1101="2"><P11/><O17 A1="17/9"/></O4>"#;
const EMPTY: &str = r#"<O4 A1="4/3" A47="3"/>"#;

fn export() -> String {
    format!(r#"<EplanPxfRoot Type="Project"><ESymLib Name="LIB" ID="1"/><O21 A902="Form"><P11 P12033="420" P12034="297"/></O21>{SHOWN}{LAYOUT}{EMPTY}</EplanPxfRoot>"#)
}

fn record<'a>(project: &'a Project, id: &str) -> &'a serde_json::Value {
    &project.import_sources[&format!("{PAGE}{id}")]
}

#[test]
fn every_page_record_is_kept_as_the_file_has_it() {
    let text = export();
    let project = super::super::import(text.as_bytes()).unwrap().project;
    for (id, kept) in [("4/1", SHOWN), ("4/2", LAYOUT), ("4/3", EMPTY)] {
        assert_eq!(record(&project, id)["record"], kept);
    }
    // The record names the page made of it; a page left out has none.
    assert_eq!(record(&project, "4/1")["page"], project.pages[0].id);
    assert_eq!(record(&project, "4/2")["page"], 0);
}

#[test]
fn the_file_is_named_by_its_hash() {
    let text = export();
    let project = super::super::import(text.as_bytes()).unwrap().project;
    let file = &project.import_sources[FILE];
    assert_eq!(file["size"], text.len());
    assert_eq!(file["blake3"], blake3::hash(text.as_bytes()).to_hex().as_str());
    assert_eq!(file["libraries"]["1"], "LIB");
}

#[test]
fn a_page_without_an_end_takes_no_other_with_it() {
    let found = pages(&format!(r#"<O4 A1="4/9"><P11>{SHOWN}<O4 A47="1"></O4><O4 A1="4/9"/>"#));
    let ids: Vec<&str> = found.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(ids, ["4/9", "4/1", "#3", "4/9#4"]);
    assert_eq!((found[0].1.as_str(), found[1].1.as_str()), (r#"<O4 A1="4/9"><P11>"#, SHOWN));
}

#[test]
fn the_user_is_told_what_is_kept() {
    let left_out = super::super::import(export().as_bytes()).unwrap().left_out;
    assert!(left_out.iter().any(|s| s.starts_with("The records of 3 pages (1 kB) are kept")), "{left_out:?}");
}
