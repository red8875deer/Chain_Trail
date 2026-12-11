import { type FormEvent, useId, useState } from "react";
import { call } from "../api/client";
import type { SettingsView } from "../api/types";
import { KEY_NAMES, type NeededKey, keysChanged } from "../lib/keys";
import { href } from "../lib/route";
import { ErrorBox } from "./bits";

const SIGN_UP: Record<NeededKey, { url: string; host: string }> = {
  alchemy: { url: "https://dashboard.alchemy.com/signup", host: "dashboard.alchemy.com" },
  infura: { url: "https://app.infura.io/register", host: "app.infura.io" },
};

/** How to get a free key, in three steps: written once, shown in Settings and wherever a page
 * stops for the key (ADR-0040). */
export function KeySteps({ which }: { which: NeededKey }) {
  const s = SIGN_UP[which];
  return (
    <ol className="small key-steps">
      <li>
        Create a free account at{" "}
        <a href={s.url} target="_blank" rel="noreferrer noopener">
          {s.host}
        </a>{" "}
        (no card needed).
      </li>
      {which === "alchemy" ? (
        <li>
          Create an app with <strong>Ethereum Mainnet</strong> enabled (and <strong>Arbitrum</strong>,{" "}
          <strong>OP Mainnet</strong> and <strong>Base</strong> mainnets, to trace there) and open its{" "}
          <strong>API Key</strong>.
        </li>
      ) : (
        <li>
          Open <strong>API Keys</strong>; the first key is made for you (it must allow <strong>Ethereum Mainnet</strong>, and
          to verify those traces <strong>Arbitrum</strong>, <strong>Optimism</strong> and <strong>Base</strong> mainnets).
        </li>
      )}
      <li>
        Copy the key (or the whole endpoint address shown beside it: only the key is kept), paste it below and press
        Save. It is tried once before it is kept.
      </li>
    </ol>
  );
}

/** What the key opens, in one line. */
const UNLOCKS: Record<NeededKey, string> = {
  alchemy:
    "Ethereum, Arbitrum, OP Mainnet and Base are read from Alchemy, which needs a free key of your own. One key serves all four; Bitcoin and Tron need none.",
  infura:
    "Verify facts checks Ethereum, Arbitrum, OP Mainnet and Base facts against Infura, a second independent source, which needs a free key of your own.",
};

/** The guided setup of one free key, shown in place (ADR-0040): why it is needed, the three
 * steps, a paste field. Once the provider accepts the key, every page that stopped for it is
 * told (`keysChanged`) and carries on by itself. */
export function KeySetup({
  which,
  title,
  onSaved,
}: {
  which: NeededKey;
  /** The heading; by default "One free key, about a minute". */
  title?: string;
  onSaved?: (s: SettingsView) => void;
}) {
  const id = useId();
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [check, setCheck] = useState<string | null>(null);
  const name = KEY_NAMES[which];

  const save = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      const s = await call(which === "alchemy" ? "settings_set_alchemy_key" : "settings_set_infura_key", {
        key: key.trim(),
      });
      setKey("");
      setCheck((which === "alchemy" ? s.alchemy_check : s.infura_check) ?? `${name} key saved.`);
      onSaved?.(s);
      keysChanged(which);
    } catch (err) {
      setError(err);
    } finally {
      setBusy(false);
    }
  };

  if (check)
    return (
      <section className="key-setup key-setup-done" aria-labelledby={`${id}-h`} role="status">
        <h3 id={`${id}-h`}>{name} key saved</h3>
        <p className="small">
          {check}{" "}
          {which === "alchemy" ? "Carrying on with what you asked for." : "Press Verify facts again to check with it."}
        </p>
      </section>
    );

  return (
    <section className="key-setup" aria-labelledby={`${id}-h`}>
      <h3 id={`${id}-h`}>{title ?? `One free ${name} key, about a minute`}</h3>
      <p className="small">{UNLOCKS[which]}</p>
      <KeySteps which={which} />
      <form onSubmit={save} className="key-setup-form">
        <label className="field">
          <span>{name} API key</span>
          <input
            className="mono"
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={which === "alchemy" ? "the API key of your Alchemy app" : "32 letters a-f and digits"}
            aria-describedby={`${id}-p`}
          />
        </label>
        <button className="btn primary" type="submit" disabled={busy || key.trim().length === 0}>
          {busy ? "Trying the key…" : "Save and continue"}
        </button>
      </form>
      <ErrorBox error={error} />
      <p id={`${id}-p`} className="muted small">
        The key stays on this computer, is sent only to {name}, and never goes into reports, exports or logs. More in{" "}
        <a href={href({ page: "settings" })}>Settings</a>.
      </p>
    </section>
  );
}
