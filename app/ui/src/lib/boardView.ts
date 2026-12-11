// Which view of a trace the board opens on (ADR-0041): the story, the money river, the graph, the route table or the timeline.
// The last one chosen is kept in this window's local storage for the next trace; before any
// choice, the Standard level opens on the story and the Advanced level on the graph. A trace's
// own kept screen state (`ViewState.view`) wins over both.

import type { Level } from "./level";

export type BoardView = "story" | "river" | "graph" | "route" | "timeline";

const KEY = "chaintrail-board-view";

export function parseBoardView(v: unknown): BoardView | null {
  return v === "story" || v === "river" || v === "graph" || v === "route" || v === "timeline" ? v : null;
}

export function loadBoardView(): BoardView | null {
  try {
    return parseBoardView(localStorage.getItem(KEY));
  } catch {
    return null;
  }
}

export function storeBoardView(v: BoardView): void {
  try {
    localStorage.setItem(KEY, v);
  } catch {
    /* storage unavailable: the choice lasts until the page is closed */
  }
}

/** The view a trace opens on when it has no kept screen state of its own. */
export function openingView(level: Level, chosen: BoardView | null): BoardView {
  return chosen ?? (level === "advanced" ? "graph" : "story");
}
