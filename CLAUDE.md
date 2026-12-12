# ChainTrail – notes for Claude sessions

Free, open-source crypto tracing desktop app (alternative to commercial tools).
Owner has limited time: Claude does most of the implementation. Keep docs current so the
next session can continue without re-deriving context.

## Read first
- `docs/ROADMAP.md` – what is done, what is next (tick boxes as you finish items)
- `docs/ARCHITECTURE.md` – crates and data model
- `docs/TRACING.md` – heuristics and confidence rules (code must follow it)
- `docs/DATA_SOURCES.md` – free APIs, limits, what is not allowed (no scraping)
- `docs/decisions/` – ADRs; add a new one for any significant decision
- `docs/decisions/0015-accuracy-standard.md` – facts verified independently, release gate; no
  release without it (test builds come from `.github/workflows/test-build.yml` on every push to main)
- `docs/decisions/0034-release-pipeline.md` – how to release: bump the version in every manifest (a release is a
  new commit; the 0.4.0 bump lists the files), merge, run `accuracy-gate.yml` on the commit to be released (Actions
  tab, keys as repository secrets; Ethereum and Tron in parallel jobs, Bitcoin in parts one after another, ~6 h),
  then `release.yml` on that same commit, which refuses a commit without CI and the gate
- `docs/decisions/0035-short-traces-and-error-rates.md` – the short-trace set (sampled seeds, admission, the
  reference implementation) and the measured error rates; their rules are fixed: change them only with a new
  version of the set
- `docs/decisions/0036-investigation-workspace.md` + `docs/UX_AUDIT.md` – UX work (ROADMAP Phase 6): what is
  taken from the owner's UX specification, in which stages, and what is not adopted

## Model, effort and agents (tell the owner; they toggle the switches)
The owner sets the model, the effort level, and whether agents or sub-agents may run; Claude
cannot. So at the start of each ROADMAP step (and whenever the kind of work changes within one),
say in one or two lines which model tier and effort suit it, and whether agents, sub-agents,
background sessions or another setting (network hosts, keys) would help, with the reason. Then
carry on with whatever is set; never wait for the switch unless the step truly needs it.
Rough guide (name the current models in chat; no model IDs in the repository):
- Following an established pattern (another bridge of a decoded family, fixtures, UI wiring,
  docs): the top model at high effort; a mid-tier model is fine for mechanical edits.
- New design where a wrong rule would present a guess as a fact (probable bridge matching,
  heuristic thresholds, accuracy rules, ADRs): the top model at extra-high effort.
- Broad sweeps (auditing many files, label sources, reviewing a large diff): sub-agents help;
  say which and why. Independent long jobs (live accuracy gate, recording fixtures):
  a background session can run them.
- Long live runs (verify gate, golden recordings) cost time, not model quality: any tier.

## Hard constraints
- Zero running cost: free data sources only; standalone desktop app; no servers.
- Accuracy first: never present an inference or label as a fact. Every inference carries
  evidence + confidence (see `ct_core::claim`).
- Licences: dependencies and imported label data must be compatible with Apache-2.0.
- Never put personal data, API keys or the owner's identity in code, commits or requests.

## Layout
- `crates/ct-core` – domain types, no I/O
- `crates/ct-providers` – API adapters → `ct-core` types; fixtures in `tests/fixtures`; Ethereum from
  Alchemy, the user's free key required (`alchemy.rs` histories, paging, nonce completeness;
  `alchemy/reads.rs` transactions, address facts, balances; contract and method names from Sourcify,
  `sourcify.rs`, ADR-0024; `alchemy/weth.rs` WETH wraps from ether
  moves + receipts, ADR-0021; `bridges.rs` bridge deposit events from receipts (OP Stack, Arbitrum, Polygon PoS, ADR-0025; Scroll, Linea, StarkGate, Ronin, retryable ether, deposit fees, ADR-0028; ZKsync in `bridges/zksync.rs`, the chain by id, its request's contract confirmed by the Bridgehub in `alchemy/zk_chains.rs`, ADR-0030; Hop's L1 bridges and its CCTP bridge for USDC in `bridges/hop.rs`, records without a depositor, ADR-0031; Synapse in `bridges/synapse.rs`, kept only under a source-checked implementation read from the proxy's slot in `alchemy/synapse.rs`, ADR-0032; Wormhole's token bridge in `bridges/wormhole.rs`, finished in `alchemy/wormhole.rs` (both proxies' implementations, decimals, wrapped tokens, the core's message fee), ADR-0033); `withdrawals.rs` rollup withdrawals to Ethereum from rollup receipts and `alchemy/finalizations.rs` their finalization on Ethereum (portal/outbox flag bisected, one-block log), ADR-0027; Arbitrum, OP Mainnet and Base from the same reader with the same key, per `network.rs` (host, WETH9, internal listed), native pages checked against the balance, ADR-0026; bridge arrivals on the rollups from the deposit's derived transaction, `alchemy/arrivals.rs`, read after Ethereum traces by `ct_trace::account::read_arrivals` and checked by `ct_verify::account::verify_arrivals`; copies of rows from blocks the network replaced settled from the chain where they contradict, `alchemy/replaced.rs`, ADR-0029; shared EVM parsing in `evm.rs`; ADR-0023; no `eth_getLogs`: the free plan
  allows 10 blocks); without a key Ethereum fails with `KeyRequired`; Tron from TronGrid (`trongrid.rs`: TRX paid at
  TRC-10 token sales as transfers to the issuer, TRX through Bancor exchanges stated in `HistoryPage::unaddressed`
  from the node and stopped at by the trace, ADR-0039)
- `crates/ct-store` – SQLite cache wrapping any provider (`CachedBitcoin`, `CachedAccount`)
- `crates/ct-heuristics` – pure heuristics (CoinJoin, change, shape, services, clusters)
- `crates/ct-trace` – trace engine + `testing` module (in-memory provider, tx builders); `account/unlisted.rs`
  places ether Arbitrum/OP Mainnet histories do not list by the balance at blocks (ADR-0026 point 9; balances
  recorded in `AccountRecording::balances`, checked by the verifier on Infura); `rules.rs` is the list of rules
  behind every verdict, thresholds from the constants (ADR-0036 stage 4; UI `components/Why.tsx`,
  `lib/rules.ts`, generated `lib/rules.json`; the glossary `lib/glossary.ts`, `views/GlossaryView.tsx` and
  `components/Term.tsx` prints the same rules under its words; Advanced view `lib/level.ts`,
  `components/Advanced.tsx` adds rule ids, raw fields and the data record, display only)
- `crates/ct-verify` – independent fact checker (ADR-0015); `tests/short_traces/<chain>/` is the short-trace set
  (manifest + gzip recordings, format in `tests/short/mod.rs`, made by `examples/short_traces.rs`, ADR-0035; the `*-scenarios` sets are chosen paths, account ones in `examples/short_traces/scenarios.rs`, A.10 and A.14), compared with the
  blind reference implementations `tests/reference_btc*` and `tests/reference_account*` (written from TRACING.md alone, never
  the engine; each keeps a `DISAGREEMENTS.md`, ADR-0035 A.8): Bitcoin raw tx hash, Merkle proof, header
  proof of work, both Esplora hosts agreeing; Ethereum/Tron cross-checked against second sources
  (`account/`; Ethereum's second source is Infura with the user's free key, `account/eth.rs` +
  `eth/infura.rs`, ADR-0023; the rollups against Infura's node for each, ADR-0026: transactions from its own node, internal transfers and native histories by
  balance/nonce arithmetic in `check.rs`, token histories by `eth_getLogs` or token balance; activity
  bands by Infura's nonce, Sourcify names by its own request + Infura's code hash, ADR-0024; Alchemy,
  `eth/alchemy.rs`, checks traces read before ADR-0023; bridge deposits by its own decoder, `eth/bridges.rs` (ADR-0025, ADR-0028; ZKsync with its own Bridgehub call, `eth/zksync.rs`, ADR-0030; Hop with each bridge's own token call, `l1CanonicalToken()` or the CCTP bridge's `nativeToken()`, `eth/hop.rs`, ADR-0031; Synapse with its own slot reads, `eth/synapse.rs`, ADR-0032; Wormhole with its own decoder and reads, `eth/wormhole.rs`, ADR-0033); rollup withdrawals and their Ethereum finalization by `eth/withdrawals.rs`, ADR-0027); own request/parsing code, never the cache; tests
  on saved real responses (`tests/fixtures`); `tests/error_rates/` is the measured-error-rate corpus (`wasabi`/`court`/
  `bitfinex`/`bitfinex-accounts`/`court-accounts` `.json.gz`, `SOURCES.md`, `baseline.json`; format in `corpus.rs`; made by `examples/error_rates.rs`,
  recomputed by `tests/error_rates.rs`, which checks TRACING.md's "Measured error rates" and writes it with
  `CT_WRITE_ERROR_RATES=1`, ADR-0035 B)
- `crates/ct-cli` – `chaintrail` binary
- `crates/ct-labels` – label packs (TOML), index, OFAC importer; `build.rs` embeds `data/labels/*.toml`
- `data/labels` – built-in label packs + `SOURCES.md` (generated)
- `tools/import_graphsense.py` – regenerates `gs-*.toml` packs from a GraphSense checkout
- `tools/import_official.py` – regenerates Ethereum/rollup/Tron packs from official protocol sources
  (DEX, bridge, mixer contracts, the rollups' own bridge contracts; USDT issuer from the ledger); `tools/label_addresses.py` is
  their shared address checks (EIP-55, Base58Check)
- `crates/ct-service` – `AppService`: every UI command; `views.rs` is the UI contract; `cases.rs` keeps
  case files (ADR-0013) in `<app data>/cases`, with findings and bookmarks in `cases/memory.rs`, the
  activity log in `cases/activity.rs` and search across cases in `cases/search.rs` (ADR-0036; UI
  `components/CaseMemory.tsx`, `lib/memory.ts`, `components/Search.tsx`, `lib/search.ts`); `evidence.rs` keeps what each trace read and `verify.rs`
  runs "Verify facts" (ADR-0016); `settings.rs` keeps the Alchemy and Infura keys and the optional TronGrid
  and Tronscan keys (ADR-0020; sent in a header by the shared HTTP client, `ct_providers::HostKeys`)
  (`<app data>/settings.json`, never sent to the UI, logs or exports)
- `app/ui` – React + TS + Cytoscape UI; `src/api/types.ts` mirrors `views.rs` (change both together);
  `fixtures/` are real responses for mock mode and tests, except `synthetic-*.json` (Ethereum/Tron, made
  by `crates/ct-service/examples/synthetic_ui_fixtures.rs` until real recordings replace them);
  `lib/model.ts` turns Bitcoin and account traces into one model for graph, leads, details and exports;
  the board's Route tab (`lib/routeTable.ts`, `components/RouteView.tsx`: a lead's route as a table, sharing
  the graph's selection) and cross-chain links (`lib/cross.ts`: status from a lead's bridge records, drawn
  by `lib/model.ts` and `lib/graph.ts`, details in `components/CrossDetails.tsx`) are ADR-0036 stage 4c;
  PDF reports (ADR-0014): `lib/report.ts` says what is in them, `lib/pdf.ts` lays them out (pdf-lib, fonts
  bundled by `lib/fonts.ts`), `lib/pdfExport.ts` saves them; a case report (ADR-0036 stage 5) starts from
  `components/CaseReport.tsx`: the check before it (`lib/caseChecks.ts`; `lib/caseReportData.ts` reads the
  saved traces and each one's latest facts check from the activity log), the parts to print, and PDF or
  HTML (`lib/html.ts`, `lib/htmlExport.ts`: the same blocks, one file that loads and runs nothing) or Excel
  (`lib/workbook.ts` the sheets, `lib/xlsx.ts` our own writer, `lib/xlsxExport.ts`; the report sheet, then leads,
  transfers, small branches and labels as tables, amounts as exact text, ADR-0037; a new block kind needs all
  three writers); ADR-0036 stage 6: traces and facts checks start through `lib/tasks.ts`
  and go on when their page is left, listed on every page by `components/TaskStrip.tsx` (a new kind of
  long work goes through it too, never around it); the board's bars `components/Splitter.tsx` with the
  remembered layout `lib/layout.ts`; the shortcut sheet `components/Shortcuts.tsx` lists `lib/shortcuts.ts`
  (a new key handler needs its line there; no bare character key outside the control that owns it)
- `app/src-tauri` – Tauri 2 shell (own Cargo workspace; MPL deps allowed here only, ADR-0009)

## Commands
```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                 # offline
cargo test --workspace -- --ignored    # live API tests (needs network)
CT_RECORD_FIXTURES=1 cargo test -p ct-providers <test>   # record a new test's missing API fixtures once
cargo run -p ct-cli -- btc address <addr>
cargo run -p ct-cli -- btc trace <txid> [--vout N | --to ADDR] [--backward] [--verify]
cargo run -p ct-cli -- btc verify <recording.json> [--tip H]   # check a --record file against the chain
CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo test -p ct-verify -- --ignored --nocapture --test-threads=1 <bitcoin_|ethereum_|tron_>   # accuracy gate for one chain: golden recordings + short-trace and scenario sets checked live (Ethereum needs the keys, and checks the rollups' scenario sets too; `CT_SHORT_PART=k/n` checks every n-th short trace from the k-th: the gate runs Bitcoin in parts, one after another, never two clients of blockstream.info at once)
cargo test -p ct-verify --test short_traces   # the short-trace set offline: every recording replays to its live report (CI)
cargo test -p ct-verify --test reference_btc --test reference_account   # stored reports and generated graphs equal the blind references; every mutation caught (CI; larger runs: CT_REFERENCE_CASES=N for Bitcoin, CT_REF_CASES=N for accounts)
cargo run -p ct-verify --example short_traces -- refresh <set> "<commit>: <why>"   # after an engine fix changes reports: replay offline, store the new reports, recordings kept, listed in the manifest (ADR-0035 A.13)
cargo run -p ct-verify --example change_eval [read]   # Bitcoin change detection on stored transactions with known change, offline (ADR-0038); `read` refetches the fresh-address corpus tests/change_signals/ live from mempool.space, slowly
cargo test -p ct-verify --test error_rates    # measured error rates offline: recomputes TRACING.md's section from tests/error_rates/ (CT_WRITE_ERROR_RATES=1 writes it); fails if a row's errors rise or its decided cases fall against baseline.json without an accepted ADR naming the row (ADR-0035 B)
cargo run -p ct-verify --example error_rates -- <wasabi|wasabi-sources|court|bitfinex|all>   # rebuild that corpus live (no keys; both Esplora hosts must agree; court needs pdftotext, takes an hour or more, resumes after a stop)
CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo run -p ct-verify --example error_rates -- <bitfinex-accounts|court-accounts>   # the Ethereum/Tron rows (ADR-0035 B.7): read through the app's reader, checked by "Verify facts"; court-accounts needs pdftotext; not while the gate's Ethereum job runs (shared Infura credits)
cargo run -p ct-verify --example short_traces -- <bitcoin|ethereum|tron> <count>   # sample/extend the short-trace set live (ADR-0035; resumable; Ethereum: CT_ALCHEMY_KEY + CT_INFURA_KEY; Tron keys optional; a wrong fact stops it)
cargo run -p ct-verify --example short_traces -- <ethereum|arbitrum|optimism|base|tron>-scenarios 0   # the account scenario sets (ADR-0035 A.14: labels and address checks on; queries and paths in examples/short_traces/scenarios.rs; resumable; keys as above, the rollups too)
CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test <btc_verify|account_verify|eth_verify> -- --test-threads=1   # record verifier fixtures
cargo run -p ct-cli -- eth|tron|arb|op|base tx <hash> | address <addr> [--cursor C]   # arb/op/base: Alchemy key too
CT_ALCHEMY_KEY=… cargo run -p ct-cli -- eth …   # every Ethereum command needs the key
CT_TRONGRID_KEY=… CT_TRONSCAN_KEY=… cargo run -p ct-cli -- tron …   # optional Tron keys: faster (ADR-0020)
cargo run -p ct-cli -- eth|tron trace <hash> --to ADDR [--token CONTRACT] [--backward] [--rule pro-rata|fifo|lifo|libr|poison] [--verify]
cargo run -p ct-cli -- eth|tron|arb|op|base verify <recording.json>   # cross-check a --record file (Tron: node API + Tronscan; Ethereum: CT_INFURA_KEY=… for Infura, else public node ~1 week; rollups: Infura only, key required)
CT_RECORD_FIXTURES=1 CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo test -p ct-verify --test <infura_verify|alchemy_verify|rollup_verify> -- --test-threads=1   # record Ethereum verifier fixtures (filed without keys)
# record an account golden case: … trace … --no-labels --record crates/ct-trace/tests/golden/account/<case>.json
cargo run -p ct-cli -- labels lookup <addr> | labels packs | labels add ... | labels update-ofac
# regenerate built-in OFAC snapshot: labels update-ofac --file SDN.XML --out data/labels/ofac-sdn.toml
# regenerate GraphSense packs: python3 -B tools/import_graphsense.py <graphsense-tagpacks checkout> data/labels
# regenerate official packs: python3 -B tools/import_official.py <dir of source clones> data/labels --check-chain
#   (prints the clone commands for missing sources; --check-chain needs network; add
#   --eth-rpc URL and --rpc CHAIN=URL where publicnode is not reachable, and --only ID,ID to check just new packs)
cargo run -p ct-service --example synthetic_ui_fixtures -- app/ui/fixtures   # synthetic Ethereum/Tron UI fixtures
CT_UPDATE_RULES=1 cargo test -p ct-trace rules   # regenerate app/ui/src/lib/rules.json from ct_trace::rules
cargo run -p ct-cli -- serve --port 7979 --token devtoken   # API + built UI for browser testing
CT_RECORD_FIXTURES=1 CT_ALCHEMY_KEY=… cargo test -p ct-providers alchemy   # record the reader's fixtures (filed without keys)
(cd app/ui && npm ci && npm run licences && npm test && npm run build)
(cd app/ui && npm run e2e)            # graph, case-file, report (PDF, HTML, Excel), glossary and layout browser checks on recorded traces (after build)
#   CT_E2E_PDF_DIR=<folder> keeps the reports the checks make; read the PDFs with pdftotext / pdftoppm, the .xlsx with
#   soffice --headless --convert-to pdf or python3 -c "import openpyxl; …"
(cd app/ui && npm run dev)            # http://localhost:5173/#token=devtoken (proxies /api to 7979)
http://localhost:5173/?mock=1         # UI on recorded fixtures, no network (&delay=5000: traces and checks take that long, to try the running-work strip)
cargo clippy --manifest-path app/src-tauri/Cargo.toml -- -D warnings
(cd app/src-tauri && npx @tauri-apps/cli@2 build --bundles deb)   # Linux installer
# after any desktop/UI dependency change (CI checks it is current):
cargo fetch --manifest-path app/src-tauri/Cargo.toml && cargo metadata --format-version 1 --manifest-path app/src-tauri/Cargo.toml | python3 tools/third_party_notices.py --npm app/ui > app/src-tauri/THIRD_PARTY_NOTICES.md
```
Linux GUI testing: `xvfb-run` + `import -window root` screenshots; Playwright is pre-installed.

## Conventions
- Rust 2024 edition. Errors via `thiserror` in libraries, `anyhow` in the CLI.
- Amounts: raw base units `u128` + decimals. Never floats for amounts.
- New API parsing → save a real response as a fixture and test against it.
- Small commits; update ROADMAP checkboxes in the same commit as the feature.
- Trace engine invariant: leads + fees + below-threshold = seed amount (tests assert it).
- Heuristic thresholds/weights live as named constants next to their tests; change them
  together with `docs/TRACING.md`. `ct_trace::rules` (the UI's "Why am I seeing this?") is written
  from those constants: a new heuristic id needs a rule there (a test fails without one), and after any
  change to it or to a constant it prints, regenerate `app/ui/src/lib/rules.json`. A new rule also needs a
  word in the UI's glossary (`app/ui/src/lib/glossary.ts`, a test fails without one); glossary entries
  state no numbers (the rule under the word has them).
- Dependency licences: see ADR-0007 (no copyleft without a decision).
- UI: amounts are integer base units (sats; wei/sun/token units as decimal strings), formatted with the
  BigInt helpers in `app/ui/src/lib/format.ts` (`formatUnits`); never present an inference or label as a
  fact (use `describeClaim`, `Basis`; account amounts after mixing or a swap are allocations, `isAllocated`).
- Label data: only sources allowed by ADR-0008; never scrape explorer label pages. Add the
  pack to the allowlist in `tools/import_graphsense.py` or document the source in SOURCES.md.
