import { describe, expect, it } from "vitest";
import type { TraceProgress } from "../api/types";
import { MAX_KEPT, MAX_RUNNING, type TaskSpec, Tasks, TooManyRunning, runningCount, stateText } from "./tasks";

/** Work the test ends by hand. */
function work<T = string>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  let report!: (p: TraceProgress) => void;
  const result = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  let stops = 0;
  const run = (onProgress: (p: TraceProgress) => void) => {
    report = onProgress;
    return { result, stop: () => void stops++ };
  };
  return { run, resolve, reject, report: (p: TraceProgress) => report(p), stops: () => stops };
}

const spec = <T = string>(key: string, w: ReturnType<typeof work<T>>, more: Partial<TaskSpec<T>> = {}): TaskSpec<T> => ({
  key,
  kind: "trace",
  title: `Trace ${key}`,
  href: `#/trace?${key}`,
  run: w.run,
  ...more,
});

const tick = () => new Promise((r) => setTimeout(r, 0));
const progress = (n: number): TraceProgress => ({ txs_examined: n, pending: 0, leads: 0 });

describe("work that keeps running when its page is left (ADR-0036 stage 6)", () => {
  it("lists what runs, with its progress, from the moment it starts", () => {
    let now = 1000;
    const tasks = new Tasks(() => now);
    const w = work();
    let changes = 0;
    tasks.subscribe(() => changes++);
    const t = tasks.start(spec("a", w));
    expect(tasks.list()).toMatchObject([{ key: "a", kind: "trace", title: "Trace a", state: "running", started: 1000, ended: null, progress: null, watched: false }]);
    expect(runningCount(tasks.list())).toBe(1);
    now = 2000;
    w.report(progress(7));
    expect(tasks.list()[0]).toMatchObject({ progress: { txs_examined: 7 } });
    expect(t.progress()).toMatchObject({ txs_examined: 7 });
    expect(changes).toBeGreaterThanOrEqual(2);
    // The list is the same array until something changes (a render reads it many times).
    expect(tasks.list()).toBe(tasks.list());
  });

  it("joins a page to the work already running for the same request, and starts nothing twice", () => {
    const tasks = new Tasks();
    const first = work();
    const second = work();
    const a = tasks.start(spec("a", first));
    const again = tasks.start(spec("a", second));
    expect(again).toBe(a);
    expect(tasks.find("a")).toBe(a);
    expect(tasks.list()).toHaveLength(1);
    expect(tasks.find("b")).toBeNull();
  });

  it("keeps an outcome nobody was watching until its page takes it, exactly once", async () => {
    let now = 1000;
    const tasks = new Tasks(() => now);
    const w = work();
    tasks.start(spec("a", w, { summary: (v) => `result ${v}` }));
    now = 5000;
    w.resolve("x");
    await tick();
    expect(tasks.list()).toMatchObject([{ state: "finished", summary: "result x", ended: 5000 }]);
    expect(runningCount(tasks.list())).toBe(0);
    expect(tasks.find("a")).toBeNull();
    expect(tasks.take("a")).toEqual({ value: "x" });
    expect(tasks.list()).toEqual([]);
    expect(tasks.take("a")).toBeNull();
  });

  it("hands the outcome to a page that is watching, and then lists nothing", async () => {
    const tasks = new Tasks();
    const w = work();
    const t = tasks.start(spec("a", w));
    const seen: number[] = [];
    const unwatch = t.watch((p) => seen.push(p.txs_examined));
    expect(tasks.list()[0]).toMatchObject({ watched: true });
    w.report(progress(3));
    expect(seen).toEqual([3]);
    w.resolve("x");
    await expect(t.result).resolves.toBe("x");
    expect(tasks.list()).toEqual([]);
    expect(tasks.take("a")).toBeNull();
    unwatch();
    expect(tasks.list()).toEqual([]);
  });

  it("keeps the outcome when the page left before the work ended", async () => {
    const tasks = new Tasks();
    const w = work();
    const t = tasks.start(spec("a", w));
    const unwatch = t.watch();
    const other = t.watch();
    unwatch();
    expect(tasks.list()[0]).toMatchObject({ watched: true });
    other();
    expect(tasks.list()[0]).toMatchObject({ watched: false, state: "running" });
    w.resolve("x");
    await tick();
    expect(tasks.list()).toMatchObject([{ state: "finished" }]);
    expect(stateText(tasks.list()[0]!)).toBe("finished");
  });

  it("stops work from anywhere, and says a result that ended early is partial", async () => {
    const tasks = new Tasks();
    const w = work<{ partial: boolean }>();
    tasks.start(spec("a", w, { stopped: (v) => v.partial }));
    const id = tasks.list()[0]!.id;
    tasks.stop(id);
    tasks.stop(id);
    expect(w.stops()).toBe(1);
    expect(tasks.list()[0]).toMatchObject({ state: "stopping" });
    expect(stateText(tasks.list()[0]!)).toContain("ending with what it has found");
    // Still counted as running until it has ended, and it cannot be dismissed meanwhile.
    expect(runningCount(tasks.list())).toBe(1);
    tasks.dismiss(id);
    expect(tasks.list()).toHaveLength(1);
    w.resolve({ partial: true });
    await tick();
    expect(tasks.list()[0]).toMatchObject({ state: "stopped" });
    expect(stateText(tasks.list()[0]!)).toBe("stopped early: the result is partial");
    // The outcome is the result as it arrived.
    expect(tasks.take("a")).toEqual({ value: { partial: true } });
  });

  it("keeps a failure with its reason, and gives the error itself to its page", async () => {
    const tasks = new Tasks();
    const w = work();
    const t = tasks.start(spec("a", w));
    const error = { kind: "unavailable", message: "The data source did not answer." };
    w.reject(error);
    await expect(t.result).rejects.toBe(error);
    expect(tasks.list()).toMatchObject([{ state: "failed", summary: "The data source did not answer." }]);
    expect(tasks.take("a")).toEqual({ error });
  });

  it("stops everything when the window closes", () => {
    const tasks = new Tasks();
    const a = work();
    const b = work();
    tasks.start(spec("a", a));
    tasks.start(spec("b", b));
    tasks.stopAll();
    expect([a.stops(), b.stops()]).toEqual([1, 1]);
    expect(tasks.list().map((t) => t.state)).toEqual(["stopping", "stopping"]);
  });

  it("refuses more work than the limit instead of queueing it unseen", async () => {
    const tasks = new Tasks();
    const running = Array.from({ length: MAX_RUNNING }, (_, i) => {
      const w = work();
      tasks.start(spec(`k${i}`, w));
      return w;
    });
    const extra = work();
    let refused: unknown = null;
    try {
      tasks.start(spec("extra", extra));
    } catch (e) {
      refused = e;
    }
    // A real error, so that the page that asked prints its words.
    expect(refused).toBeInstanceOf(TooManyRunning);
    expect((refused as Error).message).toContain(`${MAX_RUNNING} traces or checks are already running`);
    expect(tasks.list()).toHaveLength(MAX_RUNNING);
    // Joining one that runs is not more work.
    expect(() => tasks.start(spec("k0", work()))).not.toThrow();
    // Room again once one has ended.
    running[0]!.resolve("x");
    await tick();
    expect(() => tasks.start(spec("extra", extra))).not.toThrow();
  });

  it("replaces an unopened outcome when the same work is started again, and drops the oldest past the limit", async () => {
    const tasks = new Tasks();
    for (let i = 0; i < MAX_KEPT + 2; i++) {
      const w = work();
      tasks.start(spec(`k${i}`, w));
      w.resolve(`v${i}`);
      await tick();
    }
    expect(tasks.list().map((t) => t.key)).toEqual(Array.from({ length: MAX_KEPT }, (_, i) => `k${i + 2}`));
    const again = work();
    tasks.start(spec("k3", again));
    expect(tasks.list().filter((t) => t.key === "k3")).toMatchObject([{ state: "running" }]);
    expect(tasks.take("k3")).toBeNull();
    // Dismissing drops an outcome for good.
    const kept = tasks.list().find((t) => t.key === "k4")!;
    tasks.dismiss(kept.id);
    expect(tasks.take("k4")).toBeNull();
  });
});
