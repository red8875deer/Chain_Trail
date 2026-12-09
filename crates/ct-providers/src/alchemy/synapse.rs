//! Synapse's records are kept only where its bridge proxy ran an implementation whose source
//! was checked (ADR-0032): what a record means (the bridge took its amount from the caller)
//! rests on that code, and the proxy can be upgraded. The implementation is read from the
//! proxy's EIP-1967 slot before the transaction's block and after it, so an upgrade in that
//! block leaves no doubt either way.

use std::collections::BTreeMap;

use ct_core::{BridgeDeposit, BridgeProtocol};
use serde_json::json;

use super::{Alchemy, cost};
use crate::bridges::{IMPLEMENTATION_SLOT, SYNAPSE_IMPLEMENTATIONS};
use crate::error::Result;

impl Alchemy {
    /// `deposits` without Synapse's records whose emitter did not run a checked implementation
    /// both before `block` and after it.
    pub(super) async fn confirm_synapse(
        &self,
        deposits: Vec<BridgeDeposit>,
        block: u64,
    ) -> Result<Vec<BridgeDeposit>> {
        let mut ran: BTreeMap<String, bool> = BTreeMap::new();
        let mut out = Vec::with_capacity(deposits.len());
        for d in deposits {
            if !matches!(
                d.protocol,
                BridgeProtocol::Synapse | BridgeProtocol::SynapseAndSwap
            ) {
                out.push(d);
                continue;
            }
            let contract = d.contract.as_str().to_ascii_lowercase();
            if !ran.contains_key(&contract) {
                let mut checked = true;
                for at in [block.saturating_sub(1), block] {
                    let implementation = self.implementation(&contract, at).await?;
                    checked &= implementation
                        .is_some_and(|i| SYNAPSE_IMPLEMENTATIONS.contains(&i.as_str()));
                }
                ran.insert(contract.clone(), checked);
            }
            if ran[&contract] {
                out.push(d);
            }
        }
        Ok(out)
    }

    /// The address in `proxy`'s EIP-1967 implementation slot at `block` (lowercase); `None`
    /// where the slot is empty (no proxy) or holds anything else.
    pub(super) async fn implementation(&self, proxy: &str, block: u64) -> Result<Option<String>> {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "eth_getStorageAt",
            "params": [proxy, IMPLEMENTATION_SLOT, format!("0x{block:x}")],
        });
        let v = self.post(&body, cost("eth_getStorageAt")).await?;
        if let Some(e) = v.get("error") {
            return Err(self.bad(format!("eth_getStorageAt {proxy} at {block}: {e}")));
        }
        let s = v["result"].as_str().unwrap_or_default();
        let Some(h) = s.strip_prefix("0x") else {
            return Err(self.bad(format!(
                "eth_getStorageAt {proxy} at {block}: {}",
                v["result"]
            )));
        };
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(self.bad(format!(
                "eth_getStorageAt {proxy} at {block}: {s} is not a word"
            )));
        }
        let empty = h.bytes().all(|b| b == b'0');
        Ok((h[..24] == "0".repeat(24) && !empty)
            .then(|| format!("0x{}", h[24..].to_ascii_lowercase())))
    }
}
