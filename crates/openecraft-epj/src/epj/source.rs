//! What a project keeps of the export it was read from, for the way back to EPLAN
//! (roadmap 4.17, `docs/roadmap/plans/4-17-eplan-round-trip.md`): the record of every page
//! as the file has it, one entry of `Project::import_sources` per page, and which file it
//! was. The records are no data of the project: nothing reads or edits them here.

use super::{Project, SYSTEM};
use openecraft_parts::xml;
use openecraft_parts::Shared;
use serde_json::json;
use std::collections::BTreeMap;

/// The file and the page records of an export.
pub(super) struct Kept {
    file: serde_json::Value,
    /// The object ID of each page (its place in the file when it has none) and its record.
    pages: Vec<(String, String)>,
}

/// The entry of the file, and what the entries of the pages start with.
const FILE: &str = "eplan:file";
const PAGE: &str = "eplan:page:";

pub(super) fn read(bytes: &[u8], text: &str, libraries: &BTreeMap<&str, &str>) -> Kept {
    let file = json!({ "size": bytes.len(), "blake3": blake3::hash(bytes).to_hex().as_str(), "libraries": libraries });
    Kept { file, pages: pages(text) }
}

/// The `O4` records of the file. One without an end holds what comes before the next one.
fn pages(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find("<O4 ").map(|i| at + i) {
        let Some(head) = text[start..].find('>').map(|i| start + i + 1) else { break };
        let next = text[head..].find("<O4 ").map_or(text.len(), |i| head + i);
        let end = if text[..head].ends_with("/>") { head } else { text[head..next].find("</O4>").map_or(next, |i| head + i + "</O4>".len()) };
        let id = xml::parse(&format!("{}/>", text[start..head - 1].trim_end_matches('/'))).ok().and_then(|e| e.attribute("A1").map(str::to_string)).filter(|id| !id.is_empty());
        let mut id = id.unwrap_or_else(|| format!("#{}", out.len() + 1));
        if out.iter().any(|(known, _)| *known == id) {
            id = format!("{id}#{}", out.len() + 1);
        }
        out.push((id, text[start..end].to_string()));
        at = end;
    }
    out
}

impl Kept {
    pub(super) fn pages(&self) -> usize {
        self.pages.len()
    }

    /// The size of the page records, rounded up.
    pub(super) fn kilobytes(&self) -> usize {
        self.pages.iter().map(|(_, record)| record.len()).sum::<usize>().div_ceil(1000)
    }

    /// Puts the records into the project, each with the page made of it (0: none).
    pub(super) fn keep(self, project: &mut Project) {
        project.import_sources.insert(FILE.into(), Shared::new(self.file));
        for (id, record) in self.pages {
            let page = project.foreign_keys.object(SYSTEM, &id).unwrap_or_default();
            project.import_sources.insert(format!("{PAGE}{id}"), Shared::new(json!({ "page": page, "record": record })));
        }
    }
}

#[cfg(test)]
mod tests;
