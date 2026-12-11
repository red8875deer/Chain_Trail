import { type MouseEvent, useEffect, useState } from "react";
import { call, isMock } from "./api/client";
import type { StatusView } from "./api/types";
import { StatusContext } from "./components/Advanced";
import { ErrorBox } from "./components/bits";
import { CaseProvider } from "./components/CaseNotes";
import { Search } from "./components/Search";
import { Shortcuts } from "./components/Shortcuts";
import { TaskCount, TaskStrip } from "./components/TaskStrip";
import { useCurrentCase } from "./lib/cases";
import { extractId, formatInt } from "./lib/format";
import { storeLevel, useAdvanced } from "./lib/level";
import { addRecent, recentEntry } from "./lib/recent";
import { go, href, useRoute } from "./lib/route";
import { useSaveStatus } from "./lib/saveStatus";
import { tasks } from "./lib/tasks";
import { AccountAddressView } from "./views/AccountAddressView";
import { AccountTraceView } from "./views/AccountTraceView";
import { AccountTxView } from "./views/AccountTxView";
import { AddressView } from "./views/AddressView";
import { CaseTraceView } from "./views/CaseTraceView";
import { CasesView } from "./views/CasesView";
import { CaseView } from "./views/CaseView";
import { GlossaryView } from "./views/GlossaryView";
import { Home } from "./views/Home";
import { LabelsView } from "./views/LabelsView";
import { SettingsView } from "./views/SettingsView";
import { TraceView } from "./views/TraceView";
import { TxView } from "./views/TxView";

function Logo() {
  return (
    <svg viewBox="0 0 32 32" aria-hidden="true">
      <rect width="32" height="32" rx="7" fill="var(--ink)" />
      <path d="M9 21 L16 11 L23 18.5" fill="none" stroke="var(--surface)" strokeWidth="2.2" strokeLinecap="round" />
      <path d="M16 11 L19.5 24" stroke="var(--muted)" strokeWidth="1.4" strokeLinecap="round" />
      <circle cx="9" cy="21" r="3" fill="var(--surface)" />
      <circle cx="16" cy="11" r="2.5" fill="var(--surface)" />
      <circle cx="23" cy="18.5" r="3.4" fill="var(--amber)" />
      <circle cx="23" cy="18.5" r="1.4" fill="var(--ink)" />
    </svg>
  );
}

/** Whether changes to cases reached the case files: shown once something was written. */
function SaveIndicator() {
  const s = useSaveStatus();
  if (s.state === "idle") return null;
  const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return (
    <span
      className={`save-status save-${s.state}`}
      role="status"
      title={s.state === "failed" ? s.message : "Changes to cases are written to the case files on this computer"}
    >
      {s.state === "saving" && "Saving…"}
      {s.state === "saved" && `Saved ${time(s.at)}`}
      {s.state === "failed" && `Not saved (${time(s.at)}): ${s.message}`}
    </span>
  );
}

/** Standard or Advanced view (lib/level.ts): how much technical detail is shown. */
function LevelSwitch() {
  const advanced = useAdvanced();
  return (
    <button
      type="button"
      className="level-switch"
      role="switch"
      aria-checked={advanced}
      title="Advanced view adds rule ids, raw fields, the data source and times. It changes only what is shown, never a trace or what is saved."
      onClick={() => storeLevel(advanced ? "standard" : "advanced")}
    >
      <span className="level-track" aria-hidden="true">
        <i />
      </span>
      Advanced
    </button>
  );
}

/** The skip link moves the focus without touching the address: routes live in the hash. */
function skipToMain(e: MouseEvent<HTMLAnchorElement>) {
  e.preventDefault();
  document.getElementById("main")?.focus();
}

export function App() {
  const route = useRoute();
  const [searchError, setSearchError] = useState<unknown>(null);
  const [status, setStatus] = useState<StatusView | null>(null);
  const current = useCurrentCase();

  useEffect(() => {
    call("status", {}).then(setStatus, () => setStatus(null));
  }, []);

  useEffect(() => setSearchError(null), [route]);
  // Closing or reloading the window stops every trace and check that is running (leaving a
  // page does not: they stay listed in the strip at the bottom, ADR-0036 stage 6).
  useEffect(() => {
    const leave = () => tasks.stopAll();
    window.addEventListener("pagehide", leave);
    return () => window.removeEventListener("pagehide", leave);
  }, []);
  // Addresses, transactions and traces opened, for the list on the start page.
  useEffect(() => {
    const e = recentEntry(route);
    if (e) addRecent(e);
  }, [route]);

  const lookup = async (text: string) => {
    // Explorer links are accepted: the transaction id or address is taken from them.
    const q = extractId(text);
    if (!q) return;
    setSearchError(null);
    try {
      const r = await call("resolve", { query: q });
      if (r.kind === "transaction") {
        // Bitcoin and Tron ids look alike: the service says which chain has it.
        if (r.chain === "bitcoin") go({ page: "tx", txid: r.txid });
        else go({ page: "atx", chain: r.chain, hash: r.txid });
      } else if (!r.supported) go({ page: "labels", address: r.address });
      else if (r.chain === "bitcoin") go({ page: "address", address: r.address });
      else go({ page: "aaddress", chain: r.chain, address: r.address });
    } catch (err) {
      setSearchError(err);
    }
  };

  let page;
  switch (route.page) {
    case "home":
      page = <Home />;
      break;
    case "address":
      page = <AddressView key={route.address} address={route.address} />;
      break;
    case "tx":
      page = <TxView key={route.txid} txid={route.txid} />;
      break;
    case "trace":
      page = <TraceView params={route.params} />;
      break;
    case "atx":
      page = <AccountTxView key={`${route.chain}:${route.hash}`} chain={route.chain} hash={route.hash} />;
      break;
    case "atrace":
      page = <AccountTraceView key={route.chain} chain={route.chain} params={route.params} />;
      break;
    case "aaddress":
      page = <AccountAddressView key={`${route.chain}:${route.address}`} chain={route.chain} address={route.address} />;
      break;
    case "labels":
      page = <LabelsView key={route.address ?? ""} address={route.address} />;
      break;
    case "settings":
      page = <SettingsView />;
      break;
    case "glossary":
      page = <GlossaryView key={route.term ?? ""} term={route.term} />;
      break;
    case "cases":
      page = <CasesView />;
      break;
    case "case":
      page = <CaseView key={route.id} id={route.id} />;
      break;
    case "ctrace":
      page = (
        <CaseTraceView
          key={`${route.id}/${route.trace}/${route.lead ?? ""}`}
          id={route.id}
          trace={route.trace}
          lead={route.lead}
        />
      );
      break;
  }
  const casePage = route.page === "cases" || route.page === "case" || route.page === "ctrace";

  return (
    <div className="app">
      <a className="skip-link" href="#main" onClick={skipToMain}>
        Skip to content
      </a>
      <header className="app-header">
        {isMock && (
          <p className="mock-banner" role="note">
            Demo data, no network: recorded Bitcoin traces and recorded court cases on Ethereum and Tron; other Ethereum
            and Tron answers are made-up examples. Any transaction id shows a recorded trace.
          </p>
        )}
        {(status?.warnings?.length ?? 0) > 0 && (
          <div className="mock-banner" role="alert">
            {status!.warnings!.map((w) => (
              <p key={w} style={{ margin: 0 }}>
                {w}
              </p>
            ))}
          </div>
        )}
        <div className="topbar">
          <a className="brand" href={href({ page: "home" })}>
            <Logo />
            ChainTrail
          </a>
          <Search onLookup={(q) => void lookup(q)} />
          <nav className="nav" aria-label="Main">
            <a
              href={href({ page: "trace", params: null })}
              aria-current={route.page === "trace" || route.page === "atrace" ? "page" : undefined}
            >
              Trace
            </a>
            <a href={href({ page: "cases" })} aria-current={casePage ? "page" : undefined}>
              Cases
            </a>
            <a href={href({ page: "labels" })} aria-current={route.page === "labels" ? "page" : undefined}>
              Labels
            </a>
            <a href={href({ page: "glossary" })} aria-current={route.page === "glossary" ? "page" : undefined}>
              Glossary
            </a>
            <a href={href({ page: "settings" })} aria-current={route.page === "settings" ? "page" : undefined}>
              Settings
            </a>
          </nav>
          <LevelSwitch />
          <Shortcuts />
          {current && (
            <a
              className="current-case"
              href={href({ page: "case", id: current.id })}
              title="The case new traces and notes go into. Open it to change cases."
            >
              Case: <strong>{current.title}</strong>
            </a>
          )}
          <TaskCount />
          <SaveIndicator />
          {status && (
            <span className="status" title={`Data from ${status.provider}`}>
              {formatInt(status.labelled_addresses)} labelled addresses
            </span>
          )}
        </div>
      </header>
      <main id="main" className="app-main" tabIndex={-1}>
        {searchError ? (
          <div className="search-error">
            <ErrorBox error={searchError} />
          </div>
        ) : null}
        {/* Notes on addresses and transactions go into the current case; case pages provide
          their own case. */}
        <StatusContext.Provider value={status}>
          {casePage ? page : <CaseProvider id={current?.id}>{page}</CaseProvider>}
        </StatusContext.Provider>
      </main>
      <TaskStrip />
    </div>
  );
}
