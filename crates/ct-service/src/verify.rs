//! "Verify facts" (ADR-0015/0016) and the settings it uses: every fact a trace read, checked
//! live against independent sources, never through the cache.

use std::sync::atomic::AtomicBool;

use ct_core::Chain;
use ct_providers::ProviderError;
use ct_trace::Progress;
use ct_verify::account::eth::{EthRpc, is_alchemy_key, is_infura_key};
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::account::{FactSource, verify_account_recording_stoppable};
use ct_verify::btc::{EsploraProofs, ProofSource, verify_recording_stoppable};

use crate::error::{ErrorKind, Result, ServiceError};
use crate::evidence::Evidence;
use crate::views::{
    SetAlchemyKeyRequest, SetInfuraKeyRequest, SetTronKeyRequest, SettingsView, VerificationView,
    VerifyRequest,
};
use crate::{AppService, now_secs};

/// Shown with Ethereum results when no Infura key is set: why older facts are not verified.
pub const NO_INFURA_KEY: &str = "Ethereum facts are checked against Infura, which needs your free Infura key (add it in Settings): without it only the free public node checks them, which keeps receipts for about a week and sees no internal transfers or whole histories";

impl AppService {
    /// Check every fact a trace read against independent sources. Progress counts facts
    /// checked (`txs_examined`) and left (`pending`); `stop` ends it early (what was not
    /// checked is then a gap, so it does not pass).
    pub async fn verify_trace(
        &self,
        req: VerifyRequest,
        progress: &mut (dyn FnMut(Progress) + Send),
        stop: &AtomicBool,
    ) -> Result<VerificationView> {
        let evidence = match (&req.case, &req.trace, &req.evidence) {
            (Some(case), Some(trace), _) => {
                let bytes = self.case_store()?.read_evidence(case, trace)?.ok_or_else(|| {
                    ServiceError::new(
                        ErrorKind::NotFound,
                        "This saved trace has no record of the facts it read (it was saved before ChainTrail kept them, or after the app was restarted). Run it again to verify it.",
                    )
                })?;
                std::sync::Arc::new(Evidence::from_file(&bytes).map_err(|e| {
                    ServiceError::invalid(format!("The record of this trace's facts is damaged: {e}"))
                })?)
            }
            (_, _, Some(id)) => self.evidence.get(id).ok_or_else(|| {
                ServiceError::new(
                    ErrorKind::NotFound,
                    "The facts this trace read are no longer held (the app keeps those of its last 16 traces until it closes; a trace saved in a case keeps them). Run it again to verify it.",
                )
            })?,
            _ => return Err(ServiceError::invalid("say which trace to verify")),
        };
        let http = self.http()?;
        let mut on_progress = |p: ct_verify::Progress| {
            progress(Progress {
                txs_examined: p.done as u32,
                pending: p.total.saturating_sub(p.done),
                leads: 0,
            })
        };
        let verified_at = now_secs();
        let v = match evidence.as_ref() {
            Evidence::Bitcoin { recording } => {
                let a = EsploraProofs::mempool_space(http.clone());
                let b = EsploraProofs::blockstream(http);
                let sources: [&dyn ProofSource; 2] = [&a, &b];
                verify_recording_stoppable(
                    recording,
                    recording.tip_height,
                    &sources,
                    verified_at,
                    &mut on_progress,
                    stop,
                )
                .await
            }
            Evidence::Account { recording } => {
                let chain = recording.chain.unwrap_or(Chain::Ethereum);
                let settings = self.settings.load();
                let mut sources: Vec<Box<dyn FactSource>> = Vec::new();
                match chain {
                    Chain::Tron => {
                        sources.push(Box::new(TronNode::trongrid(http.clone())));
                        sources.push(Box::new(Tronscan::mainnet(http)));
                    }
                    Chain::Ethereum => {
                        // Infura checks traces read from Alchemy (ADR-0023); Alchemy checks
                        // those read before (never facts a source gave itself, `check.rs`).
                        if let Some(k) = &settings.infura_key {
                            sources.push(Box::new(
                                EthRpc::infura(k.clone(), http.clone())
                                    .with_names(std::sync::Arc::new(http.clone())),
                            ));
                        }
                        if let Some(k) = &settings.alchemy_key {
                            sources.push(Box::new(EthRpc::alchemy(k.clone(), http.clone())));
                        }
                        sources.push(Box::new(EthRpc::publicnode(http)));
                    }
                    // Rollups: Infura's node for the chain, the only second source (ADR-0026).
                    Chain::Arbitrum | Chain::Optimism | Chain::Base => {
                        let Some(k) = &settings.infura_key else {
                            return Err(ServiceError::invalid(format!(
                                "Verify facts checks {} traces against Infura, which needs your free Infura key: add it in Settings",
                                chain.display_name()
                            )));
                        };
                        let infura =
                            EthRpc::infura_on(chain, k.clone(), http.clone()).ok_or_else(|| {
                                ServiceError::internal("no Infura node for the chain")
                            })?;
                        sources.push(Box::new(infura.with_names(std::sync::Arc::new(http))));
                    }
                    Chain::Bitcoin => {
                        return Err(ServiceError::internal(
                            "a Bitcoin trace kept as an account trace",
                        ));
                    }
                }
                let refs: Vec<&dyn FactSource> = sources.iter().map(|s| s.as_ref()).collect();
                let mut v = verify_account_recording_stoppable(
                    recording,
                    &refs,
                    verified_at,
                    &mut on_progress,
                    stop,
                )
                .await;
                if chain == Chain::Ethereum && settings.infura_key.is_none() {
                    v.gaps.push(NO_INFURA_KEY.into());
                }
                // Bridge arrivals, on Infura's node for each chain they reached (ADR-0026).
                if !recording.arrivals.is_empty() {
                    let mut l2: Vec<Box<dyn FactSource>> = Vec::new();
                    if let Some(k) = &settings.infura_key {
                        let mut chains: Vec<Chain> =
                            recording.arrivals.iter().map(|a| a.chain).collect();
                        chains.sort();
                        chains.dedup();
                        for c in chains {
                            if let Some(s) = EthRpc::infura_on(c, k.clone(), self.http()?) {
                                l2.push(Box::new(s));
                            }
                        }
                    }
                    let refs: Vec<&dyn FactSource> = l2.iter().map(|s| s.as_ref()).collect();
                    ct_verify::account::verify_arrivals(recording, &refs, &mut v).await;
                }
                v
            }
        };
        // A saved trace's verification goes into its case's activity log (ADR-0036).
        if let (Some(case), Some(trace)) = (&req.case, &req.trace) {
            let wrong = v.count(ct_verify::Severity::Mismatch);
            let unverified = v.count(ct_verify::Severity::Unverified);
            let text = if wrong > 0 {
                format!("Facts of saved trace {trace} checked: {wrong} wrong (do not rely on it)")
            } else if v.passed() {
                format!("Facts of saved trace {trace} checked: all verified, none wrong")
            } else {
                format!(
                    "Facts of saved trace {trace} checked: none wrong, but not everything could be checked ({unverified} not verified, {} kinds of fact not checked yet)",
                    v.gaps.len()
                )
            };
            self.case_store()?.log_locked(
                case,
                crate::cases::ActivityEntry::new(
                    crate::cases::ActivityKind::FactsVerified,
                    format!("trace:{trace}"),
                    text,
                )
                .with_data(serde_json::json!({
                    "passed": v.passed(),
                    "wrong": wrong,
                    "unverified": unverified,
                    "gaps": v.gaps.len(),
                    "verified_at": v.verified_at,
                })),
            );
        }
        Ok(v)
    }

    /// Ethereum read from Alchemy with this key from now on (`None`: no key, so none).
    fn set_alchemy_key(&self, key: Option<String>) {
        *self.alchemy_key.write().unwrap_or_else(|e| e.into_inner()) = key;
    }

    /// The settings, without the key itself.
    pub fn settings_get(&self) -> SettingsView {
        let s = self.settings.load();
        SettingsView {
            alchemy_key_set: s.alchemy_key.is_some(),
            alchemy_key_end: s.alchemy_key.as_deref().map(key_end),
            alchemy_check: None,
            infura_key_set: s.infura_key.is_some(),
            infura_key_end: s.infura_key.as_deref().map(key_end),
            infura_check: None,
            trongrid_key_set: s.trongrid_key.is_some(),
            trongrid_key_end: s.trongrid_key.as_deref().map(key_end),
            trongrid_check: None,
            tronscan_key_set: s.tronscan_key.is_some(),
            tronscan_key_end: s.tronscan_key.as_deref().map(key_end),
            tronscan_check: None,
        }
    }

    /// Save the TronGrid key (optional, ADR-0020) after TronGrid accepts it; an empty key
    /// removes it. Traces and Verify facts send it from then on.
    pub async fn settings_set_trongrid_key(&self, req: SetTronKeyRequest) -> Result<SettingsView> {
        self.set_tron_key(TronKey::TronGrid, req.key.trim()).await
    }

    /// Save the Tronscan key (optional, ADR-0020) likewise.
    pub async fn settings_set_tronscan_key(&self, req: SetTronKeyRequest) -> Result<SettingsView> {
        self.set_tron_key(TronKey::Tronscan, req.key.trim()).await
    }

    async fn set_tron_key(&self, which: TronKey, key: &str) -> Result<SettingsView> {
        let mut s = self.settings.load();
        let (name, host, try_url) = match which {
            TronKey::TronGrid => (
                "TronGrid",
                ct_providers::TRONGRID_HOST,
                "https://api.trongrid.io/wallet/getnowblock",
            ),
            TronKey::Tronscan => (
                "Tronscan",
                ct_providers::TRONSCAN_HOST,
                "https://apilist.tronscanapi.com/api/block?limit=1",
            ),
        };
        let check = if key.is_empty() {
            None
        } else {
            if !ct_providers::is_tron_key(key) {
                return Err(ServiceError::invalid(format!(
                    "That does not look like a {name} API key (20 to 64 letters, digits, - or _; usually like 1a2b3c4d-…). Copy it from your {name} account's API keys page."
                )));
            }
            // Tried with a client of its own, so a refused key is never sent by the app's.
            let keys = ct_providers::HostKeys::default();
            keys.set(host, ct_providers::TRON_KEY_HEADER, Some(key.to_string()));
            let http = ct_providers::http_client_with_keys(keys)?;
            Some(match http.get_text(name, try_url).await {
                Ok(_) => format!("{name} accepted the key."),
                Err(ProviderError::Rejected { status, body, .. }) => {
                    return Err(ServiceError::invalid(format!(
                        "{name} refused this key (HTTP {status}: {body}). Nothing was saved."
                    )));
                }
                Err(e) => format!("Saved, but the key could not be tried now: {e}"),
            })
        };
        let value = (!key.is_empty()).then(|| key.to_string());
        match which {
            TronKey::TronGrid => s.trongrid_key = value,
            TronKey::Tronscan => s.tronscan_key = value,
        }
        self.settings.save(&s)?;
        ct_providers::set_tron_keys(
            &self.host_keys,
            s.trongrid_key.clone(),
            s.tronscan_key.clone(),
        );
        let mut v = self.settings_get();
        match which {
            TronKey::TronGrid => v.trongrid_check = check,
            TronKey::Tronscan => v.tronscan_check = check,
        }
        Ok(v)
    }

    /// Save the Alchemy key after Alchemy accepts it (an empty key removes it): a refused key
    /// is not saved; one that cannot be tried now (no network) is saved and the result says so.
    pub async fn settings_set_alchemy_key(
        &self,
        req: SetAlchemyKeyRequest,
    ) -> Result<SettingsView> {
        let key = key_from_paste(&req.key, "alchemy.com", "/v2/");
        let mut s = self.settings.load();
        if key.is_empty() {
            s.alchemy_key = None;
            self.settings.save(&s)?;
            self.set_alchemy_key(None);
            return Ok(self.settings_get());
        }
        if !is_alchemy_key(key) {
            return Err(ServiceError::invalid(
                "That does not look like an Alchemy API key (20 to 64 letters, digits, - or _). Copy it from dashboard.alchemy.com → your app → API Key.",
            ));
        }
        let http = ct_providers::default_http_client()?;
        let check = match EthRpc::alchemy(key.to_string(), http).check().await {
            Ok(block) => format!("Alchemy accepted the key (latest block {block})."),
            Err(ProviderError::Rejected { status, body, .. }) => {
                return Err(ServiceError::invalid(format!(
                    "Alchemy refused this key (HTTP {status}: {body}). Nothing was saved."
                )));
            }
            Err(e) => format!("Saved, but the key could not be tried now: {e}"),
        };
        s.alchemy_key = Some(key.to_string());
        self.settings.save(&s)?;
        self.set_alchemy_key(Some(key.to_string()));
        let mut v = self.settings_get();
        v.alchemy_check = Some(check);
        Ok(v)
    }

    /// Save the Infura key after Infura accepts it (an empty key removes it), as with
    /// Alchemy's.
    pub async fn settings_set_infura_key(&self, req: SetInfuraKeyRequest) -> Result<SettingsView> {
        let key = key_from_paste(&req.key, "infura.io", "/v3/");
        let mut s = self.settings.load();
        if key.is_empty() {
            s.infura_key = None;
            self.settings.save(&s)?;
            return Ok(self.settings_get());
        }
        if !is_infura_key(key) {
            return Err(ServiceError::invalid(
                "That does not look like an Infura API key (32 letters a-f and digits). Copy it from app.infura.io → your API key.",
            ));
        }
        let http = ct_providers::default_http_client()?;
        let check = match EthRpc::infura(key.to_string(), http).check().await {
            Ok(block) => format!("Infura accepted the key (latest block {block})."),
            Err(ProviderError::Rejected { status, body, .. }) => {
                return Err(ServiceError::invalid(format!(
                    "Infura refused this key (HTTP {status}: {body}). Nothing was saved."
                )));
            }
            Err(e) => format!("Saved, but the key could not be tried now: {e}"),
        };
        s.infura_key = Some(key.to_string());
        self.settings.save(&s)?;
        let mut v = self.settings_get();
        v.infura_check = Some(check);
        Ok(v)
    }
}

#[derive(Clone, Copy)]
enum TronKey {
    TronGrid,
    Tronscan,
}

/// The key in what was pasted (ADR-0040): the key itself, or the whole endpoint address the
/// provider's dashboard shows beside it (`https://eth-mainnet.g.alchemy.com/v2/<key>`,
/// `wss://mainnet.infura.io/ws/v3/<key>`), of which only the key is kept. Only an address on
/// the provider's own `domain` with the key after `marker` is taken apart; anything else is
/// kept as typed, so the key check refuses it with its own message.
fn key_from_paste<'a>(pasted: &'a str, domain: &str, marker: &str) -> &'a str {
    let t = pasted.trim();
    let Some((scheme, rest)) = t.split_once("://") else {
        return t;
    };
    if !["https", "http", "wss", "ws"].contains(&scheme.to_ascii_lowercase().as_str()) {
        return t;
    }
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    if host != domain && !host.ends_with(&format!(".{domain}")) {
        return t;
    }
    // `path` has no leading slash: look for the marker without its first one.
    let marker = &marker[1..];
    let after = if let Some(p) = path.strip_prefix(marker) {
        p
    } else if let Some(at) = path.find(&format!("/{marker}")) {
        &path[at + 1 + marker.len()..]
    } else {
        return t;
    };
    let key = after.split(['/', '?', '#']).next().unwrap_or("");
    if key.is_empty() { t } else { key }
}

/// The last four characters of a key, as a reminder of which one is saved.
fn key_end(k: &str) -> String {
    k.chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ServiceConfig;
    use crate::cases::{CaseAddTraceRequest, CaseCreateRequest, CaseIdRequest, TraceKind};
    use crate::views::TraceRequest;
    use ct_trace::testing::{MemoryBitcoin, addr, tx, txid};

    fn service(dir: &std::path::Path) -> AppService {
        let t1 = tx(
            &txid(1),
            100,
            &[(&txid(900), 0, &addr(1), 100_010_000)],
            &[(&addr(2), 100_000_000)],
        );
        AppService::with_provider(
            Box::new(MemoryBitcoin::new([t1])),
            ServiceConfig {
                cases: Some(dir.join("cases")),
                settings: Some(dir.join("settings.json")),
                no_cache: true,
                ..Default::default()
            },
            None,
        )
        .unwrap()
    }

    #[test]
    fn a_pasted_endpoint_gives_its_key() {
        let k = "aB3dE5gH7jK9mN1pQ3sT5vX7zA9cE1gH";
        let a = |p: &str| key_from_paste(p, "alchemy.com", "/v2/").to_string();
        assert_eq!(a(k), k);
        assert_eq!(a(&format!("  {k}\n")), k);
        assert_eq!(a(&format!("https://eth-mainnet.g.alchemy.com/v2/{k}")), k);
        assert_eq!(a(&format!("wss://base-mainnet.g.alchemy.com/v2/{k}/")), k);
        assert_eq!(
            a(&format!("HTTPS://ETH-MAINNET.G.ALCHEMY.COM/v2/{k}?x=1")),
            k
        );
        // Not the provider's own host, or no key after the marker: kept as typed.
        let other = format!("https://alchemy.com.example.org/v2/{k}");
        assert_eq!(a(&other), other);
        assert_eq!(
            a("https://eth-mainnet.g.alchemy.com/v2/"),
            "https://eth-mainnet.g.alchemy.com/v2/"
        );
        let i = "0123456789abcdef0123456789abcdef";
        let f = |p: &str| key_from_paste(p, "infura.io", "/v3/").to_string();
        assert_eq!(f(&format!("https://mainnet.infura.io/v3/{i}")), i);
        assert_eq!(f(&format!("wss://mainnet.infura.io/ws/v3/{i}")), i);
        assert_eq!(f(&format!("https://arbitrum-mainnet.infura.io/v3/{i}")), i);
        assert_eq!(f(i), i);
    }

    async fn trace(s: &AppService) -> crate::views::TraceView {
        s.btc_trace(
            TraceRequest {
                txid: txid(1),
                vout: Some(0),
                to: None,
                direction: ct_trace::Direction::Forward,
                max_hops: None,
                max_txs: None,
                min_sats: Some(1),
                check_addresses: Some(false),
                share_sats: None,
                mixed_in: None,
                continued_from: None,
                as_of_height: None,
            },
            &mut |_| {},
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_trace_keeps_what_it_read_and_a_case_keeps_it_too() {
        let dir = tempfile::tempdir().unwrap();
        let s = service(dir.path());
        let t = trace(&s).await;
        let id = t
            .data
            .as_ref()
            .unwrap()
            .evidence
            .clone()
            .expect("evidence id");
        let Evidence::Bitcoin { recording } = s.evidence.get(&id).unwrap().as_ref().clone() else {
            panic!("a Bitcoin trace keeps Bitcoin evidence");
        };
        assert!(recording.txs.contains_key(&txid(1)));
        assert_eq!(recording.tip_height, Some(100));

        // Saved into a case: the evidence is written beside it, exported and imported.
        let case = s
            .case_create(CaseCreateRequest {
                title: "Case".into(),
                notes: None,
            })
            .unwrap();
        let case = s
            .case_add_trace(CaseAddTraceRequest {
                id: case.id.clone(),
                kind: TraceKind::Bitcoin,
                request: serde_json::json!({"txid": txid(1), "vout": 0, "direction": "forward"}),
                view: serde_json::to_value(&t).unwrap(),
                view_state: None,
                title: None,
                note: None,
            })
            .unwrap();
        let trace_id = case.traces[0].id.clone();
        let saved = s
            .case_store()
            .unwrap()
            .read_evidence(&case.id, &trace_id)
            .unwrap()
            .unwrap();
        assert!(matches!(
            Evidence::from_file(&saved),
            Ok(Evidence::Bitcoin { .. })
        ));
        let export = s
            .case_export(CaseIdRequest {
                id: case.id.clone(),
            })
            .unwrap();
        assert!(export.evidence.contains_key(&trace_id));
        let copy = s
            .case_import(crate::cases::CaseImportRequest {
                bundle: serde_json::to_value(&export).unwrap(),
            })
            .unwrap();
        assert!(
            s.case_store()
                .unwrap()
                .read_evidence(&copy.id, &copy.traces[0].id)
                .unwrap()
                .is_some()
        );
        // Removing the trace removes its evidence.
        s.case_remove_trace(crate::cases::CaseTraceRequest {
            id: case.id.clone(),
            trace: trace_id.clone(),
        })
        .unwrap();
        assert!(
            s.case_store()
                .unwrap()
                .read_evidence(&case.id, &trace_id)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn verifying_an_unknown_trace_says_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let s = service(dir.path());
        let stop = AtomicBool::new(false);
        let e = s
            .verify_trace(
                VerifyRequest {
                    evidence: Some("e0-0".into()),
                    ..Default::default()
                },
                &mut |_| {},
                &stop,
            )
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::NotFound);
        assert!(e.message.contains("Run it again"), "{}", e.message);
        assert!(
            s.verify_trace(VerifyRequest::default(), &mut |_| {}, &stop)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_key_is_checked_for_shape_and_never_shown() {
        let dir = tempfile::tempdir().unwrap();
        let s = service(dir.path());
        assert!(!s.settings_get().infura_key_set);
        // Not a key: refused before anything is sent.
        let e = s
            .settings_set_infura_key(SetInfuraKeyRequest {
                key: "not a key".into(),
            })
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::InvalidInput);
        // A saved key shows only its last four characters; an empty one removes it.
        s.settings
            .save(&crate::settings::Settings {
                infura_key: Some("0123456789abcdef0123456789ab5678".into()),
                alchemy_key: Some("alch_ABCDEFGHIJKLMNOPQRSTUVWXYZ9876".into()),
                trongrid_key: Some("0b2c4d6e-1a3b-4c5d-8e9f-0a1b2c3dAAAA".into()),
                tronscan_key: Some("9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8dBBBB".into()),
            })
            .unwrap();
        let v = s.settings_get();
        assert!(v.infura_key_set);
        assert_eq!(v.infura_key_end.as_deref(), Some("5678"));
        assert!(
            !serde_json::to_string(&v)
                .unwrap()
                .contains("0123456789abcdef")
        );
        let v = s
            .settings_set_infura_key(SetInfuraKeyRequest { key: " ".into() })
            .await
            .unwrap();
        assert!(!v.infura_key_set);
        // The Alchemy key likewise: its end only, removed by an empty one.
        assert!(v.alchemy_key_set);
        assert_eq!(v.alchemy_key_end.as_deref(), Some("9876"));
        assert!(!serde_json::to_string(&v).unwrap().contains("alch_ABC"));
        let e = s
            .settings_set_alchemy_key(SetAlchemyKeyRequest {
                key: "not a key".into(),
            })
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::InvalidInput);
        let v = s
            .settings_set_alchemy_key(SetAlchemyKeyRequest { key: "".into() })
            .await
            .unwrap();
        assert!(!v.alchemy_key_set);
        // The Tron keys: their ends only; a saved one is sent, a removed one no longer.
        assert!(v.trongrid_key_set && v.tronscan_key_set);
        assert_eq!(v.trongrid_key_end.as_deref(), Some("AAAA"));
        assert_eq!(v.tronscan_key_end.as_deref(), Some("BBBB"));
        assert!(!serde_json::to_string(&v).unwrap().contains("0b2c4d6e"));
        let e = s
            .settings_set_trongrid_key(SetTronKeyRequest {
                key: "not a key".into(),
            })
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::InvalidInput);
        let v = s
            .settings_set_tronscan_key(SetTronKeyRequest { key: "".into() })
            .await
            .unwrap();
        assert!(!v.tronscan_key_set);
        assert!(v.trongrid_key_set);
        assert!(!s.host_keys.has(ct_providers::TRONSCAN_HOST));
        assert!(s.host_keys.has(ct_providers::TRONGRID_HOST));
    }
}
