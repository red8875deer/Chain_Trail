# 0034: Release pipeline: the gate enforced by the workflow, Intel Macs, checksums and provenance

**Status:** Accepted (2026-12-12). Proposed 2026-12-10, to be accepted once a release had gone through it
end to end: 0.4.0 did (the gate on commit 3fd0170, Actions run 48903156429; then `release.yml`, run
48965821456, built the draft with every installer, `SHA256SUMS` and provenance). One defect was found on
the way and fixed (Consequences, last point).

## Context
ADR-0015 point 4 says a release is made only when, on the commit to be released, the tests
pass on Windows, macOS and Linux, every golden case passes offline and live, the verifier finds
no wrong fact over the verification corpus, and the error rates in TRACING.md are current.
Nothing enforced it: `release.yml` built and drafted installers for any commit it was started
on, and the live checks ran only on someone's own computer, with nothing kept of what they
showed.

Two parts of the gate do not exist yet: the large set of short real traces checked against a
reference implementation, and measured error rates for the heuristics and label data (ROADMAP,
Accuracy control).

The installers also lacked an Intel macOS build (`macos-latest` runners are Apple Silicon), and a
person downloading an installer had no way to check that it is the file this repository built.
Code signing costs money on macOS (Apple's developer programme) and usually on Windows, which
ADR-0001 rules out unless a free route exists.

## Decision
1. **The live gate runs in GitHub Actions** (`accuracy-gate.yml`, started by hand from the Actions
   tab): `cargo test -p ct-verify -- --ignored`, which checks every golden recording, Bitcoin and
   Ethereum/Tron, against the chain and second sources. Ethereum needs the owner's free Alchemy and
   Infura keys, kept as repository secrets (`CT_ALCHEMY_KEY`, `CT_INFURA_KEY`; the optional Tron
   keys as `CT_TRONGRID_KEY`, `CT_TRONSCAN_KEY`). They are never in the repository; GitHub hides
   them in logs and gives them to no fork's pull request. The run keeps each case's tallies,
   notes and stated gaps on its summary page and its log for 90 days.
2. **`release.yml` refuses to build** unless CI (`ci.yml`) and the accuracy gate both passed on
   the exact commit being released (looked up by commit hash in GitHub's own run records).
3. **No release until the whole of ADR-0015 point 4 exists** (the owner's decision,
   2026-12-10, over stating the missing parts as gaps): `release.yml` refuses to build while the
   large set of short real traces or the measured error rates are missing. It looks for them
   where they are to live: the short-trace check as `crates/ct-verify/tests/short_traces_live.rs`
   (an ignored live test, so the accuracy gate runs it), the rates under `## Measured error rates`
   in TRACING.md. Whoever builds either may put it elsewhere, and then changes the check with it.
4. **Each release says what was checked**: links to the CI run and the accuracy-gate run on its
   commit, written into the release notes by the workflow. Releases stay marked pre-release.
5. **Intel Macs**: a separate Intel installer, built on the Apple Silicon runner for
   `x86_64-apple-darwin` (Tauri's own pattern; GitHub's Intel runners are being retired). Test
   builds make it too and check that the binary is Intel code (`lipo -archs`).
6. **Checking a download**: the release carries `SHA256SUMS`, computed from the files on the
   release itself, and each installer gets GitHub build provenance (`actions/attest-build-provenance`,
   free for public repositories), so `gh attestation verify <file> --repo <owner>/<repo>` shows it
   was built by this workflow from the named commit. This is not code signing: the operating
   systems still warn.
7. **Code signing stays open.** macOS signing and notarisation need Apple's paid programme
   (ADR-0001 rules it out unless the owner decides otherwise). For Windows, SignPath Foundation
   signs open-source projects for free after an application by the owner; to be decided.

## Consequences
- A release needs the gate first (about an hour when written; 3 h 23 min on 2026-12-11 with the
  short-trace set, ADR-0035; about six hours expected since mempool.space is asked half as often,
  ADR-0035 A.9), and the keys as secrets once. If a provider
  refuses GitHub's runners (rate limits for cloud addresses), the gate fails visibly; the fallback
  would be a gate record made on the owner's computer, which this record does not set up.
- A commit made after the gate (even one changing only documentation) needs the gate again.
- The gate costs the providers' free quota each run; it is not run on every push.
- Until the short-trace set and the error-rate measurements were built (2026-12-10, ADR-0035), no
  release could be made; test builds (ADR-0015 point 5) remain the way to try the app between
  releases. The pipeline after the gate (builds, checksums, provenance, notes) was first tried on
  a real release with 0.4.0 (2026-12-12). It built and checked everything, but its last update,
  which writes the notes, did not send the draft's tag again, and GitHub renamed the tag
  "untagged-…", as it had for an earlier update (commit 3b2b402): publishing would have made that
  the tag. The update now sends the tag and the commit and checks what GitHub kept, as the draft
  job does, and the draft job also finds a draft of its version that lost its tag. The 0.4.0
  draft was built before that fix, so the owner sets its tag (`v0.4.0`, at commit 3fd0170) when
  publishing it. The macOS app archives (`.app.tar.gz`) are in `SHA256SUMS` but have no
  provenance: it is made for the installers only.
