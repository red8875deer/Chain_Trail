# 0040: First run without a setup wall

**Status:** Proposed (2026-12-11)

## Context
The owner's goal is a tool anyone can use. Bitcoin and Tron need no key and no account: they
work on the first run. Ethereum and its rollups (Arbitrum One, OP Mainnet, Base) are read from
Alchemy with the user's own free key (ADR-0023, ADR-0026), and "Verify facts" checks them
against Infura with a second free key. Before this decision, a new user who pasted an Ethereum
transaction or opened the Ethereum example got an error with a link to Settings: they left the
page, read four key sections, came back and started the trace again. The start page did not
say which chains work without setup.

## Decision
1. **No keyless Ethereum source.** The keyless options were tried and are recorded in
   `DATA_SOURCES.md`: eth.blockscout.com (removed by ADR-0019: logs missing from receipts, an
   unprocessed block, unreliable counts), ethereum-rpc.publicnode.com (receipts for about a week,
   no histories, no traces), Etherscan (needs a key and was replaced by ADR-0023). None meets
   ADR-0015, so the free key stays. The work goes into making the key take a minute and never
   cost the user their place.
2. **The key is asked for where it is needed.** A page that stops because a key is not saved
   (`key_required`) shows the key's setup in place of the error (`components/KeySetup.tsx`): what
   the key opens, three steps with the sign-up link, a paste field, "Save and continue". The key is
   tried once before it is kept, as in Settings. Once it is saved, every page that stopped for it
   carries on by itself (`lib/keys.ts`: `keysChanged`; `useLoad` loads again, the trace page runs
   the trace again with the same form). Nothing is typed twice and no page is left.
3. **Forgiving paste.** Dashboards show the key beside its endpoint address, and people copy
   either. The service takes the key out of a pasted endpoint address of the provider's own host
   (`https://eth-mainnet.g.alchemy.com/v2/<key>`, `wss://mainnet.infura.io/ws/v3/<key>`;
   `key_from_paste` in `ct-service/src/verify.rs`) and keeps only the key. Any other text is kept
   as typed, so the key check refuses it with its own message.
4. **The start page says what works now.** "What you can trace now": Bitcoin and Tron ready (Tron
   faster with its optional key), Ethereum and the rollups "Needs one free key" with "Set it up now"
   opening the same setup in place, "Ready" once saved. The documented Ethereum example says it
   needs the key and that the trace asks for it when it starts.
5. **Verify facts offers the Infura key in place.** When a check lists the missing Infura key as a
   gap, the panel offers the same setup; after saving, the user presses Verify facts again (a
   check is not rerun by itself: it is long and spends the key's credits).
6. **The steps are written once** (`KeySteps`), shown in Settings and in every setup in place.
7. **Privacy unchanged** (ADR-0016, ADR-0020, ADR-0023): the key goes through the same service
   command as in Settings, is never sent back to the UI, logged or exported, and is sent only to
   its provider.

## Not adopted, or later
- **Recorded Ethereum examples without a key.** A real recorded trace (the golden recordings)
  could be replayed with no key to show what an Ethereum trace looks like. It needs its own
  design: a recording ages, and must never look like a live answer. Later, if the owner wants it.
- **Partial keyless Ethereum pages** from the public node (the last week of receipts only): a page
  that works for some transactions and not others confuses more than it helps.
- **One shared key built into the app.** Shared keys hit the free plan's limits for everyone and
  would be extracted from the installer; each user's own free key keeps the cost at zero.

## Consequences
- A first-time user can trace Bitcoin and Tron at once, and Ethereum after one minute without
  leaving the page they started on.
- Mock mode gains `&nokey=1` (Ethereum answers as without a key until one is saved in the page),
  and `e2e/keys.e2e.mjs` runs the whole path in a browser.
