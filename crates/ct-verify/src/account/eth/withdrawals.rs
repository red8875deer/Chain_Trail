//! The verifier's own reading of withdrawals from the rollups to Ethereum (ADR-0027), apart
//! from the trace's reader (`ct_providers::withdrawals`, `alchemy/finalizations.rs`): the same
//! rules, written again from the contracts' ABI and the chains' deployment records, so a
//! mistake in one is caught by the other.
//!
//! - On the rollup: the records a receipt holds (OP Stack `MessagePassed` with its withdrawal
//!   hash recomputed, paired for the standard bridge with its `ETHBridgeInitiated`; Arbitrum
//!   `L2ToL1Tx`).
//! - On Ethereum: whether a receipt finalizes a given withdrawal and which event there pays
//!   its recipient.

use serde_json::Value;
use sha3::{Digest, Keccak256};

use super::bridges::{Log, addr, bytes_at, hx, is, num, parse, word};
use crate::account::facts::{DepositFact, WithdrawalFact};
use ct_core::Chain;

/// keccak256 of each event's signature and each call's selector; `sig` checks them.
const ETH_BRIDGE_INITIATED: &str =
    "2849b43074093a05396b6f2a937dee8565b15a48a7b3d4bffb732a5017380af5";
const MESSAGE_PASSED: &str = "02a52367d10742d8032712c1bb8e0144ff1ec5ffda1ed7d70bb05a2744955054";
const L2_TO_L1_TX: &str = "3e7aafa77dbf186b7fd488006beff893744caa3c4f6f299e8a709fa2087374fc";
const WITHDRAWAL_FINALIZED: &str =
    "db5c7652857aa163daadd670e116628fb42e869d8ac4251ef8971d9e5727df1b";
const RELAYED_MESSAGE: &str = "4641df4a962071e12719d8c8c8e5ac7fc4d97b927346a3d7a335b1f7517e133c";
const ETH_BRIDGE_FINALIZED: &str =
    "31b2166ff604fc5672ea5df08a78081d2bc6d746cadce880747f3643d819e83d";
const OUTBOX_EXECUTED: &str = "20af7f3bbfe38132b8900ae295cd9c8d1914be7052d061a511f3f728dab18964";
const BRIDGE_CALL_TRIGGERED: &str =
    "2d9d115ef3e4a606d698913b1eae831a3cdfe20d9a83d48007b0526749c3d466";
const RELAY_MESSAGE: &str = "d764ad0b";
const FINALIZE_BRIDGE_ETH: &str = "1635f5fd";

/// The OP Stack L2 cross-domain messenger (a predeploy on every OP Stack chain).
const L2_MESSENGER: &str = "0x4200000000000000000000000000000000000007";

/// Each OP Stack chain's Ethereum side, from the superchain registry: (rollup, portal,
/// messenger, standard bridge).
const OP_STACK: [(Chain, &str, &str, &str); 2] = [
    (
        Chain::Optimism,
        "0xbeb5fc579115071764c7423a4f12edde41f106ed",
        "0x25ace71c97b33cc4729cf772ae268934f7ab5fa1",
        "0x99c9fc46f92e8a1c0dec1b1747d010903e884be1",
    ),
    (
        Chain::Base,
        "0x49048044d57e1c92a77f79988d21fa8faf74e97e",
        "0x866e82a600a1414e583f7f13623f1ac5d58b0afa",
        "0x3154cf16ccdb4c6d922629664174b904d80f2c35",
    ),
];
/// Arbitrum One's outbox and bridge on Ethereum, from Arbitrum's contract address list.
const ARB_OUTBOX: &str = "0x0b9857ae2d4a3dbe74ffe1d7df045bb7f96e4840";
const ARB_BRIDGE: &str = "0x8315177ab297ba92a06054ce80a67ed4dbd7ed3a";

fn h32(b: &[u8]) -> String {
    hx(b)
}

/// The withdrawals to Ethereum a successful rollup transaction's receipt logs record.
pub(crate) fn withdrawals(chain: Chain, logs: &[Value]) -> Vec<DepositFact> {
    let logs: Vec<Log> = logs.iter().filter_map(parse).collect();
    let mut out = match chain {
        Chain::Arbitrum => logs.iter().filter_map(arbitrum).collect(),
        Chain::Optimism | Chain::Base => op_stack(chain, &logs),
        _ => Vec::new(),
    };
    out.sort();
    out
}

fn arbitrum(l: &Log) -> Option<DepositFact> {
    let t = &l.topics;
    if t.len() != 4 || !is(&t[0], L2_TO_L1_TX) {
        return None;
    }
    let d = &l.data;
    bytes_at(d, 5)?;
    let value = num(word(d, 4)?)?;
    if value == 0 {
        return None;
    }
    Some(DepositFact {
        index: l.index,
        contract: hx(&l.address),
        relay: None,
        depositor: Some(hx(&addr(word(d, 0)?)?)),
        recipient: hx(&addr(&t[1])?),
        token: None,
        remote_token: None,
        amount: value,
        fee: None,
        fee_unstated: false,
        refund_to: None,
        chain_id: None,
        chain_contract: None,
        asks_swap: false,
        swap: None,
        wormhole_numbering: false,
        wormhole: None,
        withdrawal: Some(WithdrawalFact {
            contract: ARB_OUTBOX.into(),
            id: h32(&t[3]),
            message: None,
        }),
    })
}

/// A word of a call's arguments, after its 4-byte selector.
fn arg(call: &[u8], i: usize) -> Option<&[u8]> {
    word(call.get(4..)?, i)
}

fn op_stack(chain: Chain, logs: &[Log]) -> Vec<DepositFact> {
    let Some((_, portal, _, l1_bridge)) = OP_STACK.iter().find(|(c, ..)| *c == chain) else {
        return Vec::new();
    };
    let mut taken: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    for l in logs {
        let t = &l.topics;
        if t.len() != 4 || !is(&t[0], MESSAGE_PASSED) {
            continue;
        }
        let d = &l.data;
        let (Some(value), Some(gas), Some(hash), Some(data)) = (
            word(d, 0).and_then(num),
            word(d, 1),
            word(d, 3),
            bytes_at(d, 2),
        ) else {
            continue;
        };
        // withdrawalHash = keccak256(abi.encode(nonce, sender, target, value, gasLimit, data))
        let mut enc: Vec<u8> = Vec::new();
        enc.extend_from_slice(&t[1]);
        enc.extend_from_slice(&t[2]);
        enc.extend_from_slice(&t[3]);
        enc.extend_from_slice(word(d, 0).unwrap_or_default());
        enc.extend_from_slice(gas);
        let mut head = [0u8; 64];
        head[31] = 6 * 32;
        head[56..].copy_from_slice(&(data.len() as u64).to_be_bytes());
        enc.extend_from_slice(&head);
        enc.extend_from_slice(data);
        while !enc.len().is_multiple_of(32) {
            enc.push(0);
        }
        let computed: [u8; 32] = Keccak256::digest(&enc).into();
        if computed.as_slice() != hash || value == 0 {
            continue;
        }
        let (Some(sender), Some(target)) = (addr(&t[2]), addr(&t[3])) else {
            continue;
        };
        let reference = |message: Option<String>| WithdrawalFact {
            contract: (*portal).into(),
            id: h32(hash),
            message,
        };
        if hx(&sender) != L2_MESSENGER {
            out.push(DepositFact {
                index: l.index,
                contract: hx(&l.address),
                relay: None,
                depositor: Some(hx(&sender)),
                recipient: hx(&target),
                token: None,
                remote_token: None,
                amount: value,
                fee: None,
                fee_unstated: false,
                refund_to: None,
                withdrawal: Some(reference(None)),
                chain_id: None,
                chain_contract: None,
                asks_swap: false,
                swap: None,
                wormhole_numbering: false,
                wormhole: None,
            });
            continue;
        }
        // relayMessage(nonce, sender, target, value, minGasLimit, message)
        if data.get(..4).map(hex::encode).as_deref() != Some(RELAY_MESSAGE) {
            continue;
        }
        let Some(args) = data.get(4..) else { continue };
        let (Some(from_l2), Some(to_l1), Some(relayed), Some(message)) = (
            arg(data, 1).and_then(addr),
            arg(data, 2).and_then(addr),
            arg(data, 3).and_then(num),
            bytes_at(args, 5),
        ) else {
            continue;
        };
        if hx(&to_l1) != *l1_bridge
            || relayed != value
            || message.get(..4).map(hex::encode).as_deref() != Some(FINALIZE_BRIDGE_ETH)
        {
            continue;
        }
        // finalizeBridgeETH(from, to, amount, extraData)
        let (Some(from), Some(to), Some(amount)) = (
            arg(message, 0).and_then(addr),
            arg(message, 1).and_then(addr),
            arg(message, 2).and_then(num),
        ) else {
            continue;
        };
        if amount != value || message.get(4..).and_then(|m| bytes_at(m, 3)).is_none() {
            continue;
        }
        // The bridge's own record: its latest `ETHBridgeInitiated` before, of the same from,
        // to and amount, not already paired.
        let record = logs.iter().rev().find(|e| {
            e.index < l.index
                && !taken.contains(&e.index)
                && e.address == from_l2
                && e.topics.len() == 3
                && is(&e.topics[0], ETH_BRIDGE_INITIATED)
                && addr(&e.topics[1]) == Some(from)
                && addr(&e.topics[2]) == Some(to)
                && word(&e.data, 0).and_then(num) == Some(amount)
                && bytes_at(&e.data, 1).is_some()
        });
        let Some(e) = record else { continue };
        taken.push(e.index);
        let message_hash: [u8; 32] = Keccak256::digest(data).into();
        out.push(DepositFact {
            index: e.index,
            contract: hx(&e.address),
            relay: Some(hx(&l.address)),
            depositor: Some(hx(&from)),
            recipient: hx(&to),
            token: None,
            remote_token: None,
            amount,
            fee: None,
            fee_unstated: false,
            refund_to: None,
            withdrawal: Some(reference(Some(h32(&message_hash)))),
            chain_id: None,
            chain_contract: None,
            asks_swap: false,
            swap: None,
            wormhole_numbering: false,
            wormhole: None,
        });
    }
    out
}

/// The log of Ethereum receipt `logs` that pays withdrawal `w` (of `amount` wei from
/// `depositor` to `recipient`), if the receipt finalizes it; otherwise why not.
pub(crate) fn finalization(
    logs: &[Value],
    w: &WithdrawalFact,
    depositor: &str,
    recipient: &str,
    amount: u128,
) -> Result<u32, String> {
    let logs: Vec<Log> = logs.iter().filter_map(parse).collect();
    let id = hex::decode(w.id.trim_start_matches("0x")).map_err(|_| "a bad id".to_string())?;
    let at = |l: &Log, a: &str| hx(&l.address) == a;
    if w.contract == ARB_OUTBOX {
        let executed: Vec<&Log> = logs
            .iter()
            .filter(|l| {
                at(l, ARB_OUTBOX) && l.topics.len() == 4 && is(&l.topics[0], OUTBOX_EXECUTED)
            })
            .collect();
        let mine: Vec<&&Log> = executed
            .iter()
            .filter(|l| word(&l.data, 0) == Some(id.as_slice()))
            .collect();
        let [e] = mine.as_slice() else {
            return Err(format!(
                "the outbox executes position {} {} times in it",
                w.id,
                mine.len()
            ));
        };
        let next = executed
            .iter()
            .map(|l| l.index)
            .filter(|i| *i > e.index)
            .min()
            .unwrap_or(u32::MAX);
        let paid: Vec<u32> = logs
            .iter()
            .filter(|l| {
                at(l, ARB_BRIDGE)
                    && l.index > e.index
                    && l.index < next
                    && l.topics.len() == 3
                    && is(&l.topics[0], BRIDGE_CALL_TRIGGERED)
                    && addr(&l.topics[1]).map(|a| hx(&a)).as_deref() == Some(ARB_OUTBOX)
                    && addr(&l.topics[2]).map(|a| hx(&a)).as_deref() == Some(recipient)
                    && word(&l.data, 0).and_then(num) == Some(amount)
            })
            .map(|l| l.index)
            .collect();
        return match paid.as_slice() {
            [i] => Ok(*i),
            _ => Err("the bridge's call does not pay the withdrawal's recipient and amount".into()),
        };
    }
    let Some((_, portal, messenger, bridge)) = OP_STACK.iter().find(|(_, p, ..)| *p == w.contract)
    else {
        return Err(format!(
            "{} is not a portal or outbox the verifier knows",
            w.contract
        ));
    };
    let finalized: Vec<&Log> = logs
        .iter()
        .filter(|l| at(l, portal) && l.topics.len() == 2 && is(&l.topics[0], WITHDRAWAL_FINALIZED))
        .collect();
    let mine: Vec<&&Log> = finalized
        .iter()
        .filter(|l| l.topics[1].as_slice() == id.as_slice())
        .collect();
    let [e] = mine.as_slice() else {
        return Err(format!(
            "the portal finalizes withdrawal {} {} times in it",
            w.id,
            mine.len()
        ));
    };
    if word(&e.data, 0).and_then(num) != Some(1) {
        return Err("the portal's call failed".into());
    }
    let Some(message) = &w.message else {
        return Ok(e.index);
    };
    let message = hex::decode(message.trim_start_matches("0x"))
        .map_err(|_| "a bad message hash".to_string())?;
    let previous = finalized
        .iter()
        .map(|l| l.index)
        .filter(|i| *i < e.index)
        .max();
    let window: Vec<&Log> = logs
        .iter()
        .filter(|l| l.index < e.index && previous.is_none_or(|p| l.index > p))
        .collect();
    let relayed = window.iter().any(|l| {
        at(l, messenger)
            && l.topics.len() == 2
            && is(&l.topics[0], RELAYED_MESSAGE)
            && l.topics[1].as_slice() == message.as_slice()
    });
    if !relayed {
        return Err("Ethereum's messenger does not relay the withdrawal's message".into());
    }
    let paid: Vec<u32> = window
        .iter()
        .filter(|l| {
            at(l, bridge)
                && l.topics.len() == 3
                && is(&l.topics[0], ETH_BRIDGE_FINALIZED)
                && addr(&l.topics[1]).map(|a| hx(&a)).as_deref() == Some(depositor)
                && addr(&l.topics[2]).map(|a| hx(&a)).as_deref() == Some(recipient)
                && word(&l.data, 0).and_then(num) == Some(amount)
        })
        .map(|l| l.index)
        .collect();
    match paid.as_slice() {
        [i] => Ok(*i),
        _ => Err("Ethereum's standard bridge records no single payment of the withdrawal".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sig() {
        let k = |s: &str| hex::encode(Keccak256::digest(s.as_bytes()));
        for (h, s) in [
            (
                ETH_BRIDGE_INITIATED,
                "ETHBridgeInitiated(address,address,uint256,bytes)",
            ),
            (
                MESSAGE_PASSED,
                "MessagePassed(uint256,address,address,uint256,uint256,bytes,bytes32)",
            ),
            (
                L2_TO_L1_TX,
                "L2ToL1Tx(address,address,uint256,uint256,uint256,uint256,uint256,uint256,bytes)",
            ),
            (WITHDRAWAL_FINALIZED, "WithdrawalFinalized(bytes32,bool)"),
            (RELAYED_MESSAGE, "RelayedMessage(bytes32)"),
            (
                ETH_BRIDGE_FINALIZED,
                "ETHBridgeFinalized(address,address,uint256,bytes)",
            ),
            (
                OUTBOX_EXECUTED,
                "OutBoxTransactionExecuted(address,address,uint256,uint256)",
            ),
            (
                BRIDGE_CALL_TRIGGERED,
                "BridgeCallTriggered(address,address,uint256,bytes)",
            ),
        ] {
            assert_eq!(h, k(s), "{s}");
        }
        assert_eq!(
            RELAY_MESSAGE,
            &k("relayMessage(uint256,address,address,uint256,uint256,bytes)")[..8]
        );
        assert_eq!(
            FINALIZE_BRIDGE_ETH,
            &k("finalizeBridgeETH(address,address,uint256,bytes)")[..8]
        );
    }
}
