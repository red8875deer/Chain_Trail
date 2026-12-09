//! What a rollup shows for a deposit from Ethereum (ADR-0026): the transaction the deposit
//! created there, found by the hash derived from the deposit's own records
//! (`ct_core::ArrivalRef`), and whether it brought the funds to the recipient.
//!
//! - Arbitrum ether deposit (type `0x64`): the transaction itself credits the recipient.
//! - OP Stack deposit at the portal (type `0x7e`, to the recipient): the transaction mints the
//!   ether to its sender and its call moves it on; a failed call leaves it with the sender.
//! - OP Stack standard bridge (type `0x7e`, to the L2 messenger): the L2 standard bridge
//!   (predeploy `0x4200…0010`) records the delivery with `ETHBridgeFinalized` or
//!   `ERC20BridgeFinalized`, emitted in the same call that pays the recipient (a failed
//!   payment reverts the event); without it, the messenger's `FailedRelayedMessage` says the
//!   funds wait in the messenger until the message is replayed.

use ct_core::{Address, ArrivalOutcome, Asset, BridgeArrival, BridgeDeposit, BridgeProtocol};
use serde_json::{Value, json};

use super::Alchemy;
use crate::evm::{self, hex_str_u128, hex_u64};
use crate::{ProviderError, Result};

/// The L2 standard bridge every OP Stack chain has at this address.
pub(crate) const OP_L2_STANDARD_BRIDGE: &str = "0x4200000000000000000000000000000000000010";
/// `ETHBridgeFinalized(address indexed from, address indexed to, uint256 amount, bytes
/// extraData)`.
pub(crate) const ETH_BRIDGE_FINALIZED: &str =
    "0x31b2166ff604fc5672ea5df08a78081d2bc6d746cadce880747f3643d819e83d";
/// `ERC20BridgeFinalized(address indexed localToken, address indexed remoteToken, address
/// indexed from, address to, uint256 amount, bytes extraData)`.
pub(crate) const ERC20_BRIDGE_FINALIZED: &str =
    "0xd59c65b35445225835c83f50b6ede06a7be047d22e357073e250d9af537518cd";
/// The L2 messenger's `FailedRelayedMessage(bytes32 indexed msgHash)`.
pub(crate) const FAILED_RELAYED_MESSAGE: &str =
    "0x99d0e048484baa1b1540b1367cb128acd7ab2946d1ed91ec10e3c85e4bf51b8f";

fn topics(l: &Value) -> Vec<String> {
    l["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_ascii_lowercase))
        .collect()
}

/// The address in a 32-byte word, lowercase `0x` hex.
fn word_hex(w: &str) -> Option<String> {
    let h = w.strip_prefix("0x")?;
    (h.len() == 64 && h[..24].bytes().all(|b| b == b'0')).then(|| format!("0x{}", &h[24..]))
}

fn data_word(l: &Value, i: usize) -> Option<String> {
    let d = l["data"].as_str()?.strip_prefix("0x")?;
    d.get(i * 64..i * 64 + 64).map(|w| format!("0x{w}"))
}

fn lower(a: &Address) -> String {
    a.as_str().to_ascii_lowercase()
}

/// Why a deposit has no derived transaction on the other chain.
pub fn underived_reason(d: &BridgeDeposit) -> String {
    match d.protocol {
        BridgeProtocol::Arbitrum if d.fee.refund_to.is_some() => {
            "ether carried by an Arbitrum retryable ticket arrives when the ticket is redeemed, which this app does not follow yet"
                .into()
        }
        BridgeProtocol::Arbitrum if d.token.is_some() => {
            "Arbitrum token deposits arrive by a retryable ticket, which this app does not follow yet"
                .into()
        }
        BridgeProtocol::PolygonPos => "this app does not read Polygon PoS".into(),
        BridgeProtocol::Zksync => "this app does not read the ZKsync chains".into(),
        BridgeProtocol::Hop => {
            "Hop delivers by a message through the other chain's own bridge, which this app does not follow yet"
                .into()
        }
        BridgeProtocol::HopCctp => {
            "Circle mints the USDC there when the burn's message is relayed, later and by anyone: this app does not search for that transaction yet"
                .into()
        }
        BridgeProtocol::Synapse | BridgeProtocol::SynapseAndSwap => {
            "Synapse's nodes, run off-chain, are to pay the recipient there in a transaction of their own, known by an id this app does not derive: not looked up"
                .into()
        }
        BridgeProtocol::Wormhole | BridgeProtocol::WormholeWithPayload => {
            "by Wormhole's design (its whitepaper), its guardians, run off-chain, are to sign the message, and someone must then redeem it with Wormhole's token bridge on the other chain, in a transaction of its own that this app does not search for: not looked up"
                .into()
        }
        _ => "the deposit was recorded by a contract of a chain this app does not read".into(),
    }
}

/// The ether the L2 standard bridge paid out in a receipt, by its `ETHBridgeFinalized`
/// events: (recipient, wei), in log order.
pub(crate) fn eth_bridge_payouts(logs: &[Value]) -> Vec<(String, u128)> {
    logs.iter()
        .filter(|l| l["removed"].as_bool() != Some(true))
        .filter(|l| {
            l["address"]
                .as_str()
                .map(str::to_ascii_lowercase)
                .as_deref()
                == Some(OP_L2_STANDARD_BRIDGE)
        })
        .filter_map(|l| {
            let tp = topics(l);
            if tp.len() != 3 || tp[0] != ETH_BRIDGE_FINALIZED {
                return None;
            }
            let raw = data_word(l, 0).as_deref().and_then(hex_str_u128)?;
            Some((word_hex(&tp[2])?, raw))
        })
        .filter(|(_, raw)| *raw > 0)
        .collect()
}

impl Alchemy {
    /// What this reader's chain shows for deposit `d` (ADR-0026). `Ok(Unknown)` when the
    /// deposit has no derived transaction here or the chain does not have it (yet).
    pub async fn arrival(&self, d: &BridgeDeposit) -> Result<ArrivalOutcome> {
        let Some(r) = &d.arrival else {
            return Ok(ArrivalOutcome::Unknown {
                reason: underived_reason(d),
            });
        };
        let chain = self.net.chain;
        if r.chain != chain {
            return Err(self.bad(format!(
                "the deposit goes to {}, not {}",
                r.chain.display_name(),
                chain.display_name()
            )));
        }
        let mut both = self
            .batch(&[
                ("eth_getTransactionByHash", json!([r.tx_hash])),
                ("eth_getTransactionReceipt", json!([r.tx_hash])),
            ])
            .await?;
        let receipt = both.pop().unwrap_or_default();
        let t = both.pop().unwrap_or_default();
        if t.is_null() || receipt.is_null() {
            return Ok(ArrivalOutcome::Unknown {
                reason: format!(
                    "{} has no transaction {} (the one this deposit creates there) yet: deposits arrive minutes after Ethereum includes them; read again later",
                    chain.display_name(),
                    r.tx_hash
                ),
            });
        }
        if t["hash"].as_str().map(str::to_ascii_lowercase).as_deref() != Some(r.tx_hash.as_str()) {
            return Err(self.bad(format!(
                "{}: the node answered for {}",
                r.tx_hash, t["hash"]
            )));
        }
        let kind = t["type"].as_str().unwrap_or_default();
        let expected = match d.protocol {
            BridgeProtocol::OpStack => evm::OP_DEPOSIT_TYPE,
            BridgeProtocol::Arbitrum => evm::ARB_DEPOSIT_TYPE,
            BridgeProtocol::PolygonPos
            | BridgeProtocol::Scroll
            | BridgeProtocol::Linea
            | BridgeProtocol::Starknet
            | BridgeProtocol::Ronin
            | BridgeProtocol::Zksync
            | BridgeProtocol::Hop
            | BridgeProtocol::HopCctp
            | BridgeProtocol::Synapse
            | BridgeProtocol::SynapseAndSwap
            | BridgeProtocol::Wormhole
            | BridgeProtocol::WormholeWithPayload => {
                return Ok(ArrivalOutcome::Unknown {
                    reason: underived_reason(d),
                });
            }
        };
        if kind != expected {
            return Err(self.bad(format!(
                "{}: a deposit's transaction of type {kind}, not {expected}",
                r.tx_hash
            )));
        }
        let height = hex_u64(&receipt["blockNumber"])
            .ok_or_else(|| self.bad(format!("{}: block {}", r.tx_hash, receipt["blockNumber"])))?;
        let b = self
            .call(
                "eth_getBlockByNumber",
                json!([format!("0x{height:x}"), false]),
            )
            .await?;
        if b["hash"] != receipt["blockHash"] {
            return Err(self.bad(format!("{}: receipt and block disagree", r.tx_hash)));
        }
        let time = hex_u64(&b["timestamp"])
            .ok_or_else(|| self.bad(format!("block {height}: time {}", b["timestamp"])))?;
        let success = receipt["status"].as_str() == Some("0x1");
        let to = t["to"].as_str().map(str::to_ascii_lowercase);
        let value = t["value"].as_str().and_then(hex_str_u128);
        let logs: Vec<&Value> = receipt["logs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| l["removed"].as_bool() != Some(true))
            .collect();
        let recipient = Address::parse(chain, &d.recipient)
            .map_err(|e| self.bad(format!("recipient {}: {e}", d.recipient)))?;
        let arrived = |asset: Asset, event_index: Option<u32>| {
            ArrivalOutcome::Arrived(BridgeArrival {
                chain,
                tx_hash: r.tx_hash.clone(),
                block_height: height,
                time,
                recipient: recipient.clone(),
                asset,
                amount: d.amount,
                event_index,
                withdrawal: None,
            })
        };
        let not_delivered = |reason: String| ArrivalOutcome::NotDelivered {
            chain,
            tx_hash: r.tx_hash.clone(),
            reason,
        };
        let messenger = crate::bridges::OP_L2_MESSENGER;
        // The transaction itself carries the funds: Arbitrum ether deposits, OP Stack
        // deposits at the portal.
        if d.protocol == BridgeProtocol::Arbitrum || to.as_deref() != Some(messenger) {
            if to.as_deref() != Some(d.recipient.as_str()) || value != Some(d.amount) {
                return Err(self.bad(format!(
                    "{}: sends {:?} to {:?}, the deposit {} to {}",
                    r.tx_hash, value, to, d.amount, d.recipient
                )));
            }
            if !success {
                return Ok(not_delivered(format!(
                    "the deposit's call failed on {}: the ether stayed with its sender {} there",
                    chain.display_name(),
                    t["from"].as_str().unwrap_or("?")
                )));
            }
            return Ok(arrived(Asset::native(chain), None));
        }
        // The standard bridge: its event of the delivery.
        // Standard-bridge records always name the depositor; none matches nothing.
        let from = d.depositor.as_ref().map(lower).unwrap_or_default();
        let mut found: Vec<(u32, Asset)> = Vec::new();
        for l in &logs {
            if l["address"]
                .as_str()
                .map(str::to_ascii_lowercase)
                .as_deref()
                != Some(OP_L2_STANDARD_BRIDGE)
            {
                continue;
            }
            let tp = topics(l);
            let index = hex_u64(&l["logIndex"])
                .and_then(|i| u32::try_from(i).ok())
                .ok_or_else(|| self.bad(format!("{}: log index", r.tx_hash)))?;
            let amount = |i| data_word(l, i).as_deref().and_then(hex_str_u128);
            match (tp.first().map(String::as_str), &d.token) {
                (Some(ETH_BRIDGE_FINALIZED), None)
                    if tp.len() == 3
                        && word_hex(&tp[1]) == Some(from.clone())
                        && word_hex(&tp[2]).as_deref() == Some(d.recipient.as_str())
                        && amount(0) == Some(d.amount) =>
                {
                    found.push((index, Asset::native(chain)));
                }
                (Some(ERC20_BRIDGE_FINALIZED), Some(l1_token))
                    if tp.len() == 4
                        && word_hex(&tp[1]) == d.remote_token
                        && word_hex(&tp[2]) == Some(lower(l1_token))
                        && word_hex(&tp[3]) == Some(from.clone())
                        && data_word(l, 0).as_deref().and_then(word_hex).as_deref()
                            == Some(d.recipient.as_str())
                        && amount(1) == Some(d.amount) =>
                {
                    let local = word_hex(&tp[1]).unwrap_or_default();
                    let contract = Address::parse(chain, &local)
                        .map_err(|e| self.bad(format!("token {local}: {e}")))?;
                    let asset = self.asset_of(&contract).await?.ok_or_else(|| {
                        ProviderError::Unavailable {
                            source_name: self.name.clone(),
                            detail: format!("token {local}: no decimals"),
                        }
                    })?;
                    found.push((index, asset));
                }
                _ => {}
            }
        }
        match found.as_slice() {
            [(index, asset)] => Ok(arrived(asset.clone(), Some(*index))),
            [] if logs.iter().any(|l| {
                l["address"]
                    .as_str()
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                    == Some(messenger)
                    && topics(l).first().map(String::as_str) == Some(FAILED_RELAYED_MESSAGE)
            }) =>
            {
                Ok(not_delivered(format!(
                    "the bridge's message failed on {}: the funds wait in its cross-domain messenger until the message is replayed",
                    chain.display_name()
                )))
            }
            [] => Ok(ArrivalOutcome::Unknown {
                reason: format!(
                    "{}'s transaction {} records no delivery matching this deposit",
                    chain.display_name(),
                    r.tx_hash
                ),
            }),
            _ => Ok(ArrivalOutcome::Unknown {
                reason: format!(
                    "{}'s transaction {} records several deliveries matching this deposit",
                    chain.display_name(),
                    r.tx_hash
                ),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha3::{Digest, Keccak256};

    #[test]
    fn topics_are_the_events_signatures() {
        for (topic, sig) in [
            (
                ETH_BRIDGE_FINALIZED,
                "ETHBridgeFinalized(address,address,uint256,bytes)",
            ),
            (
                ERC20_BRIDGE_FINALIZED,
                "ERC20BridgeFinalized(address,address,address,address,uint256,bytes)",
            ),
            (FAILED_RELAYED_MESSAGE, "FailedRelayedMessage(bytes32)"),
        ] {
            let h = format!("0x{}", hex::encode(Keccak256::digest(sig.as_bytes())));
            assert_eq!(topic, h, "{sig}");
        }
    }
}
