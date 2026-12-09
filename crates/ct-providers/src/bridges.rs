//! Bridge deposits read from an Ethereum receipt's events (ADR-0025): OP Stack, Arbitrum and
//! Polygon PoS canonical bridges.
//!
//! Every deposit event of these bridges' signatures is read, whichever contract emitted it:
//! any contract can emit an event of the same signature, so whether the emitter is the
//! bridge is decided by the caller from the contract's label, never here. An event that does
//! not have exactly the layout of the bridge's own is not a deposit.

use ct_core::{Address, ArrivalRef, BridgeDeposit, BridgeProtocol, Chain};
use serde_json::Value;
use sha3::{Digest, Keccak256};

use crate::evm::{hex_str_u128, hex_u64, word_address};

/// OP Stack L1 standard bridge: `ETHDepositInitiated(address indexed from, address indexed
/// to, uint256 amount, bytes extraData)`.
pub(crate) const OP_ETH_DEPOSIT: &str =
    "0x35d79ab81f2b2017e19afb5c5571778877782d7a8786f5907f93b0f4702f4f23";
/// OP Stack L1 standard bridge: `ERC20DepositInitiated(address indexed l1Token, address
/// indexed l2Token, address indexed from, address to, uint256 amount, bytes extraData)`.
pub(crate) const OP_ERC20_DEPOSIT: &str =
    "0x718594027abd4eaed59f95162563e0cc6d0e8d5b86b1c7be8b1b0ac3343d0396";
/// OP Stack portal: `TransactionDeposited(address indexed from, address indexed to, uint256
/// indexed version, bytes opaqueData)`.
pub(crate) const OP_TX_DEPOSITED: &str =
    "0xb3813568d9991fc951961fcb4c784893574240a28925604d09fc577c55bb7c32";
/// The L2 cross-domain messenger every OP Stack chain has at this address: a portal deposit
/// to it relays a standard-bridge message (the bridge's own event records the deposit).
pub(crate) const OP_L2_MESSENGER: &str = "0x4200000000000000000000000000000000000007";
/// The portals of the OP Stack chains this app reads (ADR-0026), from the chains' own
/// deployment records: a deposit transaction they record is created on that chain.
pub(crate) const OP_PORTALS: [(&str, Chain); 2] = [
    (
        "0xbeb5fc579115071764c7423a4f12edde41f106ed",
        Chain::Optimism,
    ),
    ("0x49048044d57e1c92a77f79988d21fa8faf74e97e", Chain::Base),
];
/// Arbitrum One's bridge (the delayed inbox's `MessageDelivered`) and the chain's id.
pub(crate) const ARB_ONE_BRIDGE: &str = "0x8315177ab297ba92a06054ce80a67ed4dbd7ed3a";
pub(crate) const ARB_ONE_CHAIN_ID: u64 = 42_161;
/// OP Stack deposit transactions' type, and Arbitrum ether deposits'.
const OP_DEPOSIT_TX_TYPE: u8 = 0x7e;
const ARB_DEPOSIT_TX_TYPE: u8 = 0x64;
/// Arbitrum token gateways: `DepositInitiated(address l1Token, address indexed _from,
/// address indexed _to, uint256 indexed _sequenceNumber, uint256 _amount)`.
pub(crate) const ARB_DEPOSIT: &str =
    "0xb8910b9960c443aac3240b98585384e3a6f109fbf6969e264c3f183d69aba7e1";
/// Arbitrum inbox: `InboxMessageDelivered(uint256 indexed messageNum, bytes data)`.
pub(crate) const ARB_INBOX_MESSAGE: &str =
    "0xff64905f73a67fb594e0f940a8075a860db489ad991e032f48c81123eb52d60b";
/// Arbitrum bridge: `MessageDelivered(uint256 indexed messageIndex, bytes32 indexed
/// beforeInboxAcc, address inbox, uint8 kind, address sender, bytes32 messageDataHash,
/// uint256 baseFeeL1, uint64 timestamp)`.
pub(crate) const ARB_MESSAGE_DELIVERED: &str =
    "0x5e3c1311ea442664e8b1611bfabef659120ea7a0a2cfc0667700bebc69cbffe1";
/// Arbitrum's message kind for an ether deposit (`L1MessageType_ethDeposit`).
pub(crate) const ARB_KIND_ETH_DEPOSIT: u128 = 12;
/// Polygon PoS ether predicate: `LockedEther(address indexed depositor, address indexed
/// depositReceiver, uint256 amount)`.
pub(crate) const POLYGON_LOCKED_ETHER: &str =
    "0x3e799b2d61372379e767ef8f04d65089179b7a6f63f9be3065806456c7309f1b";
/// Polygon PoS ERC-20 predicate: `LockedERC20(address indexed depositor, address indexed
/// depositReceiver, address indexed rootToken, uint256 amount)`.
pub(crate) const POLYGON_LOCKED_ERC20: &str =
    "0x9b217a401a5ddf7c4d474074aff9958a18d48690d77cc2151c4706aa7348b401";

pub(crate) fn topics(log: &Value) -> Vec<&str> {
    log["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The data's 32-byte words (`None` unless whole words of hex).
pub(crate) fn words(log: &Value) -> Option<Vec<String>> {
    let d = log["data"].as_str()?.strip_prefix("0x")?;
    if d.len() % 64 != 0 || !d.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(
        (0..d.len() / 64)
            .map(|i| format!("0x{}", &d[i * 64..i * 64 + 64]).to_ascii_lowercase())
            .collect(),
    )
}

pub(crate) fn data_bytes(log: &Value) -> Option<Vec<u8>> {
    hex::decode(log["data"].as_str()?.strip_prefix("0x")?).ok()
}

pub(crate) fn word_u128(w: &str) -> Option<u128> {
    hex_str_u128(w)
}

pub(crate) fn hex_address(a: &Address) -> String {
    a.as_str().to_ascii_lowercase()
}

/// The `bytes` value an event's data holds as its only dynamic field at word `at` (its
/// offset), checked to end within the data.
pub(crate) fn dynamic_bytes(data: &[u8], at: usize) -> Option<&[u8]> {
    let word = |i: usize| data.get(i..i + 32);
    let small = |w: &[u8]| -> Option<usize> {
        w[..24]
            .iter()
            .all(|b| *b == 0)
            .then(|| u64::from_be_bytes(w[24..].try_into().expect("8 bytes")) as usize)
    };
    let offset = small(word(at * 32)?)?;
    let len = small(word(offset)?)?;
    data.get(offset + 32..offset.checked_add(32)?.checked_add(len)?)
}

pub(crate) fn u128_of(b: &[u8]) -> Option<u128> {
    if b.len() != 32 || b[..16].iter().any(|x| *x != 0) {
        return None;
    }
    Some(u128::from_be_bytes(b[16..].try_into().expect("16 bytes")))
}

/// Every bridge deposit the receipt's logs record, in log order. Removed logs are skipped.
pub fn bridge_deposits(logs: &[Value]) -> Vec<BridgeDeposit> {
    let live: Vec<&Value> = logs
        .iter()
        .filter(|l| l["removed"].as_bool() != Some(true))
        .collect();
    let mut out = Vec::new();
    for l in &live {
        if let Some(mut d) = deposit(l, &live) {
            d.arrival = arrival(l, &d, &live);
            out.push(d);
        }
    }
    out
}

// ---- the transaction a deposit creates on the other chain (ADR-0026) ----------------------

pub(crate) fn keccak(b: &[u8]) -> [u8; 32] {
    Keccak256::digest(b).into()
}

pub(crate) fn hex32(b: &[u8; 32]) -> String {
    format!("0x{}", hex::encode(b))
}

/// RLP: a byte string.
fn rlp_bytes(b: &[u8]) -> Vec<u8> {
    if b.len() == 1 && b[0] < 0x80 {
        return b.to_vec();
    }
    let mut out = rlp_len(b.len(), 0x80);
    out.extend_from_slice(b);
    out
}

/// RLP: an unsigned integer (big-endian, no leading zeros; zero is the empty string).
fn rlp_uint(b: &[u8]) -> Vec<u8> {
    let start = b.iter().position(|x| *x != 0).unwrap_or(b.len());
    rlp_bytes(&b[start..])
}

/// RLP: a list of encoded items.
fn rlp_list(items: &[Vec<u8>]) -> Vec<u8> {
    let payload: Vec<u8> = items.concat();
    let mut out = rlp_len(payload.len(), 0xc0);
    out.extend(payload);
    out
}

fn rlp_len(len: usize, offset: u8) -> Vec<u8> {
    if len <= 55 {
        return vec![offset + len as u8];
    }
    let be = (len as u64).to_be_bytes();
    let start = be.iter().position(|x| *x != 0).unwrap_or(7);
    let mut out = vec![offset + 55 + (8 - start) as u8];
    out.extend_from_slice(&be[start..]);
    out
}

pub(crate) fn bytes20(word: &str) -> Option<Vec<u8>> {
    let b = hex::decode(word.strip_prefix("0x")?).ok()?;
    match b.len() {
        20 => Some(b),
        32 if b[..12].iter().all(|x| *x == 0) => Some(b[12..].to_vec()),
        _ => None,
    }
}

fn bytes32(v: &Value) -> Option<[u8; 32]> {
    hex::decode(v.as_str()?.strip_prefix("0x")?)
        .ok()?
        .try_into()
        .ok()
}

/// The OP Stack deposit transaction a portal's `TransactionDeposited` creates, and the chain
/// of that portal: type `0x7e`, RLP of (source hash, from, to, mint, value, gas, is system
/// transaction (false), data). The source hash of a user deposit is
/// keccak256(0 ‖ keccak256(Ethereum block hash ‖ log index)).
pub(crate) fn op_deposit_tx(l: &Value) -> Option<ArrivalRef> {
    let portal = l["address"].as_str()?.to_ascii_lowercase();
    let chain = OP_PORTALS.iter().find(|(a, _)| *a == portal)?.1;
    let t = topics(l);
    if t.len() != 4 || !t[0].eq_ignore_ascii_case(OP_TX_DEPOSITED) || word_u128(t[3]) != Some(0) {
        return None;
    }
    let block_hash = bytes32(&l["blockHash"])?;
    let log_index = hex_u64(&l["logIndex"])?;
    let mut inner = block_hash.to_vec();
    inner.extend_from_slice(&[0u8; 24]);
    inner.extend_from_slice(&log_index.to_be_bytes());
    let mut outer = vec![0u8; 32];
    outer.extend_from_slice(&keccak(&inner));
    let source_hash = keccak(&outer);
    let data = data_bytes(l)?;
    let opaque = dynamic_bytes(&data, 0)?;
    if opaque.len() < 73 {
        return None;
    }
    let to = if opaque[72] != 0 {
        Vec::new()
    } else {
        bytes20(t[2])?
    };
    let fields = vec![
        rlp_bytes(&source_hash),
        rlp_bytes(&bytes20(t[1])?),
        rlp_bytes(&to),
        rlp_uint(&opaque[0..32]),
        rlp_uint(&opaque[32..64]),
        rlp_uint(&opaque[64..72]),
        rlp_uint(&[]),
        rlp_bytes(&opaque[73..]),
    ];
    let mut tx = vec![OP_DEPOSIT_TX_TYPE];
    tx.extend(rlp_list(&fields));
    Some(ArrivalRef {
        chain,
        tx_hash: hex32(&keccak(&tx)),
    })
}

/// The Arbitrum One ether deposit transaction an inbox message creates: type `0x64`, RLP of
/// (chain id, request id (the message number), from (the sender the bridge names), to, value).
fn arb_deposit_tx(message_num: &str, d: &BridgeDeposit) -> Option<ArrivalRef> {
    let request: [u8; 32] = hex::decode(message_num.strip_prefix("0x")?)
        .ok()?
        .try_into()
        .ok()?;
    let fields = vec![
        rlp_uint(&ARB_ONE_CHAIN_ID.to_be_bytes()),
        rlp_bytes(&request),
        rlp_bytes(&bytes20(d.depositor.as_str())?),
        rlp_bytes(&bytes20(&d.recipient)?),
        rlp_uint(&d.amount.to_be_bytes()),
    ];
    let mut tx = vec![ARB_DEPOSIT_TX_TYPE];
    tx.extend(rlp_list(&fields));
    Some(ArrivalRef {
        chain: Chain::Arbitrum,
        tx_hash: hex32(&keccak(&tx)),
    })
}

/// The transaction the deposit recorded by `l` creates on the other chain, where this app
/// derives it: OP Stack, the portal's own event (a direct deposit), or for a standard-bridge
/// deposit the portal's next `TransactionDeposited` to the L2 messenger (the bridge's message;
/// what that transaction delivers is checked there, so a wrong pairing is never an arrival);
/// Arbitrum, ether deposits at Arbitrum One's inbox. `None` for anything else (Arbitrum token
/// deposits arrive by retryable tickets, not derived here; Polygon PoS is not read).
fn arrival(l: &Value, d: &BridgeDeposit, all: &[&Value]) -> Option<ArrivalRef> {
    let index = d.index as u64;
    let sig = topics(l).first()?.to_ascii_lowercase();
    match (d.protocol, sig.as_str()) {
        (BridgeProtocol::OpStack, OP_TX_DEPOSITED) => op_deposit_tx(l),
        (BridgeProtocol::OpStack, OP_ETH_DEPOSIT | OP_ERC20_DEPOSIT) => {
            let is_bridge_event = |m: &Value| {
                topics(m).first().is_some_and(|s| {
                    s.eq_ignore_ascii_case(OP_ETH_DEPOSIT)
                        || s.eq_ignore_ascii_case(OP_ERC20_DEPOSIT)
                })
            };
            let mut later: Vec<(u64, &Value)> = all
                .iter()
                .filter_map(|m| Some((hex_u64(&m["logIndex"])?, *m)))
                .filter(|(i, _)| *i > index)
                .collect();
            later.sort_by_key(|(i, _)| *i);
            for (_, m) in later {
                if is_bridge_event(m) {
                    return None;
                }
                let t = topics(m);
                if t.len() == 4
                    && t[0].eq_ignore_ascii_case(OP_TX_DEPOSITED)
                    && bytes20(t[2]).map(hex::encode).as_deref()
                        == OP_L2_MESSENGER.strip_prefix("0x")
                {
                    return op_deposit_tx(m);
                }
            }
            None
        }
        (BridgeProtocol::Arbitrum, ARB_INBOX_MESSAGE)
            if d.relay.as_ref().map(hex_address).as_deref() == Some(ARB_ONE_BRIDGE) =>
        {
            arb_deposit_tx(topics(l)[1], d)
        }
        _ => None,
    }
}

fn deposit(l: &Value, all: &[&Value]) -> Option<BridgeDeposit> {
    let t = topics(l);
    let sig = t.first()?.to_ascii_lowercase();
    let contract = Address::parse(Chain::Ethereum, l["address"].as_str()?).ok()?;
    let index = u32::try_from(hex_u64(&l["logIndex"])?).ok()?;
    let d = |protocol, depositor, recipient: Address, token, remote_token, amount| {
        Some(BridgeDeposit {
            index,
            protocol,
            contract: contract.clone(),
            relay: None,
            depositor,
            recipient: hex_address(&recipient),
            token,
            remote_token,
            amount,
            arrival: None,
            withdrawal: None,
        })
    };
    match sig.as_str() {
        OP_ETH_DEPOSIT if t.len() == 3 => {
            let w = words(l)?;
            // amount, offset of extraData, its length, …
            (w.len() >= 3).then_some(())?;
            d(
                BridgeProtocol::OpStack,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, t[2])?,
                None,
                None,
                word_u128(&w[0])?,
            )
        }
        OP_ERC20_DEPOSIT if t.len() == 4 => {
            let w = words(l)?;
            // to, amount, offset of extraData, its length, …
            (w.len() >= 4).then_some(())?;
            d(
                BridgeProtocol::OpStack,
                word_address(Chain::Ethereum, t[3])?,
                word_address(Chain::Ethereum, &w[0])?,
                Some(word_address(Chain::Ethereum, t[1])?),
                Some(hex_address(&word_address(Chain::Ethereum, t[2])?)),
                word_u128(&w[1])?,
            )
        }
        OP_TX_DEPOSITED if t.len() == 4 => {
            // Version 0 only: opaqueData = mint (32) value (32) gasLimit (8) isCreation (1)
            // data. A deposit only when everything minted goes to `to` as value, and it is
            // not a contract creation.
            if word_u128(t[3]) != Some(0) {
                return None;
            }
            let to = word_address(Chain::Ethereum, t[2])?;
            if hex_address(&to) == OP_L2_MESSENGER {
                return None;
            }
            let data = data_bytes(l)?;
            let opaque = dynamic_bytes(&data, 0)?;
            if opaque.len() < 73 {
                return None;
            }
            let mint = u128_of(&opaque[0..32])?;
            let value = u128_of(&opaque[32..64])?;
            let creation = opaque[72] != 0;
            if mint != value || value == 0 || creation {
                return None;
            }
            d(
                BridgeProtocol::OpStack,
                word_address(Chain::Ethereum, t[1])?,
                to,
                None,
                None,
                value,
            )
        }
        ARB_DEPOSIT if t.len() == 4 => {
            let w = words(l)?;
            (w.len() == 2).then_some(())?;
            d(
                BridgeProtocol::Arbitrum,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, t[2])?,
                Some(word_address(Chain::Ethereum, &w[0])?),
                None,
                word_u128(&w[1])?,
            )
        }
        ARB_INBOX_MESSAGE if t.len() == 2 => arbitrum_eth(l, &t, &contract, index, all),
        POLYGON_LOCKED_ETHER if t.len() == 3 => {
            let w = words(l)?;
            (w.len() == 1).then_some(())?;
            d(
                BridgeProtocol::PolygonPos,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, t[2])?,
                None,
                None,
                word_u128(&w[0])?,
            )
        }
        POLYGON_LOCKED_ERC20 if t.len() == 4 => {
            let w = words(l)?;
            (w.len() == 1).then_some(())?;
            d(
                BridgeProtocol::PolygonPos,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, t[2])?,
                Some(word_address(Chain::Ethereum, t[3])?),
                None,
                word_u128(&w[0])?,
            )
        }
        _ => None,
    }
}

/// An Arbitrum ether deposit: the inbox's `InboxMessageDelivered` whose message is the
/// recipient (20 bytes) and amount (32 bytes), with exactly one `MessageDelivered` of the
/// same message number naming this inbox, kind 12 (ether deposit) and the hash of that
/// message. The sender it names is the depositor.
fn arbitrum_eth(
    l: &Value,
    t: &[&str],
    inbox: &Address,
    index: u32,
    all: &[&Value],
) -> Option<BridgeDeposit> {
    let num = t[1].to_ascii_lowercase();
    let data = data_bytes(l)?;
    let msg = dynamic_bytes(&data, 0)?;
    if msg.len() != 52 {
        return None;
    }
    let recipient = format!("0x{}", hex::encode(&msg[..20]));
    let amount = u128_of(&msg[20..52])?;
    let hash = format!("0x{}", hex::encode(Keccak256::digest(msg)));
    let delivered: Vec<&&Value> = all
        .iter()
        .filter(|m| {
            let mt = topics(m);
            mt.len() == 3
                && mt[0].eq_ignore_ascii_case(ARB_MESSAGE_DELIVERED)
                && mt[1].eq_ignore_ascii_case(&num)
        })
        .collect();
    let [m] = delivered.as_slice() else {
        return None;
    };
    let w = words(m)?;
    if w.len() != 6
        || hex_address(&word_address(Chain::Ethereum, &w[0])?) != hex_address(inbox)
        || word_u128(&w[1]) != Some(ARB_KIND_ETH_DEPOSIT)
        || w[3] != hash
    {
        return None;
    }
    let relay = Address::parse(Chain::Ethereum, m["address"].as_str()?).ok()?;
    Some(BridgeDeposit {
        index,
        protocol: BridgeProtocol::Arbitrum,
        contract: inbox.clone(),
        relay: Some(relay),
        depositor: word_address(Chain::Ethereum, &w[2])?,
        recipient,
        token: None,
        remote_token: None,
        amount,
        arrival: None,
        withdrawal: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keccak(s: &str) -> String {
        format!("0x{}", hex::encode(Keccak256::digest(s.as_bytes())))
    }

    #[test]
    fn topics_are_the_events_signatures() {
        for (topic, sig) in [
            (
                OP_ETH_DEPOSIT,
                "ETHDepositInitiated(address,address,uint256,bytes)",
            ),
            (
                OP_ERC20_DEPOSIT,
                "ERC20DepositInitiated(address,address,address,address,uint256,bytes)",
            ),
            (
                OP_TX_DEPOSITED,
                "TransactionDeposited(address,address,uint256,bytes)",
            ),
            (
                ARB_DEPOSIT,
                "DepositInitiated(address,address,address,uint256,uint256)",
            ),
            (ARB_INBOX_MESSAGE, "InboxMessageDelivered(uint256,bytes)"),
            (
                ARB_MESSAGE_DELIVERED,
                "MessageDelivered(uint256,bytes32,address,uint8,address,bytes32,uint256,uint64)",
            ),
            (POLYGON_LOCKED_ETHER, "LockedEther(address,address,uint256)"),
            (
                POLYGON_LOCKED_ERC20,
                "LockedERC20(address,address,address,uint256)",
            ),
        ] {
            assert_eq!(topic, keccak(sig), "{sig}");
        }
    }
}
