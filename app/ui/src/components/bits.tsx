// Small building blocks used everywhere: amounts, trust markers, ids, errors.

import { useCallback, useEffect, useRef, useState } from "react";
import type { Claim, Confidence, EntityCategory, LabelView } from "../api/types";
import { ApiError } from "../api/client";
import { btcParts, shortId, unitsParts } from "../lib/format";
import {
  CONFIDENCE_MEANING,
  CONFIDENCE_NAMES,
  CONFIDENCE_RANK,
  categoryName,
  categoryStyle,
  describeClaim,
} from "../lib/meaning";
import { Term } from "./Term";
import { KeySetup } from "./KeySetup";
import { isKeyRequired, onKeysChanged } from "../lib/keys";

/** A BTC amount from sats; trailing zeros to 8 decimals shown faint. */
export function Btc({ sats, unit = true, signed = false }: { sats: number; unit?: boolean; signed?: boolean }) {
  const p = btcParts(sats);
  const cls = signed ? (sats > 0 ? "btc pos" : sats < 0 ? "btc neg" : "btc") : "btc";
  return (
    <span className={cls}>
      {signed && sats > 0 ? "+" : ""}
      {p.sign}
      {p.whole}.{p.decimals}
      <span className="zeros">{p.zeros}</span>
      {unit && <span className="unit">BTC</span>}
    </span>
  );
}

/**
 * An amount of any asset from base units (a decimal string for wei): exact, grouped, every
 * significant decimal. For assets with up to 8 decimals the trailing zeros are shown faint
 * (as for BTC), so amounts line up.
 */
export function Amount({
  units,
  asset,
  unit = true,
  signed = false,
}: {
  units: number | bigint | string;
  asset: { symbol: string; decimals: number };
  unit?: boolean;
  signed?: boolean;
}) {
  const p = unitsParts(units, asset.decimals);
  const negative = p.sign === "-";
  const positive = !negative && (p.whole !== "0" || /[1-9]/.test(p.decimals));
  const cls = signed ? (positive ? "btc pos" : negative ? "btc neg" : "btc") : "btc";
  return (
    <span className={cls}>
      {signed && positive ? "+" : ""}
      {p.sign}
      {p.whole}
      {p.decimals ? `.${p.decimals}` : ""}
      {asset.decimals <= 8 && <span className="zeros">{p.zeros}</span>}
      {unit && <span className="unit">{asset.symbol}</span>}
    </span>
  );
}

/** `term`: the level's name opens what confidence means (not inside a button, link or option). */
export function Meter({ confidence, term = false }: { confidence: Confidence; term?: boolean }) {
  const rank = CONFIDENCE_RANK[confidence];
  return (
    <span className="meter" title={CONFIDENCE_MEANING[confidence]}>
      <i aria-hidden="true">
        {[1, 2, 3, 4].map((i) => (
          <b key={i} className={i <= rank ? "on" : ""} />
        ))}
      </i>
      {term ? <Term id="confidence">{CONFIDENCE_NAMES[confidence]}</Term> : CONFIDENCE_NAMES[confidence]}
    </span>
  );
}

const BASIS_TERM: Record<Claim["kind"], string> = { fact: "fact", inference: "inference", attribution: "label" };

/** Fact (solid), inferred (dashed) or label (tag-shaped): how we know something.
 * `term`: the badge opens what its word means (not inside a button, link or option). */
export function Basis({ claim, term = false }: { claim: Claim; term?: boolean }) {
  const t = describeClaim(claim);
  const badge = (
    <span className={`basis ${claim.kind}`} title={term ? undefined : t.headline}>
      {t.kind}
    </span>
  );
  return term ? <Term id={BASIS_TERM[claim.kind]}>{badge}</Term> : badge;
}

export function categoryColor(c: EntityCategory | null | undefined): string {
  const key = c ? categoryStyle(c) : null;
  return key ? `var(--n-${key})` : "var(--n-address)";
}

export function CategoryTag({ category }: { category: EntityCategory }) {
  return (
    <span className="tag">
      <span className="swatch" style={{ background: categoryColor(category) }} />
      {categoryName(category)}
    </span>
  );
}

/** A third-party label next to an address: marked as a label (a lead, not proof). */
export function LabelInline({ label }: { label: LabelView }) {
  return (
    <span className="lead-meta" title={`Third-party label from ${label.source}: a lead, not proof`}>
      <span className="basis attribution">Label</span>
      <strong style={{ color: "var(--ink)" }}>{label.entity}</strong>
      <CategoryTag category={label.category} />
      <Meter confidence={label.confidence} />
    </span>
  );
}

export function CopyButton({ text, label = "Copy" }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  const copy = useCallback(() => {
    navigator.clipboard?.writeText(text).then(
      () => {
        setDone(true);
        setTimeout(() => setDone(false), 1200);
      },
      () => {},
    );
  }, [text]);
  return (
    <button type="button" className="copy" onClick={copy} aria-label={`${label} ${text}`}>
      {done ? "Copied" : label}
    </button>
  );
}

/** A long id (address or txid): full in mono, or shortened with the full value on hover. */
export function Id({
  value,
  short = false,
  href,
  copy = true,
}: {
  value: string;
  short?: boolean;
  href?: string;
  copy?: boolean;
}) {
  const text = short ? shortId(value) : value;
  return (
    <span>
      {href ? (
        <a className="mono" href={href} title={value}>
          {text}
        </a>
      ) : (
        <span className="mono" title={value}>
          {text}
        </span>
      )}
      {copy && <CopyButton text={value} />}
    </span>
  );
}

/** Raw provider and parser messages in words an investigator can act on. */
export function friendlyError(message: string): string {
  if (/\b429\b|rate.?limit|too many requests/i.test(message)) {
    const by = /rate limited by (\S+?);/i.exec(message)?.[1];
    return `${by ? `The data source (${by})` : "The free data source"} is limiting requests right now. Wait a minute and try again: what was already fetched is kept, so the next try is faster.`;
  }
  if (/\b5\d\d\b|bad gateway|service unavailable|timed? ?out/i.test(message))
    return `The free data source did not answer (${message}). Try again in a moment.`;
  if (/invalid character|invalid checksum|unknown address format|not a valid address/i.test(message))
    return "That is not a valid address or transaction id. Check for missing or extra characters.";
  if (/unknown command|command \S+ not found/i.test(message))
    return "This version of ChainTrail cannot do that yet (the app is older than this page). Update ChainTrail and try again.";
  return message;
}

export function ErrorBox({ error }: { error: unknown }) {
  if (!error) return null;
  // A missing key is not a dead end: its setup is shown here, and the page carries on once the
  // key is saved (ADR-0042; `useLoad` and the trace pages listen for it).
  if (isKeyRequired(error)) return <KeySetup which="alchemy" />;
  const message = friendlyError(error instanceof ApiError || error instanceof Error ? error.message : String(error));
  return (
    <div className="error" role="alert">
      {message}
    </div>
  );
}

/** Run an async loader when `deps` change; returns data, error and loading state. */
export function useLoad<T>(load: () => Promise<T>, deps: unknown[]) {
  const [state, setState] = useState<{ data: T | null; error: unknown; loading: boolean }>({
    data: null,
    error: null,
    loading: true,
  });
  const seq = useRef(0);
  // Bumped when a key is saved after this load stopped for one: it runs again (ADR-0042).
  const [retry, setRetry] = useState(0);
  const stoppedForKey = isKeyRequired(state.error);
  useEffect(() => {
    if (!stoppedForKey) return;
    return onKeysChanged(() => setRetry((r) => r + 1));
  }, [stoppedForKey]);
  useEffect(() => {
    const n = ++seq.current;
    setState({ data: null, error: null, loading: true });
    load().then(
      (data) => n === seq.current && setState({ data, error: null, loading: false }),
      (error) => n === seq.current && setState({ data: null, error, loading: false }),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, retry]);
  return state;
}

/** Where a page sits: "Cases / <case> / Saved trace t1". The last item is this page. */
export function Breadcrumbs({ items }: { items: { label: string; href?: string }[] }) {
  return (
    <nav aria-label="Breadcrumb" className="breadcrumbs">
      <ol>
        {items.map((it, i) => (
          <li key={i}>
            {i < items.length - 1 && it.href ? <a href={it.href}>{it.label}</a> : <span aria-current={i === items.length - 1 ? "page" : undefined}>{it.label}</span>}
          </li>
        ))}
      </ol>
    </nav>
  );
}

export function Loading({ what }: { what: string }) {
  return (
    <div className="progress" role="status">
      <div className="track" />
      <span className="muted small">{what}</span>
    </div>
  );
}

