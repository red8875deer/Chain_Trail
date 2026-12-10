// The list of keyboard shortcuts (ADR-0036 stage 6): a button in the top bar and Ctrl+/ open
// it over the page, so reading it loses nothing on screen. While it is open the focus stays
// inside it; closing it gives the focus back to where it was.

import { type KeyboardEvent, useEffect, useId, useRef, useState } from "react";
import { SHORTCUTS, isMac, keyName, opensSheet } from "../lib/shortcuts";

export function Shortcuts() {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const mac = isMac();

  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (!opensSheet(e)) return;
      e.preventDefault();
      setOpen((o) => !o);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <>
      <button
        ref={button}
        type="button"
        className="btn subtle shortcuts-open"
        aria-haspopup="dialog"
        aria-expanded={open}
        title={`Keyboard shortcuts (${keyName("Mod", mac)}+/)`}
        onClick={() => setOpen(true)}
      >
        Shortcuts
      </button>
      {open && <Sheet mac={mac} onClose={() => setOpen(false)} opener={button.current} />}
    </>
  );
}

function Sheet({ mac, onClose, opener }: { mac: boolean; onClose: () => void; opener: HTMLElement | null }) {
  const box = useRef<HTMLDivElement>(null);
  const title = useId();

  // The focus goes in, and back where it was on the way out (to the button when that is gone).
  useEffect(() => {
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    box.current?.focus();
    return () => {
      const back = before && before.isConnected && before !== document.body ? before : opener;
      back?.focus();
    };
  }, [opener]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
      return;
    }
    if (e.key !== "Tab" || !box.current) return;
    // Tab stays among the sheet's own controls.
    const stops = [...box.current.querySelectorAll<HTMLElement>("button, a[href]")];
    const first = stops[0];
    const last = stops[stops.length - 1];
    if (!first || !last) return;
    const at = document.activeElement;
    if (e.shiftKey && (at === first || at === box.current)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && at === last) {
      e.preventDefault();
      first.focus();
    }
  };

  // A click beside the sheet closes it: one that both began and ended there (a text selection
  // dragged out of the sheet does not).
  const pressedBeside = useRef(false);
  return (
    <div
      className="sheet-backdrop"
      onMouseDown={(e) => (pressedBeside.current = e.target === e.currentTarget)}
      onClick={(e) => pressedBeside.current && e.target === e.currentTarget && onClose()}
    >
      <div ref={box} className="sheet" role="dialog" aria-modal="true" aria-labelledby={title} tabIndex={-1} onKeyDown={onKeyDown}>
        <div className="sheet-head">
          <h2 id={title}>Keyboard shortcuts</h2>
          <button type="button" className="btn subtle" onClick={onClose}>
            Close
          </button>
        </div>
        <p className="muted small">Everything here can also be done with the pointer. Letters act only where the list says so: typing never sets anything off.</p>
        <div className="sheet-groups">
          {SHORTCUTS.map((g) => (
            <section key={g.where} aria-label={g.where}>
              <h3>{g.where}</h3>
              {g.when && <p className="muted small">{g.when}</p>}
              <dl className="keys">
                {g.items.map((s) => (
                  <div key={`${s.keys.map((c) => c.join("+")).join(" ")} ${s.does}`}>
                    <dt>
                      {s.keys.map((combo, i) => (
                        <span key={combo.join("+")} className="key-combo">
                          {i > 0 && <span className="muted"> or </span>}
                          {combo.map((k, j) => (
                            <span key={k}>
                              {j > 0 && "+"}
                              <kbd>{keyName(k, mac)}</kbd>
                            </span>
                          ))}
                        </span>
                      ))}
                    </dt>
                    <dd>{s.does}</dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
          <section aria-label="Motion">
            <h3>Motion</h3>
            <p className="small">
              ChainTrail follows your system’s “reduce motion” setting. With it on, the graph jumps to its new view instead of gliding there, and nothing
              fades or sweeps.
            </p>
          </section>
        </div>
      </div>
    </div>
  );
}
