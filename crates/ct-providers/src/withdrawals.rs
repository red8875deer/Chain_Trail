//! Withdrawals from a rollup to Ethereum, read from the rollup receipt's events (ADR-0027):
//! ether leaving OP Mainnet or Base through the OP Stack's message passer, and Arbitrum One
//! through ArbSys.
//!
//! Each record names what Ethereum knows the withdrawal by (`ct_core::WithdrawalRef`),
//! computed from the event itself: the OP Stack withdrawal hash (recomputed here from the
//! event's fields and checked against the hash the event names) or Arbitrum's outbox
//! position. Whether the emitting contracts are the rollup's bridge is decided by the caller
//! from their labels, as for deposits (ADR-0025).
//!
//! Token withdrawals are not read: the rollups burn the token from the sender, so the funds
//! do not reach a bridge contract the trace stops at.

use ct_core::{Address, BridgeDeposit, BridgeProtocol, Chain, WithdrawalRef};
use serde_json::Value;

use crate::bridges::{
    OP_L2_MESSENGER, OP_PORTALS, data_bytes, dynamic_bytes, hex_address, hex32, keccak, topics,
    u128_of, word_u128, words,
};
use crate::evm::{hex_u64, word_address};

/// OP Stack L2 standard bridge: `ETHBridgeInitiated(address indexed from, address indexed
/// to, uint256 amount, bytes extraData)`.
pub(crate) const OP_ETH_BRIDGE_INITIATED: &str =
    "0x2849b43074093a05396b6f2a937dee8565b15a48a7b3d4bffb732a5017380af5";
/// OP Stack L2ToL1MessagePasser: `MessagePassed(uint256 indexed nonce, address indexed sender,
/// address indexed target, uint256 value, uint256 gasLimit, bytes data, bytes32
/// withdrawalHash)`.
pub(crate) const OP_MESSAGE_PASSED: &str =
    "0x02a52367d10742d8032712c1bb8e0144ff1ec5ffda1ed7d70bb05a2744955054";
/// `relayMessage(uint256,address,address,uint256,uint256,bytes)`: the call a messenger's
/// withdrawal makes on Ethereum's messenger.
const RELAY_MESSAGE: [u8; 4] = [0xd7, 0x64, 0xad, 0x0b];
/// `finalizeBridgeETH(address,address,uint256,bytes)`: the standard bridge's message to its
/// Ethereum side.
const FINALIZE_BRIDGE_ETH: [u8; 4] = [0x16, 0x35, 0xf5, 0xfd];
/// The Ethereum side of each OP Stack chain this app reads, from the chains' deployment
/// records (superchain registry): (chain, L1 cross-domain messenger, L1 standard bridge).
pub(crate) const OP_L1: [(Chain, &str, &str); 2] = [
    (
        Chain::Optimism,
        "0x25ace71c97b33cc4729cf772ae268934f7ab5fa1",
        "0x99c9fc46f92e8a1c0dec1b1747d010903e884be1",
    ),
    (
        Chain::Base,
        "0x866e82a600a1414e583f7f13623f1ac5d58b0afa",
        "0x3154cf16ccdb4c6d922629664174b904d80f2c35",
    ),
];
/// Arbitrum's ArbSys precompile: `L2ToL1Tx(address caller, address indexed destination,
/// uint256 indexed hash, uint256 indexed position, uint256 arbBlockNum, uint256 ethBlockNum,
/// uint256 timestamp, uint256 callvalue, bytes data)`.
pub(crate) const ARB_L2_TO_L1_TX: &str =
    "0x3e7aafa77dbf186b7fd488006beff893744caa3c4f6f299e8a709fa2087374fc";
/// Arbitrum One's outbox on Ethereum (Nitro), from the chain's deployment records.
pub(crate) const ARB_ONE_OUTBOX: &str = "0x0b9857ae2d4a3dbe74ffe1d7df045bb7f96e4840";

/// The OP Stack portal on Ethereum of `chain`.
pub(crate) fn op_portal(chain: Chain) -> Option<&'static str> {
    OP_PORTALS
        .iter()
        .find(|(_, c)| *c == chain)
        .map(|(a, _)| *a)
}

/// Every ether withdrawal to Ethereum the receipt's logs record on `chain`, in log order.
/// Removed logs are skipped.
pub fn rollup_withdrawals(chain: Chain, logs: &[Value]) -> Vec<BridgeDeposit> {
    let live: Vec<&Value> = logs
        .iter()
        .filter(|l| l["removed"].as_bool() != Some(true))
        .collect();
    match chain {
        Chain::Arbitrum => live.iter().filter_map(|l| arbitrum(l)).collect(),
        c if c.is_op_stack() => op_stack(c, &live),
        _ => Vec::new(),
    }
}

/// A message passed to Ethereum, read from `MessagePassed` with its hash recomputed.
struct Passed {
    index: u32,
    passer: Address,
    sender: String,
    target: String,
    value: u128,
    data: Vec<u8>,
    hash: String,
}

fn passed(chain: Chain, l: &Value) -> Option<Passed> {
    let t = topics(l);
    if t.len() != 4 || !t[0].eq_ignore_ascii_case(OP_MESSAGE_PASSED) {
        return None;
    }
    // value, gasLimit, offset of data, withdrawalHash, then data.
    let w = words(l)?;
    if w.len() < 5 {
        return None;
    }
    let raw = data_bytes(l)?;
    let data = dynamic_bytes(&raw, 2)?.to_vec();
    let word =
        |s: &str| -> Option<[u8; 32]> { hex::decode(s.strip_prefix("0x")?).ok()?.try_into().ok() };
    // abi.encode(nonce, sender, target, value, gasLimit, data)
    let mut enc = Vec::with_capacity(32 * 8 + data.len());
    for x in [t[1], t[2], t[3], w[0].as_str(), w[1].as_str()] {
        enc.extend_from_slice(&word(x)?);
    }
    let mut offset = [0u8; 32];
    offset[31] = 0xc0;
    enc.extend_from_slice(&offset);
    let mut len = [0u8; 32];
    len[24..].copy_from_slice(&(data.len() as u64).to_be_bytes());
    enc.extend_from_slice(&len);
    enc.extend_from_slice(&data);
    enc.resize(enc.len() + (32 - data.len() % 32) % 32, 0);
    let hash = hex32(&keccak(&enc));
    if hash != w[3] {
        return None;
    }
    Some(Passed {
        index: u32::try_from(hex_u64(&l["logIndex"])?).ok()?,
        passer: Address::parse(chain, l["address"].as_str()?).ok()?,
        sender: hex_address(&word_address(chain, t[2])?),
        target: hex_address(&word_address(chain, t[3])?),
        value: word_u128(&w[0])?,
        data,
        hash,
    })
}

/// A call's arguments: the 32-byte word `i` after the selector.
fn arg(call: &[u8], i: usize) -> Option<&[u8]> {
    call.get(4 + i * 32..4 + i * 32 + 32)
}

fn arg_address(call: &[u8], i: usize) -> Option<String> {
    let w = arg(call, i)?;
    w[..12]
        .iter()
        .all(|b| *b == 0)
        .then(|| format!("0x{}", hex::encode(&w[12..])))
}

/// `relayMessage(nonce, sender, target, value, minGasLimit, message)`: (sender, target,
/// value, message).
fn relay_message(call: &[u8]) -> Option<(String, String, u128, &[u8])> {
    if call.get(..4)? != RELAY_MESSAGE {
        return None;
    }
    let message = dynamic_bytes(&call[4..], 5)?;
    Some((
        arg_address(call, 1)?,
        arg_address(call, 2)?,
        u128_of(arg(call, 3)?)?,
        message,
    ))
}

/// `finalizeBridgeETH(from, to, amount, extraData)`: (from, to, amount).
fn finalize_bridge_eth(call: &[u8]) -> Option<(String, String, u128)> {
    if call.get(..4)? != FINALIZE_BRIDGE_ETH {
        return None;
    }
    dynamic_bytes(&call[4..], 3)?;
    Some((
        arg_address(call, 0)?,
        arg_address(call, 1)?,
        u128_of(arg(call, 2)?)?,
    ))
}

/// OP Stack ether withdrawals, one per `MessagePassed` that carries ether:
/// - through the standard bridge: the messenger's message from the L2 standard bridge to
///   Ethereum's standard bridge, `finalizeBridgeETH(from, to, amount)`, with the bridge's own
///   `ETHBridgeInitiated` of the same from, to and amount before it (the record);
/// - straight at the message passer: to its target.
///
/// Other messages carrying ether through the messenger are not read.
fn op_stack(chain: Chain, live: &[&Value]) -> Vec<BridgeDeposit> {
    let (Some(portal), Some((_, _, l1_bridge))) =
        (op_portal(chain), OP_L1.iter().find(|(c, _, _)| *c == chain))
    else {
        return Vec::new();
    };
    let reference = |p: &Passed, message: Option<String>| WithdrawalRef {
        chain: Chain::Ethereum,
        contract: portal.to_string(),
        id: p.hash.clone(),
        message,
    };
    let mut used: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    for l in live {
        let Some(p) = passed(chain, l) else {
            continue;
        };
        if p.value == 0 {
            continue;
        }
        let address = |s: &str| Address::parse(chain, s).ok();
        if p.sender != OP_L2_MESSENGER {
            let Some(depositor) = address(&p.sender) else {
                continue;
            };
            out.push(BridgeDeposit {
                index: p.index,
                protocol: BridgeProtocol::OpStack,
                contract: p.passer.clone(),
                relay: None,
                depositor: Some(depositor),
                recipient: p.target.clone(),
                token: None,
                remote_token: None,
                amount: p.value,
                fee: Default::default(),
                arrival: None,
                to_chain: None,
                withdrawal: Some(reference(&p, None)),
                swap: None,
                wormhole: None,
            });
            continue;
        }
        let Some((sender, target, value, message)) = relay_message(&p.data) else {
            continue;
        };
        if value != p.value {
            continue;
        }
        let message_hash = Some(hex32(&keccak(&p.data)));
        // The standard bridge's message, with the bridge's record of it.
        if target == *l1_bridge
            && let Some((from, to, amount)) = finalize_bridge_eth(message)
            && amount == value
        {
            let record = live
                .iter()
                .filter_map(|e| {
                    let t = topics(e);
                    let i = u32::try_from(hex_u64(&e["logIndex"])?).ok()?;
                    let w = words(e)?;
                    (t.len() == 3
                        && t[0].eq_ignore_ascii_case(OP_ETH_BRIDGE_INITIATED)
                        && i < p.index
                        && !used.contains(&i)
                        && e["address"].as_str()?.eq_ignore_ascii_case(&sender)
                        && hex_address(&word_address(chain, t[1])?) == from
                        && hex_address(&word_address(chain, t[2])?) == to
                        && w.len() >= 3
                        && word_u128(&w[0])? == amount)
                        .then_some((i, *e))
                })
                .next_back();
            if let Some((i, e)) = record
                && let (Some(contract), Some(depositor)) = (
                    Address::parse(chain, e["address"].as_str().unwrap_or_default()).ok(),
                    address(&from),
                )
            {
                used.push(i);
                out.push(BridgeDeposit {
                    index: i,
                    protocol: BridgeProtocol::OpStack,
                    contract,
                    relay: Some(p.passer.clone()),
                    depositor: Some(depositor),
                    recipient: to,
                    token: None,
                    remote_token: None,
                    amount,
                    fee: Default::default(),
                    arrival: None,
                    to_chain: None,
                    withdrawal: Some(reference(&p, message_hash)),
                    swap: None,
                    wormhole: None,
                });
            }
        }
        // Other messages through the messenger are not read (ADR-0027).
    }
    out.sort_by_key(|d| d.index);
    out
}

/// An Arbitrum One ether withdrawal: ArbSys's `L2ToL1Tx` carrying call value, paid to the
/// destination by Ethereum's outbox at the event's position.
fn arbitrum(l: &Value) -> Option<BridgeDeposit> {
    let chain = Chain::Arbitrum;
    let t = topics(l);
    if t.len() != 4 || !t[0].eq_ignore_ascii_case(ARB_L2_TO_L1_TX) {
        return None;
    }
    // caller, arbBlockNum, ethBlockNum, timestamp, callvalue, offset of data, then data.
    let w = words(l)?;
    if w.len() < 7 {
        return None;
    }
    dynamic_bytes(&data_bytes(l)?, 5)?;
    let amount = word_u128(&w[4])?;
    if amount == 0 {
        return None;
    }
    let position = t[3].to_ascii_lowercase();
    if position.len() != 66 {
        return None;
    }
    Some(BridgeDeposit {
        index: u32::try_from(hex_u64(&l["logIndex"])?).ok()?,
        protocol: BridgeProtocol::Arbitrum,
        contract: Address::parse(chain, l["address"].as_str()?).ok()?,
        relay: None,
        depositor: Some(word_address(chain, &w[0])?),
        recipient: hex_address(&word_address(chain, t[1])?),
        token: None,
        remote_token: None,
        amount,
        fee: Default::default(),
        arrival: None,
        to_chain: None,
        withdrawal: Some(WithdrawalRef {
            chain: Chain::Ethereum,
            contract: ARB_ONE_OUTBOX.into(),
            id: position,
            message: None,
        }),
        swap: None,
        wormhole: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha3::{Digest, Keccak256};

    fn keccak_str(s: &str) -> String {
        format!("0x{}", hex::encode(Keccak256::digest(s.as_bytes())))
    }

    #[test]
    fn topics_and_selectors_are_the_signatures() {
        for (topic, sig) in [
            (
                OP_ETH_BRIDGE_INITIATED,
                "ETHBridgeInitiated(address,address,uint256,bytes)",
            ),
            (
                OP_MESSAGE_PASSED,
                "MessagePassed(uint256,address,address,uint256,uint256,bytes,bytes32)",
            ),
            (
                ARB_L2_TO_L1_TX,
                "L2ToL1Tx(address,address,uint256,uint256,uint256,uint256,uint256,uint256,bytes)",
            ),
        ] {
            assert_eq!(topic, keccak_str(sig), "{sig}");
        }
        for (sel, sig) in [
            (
                RELAY_MESSAGE,
                "relayMessage(uint256,address,address,uint256,uint256,bytes)",
            ),
            (
                FINALIZE_BRIDGE_ETH,
                "finalizeBridgeETH(address,address,uint256,bytes)",
            ),
        ] {
            assert_eq!(
                format!("0x{}", hex::encode(sel)),
                keccak_str(sig)[..10],
                "{sig}"
            );
        }
    }
}
