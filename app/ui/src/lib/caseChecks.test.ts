import { describe, expect, it } from "vitest";
import type { AccountTraceView, ActivityView, CaseFile, CaseFinding, CaseTraceView, TraceData, TraceView } from "../api/types";
import forward from "../../fixtures/btc_trace_forward.json";
import exchange10 from "../../fixtures/eth_trace_exchange10.json";
import {
  CHECKED,
  type CaseVerifications,
  LEVEL_ORDER,
  type VerificationRecord,
  byLevel,
  caseChecks,
  checkLine,
  latestVerification,
  verificationRecord,
  verificationText,
} from "./caseChecks";
import { toTrace } from "./model";

const data: TraceData = {
  app_version: "0.3.0",
  chain: "bitcoin",
  source: "mempool.space",
  tip_height: 926_101,
  cached: true,
  labels: { digest: "a".repeat(64), labelled_addresses: 1, packs: [] },
  as_of_height: null,
};
const btc = { ...(forward as unknown as TraceView), data };
const eth = { ...(exchange10 as unknown as AccountTraceView), data: { ...data, chain: "ethereum" as const } };

function entry(id: string, view: TraceView | AccountTraceView, partial = false) {
  const t = toTrace(view);
  return {
    id,
    kind: t.chain === "bitcoin" ? ("bitcoin" as const) : ("account" as const),
    title: `Trace ${id}`,
    note: "",
    saved_at: 1_764_000_000,
    chain: t.chain,
    direction: t.direction,
    seed: t.seed,
    seed_amount: t.seedAmount.toString(),
    symbol: t.seedAsset.symbol,
    decimals: t.seedAsset.decimals,
    leads: t.leads.length,
    endpoints: 0,
    partial,
    generated_at: 1_764_000_000,
    tip_height: 926_101,
    label_digest: "a".repeat(64),
    app_version: "0.3.0",
    continued_from: null,
    request: { txid: "x", direction: t.direction },
  };
}

const finding = (id: string, over: Partial<CaseFinding> = {}): CaseFinding => ({
  id,
  title: `Finding ${id}`,
  observation: "Lead 1 of t1 ends at an exchange.",
  records: [{ kind: "lead", trace: "t1", lead: 0 }],
  assessment: "",
  confidence: null,
  limitations: "",
  questions: "",
  created_at: 1_764_000_000,
  updated_at: 1_764_000_000,
  ...over,
});

const base: CaseFile = {
  format: "chaintrail-case",
  version: 2,
  id: "2026-11-30-abc123",
  title: "A case",
  notes: "",
  created_at: 1_764_000_000,
  updated_at: 1_764_000_100,
  next_trace: 3,
  traces: [entry("t1", btc), entry("t2", eth)],
  annotations: [],
  next_finding: 2,
  findings: [finding("f1")],
  next_bookmark: 1,
  bookmarks: [],
};
const saved = (file: CaseFile, id: string, view: TraceView | AccountTraceView): CaseTraceView => ({
  case_id: file.id,
  case_title: file.title,
  entry: file.traces.find((e) => e.id === id)!,
  request: { txid: "x", direction: "forward" },
  view,
  view_state: null,
});
const both = [saved(base, "t1", btc), saved(base, "t2", eth)];

const passed: VerificationRecord = { at: 1_764_000_500, outcome: "passed", wrong: 0, unverified: 0, gaps: 0 };
const verified = (over: Record<string, VerificationRecord | null> = {}, damaged = 0): CaseVerifications => ({
  byTrace: new Map<string, VerificationRecord | null>(Object.entries({ t1: passed, t2: passed, ...over })),
  damaged,
});
const kinds = (file: CaseFile, traces = both, v: CaseVerifications | null = verified()) => caseChecks(file, traces, v).map((c) => c.kind);

const logged = (at: number, d: unknown, kind: ActivityView["kind"] = "facts_verified"): ActivityView => ({
  at,
  kind,
  subject: "trace:t1",
  text: "Facts of saved trace t1 checked",
  previous: null,
  restorable: false,
  data: d,
});

describe("a check of a saved trace's facts, as the activity log records it", () => {
  it("is read from the entry the service writes", () => {
    expect(verificationRecord(logged(10, { passed: true, wrong: 0, unverified: 0, gaps: 0, verified_at: 9 }))).toEqual({ at: 9, outcome: "passed", wrong: 0, unverified: 0, gaps: 0 });
    expect(verificationRecord(logged(10, { passed: false, wrong: 2, unverified: 1, gaps: 0, verified_at: 9 }))?.outcome).toBe("wrong");
    expect(verificationRecord(logged(10, { passed: false, wrong: 0, unverified: 3, gaps: 1, verified_at: 9 }))).toMatchObject({ outcome: "incomplete", unverified: 3, gaps: 1 });
    // Any other entry about the trace is not a check.
    expect(verificationRecord(logged(10, { passed: true, wrong: 0, unverified: 0, gaps: 0 }, "trace_saved"))).toBeNull();
    // The log's own time when the entry carries none.
    expect(verificationRecord(logged(10, { passed: true, wrong: 0, unverified: 0, gaps: 0 }))?.at).toBe(10);
  });

  it("is never a pass while anything is wrong, unverified or not checked, whatever the flag says", () => {
    expect(verificationRecord(logged(1, { passed: true, wrong: 1, unverified: 0, gaps: 0 }))?.outcome).toBe("wrong");
    expect(verificationRecord(logged(1, { passed: true, wrong: 0, unverified: 1, gaps: 0 }))?.outcome).toBe("incomplete");
    expect(verificationRecord(logged(1, { passed: true, wrong: 0, unverified: 0, gaps: 2 }))?.outcome).toBe("incomplete");
  });

  it("is not guessed from an entry it cannot read", () => {
    for (const d of [null, undefined, "passed", {}, { passed: "yes", wrong: 0, unverified: 0, gaps: 0 }, { passed: true, wrong: -1, unverified: 0, gaps: 0 }, { passed: true }])
      expect(verificationRecord(logged(7, d))).toEqual({ at: 7, outcome: "unclear", wrong: 0, unverified: 0, gaps: 0 });
    expect(verificationText(verificationRecord(logged(7, {})))).toContain("Treat its facts as not verified");
  });

  it("takes the latest check, in whatever order the entries come", () => {
    const old = logged(5, { passed: false, wrong: 1, unverified: 0, gaps: 0, verified_at: 5 });
    const recent = logged(9, { passed: true, wrong: 0, unverified: 0, gaps: 0, verified_at: 9 });
    const other = logged(12, null, "trace_renamed");
    expect(latestVerification([recent, old, other])?.outcome).toBe("passed");
    expect(latestVerification([other, old, recent])?.outcome).toBe("passed");
    expect(latestVerification([old])?.outcome).toBe("wrong");
    expect(latestVerification([other])).toBeNull();
    expect(latestVerification([])).toBeNull();
  });

  it("is said in words that claim no more than the record", () => {
    expect(verificationText(null)).toMatch(/^No check of its facts is recorded in this case's activity log/);
    expect(verificationText(null)).toContain("a case imported from a file starts a new log");
    expect(verificationText(passed)).toMatch(/every fact it read was checked against independent sources, and none was wrong\.$/);
    expect(verificationText({ at: 1, outcome: "wrong", wrong: 1, unverified: 0, gaps: 0 })).toContain("1 fact the trace used was wrong. Do not rely on this trace");
    expect(verificationText({ at: 1, outcome: "wrong", wrong: 3, unverified: 0, gaps: 0 })).toContain("3 facts the trace used were wrong");
    const part = verificationText({ at: 1, outcome: "incomplete", wrong: 0, unverified: 2, gaps: 1 });
    expect(part).toContain("none was wrong, but not everything could be checked (2 could not be verified; 1 kind of fact cannot be checked yet)");
    expect(part).toContain("This is not a full verification.");
  });
});

describe("the check before a case report", () => {
  it("points nothing out in a case that is complete, verified and whose findings rest on records", () => {
    expect(caseChecks(base, both, verified())).toEqual([]);
  });

  it("changes nothing in the case", () => {
    const file: CaseFile = { ...base, findings: [finding("f1", { records: [] }), finding("f2", { records: [{ kind: "trace", trace: "t9" }], questions: "Who?" })] };
    const before = JSON.stringify(file);
    caseChecks(file, [both[0]!], null);
    expect(JSON.stringify(file)).toBe(before);
  });

  it("says a saved trace cannot be relied on when its facts were wrong or it cannot be read", () => {
    const wrong = caseChecks(base, both, verified({ t1: { at: 1_764_000_500, outcome: "wrong", wrong: 2, unverified: 0, gaps: 0 } }));
    expect(wrong).toHaveLength(1);
    expect(wrong[0]).toMatchObject({ kind: "trace_wrong", level: "stop", subject: { kind: "trace", trace: "t1" } });
    expect(checkLine(wrong[0]!)).toMatch(/^Saved trace t1 “Trace t1”: Its facts were checked .* 2 facts the trace used were wrong\. Do not rely on this trace/);
    const unread = caseChecks(base, [both[0]!], verified());
    expect(unread.map((c) => [c.kind, c.level])).toEqual([["trace_unreadable", "stop"]]);
    expect(checkLine(unread[0]!)).toBe("Saved trace t2 “Trace t2” could not be read. The report says so in its place; nothing of the trace is in it.");
  });

  it("points out a trace that is partial, not verified, or only partly verified", () => {
    const partial: CaseFile = { ...base, traces: [entry("t1", btc, true), entry("t2", eth)] };
    expect(kinds(partial)).toEqual(["trace_partial"]);
    expect(kinds(base, both, verified({ t2: null }))).toEqual(["trace_unverified"]);
    expect(kinds(base, both, verified({ t2: { at: 1, outcome: "incomplete", wrong: 0, unverified: 0, gaps: 1 } }))).toEqual(["trace_part_verified"]);
    expect(kinds(base, both, verified({ t2: { at: 1, outcome: "unclear", wrong: 0, unverified: 0, gaps: 0 } }))).toEqual(["trace_check_unclear"]);
    for (const c of caseChecks(base, both, verified({ t1: null, t2: null }))) expect(c.level).toBe("attention");
  });

  it("says when it cannot tell whether traces were verified, instead of saying they were not", () => {
    const none = caseChecks(base, both, null);
    expect(none.map((c) => c.kind)).toEqual(["log_unread"]);
    expect(checkLine(none[0]!)).toContain("cannot say whether the facts of the saved traces were verified");
    // The log answered for one trace only.
    const one = caseChecks(base, both, { byTrace: new Map([["t1", passed]]), damaged: 0 });
    expect(one.map((c) => c.kind)).toEqual(["log_unread"]);
    expect(one[0]!.text).toContain("could not be read for t2");
    // Lines of the log that cannot be read: a check may be missing.
    const damaged = caseChecks(base, both, verified({}, 2));
    expect(damaged.map((c) => c.kind)).toEqual(["log_damaged"]);
    expect(damaged[0]!.text).toContain("2 lines that could not be read");
    // Nothing to verify in a case without traces.
    expect(kinds({ ...base, traces: [], findings: [] }, [], null)).toEqual(["no_traces"]);
  });

  it("points out findings a reader cannot check", () => {
    const file: CaseFile = {
      ...base,
      findings: [
        finding("f1", { records: [] }),
        finding("f2", { records: [{ kind: "trace", trace: "t9" }, { kind: "lead", trace: "t1", lead: 999 }, { kind: "address", chain: "bitcoin", address: "bc1qexample" }] }),
        finding("f3", { observation: " ", assessment: "" }),
        finding("f4", { questions: "Which exchange account?" }),
      ],
    };
    const checks = caseChecks(file, both, verified());
    expect(checks.map((c) => [c.kind, c.subject])).toEqual([
      ["finding_no_records", { kind: "finding", finding: "f1" }],
      ["finding_gone", { kind: "finding", finding: "f2" }],
      ["finding_empty", { kind: "finding", finding: "f3" }],
      ["finding_questions", { kind: "finding", finding: "f4" }],
    ]);
    // Addresses and transactions are on the chain, never gone: two of f2's three records are.
    expect(checks[1]!.text).toContain("2 records no longer in the case (Saved trace t9; Lead 1000 of “Trace t1” (t1))");
    expect(checks[3]!.level).toBe("note");
    expect(checkLine(checks[0]!)).toBe("Finding f1 “Finding f1” has no records linked to it, so a reader cannot check what it rests on. The report says so under it.");
  });

  it("points out a note on something no saved trace shows, only when it can tell", () => {
    const lead = toTrace(btc).leads[0]!.address!;
    const file: CaseFile = {
      ...base,
      annotations: [
        { chain: "bitcoin", target: "address", item: lead, note: "seen", updated_at: 0 },
        { chain: "bitcoin", target: "address", item: "bc1qnotinanytrace", note: "elsewhere", updated_at: 0 },
        { chain: "ethereum", target: "transaction", item: "0xnotinanytrace", note: "elsewhere", updated_at: 0 },
        { chain: "tron", target: "address", item: "TNotInTheCase", note: "no trace on Tron", updated_at: 0 },
      ],
    };
    const all = caseChecks(file, both, verified());
    expect(all.map((c) => c.kind)).toEqual(["note_unlinked", "note_unlinked", "note_unlinked"]);
    expect(all.map((c) => c.about).join(" ")).not.toContain(lead.slice(0, 8));
    // With the Ethereum trace unreadable, nothing is said of the Ethereum note.
    const some = caseChecks(file, [both[0]!], verified());
    expect(some.filter((c) => c.kind === "note_unlinked").map((c) => c.about)).toEqual([
      expect.stringContaining("Bitcoin"),
      expect.stringContaining("Tron"),
    ]);
  });

  it("points out a trace without a record of what it was made with", () => {
    const old = { ...btc, data: undefined } as unknown as TraceView;
    expect(kinds(base, [saved(base, "t1", old), both[1]!])).toEqual(["trace_no_record"]);
  });

  it("puts what cannot be relied on first, and groups by how much it matters", () => {
    const file: CaseFile = { ...base, traces: [entry("t1", btc, true), entry("t2", eth)], findings: [finding("f1", { questions: "?" , records: [] })] };
    const checks = caseChecks(file, [both[0]!], verified({ t1: null }));
    const levels = checks.map((c) => LEVEL_ORDER.indexOf(c.level));
    expect(levels).toEqual([...levels].sort((a, b) => a - b));
    expect(checks[0]!.kind).toBe("trace_unreadable");
    expect(byLevel(checks).map((g) => [g.level, g.checks.length])).toEqual([
      ["stop", 1],
      ["attention", 3],
      ["note", 1],
    ]);
    expect(byLevel([])).toEqual([]);
  });

  it("says what it looks at, so a clean result claims no more", () => {
    for (const want of ["can be read", "is complete", "check of its facts", "records that are still in the case", "It does not check the findings themselves"])
      expect(CHECKED).toContain(want);
  });
});
