// Recently opened addresses, transactions and traces (ADR-0036, stage 1), so the investigator
// picks them from a list instead of pasting them again. Kept in this window's local storage
// only: never sent anywhere, never part of a case or an export.

import { useEffect, useState } from "react";
import type { Chain } from "../api/types";
import { CHAIN_NAMES } from "./assets";
import { shortId } from "./format";
import { type Route, href } from "./route";

export type RecentKind = "address" | "transaction" | "trace" | "saved trace";

export interface RecentItem {
  /** Where it opens (a hash link). Also its identity: one entry per link. */
  href: string;
  kind: RecentKind;
  /** The chain it is on; a saved trace names its case instead. */
  chain: Chain | null;
  label: string;
  /** Milliseconds since 1970 when it was last opened. */
  at: number;
}

const KEY = "chaintrail-recent";
const EVENT = "chaintrail-recent-changed";
/** Most items kept. */
export const RECENT_MAX = 12;

/** The recent-list entry for a page, if it is one worth listing (not home, lists or settings). */
export function recentEntry(route: Route): Omit<RecentItem, "at"> | null {
  switch (route.page) {
    case "address":
      return { href: href(route), kind: "address", chain: "bitcoin", label: route.address };
    case "tx":
      return { href: href(route), kind: "transaction", chain: "bitcoin", label: route.txid };
    case "aaddress":
      return { href: href(route), kind: "address", chain: route.chain, label: route.address };
    case "atx":
      return { href: href(route), kind: "transaction", chain: route.chain, label: route.hash };
    case "trace": {
      const p = route.params;
      if (!p?.txid) return null;
      // Reopened with its settings filled in, not run again on its own.
      const link = href({ page: "trace", params: { ...p, run: undefined } });
      const dir = p.direction === "backward" ? "Backward" : "Forward";
      const at = p.vout !== undefined ? `:${p.vout}` : p.to ? ` to ${shortId(p.to)}` : "";
      return { href: link, kind: "trace", chain: "bitcoin", label: `${dir} from ${shortId(p.txid)}${at}` };
    }
    case "atrace": {
      const p = route.params;
      if (!p?.hash) return null;
      const link = href({ page: "atrace", chain: route.chain, params: { ...p, run: undefined } });
      const dir = p.direction === "backward" ? "Backward" : "Forward";
      return {
        href: link,
        kind: "trace",
        chain: route.chain,
        label: `${dir} from ${shortId(p.hash)} to ${shortId(p.to)}`,
      };
    }
    default:
      return null;
  }
}

/** The list with `item` first (an earlier entry for the same link replaced), at most `max`. */
export function withRecent(list: RecentItem[], item: RecentItem, max = RECENT_MAX): RecentItem[] {
  return [item, ...list.filter((r) => r.href !== item.href)].slice(0, max);
}

function valid(x: unknown): x is RecentItem {
  const r = x as Partial<RecentItem> | null;
  return (
    !!r &&
    typeof r.href === "string" &&
    r.href.startsWith("#/") &&
    typeof r.label === "string" &&
    typeof r.at === "number" &&
    (r.kind === "address" || r.kind === "transaction" || r.kind === "trace" || r.kind === "saved trace") &&
    (r.chain === null || (typeof r.chain === "string" && r.chain in CHAIN_NAMES))
  );
}

export function loadRecent(): RecentItem[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(v) ? v.filter(valid).slice(0, RECENT_MAX) : [];
  } catch {
    return [];
  }
}

function store(list: RecentItem[]): void {
  try {
    if (list.length) localStorage.setItem(KEY, JSON.stringify(list));
    else localStorage.removeItem(KEY);
  } catch {
    /* storage unavailable: nothing is remembered */
  }
  window.dispatchEvent(new Event(EVENT));
}

export function addRecent(item: Omit<RecentItem, "at">): void {
  store(withRecent(loadRecent(), { ...item, at: Date.now() }));
}

export function clearRecent(): void {
  store([]);
}

/** The recent list, kept up to date when it changes here or in another window. */
export function useRecent(): RecentItem[] {
  const [list, setList] = useState(loadRecent);
  useEffect(() => {
    const on = () => setList(loadRecent());
    window.addEventListener(EVENT, on);
    window.addEventListener("storage", on);
    return () => {
      window.removeEventListener(EVENT, on);
      window.removeEventListener("storage", on);
    };
  }, []);
  return list;
}

/** "5 min ago", "yesterday", or the date. */
export function formatAgo(at: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86_400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 2 * 86_400) return "yesterday";
  return new Date(at).toLocaleDateString();
}
