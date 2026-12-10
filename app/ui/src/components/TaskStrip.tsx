// The strip at the bottom of the window (ADR-0036 stage 6): every trace and every check of a
// trace's facts that is running, on every page, each with its progress and a Stop; and the
// ones that ended while no page was showing them, until they are opened or dismissed.
// A trace may go on after its page is left only because it is listed and stoppable here.

import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { formatElapsed, formatInt } from "../lib/format";
import { KIND_NAMES, type TaskView, runningCount, stateText, tasks } from "../lib/tasks";

export function useTasks(): TaskView[] {
  return useSyncExternalStore(tasks.subscribe, tasks.list, tasks.list);
}

const STRIP_ID = "running-work";

/** The count in the top bar: how much is running, leading to the strip. */
export function TaskCount() {
  const list = useTasks();
  const running = runningCount(list);
  const ended = list.length - running;
  if (list.length === 0) return null;
  return (
    <button
      type="button"
      className="task-count"
      title="Traces and checks that are running, or that ended while you were on another page. They are listed at the bottom of the window."
      onClick={() => document.getElementById(STRIP_ID)?.focus()}
    >
      {running > 0 ? `${formatInt(running)} running` : `${formatInt(ended)} ended`}
    </button>
  );
}

function progressText(t: TaskView): string {
  const p = t.progress;
  if (!p) return "starting";
  if (t.kind === "verify") return `${formatInt(p.txs_examined)} of ${formatInt(p.txs_examined + p.pending)} checked`;
  return `${formatInt(p.txs_examined)} read, ${formatInt(p.leads)} lead${p.leads === 1 ? "" : "s"} so far`;
}

export function TaskStrip() {
  const list = useTasks();
  const running = runningCount(list);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (running === 0) return;
    setNow(Date.now());
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [running]);

  // Said once when something ends that no page is showing (its page says it itself otherwise).
  const [said, setSaid] = useState("");
  const known = useRef(new Map<number, string>());
  useEffect(() => {
    for (const t of list) {
      const before = known.current.get(t.id);
      if (before && before !== t.state && t.ended !== null)
        setSaid(`${KIND_NAMES[t.kind]} ${stateText(t)}: ${t.title}. It is listed at the bottom of the window.`);
      known.current.set(t.id, t.state);
    }
    for (const id of [...known.current.keys()]) if (!list.some((t) => t.id === id)) known.current.delete(id);
  }, [list]);

  return (
    <>
      <div className="sr-only" role="status">
        {said}
      </div>
      {list.length > 0 && (
        <section id={STRIP_ID} className="task-strip" aria-label="Running traces and checks" tabIndex={-1}>
          <ul>
            {list.map((t) => {
              const live = t.state === "running" || t.state === "stopping";
              return (
                <li key={t.id} className={`task task-${t.state}`} data-task={t.kind} data-state={t.state}>
                  <span className="task-what">
                    <strong>{KIND_NAMES[t.kind]}</strong> {live ? <a href={t.href}>{t.title}</a> : t.title}
                  </span>
                  <span className="task-state">
                    {stateText(t)}
                    {live ? ` · ${progressText(t)} · ${formatElapsed(Math.max(0, now - t.started))}` : t.summary ? `: ${t.summary}` : ""}
                  </span>
                  <span className="task-actions">
                    {live ? (
                      <button type="button" className="btn small" disabled={t.state === "stopping"} onClick={() => tasks.stop(t.id)}>
                        Stop<span className="sr-only">: {t.title}</span>
                      </button>
                    ) : (
                      <>
                        <a className="btn small" href={t.href}>
                          Open<span className="sr-only">: {t.title}</span>
                        </a>
                        <button
                          type="button"
                          className="btn small subtle"
                          title="Drop this result without opening it. Nothing saved is touched."
                          onClick={() => tasks.dismiss(t.id)}
                        >
                          Dismiss<span className="sr-only">: {t.title}</span>
                        </button>
                      </>
                    )}
                  </span>
                </li>
              );
            })}
          </ul>
        </section>
      )}
    </>
  );
}
