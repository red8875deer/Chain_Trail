# 0022: Living with Etherscan's API terms

**Status:** Moot once ADR-0023 is accepted (Etherscan removed, 2026-12-08). Accepted in part (2026-12-07): decisions 1, 2, 4 and 5 taken by the owner; 3 (cache
and case-file retention) still open.

## Context
Ethereum is read from Etherscan only, with each user's own key (ADR-0018). The owner supplied
Etherscan's API terms on 2026-12-07 (summary in DATA_SOURCES.md). They require attribution on
every plan, limit the free plan to *Personal & Research use* (no use by or for a business or
organisation, compliance and reporting included), forbid copying, redistributing, mirroring or
archiving API data, and need a separate licence for caching or retaining it "beyond the
retention period otherwise permitted" (the terms name no period). ChainTrail is free, Apache-2.0,
public, and keeps a local cache, case files and test fixtures of real answers.

## Decision
1. **Attribution (done):** "Powered by Etherscan.io APIs" with a link to https://etherscan.io
   wherever Ethereum data read from Etherscan is shown: transaction, address and trace screens,
   the PDF record, JSON and CSV provenance, the PNG header.
2. **Who may use the free key (done):** Settings and the README say plainly that a free
   Etherscan key covers personal, non-commercial and independent research use only, and that use
   by or for an organisation (an exchange, a firm, an agency, compliance work) needs a paid
   Etherscan plan under Etherscan's terms, the user's responsibility. ChainTrail itself sells
   nothing and passes no data to anyone.
3. **Cache and case files (open):** the cache keeps final Ethereum data forever; case files keep
   traces and their evidence. Options: (a) keep as is, reading the cache as the app's own
   working copy on the user's computer, not a dataset; (b) give Etherscan data in the cache an
   expiry (for example 30 days) and keep only what a saved case needs; (c) ask Etherscan
   (info@etherscan.io) what retention an investigator's local cache and case files may keep.
   Proposed: (c), with (b) as the fallback. Done so far (2026-12-07, owner's choice of a
   session-only cache): Ethereum data read from Etherscan is cached in memory for the app
   session only, never on disk, and cache migration 5 drops what earlier versions kept. Case
   files and exports are still open: saving and exporting only after "Verify facts"
   confirmed every fact against Alchemy, or reading Ethereum from Alchemy instead of
   Etherscan (under evaluation).
4. **Test fixtures in this public repository (decided: replace):** about 100 raw Etherscan answers
   (`crates/ct-providers/tests/fixtures/etherscan`, `crates/ct-verify/tests/fixtures/es_*`) and
   UI fixtures derived from Ethereum traces. Publishing them may count as redistribution.
   Options: (a) ask Etherscan for permission; (b) replace them with the same answers taken from
   the node (Alchemy or a public node, whose terms allow it), keeping only Etherscan's list
   formats as small hand-made samples; (c) keep the Etherscan fixtures out of the public tree.
   Owner's decision: (b), with Alchemy as the node. Alchemy's terms (legal.alchemy.com, version 3.0,
   read 2026-12-07) restrict use of the *Services* (own internal purposes, no resale, framing or
   mirroring of the service, no scraping, no circumventing limits, no competing service) and say
   nothing against keeping or publishing the chain data returned, which any Ethereum node gives
   alike. Etherscan's list formats (`txlist`, `tokentx`, `txlistinternal`, `getLogs`, balances)
   are kept as samples built from node data, never Etherscan's own answers. The old fixtures stay
   in public git history unless the owner decides to rewrite it (a force push).
5. **Non-competition (decided):** ChainTrail is a tracing tool, not a block explorer; its transaction and
   address pages serve the trace. Owner's decision: a trace-only tool; no general explorer
   features (no block pages, chain statistics, token lists, gas trackers, address search beyond
   what a trace starts from).

## Consequences
- Every Ethereum display and export carries the attribution.
- A free key's limits are the user's to respect; the app says what they are.
- Until 3 is decided and 4 is done, the Ethereum features stay as they are; no release before
  (ADR-0015's release gate).
