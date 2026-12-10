// The glossary (ADR-0036 stage 4): every word the app uses, in plain language, in one place.
// A term the engine decides by a rule shows that rule under it, printed from the engine's own
// list. A link to one term (#/glossary/<id>) opens the page at it.

import { useEffect, useMemo, useState } from "react";
import { RuleHeading, RuleMethod } from "../components/Why";
import { GROUP_NAMES, GROUP_ORDER, type GlossaryEntry, entry, entryRules, searchGlossary } from "../lib/glossary";
import { href } from "../lib/route";

function Entry({ e, current }: { e: GlossaryEntry; current: boolean }) {
  const rules = entryRules(e);
  const see = (e.see ?? []).map(entry).filter((x): x is GlossaryEntry => x !== undefined);
  return (
    <article id={`term-${e.id}`} className={`glossary-entry${current ? " current" : ""}`} aria-labelledby={`term-${e.id}-name`} tabIndex={-1}>
      <h3 id={`term-${e.id}-name`}>
        <a href={href({ page: "glossary", term: e.id })}>{e.term}</a>
      </h3>
      <p>{e.short}</p>
      {(e.long ?? []).map((p, i) => (
        <p key={i}>{p}</p>
      ))}
      {rules.length > 0 && (
        <details className="glossary-rules" open={current}>
          <summary>{rules.length === 1 ? "How the app decides it" : `How the app decides it (${rules.length} rules)`}</summary>
          {rules.map((rule) => (
            <section key={rule.id} className="why-rule" aria-label={rule.name}>
              <RuleHeading rule={rule} />
              <p>{rule.detects}</p>
              <RuleMethod rule={rule} />
            </section>
          ))}
        </details>
      )}
      {see.length > 0 && (
        <p className="small muted">
          See also:{" "}
          {see.map((s, i) => (
            <span key={s.id}>
              {i > 0 && ", "}
              <a href={href({ page: "glossary", term: s.id })}>{s.term}</a>
            </span>
          ))}
        </p>
      )}
    </article>
  );
}

export function GlossaryView({ term }: { term?: string }) {
  const [query, setQuery] = useState("");
  const found = useMemo(() => searchGlossary(query), [query]);
  const known = term !== undefined && entry(term) !== undefined;

  // A link to a term opens the page at it (the page starts unfiltered for each link).
  useEffect(() => {
    if (!known) return;
    const el = document.getElementById(`term-${term}`);
    el?.scrollIntoView({ block: "start" });
    el?.focus({ preventScroll: true });
  }, [term, known]);

  return (
    <div className="page">
      <div className="page-inner glossary">
        <header style={{ display: "grid", gap: 8 }}>
          <h1>Glossary</h1>
          <p className="muted" style={{ maxWidth: "70ch" }}>
            What the words in ChainTrail mean. Words with a dotted underline elsewhere in the app open their meaning in
            place and link here. Where the app decides something by a rule, the rule is shown under the word with the
            thresholds the code applies.
          </p>
          <label className="field" style={{ maxWidth: "32rem" }}>
            <span>Find a word</span>
            <input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="change, allocation, confidence…" />
          </label>
          <p className="small muted" role="status">
            {query.trim() === "" ? `${found.length} entries` : found.length === 0 ? "No word matches." : `${found.length} of them match`}
          </p>
          {term !== undefined && !known && (
            <p className="small" role="note">
              There is no entry “{term}”. The whole glossary is below.
            </p>
          )}
        </header>
        {query.trim() === "" && (
          <nav aria-label="Sections of the glossary" className="glossary-groups">
            {GROUP_ORDER.map((g) => (
              <a key={g} href={`#group-${g}`} onClick={(ev) => jump(ev, `group-${g}`)}>
                {GROUP_NAMES[g]}
              </a>
            ))}
          </nav>
        )}
        {GROUP_ORDER.map((g) => {
          const list = found.filter((e) => e.group === g);
          if (list.length === 0) return null;
          return (
            <section key={g} className="panel glossary-group" aria-labelledby={`group-${g}`}>
              <h2 id={`group-${g}`} tabIndex={-1}>
                {GROUP_NAMES[g]}
              </h2>
              {list.map((e) => (
                <Entry key={e.id} e={e} current={known && e.id === term} />
              ))}
            </section>
          );
        })}
      </div>
    </div>
  );
}

/** Routes are in the hash, so a section link scrolls by hand instead of changing it. */
function jump(ev: { preventDefault(): void }, id: string) {
  ev.preventDefault();
  const el = document.getElementById(id);
  el?.scrollIntoView({ block: "start" });
  el?.focus({ preventScroll: true });
}
