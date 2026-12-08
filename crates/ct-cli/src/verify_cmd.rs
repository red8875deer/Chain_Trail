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

/// Check an Ethereum, rollup or Tron recording against the second sources for its chain, read
/// live (never the cache): Tron against the TronGrid node API and Tronscan; Arbitrum, OP
/// Mainnet and Base against Infura's node for the chain (a key needed); Ethereum against a
/// public node (recent history only), Infura (with a key) for traces read from Alchemy, and
/// Alchemy (with a key) for traces read before Ethereum came from it (each source is used
/// only for facts it did not itself give the trace).
pub async fn verify_account(
    chain: ct_core::Chain,
    rec: &ct_trace::account::testing::AccountRecording,
) -> Result<Verification> {
    use ct_verify::account::{FactSource, eth::EthRpc, tron};
    let http = keyed_http_client()?;
    let sources: Vec<Box<dyn FactSource>> = match chain {
        ct_core::Chain::Tron => vec![
            Box::new(tron::TronNode::trongrid(http.clone())),
            Box::new(tron::Tronscan::mainnet(http)),
        ],
        // Infura (CT_INFURA_KEY or the app's Settings) for traces read from Alchemy
        // (ADR-0023); Alchemy for those read before; the free public node (about a week of
        // receipts). No source checks a fact it gave the trace itself.
        ct_core::Chain::Ethereum => {
            let mut v: Vec<Box<dyn FactSource>> = Vec::new();
            match infura_key() {
                Some(key) => v.push(Box::new(
                    EthRpc::infura(key, http.clone()).with_names(std::sync::Arc::new(http.clone())),
                )),
                None => eprintln!(
                    "No Infura key (set CT_INFURA_KEY or add it in the app's Settings): only \
                     the free public node checks Ethereum facts read from Alchemy, about a \
                     week of them."
                ),
            }
            if let Some(key) = alchemy_key() {
                v.push(Box::new(EthRpc::alchemy(key, http.clone())));
            }
            v.push(Box::new(EthRpc::publicnode(http)));
            v
        }
        // Rollups: Infura's node for the chain, the only second source (ADR-0026).
        c @ (ct_core::Chain::Arbitrum | ct_core::Chain::Optimism | ct_core::Chain::Base) => {
            let Some(key) = infura_key() else {
                anyhow::bail!(
                    "{} recordings are checked against Infura: set CT_INFURA_KEY or add the key in the app's Settings",
                    c.display_name()
                )
            };
            let infura = EthRpc::infura_on(c, key, http.clone())
                .ok_or_else(|| anyhow::anyhow!("no Infura node for {}", c.display_name()))?;
            vec![Box::new(infura.with_names(std::sync::Arc::new(http)))]
        }
        ct_core::Chain::Bitcoin => {
            anyhow::bail!("Bitcoin recordings are checked with `btc verify`")
        }
    };
    let refs: Vec<&dyn FactSource> = sources.iter().map(|s| s.as_ref()).collect();
    let show = std::io::stderr().is_terminal();
    let mut progress = |p: ct_verify::Progress| {
        if show {
            let mut e = std::io::stderr().lock();
            let _ = write!(e, "\r  verifying {}/{}   ", p.done, p.total);
            let _ = e.flush();
        }
    };
    let v = ct_verify::account::verify_account_recording(
        rec,
        &refs,
        ct_service::now_secs(),
        &mut progress,
    )
    .await;
    // Bridge arrivals, on Infura's node for each chain they reached (ADR-0026).
    let mut v = v;
    if !rec.arrivals.is_empty() {
        let mut l2: Vec<Box<dyn FactSource>> = Vec::new();
        if let Some(key) = infura_key() {
            let mut chains: Vec<ct_core::Chain> = rec.arrivals.iter().map(|a| a.chain).collect();
            chains.sort();
            chains.dedup();
            for c in chains {
                if let Some(s) = EthRpc::infura_on(c, key.clone(), keyed_http_client()?) {
                    l2.push(Box::new(s));
                }
            }
        }
        let refs: Vec<&dyn FactSource> = l2.iter().map(|s| s.as_ref()).collect();
        ct_verify::account::verify_arrivals(rec, &refs, &mut v).await;
    }
    if show {
        eprintln!();
    }
    Ok(v)
}

/// The Infura key: `CT_INFURA_KEY`, else the one saved in the app's Settings.
pub(crate) fn infura_key() -> Option<String> {
    std::env::var("CT_INFURA_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .or_else(|| {
            let path = ct_store::app_data_dir()?.join("settings.json");
            ct_service::settings::SettingsStore::new(Some(path))
                .load()
                .infura_key
        })
}

/// A client for the public sources that sends the optional Tron keys (ADR-0020):
/// `CT_TRONGRID_KEY` and `CT_TRONSCAN_KEY`, else those saved in the app's Settings.
pub(crate) fn keyed_http_client() -> Result<ct_providers::HttpClient> {
    let saved = || {
        ct_store::app_data_dir()
            .map(|d| ct_service::settings::SettingsStore::new(Some(d.join("settings.json"))).load())
            .unwrap_or_default()
    };
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    };
    let keys = ct_providers::HostKeys::default();
    ct_providers::set_tron_keys(
        &keys,
        env("CT_TRONGRID_KEY").or_else(|| saved().trongrid_key),
        env("CT_TRONSCAN_KEY").or_else(|| saved().tronscan_key),
    );
    Ok(ct_providers::http_client_with_keys(keys)?)
}

/// The Alchemy key: `CT_ALCHEMY_KEY`, else the one saved in the app's Settings.
pub(crate) fn alchemy_key() -> Option<String> {
    std::env::var("CT_ALCHEMY_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .or_else(|| {
            let path = ct_store::app_data_dir()?.join("settings.json");
            ct_service::settings::SettingsStore::new(Some(path))
                .load()
                .alchemy_key
        })
}

fn tally(out: &mut String, what: &str, t: &Tally) -> Result<()> {
    if t.checked == 0 {
        return Ok(());
    }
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
    tally(&mut out, "addresses", &v.addresses)?;
    tally(&mut out, "histories", &v.histories)?;
    for g in &v.gaps {
        writeln!(out, "  NOT CHECKED {g}")?;
    }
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
    } else if v.count(Severity::Mismatch) == 0 && v.count(Severity::Unverified) == 0 {
        format!(
            "NO WRONG FACT FOUND in what was checked, but {} kind(s) of fact are not checked yet (above)",
            v.gaps.len()
        )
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
