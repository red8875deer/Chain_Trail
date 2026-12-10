// Whether the investigator's work reached the case files (ADR-0036, stage 1): every command
// that changes a case passes through here, so the top bar can say "Saving…", "Saved" or
// "Not saved" whatever page made the change. Reads never change it.

import { useEffect, useState } from "react";

/** Commands that write a case (crates/ct-service/src/cases.rs). */
export const CASE_WRITES: ReadonlySet<string> = new Set([
  "case_create",
  "case_update",
  "case_delete",
  "case_add_trace",
  "case_update_trace",
  "case_remove_trace",
  "case_annotate",
  "case_import",
  "case_set_workspace",
  "case_save_finding",
  "case_remove_finding",
  "case_add_bookmark",
  "case_remove_bookmark",
]);

export type SaveStatus =
  | { state: "idle" }
  | { state: "saving" }
  | { state: "saved"; at: number }
  | { state: "failed"; message: string; at: number };

let pending = 0;
let status: SaveStatus = { state: "idle" };
const listeners = new Set<(s: SaveStatus) => void>();

function set(s: SaveStatus): void {
  status = s;
  for (const l of listeners) l(s);
}

export function saveStatus(): SaveStatus {
  return status;
}

/** Runs a case write and reports it. The last write to finish sets the result, except that a
 * failure stays shown until a later write succeeds. */
export async function trackSave<T>(write: () => Promise<T>): Promise<T> {
  pending++;
  set({ state: "saving" });
  try {
    const r = await write();
    pending--;
    if (pending === 0) set({ state: "saved", at: Date.now() });
    return r;
  } catch (e) {
    pending--;
    set({ state: "failed", message: e instanceof Error ? e.message : String((e as { message?: unknown })?.message ?? e), at: Date.now() });
    throw e;
  }
}

/** For tests. */
export function resetSaveStatus(): void {
  pending = 0;
  set({ state: "idle" });
}

export function useSaveStatus(): SaveStatus {
  const [s, setS] = useState(status);
  useEffect(() => {
    listeners.add(setS);
    setS(status);
    return () => {
      listeners.delete(setS);
    };
  }, []);
  return s;
}
