// The PDF report's content (ADR-0014): one trace, or a whole case, as a list of blocks that
// `pdf.ts` lays out on pages. Kept apart from the layout so what the report says can be
// checked in tests.
//
// What it says comes from the same model and wording as the screen and the CSV (`model.ts`,
// `meaning.ts`, `export.ts`): every lead states the basis of its identification (on-chain
// fact, inferred, label) and of its amount (on-chain or an allocation), never more. The
// investigator's own notes are set apart and marked as theirs.
//
// A case report (ADR-0036 stage 5) can leave parts out by the investigator's choice
// (`REPORT_SECTIONS`). It then says which, and warnings are in no part: a trace's partial
// notice, its verification and its accounting are printed whatever is picked. The same blocks
// are laid out as a PDF (`pdf.ts`) or written as an HTML file (`html.ts`).

import { FACT_CHECKS, NOT_A_PROMISE, factCheckLine, itemsForRules, rateText } from "./accuracy";
import { bridgeExitText, cap } from "./bridge";
import type { Annotation, CaseFile, CaseTraceView, Verification } from "../api/types";
import { CHAIN_NAMES } from "./assets";
import { type CaseCheck, type CaseVerifications, CHECKED, LEVEL_NAMES, type VerificationRecord, byLevel, checkLine, verificationText } from "./caseChecks";
import { amountBasis, exactAmount, partialNotes, settingsText } from "./export";
import { formatInt, formatShare, formatUnits, formatUtc } from "./format";
import type { AnyTrace } from "./graph";
import { CONFIDENCE_MEANING, CONFIDENCE_NAMES, categoryName, describeClaim, leadKindName } from "./meaning";
import { type MLead, type Trace, RULE_HELP, RULE_NAMES, assetKey, certainPart, isAllocated, itemsOf, toTrace } from "./model";
import { CONFIDENCE_NAMES as FINDING_CONFIDENCE, recordLine } from "./memory";
import { type Rule, claimRule, edgeReasons, leadReasons, ruleById, rulesVersionNote, sectionText } from "./rules";
import { SEVERITY_NAMES, VERIFICATION_GUIDE, tallies, verdict, whenAndWhere } from "./verification";

export type TextStyle = "normal" | "bold" | "small" | "warn";

export type Block =
  | { kind: "title"; text: string }
  | { kind: "heading"; level: 1 | 2 | 3; text: string }
  | { kind: "text"; text: string; style?: TextStyle }
  | { kind: "fields"; rows: { label: string; value: string; mono?: boolean }[] }
  | { kind: "list"; items: string[]; mono?: boolean }
  | {
      kind: "table";
      columns: { title: string; width: number; mono?: boolean; right?: boolean }[];
      rows: string[][];
    }
  /** The investigator's own words: boxed, and labelled as theirs. */
  | { kind: "note"; title: string; text: string }
  | { kind: "pagebreak" };

export interface ReportDoc {
  /** The document title (also the PDF's title). */
  title: string;
  /** One line under every page: what this is and that leads are not proof. */
  footer: string;
  generatedAt: Date;
  appVersion: string | null;
  blocks: Block[];
}

/** A part of a case report that the investigator can leave out. */
export type ReportSection = "limits" | "notes" | "findings" | "leads" | "lead_details" | "labels" | "item_notes" | "method" | "accuracy" | "packs";

/** The parts, in the order the report has them, with what each holds. */
export const REPORT_SECTIONS: { id: ReportSection; name: string; what: string }[] = [
  {
    id: "limits",
    name: "Limits of this report",
    what: "What the check before the report pointed out: incomplete traces, facts not verified or wrong, findings without records",
  },
  { id: "notes", name: "Case notes", what: "Your notes on the case" },
  { id: "findings", name: "Findings", what: "Your findings, each with the records it rests on" },
  { id: "leads", name: "Leads of each trace", what: "The table of every lead: amount, share, confidence and basis" },
  {
    id: "lead_details",
    name: "Lead details and paths",
    what: "Each lead in full: how it is known, its evidence and the transactions on its path (the longest part)",
  },
  { id: "labels", name: "Labels seen on the way", what: "The labelled addresses each trace met, with the source of each label" },
  { id: "item_notes", name: "Notes on traces, addresses and transactions", what: "Your notes on each saved trace and on addresses and transactions" },
  {
    id: "method",
    name: "Method",
    what: "The rules behind the verdicts in the report: how each decides and what it does not establish",
  },
  {
    id: "accuracy",
    name: "How accurate the method is",
    what: "How the facts are checked, and how the rules this report used did where they were tested (counts from ChainTrail's own measurements)",
  },
  { id: "packs", name: "Label packs used", what: "Every label pack a trace was made with, by file and digest (runs to pages)" },
];

export const ALL_SECTIONS: ReadonlySet<ReportSection> = new Set(REPORT_SECTIONS.map((s) => s.id));

/** What no choice leaves out. */
export const ALWAYS_IN_REPORT =
  "Always in the report: the case's details, how to read the report, which parts were left out, the list of saved traces, and for each trace its warnings, what was traced, the record of what it was made with, the verification of its facts and the accounting.";

/** The label on every note in the investigator's own words. */
export const INVESTIGATOR_NOTE = "Investigator's note: the investigator's own words, not from the blockchain or a label source";

/** Shown at the start of every report. */
export const READING_GUIDE = [
  "Leads are leads, not proof. Each lead states how it is known: an on-chain fact (read from the blockchain), inferred (by a named heuristic, with its confidence and evidence) or a label (from a named third-party source). An inference or a label is never presented as a fact.",
  "Each amount states its basis too: on-chain where the traced funds were never mixed with other funds, otherwise an allocation under the trace's rule (a share, not an on-chain fact).",
  "Notes marked as the investigator's own are their words; they are not data and never changed the trace.",
];

const DIRECTION_TEXT = {
  forward: "Forward: where did the funds go?",
  backward: "Backward: where did the funds come from?",
} as const;

function byEquivDesc(a: MLead, b: MLead): number {
  return b.equiv > a.equiv ? 1 : b.equiv < a.equiv ? -1 : 0;
}

/** The case's notes on addresses and transactions that this trace shows. */
export function notesFor(t: Trace, annotations: Annotation[]): Annotation[] {
  const items = itemsOf(t);
  return annotations.filter((a) => a.chain === t.chain && items.has(a.item));
}

function noteTitle(a: Annotation): string {
  return `${INVESTIGATOR_NOTE}. On ${a.target === "address" ? "address" : "transaction"} ${a.item} (written ${formatUtc(a.updated_at)})`;
}

export interface TraceContext {
  /** Heading of the trace's section (default: direction and seed). */
  heading?: string;
  /** The case it is saved in, and the investigator's notes on the case. */
  caseTitle?: string;
  caseNotes?: string;
  /** When it was saved into the case, and the investigator's note on it. */
  savedAt?: number;
  traceNote?: string;
  /** The case's notes on addresses and transactions (those this trace shows are included). */
  annotations?: Annotation[];
  /** In a whole-case report the case's notes come once, at the start and the end. */
  inCase?: boolean;
  /** The result of "Verify facts" on this trace, if it was run (ADR-0016). */
  verification?: Verification;
  /** A saved trace whose check was not run just now (`verification`): its latest check as the
   * case's activity log records it (null: none recorded; "unknown": the log could not be read). */
  recorded?: VerificationRecord | null | "unknown";
  /** Lines of that log that could not be read: a check recorded there would be missing. */
  logDamaged?: number;
  /** The parts to print (a case report's choice); absent: all of them. */
  sections?: ReadonlySet<ReportSection>;
}

/** One trace: what was traced, what it was made with, the accounting, every lead and its
 * path, and the investigator's notes. */
export function traceBlocks(view: AnyTrace, ctx: TraceContext = {}): Block[] {
  const t = toTrace(view);
  const account = t.chain !== "bitcoin";
  const out: Block[] = [];
  const has = (part: ReportSection) => !ctx.sections || ctx.sections.has(part);
  const amount = (a: bigint, asset = t.seedAsset) => exactAmount(t, a, asset);
  out.push({
    kind: "heading",
    level: 1,
    text: ctx.heading ?? `${t.direction === "forward" ? "Forward" : "Backward"} trace${account ? ` on ${CHAIN_NAMES[t.chain]}` : ""} from ${t.seed}`,
  });
  for (const n of partialNotes(t)) out.push({ kind: "text", text: n, style: "warn" });

  // What was traced.
  out.push({ kind: "heading", level: 2, text: "What was traced" });
  out.push({
    kind: "fields",
    rows: [
      ...(ctx.caseTitle && !ctx.inCase ? [{ label: "Case", value: ctx.caseTitle }] : []),
      { label: "Direction", value: DIRECTION_TEXT[t.direction] },
      { label: "Chain", value: CHAIN_NAMES[t.chain] },
      { label: "Start", value: t.seed, mono: true },
      {
        label: "Traced amount",
        value: `${amount(t.seedAmount)}${t.seedAsset.contract ? ` (token contract ${t.seedAsset.contract})` : ""}`,
      },
      {
        label: "Allocation",
        value: account
          ? `${RULE_NAMES[t.rule]}: ${RULE_HELP[t.rule]}`
          : "pro-rata: where traced funds were mixed with other funds, each output carries the traced share of the inputs",
      },
      { label: "Settings", value: settingsText(t) },
    ],
  });

  // The record: what it was made with.
  out.push({ kind: "heading", level: 2, text: "Record: what this trace was made with" });
  const d = t.source.view.data;
  const at = t.source.view.generated_at;
  if (!d) {
    out.push({
      kind: "text",
      text: `Traced ${at ? formatUtc(at) : "at a time that was not recorded"}, by a version of ChainTrail that did not yet record the data source, the chain height or the label data used.`,
    });
  } else {
    out.push({
      kind: "fields",
      rows: [
        { label: "Traced", value: at ? formatUtc(at) : "not recorded" },
        ...(ctx.savedAt ? [{ label: "Saved into the case", value: formatUtc(ctx.savedAt) }] : []),
        { label: "ChainTrail", value: `version ${d.app_version}` },
        { label: "Data source", value: `${d.source}${d.cached ? " (through the local cache)" : ""}` },
        {
          label: "Chain tip",
          value:
            d.tip_height !== null
              ? `block ${formatInt(d.tip_height)} when the trace finished: nothing it read is in a later block${d.cached ? " (spend status served from the local cache can be up to its lifetime older)" : ""}`
              : "not known when the trace finished",
        },
        ...(d.as_of_height !== null && d.as_of_height !== undefined
          ? [
              {
                label: "As of",
                value: `block ${formatInt(d.as_of_height)}: transactions in later blocks were ignored; address activity counts, contract checks and labels were those current when the trace ran`,
              },
            ]
          : []),
        {
          label: "Label data",
          value: `${formatInt(d.labels.packs.length)} packs, ${formatInt(d.labels.labelled_addresses)} labelled addresses${d.labels.packs.length > 0 && has("packs") ? ` (each pack is listed at the end${ctx.inCase ? " of this trace" : ""})` : ""}`,
        },
        { label: "Label data SHA3-256", value: d.labels.digest, mono: true },
      ],
    });
  }

  // Verification of the facts: its verdict as on screen, or that it was not run.
  out.push({ kind: "heading", level: 2, text: "Verification of the facts" });
  const v = ctx.verification;
  if (!v && ctx.recorded !== undefined) {
    // A saved trace: what the case's activity log records of its latest check.
    if (ctx.recorded === "unknown")
      out.push({
        kind: "text",
        style: "warn",
        text: "Not known: the case's activity log, where a check of this trace's facts is recorded, could not be read when this report was made.",
      });
    else {
      out.push({ kind: "text", text: verificationText(ctx.recorded), ...(ctx.recorded?.outcome === "passed" ? {} : { style: "warn" as const }) });
      // A damaged log can have lost a check, or a later one than the check named here.
      if (ctx.logDamaged)
        out.push({
          kind: "text",
          style: "warn",
          text: `The activity log has ${formatInt(ctx.logDamaged)} line${ctx.logDamaged === 1 ? "" : "s"} that could not be read: a check of this trace's facts recorded there${ctx.recorded ? ", later than the one above," : ""} would be missing here.`,
        });
      if (ctx.recorded)
        out.push({
          kind: "text",
          style: "small",
          text: 'From the case\'s activity log, which keeps the outcome of each check, not every fact checked ("Verify facts" on the saved trace in ChainTrail shows those). The check covers the on-chain facts the trace read, not its inferences or labels.',
        });
    }
  } else if (!v) {
    out.push({
      kind: "text",
      text: "Not verified: the facts this trace read were not checked against independent sources before this report was made (\"Verify facts\" in ChainTrail does this).",
    });
  } else {
    const d = verdict(v);
    out.push({ kind: "text", text: `${d.title}. ${d.text}`, ...(d.kind === "passed" ? {} : { style: "warn" as const }) });
    out.push({ kind: "fields", rows: tallies(v).map((x) => ({ label: x.label, value: x.text })) });
    if (v.gaps.length > 0) out.push({ kind: "text", text: "Not checked yet:" }, { kind: "list", items: v.gaps });
    if (v.findings.length > 0)
      out.push({
        kind: "table",
        columns: [
          { title: "Finding", width: 0.14 },
          { title: "About", width: 0.3, mono: true },
          { title: "Detail", width: 0.56 },
        ],
        rows: v.findings.map((f) => [SEVERITY_NAMES[f.severity], f.subject, f.detail]),
      });
    out.push({ kind: "text", style: "small", text: `${whenAndWhere(v)} ${VERIFICATION_GUIDE}` });
  }

  // Accounting: leads + fees + small branches = the traced amount.
  out.push({ kind: "heading", level: 2, text: "Accounting" });
  const leadsTotal = t.leads.reduce((a, l) => a + l.equiv, 0n);
  const total = leadsTotal + t.fees + t.belowThreshold - t.overAllocated;
  out.push({
    kind: "fields",
    rows: [
      { label: `Leads (${formatInt(t.leads.length)})`, value: `${amount(leadsTotal)} (${formatShare(leadsTotal, t.seedAmount)})` },
      { label: "Fees", value: t.chain === "bitcoin" && t.fees > 0n ? `${amount(t.fees)} (transaction fees, and the few satoshis rounding leaves)` : amount(t.fees) },
      { label: "Small branches", value: `${amount(t.belowThreshold)} in branches under ${amount(t.minAmount)}, not followed` },
      ...(t.overAllocated > 0n
        ? [{ label: "Counted twice", value: `-${amount(t.overAllocated)} (replay corrections: a branch already followed got slightly less on a later replay)` }]
        : []),
      {
        label: "Total",
        value:
          total === t.seedAmount
            ? `${amount(total)}, the traced amount`
            : t.rule === "poison"
              ? `${amount(total)}: more than the traced amount ${amount(t.seedAmount)}, as the Poison rule counts every payment made while traced funds are held (upper bounds)`
              : `${amount(total)} (the traced amount is ${amount(t.seedAmount)})`,
      },
    ],
  });

  // Every lead, largest first.
  const leads = [...t.leads].sort(byEquivDesc);
  const amountText = (l: MLead) =>
    account && assetKey(l.asset) !== assetKey(t.seedAsset)
      ? `${amount(l.amount, l.asset)} (= ${amount(l.equiv)} of the traced amount)`
      : amount(l.amount, l.asset);
  if (has("leads")) {
    out.push({ kind: "heading", level: 2, text: `Leads (${formatInt(leads.length)}, largest first)` });
    if (leads.length === 0) out.push({ kind: "text", text: "No leads." });
    else
      out.push({
        kind: "table",
        columns: [
          { title: "#", width: 0.05, right: true },
          { title: "Lead", width: 0.33 },
          { title: "Amount", width: 0.22 },
          { title: "Share", width: 0.09, right: true },
          { title: "Confidence", width: 0.11 },
          { title: "Basis", width: 0.2 },
        ],
        rows: leads.map((l, i) => [
          String(i + 1),
          `${l.title}\n${leadKindName(l.kind, t.chain)}${l.category ? `, ${categoryName(l.category)}` : ""}${l.address ? `\n${l.address}` : ""}`,
          amountText(l),
          formatShare(l.equiv, t.seedAmount),
          CONFIDENCE_NAMES[l.confidence],
          `${describeClaim(l.claim).kind}; amount ${isAllocated(t, l) ? "allocated" : "on-chain"}`,
        ]),
      });
  }
  if (has("lead_details") && leads.length > 0) {
    out.push({ kind: "heading", level: 2, text: "Lead details and paths" });
    const notes = has("item_notes") ? (ctx.annotations ?? []) : [];
    leads.forEach((l, i) => {
      out.push({ kind: "heading", level: 3, text: `${i + 1}. ${l.title}` });
      const c = describeClaim(l.claim);
      const part = account ? certainPart(l) : null;
      out.push({
        kind: "fields",
        rows: [
          { label: "Kind", value: `${leadKindName(l.kind, t.chain)}${l.category ? `, ${categoryName(l.category)}` : ""}` },
          ...(l.address ? [{ label: "Address", value: l.address, mono: true }] : []),
          { label: "Amount", value: amountText(l) },
          { label: "Share", value: `${formatShare(l.equiv, t.seedAmount)} of the traced amount` },
          { label: "Amount basis", value: amountBasis(t, l) },
          ...(part !== null && isAllocated(t, l)
            ? [{ label: "At least", value: `${amount(part, l.asset)} of it whatever the allocation rule` }]
            : []),
          { label: "Confidence", value: `${CONFIDENCE_NAMES[l.confidence]}: ${CONFIDENCE_MEANING[l.confidence]}` },
          { label: "How it is known", value: `${c.kind}. ${c.headline}` },
          ...(c.evidence.length > 0 ? [{ label: "Evidence", value: c.evidence.map((e) => `- ${e}`).join("\n") }] : []),
          ...(c.url ? [{ label: "Source", value: `${c.url}${c.asOf ? ` (as of ${c.asOf})` : ""}` }] : []),
          ...(l.first_time !== null ? [{ label: "First seen", value: formatUtc(l.first_time) }] : []),
          { label: "Hops", value: String(l.hops) },
          ...(l.txid ? [{ label: "Transaction", value: l.vout !== null && l.vout !== undefined ? `${l.txid}:${l.vout}` : l.txid, mono: true }] : []),
          ...(l.mixed_in ? [{ label: "Mixed in", value: l.mixed_in, mono: true }] : []),
          ...(l.bridgeExits ?? []).map((e) => {
            const x = bridgeExitText(e);
            return { label: x.kind, value: [cap(x.headline), ...x.details.map((d) => `- ${d}`)].join("\n") };
          }),
          {
            label: "Path",
            value: l.path.length > 0 ? l.path.map((x, k) => `${k + 1}. ${x}`).join("\n") : "(the start itself)",
            mono: true,
          },
        ],
      });
      for (const a of notes.filter((a) => a.chain === t.chain && a.target === "address" && a.item === l.address))
        out.push({ kind: "note", title: noteTitle(a), text: a.note });
    });
  }

  // Labels the trace met on the way.
  if (has("labels") && t.labelsSeen.length > 0) {
    out.push({ kind: "heading", level: 2, text: "Labels seen on the way" });
    out.push({
      kind: "text",
      style: "small",
      text: "Statements by third-party sources about who an address belongs to. A label is a lead, not proof of ownership.",
    });
    out.push({
      kind: "table",
      columns: [
        { title: "Entity", width: 0.24 },
        { title: "Category", width: 0.14 },
        { title: "Address", width: 0.37, mono: true },
        { title: "Basis", width: 0.25 },
      ],
      rows: t.labelsSeen.map((s) => [
        s.entity || "(not named)",
        categoryName(s.category),
        s.address,
        s.claim.kind === "attribution"
          ? `Label from ${s.claim.source}, ${CONFIDENCE_NAMES[s.claim.confidence].toLowerCase()} confidence${s.claim.as_of ? `, as of ${s.claim.as_of}` : ""}`
          : `${describeClaim(s.claim).kind}`,
      ]),
    });
  }

  // The investigator's notes.
  const traceNotes: Block[] = [];
  if (ctx.caseNotes?.trim() && !ctx.inCase) traceNotes.push({ kind: "note", title: `${INVESTIGATOR_NOTE}. On the case`, text: ctx.caseNotes });
  if (has("item_notes")) {
    if (ctx.traceNote?.trim()) traceNotes.push({ kind: "note", title: `${INVESTIGATOR_NOTE}. On this trace`, text: ctx.traceNote });
    for (const a of notesFor(t, ctx.annotations ?? [])) traceNotes.push({ kind: "note", title: noteTitle(a), text: a.note });
  }
  if (traceNotes.length > 0) {
    out.push({ kind: "heading", level: 2, text: "Notes" });
    out.push(...traceNotes);
  }

  // Every label pack, last: the record above has their combined digest, and the findings
  // come first (a full pack list runs to pages).
  if (has("packs") && d && d.labels.packs.length > 0) {
    out.push({ kind: "heading", level: 2, text: "Label packs used" });
    out.push({
      kind: "text",
      style: "small",
      text: "Each pack's SHA3-256 is of its file (check it with: openssl dgst -sha3-256 <file>; built-in packs are in data/labels of the ChainTrail source). The label data digest in the record is over every pack's id and digest.",
    });
    out.push({
      kind: "table",
      columns: [
        { title: "Pack", width: 0.3 },
        { title: "Labels", width: 0.09, right: true },
        { title: "As of", width: 0.12 },
        { title: "File", width: 0.17 },
        { title: "SHA3-256", width: 0.32, mono: true },
      ],
      rows: d.labels.packs.map((p) => [
        `${p.title} (${p.id}; ${p.origin})`,
        formatInt(p.labels),
        p.as_of ?? "",
        p.file ?? "",
        p.digest,
      ]),
    });
  }
  return out;
}

function withBreak(blocks: Block[]): Block[] {
  return blocks.length > 0 ? [{ kind: "pagebreak" }, ...blocks] : [];
}

function footerText(title: string, generatedAt: Date): string {
  return `ChainTrail · ${title} · made ${formatUtc(generatedAt.getTime() / 1000)} · Leads are leads, not proof: inferences and labels are marked as such`;
}

/** A report on one trace (live, or saved in a case with its notes). */
export function traceReport(view: AnyTrace, ctx: TraceContext = {}, generatedAt = new Date()): ReportDoc {
  const t = toTrace(view);
  const title = "Trace report";
  return {
    title,
    footer: footerText(title, generatedAt),
    generatedAt,
    appVersion: t.source.view.data?.app_version ?? null,
    blocks: [
      { kind: "title", text: `ChainTrail trace report` },
      { kind: "text", style: "small", text: `Made ${formatUtc(generatedAt.getTime() / 1000)}.` },
      ...READING_GUIDE.map((text): Block => ({ kind: "text", text, style: "small" })),
      ...traceBlocks(t, ctx),
      ...withBreak(accuracyBlocks([{ id: "1", view }])),
    ],
  };
}

/** Said before the findings of a case report. */
export const FINDINGS_GUIDE =
  "Findings are the investigator's: the observation is their summary of the records listed under it (which a reader can check), the assessment is their conclusion, and the confidence is theirs. ChainTrail did not write, score or check them.";

/** The case's findings (ADR-0036): observation and records apart from the assessment, all
 * marked as the investigator's. Records no longer in the case are listed as such. */
export function findingBlocks(file: CaseFile): Block[] {
  const findings = file.findings ?? [];
  if (findings.length === 0) return [];
  const out: Block[] = [
    { kind: "heading", level: 2, text: "Findings" },
    { kind: "text", style: "small", text: FINDINGS_GUIDE },
  ];
  for (const f of findings) {
    out.push(
      { kind: "heading", level: 3, text: `Finding ${f.id}: ${f.title}` },
      {
        kind: "fields",
        rows: [
          {
            label: "Investigator's confidence",
            value: f.confidence ? `${FINDING_CONFIDENCE[f.confidence]} (stated by the investigator, not computed)` : "Not stated",
          },
          { label: "Last changed", value: formatUtc(f.updated_at) },
        ],
      },
    );
    if (f.observation.trim())
      out.push({ kind: "note", title: "Observation: the investigator's summary of the records below", text: f.observation });
    out.push({ kind: "text", style: "bold", text: "Records it rests on" });
    out.push(
      f.records.length === 0
        ? { kind: "text", style: "warn", text: "No records are linked to this finding." }
        : {
            kind: "list",
            items: f.records.map((r) => `${recordLine(file, r)}${recordId(r)}`),
          },
    );
    if (f.assessment.trim())
      out.push({ kind: "note", title: "Assessment: the investigator's conclusion, not a fact established by ChainTrail", text: f.assessment });
    if (f.limitations.trim()) out.push({ kind: "note", title: "Limitations, as the investigator states them", text: f.limitations });
    if (f.questions.trim()) out.push({ kind: "note", title: "Open questions, as the investigator lists them", text: f.questions });
  }
  return out;
}

/** The full id of an address or transaction record (the list text shortens it). */
function recordId(r: CaseFile["findings"][number]["records"][number]): string {
  if (r.kind === "address") return `\n${r.address}`;
  if (r.kind === "transaction") return `\n${r.txid}`;
  return "";
}

/** What the check before the report pointed out (`caseChecks`), for its readers. */
export function limitBlocks(checks: CaseCheck[]): Block[] {
  const out: Block[] = [
    { kind: "heading", level: 2, text: "Limits of this report" },
    {
      kind: "text",
      style: "small",
      text: "What ChainTrail's check of the case pointed out when this report was made. It lists; it changed nothing and left nothing out.",
    },
  ];
  if (checks.length === 0) out.push({ kind: "text", text: "The check pointed nothing out." });
  for (const g of byLevel(checks)) {
    out.push({ kind: "text", style: g.level === "note" ? "bold" : "warn", text: `${LEVEL_NAMES[g.level]} (${formatInt(g.checks.length)})` });
    out.push({ kind: "list", items: g.checks.map(checkLine) });
  }
  out.push({ kind: "text", style: "small", text: CHECKED });
  return out;
}

/** The rules that decided something in these traces, each with the saved traces it is used in. */
export function rulesUsed(traces: { id: string; view: AnyTrace }[]): { rule: Rule; traces: string[] }[] {
  const used = new Map<string, { rule: Rule; traces: string[] }>();
  const add = (rule: Rule | undefined, id: string) => {
    if (!rule) return;
    const u = used.get(rule.id) ?? { rule, traces: [] };
    if (!u.traces.includes(id)) u.traces.push(id);
    used.set(rule.id, u);
  };
  for (const { id, view } of traces) {
    const t = toTrace(view);
    // Every trace reads the chain, whatever its leads go on to say.
    add(ruleById("fact"), id);
    for (const l of t.leads) for (const r of leadReasons(t, l)) add(r.rule, id);
    // A cross-chain link is no transfer of the trace: the lead at its bridge says how its amount is known.
    for (const e of t.graph.edges) if (!e.cross) for (const r of edgeReasons(t, e)) add(r.rule, id);
    for (const s of t.labelsSeen) add(claimRule(s.claim), id);
  }
  return [...used.values()];
}

/** The method behind the report's verdicts: the engine's own rules (the list behind "Why am
 * I seeing this?"), only those these traces used. `appVersion`: the ChainTrail that makes the
 * report, whose rules these are (null: not known). A trace made by another version is named,
 * because it keeps that version's verdicts and a threshold can have changed since. */
export function methodBlocks(traces: { id: string; view: AnyTrace }[], appVersion: string | null = null): Block[] {
  const used = rulesUsed(traces);
  if (used.length === 0) return [];
  const out: Block[] = [
    { kind: "heading", level: 1, text: "Method: the rules behind this report's verdicts" },
    {
      kind: "text",
      style: "small",
      text: `Each rule below decided something in a trace of this report. They are the trace engine's own list, with the thresholds its code holds, printed as ${appVersion ? `ChainTrail ${appVersion}` : "the version of ChainTrail"} that made this report applies them; the full method is in docs/TRACING.md of the ChainTrail source, at the section named. A rule says how a verdict was reached and what it does not establish: it adds no evidence to what a lead lists.`,
    },
  ];
  const versionOf = (view: AnyTrace) => toTrace(view).source.view.data?.app_version ?? null;
  const others = traces.filter((x) => rulesVersionNote(versionOf(x.view), appVersion) !== null);
  if (others.length > 0)
    out.push({
      kind: "text",
      style: "bold",
      text: `${appVersion ? "Not made by that version" : "This report's own version could not be read, so it cannot be compared with the traces'"}: ${others
        .map((x) => `Trace ${x.id} (${versionOf(x.view) ? `ChainTrail ${versionOf(x.view)}` : "version not recorded"})`)
        .join("; ")}. A saved trace keeps the verdicts of the version that made it, so a threshold below can have been different when ${others.length === 1 ? "that trace was" : "those traces were"} made.`,
    });
  for (const { rule, traces: ids } of used) {
    out.push({ kind: "heading", level: 3, text: rule.name });
    out.push({
      kind: "fields",
      rows: [
        { label: "What it is", value: rule.detects },
        { label: "How it decides", value: rule.thresholds.map((x) => `- ${x}`).join("\n") },
        { label: "What it does not establish", value: rule.limits },
        { label: "Method", value: sectionText(rule) },
        { label: "Used in", value: ids.map((id) => `Trace ${id}`).join(", ") },
      ],
    });
  }
  return out;
}

/** How accurate the method is (ADR-0040): how ChainTrail's facts are checked, and for each rule
 * these traces used, how it did where it was tested, or that it was not measured. Every count
 * comes from the generated measurement files (lib/accuracy.ts); nothing is said about this
 * report's own leads beyond what each lead states. */
export function accuracyBlocks(traces: { id: string; view: AnyTrace }[]): Block[] {
  const used = rulesUsed(traces).map((u) => u.rule);
  if (used.length === 0) return [];
  const items = itemsForRules(used.map((r) => r.id));
  const measured = new Set(items.flatMap((x) => x.plain.rules));
  // Facts are checked, not measured; every other rule used either has a test below or is named as untested.
  const untested = used.filter((r) => r.id !== "fact" && !measured.has(r.id));
  const total = FACT_CHECKS.reduce((a, x) => a + x.traces, 0);
  const out: Block[] = [
    { kind: "heading", level: 1, text: "How accurate the method is" },
    { kind: "heading", level: 2, text: "How the facts are checked" },
    {
      kind: "text",
      text: `On-chain facts are read from the blockchain. ChainTrail checks how it reads them: ${total} recorded traces were checked fact by fact against independent sources by a checker with its own request and reading code, and every release is checked again live and does not ship with a wrong fact. Whether the facts of each trace in this report were checked is stated under that trace.`,
    },
    { kind: "list", items: FACT_CHECKS.map(factCheckLine) },
    { kind: "heading", level: 2, text: "How the inferences did where they were tested" },
    { kind: "text", style: "small", text: NOT_A_PROMISE },
  ];
  if (items.length === 0) out.push({ kind: "text", text: "None of the rules this report used has a measured result yet." });
  for (const x of items) {
    out.push({ kind: "heading", level: 3, text: x.plain.ask });
    out.push({
      kind: "fields",
      rows: [
        { label: "Tested on", value: x.plain.cases },
        { label: "Result", value: x.outcome },
        { label: "If it gets this wrong", value: x.plain.ifWrong },
        { label: "What the test does not show", value: x.plain.caveat },
        { label: "Percentage", value: rateText(x.row) },
      ],
    });
  }
  if (untested.length > 0)
    out.push({
      kind: "text",
      text: `Not measured: ${untested.map((r) => r.name).join(", ")}. No result is known for ${untested.length === 1 ? "this rule" : "these rules"} beyond what the Method part says ${untested.length === 1 ? "it does" : "they do"} not establish.`,
    });
  out.push({
    kind: "text",
    style: "small",
    text: 'Every measurement, with its cases and sources, is in docs/TRACING.md of the ChainTrail source ("Measured error rates") and on the app\'s Accuracy page.',
  });
  return out;
}

export interface CaseReportOptions {
  /** The parts to print; absent: all of them. */
  sections?: ReadonlySet<ReportSection>;
  /** What the check before the report pointed out (the "Limits" part); absent: it was not run. */
  checks?: CaseCheck[];
  /** The checks of the saved traces' facts, as the activity log records them (null or absent:
   * the log could not be read, and each trace says so). */
  verifications?: CaseVerifications | null;
  /** The ChainTrail that makes the report (its rules are the Method part's); null: not known. */
  appVersion?: string | null;
}

/** A report on a whole case: its notes, the investigator's findings, every saved trace as it
 * was found, and the notes on addresses and transactions. */
export function caseReport(file: CaseFile, traces: CaseTraceView[], generatedAt = new Date(), options: CaseReportOptions = {}): ReportDoc {
  const title = `Case report: ${file.title}`;
  const has = (part: ReportSection) => !options.sections || options.sections.has(part);
  const left = REPORT_SECTIONS.filter((x) => !has(x.id));
  const blocks: Block[] = [
    { kind: "title", text: title },
    {
      kind: "fields",
      rows: [
        { label: "Case", value: file.id, mono: true },
        { label: "Started", value: formatUtc(file.created_at) },
        { label: "Last changed", value: formatUtc(file.updated_at) },
        { label: "Report made", value: formatUtc(generatedAt.getTime() / 1000) },
        { label: "Saved traces", value: formatInt(file.traces.length) },
        { label: "Notes on addresses and transactions", value: formatInt(file.annotations.length) },
        { label: "Findings", value: formatInt(file.findings?.length ?? 0) },
      ],
    },
    ...READING_GUIDE.map((text): Block => ({ kind: "text", text, style: "small" })),
    {
      kind: "text",
      style: "small",
      text: "Every trace is shown as it was found when it was saved, with what it was made with (data source, chain tip, label data). Funds may have moved and labels may have changed since.",
    },
  ];
  // What was left out is said first: a reader must not take a shorter report for the whole.
  if (left.length > 0)
    blocks.push({
      kind: "text",
      style: "bold",
      text: `Left out of this report by the investigator's choice: ${left.map((x) => x.name).join("; ")}. ${ALWAYS_IN_REPORT}`,
    });
  if (has("limits") && options.checks) blocks.push(...limitBlocks(options.checks));
  if (has("notes") && file.notes.trim())
    blocks.push({ kind: "heading", level: 2, text: "Case notes" }, { kind: "note", title: `${INVESTIGATOR_NOTE}. On the case`, text: file.notes });
  if (has("findings")) blocks.push(...findingBlocks(file));
  blocks.push({ kind: "heading", level: 2, text: "Saved traces" });
  if (file.traces.length === 0) blocks.push({ kind: "text", text: "This case has no saved traces." });
  else
    blocks.push({
      kind: "table",
      columns: [
        { title: "Trace", width: 0.07 },
        { title: "Title", width: 0.3 },
        { title: "Traced", width: 0.17 },
        { title: "Amount", width: 0.2 },
        { title: "Leads", width: 0.08, right: true },
        { title: "Chain tip", width: 0.18 },
      ],
      rows: file.traces.map((e) => [
        e.id,
        `${e.title}${e.partial ? "\n(partial results)" : ""}`,
        `${e.direction}, ${CHAIN_NAMES[e.chain]}\n${formatUtc(e.generated_at)}`,
        `${formatUnits(e.seed_amount, e.decimals, e.chain === "bitcoin" ? 8 : 2)} ${e.symbol}`,
        formatInt(e.leads),
        e.tip_height !== null ? `block ${formatInt(e.tip_height)}` : "not recorded",
      ]),
    });
  for (const e of file.traces) {
    const saved = traces.find((x) => x.entry.id === e.id);
    blocks.push({ kind: "pagebreak" });
    if (!saved) {
      blocks.push(
        { kind: "heading", level: 1, text: `Trace ${e.id}: ${e.title}` },
        { kind: "text", style: "warn", text: "This saved trace could not be read, so it is not in this report." },
      );
      continue;
    }
    blocks.push(
      ...traceBlocks(saved.view, {
        heading: `Trace ${e.id}: ${e.title}`,
        savedAt: e.saved_at,
        traceNote: e.note,
        annotations: file.annotations,
        inCase: true,
        sections: options.sections,
        recorded: options.verifications?.byTrace.has(e.id) ? (options.verifications.byTrace.get(e.id) ?? null) : "unknown",
        logDamaged: options.verifications?.damaged,
      }),
    );
  }
  if (has("item_notes") && file.annotations.length > 0) {
    blocks.push({ kind: "pagebreak" }, { kind: "heading", level: 1, text: "Notes on addresses and transactions" });
    for (const a of file.annotations)
      blocks.push({ kind: "note", title: `${noteTitle(a)} (${CHAIN_NAMES[a.chain]})`, text: a.note });
  }
  if (has("method")) {
    const method = methodBlocks(
      traces.filter((x) => file.traces.some((e) => e.id === x.entry.id)).map((x) => ({ id: x.entry.id, view: x.view })),
      options.appVersion ?? null,
    );
    if (method.length > 0) blocks.push({ kind: "pagebreak" }, ...method);
  }
  if (has("accuracy")) {
    const accuracy = accuracyBlocks(traces.filter((x) => file.traces.some((e) => e.id === x.entry.id)).map((x) => ({ id: x.entry.id, view: x.view })));
    if (accuracy.length > 0) blocks.push({ kind: "pagebreak" }, ...accuracy);
  }
  return { title, footer: footerText(title, generatedAt), generatedAt, appVersion: options.appVersion ?? null, blocks };
}
