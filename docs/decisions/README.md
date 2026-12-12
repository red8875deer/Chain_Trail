# Architecture decision records

One file per significant decision: context, decision, consequences.
Supersede a decision with a new record instead of editing the old one.

| # | Decision | Status |
|---|---|---|
| [0001](0001-standalone-zero-cost.md) | Standalone desktop app with zero running cost | Accepted |
| [0002](0002-rust-tauri-react.md) | Rust core, Tauri 2 shell, React + TypeScript UI | Accepted |
| [0003](0003-initial-coverage.md) | First chains: Bitcoin, Ethereum, Tron | Accepted |
| [0004](0004-on-demand-analysis.md) | On-demand fetching and local analysis | Accepted |
| [0005](0005-claims-model.md) | Facts, inferences and attributions are separate claim kinds | Accepted |
| [0006](0006-license.md) | Apache-2.0 licence | Accepted (revisit before outside contributions) |
| [0007](0007-dependency-licences.md) | Permissive dependency licences only | Accepted |
| [0008](0008-label-data.md) | Label data sources and format | Accepted |
| [0009](0009-mpl-in-desktop-shell.md) | MPL-2.0 allowed for unmodified desktop-shell dependencies | Accepted |
| [0010](0010-app-architecture.md) | One service, two front doors (desktop app and local browser mode) | Accepted |
| [0011](0011-graph-display-layer.md) | The drawn graph is a readable view of the trace, never a different trace | Accepted |
| [0012](0012-account-tracing.md) | Tracing on account chains (Ethereum, Tron) | Accepted |
| [0013](0013-case-files.md) | Case files: investigations kept on this computer, traces saved with what they used | Accepted |
| [0014](0014-pdf-report.md) | PDF reports of a trace or a whole case, made in the UI from the same model as the screen | Accepted |
| [0015](0015-accuracy-standard.md) | Accuracy standard: facts verified independently, inferences measured, releases gated | Accepted |
| [0016](0016-verification-in-the-app.md) | Verifying a trace's facts from the app; evidence kept with saved traces; Etherscan key in Settings | Accepted |
| [0017](0017-etherscan-histories.md) | Ethereum histories from Etherscan when a key is saved (Blockscout lacks some logs, has wrong fees) | Partly replaced by 0018 |
| [0018](0018-etherscan-only-ethereum.md) | Ethereum from Etherscan only, with the user's free key; Blockscout only as Verify facts' second index | Accepted; decision 4 replaced by 0019; replaced by 0023 |
| [0019](0019-alchemy-second-source.md) | Alchemy (the user's free key) replaces Blockscout as Ethereum's second source; Blockscout removed | Accepted |
| [0020](0020-optional-tron-keys.md) | Optional TronGrid and Tronscan keys (a header, sent only to their hosts) for faster Tron | Accepted |
| [0021](0021-weth-wraps-as-moves.md) | WETH wrapping and unwrapping read as moves to and from the WETH contract (histories from its event logs) | Accepted |
| [0022](0022-etherscan-terms.md) | Living with Etherscan's API terms: attribution everywhere; free-plan use, cache retention and public fixtures to decide | Accepted in part; moot once 0023 is accepted |
| [0023](0023-alchemy-reads-infura-verifies.md) | Ethereum read from Alchemy, verified against Infura (both the user's free keys); Etherscan removed | Accepted |
| [0024](0024-sourcify-names-infura-counts.md) | Contract and method names from Sourcify (verified source; signature database as an inference); Safe wallets by code hash; activity counts checked by Infura's nonce | Accepted |
| [0025](0025-bridge-deposits.md) | Bridge deposits read from the bridge's own events (OP Stack, Arbitrum, Polygon PoS): recipient on the other side as a fact, destination from the label; verified by a second decoder | Accepted |
| [0026](0026-rollups.md) | Arbitrum One, OP Mainnet and Base as account chains (Alchemy reads, same key); ether the source does not list found by the balance and stopped at, never guessed | Accepted |
| [0027](0027-rollup-withdrawals.md) | Ether withdrawals from Arbitrum One, OP Mainnet and Base followed to their finalization on Ethereum by what the portal or outbox knows them by (hash recomputed, block bisected, one-block log); verified by a second decoder | Accepted |
| [0028](0028-more-bridge-deposits.md) | Deposits into Scroll, Linea, Starknet (StarkGate) and Ronin and ether in Arbitrum retryable tickets read from the bridge's own events; the fee a record states (or that it states none) part of the match | Accepted |
| [0029](0029-replaced-blocks.md) | Rows Alchemy's Transfers API keeps from blocks the network replaced: a block is read from the chain where rows contradict each other or a receipt; copies settled by its header and receipts, or the page is an error | Accepted |
| [0030](0030-zksync-deposits.md) | Deposits into the ZKsync chains: the record names the chain by id; ether paired one to one with the chain's own request, whose contract counts only where Ethereum's Bridgehub names it for that id at the block; tokens from the vault's burn, the shared and legacy bridges' records; chain names from ZKsync's list as an attribution | Accepted |
| [0031](0031-records-without-a-depositor.md) | Bridge records that do not name the depositor (Hop): a transfer's only when it is the transaction's one transfer of the asset into the bridge and the bridge's one record of it; Hop's L1 bridges decoded for listed bridges (token from Hop's list, the verifier asks each bridge), relayer fee stated, chain by id with Hop's names as an attribution | Accepted |
| [0032](0032-synapse-deposits.md) | Synapse deposits read only under source-checked implementations of its proxy; pairing by amount checks exact intake and that the bridge's other contracts pass on what they take, in order; ether paired with records of WETH its contracts wrapped; the swap a record asks for kept | Accepted |
| [0033](0033-wormhole-deposits.md) | Wormhole token bridge deposits: the core's `LogMessagePublished` naming the token bridge, read only under source-checked implementations of both proxies; amounts scaled by the token's decimals read at the block, wrapped tokens named by the bridge and burned; records naming their caller paired by caller and count; ether by the split the bridge's code makes (the part below its units sent back, the message fee read); chains by Wormhole's own ids | Accepted |
| [0034](0034-release-pipeline.md) | Release pipeline: the release workflow requires CI and the live accuracy gate (run in Actions with the keys as secrets) on the commit; no release until the short-trace set and error rates exist; Intel Mac installer; SHA256SUMS and build provenance; signing open | Accepted |
| [0035](0035-short-traces-and-error-rates.md) | The short-trace set and measured error rates: seeds sampled by hash order, short settings, each trace frozen a window after its seed, admitted only if it replays from its recording and checks live with nothing wrong or unverified within a budget (every candidate listed); replayed and compared with an independent reference implementation in CI, checked live per chain in the gate; error rates only against independent ground truth, printed as rates only above a minimum n and entity diversity, current by an offline test, no silent regressions | Accepted |
| [0036](0036-investigation-workspace.md) | Investigation workspace from the owner's UX specification: memory around the traces (resume, findings with observation apart from assessment, bookmarks, activity, search, explanations, completeness check) in the case folder; server stack, 3D, risk scores and assistant not adopted | Proposed |
| [0037](0037-excel-export.md) | Excel export: the report on its first sheet (the same blocks as the PDF and HTML), then leads, small branches, transfers and labels as tables; amounts as exact text; written by our own small writer, no dependency | Proposed |
| [0038](0038-change-detection-signals.md) | New change-detection signals measured on stored transactions with known change, neither adopted: fresh address adds no reliable guess (and contradicts address reuse), fiat-round is noise at daily prices; `change_eval` and its corpus kept for later looks | Proposed |
| [0039](0039-trc10-sales-and-bancor-exchanges.md) | TRX paid at TRC-10 token sales read as a transfer to the issuer; TRX through Tron's Bancor exchanges stated (amount, direction, exchange) from the node, never a transfer, and the trace stops there; both verified by the second sources | Accepted |
