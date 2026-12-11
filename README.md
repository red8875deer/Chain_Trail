# ChainTrail

**Free, open-source cryptocurrency tracing.** Follow funds forwards and backwards across
Bitcoin, Ethereum, Tron and the Ethereum rollups Arbitrum One, OP Mainnet and Base, see where
they end up (exchanges, mixers, bridges, DeFi protocols, sanctioned wallets), and get a list
of leads instead of a wall of wallet IDs.

> Status: early development. 0.4 is the first release made through the accuracy gate described
> under *Use it*. Bitcoin, Ethereum and Tron tracing (and, new in 0.4, Arbitrum One, OP
> Mainnet and Base) with address labels, an interactive graph and a desktop app; tokens, swaps
> and selectable allocation rules on Ethereum and Tron; deposits from Ethereum into the
> bridges listed under *Coverage* read from the bridge's own records, deposits into OP Mainnet
> and Base and ether deposits into Arbitrum One followed to their arrival, and ether
> withdrawals from the rollups followed to Ethereum; *Verify facts* checks a trace's facts
> against independent sources; case files with notes, findings, bookmarks, an activity log and
> search across cases; reports as PDF, CSV, JSON and PNG, and case reports as PDF or HTML. Not
> yet ready to rely on for real investigations: the gate checks facts, not the inferences
> drawn from them, so verify every lead. See [docs/ROADMAP.md](docs/ROADMAP.md).

## Goals

- **Answer "where did the money go?"** Automatic tracing stops at real-world endpoints and
  produces leads: *"4.2 BTC reached a deposit address at Exchange X on 2026-03-02"*.
- **Accurate and honest.** Every claim is marked as an on-chain fact, an inference, or an
  attribution, with its source and confidence. Uncertain links are never shown as certain.
- **Costs nothing to run.** A standalone desktop app that uses free public data sources.
  No servers, no subscriptions. Optionally point it at your own node later.
- **Open data.** Address labels live in this repository with a source for every entry,
  so anyone can review, correct and extend them.

## Coverage

| Chain                          | Assets traced                         | Status                                         |
|--------------------------------|---------------------------------------|------------------------------------------------|
| Bitcoin                        | BTC                                   | available (0.3)                                |
| Ethereum                       | ETH, USDT, USDC (and any ERC-20)      | available (0.3); your free Alchemy key since 0.4 |
| Tron                           | TRX, USDT (and any TRC-20)            | available (0.3)                                |
| Arbitrum One, OP Mainnet, Base | ETH, USDC (and other ERC-20)          | new in 0.4, same Alchemy key; not yet covered by the accuracy gate |

Why these: Bitcoin, Ethereum and Tron carry most of the value in fraud, scam and ransomware
cases, and each has a free data source (Ethereum and the rollups a free plan with your own
key); the rollups follow from Ethereum: its main bridges lead there. See
[docs/decisions](docs/decisions) for the reasoning.

On the rollups the built-in labels name only their own bridge contracts, so other endpoints
there are inferred; WETH on OP Mainnet is not traced, and ether on Arbitrum One and OP
Mainnet can stop where contracts moved ether the data source does not list (TRACING.md, Known
limits). Bridges: deposits from Ethereum into the rollups' own bridges, Polygon PoS, Scroll,
Linea, Starknet, Ronin, the ZKsync chains, Hop, Synapse and Wormhole's token bridge are read
from the bridge's own records (who is to receive, and the destination chain's id); other
bridges end at their label.

## Use it

**Desktop app.** Download the installer for your system from the
[releases page](../../releases) (built by the [release workflow](.github/workflows/release.yml)):
`.msi` or `-setup.exe` for Windows, `.dmg` for macOS (`aarch64` for Apple Silicon; `x64` for
Intel, from 0.4), `.deb`, `.rpm` or `.AppImage` for Linux. Early builds are not code-signed, so your system
warns before opening them:

- Windows: on "Windows protected your PC", choose *More info*, then *Run anyway*.
- macOS: open the app once, then *System Settings → Privacy & Security → Open Anyway*. If
  macOS says the app is damaged, run `xattr -dr com.apple.quarantine /Applications/ChainTrail.app`.
- Linux AppImage: `chmod +x ChainTrail_*.AppImage` first.

To check a download is the file this repository built (from 0.4 on):
`sha256sum -c SHA256SUMS --ignore-missing` (macOS: `shasum -a 256 -c SHA256SUMS --ignore-missing`)
with the release's `SHA256SUMS`, or, with the GitHub CLI, `gh attestation verify <installer> --repo <owner>/<repo>` (the release notes give
the command in full). From 0.4 on, each release's notes say what was checked on its commit.

Test builds of the latest `main` (not releases: their version reads `<version>+test.<commit>`)
are on the [Test build](../../actions/workflows/test-build.yml) runs: open the newest run and
download the installer for your system under *Artifacts* (signed-in GitHub users only).
Releases are made only when the accuracy checks pass
([ADR-0015](docs/decisions/0015-accuracy-standard.md)); the release workflow refuses a commit on
which CI and the live [Accuracy gate](../../actions/workflows/accuracy-gate.yml) have not both
passed ([ADR-0034](docs/decisions/0034-release-pipeline.md)); 0.4 is the first release made this
way (0.3 came before the gate). The gate checks the facts read by the golden cases and by a
set of short traces (150 on Bitcoin, 40 on Ethereum and 40 on Tron, sampled from the chain,
plus 11 chosen Bitcoin scenarios; ADR-0035), live, against the chain and second sources; a
fact it cannot check is listed as a stated gap. It checks facts, not inferences, and neither
the short traces nor the golden cases cover label rules (both run without labels), bridges,
swaps or the rollups; each release's notes list what is left out. What is known about the inferences' errors, and
what is not measured, is in [TRACING.md](docs/TRACING.md#measured-error-rates): counts on
wallets whose owners a cited source identifies, not accuracy percentages.

**In your browser, on your own computer.** Needs Rust 1.88 or later and Node.js 22.
Build once, then run from the repository folder:

```sh
(cd app/ui && npm ci && npm run build)
cargo run --release -p ct-cli -- serve
# open the link it prints (http://127.0.0.1:7878/#token=…)
```

Only your computer can connect, and the link contains an access token made afresh at each start.
To look around without any network use, open `http://127.0.0.1:7878/?mock=1` instead:
recorded traces, clearly marked as demo data.

**A first test.** The home page lists documented court cases on each chain: *Run trace*
replays one against live data (Colonial Pipeline on Bitcoin, Exchange 10 on Ethereum,
al-Qassam donations on Tron; the first run takes up to a minute or two, repeats come from
the cache). To trace your own transaction, paste its id in the search box: on Bitcoin
use *Trace this output* (or trace the whole transaction), on Ethereum and Tron *Where it
went* or *Where it came from* on the transfer you care about. Click a lead to see its path
and why ChainTrail believes it; *Save to case…* keeps it with your notes, and the results
export as PDF, CSV, JSON or PNG; *Report…* on a case page checks the case first, then saves
the parts you pick as one PDF or HTML file. *Verify facts* checks the on-chain facts the trace
read against independent sources, live, and lists what it could not check as not verified;
labels and inferences are not facts, and it does not raise their confidence (for Ethereum facts older than about a week, and for any Arbitrum,
OP Mainnet or Base trace, add a free Infura key under *Settings*).

**Ethereum and the rollups need your own free Alchemy key** (dashboard.alchemy.com, no card
needed; for Arbitrum One, OP Mainnet and Base, enable those networks in your Alchemy app),
added under *Settings* or set as `CT_ALCHEMY_KEY` for the command line. *Verify facts* checks
them against a second, independent source with your own free Infura key (app.infura.io;
`CT_INFURA_KEY`; for the rollups, with the Arbitrum, Optimism and Base networks allowed).
Bitcoin and Tron need no key (ADR-0023); optional TronGrid and Tronscan keys make Tron faster
(ADR-0020).

**Command line.**

```sh
# Where did the 10 BTC of the first Bitcoin payment go?
cargo run -p ct-cli -- btc trace f4184fc596403b9d638783cf57adfe4c75c605f6356fbc91338530e9831e9e16 --vout 0
# Where did the funds of a transaction come from?
cargo run -p ct-cli -- btc trace <txid> --backward
# Where did stolen USDT on Ethereum go? (the transfer's hash, its recipient, the token)
CT_ALCHEMY_KEY=… cargo run -p ct-cli -- eth trace 0x8de5a8ae18cc347467ee9729cfdc6d705a39dac10abb05d6c050f01cd3098e1b \
  --to 0x8bb65fb263585d04a139d4213cc6a96637fd1fc5 --token 0xdac17f958d2ee523a2206206994597c13d831ec7
# Tron works the same way (tron tx | address | trace); --rule fifo|lifo|libr|poison|pro-rata
# Arbitrum One, OP Mainnet and Base too (arb | op | base), with the same Alchemy key
# Who owns this address? (sanctions lists, exchanges, mixers, ransomware, ...)
cargo run -p ct-cli -- labels lookup 1Kr6QSydW9bFQG1mXiPNNu6WpJGmUa9i1g
# Keep the sanctions list current
cargo run -p ct-cli -- labels update-ofac
```

About 49,000 labelled addresses ship with the app, each with a link to its source (see
[data/labels/SOURCES.md](data/labels/SOURCES.md)). Add your own from the Labels page or
with `labels add` (a `0x` address is taken as Ethereum's). Fetched data is cached in your user
data folder (`chaintrail/cache.sqlite`), so repeat traces are fast; bridge arrivals and
withdrawal finalizations are always read live.

### Build the desktop app yourself

Needs Rust 1.90 or later (the desktop shell's Tauri libraries need it), Node.js 22 and,
on Linux, `libwebkit2gtk-4.1-dev` and friends (see `.github/workflows/ci.yml`).

```sh
(cd app/ui && npm ci)
cd app/src-tauri && npx @tauri-apps/cli@2 build
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md): how the app is put together
- [Tracing methodology](docs/TRACING.md): heuristics, endpoints, leads, confidence
- [Data sources](docs/DATA_SOURCES.md): which free APIs are used and their limits
- [Roadmap](docs/ROADMAP.md): phases and progress
- [Decision records](docs/decisions): why things are the way they are

## Privacy note

Public APIs can see which addresses you look up. Ethereum and rollup lookups go to Alchemy,
and *Verify facts* to Infura, under your own key, so those providers can link them to your
account. The contracts you open or a trace meets, and the method of a transaction you open, are
also looked up on Sourcify, which sees those contract addresses and selectors, not the wallets
you trace.
For sensitive work, run your own node (support planned) or use a VPN.

## License

Apache License 2.0. See [LICENSE](LICENSE). Third-party components and their licences are
listed in [app/src-tauri/THIRD_PARTY_NOTICES.md](app/src-tauri/THIRD_PARTY_NOTICES.md),
which is installed with the app.
