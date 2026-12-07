import { type FormEvent, type ReactNode, useState } from "react";
import { call } from "../api/client";
import type { SettingsView as Settings } from "../api/types";
import { ErrorBox, Loading, useLoad } from "../components/bits";

type KeyCommand = "settings_set_etherscan_key" | "settings_set_alchemy_key";

/** Settings kept on this computer: the Etherscan key every Ethereum trace and lookup reads with
 * (ADR-0018) and the Alchemy key "Verify facts" checks Ethereum facts with (ADR-0019). A key is
 * never shown again once saved. */
export function SettingsView() {
  const loaded = useLoad(() => call("settings_get", {}), []);
  const [settings, setSettings] = useState<Settings | null>(null);
  const current = settings ?? loaded.data;

  return (
    <div className="page">
      <div className="page-inner">
        <header style={{ display: "grid", gap: 8 }}>
          <h1>Settings</h1>
          <p className="muted" style={{ maxWidth: "70ch" }}>
            Kept on this computer only.
          </p>
        </header>
        {loaded.loading && !current && <Loading what="Reading settings…" />}
        <ErrorBox error={loaded.error} />

        <KeySection
          id="etherscan-key"
          title="Etherscan key (needed for Ethereum)"
          command="settings_set_etherscan_key"
          set={current?.etherscan_key_set}
          end={current?.etherscan_key_end}
          check={current?.etherscan_check}
          onSaved={setSettings}
          inputLabel="Etherscan API key"
          placeholder="34 letters and digits"
          savedText="Ethereum traces and lookups read from Etherscan."
          missingText="No key saved: Ethereum traces and lookups cannot run until you add one."
          intro={
            <>
              <p className="small" style={{ maxWidth: "75ch" }}>
                ChainTrail reads Ethereum from Etherscan only: transactions, address details, balances and address
                histories. Etherscan needs a free API key, so{" "}
                <strong>Ethereum traces and lookups need your own key</strong>. Bitcoin and Tron need none.
              </p>
              <ol className="small" style={{ display: "grid", gap: 4, margin: 0, paddingLeft: 20, maxWidth: "75ch" }}>
                <li>
                  Create a free account at{" "}
                  <a href="https://etherscan.io/register" target="_blank" rel="noreferrer noopener">
                    etherscan.io/register
                  </a>
                  .
                </li>
                <li>
                  Open <strong>API Keys</strong> in your account and press <strong>Add</strong> (any name will do). The{" "}
                  <a href="https://docs.etherscan.io/set-up-your-api-key" target="_blank" rel="noreferrer noopener">
                    Etherscan guide
                  </a>{" "}
                  shows where.
                </li>
                <li>Copy the key (34 letters and digits), paste it below and press Save. It is tried once before it is kept.</li>
              </ol>
            </>
          }
          privacy={
            <>
              The key stays on this computer (a settings file in your ChainTrail data folder, readable by your account
              only). It is sent only to api.etherscan.io, inside the requests that read Ethereum data, which is how
              Etherscan reads keys. It is never shown again, and never goes into reports, exports or logs. Etherscan's
              free plan allows 3 requests a second and 100,000 a day: ChainTrail keeps under the first, and a trace of 20
              addresses takes a few hundred requests.
            </>
          }
        />

        <KeySection
          id="alchemy-key"
          title="Alchemy key (needed to verify Ethereum facts)"
          command="settings_set_alchemy_key"
          set={current?.alchemy_key_set}
          end={current?.alchemy_key_end}
          check={current?.alchemy_check}
          onSaved={setSettings}
          inputLabel="Alchemy API key"
          placeholder="the API key of your Alchemy app"
          savedText="Verify facts checks Ethereum facts against Alchemy."
          missingText="No key saved: Verify facts can check only about the last week of Ethereum facts, so older traces stay not verified."
          intro={
            <>
              <p className="small" style={{ maxWidth: "75ch" }}>
                <strong>Verify facts</strong> checks what a trace read from Etherscan against a second, independent
                source: Alchemy's archive node (every transaction's receipt) and its transfer lists (internal transfers,
                whole address histories, activity counts). Alchemy needs a free API key. Without one, only a free public
                node checks Ethereum facts, and it keeps about a week of receipts.
              </p>
              <ol className="small" style={{ display: "grid", gap: 4, margin: 0, paddingLeft: 20, maxWidth: "75ch" }}>
                <li>
                  Create a free account at{" "}
                  <a href="https://dashboard.alchemy.com/signup" target="_blank" rel="noreferrer noopener">
                    dashboard.alchemy.com
                  </a>{" "}
                  (no card needed).
                </li>
                <li>
                  Create an app with <strong>Ethereum Mainnet</strong> enabled and open its <strong>API Key</strong>.
                </li>
                <li>Copy the key, paste it below and press Save. It is tried once before it is kept.</li>
              </ol>
            </>
          }
          privacy={
            <>
              The key stays on this computer, like the Etherscan key. It is sent only to eth-mainnet.g.alchemy.com, in
              the address of the requests Verify facts makes, which is how Alchemy reads keys. It is never shown again,
              and never goes into reports, exports or logs. Alchemy's free plan allows 30 million compute units a month;
              verifying a trace of 100 transactions uses a few tens of thousands.
            </>
          }
        />
      </div>
    </div>
  );
}

function KeySection(props: {
  id: string;
  title: string;
  command: KeyCommand;
  set: boolean | undefined;
  end: string | null | undefined;
  check: string | undefined;
  onSaved: (s: Settings) => void;
  inputLabel: string;
  placeholder: string;
  savedText: string;
  missingText: string;
  intro: ReactNode;
  privacy: ReactNode;
}) {
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const send = async (value: string) => {
    setError(null);
    setBusy(true);
    try {
      props.onSaved(await call(props.command, { key: value }));
      setKey("");
    } catch (err) {
      setError(err);
    } finally {
      setBusy(false);
    }
  };
  const save = (e: FormEvent) => {
    e.preventDefault();
    void send(key.trim());
  };
  const known = props.set !== undefined;

  return (
    <section className="panel" style={{ display: "grid", gap: 12 }} aria-labelledby={props.id}>
      <h2 id={props.id}>{props.title}</h2>
      {props.intro}
      {known && (
        <p className="small" role="status">
          {props.set ? (
            <>
              A key ending in <strong className="mono">…{props.end}</strong> is saved: {props.savedText}
            </>
          ) : (
            <>{props.missingText}</>
          )}
        </p>
      )}
      {props.check && (
        <p className="small" role="status">
          {props.check}
        </p>
      )}
      <form onSubmit={save} style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "end" }}>
        <label className="field" style={{ flex: "1 1 22rem" }}>
          <span>{props.set ? "Replace the key" : props.inputLabel}</span>
          <input
            className="mono"
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={props.placeholder}
            aria-describedby={`${props.id}-privacy`}
          />
        </label>
        <button className="btn primary" type="submit" disabled={busy || key.trim().length === 0}>
          {busy ? "Trying the key…" : "Save"}
        </button>
        {props.set && (
          <button className="btn" type="button" onClick={() => void send("")} disabled={busy}>
            Remove key
          </button>
        )}
      </form>
      <ErrorBox error={error} />
      <p id={`${props.id}-privacy`} className="muted small" style={{ maxWidth: "75ch" }}>
        {props.privacy}
      </p>
    </section>
  );
}
