# Roadmap

Each phase ends with something usable and must pass its tests before the next starts.
Dates are not committed; quality is.

## Phase 0: Foundations
- [x] Architecture, tracing methodology, data sources, decision records
- [x] Rust workspace, CI (fmt, clippy, tests)
- [x] `ct-core` domain model: chains, addresses (with checksum validation), assets, amounts, claims, UTXO txs
- [x] Bitcoin provider (Esplora: mempool.space / blockstream.info) with fixture tests
- [x] CLI: `btc address`, `btc tx`
- [x] Move to the dedicated GitHub repository

## Phase 1: Bitcoin tracing (CLI)
- [x] `ct-store`: SQLite cache for txs, outspends, address pages (confirmed data kept forever)
- [x] Provider fallback (mempool.space → blockstream.info) and shared rate limiter
- [x] Heuristics: tx shape, CoinJoin detection (Whirlpool, WabiSabi, generic), change detection, peel chains, clustering with evidence
- [x] Forward and backward trace with hop / transaction / value limits, pro-rata allocation
- [x] Behavioural service detection (busy wallets, deposit consolidations, batch payouts) → "likely service"
- [x] Leads output (CLI + JSON) with accounting that always adds up to the traced amount
- [ ] Golden cases from public documents (moved to Phase 2: needs sourced labels)

### Follow-ups found during Phase 1
- [x] Reorg safety: Bitcoin data is cached forever only once 6 blocks deep when fetched (nearer the tip it expires
      like other volatile data; rows from older versions are trusted only if fetched a day after their block)
- [x] Measured error rates published (ADR-0035 Part B): TRACING.md "Measured error rates", recomputed offline
      from `crates/ct-verify/tests/error_rates/` by `cargo test -p ct-verify --test error_rates`; Wasabi 1.x
      CoinJoin rounds, service stops at exchange accounts and at the defendants' own addresses in two forfeiture
      complaints (reached one transaction in, default settings), Bitfinex's busy wallets; no row meets the
      printing rule yet (reworked after two independent audits, 2026-12-10; the court rows are not held out: rules
      were added from 1:20-cv-00606)
- [ ] Calibrate heuristic weights against labelled data (ADR-0035 B.6: a separate decision, judged on held-out
      cases). First lead: exchange accounts 27 of 37 not stopped (19 spent with no service shape, 5 in sweeps
      of 20–49 addresses, 2 in batch payouts to 20–49, 1 sweep followed by the dormancy rule); the stops among
      the other documented transfers rest on the service-spend clause alone
- [x] Change detection: fresh-address and fiat-round-amount signals considered, neither adopted (ADR-0038):
      `ct-verify --example change_eval` measures the rules on stored transactions with known change (rarely
      wrong, no usable guess for about half); fresh address, read once for them, added 32 guesses of which the
      4 checkable were 1 right, 3 wrong, and it contradicts address reuse; fiat-round is noise at daily prices
- [ ] Let the user "continue through" a detected service or CoinJoin from a lead

## Phase 2: Labels
- [x] Label pack format (TOML) with source, publisher, licence, date and confidence; packs validated in tests
- [x] OFAC SDN importer (`labels update-ofac`), built-in snapshot of 1,027 addresses
- [x] Exchange-published wallet lists: Bitfinex, OKX, Huobi, Binance, KuCoin, Bybit, Deribit, Crypto.com, Checksig (via GraphSense)
- [x] Mixers (ChipMixer, Blender, Sinbad, Wasabi fees, Tornado Cash), darknet markets, ransomware, hacks, scams, mining pools, DeFi contracts
- [x] GraphSense TagPacks import, reviewed pack by pack (`tools/import_graphsense.py`, `data/labels/SOURCES.md`)
- [x] User labels (`labels add`) stored locally; same-id packs replace built-in ones
- [x] Traces name detected services through labels on addresses of the same wallet
- [x] Golden cases: 3 publicly documented traces replayed offline as regression tests (Colonial Pipeline, Silk Road "Individual X", Bitfinex hack)
- [x] Golden-case quotes checked against the original court documents (Colonial and Silk Road verified; Bitfinex document names no addresses)
- [x] Dormancy rule: consolidations of long-dormant coins are not mistaken for service sweeps (found by the Bitfinex golden case)
- [ ] Bridge deposit addresses (needed with Ethereum support, Phase 4): bridge **contracts** are labelled
      (canonical L2 bridges, Wormhole, BTTC, Hop, Synapse, Ronin; Phase 4); Celer, Across, Stargate and
      Allbridge lack a permissively licensed official list (`tools/import_official.py` REJECTED)
- [ ] Fresh exchange proof-of-reserves lists directly from the exchanges (current lists date from 2022)
- [ ] Large packs as optional downloads (BitMEX 336k addresses, sextortion IOCs after licence review)

## Phase 3: Desktop app
- [x] Shared service layer (`ct-service`) and local browser mode (`chaintrail serve`, token-protected)
- [x] Tauri 2 shell with the same commands and live trace progress; Linux .deb verified
- [x] React + TypeScript UI: search, address view, transaction view, labels page
- [x] Interactive graph (Cytoscape, left-to-right by time), meaning shown by shape, colour and border
- [x] Leads panel with share of funds, confidence, basis (fact / inferred / label) and accounting
- [x] Selected lead's path highlighted; details explain every claim in plain words
- [x] Readable large graphs: small flows hidden (adaptive, with notice), branches grouped, chains collapsed, parallel transfers combined, mid-edge arrows, stable layout, readable opening zoom (ADR-0011)
- [x] All-outputs traces start from the traced transaction (exact amount to each output)
- [x] Funds followed through outputs without an address (P2PK): flows record their coins (`from_coin`, `to_coin`)
- [x] Independent audits of the trace part (correctness vs mempool.space, graph, investigator workflow, QA/accessibility) and fixes: perpetrator labels followed, CoinJoin/consolidation rules, backward per-output allocation, per-coin "not followed" leads, symmetric hops, amounts after mixing marked as pro-rata allocations
- [x] Continue a trace with the share it traced (not the whole output); request-ready endpoint details; result summary by category; history/back/reload
- [x] Exports carry provenance (time, app version, data source, label data, settings, path per lead); PNG with header; CSV safe against formulas
- [x] Keyboard use of the graph and leads; contrast; narrow screens; graph browser checks in CI (`npm run e2e`)
- [x] Large graphs (300+ addresses) laid out off the main thread; worst interaction on a 1,663-address trace under 0.5 s
- [x] Fourth audit fixes (cases): mining pool payouts traced back are named as newly mined coins; likely Lightning channel closes (2-of-2 witness script, BOLT 3 markers) make later amounts allocations; continuation percentages say what they are of
- [x] Fourth audit fixes (robustness): failed address checks are "not followed: data error"; the budget limits lookups (address checks have their own budget; heap queue; budget leads grouped past 200); Stop with partial results and live progress in the browser and the desktop app; activity counts cached 7 days; a damaged cache or label pack is worked around and reported; label writes locked and atomic with a backup; failing data sources cooled down, 403 falls back, bad spend lists never cached, inconsistent transactions are data errors; warnings logged (CLI stderr, desktop log file); server security headers and Host check; label text limits
- [x] Fourth audit fixes (engine): a coin reached again after it was followed is no longer split into a "small branch"; change back to the start address is not an endpoint; sanctioned individuals followed through (entities still stop) with sanctions exposure shown; JoinMarket change matched by amount and followed (forward and backward); leads on unconfirmed routes capped at Medium; seed outputs carry their traced share; records requests name the swept-from deposit address; CSV adds the largest transfer and rows for fees and small branches
- [x] Fifth audit fixes (engine and cases): peel-chain steps along the change use neither hops nor the transaction budget (Lazarus 2018 chain traced at defaults; golden cases added); one owner regathering coins it spread out is followed, not called a service; hot-wallet spends of many deposits are services; a sanctioned person's or perpetrator's deposit among many is a service lead naming the holder (majority needed to call it their own wallet); a mixing decision only trusts coins wholly of traced funds; one service verdict per transaction; failed input samples are data errors; Whirlpool Tx0 needs the coordinator fee (else followed); mining payouts High only with half the value checked; Stop ends requests in flight
- [x] Fifth audit fixes (UI and desktop): desktop exports open a save dialog and say where they went; partial results (stopped, data errors) flagged on screen and in every export; PNG is a neutral exhibit with the largest leads listed; the lead's confidence alone on the card; unfetched steps not called "unconfirmed"; an example's limits reset for a new transaction id and non-default limits shown; progress against the budget with pace; continuations keep the whole trail back to the first trace; records block names the swept deposit correctly and flags sanctions with every label on the address; leads at one address grouped; details and list scroll separately; views avoid cutting nodes at the edges; both trace directions on address rows; CSV adds address labels and trace status
- [x] Fifth audit fixes (robustness): a cache written by a newer version is left in place (run without it), only damaged ones are moved aside; trace registry entries removed however a request ends, and a Stop sent before its trace starts is honoured (browser and desktop); Host check accepts any letter case and [::1]; labels reject zero-width and other invisible characters; OFAC updates written under the label lock
- [x] Third correctness audit fixes: labelled perpetrator wallets followed however busy; Whirlpool Tx0 (premix = mixer lead, change followed); Wasabi 1.x mixing levels; postmix merges and chip splits not called CoinJoins; whole-transaction starts check their outputs as endpoints; service and backward continuations carry the right share and mixing; oversized share or minimum refused; small branches listed with their coins; unconfirmed funds at rest are inferences
- [x] Third UI audit fixes: left-to-right kept when routes are revealed (block shift); backward wording for sources; label-named nodes ringed; selecting never toggles off; notice and tools outside the graph; actions at the top of the details card; Back restores the view and reuses the trace; labelled exposure in the summary; "+X BTC hidden" on nodes; level labels on steep lines; CSV lists every transfer into an endpoint
- [x] Second UI audit fixes: records block lists every deposit; fees and unfollowed small branches shown apart (re-run with a lower minimum offered at 5%+); continuations name their source trace; router takes the least-crossing curve; "(N tx)" labels with fan stubs sized to fit; dimmed labels keep 3:1 contrast; busy notice before large redraws; start node never cut in half
- [x] System audit fixes (2026-11-30): Bitcoin cache final only 6 blocks deep (schema 3); Tron replays keep
      the block order of the history (an outflow had been replayed before the inflow that funded it); Safe
      multisigs followed as wallets; a share of 0 refused everywhere (it had traced the whole output or
      transfer); repeated page cursors stop a history; file work off the async workers (the desktop label
      write froze the window); atomic writes unique per call and synced; CLI amounts read as the forms
      read them; built-in packs name their file
- [x] First user test fixes (2026-11-30): backward traces count peel-chain steps along the change as no hop
      and outside the budget, as forward (a wallet paying from one address with its change back to it had used
      all 8 hops inside itself: "hop limit reached" at its own address); golden cases fail when a replay reads
      data its recording lacks; the start of a trace no longer shows "Traced funds in 0"; PDF reports list the
      label packs after the findings (the leads had started on page 4)
- [x] Exports: report JSON, leads CSV, graph PNG
- [x] Mock mode with recorded data; UI unit tests; browser checks with Playwright
- [x] Release workflow for Windows / macOS / Linux installers (unsigned for now)
- [x] Case files: save and reopen investigations with notes (ADR-0013): cases kept on this computer, traces
      saved as found (request, result, what was on screen) and reopened as saved or run again with current
      data; case notes, trace notes and notes on addresses and transactions (with a conflict check between
      windows); export and import of a whole case; the current case named in the top bar
- [x] PDF report (ADR-0014): one trace or a whole case, with the record (time, source, chain tip, label
      digests), every lead with amount, confidence, basis and path, and the investigator's notes marked as theirs
- [ ] Code signing for installers (ADR-0034 point 7: macOS needs Apple's paid programme; Windows maybe free
      through SignPath Foundation, the owner applies)
- [x] macOS installer for Intel Macs (ADR-0034): built for `x86_64-apple-darwin` on the Apple Silicon runner,
      in releases and test builds (test builds check the binary is Intel code)
- [x] Release gate enforced (ADR-0034): `accuracy-gate.yml` runs the live golden checks in Actions (keys as
      repository secrets); `release.yml` builds only for a commit on which CI and the gate passed, and not
      at all until the short-trace set and measured error rates below exist (owner's decision); release
      notes link both runs
- [x] Checking a download: `SHA256SUMS` on every release, GitHub build provenance for every installer
- [x] First release through the gate: 0.4.0 (2026-12-12, commit 3fd0170): the accuracy gate passed on it with
      no fact wrong (Actions run 48903156429, its failed Bitcoin parts re-run once), then `release.yml` built the
      draft (run 48965821456: installers, `SHA256SUMS`, provenance); publishing it is the owner's step.
      ADR-0034 and ADR-0035 Accepted. Its last step had dropped the draft's tag (fixed, ADR-0034)
- [x] Third-party licence notice in release bundles (ADR-0009): `THIRD_PARTY_NOTICES.md` (generated by `tools/third_party_notices.py`, checked current in CI) and LICENSE installed with the app

## Phase 4: Ethereum and Tron
- [x] Blockscout adapter (native, internal, ERC-20 transfers)
- [x] TronGrid adapter (TRX, TRC-20), Tronscan fallback; account-chain cache (`CachedAccount`)
- [x] Ethereum and Tron labels from official sources (`tools/import_official.py`): DEX routers
      and vaults, canonical bridges, Hop, Synapse and Ronin bridges, Tornado Cash pools, USDT issuer; every address checked on
      its chain; wrong-chain and testnet GraphSense labels removed; OFAC ETH/TRX/USDT mapping
      tested
- [x] Deposit-address detection
- [x] Gas-funding links (evidence for deposit addresses)
- [x] Allocation rules: pro-rata (default), FIFO, LIFO, poison, LIBR (account chains; timeline replay per address and asset, exact integer maths)
- [x] Account trace engine, forward and backward, with endpoints (labels, contracts, busy wallets), fees, re-arrivals and seed equivalents (ADR-0012)
- [x] DEX swap decoding (value continues in output token; backward through what was given)
- [x] UI for Ethereum and Tron: transaction page (every transfer, official/look-alike token check), address page (activity newest first, paged), trace form with asset and allocation rule (Poison marked as an upper bound), swaps drawn as their own step, records/freeze blocks, exports with the asset and rule per row, continuations; one trace model shared with Bitcoin (`lib/model.ts`)
- [x] Ethereum and Tron on by default in the app, `chaintrail serve` and the CLI (`eth`/`tron` `tx`, `address`, `trace`), behind the local cache
- [x] Golden cases on real chain data: Exchange 10 (USDT) and Exchange 3 (YEE) on Ethereum, Hamas donations (USDT) and the SDNY 2025 Tether seizure (backward) on Tron
- [x] First real runs' fixes: a transfer known by transaction and index (token lists give no position in the block); Tron blocks take inflows first; a rate-limited source is tried last, not skipped, and the client slows a refusing host down; Tron block-height lookups run in parallel
- [x] UI review fixes: zero address is mint/burn before labels ("Destroyed" leads); only custodial services collect deposits (a wallet paying one DEX pool is swapping); Poison amounts never facts; report carries the seed transfer; structured swap contract on flows and edges; small branches with seed equivalent and mixing; status names the Ethereum/Tron sources; account trails checked
- [x] Real Ethereum UI fixtures (Exchange 10 case: transaction, trace, address) in mock mode and the browser checks; they found an amount label drawn over its own start node (fixed in the router)
- [x] Real Tron UI fixtures (Hamas case: transaction, trace, address) in mock mode and the browser checks
- [x] Phase 4 audit fixes (engine): leads that take more funds later record the mixing (an exchange lead's
      second part through a mixed wallet was shown as a fact); backward swaps at the hop limit counted twice (200%);
      funds parked at the hop limit at a later endpoint counted twice (170%); transfers numbered differently by two
      sources matched by transaction and counterparty (TronGrid TRC-20 lists vs event logs, Tronscan); backward from
      a swap output goes through the swap; swaps not decoded at labelled bridges, mixers or exchanges; a randomized
      test with services, swaps and budgets catches these
- [x] Phase 4 audit fixes (sources, CLI, UI): TRC-20 heights from Tronscan (50 a request); Blockscout waits 120 s for
      answers it computes on demand; the CLI states every lead's amount basis; shares under 100% never shown as
      "100.00%"; golden cases re-read against the documents
- [x] Real backward account trace as a UI fixture (SDNY Tether seizure, Tron); the Ethereum/Tron court cases are on
      the home page's documented cases (live, and recorded in mock mode)
- [x] Real swap and Poison account traces as UI fixtures: WETH received by 0x6462…30f9 and unwrapped into ether
      (pro-rata and Poison; transaction and address too) in mock mode and the browser checks. They found the
      swap count off under Poison (funds coming back through the same swap were counted again: 5 swaps, 3
      drawn); swaps are now counted once per transaction, address and contract. The synthetic fixtures were
      regenerated (they predated `certain` amounts, trace provenance `data` and `tokens_error`)
- [x] Token balances on the address page (official tokens first, look-alikes flagged, others folded); the freeze
      block re-checks the token's balance too
- [x] Faster Tron token histories: TRC-20 block heights from Tronscan's transfer list (50 a request) instead of one lookup per incoming transfer; lookups only for what Tronscan does not list
- [x] Rule-independent lower bound for amounts after dust or address-poisoning deposits (`certain` on leads, flows and edges; an amount mixed only with dust is a fact; CLI, UI and CSV say "at least X whatever the rule")

## Phase 5: Cross-chain and reports
- [ ] Bridge matching (deterministic where the protocol allows, probable otherwise)
  - [x] Bridge deposits read from the bridge's own events (ADR-0025): forward, a lead at an OP Stack,
        Arbitrum or Polygon PoS canonical bridge says who receives on the other side (fact) and where
        the bridge leads (label); ambiguous or missing records said, never guessed; verified by the
        verifier's own decoder against Infura; CLI, app, PDF and CSV; real UI fixture and browser check
  - [x] Arbitrum, OP Mainnet and Base as account chains (ADR-0026): Alchemy reads with the same key;
        native histories checked against the balance (Arbitrum and OP Mainnet list no internal
        transfers: unlisted ether stops the branch with the reason); OP Stack deposit mints; L1 fees;
        CLI `arb|op|base`, app chain choice
  - [x] Rollup traces verified against Infura per network (ADR-0026 point 7): fees with L1 data
        fees, OP Stack mints, native histories by balance and nonce with the recorded unlisted ether
  - [x] The trace continues at the recorded recipient (ADR-0026 point 8): the rollup transaction
        derived from the deposit's records (OP Stack portal deposits and standard bridge, Arbitrum
        ether) read there and confirmed by its own transfer or the L2 bridge's delivery event;
        "Continue on …" in the app, the command in the CLI; verified on Infura per chain
  - [x] Arbitrum and OP Mainnet: unlisted ether placed by balance at blocks (ADR-0026 point 9), so
        a forward or continued trace goes past wallets that contracts also paid; every balance
        recorded and verified on Infura
  - [x] Ether withdrawals from Arbitrum One, OP Mainnet and Base back to Ethereum (ADR-0027): the
        rollup's record (OP Stack standard bridge and message passer, hash recomputed; Arbitrum
        ArbSys) matched at the rollup's labelled bridge; its finalization on Ethereum found by the
        portal's or outbox's flag (bisected) and that block's event, and what it paid; "not
        finalized yet" said; "Continue on Ethereum"; verified by a second decoder on Infura
  - [ ] Token withdrawals from the rollups (burned on the rollup: matched at the burn, not at a bridge)
  - [ ] Withdrawals not read yet (ADR-0027 Consequences): OP Stack messages carrying ether through
        the messenger other than the standard bridge's; a withdrawal whose relay failed and was
        replayed later (followed to the replay); Arbitrum Nova; withdrawals before OP Mainnet's
        Bedrock and Arbitrum's Nitro
  - [x] Backward traces through unlisted ether on Arbitrum and OP Mainnet (ADR-0026 point 10): each
        placed piece a source of its own, "Not followed" at the wallet (who paid it is not listed);
        the listed sources followed as usual
  - [ ] Unlisted ether in the same block as the wallet's own transaction (a swap or withdrawal paying
        it ether): balances cannot order them within the block, so the branch stops there; a
        transaction's own internal transfers (receipt logs, or a trace API on a free plan) could
  - [x] Deposits into Scroll, Linea, Starknet (StarkGate) and Ronin, and Arbitrum retryable tickets
        carrying ether (ADR-0028): read from the bridges' own events; the fee a record states is
        part of the match (Scroll's unstated fee only when one transfer and one record match);
        verified by a second decoder on Infura (twelve real deposits)
  - [x] Deposits into the ZKsync chains (ADR-0030): ether, tokens and the legacy bridge, from the
        shared bridge's records to before it; the chain named by its id (ZKsync's list names it, an
        attribution), a chain's own request counted only where Ethereum's Bridgehub names its
        contract for that id; verified by a second decoder and Bridgehub call on Infura (eight
        real deposits)
  - [ ] ZKsync deposits not read yet (ADR-0030 Consequences): base-token deposits into chains whose
        currency is not ether (their fee is in that token); tokens of the chains bridged back
  - [x] Records that do not name the depositor, and Hop's L1 bridges (ADR-0031): matched only as
        the transaction's one transfer of the asset into the bridge and its one record of it; token
        from Hop's list (the verifier asks each bridge), relayer fee stated, chain by id (Hop's
        names, an attribution); verified by a second decoder on Infura (seven real deposits)
  - [x] Records without a depositor paired by amount within the transaction (ADR-0031 amendment): a
        batch of deposits of one asset reads each as its amount's; matching records are identical
        only when they say the same (chain and fee too), else ambiguous
  - [x] A trace whose starting transfer goes into a bridge reads the deposit record (a starting
        address that is a contract ends at its label, like any contract)
  - [x] Hop's CCTP bridge for USDC (ADR-0031 amendment): read only with Circle's burn of the rest
        for the recipient in the same receipt; fee to Hop's fee collector stated; verified by a
        second decoder and the bridge's `nativeToken()` on Infura (five real deposits)
  - [ ] Hop not read yet (ADR-0031 Consequences): arrivals (Hop's message through the other
        chain's bridge, Circle's mint for CCTP); deposits from the other chains to Ethereum
  - [x] Synapse's bridge (ADR-0032): `TokenDeposit` and `TokenDepositAndSwap`, read only where
        its proxy ran a source-checked implementation before and after the block (both readers
        read the slot); pairing through the bridge's zap and router (exact intake, ordered
        pass-through) and ether paid for a record of WETH the bridge's contracts wrapped; the
        swap a record asks for kept (Hop's too) and part of "identical"; the payment there said
        as Synapse's design; verified by a second decoder and slot reads on Infura (seven real
        deposits) and live through the zap's and the router's ether paths
  - [ ] Synapse not read yet (ADR-0032 Consequences): deposits that swap first (into nUSD, paired
        with no transfer), its redeem records (burns), its CCTP router and bridge, its RFQ bridge
        (`FastBridge`), arrivals
  - [x] Wormhole's token bridge (ADR-0033): the core's `LogMessagePublished` naming the token
        bridge (`Transfer`, `TransferWithPayload`), read only where both proxies ran
        source-checked implementations before and after the block; amounts scaled by the
        token's decimals read before and after it, wrapped tokens named by the bridge and burned, the
        core's message fee read; chains by Wormhole's own ids (names from its SDK); records
        naming their caller paired by caller and count, ether by the split the bridge's code
        makes (the part below its units sent back); verified by a second decoder and reads on
        Infura (twelve real records)
  - [ ] Wormhole not read yet (ADR-0033 Consequences): messages under the token bridge
        implementation not on Sourcify (blocks 15,521,728 to 15,575,860); other apps publishing
        through the core (NTT, relayers, its CCTP integration); deposits back to Ethereum;
        redemptions (arrivals)
  - [ ] Decode more bridges: Starknet's legacy
        `LogDeposit` and `DepositWithMessage`; Scroll's USDC gateway (not in Scroll's published
        list, so not labelled)
  - [ ] Arrivals of those deposits: Scroll, Linea, Starknet, Ronin and the ZKsync chains as account
        chains; Arbitrum
        retryable tickets followed to their redemption
- [ ] Report export: PDF + CSV/XLSX with path, amounts, evidence, confidence (PDF and CSV done, ADR-0014;
      XLSX open)
- [x] Case reproducibility (pinned block heights and label version): every trace records the chain tip when it
      finished and the label data used (SHA3-256 of each pack file and of all of them), in saved traces and
      every export; a saved trace runs again *as of* its recorded tip ("Run again as of block N", CLI
      `--as-of`): later transactions are ignored (address activity counts, contract checks and labels are
      those current when it runs, and the record says so)

## Accuracy control (ADR-0015)
- [x] Accuracy standard and release gate (ADR-0015); test builds on every push to main, version
      `+test.<commit>` recorded in traces
- [x] Bitcoin fact checker (`ct-verify`, `btc verify`, `btc trace --verify`): every transaction a trace
      read proved (txid hash, prevouts, Merkle proof, header proof of work, block agreed by both
      hosts); spends and address counts cross-checked; tampering tests on real data; the golden
      recordings pass live
- [x] Ethereum and Tron cross-checks (`eth|tron verify`, `trace --verify`): Tron against the TronGrid node
      API (raw transaction hash-checked) and Tronscan; Ethereum against a public node; every transfer, fee,
      block and contract flag, and each read history complete in the transactions seen; tampering tests on
      real data; both Tron golden recordings agree live (SDNY: 1,170 transactions, 13 addresses, 0 wrong)
- [x] Ethereum full-history second source: Etherscan with the user's free key (Settings page; tried before
      it is kept; never shown, logged or exported), its proxy for the whole history plus internal transfers;
      the free public node second (receipts for about a week only)
- [x] Etherscan checked live with a real key: both 2019 Ethereum golden cases agree in full (Exchange 10:
      117 transactions, 6 addresses), in the app too; real answers saved as fixtures (filed without the key);
      a free key allows 3 calls a second (paced at 400 ms, rate-limit answers retried)
- [x] Account chains: cross-check activity counts and whole histories (transfers in transactions the trace
      never saw): Tron via Tronscan's lists and TronGrid's counts, Ethereum via Etherscan (with a key);
      recordings keep the chain tip; a lacking transfer its own transaction confirms is "wrong"
- [x] Ethereum histories from Etherscan while a key is saved (ADR-0017): Blockscout lacks the logs of some
      2020 transactions and has wrong gas used (so fees) for others; never a silent switch between sources;
      cache keeps first pages apart by source; recordings keep their history source and are checked against
      other sources only (Blockscout's Etherscan-compatible lists as the second index, transfers only); a
      history no source can list is a gap. The four account golden recordings re-recorded with a chain tip
- [x] Verification in the app (ADR-0016): every trace keeps what it read; "Verify facts" with progress and
      Stop on live and saved traces (evidence saved with case traces, carried by case export/import);
      the verdict never passes while anything is wrong, unverified or not checked; PDF "Verification of the
      facts" section (or "Not verified"), JSON export
- [x] Ethereum traces from Etherscan only, key required (ADR-0018): transactions from Etherscan's `proxy`
      receipt and `txlistinternal&txhash=`, contract flag from `eth_getCode`, counts from the lists, token
      balances via `tokenbalance` for tokens the address moved; without a key a clear "add your free
      Etherscan key in Settings" (CLI and UI, link to Settings); cache keeps facts apart by source;
      Blockscout only as "Verify facts"' second index (REST v2, its contradiction alone "not verified").
      Both 2019 Ethereum golden cases re-recorded with the new reader. (The keyless unprocessed-blocks
      check is no longer needed: traces never read Blockscout.)
- [x] Optional TronGrid and Tronscan keys (ADR-0020): Settings sections and `CT_TRONGRID_KEY` /
      `CT_TRONSCAN_KEY`; sent only to their host in `TRON-PRO-API-KEY` by the shared HTTP client; keyed paces
      measured under the services' lockouts (TronGrid ~3/s, Tronscan 5/s); SDNY verification 2,019 s → 1,292 s
- [x] Re-read TronGrid's and Tronscan's API terms: the owner supplied both on 2026-12-07 (Tronscan's site
      blocks the build environment); recorded in DATA_SOURCES.md and ADR-0020; Settings gives Tronscan's real
      key steps (Developer → API → Create API Key), its excluded places, and TronGrid's allowlist/JWT hint
- [x] Etherscan's API terms read (supplied by the owner 2026-12-07; DATA_SOURCES.md): "Powered by
      Etherscan.io APIs" with a link on every Ethereum screen, PDF record, JSON/CSV provenance and PNG header
- [x] Etherscan terms, owner's decisions (ADR-0022): Settings and the README say a free key is personal and
      research use only (organisations need a paid plan, the user's responsibility); trace-only tool, no
      general explorer features
- [x] Ethereum from Alchemy, verified against Infura; Etherscan removed entirely (owner's decision
      2026-12-08; build plan `docs/plans/alchemy-switch.md`; replaces the two items below)
  - [x] Phase 0: Infura's terms and free plan read and tested (DATA_SOURCES.md); owner's answers in the plan
  - [x] Phase 1: ADR-0023 (Proposed until the gate passes)
  - [x] Phase 2: Alchemy reader (`ct-providers`), wired into ct-service and the CLI
  - [x] Phase 3: Infura verifier (`ct-verify`, `EthRpc::infura`, `CT_INFURA_KEY`, Settings): transactions from
        Infura's own node; internal transfers by balance (one unknown per address at a time, so amounts passed
        through a contract cannot cancel out; other activity in the block is a stated gap); native histories by
        balance and nonce at the window's ends; token histories by `eth_getLogs` (≤ 10,000 blocks a query,
        from the token's first block, at most 800 queries), wider windows by token balance at both ends,
        stated as such; tests on real answers (`tests/infura_verify.rs`)
  - [x] Phase 4: Etherscan removed (provider, verifier, fixtures, key setting, CLI variable, Tauri command,
        UI Settings, attribution in screens/exports/PDF/PNG, docs); Ethereum back in the disk cache; an old
        key left in `settings.json` is dropped from the file when it is next read
  - [x] Phase 5: golden cases and fixtures re-recorded (same leads, amounts and accounting): both 2019
        golden cases from Alchemy at their earlier blocks give identical reports; the real UI fixtures
        (`eth_*.json`) recaptured through `serve`, traces pinned to their earlier blocks: same leads and
        amounts; what changed is only that contract names and decoded method names are gone (ADR-0023)
        and address views now give first/last seen
  - [x] Phase 6: checks and the live accuracy gate; ADR-0023 Accepted (2026-12-08): workspace and UI tests,
        clippy (workspace and desktop), browser checks; gate `golden_account_live` (Ethereum checked by
        Infura, Tron by its second sources) passed in 44 min, `golden_live` (Bitcoin) in 9 min
  - [x] Capped activity counts (Alchemy's bands, TronGrid's one page, Tronscan's `total`) said "at least"
        in evidence, the verifier, the CLI and the address view; Tronscan's token count from `rangeTotal`
- [x] Contract names, method names and activity counts back (ADR-0024): names from Sourcify's verified
      source (`ct_providers::Sourcify`), Safe wallets by code hash, method names in the transaction view
      (verified ABI a fact; proxy implementation or signature database "probably"); "Verify facts" checks
      activity bands by Infura's nonce (sent transactions; wallets that mostly receive and busy contracts stay
      stated gaps) and each Sourcify name and code hash against Infura's code; tests on real answers
- [x] Etherscan cache and case-file retention (ADR-0022 decision 3): moot, no Etherscan data is read or
      cached any more (ADR-0023); Ethereum data cached before was in memory only
- [x] Raw Etherscan fixtures (ADR-0022 decision 4): removed from the tree with the provider (ADR-0023); they
      remain in git history unless the owner decides to rewrite it
- [x] WETH deposits and withdrawals (ADR-0021): read as WETH from and to the WETH contract (its `Deposit` /
      `Withdrawal` events), so ether into WETH and back is followed as a swap; WETH histories from the
      contract's event logs (`getLogs`, numbered by log index like transactions), transactions from receipts;
      "Verify facts" reads them the same way (a Blockscout-era burn still agrees); cache migration 4 drops
      WETH pages and transactions cached without them. Real fixtures: an account that wrapped and unwrapped
      (balance replay never below zero, ends at zero), a wrap transaction. Checked live: WETH received by
      that account traced through its unwrap into ether (3 swaps, accounting exact), and "Verify facts"
      against Alchemy passed (82 transactions, 6 addresses, 4 histories agreed, none wrong)
- [x] Activity counts of very busy addresses: Etherscan answered 999 rows (34 repeated) for the WETH
      contract's token list, which failed the address check (so the swap rule, so an unwrap ended at the
      contract); a short answer that is not the end is now banded from its rows alone (fixture)
- [x] Alchemy replaces Blockscout as Ethereum's second source (ADR-0019): the user's free key in Settings
      ("Alchemy key", `CT_ALCHEMY_KEY` in the CLI); archive receipts for the whole history, internal
      transfers, whole histories and activity counts from `alchemy_getAssetTransfers`; a contradiction no
      source agrees with is "wrong" again; pre-Byzantium success "unavailable", never guessed. Blockscout
      removed everywhere (verifier source, old reader, fixtures, host limits, golden-case defect entries);
      the four Exchange 10 transfers Blockscout lacked are now verified
- [ ] Report the Blockscout defects upstream (block 23,397,594, missing logs in blocks 10081906 and
      10340642, wrong gas used): only with the owner's OK
- [x] Large set of short real traces checked against a reference implementation (ADR-0035 A): 150 Bitcoin,
      40 Ethereum, 40 Tron sampled traces and 11 Bitcoin scenarios, checked live by the gate (no wrong fact) and
      replayed in CI against blind reference implementations written from TRACING.md (`tests/reference_btc*`,
      `tests/reference_account*`); they found 11 engine bugs, all fixed with tests
- [x] Account scenario sets (ADR-0035 A.14): real transactions per account path of TRACING.md §4.5, found
      by fixed queries, traced with labels and address checks on, admitted by A.5, replayed in CI against the
      blind reference and checked live by the gate (`ethereum_`/`tron_` scenario tests): Ethereum 23 (swaps,
      WETH wrap, exchange label, deposit addresses, busy wallet, contract, Safe, every decoded bridge family,
      a start at a bridge), Arbitrum One, OP Mainnet and Base (unlisted ether, "Brought from Ethereum",
      withdrawals), Tron (exchange label, busy wallet)
- [ ] Scenario paths not covered yet (ADR-0035 A.14): a WETH unwrap, Arbitrum One's unlisted ether
      (and the backward queries added for it on Arbitrum One and OP Mainnet: to record), a SunSwap swap
      and a deposit address on Tron; the verifier leaves a contract's first nonce (1, EIP-161) unconfirmed
      in a native history, which kept 8 Safe candidates out
- [ ] Tron: read TRX paid for TRC-10 tokens (`ParticipateAssetIssueContract`) as a transfer to the
      issuer, and state the Bancor exchanges' TRX legs (`ExchangeTransactionContract`) as a gap, in
      the reader and the verifier (found reviewing the pre-VM result fix, 2026-12-10)
- [ ] More golden cases from court documents (about 30, all chains)
- [ ] Exchange wallet lists refreshed from proof-of-reserves
- [x] Heuristic error rates measured and published for Ethereum and Tron (ADR-0035 B.7): busy wallets from
      Bitfinex's Ethereum and Tron lines; service stops at the Ethereum exchange accounts three complaints
      name (1:20-cv-00606, 1:20-cv-02396, 1:25-cv-01907), each reached one transfer in; read through the
      app's reader, checked by "Verify facts" against Infura/publicnode (Tron: TronGrid and Tronscan)
- [ ] Deposit addresses that sweep to several collecting wallets (OKX's, ADR-0035 B.7: the 3 errors of the Ethereum exchange-account row), with the row re-measured
- [ ] More truth for account rows: a Tron exchange account and an owner's own Ethereum or Tron wallet
      described as such in a document (none found yet), rollups
- [x] Rows Alchemy's Transfers API keeps from blocks the network replaced (ADR-0029, found by a live
      verified trace): where rows contradict each other or a receipt, the block is read and copies
      settled (a duplicated token transfer dropped, the block's time used) or the page is an error;
      cache migration 10. A lone copy is left to "Verify facts"

## Phase 6: Investigation workspace (ADR-0036, after the release gate)
Gap audit of the owner's UX specification: `docs/UX_AUDIT.md`.
- [x] Stage 0: audit of the specification against the app; ADR-0036
- [x] Stage 1: keep my place: each case remembers the saved trace left open and what was on screen
      (`workspace.json`, never read by the engine, not exported); "Pick up where you left off" on the case page
      with incomplete traces listed; recently opened addresses, transactions and traces on the start page
      (this window only); save status in the top bar for every case write
- [ ] Stage 1 follow-up: keep the graph's zoom and pan in the screen state (today it re-fits on opening)
- [x] Stage 2: findings in the case: title, observation (the investigator's summary) with the records it rests
      on (addresses, transactions, saved traces, leads), assessment labelled as the investigator's, their own
      confidence, limitations, open questions; bookmarks; an append-only activity log (`activity.jsonl`: traces,
      notes, findings, bookmarks, reports, verifications) with earlier versions of notes and findings to put
      back; findings in the case PDF; added from a trace's details; a lead link opens the saved trace on it.
      Case files are version 2 (an older app refuses them rather than drop findings); import keeps ids
- [x] Stage 3: Ctrl+K (⌘K) to the top bar search: ids looked up on their chain as before, and any text found
      in the cases (titles, notes, saved traces, notes on addresses, findings, bookmarks; ids also in saved
      traces' data), each result with its case, place and chain, keyboard and screen reader friendly;
      breadcrumbs on case pages
- [x] Stage 4a: "Why am I seeing this?" under every verdict: on leads, flows (change outputs with the
      signals that picked them, peel steps, swaps, allocations), labels and a transaction's page: the rule,
      how it decides, the records it rests on and what it does not establish. The rules and their thresholds
      are the engine's own list (`ct_trace::rules`, written from the code's constants; `rules.json` for the
      UI is generated from it and a test fails when it is out of date)
- [x] Stage 4b: a glossary page (the words the app uses, in plain language, by section, with a search box;
      a word the engine decides by a rule shows that rule under it from the same list as "Why am I seeing
      this?", so an entry states no number of its own), and its words across the app: hovering shows the
      short meaning, pressing opens it in place with a link to the entry, so looking a word up never
      leaves a trace. A Standard/Advanced switch in the top bar: Advanced adds rule ids, the raw fields of
      a lead, flow or point as the report has them, the record of what a trace was made with value by
      value, and a looked-up page's data source and when it was received. It changes only what is shown
- [x] Stage 4c: a Route tab beside the graph: the selected lead's route as a table, one row per transfer in
      the order the funds moved (when and in which transaction, from, to, what it is, the traced amount, how
      the amount is known, and the chain where a route crosses one), with a notice above the first amount
      that is an allocation: from there on amounts are what the rule counts as traced, not the same coins.
      The rows are the lines the graph highlights for the lead, and the two views share one selection.
      Cross-chain links on the graph: every transfer into a bridge is drawn from the bridge to the recipient
      its record names, a point "on another chain" with a shape of its own, by a dash-dot line whose ending
      and label say how far it is known (arrived, recorded, not delivered, recipient not known), with its
      own details, legend lines and glossary entry; never by colour alone
- [x] Stage 5: "Report…" on a case page opens a panel in three steps. First a check of the case
      (`lib/caseChecks.ts`): saved traces that cannot be read, are incomplete, have no record of what they
      were made with, or have no full check of their facts recorded (never checked, checked in part, checked
      with wrong facts: the latest "Verify facts" outcome in the case's activity log); findings with no
      records, with records no longer in the case, with no text, or with open questions; notes on something
      no saved trace shows. It lists, in three groups by weight, with a link to each trace or finding; it
      stops nothing and leaves nothing out. Then the parts: nine can be left out (the limits, case notes,
      findings, lead tables, lead details, labels, notes on items, method, label packs), and a report with a
      part left out says which at its start and in the case's activity log; the case's details, the reading
      guide, the list of saved traces and each trace's warnings, record, verification and accounting are
      always printed. The report gains "Limits of this report" (what the check pointed out), the recorded
      outcome of each saved trace's facts check under that trace (a report on one saved trace says it too),
      and "Method": the rules behind the verdicts the report holds, from the list behind "Why am I seeing
      this?", naming the version whose rules they are and every trace another version made (that box now
      says the same on such a trace). Last the file: PDF as before, or one HTML file written from the same blocks (`lib/html.ts`),
      with every text escaped, no script, nothing loaded, and a policy in the file that forbids both.
      Browser checks run the panel, open the HTML file and see that it asks the network for nothing.
- [x] Stage 6: layout. The bar between the graph and the results panel resizes the panel (dragged, or
      from the keyboard as a window splitter: arrows, Home, End, Enter for the default) and hides or shows
      it; a second bar under the details of a selection sets their share of the panel. Width, hidden or
      shown, and share are remembered (`lib/layout.ts`, `components/Splitter.tsx`); the panel gives way
      before the graph gets too small, is always shown where graph and results are stacked, and stays open
      while it says an error or a facts check with wrong facts. A trace, and a check of a trace's facts, now
      goes on when its page is left (`lib/tasks.ts`): every one that runs is listed in a strip at the
      bottom of every page with its progress, how long it has run and a Stop, and counted in the top bar
      (`components/TaskStrip.tsx`); one that ends unseen stays listed with how it ended until it is opened
      (its page shows the result without running again) or dismissed. At most three run at once and
      nothing is queued; closing or reloading the window stops them all. "Shortcuts" in the top bar and
      Ctrl+/ open a sheet of the keys the app handles (`lib/shortcuts.ts`, `components/Shortcuts.tsx`); the
      graph gains F (the selection, or the whole graph, into view) and R (lay out again), only while it has
      the focus. Reduced motion holds across the app: the running trace's sweeping bar and the graph's
      fading highlights followed the setting nowhere, and now do. The top bar takes a second line instead
      of making the page wider than a narrow window. Demo mode takes `&delay=<ms>` to make the recorded
      answers slow enough to try this; browser checks (`e2e/layout.e2e.mjs`) run all of it
- [x] Design pass after stage 6: every page in light and dark checked with an automated WCAG 2.1 AA audit
      (no contrast failures; landmarks and headings fixed): the page is the one main region under one banner,
      a "Skip to content" link is the first Tab stop (it moves the focus and leaves the address alone),
      every page has one first-level heading and no skipped heading level (the trace board, the selection's
      details and the request and rule blocks moved up a level, at the same size), both search forms are
      named, the table of an address's moves names its actions column. Alignment: summary cards lose the
      list's stray margin, buttons and the copy chip share a line, the start page's three cards end on one
      row of buttons, a row's two trace links start at the same edge, a selection's title and Close sit on
      one baseline; fields take the buttons' rounding, the file picker's button follows the theme, and the
      search boxes' hints fit. Browser checks (`e2e/layout.e2e.mjs`) keep landmarks, headings and the skip link
- [x] Story view (ADR-0041): a Story tab beside Graph and Route, first at the Standard level (the graph first
      at Advanced; the tab chosen last opens the next trace). The short answer first: where the traced funds
      ended up by kind of end (exchanges, other services, mixer, sanctioned or crime-linked, still held, not
      followed, created or destroyed), largest share first, a label named as a label. Then the route to the
      chosen end, one step per transfer, transfers within the hour told as one, a rest of a day or more said
      before its step; each step says how its amount is known (on-chain fact, share under the rule, inferred
      change with its confidence). The end with its meaning and "trace onward", and beside it what the trace
      establishes and what it does not. Written from the report only (`lib/story.ts`, tested on every
      recorded trace); browser checks in `e2e/story.e2e.mjs`
- [x] Money river (ADR-0041 point 7): a River tab after Story, the trace as bands as wide as their share of
      the traced amount, one column per hop; flows under 1% or past 8 a column drawn together as "Smaller flows",
      lines back to an earlier step counted, allocations said; a lead's end chooses the lead, its way in amber.
- [x] Timeline (ADR-0041 point 8): a Timeline tab after Route, the chosen lead's route on a time axis: a lane
      per point, how long the funds sat there, a mark per transfer (selects it); long waits shortened and written
      on the axis, dates exact, no reading of the pace.
- [x] Investigator board (ADR-0041 point 9, Advanced): the route table or the timeline under the graph, both at
      once, resizable and remembered; the Standard level does not offer it.
- [x] Views by level (ADR-0041 point 10): the Standard level shows only Story and River; Graph, Route and
      Timeline at Advanced, a choice made there kept for when Advanced is on again.
- [x] Graph arrows: slim open heads in ink, a little wider than the line (`arrowWidth` in `lib/graph.ts`), so
      thick lines no longer get large heads; cross-chain links keep their filled or hollow markers.

## Later
- Watchlists and alerts when traced funds move
- Self-hosted node presets for privacy
- More chains (e.g. BNB Smart Chain via own node, Litecoin via Esplora)
- CoinJoin demixing, ML-based entity classification
- Mobile app (same Tauri codebase)
- Court-oriented reporting (methodology appendix, error rates)
