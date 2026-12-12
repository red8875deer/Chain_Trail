# 0015: Accuracy standard: facts verified independently, inferences measured, releases gated

**Status:** Accepted (2026-11-30). Decision 1's Ethereum sources changed by ADR-0023 (Infura with the
user's free key, else a public node for recent facts; Etherscan removed) and ADR-0026 (Arbitrum One, OP
Mainnet and Base against Infura's node for each, no fallback)

## Context
ChainTrail's output goes into records requests, case files and court filings. The owner's
requirement is that accuracy control "can not be wrong under any circumstances". The app
makes two kinds of statements (ADR-0005), and they can meet that bar in different ways:

- **On-chain facts** (a transaction exists in a block, its inputs and outputs, amounts,
  addresses, block time; an output was spent by a given transaction, or was unspent at a
  stated tip) are public and deterministic. They can be exact, and for Bitcoin they can be
  proved rather than trusted: a txid is the hash of the transaction, a Merkle proof ties it
  to a block header, and the header's hash must meet its own proof-of-work target.
- **Who owns an address is not on the chain.** Labels are statements by a source (an
  exchange's own wallet list, a court filing, OFAC); "likely service" and change detection
  are inferences. Commercial tools get much of their attribution from private sources
  (subpoenas, test deposits) that are not available here, and label sites that forbid
  scraping stay out (ADR-0008). Their accuracy is a measured rate, not a certainty.

Until now every fact came from one data source at a time, and was checked only by the
same code that used it. Public APIs are sometimes wrong (DATA_SOURCES.md lists real cases:
transactions with impossible fees, unfetched internal transactions, spend lists that do not
match the transaction).

## Decision
1. **Facts are exact or flagged.** Every fact a trace relies on is re-read from a second,
   independent source and checked:
   - Bitcoin: the raw transaction from the other Esplora host; its double SHA-256 (witness
     removed) must equal the txid, its parsed inputs and outputs must equal what the trace
     used, its Merkle proof must lead to the merkle root of a block header whose hash meets
     the header's target, and both hosts must name that block at that height. Spend status is
     confirmed by both hosts (a spend by verifying the spending transaction the same way).
   - Ethereum and Tron: a second provider (a public JSON-RPC node, and the user's own
     Etherscan key if they add one; Tronscan beside TronGrid) must agree on each transfer.
   - A disagreement or a fact that cannot be checked is reported as such ("unverified", with
     both answers), never resolved by picking one.
2. **Inferences stay inferences** (ADR-0005), and each heuristic's error rate is measured on
   labelled data and published next to its confidence levels (TRACING.md). An inference
   whose rate is not yet measured says so.
3. **Labels** come only from sources allowed by ADR-0008, each label exactly as its source
   states it. Unknown stays unknown; no label is inferred from a name or a guess.
4. **Release gate.** A release is made only when, on the commit to be released:
   - all automated tests pass (CI on Windows, macOS, Linux);
   - every golden case passes, offline and against live data;
   - the verifier finds **zero** fact mismatches over the verification corpus (golden cases,
     the scenario set, and the large set of short traces);
   - the error rates in TRACING.md are current for the heuristics and label data shipped.
5. **Test builds are not releases.** Every push to `main` (and any branch on demand) builds
   installers as workflow downloads (`test-build.yml`). Their version is
   `<version>+test.<commit>`, which traces and reports record, so nothing made with a test
   build can be mistaken for a release.

## Consequences
- Verification doubles the requests for the facts it checks, so it runs on demand (CLI,
  app) and in the accuracy runs, not silently on every trace.
- The fact checker is separate code from the trace engine, so one bug cannot both make and
  pass a wrong fact.
- Releases are fewer and each states what was checked.
- Label coverage stays below commercial tools; what is shown is sourced, and the app says
  plainly that an unlabelled address is unknown, not innocent.
