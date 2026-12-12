// The results of a trace, for every chain: the graph with its notice and tools (or, in its
// place, the selected lead's route as a table), the details of what is selected, the leads,
// the accounting and the exports. The trace pages (Bitcoin and
// Ethereum/Tron) own the form and the running trace; they hand a finished trace here as the
// model (lib/model.ts).

import { type CSSProperties, type KeyboardEvent, type ReactNode, useCallback, useContext, useEffect, useId, useMemo, useRef, useState } from "react";
import { isMock, startTrace } from "../api/client";
import type { TraceProgress, Verification, VerifyRequest } from "../api/types";
import { exportCsv, exportJson, exportPng, partialNotes } from "../lib/export";
import { buildDisplay, defaultMinShareBp, displayPath, findNodes, isGroupId, leadPath, leadSpine, nodeForLead, routeToNode } from "../lib/graph";
import { CHAIN_NAMES } from "../lib/assets";
import { formatInt, shortId } from "../lib/format";
import {
  DETAILS_DEFAULT,
  DETAILS_MAX,
  DETAILS_MIN,
  DETAILS_STEP,
  type Layout,
  SIDE_MAX,
  SIDE_MIN,
  SIDE_STEP,
  UNDER_DEFAULT,
  UNDER_MAX,
  UNDER_MIN,
  UNDER_STEP,
  type UnderView,
  clampDetails,
  clampSide,
  clampUnder,
  defaultSide,
  useLayout,
} from "../lib/layout";
import type { Trace } from "../lib/model";
import type { TraceContext } from "../lib/report";
import { type BoardView, levelViews, loadBoardView, openingView, parseBoardView, shownView, storeBoardView } from "../lib/boardView";
import { loadLevel, useAdvanced } from "../lib/level";
import { routeLines } from "../lib/routeTable";
import { type Task, tasks } from "../lib/tasks";
import { verdict } from "../lib/verification";
import { DataRecord } from "./Advanced";
import { ErrorBox } from "./bits";
import { CaseContext } from "./CaseNotes";
import { DetailsPanel } from "./DetailsPanel";
import { type GraphControls, GraphCanvas, type Selection } from "./GraphCanvas";
import { LeadsPanel } from "./LeadsPanel";
import { Legend } from "./Legend";
import { RouteView } from "./RouteView";
import { RiverView } from "./RiverView";
import { StoryView } from "./StoryView";
import { TimelineView } from "./TimelineView";
import { type Saveable, SaveToCase } from "./SaveToCase";
import { Splitter } from "./Splitter";
import { Glossed } from "./Term";
import { VerifyPanel } from "./VerifyPanel";

/** What the investigator had on screen for a trace, kept in its history entry. */
export interface ViewState {
  lead: number | null;
  hideBp: number;
  simplify: boolean;
  expanded: string[];
  /** The story, the graph, or the selected lead's route as a table (absent in states kept before it existed: the graph). */
  view?: BoardView;
}

export type { BoardView };

export function savedViewState(): ViewState | null {
  return (history.state as { ui?: ViewState } | null)?.ui ?? null;
}


/** Graphs with more addresses than this show "Arranging…" before a redraw. */
const BIG_VIEW = 300;

const keys = new WeakMap<Trace, number>();
let nextKey = 0;
function traceKey(t: Trace): number {
  let k = keys.get(t);
  if (k === undefined) {
    k = ++nextKey;
    keys.set(t, k);
  }
  return k;
}

export function TraceBoard(props: {
  trace: Trace | null;
  running: boolean;
  /** The canvas before any result (the start screen, with any error). */
  canvasEmpty: ReactNode;
  /** The canvas while a trace runs (progress and Stop). */
  canvasRunning: ReactNode;
  error: unknown;
  /** What was on screen for this trace before (Back, Forward, reload). */
  restore: ViewState | null;
  /** Trace again with a lower minimum branch size. */
  onLowerMinimum?: () => void;
  /** The trace on screen as it can be saved into a case (live traces only). */
  save?: Saveable | null;
  /** Shown above the leads (a saved trace's record, say). */
  header?: ReactNode;
  /** For the PDF report: the saved trace's case title, note and when it was saved. */
  report?: TraceContext;
  /** A saved trace: verify the facts kept with it in its case (a live trace uses its own). */
  verifyTarget?: VerifyRequest | null;
  /** Told what is on screen whenever it changes (a saved trace keeps it as the case's workspace). */
  onViewState?: (s: ViewState) => void;
  /** A lead to select on opening, whatever was on screen before (a link to it). */
  focusLead?: number | null;
}) {
  const { trace, running } = props;
  const [layout, setLayout] = useLayout();
  const side = useId();
  // A new trace starts its board afresh (selection, slider, groups), from `restore` if any.
  if (trace && !running) return <Board key={traceKey(trace)} {...props} trace={trace} />;
  return (
    <div className={`board${layout.sideHidden ? " side-hidden" : ""}`} style={boardStyle(layout)}>
      <div className="canvas-wrap">
        {!running && props.canvasEmpty}
        {running && props.canvasRunning}
      </div>
      <div className="board-rail">
        <SideToggle hidden={layout.sideHidden} controls={side} onToggle={() => setLayout({ sideHidden: !layout.sideHidden })} />
      </div>
      <aside id={side} className="side" aria-label="Results">
        <div className="side-scroll" tabIndex={-1}>
          <p className="muted small">Results appear here: where the funds went, how much, and how sure we are.</p>
        </div>
      </aside>
    </div>
  );
}

/** The board's sizes as the styles read them (ADR-0036 stage 6). */
function boardStyle(layout: Layout): CSSProperties {
  return { ...(layout.side !== null ? { "--side": `${layout.side}px` } : {}), "--details": `${layout.details}%`, "--under": `${layout.underSize}%` } as CSSProperties;
}

/** Hides or shows the results panel, from the bar between it and the graph. `held`: the
 * panel says something that has to be read, and stays open until that is gone. */
function SideToggle({ hidden, controls, onToggle, what, held }: { hidden: boolean; controls: string; onToggle: () => void; what?: string; held?: boolean }) {
  return (
    <button
      type="button"
      className="rail-toggle"
      aria-expanded={!hidden}
      aria-controls={controls}
      aria-disabled={held || undefined}
      title={
        held
          ? "The results panel stays open while it says something to read first (an error, or facts found wrong)"
          : hidden
            ? "Show the results panel again"
            : "Hide the results panel: the graph takes the whole width"
      }
      onClick={held ? undefined : onToggle}
    >
      <span aria-hidden="true">{hidden ? "‹" : "›"}</span>
      {hidden ? <span className="rail-text">Show results{what ? ` (${what})` : ""}</span> : <span className="sr-only">Hide the results panel</span>}
    </button>
  );
}

function Board({
  trace,
  error,
  restore,
  onLowerMinimum,
  save,
  header,
  report,
  verifyTarget,
  onViewState,
  focusLead,
}: {
  trace: Trace;
  error: unknown;
  restore: ViewState | null;
  onLowerMinimum?: () => void;
  save?: Saveable | null;
  header?: ReactNode;
  report?: TraceContext;
  verifyTarget?: VerifyRequest | null;
  onViewState?: (s: ViewState) => void;
  focusLead?: number | null;
}) {
  // The case open on this page: its notes on addresses and transactions this trace shows go
  // into the PDF report (and, for a saved trace, the case notes).
  const caseCtx = useContext(CaseContext);
  const initial = useMemo(() => {
    const opened = openingState();
    if (focusLead !== null && focusLead !== undefined && focusLead < trace.leads.length) opened.lead = focusLead;
    return opened;
    // Once per trace (the board is keyed by it).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  function openingState() {
    if (restore)
      return {
        hideBp: restore.hideBp,
        simplify: restore.simplify,
        expanded: new Set(restore.expanded),
        lead: restore.lead !== null && restore.lead < trace.leads.length ? restore.lead : null,
        view: parseBoardView(restore.view) ?? ("graph" as const),
      };
    // Show the strongest result at once: the largest endpoint, else the largest branch.
    const first = trace.leads.findIndex((l) => l.kind.kind !== "unexplored");
    return {
      hideBp: defaultMinShareBp(trace),
      simplify: true,
      expanded: new Set<string>(),
      lead: first >= 0 ? first : trace.leads.length > 0 ? 0 : null,
      // The view chosen last, else the story at the Standard level and the graph at Advanced (ADR-0041).
      view: openingView(loadLevel(), loadBoardView()),
    };
  }
  /** Where the last export went ("Saved to …"). */
  const [saved, setSaved] = useState("");
  // "Verify facts" (ADR-0016): every fact the trace read, checked against independent sources.
  const target: VerifyRequest | null =
    verifyTarget ??
    (trace.source.view.data?.evidence
      ? { evidence: trace.source.view.data.evidence }
      : // Demo mode: recorded traces predate kept evidence; the demo answer says nothing was checked.
        isMock
        ? { evidence: "demo" }
        : null);
  const [verification, setVerification] = useState<Verification | null>(null);
  const [verifying, setVerifying] = useState<{ progress: TraceProgress | null; stop: () => void } | null>(null);
  const [verifyError, setVerifyError] = useState<unknown>(null);
  // The check goes on when this page is left (ADR-0036 stage 6): it is listed in the strip at
  // the bottom of the window, and coming back joins it or finds how it ended. The demo's
  // target is the same for every trace, so the trace itself is part of what names the check.
  const checkKey = target ? `verify_trace:${JSON.stringify(target)}:${trace.chain}:${trace.direction}:${trace.seed}` : null;
  const watching = useRef<(() => void) | null>(null);
  const follow = (t: Task<Verification>) => {
    setVerifying({ progress: t.progress(), stop: t.stop });
    const unwatch = t.watch((p) => setVerifying((v) => (v ? { ...v, progress: p } : v)));
    watching.current = unwatch;
    // Only the page still showing this check takes its outcome.
    const mine = () => watching.current === unwatch;
    t.result.then(
      (v) => {
        if (!mine()) return;
        setVerification(v);
        setVerifying(null);
      },
      (e: unknown) => {
        if (!mine()) return;
        setVerifyError(e);
        setVerifying(null);
      },
    );
  };
  const verify = () => {
    if (!target || !checkKey || verifying) return;
    setVerifyError(null);
    try {
      follow(
        tasks.start<Verification>({
          key: checkKey,
          kind: "verify",
          title: `Facts of ${trace.direction === "backward" ? "backward" : "forward"} from ${shortId(trace.seed)}, ${CHAIN_NAMES[trace.chain]}`,
          href: window.location.hash || "#/",
          run: (onProgress) => startTrace("verify_trace", target, onProgress),
          // The verdict says it where the check was stopped: it is then not a full check.
          summary: (v) => verdict(v).title,
        }),
      );
    } catch (e) {
      // As many traces or checks as may run at once are running.
      setVerifyError(e);
    }
  };
  useEffect(() => {
    if (!checkKey) return;
    const kept = tasks.take<Verification>(checkKey);
    if (kept && "error" in kept) setVerifyError(kept.error);
    else if (kept) setVerification(kept.value);
    else {
      const running = tasks.find<Verification>(checkKey);
      if (running) follow(running);
    }
    return () => {
      watching.current?.();
      watching.current = null;
    };
    // Once per trace (the board is keyed by it).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [checkKey]);
  // Where things are drawn (ADR-0036 stage 6): the results panel's width, whether it is shown,
  // and the share of it the details take. Kept for the next trace and the next visit.
  const [layout, setLayout] = useLayout();
  const sideId = useId();
  const boardRef = useRef<HTMLDivElement>(null);
  const sideRef = useRef<HTMLElement>(null);
  const detailsRef = useRef<HTMLDivElement>(null);
  /** The details of the selection take the whole side panel (the list is hidden). */
  const [detailsFull, setDetailsFull] = useState(false);
  const [selectedLead, setSelectedLead] = useState<number | null>(initial.lead);
  // What is selected: a point or a line of the graph. A line chosen in the route table is
  // named by its own id even when the graph draws it combined with others.
  const [selection, setSelection] = useState<Selection>(null);
  // The view chosen, and the one shown: the Standard level has only the story and the river.
  const [chosenView, setView] = useState<BoardView>(initial.view);
  const tabs = useId();
  const underId = useId();
  const advanced = useAdvanced();
  const views = levelViews(advanced ? "advanced" : "standard");
  const view = shownView(advanced ? "advanced" : "standard", chosenView);
  const wrapRef = useRef<HTMLDivElement>(null);
  const [hideBp, setHideBp] = useState(initial.hideBp);
  // The slider moves freely; the graph follows once it settles (each change re-lays out).
  const [sliderBp, setSliderBp] = useState(initial.hideBp);
  // Redrawing a big graph blocks the page for a moment: say so first, then do it.
  const [busy, setBusy] = useState(false);
  const bigRef = useRef(false);
  bigRef.current = trace.graph.nodes.length > BIG_VIEW;
  const heavy = useCallback((apply: () => void) => {
    if (!bigRef.current) return apply();
    setBusy(true);
    requestAnimationFrame(() =>
      setTimeout(() => {
        apply();
        setBusy(false);
      }, 0),
    );
  }, []);
  useEffect(() => setSliderBp(hideBp), [hideBp]);
  useEffect(() => {
    if (sliderBp === hideBp) return;
    const t = setTimeout(() => heavy(() => setHideBp(sliderBp)), 250);
    return () => clearTimeout(t);
  }, [sliderBp, hideBp, heavy]);
  const [simplify, setSimplify] = useState(initial.simplify);
  /** The checkbox follows the click at once; the graph follows `simplify`. */
  const [simplifyBox, setSimplifyBox] = useState(initial.simplify);
  useEffect(() => setSimplifyBox(simplify), [simplify]);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(initial.expanded);
  const [noteClosed, setNoteClosed] = useState(false);
  /** Nodes to bring into view after the graph changes (e.g. an opened group). */
  const [viewTarget, setViewTarget] = useState<{ ids: string[] } | null>(null);
  /** Nodes found with "Find in graph", drawn with their route from the start. */
  const [found, setFound] = useState<{ nodes: ReadonlySet<string>; edges: ReadonlySet<string> }>({
    nodes: new Set(),
    edges: new Set(),
  });
  const [findText, setFindText] = useState("");
  const [findNote, setFindNote] = useState("");
  const findIndex = useRef<{ q: string; i: number }>({ q: "", i: 0 });
  const controls = useRef<GraphControls | null>(null);

  const onViewStateRef = useRef(onViewState);
  onViewStateRef.current = onViewState;
  // Keep what is on screen in this trace's history entry, for Back and Forward.
  useEffect(() => {
    const t = setTimeout(() => {
      const ui: ViewState = { lead: selectedLead, hideBp, simplify, expanded: [...expanded], view: chosenView };
      history.replaceState({ ...((history.state as object | null) ?? {}), ui }, "", window.location.href);
      onViewStateRef.current?.(ui);
    }, 300);
    return () => clearTimeout(t);
  }, [selectedLead, hideBp, simplify, expanded, chosenView]);

  const partial = partialNotes(trace);
  const exporting = (p: Promise<string> | null) => {
    if (!p) {
      setSaved("There is no graph to save at the current setting.");
      return;
    }
    setSaved("Saving…");
    p.then(setSaved, (e: unknown) => setSaved(`Not saved: ${e instanceof Error ? e.message : String(e)}`));
  };

  // What is drawn: small flows hidden, small branches grouped. The main route to every lead
  // selected so far is revealed and stays revealed, so selecting leads does not reshuffle
  // the graph (it only changes when a route that was hidden has to be drawn).
  const reportPath = useMemo(() => (selectedLead !== null ? leadPath(trace, selectedLead) : null), [trace, selectedLead]);
  const revealedRef = useRef<{ nodes: Set<string>; edges: Set<string> }>({ nodes: new Set(), edges: new Set() });
  // The lead whose every route is drawn, not only its main one: a row of its route table was
  // chosen whose line the graph was hiding as a small flow.
  const [wholeRoute, setWholeRoute] = useState<number | null>(null);
  const revealed = useMemo(() => {
    let r = revealedRef.current;
    if (selectedLead !== null) {
      const s = wholeRoute === selectedLead ? routeLines(trace, selectedLead) : leadSpine(trace, selectedLead);
      const missing = [...s.nodes].some((n) => !r.nodes.has(n)) || [...s.edges].some((e) => !r.edges.has(e));
      if (missing) r = { nodes: new Set([...r.nodes, ...s.nodes]), edges: new Set([...r.edges, ...s.edges]) };
    }
    revealedRef.current = r;
    return r;
  }, [trace, selectedLead, wholeRoute]);
  const display = useMemo(
    () =>
      buildDisplay(trace, {
        minShareBp: hideBp,
        simplify,
        expanded,
        keep: found.nodes.size ? new Set([...revealed.nodes, ...found.nodes]) : revealed.nodes,
        keepEdges: found.edges.size ? new Set([...revealed.edges, ...found.edges]) : revealed.edges,
      }),
    [trace, hideBp, simplify, expanded, revealed, found],
  );
  const path = useMemo(() => (reportPath ? displayPath(display, reportPath) : null), [display, reportPath]);
  const focusId = useMemo(() => {
    if (selectedLead === null) return null;
    const n = nodeForLead(trace, selectedLead);
    return n ? (display.nodeOf.get(n.id) ?? null) : null;
  }, [trace, display, selectedLead]);
  const expand = (id: string) => {
    const g = display.groups.get(id);
    setExpanded((cur) => new Set([...cur, id]));
    setSelection(null);
    if (g) setViewTarget({ ids: g.members });
  };

  // Find an address or transaction in this trace: draw it with its route and select it.
  // Enter again moves to the next match.
  const find = () => {
    const q = findText.trim();
    const matches = findNodes(trace, q);
    if (matches.length === 0) {
      setFindNote(q.length < 4 ? "Type at least 4 characters." : "Not in this trace.");
      return;
    }
    const i = findIndex.current.q === q ? (findIndex.current.i + 1) % matches.length : 0;
    findIndex.current = { q, i };
    const n = matches[i]!;
    const route = routeToNode(trace, n.id);
    const next = { nodes: new Set([...found.nodes, ...route.nodes]), edges: new Set([...found.edges, ...route.edges]) };
    // Open any group or run of addresses that still stands in for it.
    const open = new Set(expanded);
    for (let k = 0; k < 4; k++) {
      const d = buildDisplay(trace, {
        minShareBp: hideBp,
        simplify,
        expanded: open,
        keep: new Set([...revealed.nodes, ...next.nodes]),
        keepEdges: new Set([...revealed.edges, ...next.edges]),
      });
      const at = d.nodeOf.get(n.id);
      if (!at || !isGroupId(at)) break;
      open.add(at);
    }
    if (open.size !== expanded.size) setExpanded(open);
    setFound(next);
    setSelection({ type: "node", id: n.id });
    setViewTarget({ ids: [n.id] });
    setFindNote(matches.length > 1 ? `${i + 1} of ${matches.length}: Enter for the next` : "");
  };

  // Back to where the trace starts.
  const goToStart = () => {
    const seed = trace.graph.nodes.find((n) => n.seed);
    const id = seed ? (display.nodeOf.get(seed.id) ?? seed.id) : null;
    if (!id) return;
    setSelection({ type: "node", id });
    controls.current?.focus(id);
  };

  // Selecting never toggles off (arrow keys and clicks stay predictable); selecting the
  // chosen lead again brings it back into view. Close or Esc clears it.
  const selectLead = (i: number) => {
    if (i === selectedLead) {
      const n = nodeForLead(trace, i);
      const id = n ? display.nodeOf.get(n.id) : undefined;
      if (id) setViewTarget({ ids: [id] });
    }
    setSelectedLead(i);
    setSelection(null);
  };

  // The selection as each view knows it: the graph by the line it draws (several transfers
  // can be one line), the route table by the transfers themselves.
  const graphSelection: Selection =
    selection?.type === "edge" ? { type: "edge", id: display.edgeOf.get(selection.id) ?? selection.id } : selection;
  const selectedEdges = useMemo(() => {
    if (!selection) return new Set<string>();
    if (selection.type === "edge") return new Set(display.edgeMembers.get(selection.id) ?? [selection.id]);
    // The point a cross-chain link leads to: its links.
    return new Set(trace.graph.edges.filter((e) => e.cross && e.target === selection.id).map((e) => e.id));
  }, [selection, display, trace]);
  // A transfer chosen in the Route table or the timeline.
  const selectEdge = (edge: string) => {
    setSelection({ type: "edge", id: edge });
    // A line the graph is hiding (a flow under the "Hide flows under" share): draw this lead's
    // routes in full, so the line is there on going back to the graph.
    if (!display.edgeOf.has(edge)) setWholeRoute(selectedLead);
  };
  // Advanced level, investigator board (ADR-0041 point 9): the route table or the timeline under the graph.
  const under: UnderView | null = advanced && view === "graph" ? layout.under : null;
  const showView = (v: BoardView) => {
    setView(v);
    storeBoardView(v);
  };
  const onTabKey = (e: KeyboardEvent<HTMLButtonElement>) => {
    const at = views.indexOf(view);
    const next: BoardView | undefined =
      e.key === "ArrowRight"
        ? views[(at + 1) % views.length]
        : e.key === "ArrowLeft"
          ? views[(at + views.length - 1) % views.length]
          : e.key === "Home"
            ? views[0]
            : e.key === "End"
              ? views[views.length - 1]
              : undefined;
    if (!next) return;
    e.preventDefault();
    showView(next);
    document.getElementById(`${tabs}-${next}`)?.focus();
  };

  const account = trace.chain !== "bitcoin";
  const linesNote = account
    ? `Amounts on lines are in the asset of the point they leave (lines out of a swap say their asset); line widths use the share of the traced ${trace.seedAsset.symbol} they stand for.`
    : "Amounts on lines are BTC.";

  // What only the results panel says and has to be read keeps it open whatever the layout
  // says: an error, or a check that found facts wrong ("do not rely on this trace").
  const checked = verification ? verdict(verification) : null;
  const mustShow = Boolean(error || verifyError || checked?.kind === "wrong");
  const sideHidden = layout.sideHidden && !mustShow;
  const sideNow = layout.side ?? defaultSide(window.innerWidth);
  // Hidden, the bar says what is waiting in the panel.
  const waiting = [
    selection || selectedLead !== null ? "details of what is selected" : null,
    `${formatInt(trace.leads.length)} lead${trace.leads.length === 1 ? "" : "s"}`,
    verifying ? "the facts are being checked" : checked ? "the result of the check of the facts" : null,
  ]
    .filter((x) => x !== null)
    .join("; ");
  return (
    <div className={`board${sideHidden ? " side-hidden" : ""}`} style={boardStyle(layout)} ref={boardRef}>
      <div className={`canvas-wrap${under ? " has-under" : ""}`} ref={wrapRef}>
        <div className="view-tabs" role="tablist" aria-label="How the trace is shown">
          <button
            type="button"
            role="tab"
            id={`${tabs}-story`}
            aria-selected={view === "story"}
            aria-controls={`${tabs}-story-panel`}
            tabIndex={view === "story" ? 0 : -1}
            title="The trace in plain words: where the funds ended up, and how they got there step by step"
            onClick={() => showView("story")}
            onKeyDown={onTabKey}
          >
            Story
          </button>
          <button
            type="button"
            role="tab"
            id={`${tabs}-river`}
            aria-selected={view === "river"}
            aria-controls={`${tabs}-river-panel`}
            tabIndex={view === "river" ? 0 : -1}
            title="The money river: bands as wide as the share of the traced amount they carry"
            onClick={() => showView("river")}
            onKeyDown={onTabKey}
          >
            River
          </button>
          {advanced && (
            <>
            <button
              type="button"
              role="tab"
              id={`${tabs}-graph`}
              aria-selected={view === "graph"}
              aria-controls={`${tabs}-graph-panel`}
              tabIndex={view === "graph" ? 0 : -1}
              onClick={() => showView("graph")}
              onKeyDown={onTabKey}
            >
              Graph
            </button>
            <button
              type="button"
              role="tab"
              id={`${tabs}-route`}
              aria-selected={view === "route"}
              aria-controls={`${tabs}-route-panel`}
              tabIndex={view === "route" ? 0 : -1}
              title="The selected lead's route as a table: every transfer in order, with how each amount is known"
              onClick={() => showView("route")}
              onKeyDown={onTabKey}
            >
              Route
            </button>
            <button
              type="button"
              role="tab"
              id={`${tabs}-timeline`}
              aria-selected={view === "timeline"}
              aria-controls={`${tabs}-timeline-panel`}
              tabIndex={view === "timeline" ? 0 : -1}
              title="When the money moved on the selected lead's route: how long it sat at each point"
              onClick={() => showView("timeline")}
              onKeyDown={onTabKey}
            >
              Timeline
            </button>
            </>
          )}
        </div>
        {partial.length > 0 && (
          <div className="partial-banner" role="alert">
            {partial.map((t) => (
              <p key={t}>{t}</p>
            ))}
          </div>
        )}
        {view === "graph" && !noteClosed && (display.hidden > 0 || display.unlinked > 0 || display.groups.size > 0) && (
          <div className="view-note" role="status">
            <p>
              Showing {formatInt(display.shown)} of {formatInt(display.total)} {account ? "points" : "addresses"}
              {display.total - display.shown - display.hidden - display.unlinked > 0 &&
                ` (and ${formatInt(display.total - display.shown - display.hidden - display.unlinked)} more inside groups and runs)`}
              {display.hidden > 0 &&
                `; ${formatInt(display.hidden)} with smaller flows ${display.hidden === 1 ? "is" : "are"} hidden (slider below)`}
              {display.unlinked > 0 && `; ${formatInt(display.unlinked)} not linked to the start`}.
              {display.groups.size > 0 && " Groups and runs of addresses open on click."} Every lead is listed with the results.
            </p>
            <button type="button" className="note-close" aria-label="Close this note" onClick={() => setNoteClosed(true)}>
              ×
            </button>
          </div>
        )}
        <div className="canvas-stage">
          {/* The graph stays in place behind the route table (hidden, not removed), so its
              layout, zoom and selection are as they were on coming back to it. */}
          <div
            className="graph-layer"
            role="tabpanel"
            id={`${tabs}-graph-panel`}
            aria-labelledby={`${tabs}-graph`}
            aria-hidden={view !== "graph"}
            data-off={view !== "graph" ? "" : undefined}
          >
            <GraphCanvas
              display={display}
              path={path}
              focusId={focusId}
              viewTarget={viewTarget}
              selected={graphSelection}
              onSelect={(s) => {
                setSelection(s);
                if (s?.type === "node" && !isGroupId(s.id)) {
                  const n = trace.graph.nodes.find((x) => x.id === s.id);
                  // The point a cross-chain link leads to: the lead at its bridge stays chosen.
                  const across = n?.cross?.links.map((l) => l.lead) ?? [];
                  // Keep the chosen lead if it ends here too (several can share an address).
                  setSelectedLead((cur) =>
                    n?.lead
                      ? cur !== null && n.lead.others.includes(cur)
                        ? cur
                        : n.lead.index
                      : across.length > 0
                        ? cur !== null && across.includes(cur)
                          ? cur
                          : across[0]!
                        : null,
                  );
                }
              }}
              controls={controls}
              busy={busy}
              onOpen={expand}
            />
            <Legend trace={trace} />
          </div>
          {view === "story" && (
            <div className="route-layer story-layer" role="tabpanel" id={`${tabs}-story-panel`} aria-labelledby={`${tabs}-story`} tabIndex={-1}>
              <StoryView trace={trace} lead={selectedLead} onChooseLead={selectLead} onShowRoute={advanced ? () => showView("route") : undefined} />
            </div>
          )}
          {view === "river" && (
            <div className="route-layer river-layer" role="tabpanel" id={`${tabs}-river-panel`} aria-labelledby={`${tabs}-river`} tabIndex={-1}>
              <RiverView trace={trace} lead={selectedLead} onChooseLead={selectLead} />
            </div>
          )}
          {view === "timeline" && (
            <div className="route-layer timeline-layer" role="tabpanel" id={`${tabs}-timeline-panel`} aria-labelledby={`${tabs}-timeline`} tabIndex={-1}>
              <TimelineView
                trace={trace}
                lead={selectedLead}
                selected={selectedEdges}
                onSelect={selectEdge}
              />
            </div>
          )}
          {view === "route" && (
            <div className="route-layer" role="tabpanel" id={`${tabs}-route-panel`} aria-labelledby={`${tabs}-route`}>
              <RouteView
                trace={trace}
                lead={selectedLead}
                selected={selectedEdges}
                onSelect={selectEdge}
              />
            </div>
          )}
        </div>
        <div className="canvas-tools" role="toolbar" aria-label="Graph tools" hidden={view !== "graph"}>
          <label title="Hide flows smaller than this share of the traced amount">
            Hide flows under {(sliderBp / 100).toFixed(sliderBp % 100 ? 1 : 0)}%
            <input
              type="range"
              min={0}
              max={1000}
              step={10}
              value={sliderBp}
              aria-valuetext={`${(sliderBp / 100).toFixed(sliderBp % 100 ? 1 : 0)} percent of the traced amount`}
              onChange={(e) => setSliderBp(Number(e.target.value))}
            />
          </label>
          <label title="Group many small branches and collapse long runs of plain addresses">
            <input
              type="checkbox"
              checked={simplifyBox}
              onChange={(e) => {
                const on = e.target.checked;
                setSimplifyBox(on);
                heavy(() => setSimplify(on));
              }}
            />
            Group small branches
          </label>
          <form
            className="find"
            role="search"
            aria-label="This graph"
            onSubmit={(e) => {
              e.preventDefault();
              find();
            }}
          >
            <input
              aria-label="Find an address or transaction in this graph"
              placeholder="Find in graph"
              value={findText}
              onChange={(e) => {
                setFindText(e.target.value);
                setFindNote("");
              }}
              spellCheck={false}
            />
            {findNote && (
              <span className="small muted" role="status">
                {findNote}
              </span>
            )}
          </form>
          <button type="button" className="btn subtle" onClick={goToStart} title="Show where the trace starts">
            Start
          </button>
          <button type="button" className="btn subtle" onClick={() => controls.current?.fit()}>
            Fit
          </button>
          <button
            type="button"
            className="btn subtle"
            title="Undo any nodes you dragged and lay the graph out again"
            onClick={() => controls.current?.relayout()}
          >
            Reset layout
          </button>
          {advanced && (
            <label title="Show the route table or the timeline under the graph, both at once">
              Under the graph
              <select value={layout.under ?? ""} onChange={(e) => setLayout({ under: (e.target.value || null) as UnderView | null })}>
                <option value="">Nothing</option>
                <option value="route">Route table</option>
                <option value="timeline">Timeline</option>
              </select>
            </label>
          )}
        </div>
        {under && (
          <>
            <Splitter
              orientation="horizontal"
              label="Height of the view under the graph"
              valueText={`${layout.underSize} percent of the board`}
              value={layout.underSize}
              min={UNDER_MIN}
              max={UNDER_MAX}
              step={UNDER_STEP}
              grow="ArrowUp"
              shrink="ArrowDown"
              controls={underId}
              fromDrag={(start, _dx, dy) => clampUnder(start - (dy / Math.max(1, wrapRef.current?.getBoundingClientRect().height ?? 1)) * 100)}
              onLive={(v) => boardRef.current?.style.setProperty("--under", `${v}%`)}
              onChange={(v) => setLayout({ underSize: clampUnder(v) })}
              onEnter={() => setLayout({ underSize: UNDER_DEFAULT })}
            />
            <section id={underId} className="under-pane" aria-labelledby={`${underId}-h`}>
              <h2 className="sr-only" id={`${underId}-h`}>
                {under === "route" ? "Route table under the graph" : "Timeline under the graph"}
              </h2>
              {under === "route" ? (
                <RouteView trace={trace} lead={selectedLead} selected={selectedEdges} onSelect={selectEdge} />
              ) : (
                <TimelineView trace={trace} lead={selectedLead} selected={selectedEdges} onSelect={selectEdge} compact />
              )}
            </section>
          </>
        )}
        {view === "graph" && display.elements.length === 0 && (
          <div className="canvas-empty" role="status">
            <p>
              Nothing to draw at this setting: every flow is smaller than the “Hide flows under” share. Move the slider left to
              show them.
            </p>
          </div>
        )}
      </div>

      <div className="board-rail">
        <SideToggle
          hidden={sideHidden}
          controls={sideId}
          what={waiting}
          held={mustShow}
          onToggle={() => setLayout({ sideHidden: !layout.sideHidden })}
        />
        {!sideHidden && (
          <Splitter
            orientation="vertical"
            label="Width of the results panel"
            valueText={`${formatInt(sideNow)} pixels${layout.side === null ? " (the default)" : ""}`}
            value={sideNow}
            min={SIDE_MIN}
            max={SIDE_MAX}
            step={SIDE_STEP}
            grow="ArrowLeft"
            shrink="ArrowRight"
            controls={sideId}
            current={() => Math.round(sideRef.current?.getBoundingClientRect().width ?? sideNow)}
            fromDrag={(start, dx) => clampSide(start - dx, boardRef.current?.clientWidth)}
            onLive={(v) => boardRef.current?.style.setProperty("--side", `${v}px`)}
            onChange={(v) => setLayout({ side: clampSide(v, boardRef.current?.clientWidth) })}
            // Enter or a double click: back to the default width.
            onEnter={() => setLayout({ side: null })}
          />
        )}
      </div>

      <aside id={sideId} ref={sideRef} className={`side${detailsFull ? " details-full" : ""}`} aria-label="Results">
        {/* The selection's details and the list scroll separately: nothing is drawn under
            the details, and the details can take the whole panel. */}
        <div className="side-details" id={`${sideId}-details`} ref={detailsRef}>
          <button
            type="button"
            className="linklike small details-size"
            aria-pressed={detailsFull}
            onClick={() => setDetailsFull((f) => !f)}
          >
            {detailsFull ? "Show the list of leads again" : "Details at full height"}
          </button>
          <DetailsPanel
            trace={trace}
            display={display}
            onExpand={expand}
            selection={selection}
            selectedLead={selection ? null : selectedLead}
            onShowRoute={view === "graph" ? () => showView("route") : undefined}
            onClose={() => {
              setSelection(null);
              setSelectedLead(null);
              setDetailsFull(false);
              // Keep keyboard users in place: back to the graph (or the route table).
              document.querySelector<HTMLElement>(view === "route" ? ".route-scroll" : view === "story" ? ".story-layer" : view === "river" ? ".river-layer" : view === "timeline" ? ".timeline-layer" : ".canvas")?.focus();
            }}
          />
        </div>
        <Splitter
          orientation="horizontal"
          label="How much of the results panel the details take"
          valueText={`At most ${layout.details} percent of the panel`}
          value={layout.details}
          min={DETAILS_MIN}
          max={DETAILS_MAX}
          step={DETAILS_STEP}
          grow="ArrowDown"
          shrink="ArrowUp"
          controls={`${sideId}-details`}
          // From the share the details take now: they are often shorter than the most they may take.
          current={() => {
            const all = sideRef.current?.getBoundingClientRect().height ?? 0;
            const taken = detailsRef.current?.getBoundingClientRect().height ?? 0;
            return all > 0 && taken > 0 ? clampDetails((taken / all) * 100) : layout.details;
          }}
          fromDrag={(start, _dx, dy) => clampDetails(start + (dy / Math.max(1, sideRef.current?.getBoundingClientRect().height ?? 1)) * 100)}
          onLive={(v) => boardRef.current?.style.setProperty("--details", `${v}%`)}
          onChange={(v) => setLayout({ details: clampDetails(v) })}
          onEnter={() => setLayout({ details: DETAILS_DEFAULT })}
        />
        <div className="side-scroll" tabIndex={-1}>
          {header}
          {error ? <ErrorBox error={error} /> : null}
          {partial.length > 0 && (
            <div className="partial-banner" role="note">
              {partial.map((t) => (
                <p key={t}>{t}</p>
              ))}
            </div>
          )}
          <LeadsPanel
            trace={trace}
            selectedLead={selectedLead}
            onSelectLead={selectLead}
            onGoToStart={goToStart}
            onClearLead={() => {
              setSelectedLead(null);
              setSelection(null);
            }}
            onLowerMinimum={trace.minAmount <= 1n ? undefined : onLowerMinimum}
          />
          <div className="callout">
            <Glossed
              text="Leads are leads, not proof. Anything inferred or taken from a label is marked as such; check it before acting on it."
              terms={["lead", "inference", "label"]}
            />
          </div>
          <div className="actions">
            <button
              type="button"
              className="btn primary"
              onClick={verify}
              disabled={!target || !!verifying}
              title={
                target
                  ? "Check every fact this trace read (transactions, amounts, addresses, blocks, spends) against independent sources, live"
                  : "This trace has no record of the facts it read (saved before ChainTrail kept them): run it again to verify it"
              }
            >
              {verification ? "Verify facts again" : "Verify facts"}
            </button>
            <button type="button" className="btn" onClick={() => exporting(exportJson(trace, verification))}>
              Save report (JSON)
            </button>
            <button type="button" className="btn" onClick={() => exporting(exportCsv(trace))}>
              Save leads (CSV)
            </button>
            <button
              type="button"
              className="btn"
              title="A report to read and file: what was traced, what it was made with, every lead with its basis and path, and your notes"
              onClick={() =>
                exporting(
                  (async () => {
                    const { exportTracePdf } = await import("../lib/pdfExport");
                    return exportTracePdf(
                      trace,
                      {
                        ...report,
                        caseNotes: report?.caseTitle ? caseCtx?.file.notes : undefined,
                        annotations: caseCtx?.file.annotations ?? [],
                        verification: verification ?? undefined,
                      },
                      verifyTarget?.case && verifyTarget.trace ? { case: verifyTarget.case, trace: verifyTarget.trace } : undefined,
                    );
                  })(),
                )
              }
            >
              Save report (PDF)
            </button>
            <button
              type="button"
              className="btn"
              onClick={() => {
                const png = controls.current?.png() ?? "";
                const note = `Drawn: ${display.shown} of ${display.total} ${account ? "points (addresses, one per asset, and swaps)" : "addresses"}${display.hidden > 0 ? `; ${display.hidden} with flows under ${(hideBp / 100).toFixed(hideBp % 100 ? 1 : 0)}% of the traced amount hidden` : ""}${display.groups.size > 0 ? "; smaller branches grouped and runs of addresses collapsed" : ""}. ${linesNote} Every lead is in the CSV and JSON exports.`;
                exporting(exportPng(trace, png, note));
              }}
            >
              Save graph (PNG)
            </button>
            {save && <SaveToCase save={save} />}
          </div>
          {saved && (
            <p className="small saved-note" role="status">
              {saved}
            </p>
          )}
          {verifying && (
            <div className="verify-progress small" role="status">
              <span>
                Checking every fact this trace read against independent sources
                {verifying.progress
                  ? `: ${formatInt(verifying.progress.txs_examined)} of ${formatInt(verifying.progress.txs_examined + verifying.progress.pending)}`
                  : "…"}{" "}
                (Tron and Ethereum take one to three seconds a transaction)
              </span>
              <button type="button" className="btn small" onClick={verifying.stop}>
                Stop
              </button>
            </div>
          )}
          <ErrorBox error={verifyError} />
          {verification && !verifying && <VerifyPanel v={verification} />}
          <DataRecord view={trace.source.view} />
        </div>
      </aside>
    </div>
  );
}

