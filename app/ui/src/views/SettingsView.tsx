import { type FormEvent, type ReactNode, useState } from "react";
import { call } from "../api/client";
import type { SettingsView as Settings } from "../api/types";
import { ErrorBox, Loading, useLoad } from "../components/bits";

type KeyCommand =
  | "settings_set_etherscan_key"
  | "settings_set_alchemy_key"
  | "settings_set_trongrid_key"
  | "settings_set_tronscan_key";

/** Settings kept on this computer: the Etherscan key every Ethereum trace and lookup reads with
 * (ADR-0018), the Alchemy key "Verify facts" checks Ethereum facts with (ADR-0019), and the
 * optional TronGrid and Tronscan keys that make Tron faster (ADR-0020). A key is never shown
 * again once saved. */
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
              <p className="small" data-testid="etherscan-terms" style={{ maxWidth: "75ch" }}>
                <strong>Who may use a free key.</strong> Under{" "}
                <a href="https://etherscan.io/apiterms" target="_blank" rel="noreferrer noopener">
                  Etherscan's API terms
                </a>
                , a free key is for personal and research use only. Use by or for a business or organisation (an
                exchange, a firm, an agency, compliance or reporting work) needs a paid Etherscan plan. Which plan you
                need is your responsibility; ChainTrail sells nothing and passes no data to anyone.
              </p>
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

        <KeySection
          id="trongrid-key"
          title="TronGrid key (optional: faster Tron)"
          command="settings_set_trongrid_key"
          set={current?.trongrid_key_set}
          end={current?.trongrid_key_end}
          check={current?.trongrid_check}
          onSaved={setSettings}
          inputLabel="TronGrid API key"
          placeholder="like 1a2b3c4d-…"
          savedText="Tron traces and Verify facts send it to TronGrid, which allows them more requests."
          missingText="No key saved: Tron works without one, at the slower pace TronGrid allows anyone."
          intro={
            <>
              <p className="small" style={{ maxWidth: "75ch" }}>
                Tron traces read from TronGrid, and <strong>Verify facts</strong> checks Tron facts against TronGrid's
                node and Tronscan. Both work without a key, but limit requests without one, so long Tron traces are slow.
                A free key raises the limit; nothing else changes.
              </p>
              <ol className="small" style={{ display: "grid", gap: 4, margin: 0, paddingLeft: 20, maxWidth: "75ch" }}>
                <li>
                  Create a free account at{" "}
                  <a href="https://www.trongrid.io/" target="_blank" rel="noreferrer noopener">
                    trongrid.io
                  </a>
                  .
                </li>
                <li>
                  In its dashboard, open <strong>API Keys</strong> and create one (any name will do).
                </li>
                <li>Copy the key, paste it below and press Save. It is tried once before it is kept.</li>
              </ol>
              <p className="small" style={{ maxWidth: "75ch" }}>
                On the key's own settings page, leave the User-Agent, API and contract-address allowlists and JWT off:
                with any of them on, TronGrid refuses ChainTrail's requests.
              </p>
            </>
          }
          privacy={
            <>
              The key stays on this computer, like the others. It is sent only to api.trongrid.io, in the
              TRON-PRO-API-KEY header of its requests, which is how TronGrid reads keys. It is never shown again, and
              never goes into reports, exports or logs.
            </>
          }
        />

        <KeySection
          id="tronscan-key"
          title="Tronscan key (optional: faster Tron checks)"
          command="settings_set_tronscan_key"
          set={current?.tronscan_key_set}
          end={current?.tronscan_key_end}
          check={current?.tronscan_check}
          onSaved={setSettings}
          inputLabel="Tronscan API key"
          placeholder="like 1a2b3c4d-…"
          savedText="Tron traces and Verify facts send it to Tronscan, which allows them more requests."
          missingText="No key saved: Tronscan works without one, at about one request a second."
          intro={
            <>
              <p className="small" style={{ maxWidth: "75ch" }}>
                Tronscan is a second, independent operator: Verify facts checks Tron transactions, whole histories
                and activity counts against it, and traces ask it for address details and block heights. A free key
                lets these go faster.
              </p>
              <ol className="small" style={{ display: "grid", gap: 4, margin: 0, paddingLeft: 20, maxWidth: "75ch" }}>
                <li>
                  Sign in at{" "}
                  <a href="https://tronscan.org/" target="_blank" rel="noreferrer noopener">
                    tronscan.org
                  </a>
                  , open <strong>Developer</strong>, then <strong>API</strong>.
                </li>
                <li>
                  Press <strong>Create API Key</strong> (any name will do).
                </li>
                <li>Copy the key, paste it below and press Save. It is tried once before it is kept.</li>
              </ol>
              <p className="small" style={{ maxWidth: "75ch" }}>
                Tronscan's terms exclude citizens and residents of some places (mainland China, Taiwan, Hong Kong, the
                United States and Singapore) and sanctioned parties: check that you may use it. This applies with or
                without a key.
              </p>
            </>
          }
          privacy={
            <>
              The key stays on this computer, like the others. It is sent only to apilist.tronscanapi.com, in the
              TRON-PRO-API-KEY header of its requests. It is never shown again, and never goes into reports, exports or
              logs.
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
