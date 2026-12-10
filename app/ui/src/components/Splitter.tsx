// A bar between two parts of the board that changes how the space is shared (ADR-0036 stage
// 6): dragged with a pointer, or moved from the keyboard (arrows a step, Home and End to the
// limits), as a window splitter is expected to work. It carries its value for screen readers.

import { type KeyboardEvent, type PointerEvent, useRef } from "react";
import { splitterKey } from "../lib/layout";

export function Splitter({
  orientation,
  label,
  valueText,
  value,
  min,
  max,
  step,
  grow,
  shrink,
  current,
  fromDrag,
  onLive,
  onChange,
  onEnter,
  controls,
}: {
  /** The direction of the bar itself: a vertical bar sits between a left and a right part. */
  orientation: "vertical" | "horizontal";
  label: string;
  valueText: string;
  value: number;
  min: number;
  max: number;
  step: number;
  /** The arrow keys that make the value larger and smaller. */
  grow: string;
  shrink: string;
  /** The value as drawn right now, where that can differ from `value` (a default the styles
   * decide, a limit the content sets): a drag or a key starts from it. */
  current?: () => number;
  /** The value for a drag of (dx, dy) pixels from where it started at `start`. */
  fromDrag: (start: number, dx: number, dy: number) => number;
  /** While dragging: draw this value without keeping it yet. */
  onLive: (value: number) => void;
  /** Keep the value. */
  onChange: (value: number) => void;
  /** Enter on the bar (and a double click): what it does is the caller's. */
  onEnter?: () => void;
  /** The id of the part whose size the bar sets. */
  controls: string;
}) {
  const drag = useRef<{ x: number; y: number; start: number; last: number } | null>(null);
  const down = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    e.currentTarget.focus();
    const start = current?.() ?? value;
    drag.current = { x: e.clientX, y: e.clientY, start, last: start };
  };
  const move = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    d.last = fromDrag(d.start, e.clientX - d.x, e.clientY - d.y);
    onLive(d.last);
  };
  const up = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    drag.current = null;
    e.currentTarget.releasePointerCapture?.(e.pointerId);
    if (d.last !== d.start) onChange(d.last);
  };
  const key = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" && onEnter) {
      e.preventDefault();
      onEnter();
      return;
    }
    const from = current?.() ?? value;
    const next = splitterKey(e.key, from, { min, max, step }, grow, shrink);
    if (next === null) return;
    e.preventDefault();
    if (next !== from) onChange(next);
  };
  return (
    <div
      className={`splitter splitter-${orientation}`}
      role="separator"
      aria-orientation={orientation}
      aria-label={label}
      aria-controls={controls}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={Math.round(value)}
      aria-valuetext={valueText}
      tabIndex={0}
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={up}
      onKeyDown={key}
      onDoubleClick={onEnter}
    />
  );
}
