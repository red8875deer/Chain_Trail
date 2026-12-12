# 0041: The story view: a trace in plain words, first for newcomers

**Status:** Proposed (2026-12-11)

## Context
The owner's goal (2026-12-11): anyone should be able to trace Bitcoin, Ethereum and Tron funds to
the exchange they reach, without reading long ids and decimals or following explorers by hand.
User friendliness and accuracy matter equally. Of the five design directions shown to the owner
(money river, timeline, guided story, dense investigator board, 3D), the guided story was
chosen as the first thing a newcomer sees.

The trace board today opens on a graph, and the Route tab lists the selected lead's transfers as
a table. Both are exact, but both expect the reader to know what a hop, a lead or an output is.
"Why am I seeing this?" (ADR-0036 stage 4a), the glossary (4b) and the route table (4c) already
hold the words and the facts a plain account needs.

## Decision
1. **A third view of the board, "Story".** Beside Graph and Route, sharing their selected lead.
   It is shown first at the Standard level (and, by point 10, with only the river beside it) and
   the graph first at the Advanced level; a choice
   made on a trace is kept with it as before (`ViewState.view`).
2. **Written from the report only.** `lib/story.ts` turns the same records the other views use
   (`Trace`, `routeTable`, the lead's claim) into sentences. It works nothing out that the report
   does not say: amounts, times, roles and how each amount is known come from the route table
   (`isAllocated`, `isCertain`); outcomes from the leads' kinds and labels. A pure function,
   tested on the recorded traces.
3. **The short answer first.** Where the traced funds ended up, largest share first, grouped by
   what the end is: addresses labelled as an exchange or other service, a mixer, a sanctioned or
   criminal address, funds still held, ends not followed further, fees and small branches. A
   label is named as a label ("an address labelled Binance, an exchange"), never as an owner.
   The shares add up to the traced amount, as the board's accounting does.
4. **Then the route to the chosen end, step by step.** One step per transfer of the route table,
   in the order the funds moved. Transfers that follow each other within an hour are told as one
   step ("moved through 3 addresses in 34 minutes") with each transfer listed under it; a rest of
   30 days or more (`LONG_GAP`, as the route table) is its own sentence. The hour is a way of
   telling, not a heuristic: it decides no verdict and is stated in the step. Every step carries
   how it is known: an on-chain fact, or the share counted under the allocation rule (not the same
   coins), or a likely change output (inferred, with its confidence). The last step is the end:
   its kind, what it means and what can be done next (the same explanation and "trace onward" as
   the details panel).
5. **What is known and what is not.** Beside the steps: the facts the route rests on, and what it
   does not establish (who controls an unlabelled address; that amounts after mixing are the same
   coins; what happened after an exchange deposit, which only the exchange's records show).
6. **Out of scope here:** keyless first runs and error rates shown in the app (other work), and
   any change to the engine or the report.
7. **The money river (added after the owner chose it from the design directions).** A "River" tab
   after Story: the trace's graph drawn as bands as wide as the share of the traced amount they
   carry (each line's seed equivalent, as the graph's line widths), one column per hop, the money
   flowing left to right (a backward trace puts the start on the right). It is a layout of the
   graph the board already has (`lib/river.ts`, drawn by `components/RiverView.tsx`); no amount is
   worked out anew. To stay readable, points under 1% of the traced amount (`RIVER_MIN_BP`) and
   past the 8 largest of a column (`RIVER_MAX_PER_COLUMN`) are drawn together as "Smaller flows",
   and lines back to an earlier column are not drawn; the view says how many of each, and that the
   Graph and Route show them. Where any lead is an allocation (after mixing or a swap) it says the
   widths there are the rule's shares, not the same coins. A point where a lead ends is a button
   that chooses the lead; the chosen lead's way is drawn in amber. These two limits are a way of
   drawing, not heuristics: they decide no verdict.
8. **The timeline (direction B of the design directions).** A "Timeline" tab after Route: when
   the money moved on the chosen lead's route (`lib/timeline.ts`, drawn by
   `components/TimelineView.tsx`). Made from the route table, so it shows the same transfers: one
   lane per point in the order the funds reached it, a bar from the funds' arrival to their
   departure on this route, a mark per transfer at its time (a button selecting the transfer, as
   in the Route table). Time is not to scale: the room between two moments grows with the square
   root of the time between them, so moves minutes apart stay apart beside a wait of weeks; the
   view says so, each wait of a day or more (`TIMELINE_GAP_SAID`) is written on the axis, and
   every date is exact. It states only times and lengths, never what a pace suggests (a quick
   move or a long rest is no verdict here). Transfers without a time are counted, not drawn.
9. **The investigator board (direction D, Advanced level).** The graph with the route table or the
   timeline under it, both at once, chosen from the graph's tools ("Under the graph") and resized
   by a bar (keyboard as the other bars); a transfer chosen in either is the graph's selection.
   Kept with the board's layout (`lib/layout.ts`: `under`, `underSize`). The Standard level does
   not offer it. Taken from the design's dense board: its other parts already exist (the search
   and Ctrl+K, the details panel as inspector, findings as the evidence tray, the running-work
   strip, the dark palette); a minimap and drag-to-finding are left for later.
10. **Two views at the Standard level (the owner's choice).** The Standard level shows only the
    Story and River tabs; Graph, Route and Timeline are Advanced views (`levelViews` in
    `lib/boardView.ts`). A view chosen at Advanced is kept and shown again when Advanced is
    switched back on; meanwhile the story is shown (`shownView`). The story's "see every transfer
    in the Route table" is offered only at Advanced. The graph stays loaded behind, so the
    leads, the accounting and the graph are unchanged by the switch.

## Consequences
- The newcomer's first screen is sentences with amounts rounded for reading and exact on hover;
  the exact figures stay in Route, details and reports.
- A new kind of lead or role needs a sentence in `lib/story.ts`; its tests fail on an unknown one.
- Browser checks cover the tab, the default per level and the shared selection; the river's
  checks that every point and line is drawn once or counted are unit tests on the recorded traces.
