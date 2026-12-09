//! Wormhole's records (ADR-0033) are finished from the chain's state at the deposit's block:
//! they are kept only where both Wormhole proxies (the token bridge and the core contract) ran
//! an implementation whose source was checked, before the block and after it; their amounts,
//! in Wormhole's units, are scaled by the token's `decimals()` read before the block and after
//! it (the same both times); a Wormhole-wrapped token, named by its home, is named on Ethereum
//! by the token bridge's own `wrappedAsset` at the block, and only where the receipt burns the
//! record's amount of it from the bridge. Each record also carries the core's message fee, read
//! before the block and after it.

use std::collections::BTreeMap;

use ct_core::{Address, BridgeDeposit, Chain};
use serde_json::{Value, json};

use super::{Alchemy, cost};
use crate::bridges::wormhole::{
    self, DECIMALS, MESSAGE_FEE, Message, WORMHOLE_BRIDGE_IMPLEMENTATIONS, WORMHOLE_CORE,
    WORMHOLE_CORE_IMPLEMENTATIONS, WORMHOLE_TOKEN_BRIDGE, WRAPPED_ASSET,
};
use crate::error::Result;

impl Alchemy {
    /// The token bridge's transfer records in a receipt's `logs`, finished at `block`, in log
    /// order; none where either proxy did not run a checked implementation before and after
    /// `block`.
    pub(super) async fn wormhole_deposits(
        &self,
        logs: &[Value],
        block: u64,
    ) -> Result<Vec<BridgeDeposit>> {
        let messages = wormhole::messages(logs);
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        for (proxy, checked) in [
            (WORMHOLE_TOKEN_BRIDGE, &WORMHOLE_BRIDGE_IMPLEMENTATIONS[..]),
            (WORMHOLE_CORE, &WORMHOLE_CORE_IMPLEMENTATIONS[..]),
        ] {
            for at in [block.saturating_sub(1), block] {
                let implementation = self.implementation(proxy, at).await?;
                if !implementation.is_some_and(|i| checked.contains(&i.as_str())) {
                    return Ok(Vec::new());
                }
            }
        }
        let message_fee = self.message_fee_around(block).await?;
        let live: Vec<&Value> = logs
            .iter()
            .filter(|l| l["removed"].as_bool() != Some(true))
            .collect();
        let mut decimals: BTreeMap<String, Option<u8>> = BTreeMap::new();
        let mut out = Vec::with_capacity(messages.len());
        let mut previous: Option<u32> = None;
        for m in messages {
            let after = previous.replace(m.index);
            let Some(token) = self.wormhole_token(&m, block).await? else {
                continue;
            };
            let key = token.as_str().to_ascii_lowercase();
            if !decimals.contains_key(&key) {
                let d = self.decimals_around(&key, block).await?;
                decimals.insert(key.clone(), d);
            }
            let Some(d) = decimals[&key] else {
                continue;
            };
            let Some(mut record) = m.record(token.clone(), d) else {
                continue;
            };
            if let Some(w) = &mut record.wormhole {
                w.message_fee = message_fee;
            }
            if m.origin().is_some() {
                let taken = record.amount + record.fee.stated.unwrap_or(0);
                if !wormhole::burned(&live, &token, taken, after, m.index) {
                    continue;
                }
            }
            out.push(record);
        }
        Ok(out)
    }

    /// The Ethereum token a message is of: a token of Ethereum's own by its address; a
    /// Wormhole-wrapped one by the token bridge's `wrappedAsset(chain, address)` at `block`
    /// (`None` where it names none).
    async fn wormhole_token(&self, m: &Message, block: u64) -> Result<Option<Address>> {
        if let Some(t) = m.native_token() {
            return Ok(Some(t));
        }
        let data = format!(
            "{WRAPPED_ASSET}{:064x}{}",
            m.token_chain,
            hex::encode(m.token_address)
        );
        let Some(w) = self.call_word(WORMHOLE_TOKEN_BRIDGE, &data, block).await? else {
            return Ok(None);
        };
        if w[..24] != "0".repeat(24) || w[24..].bytes().all(|b| b == b'0') {
            return Ok(None);
        }
        Ok(Address::parse(Chain::Ethereum, &format!("0x{}", &w[24..])).ok())
    }

    /// The core contract's `messageFee()` before `block` and after it, where both answer the
    /// same amount; `None` otherwise.
    async fn message_fee_around(&self, block: u64) -> Result<Option<u128>> {
        let mut seen = Vec::new();
        for at in [block.saturating_sub(1), block] {
            let Some(w) = self.call_word(WORMHOLE_CORE, MESSAGE_FEE, at).await? else {
                return Ok(None);
            };
            seen.push(w);
        }
        if seen[0] != seen[1] || seen[0][..32] != "0".repeat(32) {
            return Ok(None);
        }
        Ok(u128::from_str_radix(&seen[0][32..], 16).ok())
    }

    /// `token`'s `decimals()` before `block` and after it, where both answer the same number
    /// below 256; `None` otherwise.
    async fn decimals_around(&self, token: &str, block: u64) -> Result<Option<u8>> {
        let mut seen = Vec::new();
        for at in [block.saturating_sub(1), block] {
            let Some(w) = self.call_word(token, DECIMALS, at).await? else {
                return Ok(None);
            };
            seen.push(w);
        }
        if seen[0] != seen[1] || seen[0][..62] != "0".repeat(62) {
            return Ok(None);
        }
        Ok(u8::from_str_radix(&seen[0][62..], 16).ok())
    }

    /// The one 32-byte word (64 lowercase hex digits) an `eth_call` of `data` to `to` at
    /// `block` returns; `None` where it reverts or returns anything else.
    async fn call_word(&self, to: &str, data: &str, block: u64) -> Result<Option<String>> {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "eth_call",
            "params": [{"to": to, "data": data}, format!("0x{block:x}")],
        });
        let v = self.post(&body, cost("eth_call")).await?;
        if let Some(e) = v.get("error") {
            let reverted = e["code"].as_i64() == Some(3)
                || e["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("execution reverted"));
            if reverted {
                return Ok(None);
            }
            return Err(self.bad(format!("eth_call {to} {data} at {block}: {e}")));
        }
        let s = v["result"].as_str().unwrap_or_default();
        let Some(h) = s.strip_prefix("0x") else {
            return Err(self.bad(format!("eth_call {to} at {block}: {}", v["result"])));
        };
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        Ok(Some(h.to_ascii_lowercase()))
    }
}
