// Case files in mock mode (`?mock=1`): the service's case commands (crates/ct-service/src/
// cases.rs) on this browser tab's session storage, with the same checks the UI relies on
// (conflicts, missing cases). Demos and browser tests only.

import type {
  AccountTraceView,
  ActivityKind,
  Annotation,
  CaseFile,
  CaseTraceEntry,
  CaseFinding,
  CaseFindingRequest,
  CaseWorkspace,
  Chain,
  Commands,
  RecordRef,
  SearchField,
  SearchHit,
  TraceKind,
  TraceView,
} from "./types";
import { CHAIN_NAMES } from "../lib/assets";
import { normalizeItem } from "../lib/cases";
import { shortSeed } from "../lib/format";
import { recordText, sameRecord } from "../lib/memory";
import { snippet } from "../lib/search";

interface Saved {
  kind: TraceKind;
  saved_at: number;
  request: unknown;
  view: unknown;
  view_state: unknown;
}

interface Store {
  cases: Record<string, CaseFile>;
  traces: Record<string, Saved>;
  /** By case id; absent in sessions stored before it existed. */
  workspaces?: Record<string, CaseWorkspace>;
  /** Each case's activity log, oldest first (`activity.jsonl`). */
  activity?: Record<string, Entry[]>;
}

interface Entry {
  at: number;
  kind: ActivityKind;
  subject: string;
  text: string;
  previous?: unknown;
  data?: unknown;
}

const KEY = "chaintrail-mock-cases";
let memory: Store | null = null;

function load(): Store {
  if (memory) return memory;
  try {
    memory = JSON.parse(sessionStorage.getItem(KEY) ?? "null") as Store | null;
  } catch {
    memory = null;
  }
  memory ??= { cases: {}, traces: {} };
  return memory;
}

function save(s: Store): void {
  memory = s;
  try {
    sessionStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* storage full or unavailable: kept in memory */
  }
}

const now = () => Math.floor(Date.now() / 1000);
const fail = (kind: string, message: string) => {
  throw { kind, message };
};

function get(s: Store, id: string): CaseFile {
  const c = s.cases[id];
  if (!c) fail("not_found", `There is no case ${id} on this computer (it may have been deleted).`);
  return c!;
}

function conflict(what: string): never {
  throw {
    kind: "conflict",
    message: `The ${what} changed in another window since you opened it, so your change was not saved. Reload to see the other change (copy your text first).`,
  };
}

function summarize(id: string, kind: TraceKind, request: unknown, view: unknown): CaseTraceEntry {
  const v = view as TraceView | AccountTraceView;
  const r = v.report;
  const account = "chain" in r;
  const chain: Chain = account ? r.chain : "bitcoin";
  const leads = r.leads as { kind: { kind: string; stop?: { reason: string } } }[];
  const entry: CaseTraceEntry = {
    id,
    kind,
    title: "",
    note: "",
    saved_at: now(),
    chain,
    direction: r.direction,
    seed: r.seed,
    seed_amount: String(r.seed_amount),
    symbol: account ? r.seed_asset.symbol : "BTC",
    decimals: account ? r.seed_asset.decimals : 8,
    leads: leads.length,
    endpoints: leads.filter((l) => l.kind.kind === "endpoint").length,
    partial: leads.some((l) => l.kind.kind === "unexplored" && (l.kind.stop?.reason === "stopped" || l.kind.stop?.reason === "error")),
    generated_at: v.generated_at ?? 0,
    tip_height: v.data?.tip_height ?? null,
    label_digest: v.data?.labels.digest ?? null,
    app_version: v.data?.app_version ?? null,
    continued_from: r.config.continued_from ?? null,
    request: request as CaseTraceEntry["request"],
  };
  entry.title = `${r.direction === "forward" ? "Forward" : "Backward"}${account ? ` on ${CHAIN_NAMES[chain]}` : ""} from ${shortSeed(r.seed)}`;
  return entry;
}

let counter = 0;

function append(s: Store, id: string, entries: Omit<Entry, "at">[]): void {
  if (entries.length === 0) return;
  s.activity ??= {};
  s.activity[id] = [...(s.activity[id] ?? []), ...entries.map((e) => ({ at: now(), ...e }))];
  save(s);
}

/** As the service does after "Verify facts" on a saved trace (verify.rs): the outcome goes into
 * the case's activity. Nothing when the case or the trace is not there. */
export function mockLogVerification(caseId: string, trace: string, v: { findings: { severity: string }[]; gaps: string[]; verified_at: number }): void {
  const s = load();
  if (!s.cases[caseId]?.traces.some((t) => t.id === trace)) return;
  const wrong = v.findings.filter((f) => f.severity === "mismatch").length;
  const unverified = v.findings.filter((f) => f.severity === "unverified").length;
  const passed = wrong === 0 && unverified === 0 && v.gaps.length === 0;
  const text =
    wrong > 0
      ? `Facts of saved trace ${trace} checked: ${wrong} wrong (do not rely on it)`
      : passed
        ? `Facts of saved trace ${trace} checked: all verified, none wrong`
        : `Facts of saved trace ${trace} checked: none wrong, but not everything could be checked (${unverified} not verified, ${v.gaps.length} kinds of fact not checked yet)`;
  append(s, caseId, [
    { kind: "facts_verified", subject: `trace:${trace}`, text, data: { passed, wrong, unverified, gaps: v.gaps.length, verified_at: v.verified_at } },
  ]);
}

/** The service's record checks (cases/memory.rs `check_record`), on what mock mode keeps. */
function checkRecord(c: CaseFile, r: RecordRef): RecordRef {
  switch (r.kind) {
    case "address":
      return { ...r, address: normalizeItem(r.chain, "address", r.address) };
    case "transaction":
      return { ...r, txid: normalizeItem(r.chain, "transaction", r.txid) };
    case "trace":
    case "lead": {
      const t = c.traces.find((e) => e.id === r.trace);
      if (!t) fail("not_found", `Case ${c.id} has no saved trace ${r.trace}.`);
      if (r.kind === "lead" && (r.lead < 0 || r.lead >= t!.leads)) fail("invalid_input", `Saved trace ${r.trace} has no lead ${r.lead + 1}.`);
      return r;
    }
    case "finding":
      if (!c.findings.some((f) => f.id === r.finding)) fail("not_found", `The case has no finding ${r.finding}.`);
      return r;
  }
}

/** The service's search (cases/search.rs) on what mock mode keeps. */
function searchCases(s: Store, query: string, only: string | null, limit: number) {
  const q = query.trim();
  if ([...q].length < 2) fail("invalid_input", "Type at least 2 characters to search.");
  const cases = Object.values(s.cases)
    .filter((c) => !only || c.id === only)
    .sort((a, b) => b.updated_at - a.updated_at || a.id.localeCompare(b.id));
  const idLike = q.length >= 16 && /^[0-9A-Za-z:]+$/.test(q);
  const hits: SearchHit[] = [];
  let truncated = false;
  for (const c of cases) {
    const found: SearchHit[] = [];
    const hit = (field: SearchField, place: string, target: RecordRef | null, chain: Chain | null, text: string) => {
      const m = snippet(text, q);
      if (m) found.push({ case_id: c.id, case_title: c.title, field, place, target, chain, ...m });
    };
    const ids = (r: RecordRef): [Chain, string] | null =>
      r.kind === "address" ? [r.chain, r.address] : r.kind === "transaction" ? [r.chain, r.txid] : null;
    hit("case_title", "Case name", null, null, c.title);
    hit("case_notes", "Case notes", null, null, c.notes);
    for (const f of c.findings) {
      const place = `Finding ${f.id}: ${f.title}`;
      const target: RecordRef = { kind: "finding", finding: f.id };
      hit("finding_title", place, target, null, f.title);
      hit("finding_observation", place, target, null, f.observation);
      hit("finding_assessment", place, target, null, f.assessment);
      hit("finding_limitations", place, target, null, f.limitations);
      hit("finding_questions", place, target, null, f.questions);
      for (const r of f.records) {
        const x = ids(r);
        if (x) hit("finding_record", place, target, x[0], x[1]);
      }
    }
    for (const t of c.traces) {
      const place = `Saved trace ${t.id}: ${t.title}`;
      const target: RecordRef = { kind: "trace", trace: t.id };
      hit("trace_title", place, target, t.chain, t.title);
      hit("trace_note", place, target, t.chain, t.note);
      hit("trace_seed", place, target, t.chain, t.seed);
    }
    for (const b of c.bookmarks) {
      const x = ids(b.target);
      hit("bookmark_name", `Bookmark “${b.name}”`, b.target, x?.[0] ?? null, b.name);
      hit("bookmark_note", `Bookmark “${b.name}”`, b.target, x?.[0] ?? null, b.note);
      if (x) hit("bookmark_target", `Bookmark “${b.name}”`, b.target, x[0], x[1]);
    }
    for (const a of c.annotations) {
      const target: RecordRef = a.target === "address" ? { kind: "address", chain: a.chain, address: a.item } : { kind: "transaction", chain: a.chain, txid: a.item };
      hit("note_item", `Note on ${a.target} ${a.item}`, target, a.chain, a.item);
      hit("note", `Note on ${a.target} ${a.item}`, target, a.chain, a.note);
    }
    if (idLike)
      for (const t of c.traces) {
        if (found.some((h) => h.field === "trace_seed" && h.target?.kind === "trace" && h.target.trace === t.id)) continue;
        const saved = s.traces[`${c.id}/${t.id}`];
        if (saved && JSON.stringify(saved).toLowerCase().includes(q.toLowerCase()))
          found.push({
            case_id: c.id,
            case_title: c.title,
            field: "trace_data",
            place: `Appears in what saved trace ${t.id} read: ${t.title}`,
            target: { kind: "trace", trace: t.id },
            chain: t.chain,
            before: "",
            matched: q,
            after: "",
          });
      }
    for (const h of found) {
      if (hits.length === limit) {
        truncated = true;
        break;
      }
      hits.push(h);
    }
    if (truncated) break;
  }
  return { hits, cases: cases.length, truncated, searched_trace_data: idLike, problems: [] };
}

function checkFinding(c: CaseFile, q: CaseFindingRequest, had: RecordRef[]): Omit<CaseFinding, "id" | "created_at" | "updated_at"> {
  const title = q.title.trim();
  if (!title) fail("invalid_input", "Give the finding a name.");
  const records: RecordRef[] = [];
  for (const r of q.records) {
    const kept = had.some((x) => sameRecord(x, r)) ? r : checkRecord(c, r);
    if (!records.some((x) => sameRecord(x, kept))) records.push(kept);
  }
  return {
    title,
    observation: q.observation.trimEnd(),
    records,
    assessment: q.assessment.trimEnd(),
    confidence: q.confidence,
    limitations: q.limitations.trimEnd(),
    questions: q.questions.trimEnd(),
  };
}

export function mockCaseCall(name: keyof Commands, req: unknown): unknown {
  const s = load();
  const q = req as Record<string, unknown>;
  const id = String(q.id ?? "");
  const change = (f: (c: CaseFile, log: (e: Omit<Entry, "at">) => void) => void): CaseFile => {
    const c = structuredClone(get(s, id));
    const entries: Omit<Entry, "at">[] = [];
    f(c, (e) => entries.push(e));
    c.updated_at = now();
    s.cases[id] = c;
    save(s);
    append(s, id, entries);
    return c;
  };
  switch (name) {
    case "case_list":
      return {
        cases: Object.values(s.cases)
          .sort((a, b) => b.updated_at - a.updated_at)
          .map((c) => ({
            id: c.id,
            title: c.title,
            created_at: c.created_at,
            updated_at: c.updated_at,
            traces: c.traces.length,
            annotations: c.annotations.length,
            findings: c.findings.length,
          })),
        problems: [],
        folder: "(demo: this browser tab only)",
      };
    case "case_create": {
      const title = String(q.title ?? "").trim();
      if (!title) fail("invalid_input", "Give the case a name.");
      const t = now();
      const c: CaseFile = {
        format: "chaintrail-case",
        version: 2,
        id: `${new Date().toISOString().slice(0, 10)}-${(Date.now() + ++counter).toString(16).slice(-6)}`,
        title,
        notes: String(q.notes ?? ""),
        created_at: t,
        updated_at: t,
        next_trace: 1,
        traces: [],
        annotations: [],
        next_finding: 1,
        findings: [],
        next_bookmark: 1,
        bookmarks: [],
      };
      s.cases[c.id] = c;
      save(s);
      if (!q.imported) append(s, c.id, [{ kind: "case_created", subject: "case", text: `Case started: ${title}` }]);
      return c;
    }
    case "case_get":
      return get(s, id);
    case "case_update":
      return change((c, log) => {
        if (typeof q.notes === "string") {
          if (typeof q.previous_notes === "string" && q.previous_notes !== c.notes) conflict("case notes");
          if (q.notes !== c.notes) log({ kind: "case_notes_changed", subject: "notes", text: "Case notes changed", previous: c.notes });
          c.notes = q.notes;
        }
        if (typeof q.title === "string" && q.title.trim() && q.title.trim() !== c.title) {
          log({ kind: "case_renamed", subject: "case", text: `Case renamed from “${c.title}” to “${q.title.trim()}”`, previous: c.title });
          c.title = q.title.trim();
        }
      });
    case "case_delete":
      get(s, id);
      delete s.cases[id];
      for (const k of Object.keys(s.traces)) if (k.startsWith(`${id}/`)) delete s.traces[k];
      if (s.workspaces) delete s.workspaces[id];
      if (s.activity) delete s.activity[id];
      save(s);
      return null;
    case "case_add_trace":
      return change((c, log) => {
        const tid = `t${c.next_trace++}`;
        const e = summarize(tid, q.kind as TraceKind, q.request, q.view);
        if (typeof q.title === "string" && q.title.trim()) e.title = q.title.trim();
        e.note = typeof q.note === "string" ? q.note : "";
        c.traces.push(e);
        log({ kind: "trace_saved", subject: `trace:${tid}`, text: `Trace saved as ${tid}: ${e.title}` });
        s.traces[`${id}/${tid}`] = { kind: e.kind, saved_at: e.saved_at, request: q.request, view: q.view, view_state: q.view_state ?? null };
      });
    case "case_trace": {
      const c = get(s, id);
      const entry = c.traces.find((t) => t.id === q.trace);
      const saved = s.traces[`${id}/${String(q.trace)}`];
      if (!entry || !saved) fail("not_found", `Case ${id} has no saved trace ${String(q.trace)}.`);
      return { case_id: c.id, case_title: c.title, entry, request: saved!.request, view: saved!.view, view_state: saved!.view_state };
    }
    case "case_update_trace":
      return change((c, log) => {
        const e = c.traces.find((t) => t.id === q.trace);
        if (!e) return fail("not_found", `no saved trace ${String(q.trace)}`);
        if (typeof q.note === "string") {
          if (typeof q.previous_note === "string" && q.previous_note !== e.note) conflict("trace note");
          if (q.note !== e.note) log({ kind: "trace_note_changed", subject: `trace:${e.id}`, text: `Note on saved trace ${e.id} changed`, previous: e.note });
          e.note = q.note;
        }
        if (typeof q.title === "string" && q.title.trim() && q.title.trim() !== e.title) {
          log({ kind: "trace_renamed", subject: `trace:${e.id}`, text: `Saved trace ${e.id} renamed to “${q.title.trim()}”`, previous: e.title });
          e.title = q.title.trim();
        }
        if (q.view_state !== undefined) {
          const saved = s.traces[`${id}/${e.id}`];
          if (saved) saved.view_state = q.view_state;
        }
      });
    case "case_workspace": {
      const c = get(s, id);
      const w = s.workspaces?.[id];
      const known = w?.last_trace && c.traces.some((t) => t.id === w.last_trace);
      return {
        format: "chaintrail-case-workspace",
        version: 1,
        updated_at: w?.updated_at ?? 0,
        last_trace: known ? w!.last_trace : null,
        view_state: known ? w!.view_state : null,
      };
    }
    case "case_set_workspace": {
      const c = get(s, id);
      if (!c.traces.some((t) => t.id === q.last_trace)) fail("not_found", `Case ${id} has no saved trace ${String(q.last_trace)}.`);
      const w: CaseWorkspace = {
        format: "chaintrail-case-workspace",
        version: 1,
        updated_at: now(),
        last_trace: String(q.last_trace),
        view_state: q.view_state ?? null,
      };
      s.workspaces = { ...(s.workspaces ?? {}), [id]: w };
      save(s);
      return w;
    }
    case "case_remove_trace":
      return change((c, log) => {
        const gone = c.traces.find((t) => t.id === q.trace);
        if (!gone) fail("not_found", `no saved trace ${String(q.trace)}`);
        log({ kind: "trace_removed", subject: `trace:${gone!.id}`, text: `Saved trace ${gone!.id} removed: ${gone!.title}`, previous: gone });
        c.traces = c.traces.filter((t) => t.id !== q.trace);
        delete s.traces[`${id}/${String(q.trace)}`];
      });
    case "case_annotate":
      return change((c, log) => {
        const chain = q.chain as Chain;
        const target = q.target as Annotation["target"];
        const item = normalizeItem(chain, target, String(q.item));
        const note = String(q.note ?? "").trimEnd();
        const at = c.annotations.findIndex((a) => a.chain === chain && a.target === target && a.item === item);
        const current = at >= 0 ? c.annotations[at]!.note : "";
        if (typeof q.previous === "string" && q.previous.trimEnd() !== current) conflict("note");
        const subject = `note:${chain}:${target}:${item}`;
        const what = recordText(c, target === "address" ? { kind: "address", chain, address: item } : { kind: "transaction", chain, txid: item });
        if (!note.trim()) {
          if (at >= 0) {
            log({ kind: "note_removed", subject, text: `Note on ${what} removed`, previous: current });
            c.annotations.splice(at, 1);
          }
        } else if (at >= 0) {
          if (note !== current) {
            log({ kind: "note_changed", subject, text: `Note on ${what} changed`, previous: current });
            c.annotations[at] = { ...c.annotations[at]!, note, updated_at: now() };
          }
        } else {
          log({ kind: "note_written", subject, text: `Note on ${what} written` });
          c.annotations.push({ chain, target, item, note, updated_at: now() });
        }
      });
    case "case_export": {
      const c = get(s, id);
      append(s, id, [{ kind: "case_exported", subject: "case", text: "Case exported to a file" }]);
      return {
        format: "chaintrail-case-export",
        version: 1,
        exported_at: now(),
        app_version: "mock",
        case: c,
        traces: c.traces.map((t) => ({ format: "chaintrail-case-trace", version: 1, id: t.id, ...s.traces[`${id}/${t.id}`] })),
      };
    }
    case "case_import": {
      const b = q.bundle as { format?: string; case?: CaseFile; traces?: (Saved & { id: string })[] };
      if (b?.format !== "chaintrail-case-export" || !b.case) fail("invalid_input", "This file is not a ChainTrail case export file");
      const c = mockCaseCall("case_create", { title: b.case!.title, notes: b.case!.notes, imported: true }) as CaseFile;
      const out = structuredClone(c);
      // Ids are kept, so findings and bookmarks still point at the same traces.
      for (const e of b.case!.traces) {
        const saved = b.traces?.find((t) => t.id === e.id);
        if (!saved) fail("invalid_input", `This case file lacks its trace ${e.id}.`);
        out.traces.push({ ...e });
        s.traces[`${c.id}/${e.id}`] = { kind: saved!.kind, saved_at: saved!.saved_at, request: saved!.request, view: saved!.view, view_state: saved!.view_state };
      }
      const num = (ids: string[], from: number | undefined) => Math.max(from ?? 1, ...ids.map((x) => Number(x.slice(1)) + 1));
      out.next_trace = num(out.traces.map((t) => t.id), b.case!.next_trace);
      out.annotations = b.case!.annotations ?? [];
      out.findings = b.case!.findings ?? [];
      out.next_finding = num(out.findings.map((f) => f.id), b.case!.next_finding);
      out.bookmarks = b.case!.bookmarks ?? [];
      out.next_bookmark = num(out.bookmarks.map((x) => x.id), b.case!.next_bookmark);
      s.cases[c.id] = out;
      save(s);
      append(s, c.id, [{ kind: "case_imported", subject: "case", text: `Case imported from a file: ${out.title}` }]);
      return out;
    }
    case "case_save_finding": {
      const r = q as unknown as CaseFindingRequest;
      return change((c, log) => {
        if (!r.finding) {
          const f = checkFinding(c, r, []);
          const fid = `f${c.next_finding++}`;
          log({ kind: "finding_added", subject: `finding:${fid}`, text: `Finding ${fid} added: ${f.title}` });
          c.findings.push({ id: fid, ...f, created_at: now(), updated_at: now() });
          return;
        }
        const at = c.findings.findIndex((f) => f.id === r.finding);
        if (at < 0) fail("not_found", `The case has no finding ${r.finding}.`);
        const old = c.findings[at]!;
        if (typeof r.previous_updated_at === "number" && r.previous_updated_at !== old.updated_at) conflict("finding");
        const next = { ...old, ...checkFinding(c, r, old.records) };
        if (JSON.stringify(next) === JSON.stringify(old)) return;
        next.updated_at = Math.max(now(), old.updated_at + 1);
        log({ kind: "finding_changed", subject: `finding:${old.id}`, text: `Finding ${old.id} changed: ${next.title}`, previous: old });
        c.findings[at] = next;
      });
    }
    case "case_remove_finding":
      return change((c, log) => {
        const gone = c.findings.find((f) => f.id === q.finding);
        if (!gone) return fail("not_found", `The case has no finding ${String(q.finding)}.`);
        log({ kind: "finding_removed", subject: `finding:${gone.id}`, text: `Finding ${gone.id} removed: ${gone.title}`, previous: gone });
        c.findings = c.findings.filter((f) => f !== gone);
      });
    case "case_add_bookmark":
      return change((c, log) => {
        const name = String(q.name ?? "").trim();
        if (!name) fail("invalid_input", "Give the bookmark a name.");
        const target = checkRecord(c, q.target as RecordRef);
        const had = c.bookmarks.find((b) => sameRecord(b.target, target));
        if (had) fail("invalid_input", `This is already bookmarked as “${had.name}”.`);
        const bid = `b${c.next_bookmark++}`;
        log({ kind: "bookmark_added", subject: `bookmark:${bid}`, text: `Bookmark “${name}” added on ${recordText(c, target)}` });
        c.bookmarks.push({ id: bid, name, target, note: String(q.note ?? "").trimEnd(), created_at: now() });
      });
    case "case_remove_bookmark":
      return change((c, log) => {
        const gone = c.bookmarks.find((b) => b.id === q.bookmark);
        if (!gone) return fail("not_found", `The case has no bookmark ${String(q.bookmark)}.`);
        log({ kind: "bookmark_removed", subject: `bookmark:${gone.id}`, text: `Bookmark “${gone.name}” removed`, previous: gone });
        c.bookmarks = c.bookmarks.filter((b) => b !== gone);
      });
    case "case_activity": {
      get(s, id);
      const subject = typeof q.subject === "string" ? q.subject : null;
      const all = [...(s.activity?.[id] ?? [])].reverse().filter((e) => subject === null || e.subject === subject);
      const limit = Math.min(Math.max(Number(q.limit ?? 100), 1), 500);
      const skip = Number(q.skip ?? 0);
      return {
        entries: all.slice(skip, skip + limit).map((e) => ({
          at: e.at,
          kind: e.kind,
          subject: e.subject,
          text: e.text,
          restorable: e.previous !== undefined,
          previous: subject !== null ? (e.previous ?? null) : null,
          data: e.data ?? null,
        })),
        total: all.length,
        damaged: 0,
      };
    }
    case "case_search":
      return searchCases(s, String(q.query ?? ""), typeof q.case === "string" ? q.case : null, Math.min(Math.max(Number(q.limit ?? 50), 1), 200));
    case "case_log": {
      get(s, id);
      if (q.kind !== "report_made") fail("invalid_input", "The app logs only reports it made.");
      const text = String(q.text ?? "").trim();
      if (!text) fail("invalid_input", "Say what was done.");
      append(s, id, [{ kind: "report_made", subject: "case", text }]);
      return null;
    }
  }
  return fail("not_found", `unknown command ${String(name)}`);
}
