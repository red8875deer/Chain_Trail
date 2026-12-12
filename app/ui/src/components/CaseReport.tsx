// "Report…" on a case page (ADR-0036 stage 5): what to know before the report is made (the
// check, `lib/caseChecks.ts`), which parts go in, and the file to save it as. The check
// points out and lists; it never stops the report or leaves anything out of it.

import { useEffect, useId, useRef, useState } from "react";
import { asServiceError } from "../api/client";
import type { CaseFile } from "../api/types";
import { type CaseCheck, CHECKED, LEVEL_NAMES, byLevel } from "../lib/caseChecks";
import { loadCaseReportData } from "../lib/caseReportData";
import { formatInt } from "../lib/format";
import { ALL_SECTIONS, ALWAYS_IN_REPORT, REPORT_SECTIONS, type ReportSection } from "../lib/report";
import { href } from "../lib/route";
import { ErrorBox, useLoad } from "./bits";

const SECTIONS_KEY = "chaintrail-report-parts";

/** The parts left out last time (a preference of this window; a part added since is in). */
function rememberedSections(): Set<ReportSection> {
  const all = new Set(ALL_SECTIONS);
  try {
    const out = JSON.parse(window.localStorage.getItem(SECTIONS_KEY) ?? "[]") as unknown;
    if (Array.isArray(out)) for (const id of out) all.delete(id as ReportSection);
  } catch {
    // Storage blocked or damaged: every part is in.
  }
  return all;
}

function rememberSections(picked: ReadonlySet<ReportSection>) {
  try {
    window.localStorage.setItem(SECTIONS_KEY, JSON.stringify(REPORT_SECTIONS.filter((s) => !picked.has(s.id)).map((s) => s.id)));
  } catch {
    // Not remembered: the next report starts with every part.
  }
}

/** What a check is about, linked to where it can be looked at: a saved trace's page, or the
 * finding further down this page. */
function About({ file, check }: { file: CaseFile; check: CaseCheck }) {
  const s = check.subject;
  if (s.kind === "trace" && file.traces.some((t) => t.id === s.trace))
    return <a href={href({ page: "ctrace", id: file.id, trace: s.trace })}>{check.about}</a>;
  if (s.kind === "finding")
    return (
      <button
        type="button"
        className="linklike"
        onClick={() => {
          // The finding's heading takes the focus, so a keyboard or a screen reader lands on it too.
          const h = document.getElementById(`finding-${s.finding}`);
          h?.focus();
          h?.scrollIntoView({ block: "center" });
        }}
      >
        {check.about}
      </button>
    );
  return <>{check.about}</>;
}

export function CaseReportPanel({ file, onClose }: { file: CaseFile; onClose: () => void }) {
  const head = useId();
  const [again, setAgain] = useState(0);
  // Read again when the case changes (a finding edited, a trace removed: the file itself is the
  // signal, since two changes in one second leave its time as it was) or on request ("Verify
  // facts" on a saved trace changes the activity log, not the case file).
  const data = useLoad(() => loadCaseReportData(file), [file, again]);
  const [picked, setPicked] = useState<Set<ReportSection>>(rememberedSections);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    panel.current?.focus();
  }, []);

  const toggle = (id: ReportSection, on: boolean) => {
    const next = new Set(picked);
    if (on) next.add(id);
    else next.delete(id);
    setPicked(next);
    rememberSections(next);
  };
  const save = async (format: "pdf" | "html" | "xlsx") => {
    if (!data.data) return;
    setError(null);
    setBusy(true);
    setNote("Making the report…");
    try {
      // All parts: the report need not say that any was left out.
      const sections = picked.size === ALL_SECTIONS.size ? undefined : picked;
      if (format === "pdf") {
        const { exportCasePdf } = await import("../lib/pdfExport");
        setNote(await exportCasePdf(file, data.data, sections));
      } else if (format === "html") {
        const { exportCaseHtml } = await import("../lib/htmlExport");
        setNote(await exportCaseHtml(file, data.data, sections));
      } else {
        const { exportCaseXlsx } = await import("../lib/xlsxExport");
        setNote(await exportCaseXlsx(file, data.data, sections));
      }
    } catch (e) {
      setNote("");
      setError(asServiceError(e));
    } finally {
      setBusy(false);
    }
  };

  const checks = data.data?.checks ?? [];
  const left = REPORT_SECTIONS.filter((s) => !picked.has(s.id));
  return (
    <section className="panel report-panel" aria-labelledby={head} tabIndex={-1} ref={panel}>
      <div className="panel-head" style={{ marginBottom: 0 }}>
        <h2 id={head}>Report on this case</h2>
        <button type="button" className="btn subtle" onClick={onClose}>
          Close
        </button>
      </div>

      <div className="report-step">
        <h3>1. Before you make it</h3>
        {data.loading ? (
          <p className="muted" role="status">
            Checking the case…
          </p>
        ) : data.error ? (
          <ErrorBox error={data.error} />
        ) : (
          <div className="report-checks">
            {checks.length === 0 ? (
              <p role="status">
                <strong>The check points nothing out.</strong> Every saved trace can be read, is complete and has a full check of its
                facts recorded with none wrong; every finding has its text and rests on records still in the case.
              </p>
            ) : (
              <p role="status">
                <strong>
                  The check points out {formatInt(checks.length)} thing{checks.length === 1 ? "" : "s"}.
                </strong>{" "}
                The report can be made as it is: each is said in the report where it applies, and nothing is left out because of it.
              </p>
            )}
            {byLevel(checks).map((g) => (
              <div key={g.level} className={`report-level report-level-${g.level}`}>
                <h4>
                  {LEVEL_NAMES[g.level]} <span className="muted small">({formatInt(g.checks.length)})</span>
                </h4>
                <ul>
                  {g.checks.map((c, i) => (
                    <li key={`${c.kind}-${i}`} data-check={c.kind}>
                      <About file={file} check={c} />
                      {/^[a-z]/.test(c.text) ? " " : ": "}
                      {c.text}
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
        )}
        <div className="actions">
          <button type="button" className="btn subtle" onClick={() => setAgain((n) => n + 1)} disabled={data.loading}>
            Check again
          </button>
          <details className="small report-checked">
            <summary>What the check looks at</summary>
            <p className="muted">{CHECKED}</p>
          </details>
        </div>
      </div>

      <fieldset className="report-step report-parts">
        <legend>
          <h3>2. What goes in</h3>
        </legend>
        {REPORT_SECTIONS.map((s) => (
          <label key={s.id} className="report-part">
            <input type="checkbox" checked={picked.has(s.id)} onChange={(e) => toggle(s.id, e.target.checked)} />
            <span>
              {s.name}
              <br />
              <span className="muted small">{s.what}</span>
            </span>
          </label>
        ))}
        <p className="muted small report-kept">
          {ALWAYS_IN_REPORT}
          {left.length > 0 && (
            <>
              {" "}
              <strong>
                The report will say at its start that {left.length === 1 ? "this part was" : "these parts were"} left out:{" "}
                {left.map((s) => s.name).join("; ")}.
              </strong>
            </>
          )}
        </p>
      </fieldset>

      <div className="report-step">
        <h3>3. Save it</h3>
        <div className="actions">
          <button type="button" className="btn primary" disabled={busy || !data.data} onClick={() => void save("pdf")}>
            Save as PDF
          </button>
          <button
            type="button"
            className="btn"
            disabled={busy || !data.data}
            title="One file that opens in any browser, with the same content as the PDF. It loads nothing from the internet."
            onClick={() => void save("html")}
          >
            Save as HTML
          </button>
          <button
            type="button"
            className="btn"
            disabled={busy || !data.data}
            title="An Excel workbook: the same report on its first sheet, then the leads, transfers, small branches and labels of every saved trace as tables (amounts as exact text)"
            onClick={() => void save("xlsx")}
          >
            Save as Excel
          </button>
          {note && (
            <span className="small" role="status">
              {note}
            </span>
          )}
        </div>
        <p className="muted small" style={{ margin: 0 }}>
          All three say the same. The PDF has its page numbers and the "leads are not proof" line on every page; the HTML file is
          one page that can be searched, and prints with page breaks between traces; the Excel workbook has the report on its first
          sheet and the traces' leads, transfers and labels as tables to sort and filter.
        </p>
        <ErrorBox error={error} />
      </div>
    </section>
  );
}
