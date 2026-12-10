// A word of the glossary in the page (ADR-0036 stage 4): hovering shows its short meaning,
// pressing it opens that meaning in place with a link to the glossary entry. Nothing navigates
// until that link is followed, so looking a word up never loses a trace on screen.
//
// Not for use inside a button, a link, a form label or a list option: those have one action.

import { type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { entry, glossText } from "../lib/glossary";
import { href } from "../lib/route";

const MARGIN = 8;

export function Term({ id, children }: { id: string; children?: ReactNode }) {
  const e = entry(id);
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null);
  const wrap = useRef<HTMLSpanElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLSpanElement>(null);
  const popId = useId();

  // Under the word, inside the window: above it when there is no room below.
  useLayoutEffect(() => {
    if (!open || !button.current || !pop.current) {
      setPlace(null);
      return;
    }
    const b = button.current.getBoundingClientRect();
    const p = pop.current.getBoundingClientRect();
    const left = Math.max(MARGIN, Math.min(b.left, window.innerWidth - p.width - MARGIN));
    const below = b.bottom + 4;
    const top = below + p.height + MARGIN <= window.innerHeight ? below : Math.max(MARGIN, b.top - p.height - 4);
    setPlace({ left, top });
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    const outside = (ev: MouseEvent) => {
      if (!wrap.current?.contains(ev.target as Node)) close();
    };
    document.addEventListener("mousedown", outside);
    // It is placed once: anything that moves the word closes it.
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    window.addEventListener("hashchange", close);
    return () => {
      document.removeEventListener("mousedown", outside);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("hashchange", close);
    };
  }, [open]);

  if (!e) return <>{children}</>;
  return (
    <span
      className="term-wrap"
      ref={wrap}
      onKeyDown={(ev) => {
        if (ev.key === "Escape" && open) {
          ev.stopPropagation();
          setOpen(false);
          button.current?.focus();
        }
      }}
      onBlur={(ev) => {
        if (!wrap.current?.contains(ev.relatedTarget as Node | null)) setOpen(false);
      }}
    >
      <button
        ref={button}
        type="button"
        className="term"
        title={open ? undefined : e.short}
        aria-expanded={open}
        aria-controls={open ? popId : undefined}
        onClick={(ev) => {
          ev.stopPropagation();
          setOpen((v) => !v);
        }}
      >
        {children ?? e.term}
      </button>
      {open && (
        <span
          ref={pop}
          id={popId}
          role="note"
          className="term-pop"
          tabIndex={-1}
          style={place ? { left: place.left, top: place.top } : { left: 0, top: 0, visibility: "hidden" }}
        >
          <strong>{e.term}</strong>
          <span>{e.short}</span>
          <a href={href({ page: "glossary", term: e.id })}>Open in the glossary</a>
        </span>
      )}
    </span>
  );
}

/** Running text with the first mention of each of these glossary terms made a `Term`. */
export function Glossed({ text, terms }: { text: string; terms: readonly string[] }) {
  return (
    <>
      {glossText(text, terms).map((part, i) =>
        part.id ? (
          <Term key={i} id={part.id}>
            {part.text}
          </Term>
        ) : (
          part.text
        ),
      )}
    </>
  );
}
