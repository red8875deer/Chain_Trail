// The top bar's search (ADR-0036 stage 3). Ctrl+K (⌘K) goes to it from anywhere. An address
// or transaction id is looked up on its chain, as before; any text of two characters or more
// is also searched for in the cases on this computer, and each match names its case, where
// in the case it is, and its chain. Arrow keys move through the matches, Enter opens one,
// Escape closes the list.

import { type FormEvent, type KeyboardEvent, type MouseEvent, useEffect, useId, useRef, useState } from "react";
import { call } from "../api/client";
import type { CaseSearchView, SearchHit } from "../api/types";
import { CHAIN_NAMES } from "../lib/assets";
import { shortId } from "../lib/format";
import { go } from "../lib/route";
import { FIELD_NAMES, MIN_SEARCH, groupHits, hitRoute, lookupId } from "../lib/search";

/** Matches listed at most; the service says when there were more. */
const LIST = 30;
/** Wait after typing before searching the cases (ms). */
const PAUSE = 180;

type Option = { kind: "lookup"; id: string } | { kind: "hit"; hit: SearchHit };

const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

export function Search({ onLookup }: { onLookup: (query: string) => void }) {
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [found, setFound] = useState<{ q: string; view: CaseSearchView | null; error: string | null } | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const listId = useId();

  // Ctrl+K / ⌘K: to the search box from anywhere, its text selected.
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        input.current?.focus();
        input.current?.select();
        setOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // The cases, searched once typing pauses.
  const q = query.trim();
  useEffect(() => {
    if (q.length < MIN_SEARCH) return;
    let live = true;
    const timer = window.setTimeout(() => {
      call("case_search", { query: q, limit: LIST }).then(
        (view) => live && setFound({ q, view, error: null }),
        (e: unknown) => live && setFound({ q, view: null, error: e instanceof Error ? e.message : String(e) }),
      );
    }, PAUSE);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [q]);

  const id = lookupId(q);
  const current = found && found.q === q ? found : null;
  const options: Option[] = [
    ...(id ? [{ kind: "lookup" as const, id }] : []),
    ...(current?.view?.hits ?? []).map((hit) => ({ kind: "hit" as const, hit })),
  ];
  const shown = open && q.length >= MIN_SEARCH;
  const at = Math.min(active, Math.max(options.length - 1, 0));

  const choose = (o: Option | undefined) => {
    setOpen(false);
    if (!o) return onLookup(q);
    if (o.kind === "lookup") return onLookup(o.id);
    go(hitRoute(o.hit));
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!q) return;
    // Enter: the highlighted match; with none listed (yet), a look-up as before.
    choose(shown ? options[at] : undefined);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setOpen(true);
      if (options.length > 0) setActive((at + (e.key === "ArrowDown" ? 1 : options.length - 1)) % options.length);
    } else if (e.key === "Escape") {
      if (open) e.preventDefault();
      setOpen(false);
    }
  };
  const optionId = (i: number) => `${listId}-o${i}`;

  let n = 0;
  const optionProps = (i: number) => ({
    id: optionId(i),
    role: "option" as const,
    "aria-selected": i === at,
    className: `search-option${i === at ? " active" : ""}`,
    // Keeps the focus in the box (a click is not a blur).
    onMouseDown: (e: MouseEvent) => e.preventDefault(),
    // Only a pointer that moves picks an option: the list appearing under a resting pointer
    // (the browser then reports a move of 0) must not change what Enter opens.
    onMouseMove: (e: MouseEvent) => (e.movementX !== 0 || e.movementY !== 0) && setActive(i),
    onClick: () => choose(options[i]),
  });

  return (
    <div className="search-box">
      <form className="search" onSubmit={submit} role="search" aria-label="Addresses, transactions and cases">
        <input
          ref={input}
          aria-label="Search"
          role="combobox"
          aria-expanded={shown && options.length > 0}
          aria-controls={listId}
          aria-autocomplete="list"
          aria-activedescendant={shown && options.length > 0 ? optionId(at) : undefined}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setActive(0);
            setOpen(true);
          }}
          onFocus={() => setOpen(true)}
          onBlur={() => setOpen(false)}
          onKeyDown={onKeyDown}
          placeholder={`Address, transaction id or case search (${isMac ? "⌘K" : "Ctrl+K"})`}
          spellCheck={false}
          autoComplete="off"
        />
        <button className="btn primary" type="submit">
          Look up
        </button>
      </form>
      {shown && (
        <div className="search-results">
          <ul id={listId} role="listbox" aria-label="Search results">
            {id && (
              <li {...optionProps(n++)}>
                Look up <span className="mono">{shortId(id, 12, 8)}</span> on its chain
              </li>
            )}
            {groupHits(current?.view?.hits ?? []).map((g) => (
              <li key={g.caseId} role="presentation">
                <div className="search-group" role="presentation">
                  Case: <strong>{g.caseTitle}</strong>
                </div>
                <ul role="group" aria-label={`Case: ${g.caseTitle}`}>
                  {g.hits.map((h) => (
                    <li key={`${h.field}|${h.place}|${n}`} {...optionProps(n++)}>
                      <HitText hit={h} />
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
          <SearchNote q={q} current={current} hasLookup={!!id} />
        </div>
      )}
    </div>
  );
}

function HitText({ hit: h }: { hit: SearchHit }) {
  const field = FIELD_NAMES[h.field];
  return (
    <>
      <span className="search-place">
        {h.place}
        {field && <span className="muted">, {field}</span>}
        {h.chain && <span className="muted"> · {CHAIN_NAMES[h.chain]}</span>}
      </span>
      {h.field !== "trace_data" && (
        <span className="search-snippet">
          {h.before}
          <mark>{h.matched}</mark>
          {h.after}
        </span>
      )}
    </>
  );
}

function SearchNote({
  q,
  current,
  hasLookup,
}: {
  q: string;
  current: { view: CaseSearchView | null; error: string | null } | null;
  hasLookup: boolean;
}) {
  let text: string;
  if (!current) text = "Searching your cases…";
  else if (current.error) text = `Your cases could not be searched: ${current.error}`;
  else {
    const v = current.view!;
    const where = `${v.cases} case${v.cases === 1 ? "" : "s"} on this computer`;
    text =
      v.hits.length === 0
        ? `Not found in ${where}${hasLookup ? "" : `: “${q}”`}.`
        : v.truncated
          ? `The first ${v.hits.length} matches in ${where}; type more to narrow them.`
          : `${v.hits.length} match${v.hits.length === 1 ? "" : "es"} in ${where}${v.searched_trace_data ? ", saved traces' data included" : ""}.`;
    if (v.problems.length > 0) text += ` ${v.problems.length} could not be read and were not searched.`;
  }
  return (
    <p className="search-note small muted" role="status">
      {text}
    </p>
  );
}
