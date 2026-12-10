// Search from the top bar (ADR-0036 stage 3): an id is looked up on its chain as before, and
// any text is searched for in the cases on this computer. A case hit says where the text is,
// in which case and on which chain; it is never a claim about the chain.

import type { RecordRef, SearchField, SearchHit } from "../api/types";
import { extractId } from "./format";
import type { Route } from "./route";

/** Shortest text searched for in cases (the service refuses shorter). */
export const MIN_SEARCH = 2;

/** The id to look up on a chain, when the text is one (or an explorer link to one). */
export function lookupId(text: string): string | null {
  const id = extractId(text);
  return id.length >= 25 && !/\s/.test(id) ? id : null;
}

/** Which part of the place matched, where the place alone does not say it. */
export const FIELD_NAMES: Record<SearchField, string | null> = {
  case_title: null,
  case_notes: null,
  trace_title: "title",
  trace_note: "note",
  trace_seed: "where it started",
  trace_data: null,
  note_item: "the item",
  note: "the note",
  finding_title: "title",
  finding_observation: "observation",
  finding_assessment: "assessment (yours)",
  finding_limitations: "limitations",
  finding_questions: "open questions",
  finding_record: "a record it rests on",
  bookmark_name: "name",
  bookmark_note: "note",
  bookmark_target: "the bookmarked item",
};

/** Where a hit opens: a saved trace (on its lead) opens as saved; anything else opens the case
 * page, where it is listed. */
export function hitRoute(hit: Pick<SearchHit, "case_id" | "target">): Route {
  const t: RecordRef | null = hit.target;
  if (t?.kind === "trace") return { page: "ctrace", id: hit.case_id, trace: t.trace };
  if (t?.kind === "lead") return { page: "ctrace", id: hit.case_id, trace: t.trace, lead: t.lead };
  return { page: "case", id: hit.case_id };
}

/** Hits by case, in the order they came (most recently changed case first). */
export function groupHits(hits: SearchHit[]): { caseId: string; caseTitle: string; hits: SearchHit[] }[] {
  const out: { caseId: string; caseTitle: string; hits: SearchHit[] }[] = [];
  for (const h of hits) {
    const last = out[out.length - 1];
    if (last && last.caseId === h.case_id) last.hits.push(h);
    else out.push({ caseId: h.case_id, caseTitle: h.case_title, hits: [h] });
  }
  return out;
}

/** The first match of `query` in `text` without regard to case, with up to `context`
 * characters each side and whitespace collapsed (as the service cuts them). */
export function snippet(text: string, query: string, context = 60): { before: string; matched: string; after: string } | null {
  const at = text.toLowerCase().indexOf(query.toLowerCase());
  // Lower case can change a string's length (rare letters): then no match is shown.
  if (at < 0 || text.toLowerCase().length !== text.length) return null;
  const end = at + query.length;
  const squash = (s: string) => s.replace(/\s+/g, " ");
  const head = [...text.slice(0, at)];
  const tail = [...text.slice(end)];
  const before = squash(head.slice(-context).join(""));
  const after = squash(tail.slice(0, context).join(""));
  return {
    before: head.length > context ? `…${before.trimStart()}` : before,
    matched: squash(text.slice(at, end)),
    after: tail.length > context ? `${after.trimEnd()}…` : after,
  };
}
