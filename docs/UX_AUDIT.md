# UX audit: the owner's UX specification against the app (December 2026)

The owner's "Master UX/UI and product implementation guide" (v1, December 2026) describes an
investigation workspace. It was written without the repository in view: it assumes PostgreSQL,
Python/FastAPI and Axum services, authentication and deployment. This audit checks each of its
requirements against the code as of `main` b504517 and classifies it:

- **Done**: the behaviour exists and is tested (file named).
- **Partial**: some of it exists; what is missing is said.
- **Missing**: nothing yet.
- **Conflicts**: contradicts an accepted ADR; ADR-0036 says what we do instead.
- **Not applicable**: the requirement assumes something the app does not have.

ADR-0036 records which parts are adopted and the order. The spec is a source of UX ideas, not a
contract: where it and an ADR disagree, the ADR wins until a new ADR changes it. Rows that a
stage of ROADMAP Phase 6 has since changed say so ("stage N"); the rest describe b504517.

## Architecture (spec §3, §16, §20)

| Requirement | Status | Evidence / note |
|---|---|---|
| Canonical investigation data, one source of truth | Done, differently | Case folders of JSON (`crates/ct-service/src/cases.rs`, ADR-0013); trace results as the engine returned them; chain data in the SQLite cache (`ct-store`). |
| PostgreSQL, migrations | Conflicts | ADR-0001/0004/0013: no server, disposable cache, cases as files. Case files carry `format` and `version`, which serve as the migration mechanism. |
| Python/FastAPI, Axum services, SSE | Conflicts | ADR-0010: one `AppService`, two front doors (Tauri `invoke` and `chaintrail serve`); progress is the `trace_progress` event. |
| Authentication, permissions, deployment | Not applicable | Single-user desktop app; `serve` is localhost with a per-run token (ADR-0010). |
| Zustand / TanStack Query | Not applicable | Plain React state and `api/client.ts`; adding a state library needs a demonstrated need (the spec itself says so). |
| No arbitrary wallet ceiling; subgraph loading | Conflicts in scale | ADR-0004: traces fetch on demand, so a case holds traces, not an indexed chain. Budgets (hops, addresses, history) are visible and partial results flagged (`partialNotes`). |
| Benchmarks at 100k wallets / 1M records | Not applicable | Nothing in the app holds that many; the existing check is a 1,663-address trace under 0.5 s per interaction (ROADMAP Phase 3, `e2e/graph.e2e.mjs`). |
| Exact amounts, network-qualified identities | Done | `u128` base units, decimal strings in views, BigInt in the UI (`lib/format.ts`); every view carries its `chain`. |
| Provenance of every record | Done | `TraceData` (app version, source, cache use, chain tip, label digests) on every trace (ADR-0013); evidence recordings (`evidence.rs`, ADR-0016). |

## Navigation (spec §4)

| Requirement | Status | Evidence / note |
|---|---|---|
| Consistent primary navigation | Done | Top bar nav: Trace, Cases, Labels, Glossary, Settings (`App.tsx`); it takes a second line in a narrow window (stage 6). No left nav: not adopted, five sections fit the bar (ADR-0036). |
| Persistent top bar with current investigation | Done (stage 6) | Current case named in the top bar (`App.tsx`, `lib/cases.ts`); save status for every case write (stage 1, `lib/saveStatus.ts`); a count of running traces and checks leading to the strip, and "Shortcuts" (stage 6, `TaskStrip.tsx`, `Shortcuts.tsx`). Help is the glossary and the shortcut sheet; there is no manual in the app. |
| Breadcrumbs | Done (stage 3) | Cases / case / saved trace on case pages (`Breadcrumbs` in `bits.tsx`). Live trace pages are reached from the top bar, not a hierarchy. |
| App-level back/forward preserving state | Done | Hash routes (`lib/route.ts`); the trace board keeps its view state in the history entry (`TraceBoard.tsx` `ViewState`); Back reuses the trace (6 most recent kept in memory). |
| Global search (address, tx) with network | Done (stage 3) | Ctrl+K (⌘K) to the top bar search: an id is looked up on its chain as before (`resolve`); any text searches the cases' titles, notes, saved traces, findings and bookmarks, and an id also the data of saved traces (`cases/search.rs`, `Search.tsx`). Each result names its case, place and chain. Recent items are on the start page (stage 1). |
| Same string on two networks kept apart | Done | `resolve` returns the chain; EVM addresses show "other EVM chains" links (`components/account.tsx`). |

## Workspace (spec §5)

| Requirement | Status | Evidence / note |
|---|---|---|
| Five-region layout (top, left, canvas, right context, bottom activity) | Done (stage 6), without the left region | Trace board: form, graph, leads, details panel (`TraceBoard.tsx`, `DetailsPanel.tsx`); the results panel is resized and hidden from the bar beside it, the details from the bar under them (`Splitter.tsx`); running work is a strip at the bottom of every page (`TaskStrip.tsx`). |
| Right panel by selected object | Done | Details panel for addresses, transactions, leads, groups, with claims and evidence (`DetailsPanel.tsx`). |
| Persist selection, filters, expansion | Partial | `ViewState` {lead, hideBp, simplify, expanded, view (graph or route), camera (zoom and pan, `lib/camera.ts`)} kept in history and in saved traces (`view_state`, `SaveToCase.tsx`, `CaseTraceView.tsx`). Not kept: dragged positions, scroll. The last trace opened in a case is kept (stage 1, `workspace.json`). |
| Restore last workspace on reopen | Partial (stage 1) | Offered, not done by itself: the start page lists what was recently opened and names the current case, and the case page's "Pick up where you left off" opens the last trace as it was left (`workspace.json`). The board's layout is remembered (stage 6). A trace that was running does not survive the window (ADR-0036 point 4). |
| Reset view without deleting data | Done | "Lay out again" button (`TraceBoard.tsx`). |
| Layout preferences remembered | Done (stage 6) | The results panel's width, hidden or shown, and the details' share (`lib/layout.ts`); the legend open or closed (`Legend.tsx`); Standard or Advanced; the report's parts. All in local storage, per window. |

## Investigation memory (spec §6)

| Requirement | Status | Evidence / note |
|---|---|---|
| Notebook per investigation | Partial | Case notes, a note per saved trace, notes on addresses and transactions, with a conflict check (`cases.rs` `Annotation`, `CaseNotes.tsx`); earlier versions kept and restorable (stage 2). Plain text; links to objects through findings. Single user, so no author. |
| Structured findings (observation vs assessment, confidence, limitations, links) | Done (stage 2) | `cases/memory.rs` `Finding`, `CaseMemory.tsx`: the observation and its linked records apart from the assessment, which is labelled as the investigator's in the app and the case PDF; confidence is the investigator's, never computed. |
| Bookmarks | Done (stage 2) | A named pin on an address, transaction, saved trace, lead or finding (`cases/memory.rs` `Bookmark`). |
| Saved named workspace states | Partial | Each saved trace keeps its own screen state; no named states. |
| Activity history | Done (stage 2) | `activity.jsonl` per case, append-only, meaningful actions only (`cases/activity.rs`); listed and filtered on the case page. |
| Resume investigation | Done (stage 1) | "Pick up where you left off" on the case page: last trace open, as it was left (`workspace.json`), incomplete traces, open questions in findings (stage 2). |
| Side-by-side comparison | Missing | |

## Information design and help (spec §7)

| Requirement | Status | Evidence / note |
|---|---|---|
| Plain language first, detail on request | Done | `describeClaim` headline + evidence list; `<details>` for limits and method text in trace forms; route timeline collapsed past 6 steps. |
| Technical level (provider, fetch time, rule ids) | Done (stage 4b) | Advanced view (`lib/level.ts`, the switch in the top bar; `components/Advanced.tsx`): rule ids in "Why am I seeing this?" and the glossary, raw fields of a lead, flow or point, the data record on every trace, the data source and time received under looked-up pages. Lookups have no recorded fetch time (the time shown is when the window received the answer). |
| Glossary and tooltips | Done (stage 4b) | `views/GlossaryView.tsx` (`#/glossary`, `#/glossary/<word>`) from `lib/glossary.ts`; `components/Term.tsx` puts its words in the details, lead and accounting headings, legend, verification, case headings and a transaction's page: short meaning on hover, opened in place when pressed, linked to the entry. Not inside buttons, links, labels or list options. |
| "Why am I seeing this?" | Done (stage 4a) | `components/Why.tsx` under every verdict (leads, flows, labels, a transaction's page): the rule and its thresholds from the engine's own list (`ct_trace::rules` → `lib/rules.json`), what it found, the records it rests on, what it does not establish. |

## Guided workflow (spec §8)

| Requirement | Status | Evidence / note |
|---|---|---|
| Start from address or tx, network detected | Done | `resolve`; trace forms per chain. |
| Direction (incoming/outgoing) | Done | Forward and backward traces. "Both" is two traces. |
| Scope: depth, limits, thresholds, asset | Done | Hops, address budget, history limit, minimum, token, allocation rule (`lib/accountForm.ts`, `TraceView.tsx`) with explanations. Date range: missing (as-of block exists). |
| Review step | Missing | Non-default limits are listed on the result; no review before start. |
| Progress, stop, partial results | Done | Live progress against the budget, Stop, partial flagged on screen and in exports. |
| Background tasks surviving navigation | Done (stage 6) | A trace or a facts check goes on when its page is left, because each is listed on every page with a Stop (`lib/tasks.ts`, `TaskStrip.tsx`; ADR-0036 point 4). At most three at once; closing or reloading the window stops them. |
| Expand a node (continue) | Done | Continue a trace from a lead with its traced share (ROADMAP Phase 3). |
| Limits visible, nothing silently omitted | Done | Hidden small flows noted with amounts; budget leads; "not followed" reasons. |

## Visual analysis (spec §9, §11)

| Requirement | Status | Evidence / note |
|---|---|---|
| 2D graph: directed, labelled, deterministic, keyboard, export | Done | Cytoscape, left to right by time, stable layout, PNG export, keyboard (`GraphCanvas.tsx`, ADR-0011). |
| Path isolation, highlight | Done | Selected lead's path highlighted. |
| 3D Explore | Missing; not adopted | ADR-0036. |
| Flow trace (ordered steps of a path) | Done (stage 4c) | The Route tab beside the graph (`components/RouteView.tsx`, `lib/routeTable.ts`): the selected lead's route as a table, one row per transfer in the order the funds moved, each amount said to be an on-chain fact or an allocation, with a notice where that changes ("not the same coins"). `RouteTimeline` in the details panel stays as the short form and opens it. |
| Timeline / playback | Partial | The Route tab orders a lead's transfers by hop and time and points out a long wait at a sender. No time axis, no playback. |
| Shared selection between views | Done (stage 4c) | Graph and Route share one selection (`TraceBoard.tsx`): a row chosen is the selected line of the graph (drawn if it was hidden as a small flow), a line chosen marks its rows; the details panel follows either. The graph stays in place behind the table (browser check: unmoved on coming back). |
| Observed vs inferred styles, not colour alone | Done | Shapes, borders, dashed outline for inferred (`Legend.tsx`, `bits.tsx` `Basis`). |
| Cross-chain relationship classes | Done (stage 4c) | Bridge records as facts with the destination from labels; arrivals and finalizations (ADR-0025–0033); shown on leads (`lib/bridge.ts`) and drawn on the graph (`lib/cross.ts`): a dash-dot line from the bridge to a point "on another chain", its ending, label, point fill and legend line saying which of four statuses it has (arrived, recorded, not delivered, recipient not known); details in `components/CrossDetails.tsx`. No link is drawn from a guess: a transfer whose record names no single recipient leads to "Recipient not known". |

## Intelligence (spec §12)

| Requirement | Status | Evidence / note |
|---|---|---|
| Risk scores | Not adopted | No calibrated data (error rates are being measured, ADR-0035); sanctions exposure and labelled exposure are shown as facts about labels. |
| Relationship discovery | Partial | Heuristics: CoinJoin, change, services, clusters (`ct-heuristics`), each with evidence and confidence. |
| AI assistant | Not adopted | Needs a paid API or a heavy local model (ADR-0001). |

## Evidence and reports (spec §13, §14)

| Requirement | Status | Evidence / note |
|---|---|---|
| Evidence records with provenance | Done | Evidence recordings per trace, kept in the case (`*.evidence.json`), "Verify facts" against independent sources (ADR-0016). |
| Hash of preserved material, no false verification claim | Done | Label pack SHA3-256; verification states proved/agreed/not verified/wrong. |
| Finding-to-evidence links | Done (stage 2) | A finding links addresses, transactions, saved traces and leads; links to what left the case stay listed, marked; the case PDF lists them with full ids. |
| Completeness checker before a report | Done (stage 5) | "Report…" on a case runs a check first (`lib/caseChecks.ts`): traces unreadable, incomplete, without a record or without a full recorded check of their facts; findings without records, with records gone, without text; notes no saved trace shows. It lists and links; it stops nothing and leaves nothing out, and the report prints it as "Limits of this report". |
| PDF report, JSON | Done | ADR-0014 (`lib/report.ts`, `lib/pdf.ts`); JSON, CSV, PNG exports. |
| Section selection, HTML, DOCX | Done (stage 5), DOCX not adopted | Nine parts of a case report can be left out; the report and the activity log say which. HTML is written from the same blocks as the PDF (`lib/html.ts`): one file, text escaped, no script, nothing loaded. A "Method" part lists the rules behind the report's verdicts. |

## Background, recovery, undo (spec §15, §19)

| Requirement | Status | Evidence / note |
|---|---|---|
| Task manager | Done (stage 6) | The strip at the bottom of the window: what runs, its progress, Stop; what ended unseen, how, Open or Dismiss (`TaskStrip.tsx`). Not a history: nothing in it outlives the window. |
| Crash safety of user work | Done | Atomic writes with sync and `case.json.bak` (`fsutil.rs`, `cases.rs`). |
| Undo for notes and edits | Partial | Conflict check; earlier versions of notes and findings kept in the activity log and restorable (stage 2); a removed finding can be added again. No general undo. |
| Confirm destructive actions | Done | Case delete asks and suggests export (`CaseView.tsx`). |
| Clear errors with what to do | Done | `ErrorBox` and service error kinds (`ct-service/src/error.rs`). |

## Accessibility (spec §17, §18)

| Requirement | Status | Evidence / note |
|---|---|---|
| Keyboard, focus, contrast | Done | Third/fifth UI audits (ROADMAP Phase 3); e2e checks. Design pass after stage 6: an automated WCAG 2.1 AA audit of every page in light and dark finds nothing; one main region, one banner, a skip link, one h1 and no skipped heading level, kept by `e2e/layout.e2e.mjs`. |
| Reduced motion | Done (stage 6) | With the system setting on nothing glides, fades or sweeps: the styles' rule reaches `::before` and `::after` too, the running trace's bar is left out, the graph's highlights do not fade (`GraphCanvas.tsx`, `lib/graph.ts`). A browser check finds no animation or transition left. |
| Standard / advanced mode | Done (stage 4b) | A switch (`role="switch"`) in the top bar, remembered per window; changes only what is shown (browser check: leads, accounting and graph identical in both). |
| Shortcut help | Done (stage 6) | "Shortcuts" in the top bar and Ctrl+/ (`Shortcuts.tsx`, the list in `lib/shortcuts.ts`): every key the app handles, by where it acts. |
| Dark navy forensic theme | Partly, by the system setting | The app follows the system's light or dark setting with a navy dark palette (`styles.css`); both pass the contrast audit. No separate switch in the app. |

## Summary

The app already meets the spec's hardest requirements, the ones about accuracy: facts, inferences
and labels kept apart, provenance on every trace, independent verification, partial results
flagged, exact amounts. What it lacks is the **memory around the traces**: resume, structured
findings, bookmarks, activity, search across a case, and a few views (flow, completeness check).
Those fit the existing case files without any architectural change. The spec's server stack,
scale targets, 3D view, risk scores and assistant conflict with ADR-0001/0004 or with the
accuracy rules and are not adopted (ADR-0036).

**Since the audit.** Stages 1 to 6 of ADR-0036 added what the summary lists; each row above names
the stage that settled it. Still partial or missing after the last stage, by choice or for later:
named workspace states, side-by-side comparison, a review step before a trace starts, a time axis
with playback, general undo, and restoring the last workspace without being asked.
