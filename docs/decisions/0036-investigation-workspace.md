# 0036: Investigation workspace: what we take from the UX specification

**Status:** Proposed (2026-12-10)

## Context
The owner wrote a UX specification ("Master UX/UI and product implementation guide", v1,
December 2026) for an investigation workspace: persistent context, an investigation memory
(notebook, findings, bookmarks, history, resume), global search, several views of one
investigation, explanations of every result, evidence links and a completeness check before
reports. It was written without the repository in view and assumes a server product:
PostgreSQL, Python/FastAPI and Axum services, authentication, deployment, Server-Sent Events,
benchmarks up to a million records, a 3D graph, risk scores and an AI assistant.

`docs/UX_AUDIT.md` checks each requirement against the app. The accuracy requirements are
largely met already (ADR-0005, 0013, 0015, 0016). What is missing is the memory around the
traces and a few views.

## Decision
1. **The spec is a source of UX requirements, not of architecture.** ADR-0001 (standalone, zero
   cost), ADR-0004 (fetch on demand), ADR-0010 (one service, two front doors) and ADR-0013
   (cases as JSON folders) stand. Every new record lives in the case folder, written by
   `ct-service` with the same rules as `case.json`: atomic writes, a `format` and `version`
   per file, refusal of newer versions, the case lock for changes, text limits.
2. **Adopted, in this order** (ROADMAP Phase 6). Each stage ships with its tests and leaves
   the app releasable:
   - **Stage 1, keep my place.** The case remembers where the investigator was: last trace
     opened, its screen state and when (`workspace.json`, UI state only, never read by the
     engine, not exported, safe to lose; zoom and pan to follow). A Resume card on the case page (last trace, partial or
     stopped traces, open questions from findings). Recent addresses, transactions and traces
     on Home (local storage; never sent anywhere). A save-status indicator in the top bar.
   - **Stage 2, findings and memory.** Structured findings in the case: title, **observation**
     (the investigator's summary of what the records show, with the records it rests on linked:
     addresses, transactions, saved traces, leads of saved traces, so a reader can check it),
     **assessment** (what the investigator concludes), confidence (the investigator's:
     low/moderate/high, never computed), limitations and open questions. Observation and
     assessment are separate fields, shown apart, and every part is labelled as the
     investigator's in the app and in reports (ADR-0005: never a fact). A record whose saved
     trace or finding left the case stays listed, marked as gone. Bookmarks (a named pin on an
     address, transaction, saved trace, lead or finding). An activity log of meaningful actions
     only (case, traces, notes, findings, bookmarks, exports, reports made, facts verified),
     append-only (`activity.jsonl`, one JSON line each; a damaged line is counted and skipped).
     The app writes it; the UI may add only "report made". Edit history for notes and findings:
     each change logs the version it replaced, which can be put back (itself a change); chain
     records are never editable. `case.json` becomes version 2, so an older ChainTrail refuses
     a case with findings instead of dropping them on its next write; version 1 cases open as
     before. An import keeps trace, finding and bookmark ids, so links still point where they
     did; the log stays with the original case (not exported).
   - **Stage 3, finding things.** Ctrl+K search: an id is resolved per chain as today, and any
     text searches the cases' titles, notes, saved traces' titles, notes and seeds, notes on
     addresses and transactions, findings and bookmarks, without regard to case. A query that
     looks like an id (16 or more letters and digits) is also looked for in each saved
     trace's file, and such a hit says only that the id appears in what that trace read.
     Every result names its case, where in it the text is, and its chain; a saved trace or
     lead opens as saved, anything else opens the case page. Cases that cannot be read are
     counted, not silently skipped. Breadcrumbs on case pages.
   - **Stage 4, understanding results.** "Why am I seeing this?" on each lead and heuristic
     verdict answering: what was detected, which rule and threshold (from `TRACING.md`), which
     records, and what it does not establish. A glossary page with short tooltips linked to
     it. A Standard/Advanced toggle that changes only what is shown, never the trace. A flow
     view of a lead's path that says later amounts are allocations where they are
     (`isAllocated`). A distinct edge style and marker for cross-chain links by their status
     (recorded, arrived, not found), never colour alone.
     *Done first (4a):* the rules are one list in the engine (`ct_trace::rules`): for each, what it
     detects, how it decides, its `TRACING.md` section and what it does not establish. The
     thresholds in it are formatted from the constants the code uses (literals that had no name
     got one), so the explanation cannot say a number the code does not apply; tests check that
     every heuristic the engines write has a rule and that every section exists. The UI reads a
     generated copy (`app/ui/src/lib/rules.json`; a test fails when it is out of date) rather
     than asking the service: the list is fixed per build, and reports can use it without a
     request. The box is closed until asked for and sits under the verdict it explains: a lead
     (its claim's rule, and the allocation or swap its amount rests on), a flow (change, peel
     step, swap, allocation), a label, and a Bitcoin transaction's page. A change output now
     carries the signals that picked it (`FlowRole::Change::evidence`; a trace saved before says
     they were not recorded). Rules explain, they never decide: nothing in the UI recomputes a
     verdict from them.
     *Then (4b):* the glossary is one list in the UI (`lib/glossary.ts`): a short text (the
     tooltip) and a longer one per word. It carries **no number of its own**: a word the engine
     decides by a rule names that rule, and the page prints the rule from the generated list
     above, so a threshold exists in one place (tests: no digit in any entry, every rule under
     some word, every reference resolves). A word in the app (`components/Term.tsx`) shows its
     short text on hover and, when pressed, opens it in place with a link to its entry: only
     that link navigates, because a live trace is lost when its page is left. Words inside
     buttons, links, form labels and list options are left alone (one action each).
     Standard or Advanced (`lib/level.ts`) is a display setting of the window, kept in its
     local storage and nowhere in a trace, a case or an export. Advanced adds what was already
     in the report and was not shown (`components/Advanced.tsx`): rule ids (and the narrower id
     on a claim, such as `allocation.fifo`), the raw fields of the selected lead, flow or point
     (the report's own objects, as the JSON export writes them), the data record value by
     value on a trace as soon as it has run, and under a looked-up address or transaction the
     data source and when the window received the answer (the service does not record a fetch
     time for lookups, so this says "received" and that the cache can hold older parts). A
     browser check compares the leads, the accounting and the graph before and after the
     switch: they must be identical.
     *Then (4c):* the flow view is the **Route** tab beside the graph (the app already calls a
     lead's path its route). Its table (`lib/routeTable.ts`, `components/RouteView.tsx`) is the
     report's own transfers on the lead's highlighted path (`leadPath`), plus the lead's own
     transfer back to its address where there is one (a change output, which the graph draws
     as a loop), in the order the funds moved: away from the start when traced forward, the
     sources first when traced back. Nothing in a row is worked out: time, transaction, ends,
     role and amount are the transfer's, and how the amount is known is decided as everywhere
     else (`isAllocated`, `isCertain`): an on-chain fact, an on-chain fact whatever the rule,
     or an allocation (with the part that holds whatever the rule). Above the first allocated
     row a notice says that amounts from there on are what the rule counts as traced (Poison:
     an upper bound), not the same coins, and names the transaction where the funds were first
     mixed when the report records one; it claims no mixing the report does not record. The
     graph stays in place behind the table, so coming back finds it as it was, and the two
     share one selection: a row chosen in the table is the selected line of the graph (a line
     hidden as a small flow is then drawn with the rest of the lead's routes), and a line
     chosen on the graph marks its rows. There is no time axis and no playback: a table
     ordered by hop and time, which points out a long wait at a sender.
     Cross-chain links are drawn from what the report already records for a lead at a bridge
     (`bridge_exits`, forward traces; `lib/cross.ts`, built in `lib/model.ts`): a line from the
     bridge to a point for the recipient. That point is **not an address of the traced chain**
     even when it is written the same: it carries no address, label or lead, never merges with
     one, and adds nothing to the accounting (the lead at the bridge already counts the
     amount; the link carries the traced part of the transfer). A link has one of four
     statuses, each resting on records only: *arrived* (the other chain shows the transaction
     paying the recipient), *recorded* (the bridge's record names the recipient; no arrival
     was read), *not delivered* (the transaction the record leads to is on the other chain but
     did not pay the recipient) and *recipient not known* (the records differ, or none was
     read: no recipient is named). The stage's first wording had "not found" as a status: it
     is not one, because an arrival the app did not find, or a chain it does not read,
     establishes nothing, so such a link stays *recorded*, and the chain a recorded link leads
     to is said to be the bridge contract's label, not something read there. The statuses are
     told apart without colour: a dash-dot line unlike any other, its ending (filled arrow,
     hollow arrow, bar across the line, hollow circle), the status in words on the line, the
     point's own shape, filled only for an arrival, and a legend line per status present. The
     details say what each status rests on and that who controls the recipient is not
     established; only an arrival offers to continue the trace on the other chain.
   - **Stage 5, evidence and reports.** A completeness check before a case report: findings
     without supporting records, partial traces, traces whose facts were not verified or were
     wrong, links to traces no longer in the case. It warns and lists; it never drops anything
     from the report. A section picker for case reports. HTML export of the same content as
     the PDF.
   - **Stage 6, layout.** Collapsible, resizable panels with sizes remembered; a strip for
     running traces and verifications; a shortcut sheet; reduced motion checked app-wide.
3. **Not adopted**, with the reason:
   - PostgreSQL, Python services, Axum, authentication, deployment: ADR-0001, 0010, 0013.
   - Benchmarks at 100k wallets and 1M records: traces are fetched on demand and stay bounded
     by their budgets; the existing 1,663-address performance check grows with real traces.
   - Risk scores and categories: no calibrated data; revisit after the measured error rates
     (the short-trace set) exist, with their own ADR. Labelled and sanctions exposure stay as
     they are: facts about labels with their source.
   - 3D graph: a new rendering dependency for little investigative value; the 2D board is
     audited for readability (ADR-0011).
   - AI assistant: needs a paid API or a heavy local model (ADR-0001).
   - DOCX export, multiple authors, notifications: single user on one machine.
   - A dark "forensic" theme: optional later; the current theme passed the contrast audits.
4. **Running traces when leaving the page.** Today leaving a trace page stops its trace, so no
   work runs unseen. Stage 6's strip changes that only if a trace that keeps running is always
   visible (strip, top bar count) and stoppable from any page; until then the current
   behaviour stays.

## Consequences
- No new services, database or paid dependency; case folders gain `workspace.json`,
  `activity.jsonl` and findings and bookmarks in `case.json` (its version goes up; older
  versions still open, ADR-0013).
- Case export and import carry the new records; reports gain findings, marked as the
  investigator's assessments with their supporting records.
- Every stage adds unit tests (service and UI) and extends the browser checks
  (`npm run e2e`), including the spec's acceptance tests that apply: state restored after
  closing and reopening, references from notes and findings opening their records, the
  completeness check reporting a removed trace.
