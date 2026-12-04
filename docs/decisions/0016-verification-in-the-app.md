# 0016: Verifying a trace's facts from the app

**Status:** Proposed (2026-12-01): to implement after ADR-0015's command-line checks

## Context
ADR-0015 checks every fact a trace read against independent sources (`crates/ct-verify`).
Today that runs from the command line on a recording. Investigators work in the app, and a
saved trace (ADR-0013) may be reopened months later, so the check has to be available there,
on the facts the trace actually used, and its result has to travel with the trace into its
exports (ADR-0014).

## Decision (proposed)
1. **Every app trace keeps its evidence.** The service wraps the trace's source in the
   recorder (`Recorder`, `AccountRecorder`) and keeps the recording with the result, keyed
   by a trace id. Memory: a 100-transaction Bitcoin trace records a few hundred kB.
2. **Saved traces keep it too.** Saving to a case writes the recording beside the trace
   (`cases/<id>/traces/<n>.evidence.json`, compressed), and case export/import carries it,
   so a trace can be verified when it is reopened, and again later.
3. **"Verify facts" is a separate action**, not part of every trace: it doubles the requests
   and on Tron takes about a second per transaction. It runs with progress and Stop, like a
   trace, and reads only live sources (never the cache).
4. **The result is shown as it is**: proved / agreed / not verified / wrong, with every
   finding listed, and the gaps (kinds of fact not checked yet) always shown. A trace with
   any "wrong" fact is marked on screen and in every export: "Do not rely on this trace".
   "Not verified" never reads as a pass.
5. **Exports carry it**: the PDF record gains a "Verification" section (when, against which
   sources, the tallies, every finding); JSON includes it; CSV rows gain a verification column
   for the lead's path.
6. **Ethereum full history** needs a second source the free public node cannot give (it
   keeps receipts for about a week): the user's own free Etherscan key, entered in the app's
   settings and stored on this computer only (sent as Etherscan requires, in the request URL,
   to api.etherscan.io only). Without a key, older Ethereum facts are shown as not verified.

## Open question for the owner
- Etherscan key handling (point 6), or a keyless third-party archive node instead (none
  vetted yet: rpcfree.com claims full history, unverified; the free publicnode endpoint does
  not keep it).

## Consequences
- Saved cases grow by their evidence (compressed, typically well under 1 MB a trace).
- Verification results are reproducible: the evidence says exactly what the trace read.
