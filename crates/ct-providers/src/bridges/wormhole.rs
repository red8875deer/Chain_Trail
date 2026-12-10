//! Wormhole's token bridge on Ethereum (ADR-0033; `ethereum/contracts/bridge/Bridge.sol` of
//! wormhole-foundation/wormhole, and the verified sources on Sourcify of each implementation the
//! token bridge's and the core contract's proxies have run, which the reader confirms by each
//! proxy's implementation slot). The token bridge takes the funds from its caller and publishes
//! a message through Wormhole's core contract, whose `LogMessagePublished` names the token
//! bridge as its sender: that event is the record. Only the token bridge's transfer messages
//! are read: `Transfer` (payload 1), which names no depositor, and `TransferWithPayload`
//! (payload 3), which names the bridge's caller and carries bytes for the recipient contract.
//! Amounts are in Wormhole's units (at most 8 decimals); the reader scales them with the
//! token's `decimals()` at the block, and names a Wormhole-wrapped token (one from another
//! chain, which the bridge burns) by the bridge's own `wrappedAsset` at the block. Any contract
//! can publish through the core, and any contract can emit an event of the same signature: only
//! the listed core's events naming the listed token bridge are read.

use ct_core::{
    Address, BridgeDeposit, BridgeProtocol, Chain, ChainNumbering, DepositFee, ToChain,
    WormholeMessage, WormholeOrigin, WormholePayload,
};
use serde_json::Value;

use super::{ERC20_TRANSFER, dynamic_bytes, hex_address, keccak, topics, word_u128, words};
use crate::evm::{hex_u64, word_address};

/// `LogMessagePublished(address indexed sender, uint64 sequence, uint32 nonce, bytes payload,
/// uint8 consistencyLevel)`, the core contract's record of a message.
pub(crate) const LOG_MESSAGE_PUBLISHED: &str =
    "0x6eb224fb001ed210e379b335e35efe88672a8ce935d981a6896b27ffdf52a3b2";
/// Wormhole's core contract on Ethereum (its proxy), as Wormhole's SDK lists it.
pub(crate) const WORMHOLE_CORE: &str = "0x98f3c9e6e3face36baad05fe09d375ef1464288b";
/// Wormhole's token bridge on Ethereum (its proxy), as Wormhole's SDK lists it.
pub(crate) const WORMHOLE_TOKEN_BRIDGE: &str = "0x3ee18b2214aff97000d974cf647e7c347e8fa585";
/// Ethereum's id in Wormhole's own numbering: the token bridge's `chainId()`.
pub(crate) const WORMHOLE_ETHEREUM: u16 = 2;

/// The token bridge's implementations whose source was checked (verified on Sourcify; ADR-0033
/// lists what was checked in each): the transfer functions take the funds from their caller
/// (a token by one pull of an amount already cut to whole Wormhole units, or the call's ether,
/// wrapped as WETH) and then publish one message recording it; nothing else publishes a
/// transfer message. Records are read only where the proxy ran one of them.
pub(crate) const WORMHOLE_BRIDGE_IMPLEMENTATIONS: [&str; 8] = [
    "0x6c4c12987303b2c94b2c76c612fc5f4d2f0360f7",
    "0x67145cdb0d69678e9c48106f646c1b7ef69813a4",
    "0x91175aee6dac41b9c1f749ded077568ad93b84ca",
    "0xb203b2057e2f08adce8f73cc99709ffdd8edffea",
    "0x76364611e457b1f97cd58ffc332ddc7561a193f6",
    "0xfa71b241b168d2876722c6d8856d3e4f311b8c1e",
    "0x299b4f6066d231521d11fae8331fb1a4fe794f58",
    "0x381752f5458282d317d12c30d2bd4d6e1fd8841e",
];

/// The core contract's implementations whose source was checked: `publishMessage` names its
/// caller as the sender and is the only function that emits `LogMessagePublished`.
pub(crate) const WORMHOLE_CORE_IMPLEMENTATIONS: [&str; 3] = [
    "0x736d2a394f7810c17b3c6fed017d5bc7d60c077d",
    "0x8c0041566e0bc27efe285a9e98d0b4217a46809c",
    "0x3c3d457f1522d3540ab3325aa5f1864e34cba9d0",
];

/// `decimals()`, `wrappedAsset(uint16,bytes32)` and the core's `messageFee()` selectors.
pub(crate) const DECIMALS: &str = "0x313ce567";
pub(crate) const WRAPPED_ASSET: &str = "0x1ff1e286";
pub(crate) const MESSAGE_FEE: &str = "0x1a90a219";

/// A transfer message of the token bridge, as the core's event records it, before its amounts
/// are scaled to the token's base units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub index: u32,
    pub sequence: u64,
    /// 1 (`Transfer`) or 3 (`TransferWithPayload`).
    pub payload_id: u8,
    /// In Wormhole's units.
    pub amount: u128,
    /// In Wormhole's units; 0 for payload 3.
    pub fee: u128,
    pub token_chain: u16,
    pub token_address: [u8; 32],
    pub to: [u8; 32],
    pub to_chain: u16,
    /// Payload 3: the bridge's caller.
    pub from: Option<Address>,
    pub payload: Option<WormholePayload>,
}

impl Message {
    /// The token, when it is Ethereum's own (named by its address on Wormhole's chain 2).
    pub fn native_token(&self) -> Option<Address> {
        (self.token_chain == WORMHOLE_ETHEREUM)
            .then(|| address_of(&self.token_address))
            .flatten()
    }

    /// The token's home, when it is a Wormhole-wrapped token from another chain.
    pub fn origin(&self) -> Option<WormholeOrigin> {
        (self.token_chain != WORMHOLE_ETHEREUM).then(|| WormholeOrigin {
            chain: self.token_chain,
            address: format!("0x{}", hex::encode(self.token_address)),
        })
    }

    /// The record with its amounts scaled by the token's `decimals` (the token named by the
    /// caller: the native address, or the bridge's `wrappedAsset` for the origin); `None` where
    /// they do not fit.
    pub fn record(&self, token: Address, decimals: u8) -> Option<BridgeDeposit> {
        let scale = scale(decimals)?;
        let core = Address::parse(Chain::Ethereum, WORMHOLE_CORE).expect("valid address");
        let bridge = Address::parse(Chain::Ethereum, WORMHOLE_TOKEN_BRIDGE).expect("valid address");
        // WETH9 has 18 decimals: the bridge wraps ether with that fixed (ADR-0033).
        if hex_address(&token) == super::ETH_WETH9 && decimals != 18 {
            return None;
        }
        let fee = self.fee.checked_mul(scale)?;
        let amount = (self.amount - self.fee).checked_mul(scale)?;
        // Their sum, what the bridge took, must fit too.
        amount.checked_add(fee)?;
        Some(BridgeDeposit {
            index: self.index,
            protocol: if self.payload_id == 3 {
                BridgeProtocol::WormholeWithPayload
            } else {
                BridgeProtocol::Wormhole
            },
            contract: bridge,
            relay: Some(core),
            depositor: self.from.clone(),
            recipient: format!("0x{}", hex::encode(self.to)),
            token: Some(token),
            remote_token: None,
            amount,
            fee: DepositFee {
                stated: (fee > 0).then_some(fee),
                ..DepositFee::default()
            },
            arrival: None,
            withdrawal: None,
            to_chain: Some(ToChain {
                id: u64::from(self.to_chain),
                contract: None,
                numbering: ChainNumbering::Wormhole,
            }),
            swap: None,
            wormhole: Some(WormholeMessage {
                sequence: self.sequence,
                amount: self.amount,
                fee: self.fee,
                decimals,
                origin: self.origin(),
                payload: self.payload.clone(),
                message_fee: None,
            }),
        })
    }
}

/// 10^(decimals − 8) when `decimals` is above 8, else 1: how many base units one of Wormhole's
/// units is.
pub(crate) fn scale(decimals: u8) -> Option<u128> {
    10u128.checked_pow(u32::from(decimals.saturating_sub(8)))
}

/// The Ethereum address in a 32-byte word whose first 12 bytes are zero.
fn address_of(w: &[u8; 32]) -> Option<Address> {
    w[..12].iter().all(|b| *b == 0).then_some(())?;
    Address::parse(Chain::Ethereum, &format!("0x{}", hex::encode(&w[12..]))).ok()
}

fn u16_of(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn u128_of(b: &[u8]) -> Option<u128> {
    super::u128_of(b)
}

/// The token bridge's transfer message a log records, if it is one: the listed core's
/// `LogMessagePublished` naming the listed token bridge as its sender, with exactly the core's
/// layout, carrying a `Transfer` (exactly 133 bytes) or a `TransferWithPayload` (at least 133).
pub(crate) fn message(l: &Value) -> Option<Message> {
    let t = topics(l);
    if t.len() != 2
        || !t[0].eq_ignore_ascii_case(LOG_MESSAGE_PUBLISHED)
        || l["address"].as_str()?.to_ascii_lowercase() != WORMHOLE_CORE
        || word_address(Chain::Ethereum, t[1])
            .map(|a| hex_address(&a))
            .as_deref()
            != Some(WORMHOLE_TOKEN_BRIDGE)
    {
        return None;
    }
    let index = u32::try_from(hex_u64(&l["logIndex"])?).ok()?;
    let w = words(l)?;
    // sequence, nonce, offset of the payload (0x80), consistency level, length, payload words.
    if w.len() < 5 {
        return None;
    }
    let sequence = u64::try_from(word_u128(&w[0])?).ok()?;
    u32::try_from(word_u128(&w[1])?).ok()?;
    (word_u128(&w[2])? == 0x80).then_some(())?;
    u8::try_from(word_u128(&w[3])?).ok()?;
    let data = hex::decode(l["data"].as_str()?.strip_prefix("0x")?).ok()?;
    let p = dynamic_bytes(&data, 2)?;
    // Nothing after the payload's words.
    (w.len() == 5 + p.len().div_ceil(32)).then_some(())?;
    let payload_id = *p.first()?;
    match payload_id {
        1 if p.len() == 133 => {}
        3 if p.len() >= 133 => {}
        _ => return None,
    }
    let amount = u128_of(&p[1..33])?;
    let token_address: [u8; 32] = p[33..65].try_into().ok()?;
    let token_chain = u16_of(&p[65..67]);
    let to: [u8; 32] = p[67..99].try_into().ok()?;
    let to_chain = u16_of(&p[99..101]);
    let (fee, from, payload) = if payload_id == 1 {
        (u128_of(&p[101..133])?, None, None)
    } else {
        let from: [u8; 32] = p[101..133].try_into().ok()?;
        let rest = &p[133..];
        (
            0,
            Some(address_of(&from)?),
            Some(WormholePayload {
                len: rest.len() as u64,
                keccak: format!("0x{}", hex::encode(keccak(rest))),
            }),
        )
    };
    // A record of nothing moves nothing; the bridge refuses a fee above the amount.
    if amount == 0 || fee > amount {
        return None;
    }
    let m = Message {
        index,
        sequence,
        payload_id,
        amount,
        fee,
        token_chain,
        token_address,
        to,
        to_chain,
        from,
        payload,
    };
    // A token of Ethereum's own is named by its address.
    if token_chain == WORMHOLE_ETHEREUM {
        m.native_token()?;
    }
    Some(m)
}

/// Whether the receipt burns `amount` of the wrapped `token` from the token bridge exactly once
/// between the bridge's previous message (log `after`, if any) and this one (log `before`): the
/// bridge pulls a wrapped token and burns it before it publishes (ADR-0033).
pub(crate) fn burned(
    logs: &[&Value],
    token: &Address,
    amount: u128,
    after: Option<u32>,
    before: u32,
) -> bool {
    let burns = logs.iter().filter(|l| {
        let t = topics(l);
        let at = hex_u64(&l["logIndex"]).and_then(|i| u32::try_from(i).ok());
        at.is_some_and(|i| i < before && after.is_none_or(|a| i > a))
            && l["address"]
                .as_str()
                .map(str::to_ascii_lowercase)
                .as_deref()
                == Some(hex_address(token).as_str())
            && t.len() == 3
            && t[0].eq_ignore_ascii_case(ERC20_TRANSFER)
            && word_address(Chain::Ethereum, t[1])
                .map(|a| hex_address(&a))
                .as_deref()
                == Some(WORMHOLE_TOKEN_BRIDGE)
            && t[2]
                .strip_prefix("0x")
                .is_some_and(|z| z.bytes().all(|b| b == b'0'))
            && words(l).is_some_and(|w| w.len() == 1 && word_u128(&w[0]) == Some(amount))
    });
    burns.count() == 1
}

/// The token bridge's transfer messages in a receipt, in log order. Removed logs are skipped.
pub(crate) fn messages(logs: &[Value]) -> Vec<Message> {
    logs.iter()
        .filter(|l| l["removed"].as_bool() != Some(true))
        .filter_map(message)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn word(v: u128) -> String {
        format!("{v:064x}")
    }

    fn pad(addr: &str) -> String {
        format!("{}{}", "0".repeat(24), addr.trim_start_matches("0x"))
    }

    /// The core's event carrying `payload` (hex), at log `index`, from `emitter` naming
    /// `sender`.
    fn log(emitter: &str, sender: &str, payload: &str, index: u64) -> Value {
        let len = payload.len() / 2;
        let mut padded = payload.to_string();
        while !padded.len().is_multiple_of(64) {
            padded.push('0');
        }
        json!({
            "address": emitter,
            "logIndex": format!("0x{index:x}"),
            "topics": [LOG_MESSAGE_PUBLISHED, format!("0x{}", pad(sender))],
            "data": format!("0x{}{}{}{}{}{}", word(7), word(0), word(0x80), word(1), word(len as u128), padded),
        })
    }

    const USDC: &str = "a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48";
    const TO: &str = "26bd300df70657d40e14ee0e586bbd379644a71552b3881e8d8b557f742ec7ee";

    fn transfer(amount: u128, token: &str, chain: u16, fee: u128) -> String {
        format!(
            "01{}{}{chain:04x}{TO}{:04x}{}",
            word(amount),
            pad(token),
            1u16,
            word(fee)
        )
    }

    #[test]
    fn signatures() {
        let k = |s: &str| format!("0x{}", hex::encode(keccak(s.as_bytes())));
        assert_eq!(
            k("LogMessagePublished(address,uint64,uint32,bytes,uint8)"),
            LOG_MESSAGE_PUBLISHED
        );
        assert_eq!(&k("decimals()")[..10], DECIMALS);
        assert_eq!(&k("wrappedAsset(uint16,bytes32)")[..10], WRAPPED_ASSET);
        assert_eq!(&k("messageFee()")[..10], MESSAGE_FEE);
    }

    #[test]
    fn a_transfer_is_read_from_the_listed_core_and_bridge_only() {
        let p = transfer(500, USDC, 2, 20);
        let m = message(&log(WORMHOLE_CORE, WORMHOLE_TOKEN_BRIDGE, &p, 9)).unwrap();
        assert_eq!(
            (
                m.index,
                m.sequence,
                m.payload_id,
                m.amount,
                m.fee,
                m.to_chain
            ),
            (9, 7, 1, 500, 20, 1)
        );
        assert_eq!(hex_address(&m.native_token().unwrap()), format!("0x{USDC}"));
        let d = m.record(m.native_token().unwrap(), 6).unwrap();
        assert_eq!((d.amount, d.fee.stated), (480, Some(20)));
        assert_eq!(d.protocol, BridgeProtocol::Wormhole);
        assert_eq!(d.recipient, format!("0x{TO}"));
        assert_eq!(hex_address(&d.contract), WORMHOLE_TOKEN_BRIDGE);
        assert_eq!(
            d.relay.as_ref().map(hex_address).as_deref(),
            Some(WORMHOLE_CORE)
        );
        assert!(d.depositor.is_none());
        let chain = d.to_chain.unwrap();
        assert_eq!((chain.id, chain.numbering), (1, ChainNumbering::Wormhole));
        // 18 decimals: Wormhole's units are 10^10 base units.
        let d = m.record(m.native_token().unwrap(), 18).unwrap();
        assert_eq!(
            (d.amount, d.fee.stated),
            (480 * 10u128.pow(10), Some(20 * 10u128.pow(10)))
        );
        // Another emitter, another sender (any app can publish through the core).
        let other = "0x6ffd7ede62328b3af38fcd61461bbfc52f5651fe";
        assert!(message(&log(other, WORMHOLE_TOKEN_BRIDGE, &p, 9)).is_none());
        assert!(message(&log(WORMHOLE_CORE, other, &p, 9)).is_none());
        // A transfer of nothing, or a fee above the amount.
        assert!(
            message(&log(
                WORMHOLE_CORE,
                WORMHOLE_TOKEN_BRIDGE,
                &transfer(0, USDC, 2, 0),
                9
            ))
            .is_none()
        );
        assert!(
            message(&log(
                WORMHOLE_CORE,
                WORMHOLE_TOKEN_BRIDGE,
                &transfer(5, USDC, 2, 6),
                9
            ))
            .is_none()
        );
        // A transfer is exactly 133 bytes; an attestation (payload 2) is not a transfer.
        assert!(
            message(&log(
                WORMHOLE_CORE,
                WORMHOLE_TOKEN_BRIDGE,
                &format!("{p}00"),
                9
            ))
            .is_none()
        );
        assert!(
            message(&log(
                WORMHOLE_CORE,
                WORMHOLE_TOKEN_BRIDGE,
                &format!("02{}", &p[2..]),
                9
            ))
            .is_none()
        );
        // An Ethereum token whose word is not an address.
        let bad = transfer(5, &format!("01{}", "0".repeat(62)), 2, 0);
        assert!(message(&log(WORMHOLE_CORE, WORMHOLE_TOKEN_BRIDGE, &bad, 9)).is_none());
    }

    #[test]
    fn a_transfer_with_payload_names_its_caller() {
        let caller = "a8969f3f8d97b3ed89d4e2ec19b6b0cfd504b212";
        let p = format!(
            "03{}{}{:04x}{TO}{:04x}{}beef",
            word(500),
            pad(USDC),
            2u16,
            30u16,
            pad(caller)
        );
        let m = message(&log(WORMHOLE_CORE, WORMHOLE_TOKEN_BRIDGE, &p, 4)).unwrap();
        assert_eq!((m.payload_id, m.fee), (3, 0));
        assert_eq!(m.payload.as_ref().unwrap().len, 2);
        assert_eq!(
            m.payload.as_ref().unwrap().keccak,
            format!("0x{}", hex::encode(keccak(&[0xbe, 0xef])))
        );
        let d = m.record(m.native_token().unwrap(), 6).unwrap();
        assert_eq!(d.protocol, BridgeProtocol::WormholeWithPayload);
        assert_eq!(
            d.depositor.as_ref().map(hex_address),
            Some(format!("0x{caller}"))
        );
        assert_eq!(d.to_chain.unwrap().id, 30);
        // A caller's word that is not an address.
        let bad = format!("{}01{}", &p[..202], &p[204..]);
        assert!(message(&log(WORMHOLE_CORE, WORMHOLE_TOKEN_BRIDGE, &bad, 4)).is_none());
    }

    #[test]
    fn a_wrapped_token_is_named_by_its_home() {
        let home = "c6fa7af3bedbad3a3d65f36aabc97431b1bbe4c2d2f6e0e47ca60203452f5d61";
        let p = format!("01{}{home}{:04x}{TO}{:04x}{}", word(5), 1u16, 4u16, word(0));
        let m = message(&log(WORMHOLE_CORE, WORMHOLE_TOKEN_BRIDGE, &p, 4)).unwrap();
        assert!(m.native_token().is_none());
        assert_eq!(
            m.origin(),
            Some(WormholeOrigin {
                chain: 1,
                address: format!("0x{home}")
            })
        );
    }

    #[test]
    fn scales_fit_or_drop_the_record() {
        assert_eq!(scale(6), Some(1));
        assert_eq!(scale(8), Some(1));
        assert_eq!(scale(18), Some(10u128.pow(10)));
        assert_eq!(scale(255), None);
        let m = message(&log(
            WORMHOLE_CORE,
            WORMHOLE_TOKEN_BRIDGE,
            &transfer(u128::MAX, USDC, 2, 0),
            1,
        ))
        .unwrap();
        assert!(m.record(m.native_token().unwrap(), 9).is_none());
        // WETH9 has 18 decimals.
        let weth = Address::parse(Chain::Ethereum, super::super::ETH_WETH9).unwrap();
        assert!(m.record(weth, 6).is_none());
    }

    #[test]
    fn a_burn_is_found_between_messages() {
        let token = Address::parse(
            Chain::Ethereum,
            "0x1cdd2eab61112697626f7b4bb0e23da4febf7b7c",
        )
        .unwrap();
        let burn = |index: u64, amount: u128| {
            json!({
                "address": "0x1cdd2eab61112697626f7b4bb0e23da4febf7b7c",
                "logIndex": format!("0x{index:x}"),
                "topics": [ERC20_TRANSFER, format!("0x{}", pad(WORMHOLE_TOKEN_BRIDGE)), format!("0x{}", "0".repeat(64))],
                "data": format!("0x{}", word(amount)),
            })
        };
        let (a, b) = (burn(3, 50), burn(8, 50));
        let logs = [&a, &b];
        assert!(burned(&logs, &token, 50, None, 5));
        assert!(burned(&logs, &token, 50, Some(5), 9));
        assert!(!burned(&logs, &token, 50, None, 9));
        assert!(!burned(&logs, &token, 51, None, 5));
    }
}
