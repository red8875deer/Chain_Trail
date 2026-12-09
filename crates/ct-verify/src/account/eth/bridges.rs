//! The verifier's own reading of bridge deposit events (ADR-0025, ADR-0028; ZKsync's in
//! `zksync`, ADR-0030; Hop's in `hop`, ADR-0031; Synapse's in `synapse`, ADR-0032), apart from the trace's reader (`ct_providers::bridges`): the same rules,
//! written again from the events' ABI, so a mistake in one is caught by the other.

use serde_json::Value;
use sha3::{Digest, Keccak256};

use super::super::facts::DepositFact;

/// keccak256 of each event's signature; `sig` checks them in the tests.
const OP_ETH: &str = "35d79ab81f2b2017e19afb5c5571778877782d7a8786f5907f93b0f4702f4f23";
const OP_ERC20: &str = "718594027abd4eaed59f95162563e0cc6d0e8d5b86b1c7be8b1b0ac3343d0396";
const OP_PORTAL: &str = "b3813568d9991fc951961fcb4c784893574240a28925604d09fc577c55bb7c32";
const ARB_GATEWAY: &str = "b8910b9960c443aac3240b98585384e3a6f109fbf6969e264c3f183d69aba7e1";
const ARB_INBOX: &str = "ff64905f73a67fb594e0f940a8075a860db489ad991e032f48c81123eb52d60b";
const ARB_BRIDGE: &str = "5e3c1311ea442664e8b1611bfabef659120ea7a0a2cfc0667700bebc69cbffe1";
const POLY_ETH: &str = "3e799b2d61372379e767ef8f04d65089179b7a6f63f9be3065806456c7309f1b";
const POLY_ERC20: &str = "9b217a401a5ddf7c4d474074aff9958a18d48690d77cc2151c4706aa7348b401";
// ADR-0028.
const SCROLL_ETH: &str = "6670de856ec8bf5cb2b7e957c5dc24759716056f79d97ea5e7c939ca0ba5a675";
const SCROLL_ERC20: &str = "31cd3b976e4d654022bf95c68a2ce53f1d5d94afabe0454d2832208eeb40af25";
const LINEA_MSG: &str = "e856c2b8bd4eb0027ce32eeaf595c21b0b6b4644b326e5b7bd80a1cf8db72e6c";
const LINEA_V2: &str = "8780a94875b70464f8ac6c28851501d32e7fd4ee574e4b94beb28923a3c42d9c";
const LINEA_V1: &str = "de5fcf0a1aebed387067eb25655de732ccfc43fe5b5a3d91d367c26e773fcd1c";
const STARKGATE: &str = "5f971bd00bf3ffbca8a6d72cdd4fd92cfd4f62636161921d1e5a64f0b64ccb6d";
const RONIN: &str = "d7b25068d9dc8d00765254cfb7f5070f98d263c8d68931d937c7362fa738048b";
const TRANSFER: &str = "ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
/// StarkGate's name for ether (`0x455448`, "ETH").
const STARKGATE_ETHER: [u8; 20] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x45, 0x54, 0x48,
];
/// Ethereum's WETH9.
const WETH9: [u8; 20] = [
    0xc0, 0x2a, 0xaa, 0x39, 0xb2, 0x23, 0xfe, 0x8d, 0x0a, 0x0e, 0x5c, 0x4f, 0x27, 0xea, 0xd9, 0x08,
    0x3c, 0x75, 0x6c, 0xc2,
];
/// OP Stack's L2 cross-domain messenger: portal deposits to it relay bridge messages.
const L2_MESSENGER: [u8; 20] = [
    0x42, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x07,
];

/// One log as bytes: emitter, topics (32 bytes each), data, log index.
pub(super) struct Log {
    pub(super) address: [u8; 20],
    pub(super) topics: Vec<[u8; 32]>,
    pub(super) data: Vec<u8>,
    pub(super) index: u32,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    hex::decode(s.strip_prefix("0x")?).ok()
}

pub(super) fn parse(l: &Value) -> Option<Log> {
    if l["removed"] == true {
        return None;
    }
    Some(Log {
        address: unhex(l["address"].as_str()?)?.try_into().ok()?,
        topics: l["topics"]
            .as_array()?
            .iter()
            .map(|t| unhex(t.as_str()?)?.try_into().ok())
            .collect::<Option<_>>()?,
        data: unhex(l["data"].as_str()?)?,
        index: u32::try_from(super::super::facts::hex_u128(l["logIndex"].as_str()?)?).ok()?,
    })
}

pub(super) fn is(topic: &[u8; 32], sig: &str) -> bool {
    hex::encode(topic) == sig
}

/// An address held right-aligned in a 32-byte word (the rest zero).
pub(super) fn addr(w: &[u8]) -> Option<[u8; 20]> {
    (w.len() == 32 && w[..12].iter().all(|b| *b == 0)).then(|| w[12..].try_into().expect("20"))
}

/// A number in a 32-byte word that fits 128 bits.
pub(super) fn num(w: &[u8]) -> Option<u128> {
    (w.len() == 32 && w[..16].iter().all(|b| *b == 0))
        .then(|| u128::from_be_bytes(w[16..].try_into().expect("16")))
}

/// A 32-byte word as a decimal string (any 256-bit value): long division of its bytes by ten.
pub(super) fn decimal(w: &[u8]) -> Option<String> {
    if w.len() != 32 {
        return None;
    }
    let mut n = w.to_vec();
    let mut digits = String::new();
    loop {
        let mut rem = 0u16;
        for b in n.iter_mut() {
            let cur = (rem << 8) | u16::from(*b);
            *b = (cur / 10) as u8;
            rem = cur % 10;
        }
        digits.insert(0, char::from(b'0' + rem as u8));
        if n.iter().all(|b| *b == 0) {
            return Some(digits);
        }
    }
}

pub(super) fn word(d: &[u8], i: usize) -> Option<&[u8]> {
    d.get(i * 32..i * 32 + 32)
}

/// The `bytes` whose offset is in word `i`.
pub(super) fn bytes_at(d: &[u8], i: usize) -> Option<&[u8]> {
    let off = usize::try_from(num(word(d, i)?)?).ok()?;
    let len = usize::try_from(num(d.get(off..off + 32)?)?).ok()?;
    d.get(off + 32..off + 32 + len)
}

pub(super) fn hx(a: &[u8]) -> String {
    format!("0x{}", hex::encode(a))
}

fn fact(
    l: &Log,
    depositor: [u8; 20],
    recipient: [u8; 20],
    token: Option<[u8; 20]>,
    remote: Option<[u8; 20]>,
    amount: u128,
) -> DepositFact {
    DepositFact {
        index: l.index,
        contract: hx(&l.address),
        relay: None,
        depositor: Some(hx(&depositor)),
        recipient: hx(&recipient),
        token: token.map(|t| hx(&t)),
        remote_token: remote.map(|t| hx(&t)),
        amount,
        fee: None,
        fee_unstated: false,
        refund_to: None,
        withdrawal: None,
        chain_id: None,
        chain_contract: None,
        asks_swap: false,
        swap: None,
        wormhole_numbering: false,
        wormhole: None,
    }
}

/// The bridge deposits a successful transaction's receipt logs record.
pub(crate) fn deposits(logs: &[Value]) -> Vec<DepositFact> {
    let logs: Vec<Log> = logs.iter().filter_map(parse).collect();
    logs.iter().filter_map(|l| one(l, &logs)).collect()
}

fn one(l: &Log, all: &[Log]) -> Option<DepositFact> {
    let t = &l.topics;
    let d = &l.data;
    let sig = t.first()?;
    let topic_addr = |i: usize| addr(&t[i]);
    if is(sig, OP_ETH) && t.len() == 3 && d.len() >= 96 {
        return Some(fact(
            l,
            topic_addr(1)?,
            topic_addr(2)?,
            None,
            None,
            num(word(d, 0)?)?,
        ));
    }
    if is(sig, OP_ERC20) && t.len() == 4 && d.len() >= 128 {
        let to = addr(word(d, 0)?)?;
        return Some(fact(
            l,
            topic_addr(3)?,
            to,
            Some(topic_addr(1)?),
            Some(topic_addr(2)?),
            num(word(d, 1)?)?,
        ));
    }
    if is(sig, OP_PORTAL) && t.len() == 4 && num(&t[3]) == Some(0) {
        let to = topic_addr(2)?;
        if to == L2_MESSENGER {
            return None;
        }
        let o = bytes_at(d, 0)?;
        if o.len() < 73 {
            return None;
        }
        let (mint, value) = (num(&o[..32])?, num(&o[32..64])?);
        if mint != value || value == 0 || o[72] != 0 {
            return None;
        }
        return Some(fact(l, topic_addr(1)?, to, None, None, value));
    }
    if is(sig, ARB_GATEWAY) && t.len() == 4 && d.len() == 64 {
        return Some(fact(
            l,
            topic_addr(1)?,
            topic_addr(2)?,
            Some(addr(word(d, 0)?)?),
            None,
            num(word(d, 1)?)?,
        ));
    }
    if is(sig, ARB_INBOX) && t.len() == 2 {
        let msg = bytes_at(d, 0)?;
        // An ether deposit (kind 12): recipient, amount. A retryable ticket (kind 9) that
        // calls nothing: to, call value, deposit, submission cost, two refund addresses, gas
        // limit, gas price, data length 0.
        let (kind, recipient, amount, fee, refund) = match msg.len() {
            52 => {
                let mut amount = [0u8; 32];
                amount.copy_from_slice(&msg[20..]);
                (12, msg[..20].try_into().ok()?, num(&amount)?, None, None)
            }
            288 => {
                if num(word(msg, 8)?)? != 0 {
                    return None;
                }
                let value = num(word(msg, 1)?)?;
                let deposit = num(word(msg, 2)?)?;
                if value == 0 || deposit < value {
                    return None;
                }
                (
                    9,
                    addr(word(msg, 0)?)?,
                    value,
                    Some(deposit - value),
                    Some(hx(&addr(word(msg, 4)?)?)),
                )
            }
            _ => return None,
        };
        let recipient: [u8; 20] = recipient;
        let hash: [u8; 32] = Keccak256::digest(msg).into();
        let mut found = all
            .iter()
            .filter(|m| m.topics.len() == 3 && is(&m.topics[0], ARB_BRIDGE) && m.topics[1] == t[1]);
        let m = found.next()?;
        if found.next().is_some() || m.data.len() != 192 {
            return None;
        }
        let md = &m.data;
        if addr(word(md, 0)?)? != l.address
            || num(word(md, 1)?)? != kind
            || word(md, 3)? != hash.as_slice()
        {
            return None;
        }
        let mut f = fact(l, addr(word(md, 2)?)?, recipient, None, None, amount);
        f.relay = Some(hx(&m.address));
        f.fee = fee;
        f.refund_to = refund;
        return Some(f);
    }
    if is(sig, SCROLL_ETH) && t.len() == 3 && d.len() >= 96 {
        let mut f = fact(
            l,
            topic_addr(1)?,
            topic_addr(2)?,
            None,
            None,
            num(word(d, 0)?)?,
        );
        f.fee_unstated = true;
        return Some(f);
    }
    if is(sig, SCROLL_ERC20) && t.len() == 4 && d.len() >= 128 {
        return Some(fact(
            l,
            topic_addr(3)?,
            addr(word(d, 0)?)?,
            Some(topic_addr(1)?),
            Some(topic_addr(2)?),
            num(word(d, 1)?)?,
        ));
    }
    if is(sig, LINEA_MSG) && t.len() == 4 && d.len() >= 160 {
        let (fee, value) = (num(word(d, 0)?)?, num(word(d, 1)?)?);
        if value == 0 || !bytes_at(d, 3)?.is_empty() {
            return None;
        }
        let mut f = fact(l, topic_addr(1)?, topic_addr(2)?, None, None, value);
        f.fee = (fee != 0).then_some(fee);
        return Some(f);
    }
    if is(sig, LINEA_V2) && t.len() == 4 && d.len() == 32 {
        return Some(fact(
            l,
            topic_addr(1)?,
            topic_addr(2)?,
            Some(topic_addr(3)?),
            None,
            num(d)?,
        ));
    }
    if is(sig, LINEA_V1) && t.len() == 4 && d.len() == 32 {
        return Some(fact(
            l,
            topic_addr(1)?,
            addr(d)?,
            Some(topic_addr(2)?),
            None,
            num(&t[3])?,
        ));
    }
    if is(sig, STARKGATE) && t.len() == 4 && d.len() == 96 {
        let token = topic_addr(2)?;
        let ether = token == STARKGATE_ETHER;
        let fee = num(word(d, 2)?)?;
        let mut f = fact(
            l,
            topic_addr(1)?,
            [0; 20],
            (!ether).then_some(token),
            None,
            num(word(d, 0)?)?,
        );
        // A Starknet account: the whole 32-byte word.
        f.recipient = hx(&t[3]);
        f.fee = (ether && fee != 0).then_some(fee);
        return Some(f);
    }
    if is(sig, RONIN) && t.len() == 1 && d.len() == 384 {
        // receipt hash, id, kind, mainchain (owner, token, chain), ronin (owner, token,
        // chain), info (standard, id, quantity)
        let w = |i| word(d, i);
        let quantity = num(w(11)?)?;
        if num(w(2)?)? != 0 || num(w(9)?)? != 0 || quantity == 0 {
            return None;
        }
        let owner = addr(w(3)?)?;
        let token = addr(w(4)?)?;
        // Paid in WETH only if WETH moved that quantity from the owner to the gateway.
        let in_weth = all.iter().any(|m| {
            m.address == WETH9
                && m.topics.len() == 3
                && is(&m.topics[0], TRANSFER)
                && addr(&m.topics[1]) == Some(owner)
                && addr(&m.topics[2]) == Some(l.address)
                && m.data.len() == 32
                && num(&m.data) == Some(quantity)
        });
        let ether = token == WETH9 && !in_weth;
        return Some(fact(
            l,
            owner,
            addr(w(6)?)?,
            (!ether).then_some(token),
            Some(addr(w(7)?)?),
            quantity,
        ));
    }
    if is(sig, POLY_ETH) && t.len() == 3 && d.len() == 32 {
        return Some(fact(l, topic_addr(1)?, topic_addr(2)?, None, None, num(d)?));
    }
    if is(sig, POLY_ERC20) && t.len() == 4 && d.len() == 32 {
        return Some(fact(
            l,
            topic_addr(1)?,
            topic_addr(2)?,
            Some(topic_addr(3)?),
            None,
            num(d)?,
        ));
    }
    super::zksync::one(l, all)
        .or_else(|| super::hop::one(l))
        .or_else(|| super::hop::cctp(l, all))
        .or_else(|| super::synapse::one(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sig() {
        let k = |s: &str| hex::encode(Keccak256::digest(s.as_bytes()));
        assert_eq!(
            OP_ETH,
            k("ETHDepositInitiated(address,address,uint256,bytes)")
        );
        assert_eq!(
            OP_ERC20,
            k("ERC20DepositInitiated(address,address,address,address,uint256,bytes)")
        );
        assert_eq!(
            OP_PORTAL,
            k("TransactionDeposited(address,address,uint256,bytes)")
        );
        assert_eq!(
            ARB_GATEWAY,
            k("DepositInitiated(address,address,address,uint256,uint256)")
        );
        assert_eq!(ARB_INBOX, k("InboxMessageDelivered(uint256,bytes)"));
        assert_eq!(
            ARB_BRIDGE,
            k("MessageDelivered(uint256,bytes32,address,uint8,address,bytes32,uint256,uint64)")
        );
        assert_eq!(POLY_ETH, k("LockedEther(address,address,uint256)"));
        assert_eq!(SCROLL_ETH, k("DepositETH(address,address,uint256,bytes)"));
        assert_eq!(
            SCROLL_ERC20,
            k("DepositERC20(address,address,address,address,uint256,bytes)")
        );
        assert_eq!(
            LINEA_MSG,
            k("MessageSent(address,address,uint256,uint256,uint256,bytes,bytes32)")
        );
        assert_eq!(
            LINEA_V2,
            k("BridgingInitiatedV2(address,address,address,uint256)")
        );
        assert_eq!(
            LINEA_V1,
            k("BridgingInitiated(address,address,address,uint256)")
        );
        assert_eq!(
            STARKGATE,
            k("Deposit(address,address,uint256,uint256,uint256,uint256)")
        );
        assert_eq!(
            RONIN,
            k(
                "DepositRequested(bytes32,(uint256,uint8,(address,address,uint256),(address,address,uint256),(uint8,uint256,uint256)))"
            )
        );
        assert_eq!(TRANSFER, k("Transfer(address,address,uint256)"));
        assert_eq!(
            POLY_ERC20,
            k("LockedERC20(address,address,address,uint256)")
        );
    }
}
