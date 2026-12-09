//! The verifier's own reading of Wormhole's token bridge (ADR-0033), apart from the trace's
//! reader (`ct_providers::bridges::wormhole` and its confirmation in `ct_providers::alchemy`):
//! the core contract's `LogMessagePublished` and the token bridge's `Transfer` and
//! `TransferWithPayload` payloads written again from their layouts, and every value a record
//! depends on asked of this source's own node: both proxies' implementation slots before the
//! block and after it, the token bridge's `chainId()` (which of the record's tokens are
//! Ethereum's own), a wrapped token's address by the bridge's `wrappedAsset`, the token's
//! `decimals()` before the block and after it, and the core's `messageFee()` likewise.

use ct_providers::Result;
use serde_json::{Value, json};
use sha3::{Digest, Keccak256};

use super::super::facts::{DepositFact, WormholeFact};
use super::EthRpc;
use super::bridges::{Log, addr, hx, is, num, parse, word};
use super::synapse::SLOT;

/// keccak256 of `LogMessagePublished(address,uint64,uint32,bytes,uint8)`.
const PUBLISHED: &str = "6eb224fb001ed210e379b335e35efe88672a8ce935d981a6896b27ffdf52a3b2";
/// keccak256 of `Transfer(address,address,uint256)`.
const TRANSFER: &str = "ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
/// Wormhole's core contract and token bridge on Ethereum (their proxies), as Wormhole's SDK
/// lists them.
const CORE: &str = "98f3c9e6e3face36baad05fe09d375ef1464288b";
const TOKEN_BRIDGE: &str = "3ee18b2214aff97000d974cf647e7c347e8fa585";
/// WETH9, which the token bridge wraps ether into.
const WETH9: &str = "c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
/// First four bytes of keccak256 of `chainId()`, `wrappedAsset(uint16,bytes32)`,
/// `decimals()` and `messageFee()`.
const CHAIN_ID: &str = "9a8a0592";
const WRAPPED_ASSET: &str = "1ff1e286";
const DECIMALS: &str = "313ce567";
const MESSAGE_FEE: &str = "1a90a219";

/// The token bridge's implementations whose source was checked (ADR-0033).
const BRIDGE_CHECKED: [&str; 8] = [
    "6c4c12987303b2c94b2c76c612fc5f4d2f0360f7",
    "67145cdb0d69678e9c48106f646c1b7ef69813a4",
    "91175aee6dac41b9c1f749ded077568ad93b84ca",
    "b203b2057e2f08adce8f73cc99709ffdd8edffea",
    "76364611e457b1f97cd58ffc332ddc7561a193f6",
    "fa71b241b168d2876722c6d8856d3e4f311b8c1e",
    "299b4f6066d231521d11fae8331fb1a4fe794f58",
    "381752f5458282d317d12c30d2bd4d6e1fd8841e",
];

/// The core contract's implementations whose source was checked (ADR-0033).
const CORE_CHECKED: [&str; 3] = [
    "736d2a394f7810c17b3c6fed017d5bc7d60c077d",
    "8c0041566e0bc27efe285a9e98d0b4217a46809c",
    "3c3d457f1522d3540ab3325aa5f1864e34cba9d0",
];

/// A transfer message as the core's event carries it, amounts in Wormhole's units.
#[derive(Debug, PartialEq, Eq)]
struct Message {
    index: u32,
    sequence: u64,
    with_payload: bool,
    amount: u128,
    fee: u128,
    token_chain: u16,
    token: [u8; 32],
    to: [u8; 32],
    to_chain: u16,
    from: Option<[u8; 20]>,
    payload: Option<(u64, String)>,
}

fn u16_at(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

/// The token bridge's transfer message `l` records: the listed core's event naming the listed
/// token bridge, in exactly the core's layout (sequence, nonce, the payload's offset 0x80,
/// consistency level, then the payload's length and words, nothing after), with payload 1 of
/// exactly 133 bytes or payload 3 of at least 133.
fn message(l: &Log) -> Option<Message> {
    let t = &l.topics;
    if hex::encode(l.address) != CORE || t.len() != 2 || !is(&t[0], PUBLISHED) {
        return None;
    }
    if hex::encode(addr(&t[1])?) != TOKEN_BRIDGE {
        return None;
    }
    let d = &l.data;
    let sequence = u64::try_from(num(word(d, 0)?)?).ok()?;
    u32::try_from(num(word(d, 1)?)?).ok()?;
    if num(word(d, 2)?)? != 0x80 {
        return None;
    }
    u8::try_from(num(word(d, 3)?)?).ok()?;
    let len = usize::try_from(num(word(d, 4)?)?).ok()?;
    if d.len() != 5 * 32 + len.div_ceil(32) * 32 {
        return None;
    }
    let p = &d[5 * 32..5 * 32 + len];
    let with_payload = match (p.first()?, len) {
        (1, 133) => false,
        (3, n) if n >= 133 => true,
        _ => return None,
    };
    let amount = num(&p[1..33])?;
    let (fee, from, payload) = if with_payload {
        let rest = &p[133..];
        (
            0,
            Some(addr(&p[101..133])?),
            Some((
                rest.len() as u64,
                format!("0x{}", hex::encode(Keccak256::digest(rest))),
            )),
        )
    } else {
        (num(&p[101..133])?, None, None)
    };
    // The bridge publishes no transfer of nothing and refuses a fee above the amount.
    if amount == 0 || fee > amount {
        return None;
    }
    Some(Message {
        index: l.index,
        sequence,
        with_payload,
        amount,
        fee,
        token_chain: u16_at(&p[65..67]),
        token: p[33..65].try_into().ok()?,
        to: p[67..99].try_into().ok()?,
        to_chain: u16_at(&p[99..101]),
        from,
        payload,
    })
}

/// Whether `all` burns `amount` of `token` from the token bridge exactly once after log
/// `after` (if any) and before log `before`.
fn burned(all: &[Log], token: &[u8; 20], amount: u128, after: Option<u32>, before: u32) -> bool {
    all.iter()
        .filter(|l| {
            l.index < before
                && after.is_none_or(|a| l.index > a)
                && l.address == *token
                && l.topics.len() == 3
                && is(&l.topics[0], TRANSFER)
                && addr(&l.topics[1]).is_some_and(|a| hex::encode(a) == TOKEN_BRIDGE)
                && l.topics[2] == [0; 32]
                && l.data.len() == 32
                && num(&l.data) == Some(amount)
        })
        .count()
        == 1
}

/// 10^(decimals − 8) when `decimals` is above 8, else 1.
fn scale(decimals: u8) -> Option<u128> {
    10u128.checked_pow(u32::from(decimals.saturating_sub(8)))
}

/// Whether an `eth_call`'s answer `v` is an error the called code made in the EVM: a revert
/// (code 3, "execution reverted"), or a halt as geth words it (Infura: "invalid opcode: …",
/// "invalid jump destination", "stack underflow …", "out of gas", …) or reth does (the public
/// node: "EVM error: …", "out of gas: …"). The node's own errors ("header not found", "block
/// not found", a refused request, a timeout) are not: they say nothing about the code.
fn failed_in_evm(v: &Value) -> bool {
    const HALTS: [&str; 9] = [
        "invalid opcode",
        "invalid jump destination",
        "stack underflow",
        "stack limit reached",
        "out of gas",
        "return data out of bounds",
        "write protection",
        "max call depth exceeded",
        "EVM error: ",
    ];
    v.get("error").is_some_and(|e| {
        let m = e["message"].as_str().unwrap_or_default();
        e["code"] == 3 || m.contains("execution reverted") || HALTS.iter().any(|h| m.starts_with(h))
    })
}

impl EthRpc {
    /// `data` called on `to` at `block`: the one 32-byte word answered, `None` where the called
    /// code failed in the EVM ([`failed_in_evm`]: a token's `decimals()` is any contract's code,
    /// and its failure leaves that record out) or answered anything else.
    async fn word_at(&self, to: &str, data: &str, block: u64) -> Result<Option<[u8; 32]>> {
        let call = json!({"to": format!("0x{to}"), "data": format!("0x{data}")});
        let v = self
            .rpc("eth_call", json!([call, format!("0x{block:x}")]))
            .await?;
        if failed_in_evm(&v) {
            return Ok(None);
        }
        let r = self.call_result(v, "eth_call")?;
        Ok(r.as_str()
            .and_then(|s| hex::decode(s.strip_prefix("0x")?).ok())
            .and_then(|b| b.try_into().ok()))
    }

    /// The same word from `data` on `to` before `block` and after it, if both answer it.
    async fn word_around(&self, to: &str, data: &str, block: u64) -> Result<Option<[u8; 32]>> {
        let before = self.word_at(to, data, block.saturating_sub(1)).await?;
        let after = self.word_at(to, data, block).await?;
        Ok(before.filter(|b| Some(*b) == after))
    }

    /// Whether `proxy` ran one of `checked` before `block` and after it (its EIP-1967 slot).
    async fn ran_checked(&self, proxy: &str, checked: &[&str], block: u64) -> Result<bool> {
        for at in [block.saturating_sub(1), block] {
            let params = json!([
                format!("0x{proxy}"),
                format!("0x{SLOT}"),
                format!("0x{at:x}")
            ]);
            let v = self.rpc("eth_getStorageAt", params).await?;
            let slot = self.call_result(v, "eth_getStorageAt")?;
            let word = slot
                .as_str()
                .and_then(|s| hex::decode(s.strip_prefix("0x")?).ok())
                .unwrap_or_default();
            if !addr(&word).is_some_and(|a| checked.contains(&hex::encode(a).as_str())) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The token bridge's transfer records in the receipt's `logs`, read at `block`: none where
    /// either proxy did not run a checked implementation before and after the block.
    pub(super) async fn wormhole_deposits(
        &self,
        logs: &[Value],
        block: u64,
    ) -> Result<Vec<DepositFact>> {
        let all: Vec<Log> = logs.iter().filter_map(parse).collect();
        let messages: Vec<Message> = all.iter().filter_map(message).collect();
        if messages.is_empty()
            || !self
                .ran_checked(TOKEN_BRIDGE, &BRIDGE_CHECKED, block)
                .await?
            || !self.ran_checked(CORE, &CORE_CHECKED, block).await?
        {
            return Ok(Vec::new());
        }
        // Wormhole's id of this chain, as the token bridge itself states it.
        let Some(own) = self
            .word_at(TOKEN_BRIDGE, CHAIN_ID, block)
            .await?
            .and_then(|w| num(&w))
            .and_then(|n| u16::try_from(n).ok())
        else {
            return Ok(Vec::new());
        };
        let message_fee = self
            .word_around(CORE, MESSAGE_FEE, block)
            .await?
            .and_then(|w| num(&w));
        let mut out = Vec::new();
        let mut after = None;
        for m in messages {
            let previous = after.replace(m.index);
            let token = if m.token_chain == own {
                let Some(t) = addr(&m.token) else { continue };
                t
            } else {
                let data = format!(
                    "{WRAPPED_ASSET}{:064x}{}",
                    m.token_chain,
                    hex::encode(m.token)
                );
                match self
                    .word_at(TOKEN_BRIDGE, &data, block)
                    .await?
                    .and_then(|w| addr(&w))
                {
                    Some(t) if t != [0; 20] => t,
                    _ => continue,
                }
            };
            let Some(decimals) = self
                .word_around(&hex::encode(token), DECIMALS, block)
                .await?
                .and_then(|w| num(&w))
                .and_then(|n| u8::try_from(n).ok())
            else {
                continue;
            };
            if hex::encode(token) == WETH9 && decimals != 18 {
                continue;
            }
            let Some(s) = scale(decimals) else { continue };
            let (Some(amount), Some(fee)) =
                ((m.amount - m.fee).checked_mul(s), m.fee.checked_mul(s))
            else {
                continue;
            };
            let Some(taken) = amount.checked_add(fee) else {
                continue;
            };
            if m.token_chain != own && !burned(&all, &token, taken, previous, m.index) {
                continue;
            }
            out.push(DepositFact {
                index: m.index,
                contract: format!("0x{TOKEN_BRIDGE}"),
                relay: Some(format!("0x{CORE}")),
                depositor: m.from.map(|a| hx(&a)),
                recipient: hx(&m.to),
                token: Some(hx(&token)),
                remote_token: None,
                amount,
                fee: (fee > 0).then_some(fee),
                fee_unstated: false,
                refund_to: None,
                withdrawal: None,
                chain_id: Some(u64::from(m.to_chain)),
                chain_contract: None,
                asks_swap: false,
                swap: None,
                wormhole_numbering: true,
                wormhole: Some(WormholeFact {
                    sequence: m.sequence,
                    with_payload: m.with_payload,
                    amount: m.amount,
                    fee: m.fee,
                    decimals,
                    origin: (m.token_chain != own).then(|| (m.token_chain, hx(&m.token))),
                    payload: m.payload,
                    message_fee,
                }),
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Infura's and the public node's own answers (2026-12-09): the code's failures in the EVM
    /// are told apart from the node's errors and from an answer, in both nodes' words.
    #[test]
    fn a_failure_of_the_called_code_is_told_apart_from_the_nodes() {
        let f: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/eth_call_failures.json"
        ))
        .unwrap();
        for node in ["infura", "publicnode"] {
            let failed = |case: &str| {
                let r = &f[node][case]["response"];
                assert!(r.is_object(), "{node} {case}");
                failed_in_evm(r)
            };
            for case in [
                "invalid_jump",
                "invalid_opcode",
                "out_of_gas",
                "reverted",
                "stack_underflow",
            ] {
                assert!(failed(case), "{node} {case}");
            }
            assert!(!failed("unknown_block"), "{node}");
            assert!(!failed("answered"), "{node}");
        }
        assert!(!failed_in_evm(
            &f["publicnode"]["archive_refused"]["response"]
        ));
    }

    fn w(v: u128) -> Vec<u8> {
        let mut b = vec![0u8; 32];
        b[16..].copy_from_slice(&v.to_be_bytes());
        b
    }

    fn padded(a: &str) -> [u8; 32] {
        let mut b = [0u8; 32];
        b[12..].copy_from_slice(&hex::decode(a).unwrap());
        b
    }

    /// The core's event, from `emitter` naming `sender`, carrying `payload`.
    fn log(emitter: &str, sender: &str, payload: &[u8]) -> Log {
        let mut data = [w(9), w(4), w(0x80), w(1), w(payload.len() as u128)].concat();
        data.extend_from_slice(payload);
        data.resize(5 * 32 + payload.len().div_ceil(32) * 32, 0);
        Log {
            address: hex::decode(emitter).unwrap().try_into().unwrap(),
            topics: vec![
                hex::decode(PUBLISHED).unwrap().try_into().unwrap(),
                padded(sender),
            ],
            data,
            index: 12,
        }
    }

    /// Payload 1 (fee `fee`) or, with `from`, payload 3 carrying `extra`.
    fn transfer(amount: u128, fee: u128, from: Option<&str>, extra: &[u8]) -> Vec<u8> {
        let mut p = vec![if from.is_some() { 3 } else { 1 }];
        p.extend(w(amount));
        p.extend(padded(WETH9));
        p.extend([0, 2]);
        p.extend([7; 32]);
        p.extend([0, 23]);
        match from {
            Some(f) => {
                p.extend(padded(f));
                p.extend_from_slice(extra);
            }
            None => p.extend(w(fee)),
        }
        p
    }

    #[test]
    fn sig() {
        let k = |s: &str| hex::encode(Keccak256::digest(s.as_bytes()));
        assert_eq!(
            PUBLISHED,
            k("LogMessagePublished(address,uint64,uint32,bytes,uint8)")
        );
        assert_eq!(TRANSFER, k("Transfer(address,address,uint256)"));
        for (sel, s) in [
            (CHAIN_ID, "chainId()"),
            (WRAPPED_ASSET, "wrappedAsset(uint16,bytes32)"),
            (DECIMALS, "decimals()"),
            (MESSAGE_FEE, "messageFee()"),
        ] {
            assert_eq!(sel, &k(s)[..8], "{s}");
        }
    }

    #[test]
    fn a_transfer_is_read_from_the_core_naming_the_token_bridge() {
        let m = message(&log(CORE, TOKEN_BRIDGE, &transfer(500, 20, None, &[]))).unwrap();
        assert_eq!(
            (
                m.sequence,
                m.with_payload,
                m.amount,
                m.fee,
                m.token_chain,
                m.to_chain
            ),
            (9, false, 500, 20, 2, 23)
        );
        assert_eq!(m.token, padded(WETH9));
        // Another emitter or sender: not the token bridge's.
        assert!(
            message(&log(
                TOKEN_BRIDGE,
                TOKEN_BRIDGE,
                &transfer(500, 20, None, &[])
            ))
            .is_none()
        );
        assert!(message(&log(CORE, WETH9, &transfer(500, 20, None, &[]))).is_none());
        // A fee above the amount, nothing, or another length.
        assert!(message(&log(CORE, TOKEN_BRIDGE, &transfer(500, 501, None, &[]))).is_none());
        assert!(message(&log(CORE, TOKEN_BRIDGE, &transfer(0, 0, None, &[]))).is_none());
        let mut long = transfer(500, 0, None, &[]);
        long.push(0);
        assert!(message(&log(CORE, TOKEN_BRIDGE, &long)).is_none());
    }

    #[test]
    fn a_transfer_with_payload_names_its_caller() {
        let caller = "00000000000000000000000000000000000000aa";
        let m = message(&log(
            CORE,
            TOKEN_BRIDGE,
            &transfer(500, 0, Some(caller), b"hi"),
        ))
        .unwrap();
        assert!(m.with_payload);
        assert_eq!(m.from.map(hex::encode).as_deref(), Some(caller));
        assert_eq!(
            m.payload,
            Some((2, format!("0x{}", hex::encode(Keccak256::digest(b"hi")))))
        );
        assert_eq!(m.fee, 0);
    }

    #[test]
    fn scales() {
        assert_eq!(scale(6), Some(1));
        assert_eq!(scale(8), Some(1));
        assert_eq!(scale(18), Some(10_000_000_000));
        assert_eq!(scale(255), None);
    }
}
