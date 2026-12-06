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
| Ethereum | **api.etherscan.io** (API V2, the user's free key; ADR-0018) | — (no fallback: without a key Ethereum stops and says so) | **Yes**: a free Etherscan key, saved in Settings | Native, internal and ERC-20 transfers, transactions (the node's receipts through Etherscan's proxy), address details, token balances. eth.blockscout.com is used only by "Verify facts" as a second index: its data can lack transfers, carry wrong fees and lack internal transfers (below) |
| Tron | api.trongrid.io | apilist.tronscanapi.com (account, tx, tip only) | No (an optional free key raises TronGrid's limits; not used) | TRX transfers with internal transfers and fees, TRC-20 transfers, transaction info with event logs |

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
| Token balances | `tokentx` (tokens the address moved, ≤ 5,000 transfers), then `tokenbalance` per token (≤ 50) |
| Tip | `eth_blockNumber` |

Observed (2026-12-05, free key): all of these answer on the free plan;
`addresstokenbalance` (all tokens at once) answers "API Pro endpoint". Lists are cut at 1,000
rows silently (ADR-0017). Internal rows now carry a `transactionIndex` that is **not** the
transaction's position (15 for one at position 148, block 13,626,814): positions come from the
`txlist` row or the node. Token symbols are Etherscan's spelling (`CCv2` where Blockscout says
`CCV2`). Etherscan's token lists, like the `Transfer` logs, leave out WETH deposits and
withdrawals (Blockscout lists them as mints and burns).

**API terms:** re-reading Etherscan's current API terms (attribution, free-tier use) was asked
for on 2026-12-05 but etherscan.io could not be fetched from the build environment; to do
before a release (ROADMAP).

### Ethereum: eth.blockscout.com (checked 2026-11-28/29; traces until ADR-0018)

No longer read by traces (ADR-0018); "Verify facts" reads it with its own code
(`ct_verify::account::blockscout`, below). The trace's former reader,
`ct_providers::Blockscout` (`crates/ct-providers/src/blockscout.rs`, fixtures in
`crates/ct-providers/tests/fixtures/blockscout`), stays for its tests and comparisons.

| Need | Endpoint |
|---|---|
| Address transactions, oldest or newest first | `/api/v2/addresses/{a}/transactions[?sort=block_number&order=asc]` |
| Internal transactions (newest first only) | `/api/v2/addresses/{a}/internal-transactions` |
| ERC-20 transfers, one token or all (newest first only) | `/api/v2/addresses/{a}/token-transfers?type=ERC-20[&token={contract}]` |
| Transaction, its token transfers and internal transactions | `/api/v2/transactions/{h}`, `.../token-transfers`, `.../internal-transactions` |
| Block hash when the transaction view lacks it | `/api/v2/blocks/{n}` |
| Address details and counts | `/api/v2/addresses/{a}`, `.../counters`, `.../tabs-counters` |
| Current ERC-20 balances (address page, freeze block) | `/api/v2/addresses/{a}/token-balances` (NFTs left out) |
| Tip | `/api/v2/main-page/blocks` |
| Unfetched internal transactions of 2015-2017 blocks (status `"2"`) | `/api?module=account&action=txlistinternal&startblock=…&endblock=…&offset=1` |

Observed:
- **Slow first answers:** Blockscout computes some lists on demand: the internal transactions
  of a 2019 transaction it had not traced before took 50 s (an empty list, 2026-11-29). The
  client waits up to 120 s for eth.blockscout.com (`PUBLIC_HOST_TIMEOUTS`), 30 s elsewhere.
- **Limits:** REST v2 answered `x-ratelimit-limit: 180` per minute without a key. The
  Etherscan-compatible `/api` allowed only **10 requests per 15 minutes** per server
  (`Too many requests. Increase limits now at https://dev.blockscout.com`, HTTP 429 or 200),
  so it is used for one rare check only. The client waits 400 ms between requests.
  Requests need a `User-Agent` (sent: `chaintrail/<version>`).
- **Paging:** 50 rows a page, keyset `next_page_params`. A keyset can be built to start at
  any block (`block_number` + position; the transaction list also needs `hash`,
  `inserted_at`, `value` and `fee` present, any value). A keyset the server does not accept
  is silently ignored (the list restarts at the newest row), so rows outside the requested
  range are a bad response. Internal and token lists cannot sort oldest first: oldest-first
  pages read them newest first down to the page's first block and keep what was read in
  memory (an address with more than 10,000 rows to read is refused as too busy).
- **Positions:** internal transactions carry `transaction_index` and trace `index`; token
  transfers the block-wide `log_index` but no transaction position.
- **Fees:** `fee.value` is the actual fee (gas used × effective gas price for EIP-1559).
  Blob fees of EIP-4844 transactions are not in it.
- **Data gaps:** some 2020 transactions have `gas_used` 0 (impossible; their fee is unknown:
  refused as a bad response when needed). Internal transactions are fetched after the
  blocks: blocks below 4,000,000 lack them in many places (status `"2"` for any such
  range; native history there is refused), and single later blocks can stay unfetched for
  a while (one near 23,397,500 in Nov 2026; not detected).
- **Counts:** `/counters` is often 0 or far too low (29, later 61, transactions for the
  Uniswap V2 router); `/tabs-counters` is exact up to 50 and says 51 for "more". Account
  counts are the larger of the two: a lower bound.
- EIP-7702 delegated accounts are reported as contracts (`proxy_type: eip7702`); they are
  treated as ordinary accounts.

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
| Ethereum (key) | Whole histories, for traces whose histories came from Blockscout | Etherscan `module=account`: `tokentx` (one token's contract), `txlist` (ether of successful transactions; fee of every transaction the address sent, failed ones too), `txlistinternal` (successful internal transfers; delegatecall, staticcall, callcode left out) | **Etherscan cuts long answers to 1,000 rows without saying so** (asked for 2,000 or 10,000, status "OK"): lists are read in block windows of at most 1,000 rows, and the end of a shorter answer is confirmed by asking for the next row alone; a cut answer is an error, a block of 1,000+ rows "cannot be listed". `txlist` fees (gas used × price) equal the receipt's for types 0 and 2; for blob transactions (type 3) they leave out the blob fee, as Blockscout's do |
| Ethereum (key) | Activity counts | Etherscan `txlist`, and `tokentx` + `tokennfttx` + `token1155tx` (the recorded count holds all three), each asked for row *n* alone (`page=n&offset=1`, up to 10,000) | Exact at the edge: checked on a busy wallet's 10,000th transaction |
| Ethereum | Transactions, contract flags, activity counts, for traces read from Etherscan (ADR-0018) | eth.blockscout.com REST v2 (`/api/v2/transactions/{h}` with its token transfers and internal transactions; `/api/v2/addresses/{a}`; `/tabs-counters`, `/counters`, and the address's transaction or ERC-20 transfer list from the trace's tip block, keyset `block_number=tip+1&index=0`) | Another operator's index, known to be wrong on some facts: its contradiction alone is "not verified", never "wrong"; it claims no internal transfers in unprocessed blocks; WETH deposits and withdrawals (its mints and burns) are optional. Counts: exact when the tab counter says ≤ 50, else counted from the tip's block up to 1,000 rows (pages are ~230 KB; a keyset deep in a very busy address's history answered HTTP 500 after 20 s), else row `n` alone from its Etherscan-compatible list (`page=10000&offset=1` answers, 2026-12-06), else the counters' lower bound (counted to now). Exchange 3 golden case: agrees in full. Its internal transfers of a 2019 transaction took 28–42 s each (computed on demand, 2026-12-06), so transactions are checked four at a time |
| Ethereum (key) | Whole histories, for traces whose histories came from Etherscan | eth.blockscout.com's Etherscan-compatible API (`/api?module=account&action=txlist|txlistinternal|tokentx`, no key): another operator's index, transfers only (its fees are among the defects below) | Same fields and answers as Etherscan's ("No … found" for none), 1,000 rows an answer. Refuses internal-transfer ranges reaching unprocessed blocks ("not yet been processed", status 2): blocks before 4,000,000, and single later ones (block 23,397,594 of September 2025, the only one from 4,000,000 to the tip in December 2026). A native history is then listed from the address's first transaction if that is after 4,000,000 and the range then holds no unprocessed block, else not checked (a gap). A transfer Blockscout lacks goes unchecked here, never reported |
| Any | — | A history is never checked against the source it was read from (recordings keep it) | A history no other source can list is a gap in the result |
| Ethereum (no key) | Neither | ethereum-rpc.publicnode.com cannot list histories (`eth_getLogs` beyond recent blocks needs a paid token) | Listed as a gap pointing to Settings |

A transfer a read history lacks is **wrong** when its own transaction, read from a second source,
shows it; listed but not shown there, it is **not verified**. Counts are compared as bands
(busy or not, Medium or High): a band the second source does not support is not verified.
Recordings made before 2026-12-05 hold no chain tip: their histories and counts are checked up
to the highest block they hold, and the result lists that as a gap.

**Found by these checks** (2026-12-05), in eth.blockscout.com's data:

- **Missing logs:** no logs and no token transfers for some 2020 transactions whose node
  receipts hold successful USDT `Transfer` events (four in the Exchange 10 golden case: blocks
  10081755, 10081906, 10109549, 10340642; in 10081906 and 10340642 the whole block's logs are
  missing). Silent: only the whole-history check catches them.
- **Wrong gas used, so wrong fees:** 8 of the 26 transactions of a small 2021 test account
  (`0x5e90…291b`) have a gas used that differs from the receipt's (`0x390b…`: 30,174 against
  51,854), in both directions; Etherscan's `txlist` matches the receipts on all 8 (test
  `etherscan::tests::native_history_matches_the_explorer_and_blockscout`). Impossible values
  (`0xb559…`, block 8807424: 0 against 21,000) were already refused by the trace.
- **An unprocessed later block:** the internal transfers of block 23,397,594 (September 2025)
  were still "not yet processed" in December 2026, for every address; it is the only such
  block from 4,000,000 to the tip (bisected 2026-12-05). The trace's keyless reader checks for
  unprocessed blocks only below 4,000,000, so a native history read without a key could miss an
  internal transfer in that block without saying so. With a key, histories come from Etherscan.

Hence ADR-0017: with a saved key, traces read Ethereum histories from Etherscan. The first
Exchange 10 recording (histories from Blockscout) failed verification on the missing logs;
it was re-recorded with a key. Then ADR-0018: Ethereum traces read everything from Etherscan,
and need a key.

### Not supported (yet), and why

- **BNB Smart Chain:** no free address-history source found. Etherscan v2 returns
  *"Free API access is not supported for this chain"* for `chainid=56` (checked
  2026-11-25). Possible later via a self-hosted node.
- **Solana:** full history is too large to self-host; free APIs are too limited for tracing.

## Prices

- **BTC:** mempool.space `/api/v1/historical-price` (USD, CAD and others), full history.
- **ETH and ERC-20:** Blockscout returns a `historic_exchange_rate` per transaction (not
  read yet).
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
| Blockscout public tags (shown live from the API) | Displayed with attribution, not copied into our dataset | Live hints |
| Our own heuristics | — | Behavioural classification (e.g. "likely exchange") |
| User-added labels | User's own | Stored locally, optionally contributed back |

**Not used:** scraping explorer label pages (e.g. Etherscan name tags). Their terms forbid
it, and it would put the project at legal risk.

## Privacy

Every public API sees the addresses you query. Self-hosting removes this:

- Bitcoin: Bitcoin Core + electrs/Esplora (~0.7 TB disk)
- Ethereum: an archive node with traces (multi-TB) or a self-hosted Blockscout
- Tron: java-tron full node (multi-TB)

All are free software. The Esplora adapter takes a base URL in code, but the app does not
yet offer a setting for it (planned); until then every query goes to the public services
above, and on fallback to both.
