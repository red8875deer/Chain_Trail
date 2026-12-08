# 0016: Verifying a trace's facts from the app

**Status:** Accepted (2026-12-04); decision 6 (the Etherscan key) replaced by ADR-0023 (Alchemy reads, Infura verifies)

## Context
ADR-0015 checks every fact a trace read against independent sources (`crates/ct-verify`).
Today that runs from the command line on a recording. Investigators work in the app, and a
saved trace (ADR-0013) may be reopened months later, so the check has to be available there,
on the facts the trace actually used, and its result has to travel with the trace into its
exports (ADR-0014).

## Decision
1. **Every app trace keeps its evidence.** The service wraps the trace's source in the
   recorder (`Recorder`, `AccountRecorder`) and keeps the recording with the result, keyed
   by a trace id. Memory: a 100-transaction Bitcoin trace records a few hundred kB.
2. **Saved traces keep it too.** Saving to a case writes the recording beside the trace
   (`cases/<id>/traces/<n>.evidence.json`), and case export/import carries it (as the file's
   text, verbatim: a JSON value would round amounts above 64 bits), so a trace can be
   verified when it is reopened, and again later. Only the last 16 traces of an app run are
   held in memory; a trace saved after its evidence was dropped has none, and says so.
3. **"Verify facts" is a separate action**, not part of every trace: it doubles the requests
   and on Tron takes about a second per transaction. It runs with progress and Stop, like a
   trace, and reads only live sources (never the cache).
4. **The result is shown as it is**: proved / agreed / not verified / wrong, with every
   finding listed, and the gaps (kinds of fact not checked yet) always shown. A trace with
   any "wrong" fact is marked on screen and in every export: "Do not rely on this trace".
   "Not verified" never reads as a pass.
5. **Exports carry it**: the PDF report has a "Verification of the facts" section after the
   record (the verdict as on screen, the tallies, the gaps, every finding, when and against
   which sources), and says "Not verified" when it was not run; the JSON export includes it.
6. **Ethereum full history**: the user's own free Etherscan key (the owner chose this over an
   unvetted keyless archive node), entered on the Settings page. It is tried once before it
   is kept; a key Etherscan refuses is not saved. It is stored in `settings.json` in the app's
   data folder (owner-only on Linux and macOS, written so from the start, no backup copy), sent
   only to api.etherscan.io in the request URL (Etherscan reads it nowhere else), removed from
   every error message, never sent to the UI (only its last four characters) and never
   written to reports or logs. Etherscan is asked first, the public node second. Without a
   key, older Ethereum facts are "not verified" and the result points to Settings.

## Consequences
- Saved cases grow by their evidence (plain JSON, a few hundred kB for a typical trace).
- Verification results are reproducible: the evidence says exactly what the trace read.
