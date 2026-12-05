import { type FormEvent, useState } from "react";
import { call } from "../api/client";
import type { SettingsView as Settings } from "../api/types";
import { ErrorBox, Loading, useLoad } from "../components/bits";

/** Settings kept on this computer: the Etherscan key that lets "Verify facts" check Ethereum
 * facts of any age (ADR-0016). The key is never shown again once saved. */
export function SettingsView() {
  const loaded = useLoad(() => call("settings_get", {}), []);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const current = settings ?? loaded.data;

  const save = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      setSettings(await call("settings_set_etherscan_key", { key: key.trim() }));
      setKey("");
    } catch (err) {
      setError(err);
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    setError(null);
    setBusy(true);
    try {
      setSettings(await call("settings_set_etherscan_key", { key: "" }));
    } catch (err) {
      setError(err);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="page">
      <div className="page-inner">
        <header style={{ display: "grid", gap: 8 }}>
          <h1>Settings</h1>
          <p className="muted" style={{ maxWidth: "70ch" }}>
            Kept on this computer only.
          </p>
        </header>

        <section className="panel" style={{ display: "grid", gap: 12 }} aria-labelledby="etherscan-key">
          <h2 id="etherscan-key">Etherscan key (checking Ethereum facts)</h2>
          <p className="small" style={{ maxWidth: "75ch" }}>
            <strong>Verify facts</strong> checks every fact a trace read against a second, independent source. For
            Ethereum, the free public node it uses without a key keeps only about the last week of history and sees no
            internal transfers, so older facts stay <em>not verified</em>. With your own free Etherscan key, the whole
            history can be checked.
          </p>
          <p className="small" style={{ maxWidth: "75ch" }}>
            With a key saved, traces also read Ethereum address histories from Etherscan instead of Blockscout, whose
            histories were found to miss some transfers and to carry wrong fees for some transactions. Transactions and
            address details still come from Blockscout.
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

          {loaded.loading && !current && <Loading what="Reading settings…" />}
          {current && (
            <p className="small" role="status">
              {current.etherscan_key_set ? (
                <>
                  A key ending in <strong className="mono">…{current.etherscan_key_end}</strong> is saved: Ethereum facts of
                  any age can be checked.
                </>
              ) : (
                <>No key saved: Ethereum facts older than about a week cannot be checked yet.</>
              )}
            </p>
          )}
          {current?.etherscan_check && (
            <p className="small" role="status">
              {current.etherscan_check}
            </p>
          )}

          <form onSubmit={save} style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "end" }}>
            <label className="field" style={{ flex: "1 1 22rem" }}>
              <span>{current?.etherscan_key_set ? "Replace the key" : "Etherscan API key"}</span>
              <input
                className="mono"
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={key}
                onChange={(e) => setKey(e.target.value)}
                placeholder="34 letters and digits"
                aria-describedby="etherscan-privacy"
              />
            </label>
            <button className="btn primary" type="submit" disabled={busy || key.trim().length === 0}>
              {busy ? "Trying the key…" : "Save"}
            </button>
            {current?.etherscan_key_set && (
              <button className="btn" type="button" onClick={() => void remove()} disabled={busy}>
                Remove key
              </button>
            )}
          </form>
          <ErrorBox error={error ?? loaded.error} />
          <p id="etherscan-privacy" className="muted small" style={{ maxWidth: "75ch" }}>
            The key stays on this computer (a settings file in your ChainTrail data folder, readable by your account
            only). It is sent only to api.etherscan.io, inside the requests that check Ethereum facts, which is how
            Etherscan reads keys. It is never shown again, and never goes into reports, exports or logs. Etherscan's
            free plan allows 3 requests a second and 100,000 a day: plenty for verifying traces (ChainTrail keeps
            under that).
          </p>
        </section>
      </div>
    </div>
  );
}
