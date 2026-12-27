# Plan 4.17: EPLAN round trip

Roadmap item [4.17](../phase-4-parity/README.md#4-17) (#1061, part 2). Needs [4.1](../phase-4-parity/README.md#4-1),
2.1, [3.26](3-26-operation-journal.md) and 4.16. This plan settles what an import keeps for the way back, so that 4.1
can keep it now; the export is planned only as far as that decision needs it.

## Goal and done-when

A project imported from EPLAN's project export, changed here and exported back, opens in EPLAN with the change and
nothing else different; what was not written is listed. The way back can only be checked in an EPLAN installation.

## Current state

- `openecraft-epj` reads the schematic pages of an `.epj` file and drops the text of the records.
- The object IDs of pages, placements and cable definition lines are foreign keys of the system `eplan`.
- `interchange::left_out` lists what was not taken over (#1908). It is a report: values are shortened, properties
  counted. It cannot serve an export.
- `Project::import_sources` is a map saved with one file per entry (`Rule::Map`); a shared project keeps it.

## Decisions

1. **The whole page record is kept, not the unread rest of it.** Which attributes are unread changes with every
   version of the import. The record as the file has it stays right, and an update of the import can read more from
   it later without the original file.
2. **One entry per page**, `import_sources["eplan:page:<object ID>"]`: the text of its `O4` record and the ID of the
   page in the project. The objects in it are found by their own IDs, which are their foreign keys, so nothing is
   stored twice. A page not imported (panel layout, overview) is kept too, without a page of the project.
3. **The file itself is named, not copied**: `import_sources["eplan:file"]` holds its name, size, BLAKE3 hash and the
   names and numbers of its symbol libraries. Libraries, forms and parts are almost all of an export (419 MB for 13
   pages, #403). Embedding the compressed export in the project folder is an option of the import, a later pull
   request.
4. **Kept records are not project data.** They take no part in checks, reports or comparisons, and nothing edits them.
   A page deleted here keeps its record: the export has to know that it was deleted.
5. **The user can drop them** with a command (`forget_import_sources`), for a project that never goes back.

## Steps

- **PR 1 (S).** Decisions 2 and 3 in the reader and at the end of the import; the size of what is kept in the import
  report; the command of decision 5. Tests: the kept text is byte for byte that of the file, save and load of a
  project folder, a page of every kind, a damaged page, the command and its undo.
- **PR 2 (M).** The option to embed the compressed export.
- **PR 3 (L).** The exporter for a project without edits: the same records again. Needs a real sample export.
- **Later.** Changes from the journal, new objects with IDs that cannot clash, the export report.

## What a sample export has to show

- Whether the records around the pages (`O14`, connections, `O155`) refer to objects of the pages.
- Whether EPLAN reads an export whose records are in another order or that lacks unused master data.
- How large the page records of a real project are together.

## Risks

- **Size.** Pages with embedded pictures make large entries. PR 1 measures the kept text and the report names it.
- **Private data.** The records can hold names and notes of the source project that nothing here shows. The command of
  decision 5 removes them, and the documentation says that they are there.
