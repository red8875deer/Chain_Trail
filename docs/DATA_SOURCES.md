# Data sources

All sources are free. Each was checked from a development machine on **2026-11-25**
(Ethereum and Tron again on 2026-11-28/29, below).
Rate limits are mostly unpublished or change without notice, so the client uses
conservative per-host limits and backs off on HTTP 429 (waiting at most 15 seconds for a
Retry-After). A source that keeps failing (rate limited, down, or blocking with 401/403/451)
is skipped for 60 seconds and the fallback is used directly. A response that cannot be
right (a spend list that does not match the transaction's outputs) is reported as a data
error and never cached.

## Chain data

| Chain | Primary | Fallback | Key needed | Notes |
|---|---|---|---|---|
| Bitcoin | mempool.space (Esplora API) | blockstream.info (Esplora API) | No | Address stats, address txs (25/page), tx detail with prevouts, **outspends** (needed for forward tracing), historical BTC price in USD/CAD |
| Ethereum | **api.etherscan.io** (API V2, the user's free key; ADR-0018) | — (no fallback: without a key Ethereum stops and says so) | **Yes**: a free Etherscan key, saved in Settings | Native, internal and ERC-20 transfers, transactions (the node's receipts through Etherscan's proxy), address details, token balances. "Verify facts" checks it against Alchemy, with a second free key (ADR-0019, below) |
| Tron | api.trongrid.io | apilist.tronscanapi.com (account, tx, tip only) | No (optional free TronGrid and Tronscan keys in Settings; ADR-0020) | TRX transfers with internal transfers and fees, TRC-20 transfers, transaction info with event logs |

### Ethereum: api.etherscan.io (ADR-0018, checked 2026-12-05)

Code: `ct_providers::Etherscan` (`crates/ct-providers/src/etherscan.rs`, `etherscan/reads.rs`),
fixtures in `crates/ct-providers/tests/fixtures/etherscan` (saved without the key). Every
call needs the user's free key (`chainid=1&…&apikey=`; the key goes only in the URL and is
removed from every error).

| Need | Endpoint |
|---|---|
| Address histories (oldest first, block windows of ≤ 1,000 rows, ADR-0017) | `module=account&action=txlist`, `txlistinternal`, `tokentx[&contractaddress=]` |
| Recent activity (newest first) | the same three lists, `sort=desc` |
| Transaction | `module=proxy&action=eth_getTransactionByHash`, `eth_getTransactionReceipt`, `eth_getBlockByNumber` (hash, time); `module=account&action=txlistinternal&txhash=` |
| Success before Byzantium (no receipt status) | `module=transaction&action=getstatus` (answers "no error" for any hash, even made up: asked only once the node has the transaction) |
| Token symbol and decimals of a transaction's transfer | `tokentx` for that token, party and block (so they equal the history's); else `eth_call` `decimals()` / `symbol()` |
| Contract flag, verified name, balance | `eth_getCode`, `module=contract&action=getsourcecode`, `module=account&action=balance` |
| Activity counts | `txlist`, `tokentx` newest first (≤ 1,000 rows); above, row 10,000 alone (`page=10000&offset=1`) |
| WETH histories (ADR-0021) | `module=logs&action=getLogs` on the WETH contract: `Transfer` (topic 1 or 2 the address), `Deposit` and `Withdrawal` (topic 1 the address), windows of ≤ 1,000 rows |
| Token balances | `tokentx` (tokens the address moved, ≤ 5,000 transfers), then `tokenbalance` per token (≤ 50) |
| Tip | `eth_blockNumber` |

Observed (2026-12-05, free key): all of these answer on the free plan;
`addresstokenbalance` (all tokens at once) answers "API Pro endpoint". Lists are cut at 1,000
rows silently (ADR-0017). Internal rows now carry a `transactionIndex` that is **not** the
transaction's position (15 for one at position 148, block 13,626,814): positions come from the
`txlist` row or the node. Token symbols are Etherscan's spelling (`CCv2`, where another index
says `CCV2`). Etherscan's token lists, like the `Transfer` logs, leave out WETH deposits and
withdrawals (no `Transfer` event; some indexes list them as mints and burns): WETH histories
are read from the contract's logs instead (ADR-0021; `getLogs` answers on the free plan, 1,000
rows at most, hex block numbers, position and log index on every row; checked 2026-12-07).
For the WETH contract's own busy token list, asked for 1,000 rows newest first, Etherscan
answered 999 (34 of them repeated; 2026-12-07): activity counts therefore decide the band
from its rows alone (row 1,000, row 10,000), never from a short answer that is not the end.

**API terms** (etherscan.io/apiterms, supplied by the owner 2026-12-07; the site refuses the build
environment). Documentation limits (docs.etherscan.io, 2026-12-07): every request needs a key; the
free plan allows 3 calls a second and 100,000 a day, **counted across all of an account's keys**;
since 2026-11-03 requests are blocked at the daily limit until it resets. What the terms say, and
what ChainTrail does:

- **Plans decide the use.** Free, Lite and Standard are for *Personal & Research use* only: an
  individual's non-commercial projects, non-commercial academic or independent research whose
  results are not sold, and prototyping; never for or on behalf of a business, organisation or
  third party, nor anything generating revenue. *Commercial Application use* (anything offered to
  third parties, generating revenue, or operated by or for an organisation, **compliance and
  reporting included**) needs the Advanced plan or higher. ChainTrail is free and each user brings
  their own key, so the user's own plan decides what they may do with it; Settings and the README
  say so (ADR-0022).
- **Attribution, whatever the plan:** wherever API data or results derived from it are displayed,
  published or made available (application, report, research, analysis), "Powered by Etherscan.io
  APIs" with a link to https://etherscan.io, reasonably prominent, not suggesting endorsement; not
  needed for purely private use shown to no one. ChainTrail shows it on Ethereum transaction,
  address and trace screens read from Etherscan, in the PDF record, in JSON/CSV provenance (every
  CSV row) and in the PNG header (`dataAttribution`, `app/ui/src/lib/format.ts`). Etherscan's logo
  is not used.
- **Keys:** never shared, disclosed or embedded in public or client-side code. Each user adds their
  own; it stays in `settings.json` and is sent only to api.etherscan.io.
- **Prohibited** (among others): copying or recreating API data except as displayed; redistributing
  it raw or substantially similar; a proxy or feed passing it to third parties; **bulk-downloading,
  mirroring, replicating or archiving its datasets**; requests beyond reasonable usage (the app
  paces itself at 400 ms, under 3 a second); services that directly compete with Etherscan's
  (its explorer, for example; the non-competition clause survives the subscription).
- **Caching and retention:** "any caching, storage, or retention of API Data or Output beyond the
  retention period otherwise permitted" needs a separate licence, and the terms name no permitted
  period. Ethereum data read from Etherscan is cached in memory for the app session (one
  command in the CLI) only, never on disk; cache migration 5 dropped what earlier versions
  kept. Case files keep traces and their evidence: **open (ADR-0022)**.
- **AI use:** API data must not be used to train, fine-tune, benchmark or build datasets for AI
  models. ChainTrail uses none of it so.
- **No accuracy warranty**: hence "Verify facts" against Alchemy (ADR-0019). The free plan may be
  throttled or withdrawn without notice. Singapore law; disputes to the Courts of Singapore.
- **Test fixtures:** this repository (public) holds real Etherscan answers as test fixtures
  (`crates/ct-providers/tests/fixtures/etherscan`, `crates/ct-verify/tests/fixtures/es_*`, and
  UI fixtures derived from Ethereum traces): to be replaced by node answers from Alchemy, with
  Etherscan's list formats as samples built from node data (ADR-0022).
- **Non-competition:** ChainTrail stays a trace-only tool, no general explorer features (ADR-0022).

### Ethereum: eth-mainnet.g.alchemy.com (verification only; ADR-0019, checked 2026-12-07)

> **Now also the reader (ADR-0023, Phase 2, 2026-12-08):** `ct_providers::Alchemy` reads every
> Ethereum fact traces use, with the same key, sent as `Authorization: Bearer` (never in a URL).
> It paces itself at 250 compute units a second (the free plan allows 300): a Transfers API page
> 120, a node call 20, token balances and metadata 30; node calls go in batches of 10. Histories
> come from `alchemy_getAssetTransfers` (1,000 rows a page, page keys live 10 minutes; pages end at
> block boundaries, cursors are block numbers); native histories add receipts (position, status,
> fee) and a nonce check that finds failed sent transactions the list leaves out. Token histories
> carry the block-wide log index (`tx_index` 0). Recent activity has no positions or fees. Busy-wallet
> counts stop at 10,000 rows. The section below describes its verifier role until Phase 3 moves that
> to Infura.

"Verify facts"' second source for Ethereum, with the user's free key (Settings, or
`CT_ALCHEMY_KEY` in the CLI); never read by traces. Code:
`crates/ct-verify/src/account/eth.rs` (node calls) and `eth/alchemy.rs` (Transfers API);
fixtures in `crates/ct-verify/tests/fixtures/al_*.json` (filed without the key).

| Need | Call (JSON-RPC POST to `https://eth-mainnet.g.alchemy.com/v2/<key>`) |
|---|---|
| Transaction, receipt, block (hash, time) | `eth_getTransactionByHash`, `eth_getTransactionReceipt`, `eth_getBlockByNumber` (archive: the whole history) |
| Internal transfers of a transaction | `alchemy_getAssetTransfers` for its block, `category: ["internal"]`, kept for its hash |
| Whole histories | `alchemy_getAssetTransfers` from and to the address: `external` + `internal` (native), `erc20` with `contractAddresses` (one token) |
| Activity counts | nonce at the tip block (`eth_getTransactionCount`; none for a contract, `eth_getCode`) plus distinct top-level transfers to it; ERC-20 transfers from and to it |
| Contract flag, tip | `eth_getCode`, `eth_blockNumber` |

Observed:
- **Free plan:** 30 million compute units a month, 300 a second; a node call costs 20, a
  Transfers API call 120. The client waits 400 ms between requests. Full archive data;
  the Trace and Debug APIs are not in the free plan (internal transfers come from the
  Transfers API instead).
- **Transfers API:** 1,000 rows a page (`maxCount` `0x3e8`), continued by a `pageKey` that
  lives 10 minutes; oldest first. Internal transfers leave out zero-value ones and
  `delegatecall`s (as Etherscan's `txlistinternal` does); `rawContract.value` is the exact
  amount in hex; `uniqueId` (`hash:log:N`, `hash:internal:N`, `hash:external`) tells rows
  apart. It lists no fees. A list longer than 100,000 rows is not read (an error, never a
  short list).
- **Key:** at the end of the URL; a bad key answers HTTP 401 `Must be authenticated!`
  (rejected, nothing saved); the key is removed from every error.
- **Agreement:** the Exchange 10 swap and the transaction whose logs Blockscout lacked
  (block 10,081,906: 182.649539 USDT in the archive receipt) agree with Etherscan; histories
  of the 2021 test account (native) and of a busy wallet's USDT (blocks 10,081,000 to
  10,082,000) equal Etherscan's (`tests/alchemy_verify.rs`).
- **Before Byzantium** (block 4,370,000) receipts have no `status`: success is unavailable
  there, never guessed.
- **Terms** (legal.alchemy.com, last updated 2025-06-27): use for one's own purposes, no
  resale, no sharing one account's access among others (multiplexing), no scraping; no
  attribution requirement found. Each user uses their own key. Re-read 2026-12-07 (version 3.0)
  for ADR-0022: the restrictions are on the *Services* (internal purposes, no selling, framing or
  mirroring the service, no scraping, no circumventing limits, no competing service, no
  benchmarking Alchemy against competitors); nothing limits keeping or publishing the chain data
  returned, so recorded node answers may be test fixtures here.

**Trial: Ethereum from Alchemy alone (2026-12-07, for ADR-0022).** Ten addresses (the
Exchange 10 and Exchange 3 golden addresses, the WETH test wrapper, the 2021 test account,
two 2016 accounts with failed transactions, a busy exchange wallet over blocks
10,000,000–10,200,000, a bot sending 7,557 transactions over blocks 18,000,000–18,010,000),
the Transfers API (`external`, `internal`, `erc20`, zero values kept) against Etherscan's
`txlist` and `txlistinternal`:
- Internal transfers equal Etherscan's on all ten. Every successful sent transaction is
  listed, zero-value ones included; failed ones are never listed as moving value (2016 ones
  included, so the Transfers API knows failure before Byzantium where receipts do not).
- Missing: only failed sent transactions (9 in all: 2, 2, 1, 1 and 3 on five addresses), whose
  fees the list lacks. The sent count (nonce at the window's ends) found exactly that many on
  every address; each was found from node data alone (binary search of the nonce between its
  listed neighbours, then the block) and matched Etherscan's hash: 160–420 compute units each.
- Cost: lists 120 a page (the busy wallet: 63 pages, 7,580); the fee of every sent transaction
  needs its receipt or transaction (20 each: the bot's 7,557 cost 151,140). 30 million a month.
- `eth_getLogs` is limited to **10 blocks** a request on the free plan, so WETH histories cannot
  come from logs (ADR-0021's Etherscan way). WETH wraps and unwraps are the address's ether
  moves to and from the WETH contract (value above zero; Deposit credits and Withdrawal pays
  the caller): for the wrapper both equal Etherscan's Deposit and Withdrawal logs (2 and 3);
  receipts then confirm each.

### Ethereum: mainnet.infura.io (planned verifier, Phase 0 of `docs/plans/alchemy-switch.md`, checked 2026-12-08)

Planned second source for "Verify facts" once Alchemy reads Ethereum (ADR-0023, to come);
the user's free key. Nothing reads it yet.

Terms and pricing (read 2026-12-08):
- **Terms:** the MetaMask Terms of Use (metamask.com/terms-of-use, "last updated June 2026")
  cover Infura ("Offerings … include Infura, MetaMask"). Credentials are "for your use only"
  and may not be sold, transferred or sublicensed (3.3); no scraping "except as permitted by a
  Plan", no reselling or sublicensing, no use "intended to avoid incurring fees or exceeding
  usage limits or quotas" (7.3); no circumventing thresholds or limits (Acceptable Use
  Policy); "excessive API requests" may lead to suspension (5.3); their marks only with
  consent, no implied endorsement (7.3). Nothing restricts keeping, caching or publishing the
  chain data returned (it is not "Our Content": that is their software and documentation) and
  no attribution is required. Each user uses their own key, as with Alchemy.
- **Free (Core) plan** (infura.io/pricing; docs.infura.io "Pricing", last updated 2026-10-22):
  3,000,000 credits a day, 500 credits a second, one API key, full archive data at the same
  cost as recent data; the Debug and Trace APIs are paid plans only ("available to paying
  Infura customers"). Over the daily quota: HTTP 402, over the rate: HTTP 429 (neither
  charged); other 4xx cost 5 credits.
- **Credit costs** (docs.infura.io "Credit costs", last updated 2026-10-26): 80 each for
  `eth_blockNumber`, `eth_getBalance`, `eth_getCode`, `eth_getTransactionCount`,
  `eth_getTransactionByHash`, `eth_getTransactionReceipt`, `eth_getBlockByNumber`; 255 for
  `eth_getLogs`; 1,000 for `eth_getBlockReceipts`; 300 for `trace_*`, 1,000 for
  `debug_traceTransaction` (paid plans).
- **Key:** in the URL path only (`https://mainnet.infura.io/v3/<key>`); an optional "API key
  secret" adds HTTP basic auth but never replaces the path key. The key must be removed from
  every error, as Alchemy's is.

Observed with a free key (2026-12-08; tip 26,582,015):
- Archive answers: the Exchange 10 transaction's receipt (block 8,621,070: status, one log,
  `effectiveGasPrice`), the transaction, its block with transactions, `eth_getBlockReceipts`
  (140 receipts), the sender's nonce before and after the block (1 → 2), its balance and
  USDT's code at that block. A 2016 receipt (block 2,000,000) has `root`, no `status`, as
  expected before Byzantium. 0.2–0.5 s an answer.
- **No traces:** `trace_transaction`, `trace_filter`, `trace_block` and
  `debug_traceTransaction` answer `-32601 … does not exist/is not available`. Internal
  transfers cannot be read from Infura on the free plan.
- **`eth_getLogs`: at most 10,000 blocks a request** (`-32602 range 99999 exceeds limit of
  10000`), even with an address and topics, plus the documented 10,000 results and 10 seconds
  a query. 1,000 blocks of every USDT `Transfer` (4,576 logs) took 1.5 s. A token history
  since USDT's first block (about 1,900 windows of 10,000 blocks) would cost about 485,000
  credits: a sixth of a day's quota for one address; a trace's own block window is much less.
- ethereum-rpc.publicnode.com (rechecked): archive requests need a personal token, no
  `debug_traceTransaction`; it cannot replace Infura for old facts.

### Ethereum: eth.blockscout.com (removed, ADR-0019)

Read by traces until ADR-0018 and by "Verify facts" until ADR-0019; no code reads it now.
Why it went: it computes some answers on demand (internal transfers of a 2019 transaction
took 28–50 s each), its Etherscan-compatible lists allowed about 10 requests per 15
minutes, and its data has silent defects (below, "Found by these checks"). Recordings made
before ADR-0018 still name it as the source of what they read.

### Tron: api.trongrid.io, apilist.tronscanapi.com (checked 2026-11-28/29)

Code: `ct_providers::TronGrid`, `ct_providers::Tronscan`; fixtures in
`crates/ct-providers/tests/fixtures/{trongrid,tronscan}`.

| Need | Endpoint |
|---|---|
| Account's transactions (TRX, call values, internal transfers, fees) | `/v1/accounts/{a}/transactions?only_confirmed=true&order_by=block_timestamp,asc (or desc)&limit=200&min_timestamp=…&max_timestamp=…&fingerprint=…` |
| TRC-20 transfers | `/v1/accounts/{a}/transactions/trc20?…[&contract_address=…]` (same parameters) |
| Transaction and its info (fee, result, internal transfers, event logs) | `/wallet/gettransactionbyid?value=…`, `/wallet/gettransactioninfobyid?value=…` |
| Block hash, tip | `/wallet/getblock?id_or_num=…&detail=false`, `/wallet/getblock?detail=false` |
| Token decimals and symbol | `/v1/trc20/info?contract_list=…` |
| Account, contract name, current TRC-20 balances (`trc20`) | `/v1/accounts/{a}`, `/wallet/getcontract?value=…&visible=true` |
| Tronscan fallback | `/api/account?address=…`, `/api/contract?contract=…`, `/api/token_trc20/transfers?relatedAddress=…&limit=1`, `/api/transaction-info?hash=…`, `/api/block?number=…`, `/api/system/status` |
| TRC-20 block heights (50 a request) | Tronscan `/api/token_trc20/transfers?relatedAddress=…&contract_address=…&start_timestamp=…&end_timestamp=…&limit=50&start=…` |

Observed:
- **Limits:** TronGrid sends no rate-limit headers and did not refuse requests at about
  2 per second; the client waits 500 ms (Tronscan: 1 s). Tronscan's `/api/accountv2` needs
  a key (HTTP 401) and is not used.
- **Keys (ADR-0020, measured 2026-12-07 with real free keys):** both read
  `TRON-PRO-API-KEY` (a made-up key: HTTP 401 `{"Error":"ApiKey not exists"}`); the two
  services' keys are separate (TronGrid's key is refused by Tronscan). Neither publishes fixed
  limits. A keyed host that is asked too fast locks the key out for a while: TronGrid above
  about 3 a second (`The user exceeds the frequency limit(500), and the query server is
  suspended for 30 s`; 3 a second for 8 s passed, 4 a second did not), Tronscan above 5 a
  second (`The key exceeds the frequency limit(5), and the query server is suspended for
  17 s`). Without a key, short bursts passed at 3 a second (TronGrid, some refusals at 5)
  and 8 a second (Tronscan), but long keyless traces were refused often (below 2 a second
  is what held). With a key the client waits 400 ms (TronGrid) and 250 ms (Tronscan).
  Measured end to end: verifying the SDNY golden case (1,170 transactions, 13 addresses, 7
  histories; all agreed) took 2,019 s without keys and 1,292 s with both (36% less).
- **Ordering:** both lists sort by block timestamp only; transactions of one block come in
  varying order, and no endpoint gives a transaction's position in its block without
  downloading the block. `min_timestamp`/`max_timestamp` compare by the second.
- **TRC-20 list:** no block number and no event index; it also lists `Approval` events
  (skipped). Heights are taken from the account's transaction list, then (when 3 or more
  blocks are still missing) from Tronscan's `/api/token_trc20/transfers?relatedAddress=…&contract_address=…&start_timestamp=…&end_timestamp=…&limit=50&start=…`
  (newest first, with `block`; used only where Tronscan lists the same transaction at the
  same block time; checked 2026-11-29 against transaction info for the Hamas case's deposit
  address), and for the rest from transaction info, one lookup each.
- **Fees:** `ret[0].fee` (list) and `fee` (transaction info) are the TRX burned by the
  sender; Tronscan's `cost.fee` is only the "other" part (total = `net_fee` + `energy_fee`
  + `multi_sign_fee` + `memoFee` + `fee`). Energy paid from staked or rented resources costs
  no TRX.
- **Counts:** TronGrid has no counters (its account summary counts one page of 200: a lower
  bound); Tronscan counts transactions and TRC-20 transfers.
- **Not in the history:** TRC-10 assets (ignored), staking (freeze/unfreeze), voting
  rewards and other balance changes that are not transfers between addresses.

**TronGrid's terms** (supplied by the owner, 2026-12-07):

- The API is meant for this use: the ban on automated scraping covers the website's
  content, not the API.
- Do not get around limits or overload the service: the app paces itself under the key's
  limit (`KEYED_HOST_INTERVALS`) and slows down when refused.
- API keys are confidential; access to them must not be resold or shared. ChainTrail never
  ships a built-in or shared key: each user adds their own, and keys never go in fixtures,
  tests or commits.
- No attribution is required.
- Data may be incomplete or inaccurate: hence "Verify facts" cross-checks it against
  Tronscan.
- Fees apply to paid plans only. Limits and plans may change at any time, so
  `KEYED_HOST_INTERVALS` may need updating.
- Governed by Singapore law; disputes are settled by SIAC arbitration.
- No countries are excluded.
- **Key setup:** each key has its own settings page, where its rate limit and quota may be
  adjustable. Its User-Agent, request-API and contract-address allowlists and JWT must stay
  off, or the app's requests are refused: the app identifies itself as
  `chaintrail/<version>`, uses several endpoints and reads any address.

**Tronscan's terms** (supplied by the owner, 2026-12-07; last revised 2018-09-21; general
site terms that say nothing about API keys):

- No ban on API or automated use, no rate rules, no attribution requirement.
- Section 2.d excludes citizens and residents of mainland China, Taiwan, Hong Kong, the
  United States and Singapore, sanctioned parties, and anyone under 18. Settings tells users
  to check that they may use it, with or without a key.
- Section 3.b: its name and logo are trademarks. Naming it as a source in plain text is
  fine; the app does not use the logo.
- Section 7: no accuracy warranty. It is used as a cross-check, never trusted alone.
- It may suspend or change the service without notice.
- Governed by California law.

### Verification sources (ADR-0015, checked 2026-11-30)

The fact checker (`crates/ct-verify`) reads the chain itself, live and never through the
local cache, with its own request and parsing code. For Bitcoin it asks **both**
mempool.space and blockstream.info:

| Need | Endpoint | How it is used |
|---|---|---|
| Raw transaction | `/tx/{txid}/hex` | Proof: its double SHA-256 (witness removed) must be the txid; inputs, outputs, scripts, addresses, fee and size are read from the bytes |
| Merkle proof | `/tx/{txid}/merkle-proof` | Proof: must lead to the merkle root of the block header |
| Block header | `/block/{hash}/header` | Proof: 80 bytes whose hash meets their own target (no easier than difficulty 1) |
| Block at a height | `/block-height/{height}` | Both sources must name the same block |
| Where a transaction is now | `/tx/{txid}/status` | Only to explain a failed proof |
| Spend status | `/tx/{txid}/outspends` | Both must agree; a spend whose spending transaction was read is proved from its input |
| Address counts | `/address/{address}` | Recorded counts may not exceed what both sources report now |
| Tip | `/blocks/tip/height` | The trace's tip may not be above every source's |

Observed: a 27-transaction trace verifies in about 25 seconds; the five golden recordings
(148 transactions, 254 spends) in about 8 minutes. A source that serves bytes not hashing to
the txid is not trusted for them (the other source is used); sources naming different
blocks, or failing, leave the fact "not verified", never "wrong".

**Ethereum and Tron** cannot be proved this cheaply, so each fact a trace read is checked
against second sources (`crates/ct-verify/src/account`): a fact is agreed when at least one
confirms it and none contradicts it; a contradiction with no source agreeing is "wrong";
sources disagreeing, or none able to answer, is "not verified". Each address history the
trace read must itself hold every transfer the sources see touching that address, in that
asset, in the blocks it read (from the address's first movement when the first page was
read; the last, possibly unfinished block is left out).

| Chain | Source | What it checks | Limits seen 2026-11-30 |
|---|---|---|---|
| Tron | api.trongrid.io node API (`/wallet/gettransactionbyid`, `/wallet/gettransactioninfobyid`, `/wallet/getcontract`) | The raw transaction must hash (SHA-256) to its id, so sender, contract and amount are proved; block, time, fee, success, TRC-20 `Transfer` events, internal TRX transfers; contract flag | Full history; a different service from the indexed `/v1` lists the trace reads, same operator |
| Tron | apilist.tronscanapi.com (`/api/transaction-info`) | Block, time, success, fee (sum of its cost fields), TRX and TRC-20 transfers (not internal) | Full history; another operator's index |
| Ethereum | ethereum-rpc.publicnode.com (JSON-RPC) | Block, time, position, sender, success, fee (gas × price + blob gas), top-level value, ERC-20 `Transfer` and WETH deposit/withdrawal events; contract flag (`eth_getCode`; EIP-7702 delegated accounts are not contracts) | **Receipts only for about the last week** (null beyond ~7,000 blocks back), blocks only from 15,500,000 (2022), `eth_getLogs` beyond recent blocks refused ("archive requests require a personal token"), no traces: older data is "not verified" (never "wrong": an unknown transaction is wrong only if the node holds the named block and it lacks it); internal transfers are never seen |

| Ethereum | api.etherscan.io V2 (`chainid=1`) with the user's free key: `module=proxy` (`eth_getTransactionByHash`, `eth_getTransactionReceipt`, `eth_getBlockByNumber`, `eth_getCode`, `eth_blockNumber`) and `module=account&action=txlistinternal&txhash=` | The node's answers for the whole history (parsed as for the public node), plus internal transfers (failed calls and zero values left out) | Free plan: **3 calls a second** ("Max calls per sec rate limit reached (3/sec)", measured 2026-12-05; its documents say 5), 100,000 a day: paced at 400 ms, and a rate-limit answer (HTTP 200) is waited out and retried up to 5 times. Checked live with a real key: both Ethereum golden cases (2019) agree in full. The key goes only in the URL (a header is ignored: checked 2026-12-04, "Missing/Invalid API Key"); a refusal (`status 0, NOTOK`) is "rejected", "rate limit" texts are rate limiting; the key is removed from every error. Asked before the public node when a key is set |

Whole histories and activity counts (checked 2026-12-05):

| Chain | Check | Source | Notes |
|---|---|---|---|
| Tron | Whole histories (every transfer a read history lacks, up to the trace's tip) | Tronscan `/api/token_trc20/transfers` (TRC-20), `/api/transaction` (TRX transfers, TRX sent with contract calls, fees) and `/api/internal-transaction` | Another operator's index (the trace reads TronGrid's `/v1` lists). Pages of 50 by offset, only the first 10,000 rows of a listing, rows of one block in any order: every request restarts at a block boundary; a block with more rows than a page is read by offset and refused if rows repeat. Never a short list: what cannot be read whole is an error |
| Tron | Activity counts (busy-wallet bands, 1,000 and 10,000) | TronGrid `/v1/accounts/…/transactions` and `/transactions/trc20`, counted as Tronscan's account view (the recorded counts) counts | Pages reused between the two thresholds |
| Ethereum (key) | Whole histories, for traces whose histories came from Blockscout | Etherscan `module=account`: `tokentx` (one token's contract), `txlist` (ether of successful transactions; fee of every transaction the address sent, failed ones too), `txlistinternal` (successful internal transfers; delegatecall, staticcall, callcode left out) | **Etherscan cuts long answers to 1,000 rows without saying so** (asked for 2,000 or 10,000, status "OK"): lists are read in block windows of at most 1,000 rows, and the end of a shorter answer is confirmed by asking for the next row alone; a cut answer is an error, a block of 1,000+ rows "cannot be listed". `txlist` fees (gas used × price) equal the receipt's for types 0 and 2; for blob transactions (type 3) they leave out the blob fee |
| Ethereum (key) | Activity counts | Etherscan `txlist`, and `tokentx` + `tokennfttx` + `token1155tx` (the recorded count holds all three), each asked for row *n* alone (`page=n&offset=1`, up to 10,000) | Exact at the edge: checked on a busy wallet's 10,000th transaction |
| Ethereum (Alchemy key) | Transactions, internal transfers, contract flags, activity counts, whole histories (ADR-0019) | Alchemy: archive receipts and `alchemy_getAssetTransfers` (above) | Another operator's index; asked first. Histories are transfers only (each transaction's fee is checked from its receipt). Counts are taken up to the trace's tip block and stop once the threshold is reached (a busy wallet's 10,000 transactions: its nonce alone). Checked live 2026-12-07: both 2019 golden cases agree in full, nothing unverified (Exchange 10: 127 transactions, 6 addresses, 5 histories in about 4 minutes; Exchange 3 in 12 s) |
| Any | — | A history is never checked against the source it was read from (recordings keep it) | A history no other source can list is a gap in the result |
| Ethereum (no key) | Neither | ethereum-rpc.publicnode.com cannot list histories (`eth_getLogs` beyond recent blocks needs a paid token) | Listed as a gap pointing to Settings |

A transfer a read history lacks is **wrong** when its own transaction, read from a second source,
shows it; listed but not shown there, it is **not verified**. Counts are compared as bands
(busy or not, Medium or High): a band the second source does not support is not verified.
Recordings made before 2026-12-05 hold no chain tip: their histories and counts are checked up
to the highest block they hold, and the result lists that as a gap.

**Found by these checks** (2026-12-05), in eth.blockscout.com's data (why it is no longer used):

- **Missing logs:** no logs and no token transfers for some 2020 transactions whose node
  receipts hold successful USDT `Transfer` events (four in the Exchange 10 golden case: blocks
  10081755, 10081906, 10109549, 10340642; in 10081906 and 10340642 the whole block's logs are
  missing). Silent: only the whole-history check catches them.
- **Wrong gas used, so wrong fees:** 8 of the 26 transactions of a small 2021 test account
  (`0x5e90…291b`) have a gas used that differs from the receipt's (`0x390b…`: 30,174 against
  51,854), in both directions; Etherscan's `txlist` matches the receipts on all 8 (test
  `etherscan::tests::native_history_has_exact_positions_fees_and_internal_transfers`). Impossible values
  (`0xb559…`, block 8807424: 0 against 21,000) were already refused by the trace.
- **An unprocessed later block:** the internal transfers of block 23,397,594 (September 2025)
  were still "not yet processed" in December 2026, for every address; it is the only such
  block from 4,000,000 to the tip (bisected 2026-12-05). The trace's keyless reader checks for
  unprocessed blocks only below 4,000,000, so a native history read without a key could miss an
  internal transfer in that block without saying so. With a key, histories come from Etherscan.

Hence ADR-0017: with a saved key, traces read Ethereum histories from Etherscan. The first
Exchange 10 recording (histories from Blockscout) failed verification on the missing logs;
it was re-recorded with a key. Then ADR-0018: Ethereum traces read everything from Etherscan,
and need a key. Then ADR-0019: Alchemy replaced Blockscout as the second source, and
Blockscout was removed.

### Not supported (yet), and why

- **BNB Smart Chain:** no free address-history source found. Etherscan v2 returns
  *"Free API access is not supported for this chain"* for `chainid=56` (checked
  2026-11-25). Possible later via a self-hosted node.
- **Solana:** full history is too large to self-host; free APIs are too limited for tracing.

## Prices

- **BTC:** mempool.space `/api/v1/historical-price` (USD, CAD and others), full history.
- **ETH and ERC-20:** no free historical source chosen yet.
- **Stablecoins (USDT, USDC):** treated as 1 USD, flagged if a depeg period applies.
- **CoinGecko public API:** only the last 365 days without a paid plan. Not relied on.

## Attribution (labels)

Implemented in Phase 2; Ethereum and Tron sources added in Phase 4. Every imported pack, its
original source, and every pack or source that was **not** imported (with the reason) is listed
in [`data/labels/SOURCES.md`](../data/labels/SOURCES.md). Before a pack is added, its addresses
are checked on their chain: official contract lists with `tools/import_official.py
--check-chain` (every address must have contract code), and GraphSense packs by the review
recorded in `tools/import_graphsense.py` (wrong-chain and testnet entries are skipped there).
Confidence mapping for GraphSense data: authority / service-owned / ledger data → high,
research ("forensic") → medium, web crawl or untrusted → low.

| Source | Licence / terms | Use |
|---|---|---|
| OFAC SDN list (sanctionslistservice.ofac.treas.gov) | US government work, public domain | Sanctioned addresses |
| Exchange proof-of-reserves address lists (published by the exchanges) | Published for public verification | Exchange wallets |
| Protocol documentation and official deployment records (contract addresses of DEXs, bridges, mixers) | Public facts; taken only from documentation or permissively licensed official repositories (a list that exists only under BUSL is not used) | DeFi / bridge / mixer contracts (`tools/import_official.py`) |
| Ledger data (e.g. `owner()` of the USDT contracts) | Public | Token issuers (`tether-usdt-issuer`); re-checked with `--check-chain` |
| GraphSense TagPacks (github.com/graphsense/graphsense-tagpacks) | Repository is MIT; **each pack must be checked individually**, some are derived from sites whose terms forbid redistribution | Candidate import, pack by pack |
| Our own heuristics | — | Behavioural classification (e.g. "likely exchange") |
| User-added labels | User's own | Stored locally, optionally contributed back |

**Not used:** scraping explorer label pages (e.g. Etherscan name tags). Their terms forbid
it, and it would put the project at legal risk.

## Privacy

Every public API sees the addresses you query. Self-hosting removes this:

- Bitcoin: Bitcoin Core + electrs/Esplora (~0.7 TB disk)
- Ethereum: an archive node with traces (multi-TB)
- Tron: java-tron full node (multi-TB)

All are free software. The Esplora adapter takes a base URL in code, but the app does not
yet offer a setting for it (planned); until then every query goes to the public services
above, and on fallback to both.
