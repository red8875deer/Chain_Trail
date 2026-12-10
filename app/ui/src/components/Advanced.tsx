// What Advanced view shows and Standard view does not (ADR-0036 stage 4; lib/level.ts): raw
// fields, the record of what a trace was made with, and the data source of a page. Every part
// renders nothing in Standard view, and none changes a trace or what is saved.

import { createContext, useContext, useMemo } from "react";
import type { AccountTraceView, Chain, StatusView, TraceView } from "../api/types";
import { dataRecordRows, sourceName } from "../lib/advanced";
import { formatUtc } from "../lib/format";
import { useAdvanced } from "../lib/level";
import { Term } from "./Term";

/** The app's status (data sources, cache), for the parts below. */
export const StatusContext = createContext<StatusView | null>(null);

/** A lead, flow or point as the trace's report has it. */
export function RawFields({ what, where, value }: { what: string; where: string; value: unknown }) {
  const advanced = useAdvanced();
  if (!advanced || value === undefined || value === null) return null;
  return (
    <details className="technical">
      <summary>Raw fields of {what}</summary>
      <p className="small muted">
        As the trace's report has them and the JSON export writes them ({where}). Amounts are in base units of their asset.
      </p>
      <pre tabIndex={0} aria-label={`Raw fields of ${what}`}>
        {JSON.stringify(value, null, 2)}
      </pre>
    </details>
  );
}

/** What a trace was made with, value by value. */
export function DataRecord({ view }: { view: TraceView | AccountTraceView }) {
  const advanced = useAdvanced();
  if (!advanced) return null;
  return (
    <section className="data-record" aria-label="Data record">
      <h3>
        <Term id="data-record">Data record</Term>
      </h3>
      <dl className="facts">
        {dataRecordRows(view).map((r) => (
          <div className="fact" key={r.label}>
            <dt>{r.label}</dt>
            <dd className={r.mono ? "mono" : undefined}>{r.value}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

/** Under a page that was looked up (an address, a transaction): where its data came from and
 * when this window received it. `loaded`: the page's data; a new answer is a new time. */
export function SourceLine({ chain, loaded }: { chain: Chain; loaded: unknown }) {
  const advanced = useAdvanced();
  const status = useContext(StatusContext);
  const at = useMemo(() => Date.now() / 1000, [loaded]);
  if (!advanced || !loaded) return null;
  const source = sourceName(status, chain);
  return (
    <p className="small muted source-line" role="note">
      Data source: {source ?? "not known"}. Received {formatUtc(at)}
      {status?.cache ? "; anything the local cache already held can be older" : ""}.
    </p>
  );
}
