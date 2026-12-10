// What Advanced view (lib/level.ts) adds to a trace: the fields of a lead, flow or point as the
// report has them, and the record of what the trace was made with, value by value. Read-only:
// nothing here changes a trace.

import type { AccountTraceView, Chain, StatusView, TraceView } from "../api/types";
import { CHAIN_NAMES } from "./assets";
import { formatInt, formatUtc } from "./format";
import type { Trace } from "./model";

/** A lead as the report has it (`report.leads[index]` of the JSON export). */
export function rawLead(t: Trace, index: number): unknown {
  return t.source.view.report.leads[index];
}

/** A flow drawn on the graph as the report's graph has it (`graph.edges`), if it is drawn as
 * reported (the two sides of a swap are redrawn around the swap, and have no single record). */
export function rawEdge(t: Trace, id: string): unknown {
  return (t.source.view.graph.edges as { id: string }[]).find((e) => e.id === id);
}

/** A transfer into a bridge as the report has it (`report.leads[lead].bridge_exits[exit]`). */
export function rawExit(t: Trace, lead: number, exit: number): unknown {
  if (t.source.kind !== "account") return undefined;
  return t.source.view.report.leads[lead]?.bridge_exits?.[exit];
}

/** A point of the graph as the report's graph has it (`graph.nodes`). */
export function rawNode(t: Trace, id: string): unknown {
  return (t.source.view.graph.nodes as { id: string }[]).find((n) => n.id === id);
}

export interface RecordRow {
  label: string;
  value: string;
  /** An id or digest: shown in the fixed-width face. */
  mono?: boolean;
}

/** What a trace was made with (TRACING.md §1, point 5), one value a row. */
export function dataRecordRows(view: TraceView | AccountTraceView): RecordRow[] {
  const d = view.data;
  const rows: RecordRow[] = [{ label: "Traced at", value: view.generated_at ? formatUtc(view.generated_at) : "not recorded" }];
  if (!d) {
    rows.push({ label: "Data record", value: "not recorded: made by a version of ChainTrail that did not yet keep it" });
    return rows;
  }
  rows.push(
    { label: "ChainTrail version", value: d.app_version },
    { label: "Data source", value: `${d.source}${d.cached ? " (through the local cache: spend status and address activity can be up to its lifetime older)" : ""}` },
    {
      label: "Chain tip when it finished",
      value: d.tip_height !== null ? `${CHAIN_NAMES[d.chain]} block ${formatInt(d.tip_height)}` : "not known",
    },
  );
  if (d.as_of_height !== null && d.as_of_height !== undefined)
    rows.push({ label: "Traced as of", value: `block ${formatInt(d.as_of_height)} (later transactions ignored)` });
  rows.push(
    { label: "Label data digest", value: d.labels.digest, mono: true },
    { label: "Label data", value: `${formatInt(d.labels.packs.length)} packs, ${formatInt(d.labels.labelled_addresses)} labelled addresses` },
  );
  if (d.evidence) rows.push({ label: "Facts read, kept as", value: d.evidence, mono: true });
  return rows;
}

/** The data source the app reads a chain from, as its status names it. */
export function sourceName(status: StatusView | null, chain: Chain): string | null {
  if (!status) return null;
  return chain === "bitcoin" ? status.provider : (status.account_sources?.find((s) => s.chain === chain)?.name ?? null);
}
