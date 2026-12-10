// Work that keeps running when its page is left (ADR-0036 stage 6): traces, and checks of a
// trace's facts. Before this stage leaving a page stopped its trace, so that nothing ran
// unseen; a trace may now go on only because every one that runs is listed on every page
// (the strip at the bottom, `components/TaskStrip.tsx`) and can be stopped there.
//
// The store holds no rule about a trace: it starts what a page asks for, joins a page to work
// that is already running for the same request, and keeps an outcome nobody was looking at
// until its page opens it. A result is handed over exactly as it arrived: one that ended
// early because it was stopped stays partial, and its page says so as it always did.

import type { TraceProgress } from "../api/types";

export type TaskKind = "trace" | "verify";

/** `stopping`: Stop was asked, the work is ending with what it has. `stopped`: it ended that
 * way. `finished`: it ran to its end. `failed`: it ended with an error. */
export type TaskState = "running" | "stopping" | "finished" | "stopped" | "failed";

/** At most this much work runs at once: each trace asks the same free data sources, which
 * answer at a fixed pace, so more at once only makes each slower. */
export const MAX_RUNNING = 3;

/** Outcomes nobody has opened yet that are kept (the oldest goes first). */
export const MAX_KEPT = 6;

export interface TaskSpec<T> {
  /** What identifies the work: asking for the same again joins the one that is running. */
  key: string;
  kind: TaskKind;
  /** What it is, in words ("Forward from fc78327d…f1b264:1, Bitcoin"). */
  title: string;
  /** The page that shows its result. */
  href: string;
  /** Starts it. */
  run: (onProgress: (p: TraceProgress) => void) => { result: Promise<T>; stop: () => void };
  /** Whether a result ended early because it was stopped (it is then partial). */
  stopped?: (result: T) => boolean;
  /** A result in a few words ("44 leads"), for the strip. */
  summary?: (result: T) => string;
}

/** What the strip shows of a task. */
export interface TaskView {
  id: number;
  key: string;
  kind: TaskKind;
  title: string;
  href: string;
  state: TaskState;
  /** Milliseconds since the epoch. */
  started: number;
  ended: number | null;
  progress: TraceProgress | null;
  /** A finished task's result in a few words, or a failed one's reason. */
  summary: string;
  /** A page is showing it now. */
  watched: boolean;
}

/** A page's hold on running work. */
export interface Task<T> {
  key: string;
  started: number;
  /** The progress so far (null before the first report). */
  progress: () => TraceProgress | null;
  result: Promise<T>;
  /** Ends it early with what it has found. */
  stop: () => void;
  /** The page shows this work from now on: it gets the progress, and takes the outcome itself
   * when the work ends. Returns what to call when the page stops showing it. */
  watch: (onProgress?: (p: TraceProgress) => void) => () => void;
}

/** How a task that nobody was watching ended. */
export type Outcome<T> = { value: T } | { error: unknown };

interface Entry {
  view: TaskView;
  watchers: Set<(p: TraceProgress) => void>;
  stop: () => void;
  handle: Task<unknown>;
  outcome: Outcome<unknown> | null;
}

/** The reason of an error, for the strip (a service error carries its own message). */
function reason(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as { message: unknown }).message === "string")
    return (e as { message: string }).message;
  return String(e);
}

const isRunning = (s: TaskState) => s === "running" || s === "stopping";

/** As many traces and checks as may run at once are running: what the page that asked says. */
export class TooManyRunning extends Error {
  constructor() {
    super(
      `${MAX_RUNNING} traces or checks are already running (they are listed at the bottom of the window). Stop one, or wait for one to finish, then start this again.`,
    );
    this.name = "TooManyRunning";
  }
}

export class Tasks {
  private entries: Entry[] = [];
  private snapshot: TaskView[] = [];
  private listeners = new Set<() => void>();
  private nextId = 1;

  constructor(private now: () => number = () => Date.now()) {}

  /** Starts the work, or joins the one already running for the same key. Throws when
   * `MAX_RUNNING` others are running: nothing is queued, since queued work would start unseen. */
  start<T>(spec: TaskSpec<T>): Task<T> {
    const running = this.entries.find((e) => e.view.key === spec.key && isRunning(e.view.state));
    if (running) return running.handle as Task<T>;
    if (this.entries.filter((e) => isRunning(e.view.state)).length >= MAX_RUNNING)
      throw new TooManyRunning();
    // A new run replaces an outcome of the same work that nobody opened.
    this.entries = this.entries.filter((e) => e.view.key !== spec.key);
    const entry: Entry = {
      view: {
        id: this.nextId++,
        key: spec.key,
        kind: spec.kind,
        title: spec.title,
        href: spec.href,
        state: "running",
        started: this.now(),
        ended: null,
        progress: null,
        summary: "",
        watched: false,
      },
      watchers: new Set(),
      stop: () => {},
      handle: null as unknown as Task<unknown>,
      outcome: null,
    };
    const change = (patch: Partial<TaskView>) => {
      entry.view = { ...entry.view, ...patch };
      this.changed();
    };
    const run = spec.run((p) => {
      if (!isRunning(entry.view.state)) return;
      change({ progress: p });
      entry.watchers.forEach((w) => w(p));
    });
    entry.stop = () => {
      if (entry.view.state !== "running") return;
      change({ state: "stopping" });
      run.stop();
    };
    const ended = (state: TaskState, summary: string, outcome: Outcome<unknown>) => {
      // A page that is showing the work takes the outcome from the promise; otherwise it is
      // kept, with its entry in the strip, until its page opens it or it is dismissed.
      if (entry.watchers.size > 0) {
        this.entries = this.entries.filter((e) => e !== entry);
        this.changed();
        return;
      }
      entry.outcome = outcome;
      change({ state, summary, ended: this.now() });
      const kept = this.entries.filter((e) => !isRunning(e.view.state));
      if (kept.length > MAX_KEPT) {
        const drop = new Set(kept.slice(0, kept.length - MAX_KEPT));
        this.entries = this.entries.filter((e) => !drop.has(e));
        this.changed();
      }
    };
    const result = run.result.then(
      (value) => {
        ended(spec.stopped?.(value) ? "stopped" : "finished", spec.summary?.(value) ?? "", { value });
        return value;
      },
      (error: unknown) => {
        ended("failed", reason(error), { error });
        throw error;
      },
    );
    // The store itself never leaves a rejection unhandled: whoever awaits `result` handles it.
    result.catch(() => {});
    entry.handle = {
      key: spec.key,
      started: entry.view.started,
      progress: () => entry.view.progress,
      result,
      stop: () => entry.stop(),
      watch: (onProgress) => {
        // One holder per call, also where two pages pass the same listener or none.
        const token = (p: TraceProgress) => onProgress?.(p);
        entry.watchers.add(token);
        if (!entry.view.watched) change({ watched: true });
        return () => {
          entry.watchers.delete(token);
          if (entry.watchers.size === 0 && this.entries.includes(entry) && entry.view.watched) change({ watched: false });
        };
      },
    };
    this.entries.push(entry);
    this.changed();
    return entry.handle as Task<T>;
  }

  /** The work running for this key, to join it. */
  find<T>(key: string): Task<T> | null {
    const e = this.entries.find((x) => x.view.key === key && isRunning(x.view.state));
    return e ? (e.handle as Task<T>) : null;
  }

  /** The outcome kept for this key, handed over once: its entry leaves the strip. */
  take<T>(key: string): Outcome<T> | null {
    const e = this.entries.find((x) => x.view.key === key && x.outcome !== null);
    if (!e) return null;
    this.entries = this.entries.filter((x) => x !== e);
    this.changed();
    return e.outcome as Outcome<T>;
  }

  /** Asks a running task to end early with what it has. */
  stop(id: number) {
    this.entries.find((e) => e.view.id === id)?.stop();
  }

  /** Stops everything that runs (the window is closing or reloading). */
  stopAll() {
    for (const e of [...this.entries]) e.stop();
  }

  /** Drops an outcome nobody opened. Running work is not dropped: it has to be stopped. */
  dismiss(id: number) {
    const e = this.entries.find((x) => x.view.id === id);
    if (!e || isRunning(e.view.state)) return;
    this.entries = this.entries.filter((x) => x !== e);
    this.changed();
  }

  /** Every task, oldest first. The same array until something changes. */
  list = (): TaskView[] => this.snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private changed() {
    this.snapshot = this.entries.map((e) => e.view);
    this.listeners.forEach((l) => l());
  }
}

/** The window's tasks. */
export const tasks = new Tasks();

/** How many are running, for the count in the top bar. */
export function runningCount(list: TaskView[]): number {
  return list.filter((t) => isRunning(t.state)).length;
}

/** A task's state in words, as the strip says it. */
export function stateText(t: TaskView): string {
  switch (t.state) {
    case "running":
      return "running";
    case "stopping":
      return "stopping: ending with what it has found";
    case "finished":
      return t.kind === "verify" ? "check finished" : "finished";
    case "stopped":
      return "stopped early: the result is partial";
    case "failed":
      return "failed";
  }
}

/** What a task is, in words. */
export const KIND_NAMES: Record<TaskKind, string> = { trace: "Trace", verify: "Check of the facts" };
