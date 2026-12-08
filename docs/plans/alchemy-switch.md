# Build plan: Ethereum from Alchemy, verified against Infura (Etherscan removed)

**Done (2026-12-08):** all phases complete, the live gate passed, ADR-0023 Accepted (ROADMAP.md).

Owner's decision (2026-12-08): replace Etherscan entirely. Ethereum is read from Alchemy with
the user's free key; "Verify facts" checks it against Infura's node with the user's free key.
Facts from 2016–2017 matter less to the owner (the trial shows they are covered anyway).
Background: ADR-0022 (Etherscan's terms), the trial in DATA_SOURCES.md ("Trial: Ethereum
from Alchemy alone"), ADR-0019 (Alchemy calls already proven in the verifier).

Rules that still hold: accuracy first (ADR-0015: no release without the gate), facts
verified by a source independent of the one that read them, own request/parsing code in
`ct-verify` (never shared with `ct-providers`), no keys in code, commits or fixtures
(`<key>`), real responses as fixtures, ROADMAP ticked in the same commit as the feature.

## Trial findings the build relies on (2026-12-07, 10 addresses against Etherscan)
- `alchemy_getAssetTransfers` (`external`, `internal`, `erc20`, `excludeZeroValue: false`)
  lists every successful sent transaction (zero-value ones too), never a failed one as moving
  value (2016 included), and internal transfers equal to Etherscan's.
- Missing: only **failed sent transactions**, i.e. their fees. The nonce at the window's
  ends gives exactly how many; each is found from the node: binary search on
  `eth_getTransactionCount(address, block)` between its listed neighbours, then the block's
  transactions (`eth_getBlockByNumber(b, true)`, from = address, nonce = n): 160–420 CU each.
- Lists cost 120 CU a page of 1,000; a node call 20. Free plan 30M CU a month, 300 CU/s.
- **`eth_getLogs` is limited to a 10-block range on the free plan**: nothing may depend on log
  searches. WETH wraps/unwraps are the address's ether moves to/from the WETH contract
  (value > 0), each confirmed from its receipt's `Deposit`/`Withdrawal` log.
- Transfers API page keys live 10 minutes: cursors must be block-based, not page keys.

## Phase 0: confirm before code (short)
1. Infura (MetaMask Developer) terms and pricing, read and recorded in DATA_SOURCES.md:
   free credits (3M a day reported), archive data on the free plan, caching / storing /
   redistribution / commercial-use clauses, attribution. If they forbid what we need, stop
   and ask the owner (fallbacks: Chainstack free archive node, or publicnode for recent facts).
2. With a free Infura key (`https://mainnet.infura.io/v3/<key>`): archive receipt of a 2019
   transaction, `eth_getTransactionCount` and `eth_getBalance` at an old block, `eth_getCode`,
   and whether `trace_transaction` / `trace_filter` work on the free plan (internal transfers)
   and `eth_getLogs` block-range limit (independent token-transfer lists). Save the answers.
3. Owner decisions if Infura lacks traces or long log ranges (see "Open questions").

## Phase 1: ADR-0023
"Ethereum from Alchemy; Infura verifies". Supersedes ADR-0018 (Etherscan only) and ADR-0022
(Etherscan terms; moot, kept as history), changes ADR-0019 (Alchemy moves from verifier to
reader; Infura becomes the second source), ADR-0021 (WETH read from ether moves + receipts,
no `getLogs`), ADR-0017/0020 key notes. List it in `docs/decisions/README.md`.

## Phase 2: the Alchemy reader (`crates/ct-providers/src/alchemy.rs` + `alchemy/`)
Implements `AccountProvider` for Ethereum; key in the URL path, removed from every error;
shared HTTP client pacing (keep under 300 CU/s; retry 429).
- `name` / `history_source`: `eth-mainnet.g.alchemy.com`.
- `tip_height`: `eth_blockNumber`.
- `tx(hash)`: transaction + receipt + block time. Moves: native value (if it succeeded),
  ERC-20 `Transfer` logs, WETH `Deposit`/`Withdrawal` as moves from/to the WETH contract
  (ADR-0021, same indices as today: log index), internal transfers from the Transfers API
  (`internal`, that block, kept for this hash), fee = gas used × effective gas price (+ blob
  gas). No `status` (before Byzantium): success unknown, never guessed (owner: low priority).
- `account(address)`: balance (`eth_getBalance` at tip), contract flag (`eth_getCode`),
  counts for the activity bands (sent = nonce; received = distinct top-level transfers to it;
  token transfers from the ERC-20 lists, stopping at the band threshold, as the verifier
  does), first/last seen from the lists. `contract_name`: Etherscan's verified-source names
  are gone; use `alchemy_getTokenMetadata` for tokens and the label packs otherwise (check
  every place that showed `contract_name`).
- `history(address, token, cursor)`: Transfers API from and to the address (native:
  `external` + `internal`; token: `erc20` with `contractAddresses`), merged in chain order,
  index scheme as `read_tx` (external = transaction, internal = its N, tokens = log index).
  Native histories: the fee of every sent transaction from its receipt (measure
  `eth_getBlockReceipts` vs one receipt each). **Completeness:** nonce at the page's block
  window ends vs sent transactions listed; each missing nonce is found (search above) and
  added as a fee-only transaction; if any cannot be found, an error naming the count, never a
  short history. Cursors are block numbers (as `next_of_blocks`). Lists above 100,000 rows:
  an error, never short.
- WETH history: ether moves address→WETH (value > 0) = WETH from the contract to the
  address; WETH→address = WETH from the address to the contract; plus WETH `erc20` rows;
  each wrap/unwrap confirmed from its receipt log (amount, log index). Busy WETH contract
  itself: count by the band as today.
- `recent(address, cursor)`: Transfers API newest first (`order: desc`).
- `token_balances`: `alchemy_getTokenBalances` + metadata (decimals, symbol).
- Tests on saved real answers (`tests/fixtures/alchemy`, `CT_RECORD_FIXTURES=1
  CT_ALCHEMY_KEY=…`): port every case in `etherscan/tests.rs` (1inch swap: 9 moves with the
  unwrap; wrap transaction; WETH history never negative and ending at 0; failed sent
  transaction found by nonce with its fee; unknown hash; bad key 401; busy counts; 2016
  transaction; trial addresses' completeness).
- Wire it: `ct_providers::ethereum_provider(http, alchemy_key)`; `KeyRequired` without the
  key; ct-service and CLI (`CT_ALCHEMY_KEY`).

## Phase 3: the verifier (`crates/ct-verify`)
- New `EthRpc::infura` (`account/eth.rs`, own parsing): transactions, receipts, blocks,
  contract flags, nonces, balances for Alchemy-read traces. Alchemy is never used to check
  facts it gave (the source filter in `check.rs` already skips the read source).
- Whole histories: sent completeness by Infura's nonce at the trace's tip; token transfers
  by Infura `eth_getLogs` if its range allows (Phase 0); internal transfers by Infura
  traces if free (Phase 0). Whatever Infura cannot check is a stated gap, never "passed".
- Remove `EthRpc::etherscan`; keep publicnode as a fallback for recent facts.
- Tests: `tests/infura_verify.rs` on saved answers (`CT_INFURA_KEY`), port
  `alchemy_verify.rs` (Alchemy is now the read side), drop `etherscan_verify.rs`,
  `etherscan_history.rs` and every `es_*` / `etherscan_*` fixture.

## Phase 4: remove Etherscan everywhere
- `crates/ct-providers/src/etherscan.rs`, `etherscan/`, `tests/fixtures/etherscan/`.
- ct-service: `settings.rs` (drop `etherscan_key`; ignore the field in old settings.json and
  rewrite it without), `verify.rs` (`settings_set_etherscan_key`, `NO_ALCHEMY_KEY` text →
  Infura), `views.rs` (`SetEtherscanKeyRequest`, `etherscan_*` fields), `lib.rs` (the
  in-memory Ethereum cache goes back to the disk cache: Alchemy's terms allow it; migration 5
  stays, add none unless cached rows must change).
- ct-cli: `CT_ETHERSCAN_KEY`, help texts, `verify_cmd`. Tauri: `settings_set_etherscan_key`.
- UI: Settings (Alchemy key "needed for Ethereum", Infura key "needed to verify Ethereum
  facts", remove the Etherscan section and terms paragraph), `types.ts` with `views.rs`,
  `EtherscanAttribution`, `dataAttribution`/`ETHERSCAN_*` in `format.ts`, attribution in
  export/report/PNG and their tests, `mock.ts`, e2e.
- Docs: README (keys, free-key paragraph), CLAUDE.md layout and commands, DATA_SOURCES
  (Etherscan section → historical note; Alchemy reader; Infura), ARCHITECTURE, ROADMAP,
  `tools/`/`data/labels` mentions (check each; label sources are unaffected).
- Scan: `git grep -i etherscan` leaves only ADR history and DATA_SOURCES notes.

## Phase 5: data and golden cases
- Re-record the Ethereum golden cases (`exchange10-2019-eth-usdt`, `exchange3-2019-eth-yee`:
  `… trace … --no-labels --record crates/ct-trace/tests/golden/account/<case>.json`); the
  leads, amounts and accounting must stay identical to today's (diff the reports).
- UI fixtures `eth_*` recaptured through `serve`; synthetic fixtures regenerated
  (`cargo run -p ct-service --example synthetic_ui_fixtures -- app/ui/fixtures`); e2e.
- This also completes ADR-0022 decision 4: no Etherscan answers left in the tree (they stay in
  git history unless the owner decides to rewrite it).

## Phase 6: checks and release gate
- `cargo fmt`, clippy (workspace and `app/src-tauri`), `cargo test --workspace`, UI
  `npm run licences && npm test && npm run build && npm run e2e`, third-party notices if
  dependencies changed.
- Live: `CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo test -p ct-verify -- --ignored` (the gate;
  run test binaries one by one with a long timeout: the account golden cases took 42 min);
  live trace of Exchange 10 and the WETH case with `--verify`; CU used per case recorded.
- Tick ROADMAP; ADR-0023 Accepted.

## Open questions for the owner (after Phase 0)
1. If Infura's free plan has no traces: internal transfers in a trace are then checked only
   by the trial's agreement, not per trace (a stated gap), unless another free node offers
   traces.
2. Incoming native (top-level) transfers cannot be listed by a plain node: whole native
   histories are checked by the sent count and each listed transaction, and "nothing
   incoming is missing" stays a stated gap. Acceptable?

## Phase 0 results and owner's answers (2026-12-08)
Infura's terms allow the plan (DATA_SOURCES.md, "Ethereum: mainnet.infura.io"). Free plan:
archive data yes; **no `trace_*`/`debug_*`**; `eth_getLogs` at most **10,000 blocks** a
request. The owner chose:
1. Internal transfers: **balance check**. For an address in a block, Infura's balance after
   minus before must equal the moves Alchemy lists for it in that block minus its fees (two
   `eth_getBalance`, 160 credits). Equal: checked. Otherwise: a stated gap (never "passed",
   and never "wrong" on that alone, since other activity in the block can explain it).
2. Whole native histories: **nonce + balance sum**. Sent count by Infura's nonce at the window's
   ends, and balance at the end minus at the start = listed in − listed out − fees. A mismatch
   (staking withdrawals, mining rewards and the like are in no list) is a stated gap.
3. Token-history completeness: **the trace's block window** only, by Infura `eth_getLogs` in
   windows of ≤ 10,000 blocks; outside it nothing is claimed.

## Done when
Ethereum traces, lookups and "Verify facts" work with the Alchemy and Infura keys only; no
Etherscan code, key, setting, attribution or fixture remains; golden cases unchanged in
result; the gate passes live.
