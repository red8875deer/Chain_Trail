//! A ZKsync deposit whose recipient is named by a chain's own contract (its
//! `NewPriorityRequest`) is kept only where Ethereum's Bridgehub names that contract for the
//! record's chain id at the deposit's block (ADR-0030): any contract can emit the event, and
//! only the Bridgehub says which contract is the chain's.

use std::collections::BTreeMap;

use ct_core::BridgeDeposit;
use serde_json::json;

use super::{Alchemy, cost};
use crate::bridges::{BRIDGEHUB_GET_HYPERCHAIN, BRIDGEHUB_GET_ZK_CHAIN, ZK_BRIDGEHUB};
use crate::error::Result;

impl Alchemy {
    /// `deposits` without the ZKsync records whose chain contract the Bridgehub does not name
    /// for their chain id at `block`.
    pub(super) async fn confirm_zk_chains(
        &self,
        deposits: Vec<BridgeDeposit>,
        block: u64,
    ) -> Result<Vec<BridgeDeposit>> {
        let mut named: BTreeMap<u64, Option<String>> = BTreeMap::new();
        let mut out = Vec::with_capacity(deposits.len());
        for d in deposits {
            let claimed = d.to_chain.as_ref().and_then(|c| {
                let contract = c.contract.as_ref()?;
                Some((c.id, contract.as_str().to_ascii_lowercase()))
            });
            if let Some((id, contract)) = claimed {
                if let std::collections::btree_map::Entry::Vacant(e) = named.entry(id) {
                    e.insert(self.zk_chain_contract(id, block).await?);
                }
                if named[&id].as_deref() != Some(contract.as_str()) {
                    continue;
                }
            }
            out.push(d);
        }
        Ok(out)
    }

    /// The contract Ethereum's Bridgehub names for chain `id` at `block` (lowercase); `None`
    /// when it names none, or had neither lookup then (before the shared bridge).
    async fn zk_chain_contract(&self, id: u64, block: u64) -> Result<Option<String>> {
        for selector in [BRIDGEHUB_GET_ZK_CHAIN, BRIDGEHUB_GET_HYPERCHAIN] {
            let body = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "eth_call",
                "params": [
                    {"to": ZK_BRIDGEHUB, "data": format!("{selector}{id:064x}")},
                    format!("0x{block:x}"),
                ],
            });
            let v = self.post(&body, cost("eth_call")).await?;
            if let Some(e) = v.get("error") {
                // The lookup reverts where the Bridgehub of that block does not have it.
                let reverted = e["code"].as_i64() == Some(3)
                    || e["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("execution reverted"));
                if reverted {
                    continue;
                }
                return Err(self.bad(format!("eth_call {selector} at {block}: {e}")));
            }
            let s = v["result"].as_str().unwrap_or_default();
            let Some(h) = s.strip_prefix("0x") else {
                return Err(self.bad(format!("eth_call {selector} at {block}: {}", v["result"])));
            };
            if h.is_empty() {
                continue;
            }
            if h.len() != 64
                || !h.bytes().all(|b| b.is_ascii_hexdigit())
                || h[..24] != "0".repeat(24)
            {
                return Err(self.bad(format!(
                    "eth_call {selector} at {block}: {s} is not an address"
                )));
            }
            let a = h[24..].to_ascii_lowercase();
            if a.bytes().all(|b| b == b'0') {
                return Ok(None);
            }
            return Ok(Some(format!("0x{a}")));
        }
        Ok(None)
    }
}
