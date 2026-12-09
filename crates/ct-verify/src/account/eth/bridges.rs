//! The verifier's own reading of bridge deposit events (ADR-0025), apart from the trace's
//! reader (`ct_providers::bridges`): the same rules, written again from the events' ABI, so a
//! mistake in one is caught by the other.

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
        depositor: hx(&depositor),
        recipient: hx(&recipient),
        token: token.map(|t| hx(&t)),
        remote_token: remote.map(|t| hx(&t)),
        amount,
        withdrawal: None,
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
        if msg.len() != 52 {
            return None;
        }
        let recipient: [u8; 20] = msg[..20].try_into().ok()?;
        let mut amount = [0u8; 32];
        amount.copy_from_slice(&msg[20..]);
        let amount = num(&amount)?;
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
            || num(word(md, 1)?)? != 12
            || word(md, 3)? != hash.as_slice()
        {
            return None;
        }
        let mut f = fact(l, addr(word(md, 2)?)?, recipient, None, None, amount);
        f.relay = Some(hx(&m.address));
        return Some(f);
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
    None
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
        assert_eq!(
            POLY_ERC20,
            k("LockedERC20(address,address,address,uint256)")
        );
    }
}
