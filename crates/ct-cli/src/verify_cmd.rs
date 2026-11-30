//! `btc verify` and `btc trace --verify`: check every fact a trace read against the chain,
//! independently of the trace engine and the local cache (ADR-0015).

use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};

use anyhow::Result;
use ct_trace::testing::Recording;
use ct_verify::btc::{EsploraProofs, ProofSource};
use ct_verify::{Severity, Tally, Verification};

/// Findings listed in full; the rest are counted.
const SHOW_FINDINGS: usize = 40;

/// Check a recording against mempool.space and blockstream.info, read live (never the cache).
pub async fn verify(rec: &Recording, trace_tip: Option<u64>) -> Result<Verification> {
    let http = ct_providers::default_http_client()?;
    let a = EsploraProofs::mempool_space(http.clone());
    let b = EsploraProofs::blockstream(http);
    let sources: [&dyn ProofSource; 2] = [&a, &b];
    let show = std::io::stderr().is_terminal();
    let mut progress = |p: ct_verify::Progress| {
        if show {
            let mut e = std::io::stderr().lock();
            let _ = write!(e, "\r  verifying {}/{}   ", p.done, p.total);
            let _ = e.flush();
        }
    };
    let v = ct_verify::btc::verify_recording(
        rec,
        trace_tip,
        &sources,
        ct_service::now_secs(),
        &mut progress,
    )
    .await;
    if show {
        eprintln!();
    }
    Ok(v)
}

fn tally(out: &mut String, what: &str, t: &Tally) -> Result<()> {
    writeln!(
        out,
        "  {what:<13} {:>5} checked: {} proved, {} agreed by every source, {} wrong, {} not verified",
        t.checked, t.proved, t.agreed, t.mismatched, t.unverified
    )?;
    Ok(())
}

pub fn render(v: &Verification) -> Result<String> {
    let mut out = String::new();
    writeln!(
        out,
        "VERIFICATION: every fact the trace read, checked against the chain"
    )?;
    writeln!(
        out,
        "  sources       {} (read live, not from the cache){}",
        v.sources.join(", "),
        v.trace_tip
            .map(|t| format!("; trace tip block {t}"))
            .unwrap_or_default()
    )?;
    tally(&mut out, "transactions", &v.transactions)?;
    tally(&mut out, "spends", &v.spends)?;
    tally(&mut out, "address counts", &v.addresses)?;
    for f in v.findings.iter().take(SHOW_FINDINGS) {
        let tag = match f.severity {
            Severity::Mismatch => "WRONG     ",
            Severity::Unverified => "UNVERIFIED",
            Severity::Note => "note      ",
        };
        writeln!(out, "  {tag} {}: {}", f.subject, f.detail)?;
    }
    if v.findings.len() > SHOW_FINDINGS {
        writeln!(
            out,
            "  … and {} more (see --json)",
            v.findings.len() - SHOW_FINDINGS
        )?;
    }
    let verdict = if v.passed() {
        "PASSED: no fact the trace read is wrong, and every one was checked".to_string()
    } else {
        format!(
            "FAILED: {} wrong, {} not verified. Do not rely on this trace until they are explained.",
            v.count(Severity::Mismatch),
            v.count(Severity::Unverified)
        )
    };
    writeln!(out, "  {verdict}")?;
    Ok(out)
}
