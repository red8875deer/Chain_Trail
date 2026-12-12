#!/usr/bin/env node
// Browser checks of case files in mock mode (no network): a trace is saved into a new case
// with a note, a note is written on an address, the saved trace reopens as saved (with what
// was on screen and its record), the case page lists it all, PDF reports of the saved trace
// and of the whole case are made (the case's after its check, with the parts picked, as PDF,
// HTML and Excel), and a saved trace runs again from its own settings. Run after `npm run build`:  npm run e2e

import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";
import { readFile, rm, writeFile } from "node:fs/promises";
import { PDFDocument } from "pdf-lib";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 4180;
const BASE = `http://127.0.0.1:${PORT}`;
const TXID = "fc78327d4e46dac01dc313067b1ac7f274cdb3a07ea9f28f6f71473145f1b264";
const TRACE = `txid=${TXID}&vout=1&dir=forward&hops=6`;

async function waitForServer() {
  for (let i = 0; i < 100; i++) {
    try {
      if ((await fetch(BASE)).ok) return;
    } catch {
      // not up yet
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error("vite preview did not start");
}

const server = spawn("npx", ["vite", "preview", "--port", String(PORT), "--strictPort", "--host", "127.0.0.1"], {
  cwd: root,
  stdio: "ignore",
});
const failures = [];
const check = (ok, what) => {
  if (!ok) failures.push(what);
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
};
try {
  await waitForServer();
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });

  // A live trace, with the second lead selected (`debug`: the graph's zoom and pan are read below).
  await page.goto(`${BASE}/?mock=1&debug=1#/trace?${TRACE}&run=1`);
  await page.waitForSelector(".summary-amount", { timeout: 30000 });
  await page.waitForTimeout(600);
  await (await page.$$(".lead"))[1].click();
  await page.waitForTimeout(600);
  const selected = await page.$eval(".details h2", (h) => h.textContent);

  // Save it into a new case with a note.
  await page.getByRole("button", { name: "Save to case…" }).click();
  await page.getByLabel("Name of the new case").fill("Colonial Pipeline ransom");
  await page.getByLabel("Note on this trace (optional)").fill("Affidavit trail");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.waitForSelector("text=Saved in case", { timeout: 5000 });
  check((await page.textContent(".current-case"))?.includes("Colonial Pipeline ransom"), "the new case becomes the current case");

  // A note on the selected address goes into the case, marked as the investigator's own.
  await page.getByRole("button", { name: /^Add a note on this/ }).first().click();
  await page.locator(".own-note textarea").fill("FBI Subject Address");
  await page.getByRole("button", { name: "Save note" }).click();
  await page.waitForSelector(".own-note-text", { timeout: 5000 });
  check((await page.textContent(".own-note"))?.includes("Your note"), "the note shows as the investigator's own");

  // The saved trace reopens as saved: same selection, its record, and no Save button.
  await page.getByRole("link", { name: "Open the saved trace" }).click();
  await page.waitForSelector(".saved-record", { timeout: 10000 });
  await page.waitForSelector(".summary-amount", { timeout: 10000 });
  await page.waitForTimeout(600);
  check((await page.textContent(".saved-record"))?.includes("Saved trace, not updated"), "a saved trace says it is not updated");
  check((await page.$eval(".details h2", (h) => h.textContent)) === selected, "the saved trace opens with the lead that was selected");
  check((await page.$$("text=Save to case…")).length === 0, "a saved trace is not offered for saving again");
  check((await page.inputValue(".side-scroll .note-editor textarea")) === "Affidavit trail", "the trace note is kept");
  check((await page.textContent(".own-note-text")) === "FBI Subject Address", "the address note shows on the saved trace");

  // Another lead selected in the saved trace: the case remembers it as where work stopped
  // (ADR-0036), and the top bar says the change reached the case files.
  await (await page.$$(".lead"))[2].click();
  await page.waitForTimeout(900);
  const selectedLead = () => page.$eval('.lead[aria-selected="true"]', (l) => l.textContent);
  const moved = await selectedLead();
  check(moved !== null && moved !== (await page.$$eval(".lead", (ls) => ls[1].textContent)), "another lead is selected in the saved trace");
  // The graph glides to the new lead, and where it settles is saved too: wait for that write.
  await page.waitForFunction(() => /^Saved \d/.test(document.querySelector(".save-status")?.textContent ?? ""), null, { timeout: 5000 }).catch(() => {});
  check(/^Saved \d/.test((await page.textContent(".save-status")) ?? ""), "the top bar says the work is saved");
  // The graph zoomed and moved: the case keeps that too, as the graph's middle point and zoom.
  const camera = () =>
    page.evaluate(() => {
      const cy = window.__chaintrailCy;
      const z = cy.zoom();
      return { zoom: z, x: (cy.width() / 2 - cy.pan().x) / z, y: (cy.height() / 2 - cy.pan().y) / z };
    });
  await page.evaluate(() => {
    const cy = window.__chaintrailCy;
    cy.stop();
    cy.viewport({ zoom: 1.7, pan: { x: cy.pan().x - 150, y: cy.pan().y + 80 } });
  });
  const leftAt = await camera();
  await page.waitForTimeout(900);

  // The report of the saved trace: a PDF that loads, with its pages numbered.
  const saved = async (button) => {
    const [dl] = await Promise.all([page.waitForEvent("download", { timeout: 30000 }), page.getByRole("button", { name: button }).click()]);
    const bytes = await readFile(await dl.path());
    // CT_E2E_PDF_DIR=<folder> keeps the reports, to read them (e.g. with pdftotext).
    if (process.env.CT_E2E_PDF_DIR) await writeFile(join(process.env.CT_E2E_PDF_DIR, dl.suggestedFilename()), bytes);
    return { name: dl.suggestedFilename(), bytes };
  };
  const pdfOf = async (button) => {
    const file = await saved(button);
    return { ...file, doc: await PDFDocument.load(file.bytes) };
  };
  // "Report…" on the case page (ADR-0036 stage 5): the panel, once its check has run.
  const report = page.locator(".report-panel");
  const openReport = async () => {
    await page.getByRole("button", { name: "Report…" }).click();
    await report.locator(".report-checks").waitFor({ timeout: 15000 });
  };
  const pointedOut = (kind) => report.locator(`li[data-check="${kind}"]`);
  const tracePdf = await pdfOf("Save report (PDF)");
  check(tracePdf.name.endsWith(".pdf") && tracePdf.bytes.subarray(0, 5).toString() === "%PDF-", "a saved trace saves a PDF report");
  check(tracePdf.doc.getPageCount() >= 2 && tracePdf.doc.getTitle() === "Trace report", "the trace report has its pages and title");
  // The same report as an Excel workbook (ADR-0037): stored, so its XML reads in the bytes.
  const traceXlsx = await saved("Save report (Excel)");
  const traceXml = traceXlsx.bytes.toString("utf8");
  check(
    traceXlsx.name.endsWith(".xlsx") && traceXlsx.bytes.subarray(0, 2).toString() === "PK" && traceXml.includes("<dc:title>Trace report</dc:title>"),
    "a saved trace saves an Excel workbook",
  );
  check(
    ["Report", "Leads", "Small branches", "Transfers", "Labels"].every((n) => traceXml.includes(`<sheet name="${n}"`)) && traceXml.includes("Leads are leads, not proof"),
    "the workbook has the report and the trace's tables",
  );

  // The case page lists the trace and the note; case notes save.
  await page.getByRole("link", { name: /^Case: Colonial/ }).first().click();
  await page.waitForSelector(".case-trace", { timeout: 5000 });
  check((await page.$$(".case-trace")).length === 1, "the case lists one saved trace");
  check((await page.$$(".case-note")).length === 1, "the case lists one note on an address");
  await page.locator(".note-editor textarea").first().fill("Victim: Colonial Pipeline.\nRecords asked from Exchange X.");
  await page.getByRole("button", { name: "Save note" }).first().click();
  await page.waitForSelector("text=Saved.", { timeout: 5000 });
  await page.reload();
  await page.waitForSelector(".case-trace", { timeout: 5000 });
  check((await page.inputValue(".note-editor textarea")).includes("Records asked"), "case notes are kept");
  // Before a report: the check lists what to know, and stops nothing.
  await openReport();
  check(
    ((await pointedOut("trace_unverified").textContent()) ?? "").includes("No check of its facts is recorded"),
    "before a report, the check says the saved trace's facts were never verified",
  );
  check(
    ((await report.locator(".report-checks").textContent()) ?? "").includes("nothing is left out because of it"),
    "the check says the report can still be made, with nothing left out",
  );
  check((await report.getByRole("checkbox").count()) === 9 && (await report.getByRole("checkbox", { checked: true }).count()) === 9, "every part of the report is in to begin with");
  const casePdf = await pdfOf("Save as PDF");
  check(casePdf.name.startsWith("chaintrail-case-") && casePdf.doc.getPageCount() >= 3, "the case saves a PDF report with every trace");
  check(casePdf.doc.getTitle() === "Case report: Colonial Pipeline ransom", "the case report is titled with the case");

  // Resume: the case offers the trace left open, and opens it as it was left.
  const resume = (await page.textContent(".resume")) ?? "";
  check(resume.includes("Last open") && resume.includes("Forward"), "the case offers the saved trace left open");
  await page.getByRole("link", { name: "Open it as you left it" }).click();
  await page.waitForSelector(".saved-record", { timeout: 10000 });
  await page.waitForTimeout(600);
  check((await selectedLead()) === moved, "resuming opens the lead that was last selected");
  const resumedAt = await camera();
  check(
    Math.abs(resumedAt.zoom - leftAt.zoom) < 0.001 && Math.abs(resumedAt.x - leftAt.x) < 1 && Math.abs(resumedAt.y - leftAt.y) < 1,
    "and the graph where it was zoomed and moved to",
  );

  // Findings and bookmarks (ADR-0036 stage 2), from the details of the saved trace: the
  // selected address or transaction is bookmarked, then added to a new finding with its lead.
  const memory = page.locator(".details .memory-actions");
  await memory.getByRole("button", { name: "Bookmark", exact: true }).first().click();
  await memory.getByRole("button", { name: "Save bookmark" }).click();
  await memory.getByText(/^Bookmarked as/).first().waitFor({ timeout: 5000 });
  check(true, "an address or transaction is bookmarked from the trace's details");
  await memory.getByRole("button", { name: "Add to a finding…" }).click();
  await memory.getByLabel("Title").fill("Ransom moved to a deposit");
  check(await memory.getByRole("checkbox").isChecked(), "the selected lead is offered with it");
  await memory.getByRole("button", { name: /^Add the / }).click();
  await memory.getByText(/^Added as finding f1/).waitFor({ timeout: 5000 });
  check(true, "it is added as a new finding");

  // The case page: the finding with its two records, written up and kept apart from the assessment.
  await page.getByRole("link", { name: /^Case: Colonial/ }).first().click();
  await page.waitForSelector(".case-trace", { timeout: 5000 });
  const finding = page.locator(".finding").first();
  check((await finding.locator(".record-list li").count()) === 2, "the finding lists the address or transaction and the lead");
  await finding.getByRole("button", { name: "Edit" }).click();
  const editor = page.locator(".finding-editor");
  await editor.getByLabel("Observation", { exact: true }).fill("The lead ends at this address after 3 hops.");
  await editor.getByLabel("Assessment", { exact: true }).fill("Probably an exchange deposit; records to be asked.");
  await editor.getByLabel("Your confidence in the assessment").selectOption("moderate");
  await editor.getByRole("button", { name: "Save finding" }).click();
  await finding.getByText("Your confidence: Moderate").waitFor({ timeout: 5000 });
  const findingText = (await finding.textContent()) ?? "";
  check(
    findingText.includes("Observation") && findingText.includes("Assessment") && findingText.includes("yours, not computed by ChainTrail"),
    "the finding shows the observation apart from the assessment, which is marked as the investigator's",
  );
  await finding.getByRole("button", { name: "Earlier versions" }).click();
  await finding.locator(".history-list li").first().waitFor({ timeout: 5000 });
  check((await finding.locator(".history-list li").count()) === 1, "the finding keeps the version its edit replaced");
  check((await page.locator(".bookmarks li").count()) === 1, "the case lists the bookmark");

  // The activity log: what was done, newest first, including the reports made.
  const activity = (await page.locator(".activity-list").textContent()) ?? "";
  check(
    ["Finding f1 changed", "Finding f1 added", "Bookmark “", "Trace saved as t1", "Case notes changed", "Case report saved (PDF)", "Report on saved trace t1"].every(
      (t) => activity.includes(t),
    ),
    "the case's activity lists traces, notes, findings, bookmarks and reports",
  );

  // Case notes: the earlier version (empty) can be put back, and the current one then becomes an earlier one.
  const notesPanel = page.locator("section", { has: page.getByRole("heading", { name: "Case notes" }) });
  await notesPanel.getByRole("button", { name: "Earlier versions" }).click();
  await notesPanel.getByRole("button", { name: "Put this version back" }).first().click();
  await notesPanel.getByText("Put back.").waitFor({ timeout: 5000 });
  check((await notesPanel.locator(".note-editor textarea").inputValue()) === "", "an earlier version of the case notes is put back");
  check((await notesPanel.locator(".history-list li").count()) === 2, "the replaced notes are kept as an earlier version too");
  await notesPanel.getByRole("button", { name: "Put this version back" }).first().click();
  await page.waitForTimeout(400);
  check((await notesPanel.locator(".note-editor textarea").inputValue()).includes("Records asked"), "and can be put back in turn");

  // A lead record opens the saved trace with that lead selected.
  await finding.locator(".record-list a").filter({ hasText: /^Lead / }).click();
  await page.waitForSelector(".saved-record", { timeout: 10000 });
  await page.waitForTimeout(600);
  check((await selectedLead()) === moved, "a lead in a finding opens the saved trace on that lead");
  await page.getByRole("link", { name: /^Case: Colonial/ }).first().click();
  await page.waitForSelector(".case-trace", { timeout: 5000 });

  // A removed finding can be added again from the activity log.
  await page.locator(".finding").first().getByRole("button", { name: "Remove…" }).click();
  await page.getByRole("button", { name: "Remove finding" }).click();
  await page.waitForTimeout(300);
  check((await page.locator(".finding").count()) === 0, "a finding can be removed");
  await page.getByRole("button", { name: "Removed findings" }).click();
  await page.getByRole("button", { name: "Add it again as a new finding" }).click();
  check((await page.locator(".finding-editor").getByLabel("Title").inputValue()) === "Ransom moved to a deposit", "a removed finding comes back in the editor");
  await page.getByRole("button", { name: "Add finding" }).click();
  await page.locator(".finding").first().waitFor({ timeout: 5000 });
  check(((await page.locator(".finding h3").first().textContent()) ?? "").startsWith("f2"), "it is added again as a new finding, under a new id");
  // A finding with nothing under it is pointed out, and the line leads to the finding.
  await page.getByRole("button", { name: "New finding" }).click();
  await page.locator(".finding-editor").getByLabel("Title").fill("Operator is known");
  await page.getByRole("button", { name: "Add finding" }).click();
  await page.locator(".finding").nth(1).waitFor({ timeout: 5000 });
  await openReport();
  check(((await pointedOut("finding_no_records").textContent()) ?? "").includes("Operator is known"), "a finding with no records under it is pointed out");
  await pointedOut("finding_no_records").getByRole("button").click();
  check(
    ((await page.evaluate(() => document.activeElement?.textContent)) ?? "").includes("Operator is known"),
    "the line leads to the finding on the page",
  );
  const casePdf2 = await pdfOf("Save as PDF");
  check(casePdf2.doc.getPageCount() >= casePdf.doc.getPageCount(), "the case report is made with the findings in it");

  // A part left out: the panel says the report will say so, and the HTML report does. The
  // file is one page that asks the network for nothing and runs nothing.
  await report.getByRole("checkbox", { name: /^Method/ }).uncheck();
  check(((await report.locator(".report-kept").textContent()) ?? "").includes("this part was left out: Method"), "leaving a part out is said before the report is made");
  const html = await saved("Save as HTML");
  const htmlText = html.bytes.toString("utf8");
  check(html.name.startsWith("chaintrail-case-") && html.name.endsWith(".html") && htmlText.startsWith("<!doctype html>"), "the case saves an HTML report");
  check(!/<script|<link|<img|<iframe|\son[a-z]+=|url\(|@import|https?:\/\//i.test(htmlText), "the HTML report holds no script, no link and nothing to load");
  const sheet = await browser.newPage({ viewport: { width: 1100, height: 900 } });
  const asked = [];
  sheet.on("request", (r) => asked.push(r.url()));
  const htmlPath = join(tmpdir(), `chaintrail-e2e-report-${process.pid}.html`);
  await writeFile(htmlPath, html.bytes);
  await sheet.goto(pathToFileURL(htmlPath).href);
  const sheetText = (await sheet.textContent("body")) ?? "";
  check(asked.length === 1 && asked[0].startsWith("file:"), "opening the HTML report asks the network for nothing");
  check(
    (await sheet.title()) === "Case report: Colonial Pipeline ransom" &&
      ["Limits of this report", "Findings", "Operator is known", "Leads are leads, not proof"].every((t) => sheetText.includes(t)),
    "the HTML report reads as the case report: its limits, findings and the leads-are-not-proof line",
  );
  check(
    sheetText.includes("Left out of this report by the investigator's choice: Method.") && !sheetText.includes("the rules behind this report's verdicts"),
    "the HTML report says which part was left out, and leaves only that out",
  );
  check(sheetText.includes("has no records linked to it"), "the HTML report says under its limits what the check pointed out");
  check(
    (await sheet.locator("h1").count()) === 1 && (await sheet.locator("h3").count()) >= 4 && (await sheet.locator("table").count()) >= 1,
    "the HTML report has its headings and tables",
  );
  await sheet.close();
  await rm(htmlPath, { force: true });
  check(
    await page
      .locator(".activity-list")
      .getByText("Case report saved (HTML; left out: Method)")
      .waitFor({ timeout: 5000 })
      .then(
        () => true,
        () => false,
      ),
    "the case's activity notes the HTML report and the part left out",
  );
  // The same report as Excel: the report sheet says which part was left out.
  const caseXlsx = await saved("Save as Excel");
  const caseXml = caseXlsx.bytes.toString("utf8");
  check(
    caseXlsx.name.startsWith("chaintrail-case-") &&
      caseXlsx.name.endsWith(".xlsx") &&
      caseXml.includes("<dc:title>Case report: Colonial Pipeline ransom</dc:title>") &&
      caseXml.includes("Left out of this report by the investigator's choice: Method.") &&
      !caseXml.includes("the rules behind this report's verdicts"),
    "the case saves an Excel workbook that says which part was left out, and leaves only that out",
  );
  check(
    await page
      .locator(".activity-list")
      .getByText("Case report saved (Excel; left out: Method)")
      .waitFor({ timeout: 5000 })
      .then(
        () => true,
        () => false,
      ),
    "the case's activity notes the Excel report",
  );
  // The choice of parts is remembered for the next report in this window; put Method back.
  await page.reload();
  await page.waitForSelector(".case-trace", { timeout: 5000 });
  await openReport();
  check(!(await report.getByRole("checkbox", { name: /^Method/ }).isChecked()), "the parts picked are remembered for the next report");
  await report.getByRole("checkbox", { name: /^Method/ }).check();
  await report.getByRole("button", { name: "Close" }).click();
  check((await report.count()) === 0, "the report panel closes");

  // A check of the saved trace's facts is recorded in the case, and the next report's check
  // reads it: in demo mode nothing is checked, so it says incomplete, never verified.
  await page.locator(".case-trace a").first().click();
  await page.waitForSelector(".saved-record", { timeout: 10000 });
  await page.getByRole("button", { name: "Verify facts" }).click();
  await page.waitForSelector(".verify-panel", { timeout: 10000 });
  await page.getByRole("link", { name: /^Case: Colonial/ }).first().click();
  await page.waitForSelector(".case-trace", { timeout: 5000 });
  await openReport();
  check(
    (await pointedOut("trace_unverified").count()) === 0 && (await pointedOut("trace_part_verified").count()) === 1,
    "after Verify facts on the saved trace, the check says its facts were checked in part, not that they passed",
  );
  await report.getByRole("button", { name: "Close" }).click();

  // Search (ADR-0036 stage 3): Ctrl+K from anywhere; words find the case notes, an id is
  // looked up on its chain or found in the saved trace it started.
  await page.keyboard.press("Control+k");
  const searchBox = page.getByRole("combobox", { name: "Search" });
  check(await searchBox.evaluate((e) => e === document.activeElement), "Ctrl+K goes to the search box");
  await searchBox.fill("records asked");
  const results = page.locator(".search-results");
  await results.getByText(/ match/).waitFor({ timeout: 5000 });
  const resultsText = (await results.textContent()) ?? "";
  check(resultsText.includes("Case: Colonial Pipeline ransom") && resultsText.includes("Case notes"), "words find the case notes, naming the case");
  check((await results.locator("mark").first().textContent()) === "Records asked", "the match is marked in its context");
  await searchBox.press("Escape");
  check((await results.count()) === 0, "Escape closes the results");
  await searchBox.fill(TXID);
  await results.getByText(/ match/).waitFor({ timeout: 5000 });
  const options = results.getByRole("option");
  check(((await options.first().textContent()) ?? "").startsWith("Look up"), "an id is offered for look-up on its chain first");
  check(((await options.nth(1).textContent()) ?? "").includes("where it started · Bitcoin"), "and found as where a saved trace started, on its chain");
  await searchBox.press("ArrowDown");
  await searchBox.press("Enter");
  await page.waitForSelector(".saved-record", { timeout: 10000 });
  const crumbs = (await page.locator('nav[aria-label="Breadcrumb"]').textContent()) ?? "";
  check(crumbs === "CasesColonial Pipeline ransomSaved trace t1", "a saved trace shows where it sits: cases, case, trace");
  await page.locator('nav[aria-label="Breadcrumb"]').getByRole("link", { name: "Colonial Pipeline ransom" }).click();
  await page.waitForSelector(".case-trace", { timeout: 5000 });

  // Run again: the live trace page with the saved settings (6 hops), started at once.
  await page.getByRole("link", { name: "Run again with current data" }).click();
  await page.waitForSelector(".summary-amount", { timeout: 30000 });
  const url = new URL(page.url());
  check(url.hash.includes("hops=6") && url.hash.includes("vout=1"), "running again keeps the saved settings");

  // The start page lists what was opened, to pick again.
  await page.goto(`${BASE}/?mock=1#/`);
  await page.waitForSelector(".recent-list", { timeout: 5000 });
  const recentText = (await page.textContent(".recent-list")) ?? "";
  check(recentText.includes("Saved trace") && recentText.includes("Trace, Bitcoin"), "the start page lists recent traces and saved traces");
  const recentTrace = await page.locator(".recent-list a").filter({ hasText: /^Forward from/ }).first().getAttribute("href");
  check(!!recentTrace && !recentTrace.includes("run="), "a recent trace reopens with its settings, without running");

  // A narrow window keeps the current case reachable.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${BASE}/?mock=1#/cases`);
  await page.waitForTimeout(500);
  const box = await page.$eval(".current-case", (e) => {
    const r = e.getBoundingClientRect();
    return { right: r.right, width: window.innerWidth };
  });
  check(box.right <= box.width + 1, "the current case fits a narrow window");

  // "Verify facts" (ADR-0016) on a live trace: in demo mode nothing is checked, and the
  // result says so instead of passing.
  await page.goto(`${BASE}/?mock=1#/trace?${TRACE}&run=1`);
  await page.waitForSelector(".summary-amount", { timeout: 30000 });
  await page.getByRole("button", { name: "Verify facts" }).click();
  await page.waitForSelector(".verify-panel", { timeout: 10000 });
  const panel = (await page.textContent(".verify-panel")) ?? "";
  check(panel.includes("not everything could be checked") && panel.includes("demo mode"), "Verify facts shows its result, and demo mode does not pass");

  // Settings: for each key, one of the wrong shape is refused; a key is kept, shown only by
  // its end, and removed. Each key has its own section.
  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await page.waitForSelector("text=Alchemy key", { timeout: 10000 });
  for (const k of [
    { id: "alchemy-key", label: "Alchemy API key", shape: "20 to 64 letters", good: "alch_ABCDEFGHIJKLMNOPQRSTUV9876", end: "9876", name: "Alchemy" },
    { id: "infura-key", label: "Infura API key", shape: "32 letters a-f", good: "0123456789abcdef0123456789ab5678", end: "5678", name: "Infura" },
    { id: "trongrid-key", label: "TronGrid API key", shape: "20 to 64 letters", good: "0b2c4d6e-1a3b-4c5d-8e9f-0a1b2c3dAAAA", end: "AAAA", name: "TronGrid" },
    { id: "tronscan-key", label: "Tronscan API key", shape: "20 to 64 letters", good: "9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8dBBBB", end: "BBBB", name: "Tronscan" },
  ]) {
    const sec = page.locator(`section[aria-labelledby="${k.id}"]`);
    await sec.getByLabel(k.label).fill("not a key");
    await sec.getByRole("button", { name: "Save", exact: true }).click();
    await sec.locator(".error").waitFor({ timeout: 5000 });
    check((await sec.locator(".error").textContent())?.includes(k.shape), `a ${k.name} key of the wrong shape is refused`);
    await sec.getByLabel(k.label).fill(k.good);
    await sec.getByRole("button", { name: "Save", exact: true }).click();
    await sec.getByText("A key ending in").waitFor({ timeout: 5000 });
    const shown = (await page.textContent(".page")) ?? "";
    check(shown.includes(`…${k.end}`) && !shown.includes(k.good.slice(0, 10)), `a saved ${k.name} key shows only its last four characters`);
    await sec.getByRole("button", { name: "Remove key" }).click();
    await sec.getByText("No key saved").waitFor({ timeout: 5000 });
    check(true, `the ${k.name} key can be removed`);
  }

  // The Tron sections say how to get a key, and what each service's terms ask of the user.
  const tronscanText = (await page.locator('section[aria-labelledby="tronscan-key"]').textContent()) ?? "";
  check(
    tronscanText.includes("open Developer, then API") && tronscanText.includes("Create API Key"),
    "the Tronscan section gives the Developer → API → Create API Key steps",
  );
  check(
    tronscanText.includes("sanctioned parties") && tronscanText.includes("with or without a key"),
    "the Tronscan section says whom its terms exclude",
  );
  const trongridText = (await page.locator('section[aria-labelledby="trongrid-key"]').textContent()) ?? "";
  check(trongridText.includes("allowlists and JWT off"), "the TronGrid section says to leave allowlists and JWT off");

  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.slice(0, 2).join(" | ")}` : ""}`);
  await browser.close();
} finally {
  server.kill();
}
if (failures.length) {
  console.error(`\n${failures.length} problem(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("\nCase checks passed.");
