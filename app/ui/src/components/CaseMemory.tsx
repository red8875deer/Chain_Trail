// The investigation's memory around its traces (ADR-0036, stage 2): structured findings,
// bookmarks, the case's activity log and earlier versions of notes and findings.
//
// A finding keeps the observation (the investigator's summary, with the records it rests on)
// apart from the assessment (what they conclude). Both are the investigator's words and are
// shown as theirs; the confidence is theirs too, never computed. Records that were removed from
// the case since stay listed, marked as gone.

import { createContext, type ReactNode, useContext, useEffect, useId, useState } from "react";
import { ApiError, call } from "../api/client";
import type {
  ActivityView,
  CaseActivityView,
  CaseFile,
  CaseFinding,
  Chain,
  FindingConfidence,
  RecordRef,
} from "../api/types";
import { CHAIN_NAMES } from "../lib/assets";
import { formatInt, formatUtc, shortId } from "../lib/format";
import {
  ACTIVITY_EVENT,
  ACTIVITY_GROUPS,
  CONFIDENCE_NAMES,
  asFinding,
  isGone,
  itemRecord,
  recordRoute,
  recordLine,
  recordText,
  sameRecord,
  subjectRoute,
} from "../lib/memory";
import { href, safeHref } from "../lib/route";
import { ErrorBox } from "./bits";
import { CaseContext, caseChanged } from "./CaseNotes";
import { Term } from "./Term";

/** The saved trace shown on this page, if any: leads of it can be linked to findings. */
export const SavedTraceContext = createContext<{ case: string; trace: string } | null>(null);

const CHAINS = Object.keys(CHAIN_NAMES) as Chain[];

function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String((e as { message?: unknown })?.message ?? e);
}

// ---- Records ---------------------------------------------------------------------------

/** The records a finding rests on, each a link (or marked as gone). */
export function RecordList({
  file,
  records,
  onRemove,
}: {
  file: CaseFile;
  records: RecordRef[];
  onRemove?: (r: RecordRef) => void;
}) {
  if (records.length === 0) return <p className="muted small">No records linked yet.</p>;
  return (
    <ul className="record-list">
      {records.map((r) => {
        const gone = isGone(file, r);
        const route = recordRoute(file.id, r);
        const text = recordText(file, r);
        return (
          <li key={JSON.stringify(r)} className={gone ? "gone" : undefined}>
            {gone || !route ? <span>{text}</span> : <a href={href(route)}>{text}</a>}
            {gone && <span className="gone-tag"> (no longer in the case)</span>}
            {onRemove && (
              <button
                type="button"
                className="btn subtle small-btn"
                onClick={() => onRemove(r)}
                aria-label={`Remove ${text}`}
              >
                Remove
              </button>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/** Adds a record by hand: an address or transaction on a chain, a saved trace, or a lead. */
function RecordAdder({ file, onAdd }: { file: CaseFile; onAdd: (r: RecordRef) => void }) {
  const [kind, setKind] = useState<"address" | "transaction" | "trace" | "lead">("address");
  const [chain, setChain] = useState<Chain>("bitcoin");
  const [text, setText] = useState("");
  const [trace, setTrace] = useState(file.traces[file.traces.length - 1]?.id ?? "");
  const [lead, setLead] = useState("1");
  const [error, setError] = useState("");
  const add = () => {
    setError("");
    if (kind === "address" || kind === "transaction") {
      const v = text.trim();
      if (!v) return setError("Paste the address or transaction id.");
      onAdd(kind === "address" ? { kind, chain, address: v } : { kind, chain, txid: v });
      setText("");
      return;
    }
    if (!trace) return setError("The case has no saved traces.");
    if (kind === "trace") return onAdd({ kind, trace });
    const n = Number(lead);
    const t = file.traces.find((e) => e.id === trace);
    if (!Number.isInteger(n) || n < 1 || !t || n > t.leads)
      return setError(`Lead numbers of this trace go from 1 to ${t?.leads ?? 0}.`);
    onAdd({ kind, trace, lead: n - 1 });
  };
  return (
    <div className="record-adder actions" style={{ alignItems: "flex-end" }}>
      <label className="field">
        <span>Add a record</span>
        <select value={kind} onChange={(e) => setKind(e.target.value as typeof kind)}>
          <option value="address">Address</option>
          <option value="transaction">Transaction</option>
          <option value="trace">Saved trace</option>
          <option value="lead">Lead of a saved trace</option>
        </select>
      </label>
      {(kind === "address" || kind === "transaction") && (
        <>
          <label className="field">
            <span>Chain</span>
            <select value={chain} onChange={(e) => setChain(e.target.value as Chain)}>
              {CHAINS.map((c) => (
                <option key={c} value={c}>
                  {CHAIN_NAMES[c]}
                </option>
              ))}
            </select>
          </label>
          <label className="field" style={{ flex: "1 1 260px" }}>
            <span>{kind === "address" ? "Address" : "Transaction id"}</span>
            <input value={text} onChange={(e) => setText(e.target.value)} spellCheck={false} autoComplete="off" />
          </label>
        </>
      )}
      {(kind === "trace" || kind === "lead") && (
        <label className="field" style={{ flex: "1 1 260px" }}>
          <span>Saved trace</span>
          <select value={trace} onChange={(e) => setTrace(e.target.value)}>
            {file.traces.map((t) => (
              <option key={t.id} value={t.id}>
                {t.id}: {t.title}
              </option>
            ))}
          </select>
        </label>
      )}
      {kind === "lead" && (
        <label className="field">
          <span>Lead number</span>
          <input className="narrow" value={lead} onChange={(e) => setLead(e.target.value)} inputMode="numeric" />
        </label>
      )}
      <button type="button" className="btn" onClick={add}>
        Add
      </button>
      {error && (
        <span className="small error-text" role="alert">
          {error}
        </span>
      )}
    </div>
  );
}

// ---- Findings --------------------------------------------------------------------------

const EMPTY: Omit<CaseFinding, "id" | "created_at" | "updated_at"> = {
  title: "",
  observation: "",
  records: [],
  assessment: "",
  confidence: null,
  limitations: "",
  questions: "",
};

/** Writes a new finding (`finding` absent) or changes one. */
export function FindingEditor({
  file,
  finding,
  start,
  onDone,
}: {
  file: CaseFile;
  finding?: CaseFinding;
  /** Fields to start a new finding with (a restored earlier version). */
  start?: Partial<CaseFinding>;
  onDone: () => void;
}) {
  const [f, setF] = useState(() => ({ ...EMPTY, ...(finding ?? start ?? {}) }));
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const set = <K extends keyof typeof f>(k: K, v: (typeof f)[K]) => setF((x) => ({ ...x, [k]: v }));
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      caseChanged(
        await call("case_save_finding", {
          id: file.id,
          finding: finding?.id ?? null,
          previous_updated_at: finding?.updated_at ?? null,
          title: f.title,
          observation: f.observation,
          records: f.records,
          assessment: f.assessment,
          confidence: f.confidence,
          limitations: f.limitations,
          questions: f.questions,
        }),
      );
      onDone();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  };
  const uid = useId();
  const area = (
    k: "observation" | "assessment" | "limitations" | "questions",
    label: string,
    hint: string,
    rows = 3,
  ) => (
    <label className="field">
      <span>{label}</span>
      <span className="muted small" id={`${uid}-${k}`}>
        {hint}
      </span>
      {/* Named by its label alone; the hint describes it. */}
      <textarea
        rows={rows}
        value={f[k]}
        onChange={(e) => set(k, e.target.value)}
        aria-label={label}
        aria-describedby={`${uid}-${k}`}
      />
    </label>
  );
  return (
    <form
      className="finding-editor"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
      aria-label={finding ? `Edit finding ${finding.id}` : "New finding"}
    >
      <label className="field">
        <span>Title</span>
        <input value={f.title} onChange={(e) => set("title", e.target.value)} maxLength={200} required autoFocus />
      </label>
      {area(
        "observation",
        "Observation",
        "What the records show, in your words. Link the records below: they are what a reader can check.",
      )}
      <div className="finding-part">
        <strong className="small">Records it rests on</strong>
        <RecordList
          file={file}
          records={f.records}
          onRemove={(r) =>
            set(
              "records",
              f.records.filter((x) => !sameRecord(x, r)),
            )
          }
        />
        <RecordAdder
          file={file}
          onAdd={(r) => !f.records.some((x) => sameRecord(x, r)) && set("records", [...f.records, r])}
        />
      </div>
      {area(
        "assessment",
        "Assessment",
        "What you conclude from the observation. Shown as your assessment, never as a fact.",
      )}
      <label className="field">
        <span>Your confidence in the assessment</span>
        <select
          value={f.confidence ?? ""}
          onChange={(e) => set("confidence", (e.target.value || null) as FindingConfidence | null)}
        >
          <option value="">Not stated</option>
          <option value="low">Low</option>
          <option value="moderate">Moderate</option>
          <option value="high">High</option>
        </select>
      </label>
      {area("limitations", "Limitations", "What the records do not establish.", 2)}
      {area("questions", "Open questions", "What is still to find out, and from whom.", 2)}
      <ErrorBox error={error} />
      {error instanceof ApiError && error.kind === "conflict" && (
        <p className="small">The finding changed in another window. Copy your text, close this and open it again.</p>
      )}
      <div className="actions">
        <button type="submit" className="btn primary" disabled={busy || !f.title.trim()}>
          {finding ? "Save finding" : "Add finding"}
        </button>
        <button type="button" className="btn subtle" onClick={onDone}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function Part({ title, note, text }: { title: string; note: string; text: string }) {
  if (!text.trim()) return null;
  return (
    <div className="finding-part">
      <strong className="small">
        {title} <span className="muted">({note})</span>
      </strong>
      <p className="own-note-text">{text}</p>
    </div>
  );
}

/** A finding as the case page shows it, with its records and its earlier versions. */
function FindingCard({ file, finding: f }: { file: CaseFile; finding: CaseFinding }) {
  const [editing, setEditing] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [history, setHistory] = useState(false);
  const [error, setError] = useState<unknown>(null);
  if (editing) return <FindingEditor file={file} finding={f} onDone={() => setEditing(false)} />;
  const remove = async () => {
    try {
      caseChanged(await call("case_remove_finding", { id: file.id, finding: f.id }));
    } catch (e) {
      setError(e);
    }
  };
  return (
    <article className="finding" aria-labelledby={`finding-${f.id}`}>
      <div className="panel-head" style={{ marginBottom: 0 }}>
        <h3 id={`finding-${f.id}`} tabIndex={-1}>
          <span className="muted">{f.id}</span> {f.title}
        </h3>
        <span className="small muted">
          {f.confidence ? `Your confidence: ${CONFIDENCE_NAMES[f.confidence]}` : "Confidence not stated"}
        </span>
      </div>
      <Part title="Observation" note="your summary of the records" text={f.observation} />
      <div className="finding-part">
        <strong className="small">Records it rests on</strong>
        <RecordList file={file} records={f.records} />
      </div>
      <Part title="Assessment" note="yours, not computed by ChainTrail" text={f.assessment} />
      <Part title="Limitations" note="what the records do not establish" text={f.limitations} />
      <Part title="Open questions" note="still to find out" text={f.questions} />
      <p className="muted small">
        Added {formatUtc(f.created_at)}
        {f.updated_at !== f.created_at ? `; changed ${formatUtc(f.updated_at)}` : ""}.
      </p>
      <div className="actions">
        <button type="button" className="btn subtle" onClick={() => setEditing(true)}>
          Edit
        </button>
        <BookmarkButton file={file} target={{ kind: "finding", finding: f.id }} name={f.title} />
        <button type="button" className="btn subtle" onClick={() => setHistory((h) => !h)} aria-expanded={history}>
          Earlier versions
        </button>
        <button type="button" className="btn subtle" onClick={() => setRemoving(true)}>
          Remove…
        </button>
      </div>
      {removing && (
        <div className="callout sanctions" role="alert">
          <p style={{ margin: 0 }}>
            Remove finding {f.id}? Its last version stays in the case's activity, to restore it.
          </p>
          <div className="actions">
            <button type="button" className="btn" onClick={() => void remove()}>
              Remove finding
            </button>
            <button type="button" className="btn subtle" onClick={() => setRemoving(false)}>
              Keep it
            </button>
          </div>
        </div>
      )}
      <ErrorBox error={error} />
      {history && (
        <EarlierVersions
          caseId={file.id}
          subject={`finding:${f.id}`}
          describe={(v) => {
            const old = asFinding(v);
            return old ? <FindingSummary file={file} f={old} /> : <span className="muted small">(not readable)</span>;
          }}
          restoreLabel="Put this version back"
          onRestore={async (v) => {
            const old = asFinding(v);
            if (!old) return;
            caseChanged(
              await call("case_save_finding", {
                id: file.id,
                finding: f.id,
                previous_updated_at: f.updated_at,
                title: old.title,
                observation: old.observation,
                records: old.records,
                assessment: old.assessment,
                confidence: old.confidence,
                limitations: old.limitations,
                questions: old.questions,
              }),
            );
          }}
        />
      )}
    </article>
  );
}

/** A short view of a finding version (in earlier versions and removed findings). */
function FindingSummary({ file, f }: { file: CaseFile; f: CaseFinding }) {
  return (
    <div className="small">
      <strong>{f.title}</strong>
      {f.observation && <p className="own-note-text">Observation: {f.observation}</p>}
      {f.assessment && <p className="own-note-text">Assessment: {f.assessment}</p>}
      <p className="muted">
        {f.records.length} record{f.records.length === 1 ? "" : "s"}
        {f.records.length > 0 ? `: ${f.records.map((r) => recordLine(file, r)).join("; ")}` : ""}.{" "}
        {f.confidence ? `Confidence: ${CONFIDENCE_NAMES[f.confidence]}.` : ""}
      </p>
    </div>
  );
}

export function FindingsSection({ file }: { file: CaseFile }) {
  const [adding, setAdding] = useState<null | Partial<CaseFinding>>(null);
  const [removed, setRemoved] = useState(false);
  return (
    <section className="panel" style={{ display: "grid", gap: 12 }} aria-labelledby="findings-head">
      <div className="panel-head" style={{ marginBottom: 0 }}>
        <h2 id="findings-head">
          <Term id="finding">Findings</Term>
        </h2>
        <span className="muted small">{formatInt(file.findings.length)}</span>
      </div>
      <p className="muted small">
        Your findings: what the records show (with the records linked, so a reader can check them), kept apart from what
        you conclude. ChainTrail does not write or score them.
      </p>
      {file.findings.map((f) => (
        <FindingCard key={f.id} file={file} finding={f} />
      ))}
      {adding ? (
        <FindingEditor file={file} start={adding} onDone={() => setAdding(null)} />
      ) : (
        <div className="actions">
          <button type="button" className="btn" onClick={() => setAdding({})}>
            New finding
          </button>
          <button type="button" className="btn subtle" onClick={() => setRemoved((r) => !r)} aria-expanded={removed}>
            Removed findings
          </button>
        </div>
      )}
      {removed && !adding && <RemovedFindings file={file} onRestore={(f) => setAdding(f)} />}
    </section>
  );
}

/** Findings removed from the case, from the activity log, to add again. */
function RemovedFindings({ file, onRestore }: { file: CaseFile; onRestore: (f: Partial<CaseFinding>) => void }) {
  const [list, setList] = useState<{ at: number; f: CaseFinding }[] | null>(null);
  const [error, setError] = useState<unknown>(null);
  useEffect(() => {
    let live = true;
    (async () => {
      const log = await call("case_activity", { id: file.id, limit: 500 });
      const gone = log.entries.filter(
        (e) => e.kind === "finding_removed" && !file.findings.some((f) => `finding:${f.id}` === e.subject),
      );
      const out: { at: number; f: CaseFinding }[] = [];
      for (const e of gone) {
        const h = await call("case_activity", { id: file.id, subject: e.subject, limit: 1 });
        const f = asFinding(h.entries[0]?.previous);
        if (f) out.push({ at: e.at, f });
      }
      if (live) setList(out);
    })().catch((e: unknown) => live && setError(e));
    return () => {
      live = false;
    };
  }, [file.id, file.findings]);
  if (error) return <ErrorBox error={error} />;
  if (!list) return <p className="muted small">Reading the case's activity…</p>;
  if (list.length === 0) return <p className="muted small">No findings were removed.</p>;
  return (
    <ul className="history-list">
      {list.map(({ at, f }) => (
        <li key={`${f.id}-${at}`}>
          <span className="muted small">
            {f.id}, removed {formatUtc(at)}
          </span>
          <FindingSummary file={file} f={f} />
          <button
            type="button"
            className="btn subtle"
            onClick={() => {
              const { id: _id, created_at: _c, updated_at: _u, ...rest } = f;
              onRestore(rest);
            }}
          >
            Add it again as a new finding
          </button>
        </li>
      ))}
    </ul>
  );
}

// ---- Bookmarks -------------------------------------------------------------------------

/** Bookmark something in the case, or say under which name it already is. */
export function BookmarkButton({ file, target, name }: { file: CaseFile; target: RecordRef; name: string }) {
  const [open, setOpen] = useState(false);
  const [text, setText] = useState(name);
  const [error, setError] = useState<unknown>(null);
  const existing = file.bookmarks.find((b) => sameRecord(b.target, target));
  if (existing)
    return (
      <span className="small muted" title={existing.note || undefined}>
        Bookmarked as “{existing.name}”
      </span>
    );
  if (!open)
    return (
      <button
        type="button"
        className="btn subtle"
        onClick={() => {
          setText(name);
          setOpen(true);
        }}
      >
        Bookmark
      </button>
    );
  return (
    <form
      className="actions"
      style={{ alignItems: "flex-end" }}
      onSubmit={async (e) => {
        e.preventDefault();
        try {
          caseChanged(await call("case_add_bookmark", { id: file.id, name: text, target }));
          setOpen(false);
        } catch (err) {
          setError(err);
        }
      }}
    >
      <label className="field">
        <span>Bookmark name</span>
        <input value={text} onChange={(e) => setText(e.target.value)} maxLength={200} required autoFocus />
      </label>
      <button type="submit" className="btn">
        Save bookmark
      </button>
      <button type="button" className="btn subtle" onClick={() => setOpen(false)}>
        Cancel
      </button>
      <ErrorBox error={error} />
    </form>
  );
}

export function BookmarksSection({ file }: { file: CaseFile }) {
  const [error, setError] = useState<unknown>(null);
  return (
    <section className="panel" style={{ display: "grid", gap: 12 }} aria-labelledby="bookmarks-head">
      <div className="panel-head" style={{ marginBottom: 0 }}>
        <h2 id="bookmarks-head">
          <Term id="bookmark">Bookmarks</Term>
        </h2>
        <span className="muted small">{formatInt(file.bookmarks.length)}</span>
      </div>
      {file.bookmarks.length === 0 ? (
        <p className="muted small">
          None yet. Bookmark an address, transaction or lead from the details of a saved trace, or a finding here.
        </p>
      ) : (
        <ul className="record-list bookmarks">
          {file.bookmarks.map((b) => {
            const gone = isGone(file, b.target);
            const route = recordRoute(file.id, b.target);
            return (
              <li key={b.id} className={gone ? "gone" : undefined}>
                {gone || !route ? <strong>{b.name}</strong> : <a href={href(route)}>{b.name}</a>}{" "}
                <span className="muted small">
                  {recordText(file, b.target)}
                  {gone ? " (no longer in the case)" : ""}
                </span>
                {b.note && <span className="small own-note-text"> {b.note}</span>}
                <button
                  type="button"
                  className="btn subtle small-btn"
                  aria-label={`Remove bookmark ${b.name}`}
                  onClick={async () => {
                    try {
                      caseChanged(await call("case_remove_bookmark", { id: file.id, bookmark: b.id }));
                    } catch (e) {
                      setError(e);
                    }
                  }}
                >
                  Remove
                </button>
              </li>
            );
          })}
        </ul>
      )}
      <ErrorBox error={error} />
    </section>
  );
}

// ---- From a trace's details ------------------------------------------------------------

/**
 * Bookmark, or add to a finding, the address or transaction selected in a trace, and the
 * selected lead when the trace is saved in the open case. Shown only with a case open.
 */
export function MemoryActions({
  chain,
  target,
  item,
  lead,
}: {
  chain: Chain;
  target: "address" | "transaction";
  item: string;
  /** The lead selected here (its index), if any. */
  lead?: number;
}) {
  const ctx = useContext(CaseContext);
  const saved = useContext(SavedTraceContext);
  const [adding, setAdding] = useState(false);
  const [choice, setChoice] = useState("new");
  const [title, setTitle] = useState("");
  const [withLead, setWithLead] = useState(true);
  const [status, setStatus] = useState("");
  const [error, setError] = useState<unknown>(null);
  useEffect(() => {
    setAdding(false);
    setStatus("");
    setError(null);
  }, [item, lead]);
  if (!ctx) return null;
  const file = ctx.file;
  const inCase = saved && saved.case === file.id ? saved.trace : null;
  const leadRef: RecordRef | null = inCase && lead !== undefined ? { kind: "lead", trace: inCase, lead } : null;
  const itemRef = itemRecord(chain, target, item);
  const what = target === "address" ? "address" : "transaction";
  const add = async () => {
    setError(null);
    const refs = [itemRef, ...(leadRef && withLead ? [leadRef] : [])];
    try {
      if (choice === "new") {
        const next = await call("case_save_finding", {
          id: file.id,
          title: title.trim() || `About ${what} ${shortId(item)}`,
          observation: "",
          records: refs,
          assessment: "",
          confidence: null,
          limitations: "",
          questions: "",
        });
        caseChanged(next);
        setStatus(
          `Added as finding ${next.findings[next.findings.length - 1]?.id ?? ""}: write it up on the case page.`,
        );
      } else {
        const f = file.findings.find((x) => x.id === choice);
        if (!f) return;
        const records = [...f.records, ...refs.filter((r) => !f.records.some((x) => sameRecord(x, r)))];
        caseChanged(
          await call("case_save_finding", {
            id: file.id,
            finding: f.id,
            previous_updated_at: f.updated_at,
            title: f.title,
            observation: f.observation,
            records,
            assessment: f.assessment,
            confidence: f.confidence,
            limitations: f.limitations,
            questions: f.questions,
          }),
        );
        setStatus(`Added to finding ${f.id}.`);
      }
      setAdding(false);
    } catch (e) {
      setError(e);
    }
  };
  return (
    <div className="memory-actions">
      <div className="actions">
        <BookmarkButton
          file={file}
          target={itemRef}
          name={`${target === "address" ? "Address" : "Transaction"} ${shortId(item)}`}
        />
        {leadRef && <BookmarkButton file={file} target={leadRef} name={`Lead ${leadRef.lead + 1} of ${inCase}`} />}
        {!adding && (
          <button type="button" className="btn subtle" onClick={() => setAdding(true)}>
            Add to a finding…
          </button>
        )}
        {status && (
          <span className="small" role="status">
            {status} <a href={href({ page: "case", id: file.id })}>Open the case</a>
          </span>
        )}
      </div>
      {adding && (
        <div className="actions" style={{ alignItems: "flex-end" }}>
          <label className="field">
            <span>Finding</span>
            <select value={choice} onChange={(e) => setChoice(e.target.value)}>
              <option value="new">A new finding</option>
              {file.findings.map((f) => (
                <option key={f.id} value={f.id}>
                  {f.id}: {f.title}
                </option>
              ))}
            </select>
          </label>
          {choice === "new" && (
            <label className="field" style={{ flex: "1 1 220px" }}>
              <span>Title</span>
              <input
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                placeholder={`About ${what} ${shortId(item)}`}
              />
            </label>
          )}
          {leadRef && (
            <label className="check small">
              <input type="checkbox" checked={withLead} onChange={(e) => setWithLead(e.target.checked)} /> with lead{" "}
              {leadRef.lead + 1} of this saved trace
            </label>
          )}
          <button type="button" className="btn" onClick={() => void add()}>
            Add the {what}
          </button>
          <button type="button" className="btn subtle" onClick={() => setAdding(false)}>
            Cancel
          </button>
        </div>
      )}
      <ErrorBox error={error} />
    </div>
  );
}

// ---- Activity and earlier versions -----------------------------------------------------

/** Earlier versions of one thing (case notes, a finding), newest first, to put one back. */
export function EarlierVersions({
  caseId,
  subject,
  describe,
  onRestore,
  restoreLabel = "Put this version back",
  kinds,
}: {
  caseId: string;
  subject: string;
  /** Only changes of these kinds (a saved trace's subject also has its renames). */
  kinds?: ActivityView["kind"][];
  describe: (previous: unknown) => ReactNode;
  onRestore: (previous: unknown) => Promise<void>;
  restoreLabel?: string;
}) {
  const [log, setLog] = useState<CaseActivityView | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [status, setStatus] = useState("");
  useEffect(() => {
    call("case_activity", { id: caseId, subject, limit: 50 }).then(setLog, setError);
  }, [caseId, subject]);
  if (error) return <ErrorBox error={error} />;
  if (!log) return <p className="muted small">Reading the case's activity…</p>;
  const versions = log.entries.filter((e) => e.restorable && (!kinds || kinds.includes(e.kind)));
  if (versions.length === 0) return <p className="muted small">No earlier versions.</p>;
  return (
    <div className="earlier-versions">
      <p className="small muted">
        Each is the version a change replaced, newest first. Putting one back is itself a change, so the current version
        stays here too.
      </p>
      <ul className="history-list">
        {versions.map((e, i) => (
          <li key={`${e.at}-${i}`}>
            <span className="muted small">
              Replaced {formatUtc(e.at)}: {e.text}
            </span>
            {describe(e.previous)}
            <button
              type="button"
              className="btn subtle"
              onClick={async () => {
                setStatus("");
                try {
                  await onRestore(e.previous);
                  setLog(await call("case_activity", { id: caseId, subject, limit: 50 }));
                  setStatus("Put back.");
                } catch (err) {
                  setStatus(`Not put back: ${errorText(err)}`);
                }
              }}
            >
              {restoreLabel}
            </button>
          </li>
        ))}
      </ul>
      {status && (
        <p className="small" role="status">
          {status}
        </p>
      )}
    </div>
  );
}

const PAGE = 50;

export function ActivitySection({ file }: { file: CaseFile }) {
  const [entries, setEntries] = useState<ActivityView[]>([]);
  const [total, setTotal] = useState(0);
  const [damaged, setDamaged] = useState(0);
  const [group, setGroup] = useState("");
  const [error, setError] = useState<unknown>(null);
  const [loading, setLoading] = useState(true);
  // Read again whenever the case changes (a change adds an entry; two in the same second
  // leave `updated_at` as it was, so the file itself is the signal), or a report is noted.
  const [noted, setNoted] = useState(0);
  useEffect(() => {
    const on = () => setNoted((n) => n + 1);
    window.addEventListener(ACTIVITY_EVENT, on);
    return () => window.removeEventListener(ACTIVITY_EVENT, on);
  }, []);
  useEffect(() => {
    let live = true;
    setLoading(true);
    call("case_activity", { id: file.id, limit: PAGE }).then(
      (v) => {
        if (!live) return;
        setEntries(v.entries);
        setTotal(v.total);
        setDamaged(v.damaged);
        setLoading(false);
      },
      (e: unknown) => live && (setError(e), setLoading(false)),
    );
    return () => {
      live = false;
    };
  }, [file, noted]);
  const more = async () => {
    try {
      const v = await call("case_activity", { id: file.id, limit: PAGE, skip: entries.length });
      setEntries((x) => [...x, ...v.entries]);
      setTotal(v.total);
    } catch (e) {
      setError(e);
    }
  };
  const kinds = ACTIVITY_GROUPS.find((g) => g.name === group)?.kinds;
  const shown = kinds ? entries.filter((e) => kinds.includes(e.kind)) : entries;
  return (
    <section className="panel" style={{ display: "grid", gap: 12 }} aria-labelledby="activity-head">
      <div className="panel-head" style={{ marginBottom: 0 }}>
        <h2 id="activity-head">
          <Term id="activity-log">Activity</Term>
        </h2>
        <label className="field" style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
          <span className="small">Show</span>
          <select value={group} onChange={(e) => setGroup(e.target.value)}>
            <option value="">Everything</option>
            {ACTIVITY_GROUPS.map((g) => (
              <option key={g.name} value={g.name}>
                {g.name}
              </option>
            ))}
          </select>
        </label>
      </div>
      <p className="muted small">
        What was done in this case, newest first: traces saved, notes and findings changed, reports made, facts
        verified. Kept in the case folder on this computer.
      </p>
      <ErrorBox error={error} />
      {loading && entries.length === 0 ? (
        <p className="muted small">Reading…</p>
      ) : shown.length === 0 ? (
        <p className="muted small">Nothing yet{kinds ? " of this kind" : ""}.</p>
      ) : (
        <ol className="activity-list">
          {shown.map((e, i) => {
            const route = subjectRoute(file.id, e.subject);
            return (
              <li key={`${e.at}-${i}`}>
                <time className="muted small" dateTime={new Date(e.at * 1000).toISOString()}>
                  {formatUtc(e.at)}
                </time>{" "}
                {route ? <a href={safeHref(href(route))}>{e.text}</a> : <span>{e.text}</span>}
              </li>
            );
          })}
        </ol>
      )}
      {entries.length < total && (
        <button type="button" className="btn subtle" onClick={() => void more()}>
          Show earlier ({formatInt(total - entries.length)} more)
        </button>
      )}
      {damaged > 0 && (
        <p className="small" role="note">
          {damaged} line{damaged === 1 ? "" : "s"} of the activity log could not be read (damaged, or cut off when the
          computer stopped); the rest is shown.
        </p>
      )}
    </section>
  );
}
