import { type FormEvent, type ReactNode, useState } from "react";
import { call } from "../api/client";
import type { SettingsView as Settings } from "../api/types";
import { ErrorBox, Loading, useLoad } from "../components/bits";

type KeyCommand =
  | "settings_set_alchemy_key"
  | "settings_set_infura_key"
  | "settings_set_trongrid_key"
  | "settings_set_tronscan_key";

/** Settings kept on this computer: the Alchemy key every Ethereum trace and lookup reads with,
 * the Infura key "Verify facts" checks Ethereum and rollup facts with (ADR-0023, ADR-0026), and the optional TronGrid
 * and Tronscan keys that make Tron faster (ADR-0020). A key is never shown again once saved. */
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
          id="alchemy-key"
          title="Alchemy key (needed for Ethereum, Arbitrum, OP Mainnet and Base)"
          command="settings_set_alchemy_key"
          set={current?.alchemy_key_set}
          end={current?.alchemy_key_end}
          check={current?.alchemy_check}
          onSaved={setSettings}
          inputLabel="Alchemy API key"
          placeholder="the API key of your Alchemy app"
          savedText="Ethereum, Arbitrum, OP Mainnet and Base traces and lookups read from Alchemy."
          missingText="No key saved: Ethereum, Arbitrum, OP Mainnet and Base traces and lookups cannot run until you add one."
          intro={
            <>
              <p className="small" style={{ maxWidth: "75ch" }}>
                ChainTrail reads Ethereum and its rollups Arbitrum One, OP Mainnet and Base from Alchemy: transactions,
                address details, balances and address histories. Alchemy needs a free API key, so{" "}
                <strong>traces and lookups on these chains need your own key</strong> (one key serves all four).
                Bitcoin and Tron need none.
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
                  Create an app with <strong>Ethereum Mainnet</strong> enabled (and <strong>Arbitrum</strong>,{" "}
                  <strong>OP Mainnet</strong> and <strong>Base</strong> mainnets, to trace there) and open its{" "}
                  <strong>API Key</strong>.
                </li>
                <li>Copy the key, paste it below and press Save. It is tried once before it is kept.</li>
              </ol>
            </>
          }
          privacy={
            <>
              The key stays on this computer (a settings file in your ChainTrail data folder, readable by your account
              only). It is sent only to Alchemy's hosts (eth-, arb-, opt- and base-mainnet.g.alchemy.com): in a request
              header when traces read these chains, and
              in the request address when Verify facts checks traces made before ChainTrail read Ethereum from Alchemy.
              It is never shown again, and never goes into reports, exports or logs. Alchemy's free plan allows 30
              million compute units a month; ChainTrail keeps under its per-second limit, and a trace of 20 addresses
              uses a few tens of thousands.
            </>
          }
        />

        <KeySection
          id="infura-key"
          title="Infura key (needed to verify Ethereum, Arbitrum, OP Mainnet and Base facts)"
          command="settings_set_infura_key"
          set={current?.infura_key_set}
          end={current?.infura_key_end}
          check={current?.infura_check}
          onSaved={setSettings}
          inputLabel="Infura API key"
          placeholder="32 letters a-f and digits"
          savedText="Verify facts checks Ethereum, Arbitrum, OP Mainnet and Base facts against Infura."
          missingText="No key saved: Verify facts can check only about the last week of Ethereum facts, so older traces stay not verified, and cannot check Arbitrum, OP Mainnet or Base traces at all."
          intro={
            <>
              <p className="small" style={{ maxWidth: "75ch" }}>
                <strong>Verify facts</strong> checks what a trace read from Alchemy against a second, independent
                source: Infura's archive node. It checks every transaction against Infura's own copy; internal
                transfers and whole ether histories by balances and transaction counts; token histories by Infura's
                event search, or by token balances when the window is too wide. What it cannot check is listed as not
                verified, never as passed. Infura needs a free API key. Without one, only a free public node checks
                Ethereum facts, and it keeps about a week of receipts.
              </p>
              <ol className="small" style={{ display: "grid", gap: 4, margin: 0, paddingLeft: 20, maxWidth: "75ch" }}>
                <li>
                  Create a free account at{" "}
                  <a href="https://app.infura.io/register" target="_blank" rel="noreferrer noopener">
                    app.infura.io
                  </a>{" "}
                  (no card needed).
                </li>
                <li>
                  Open <strong>API Keys</strong>; the first key is made for you (it must allow{" "}
                  <strong>Ethereum Mainnet</strong>, and to verify those traces <strong>Arbitrum</strong>,{" "}
                  <strong>Optimism</strong> and <strong>Base</strong> mainnets).
                </li>
                <li>Copy the key (32 letters a-f and digits), paste it below and press Save. It is tried once before it is kept.</li>
              </ol>
            </>
          }
          privacy={
            <>
              The key stays on this computer, like the others. It is sent only to Infura (mainnet.infura.io, and the
              arbitrum-, optimism- and base-mainnet.infura.io nodes for those traces), in the address of the requests Verify facts makes, which is the only way Infura reads keys. It is never shown again, and
              never goes into reports, exports or logs. Infura's free plan allows 3 million credits a day; ChainTrail
              keeps under its per-second limit, and verifying a trace of 100 transactions uses a few tens of thousands.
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
