// The free keys some chains need, asked for where they are needed (ADR-0042): a page that
// stops for a missing key shows the setup in place and carries on once a key is saved.

import { ApiError } from "../api/client";

/** The keys that unlock something; the optional Tron keys only make Tron faster. */
export type NeededKey = "alchemy" | "infura";

export const KEY_NAMES: Record<NeededKey, string> = { alchemy: "Alchemy", infura: "Infura" };

/** Whether an error is a source asking for a key not saved yet (Ethereum and its rollups:
 * the Alchemy key, ADR-0023). */
export function isKeyRequired(error: unknown): boolean {
  return error instanceof ApiError && error.kind === "key_required";
}

const EVENT = "chaintrail:keys-changed";

/** Say that a key was saved, so pages stopped for one try again. */
export function keysChanged(which: NeededKey): void {
  window.dispatchEvent(new CustomEvent(EVENT, { detail: which }));
}

/** Run `f` whenever a key is saved; returns the function that stops listening. */
export function onKeysChanged(f: (which: NeededKey) => void): () => void {
  const h = (e: Event) => f((e as CustomEvent<NeededKey>).detail);
  window.addEventListener(EVENT, h);
  return () => window.removeEventListener(EVENT, h);
}
