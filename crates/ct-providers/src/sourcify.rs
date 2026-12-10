//! Contract and method names from Sourcify (ADR-0024): sourcify.dev keeps contracts whose
//! source it recompiled and matched to the chain's code, and runs the 4-byte signature
//! database (openchain's, with 4byte.directory's data). No key.
//!
//! A name from a contract's own verified source is a fact about its code; a method name from
//! a proxy's current implementation or from the signature database is an inference
//! ([`MethodBasis`]).

use std::sync::Arc;

use ct_core::{Address, MethodBasis, MethodName};
use serde_json::Value;
use sha3::{Digest, Keccak256};

use crate::error::{ProviderError, Result};
use crate::http::{HttpClient, Transport, get_json};

pub const SOURCIFY_HOST: &str = "sourcify.dev";
pub const SIGNATURES_HOST: &str = "api.4byte.sourcify.dev";
const SOURCIFY_API: &str = "https://sourcify.dev/server/v2/contract";
const SIGNATURES_API: &str = "https://api.4byte.sourcify.dev/signature-database/v1/lookup";
/// Proxy implementations whose ABI is looked at, at most.
const MAX_IMPLEMENTATIONS: usize = 3;

pub struct Sourcify {
    transport: Arc<dyn Transport>,
}

impl Sourcify {
    pub fn new(http: HttpClient) -> Self {
        Self::with_transport(Arc::new(http))
    }

    pub fn with_transport(transport: Arc<dyn Transport>) -> Self {
        Sourcify { transport }
    }

    /// The verified contract at `address` on its chain (Ethereum or a rollup) (`fields`: Sourcify's field
    /// selectors); `None` when Sourcify has no match for it.
    async fn contract(&self, address: &Address, fields: &str) -> Result<Option<Value>> {
        let Some(chain_id) = address.chain().evm_chain_id() else {
            return Ok(None);
        };
        let url = format!(
            "{SOURCIFY_API}/{chain_id}/{}?fields={fields}",
            address.as_str()
        );
        match get_json::<Value>(self.transport.as_ref(), SOURCIFY_HOST, &url).await {
            Ok(v) if v["match"].is_string() => Ok(Some(v)),
            Ok(_) | Err(ProviderError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The name in the verified source of the contract at `address` (`None`: not verified on
    /// Sourcify).
    pub async fn contract_name(&self, address: &Address) -> Result<Option<String>> {
        Ok(self
            .contract(address, "compilation.name")
            .await?
            .and_then(|v| {
                v["compilation"]["name"]
                    .as_str()
                    .map(str::trim)
                    .map(String::from)
            })
            .filter(|n| !n.is_empty()))
    }

    /// The function `selector` (`0x` + 8 hex digits) names when called on `to`: from its own
    /// verified ABI (a fact), the verified ABI of its current proxy implementation, or the
    /// signature database (inferences). `None` when nothing knows it.
    pub async fn method(&self, to: &Address, selector: &str) -> Result<Option<MethodName>> {
        let selector = selector.to_ascii_lowercase();
        if selector.len() != 10 || !selector.starts_with("0x") {
            return Ok(None);
        }
        let named = |signature: String, basis| MethodName {
            selector: selector.clone(),
            signature,
            basis,
        };
        if let Some(v) = self.contract(to, "abi,proxyResolution").await? {
            if let Some(sig) = abi_signature(&v["abi"], &selector) {
                return Ok(Some(named(sig, MethodBasis::VerifiedAbi)));
            }
            let implementations = v["proxyResolution"]["implementations"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for i in implementations.iter().take(MAX_IMPLEMENTATIONS) {
                let Some(a) = i["address"]
                    .as_str()
                    .and_then(|a| Address::parse(to.chain(), a).ok())
                else {
                    continue;
                };
                if let Some(iv) = self.contract(&a, "abi").await?
                    && let Some(sig) = abi_signature(&iv["abi"], &selector)
                {
                    return Ok(Some(named(
                        sig,
                        MethodBasis::ProxyImplementation {
                            implementation: a.as_str().to_string(),
                        },
                    )));
                }
            }
        }
        let url = format!("{SIGNATURES_API}?function={selector}&filter=true");
        let v: Value = get_json(self.transport.as_ref(), SIGNATURES_HOST, &url).await?;
        let mut names: Vec<(bool, String)> = v["result"]["function"][selector.as_str()]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        let sig = e["name"].as_str()?.to_string();
                        // Only a name whose hash is the selector (the database's own claim).
                        (selector_of(&sig) == selector)
                            .then(|| (e["hasVerifiedContract"].as_bool() == Some(true), sig))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Names found in some verified contract first, then the database's order.
        names.sort_by_key(|(verified, _)| !verified);
        let others = names.len().saturating_sub(1) as u32;
        Ok(names
            .into_iter()
            .next()
            .map(|(_, sig)| named(sig, MethodBasis::SignatureDatabase { others })))
    }
}

/// `0x` + the first 4 bytes of Keccak-256 of a function signature.
pub fn selector_of(signature: &str) -> String {
    let h = Keccak256::digest(signature.as_bytes());
    format!("0x{}", hex4(&h[..4]))
}

/// Keccak-256 of contract code given as `0x…` hex; `None` if it is not hex.
pub fn code_hash(code_hex: &str) -> Option<String> {
    let bytes = decode_hex(code_hex.trim_start_matches("0x"))?;
    let h = Keccak256::digest(&bytes);
    Some(format!("0x{}", hex4(&h)))
}

fn hex4(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// The signature of the function in `abi` whose selector is `selector`.
fn abi_signature(abi: &Value, selector: &str) -> Option<String> {
    abi.as_array()?
        .iter()
        .filter(|e| e["type"].as_str() == Some("function"))
        .filter_map(|e| {
            let name = e["name"].as_str()?;
            let types: Option<Vec<String>> = e["inputs"]
                .as_array()
                .map(|ins| ins.iter().map(canonical_type).collect())
                .unwrap_or_else(|| Some(Vec::new()));
            Some(format!("{name}({})", types?.join(",")))
        })
        .find(|sig| selector_of(sig) == selector)
}

/// An ABI parameter's canonical type (tuples spelled out from their components).
fn canonical_type(p: &Value) -> Option<String> {
    let ty = p["type"].as_str()?;
    match ty.strip_prefix("tuple") {
        Some(suffix) => {
            let inner: Option<Vec<String>> = p["components"]
                .as_array()?
                .iter()
                .map(canonical_type)
                .collect();
            Some(format!("({}){suffix}", inner?.join(",")))
        }
        None => Some(ty.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::Fixtures;

    fn api(set: &str) -> Sourcify {
        Sourcify::with_transport(Arc::new(Fixtures::new("sourcify", set)))
    }

    fn eth(a: &str) -> Address {
        Address::parse(ct_core::Chain::Ethereum, a).unwrap()
    }

    #[test]
    fn selectors_and_code_hashes() {
        assert_eq!(selector_of("transfer(address,uint256)"), "0xa9059cbb");
        assert_eq!(
            code_hash("0x").unwrap(),
            "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
        );
        assert!(code_hash("0xzz").is_none());
        let tuple: Value = serde_json::json!({"type": "tuple[]", "components": [
            {"type": "address"}, {"type": "tuple", "components": [{"type": "uint256"}]}]});
        assert_eq!(canonical_type(&tuple).unwrap(), "(address,(uint256))[]");
    }

    #[tokio::test]
    async fn names_of_verified_contracts() {
        let s = api("names");
        let seaport = eth("0x00000000000000adc04c56bf30ac9d3c0aaf14dc");
        assert_eq!(
            s.contract_name(&seaport).await.unwrap().as_deref(),
            Some("Seaport")
        );
        let usdt = eth("0xdac17f958d2ee523a2206206994597c13d831ec7");
        assert_eq!(
            s.contract_name(&usdt).await.unwrap().as_deref(),
            Some("TetherToken")
        );
        // An exchange's wallet: no contract, nothing on Sourcify.
        let wallet = eth("0x8bb65fb263585d04a139d4213cc6a96637fd1fc5");
        assert_eq!(s.contract_name(&wallet).await.unwrap(), None);
    }

    #[tokio::test]
    async fn method_names_and_their_basis() {
        let s = api("methods");
        // USDT's own verified ABI: a fact.
        let usdt = eth("0xdac17f958d2ee523a2206206994597c13d831ec7");
        let m = s.method(&usdt, "0xa9059cbb").await.unwrap().unwrap();
        assert_eq!(m.signature, "transfer(address,uint256)");
        assert_eq!(m.name(), "transfer");
        assert_eq!(m.basis, MethodBasis::VerifiedAbi);
        // Seaport's tuple-heavy ABI.
        let seaport = eth("0x00000000000000adc04c56bf30ac9d3c0aaf14dc");
        let m = s.method(&seaport, "0xf2d12b12").await.unwrap().unwrap();
        assert_eq!(m.name(), "matchAdvancedOrders");
        assert!(m.basis.is_fact());
        // USDC is a proxy: its current implementation's ABI, an inference.
        let usdc = eth("0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48");
        let m = s.method(&usdc, "0xa9059cbb").await.unwrap().unwrap();
        assert_eq!(m.name(), "transfer");
        assert!(matches!(m.basis, MethodBasis::ProxyImplementation { .. }));
        // A plain wallet called with data: only the signature database.
        let wallet = eth("0x8bb65fb263585d04a139d4213cc6a96637fd1fc5");
        let m = s.method(&wallet, "0x095ea7b3").await.unwrap().unwrap();
        assert_eq!(m.name(), "approve");
        assert!(matches!(m.basis, MethodBasis::SignatureDatabase { .. }));
        assert!(!m.basis.is_fact());
    }
}
