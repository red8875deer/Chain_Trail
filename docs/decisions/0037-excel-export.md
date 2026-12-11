# 0037: Excel export

**Status:** Proposed (2026-12-11)

## Context
ROADMAP Phase 5 asks for report export as "PDF + CSV/XLSX with path, amounts, evidence,
confidence". The PDF (ADR-0014), the HTML report (ADR-0036 stage 5) and the leads CSV exist;
XLSX was open. Investigators and the people they file with work in spreadsheets: they sort
and filter leads, total amounts by exchange, and hand a workbook to a records team. A CSV
holds one table, loses its encoding in some spreadsheet programs, and must defuse text that
looks like a formula. A workbook can hold the report and several tables, typed.

The export must say what the report says and never more (ADR-0005, ADR-0014), work offline in
the desktop app and the browser alike (ADR-0010), cost nothing and use only permissive
licences (ADR-0007).

## Decision

### What it holds
- **First sheet, "Report":** the same report as the PDF and the HTML file, from the same
  blocks (`report.ts`), in the same order: a trace's report from "Save report (Excel)" on the
  board, a case's from "Save as Excel" in the case report panel, with the parts the
  investigator picked. Under the title it says what the workbook holds and how amounts are
  written. Page breaks between traces, landscape, fitted to the page width when printed.
- **Then the data as tables** (header row frozen, with a filter):
  - *Leads*: the CSV's columns and cells (`leadsTable` in `export.ts`, which the CSV is now
    made from, so the two cannot differ), with the provenance columns on every row.
  - *Small branches*: what the trace did not follow (under its minimum), largest first.
  - *Transfers*: every transfer the trace followed: hop, transaction, time, from, to, amount
    (account chains: asset, contract, seed equivalent, the whole transfer, the part that is
    traced funds whatever the rule), its role (change says "inferred" with its confidence),
    mixed in, note.
  - *Labels*: each labelled address met, with the label's basis, source, confidence, date and
    link.
- **A case's workbook** has each table once, with the saved trace's id on every row; Bitcoin
  and account columns are both present, empty where they do not apply. A saved trace that
  cannot be read is said so in the Report sheet and has no rows. Parts left out of the report
  are left out of the tables too: *Leads* and *Small branches* go with "Leads of each trace",
  *Transfers* with "Lead details and paths", *Labels* with "Labels seen on the way"; notes are
  only ever in the Report sheet, so leaving out case notes or item notes leaves them out of
  the workbook.

### How amounts are written
Every amount is exact decimal text in its asset ("0.006036747673064207"), never a
spreadsheet number: a spreadsheet keeps 15 significant digits, and an amount in wei has up to
27, so a number would round it silently. The workbook marks these cells so the spreadsheet
does not flag them, and its first sheet says how to add them up (VALUE(), knowing the result
is rounded). Shares (a fraction with 6 decimals) and hop counts are numbers.

### How it is written
- **No dependency:** `lib/xlsx.ts` writes the Office Open XML parts and zips them stored
  (uncompressed), about 300 lines. The libraries considered: SheetJS (its maintained builds
  are no longer published to npm, only from its own server), ExcelJS (MIT, but large, with
  many dependencies for features not used here). A writer of our own needs no licence check
  and no update, and does only what the export needs.
- **Every text is an inline string**, never a formula, so label data and notes cannot run in a
  spreadsheet (the CSV has to prefix such text instead). Characters XML cannot hold are
  written as their code point ("U+0001"); Excel's own escapes in text ("_x0041_") are kept
  literal; a text longer than a cell takes (32,767 characters) is cut with a note that says
  how much and where the full text is.
- Same content, same bytes (every file in the archive dated 1980-01-01), except the
  workbook's creation time.
- Loaded only when a workbook is made (its own chunk, a few kilobytes), like the HTML export.
- Saved like the other exports (the desktop save dialog, or a browser download); a case
  workbook is noted in the case's activity ("Case report saved (Excel; left out: …)").

## Consequences
- The workbook's report cannot say other than the PDF and the HTML file; a new block kind in
  `report.ts` now needs three writers (`pdf.ts`, `html.ts`, `workbook.ts`'s `reportSheet`).
- Tests (`xlsx.test.ts`, `workbook.test.ts`) read the archive back: every part listed, every
  CRC right, every report text in the Report sheet in order, the Leads sheet equal to the
  CSV's table cell for cell, amounts exact text that add up to the traced amount, parts left
  out absent. The browser checks (`e2e/cases.e2e.mjs`) save both workbooks from the real
  pages. The files were also opened with LibreOffice and openpyxl when this was written.
- Amounts are not summable without a conversion; that is the price of never rounding one.
- Row heights for wrapped text in the Report sheet are estimated from the text's length (a
  spreadsheet does not always size them when it opens a file); a row can be a little taller
  or shorter than its text.
- The graph is not in the workbook: the PNG export stays its picture.
