//! Bridge deposits read from an Ethereum receipt's events (ADR-0025): OP Stack, Arbitrum and
//! Polygon PoS canonical bridges; Scroll, Linea, Starknet (StarkGate), Ronin and Arbitrum
//! retryable tickets carrying ether (ADR-0028); ZKsync (ADR-0030, `zksync`); Hop's L1 bridges
//! and its CCTP bridge for USDC (ADR-0031, `hop`); Synapse's bridge (ADR-0032, `synapse`);
//! Wormhole's token bridge (ADR-0033, `wormhole`, read apart: see below).
//!
//! Every deposit event of these bridges' signatures is read, whichever contract emitted it:
//! any contract can emit an event of the same signature, so whether the emitter is the
//! bridge is decided by the caller from the contract's label, never here. An event that does
//! not have exactly the layout of the bridge's own is not a deposit. Hop's events are the
//! exception: they do not name the token, which is the bridge's own, so only Hop's listed
//! bridges are read. Wormhole's records are read only from its listed core contract naming its
//! listed token bridge, and only by the reader, which needs the chain's state at the block to
//! finish them (the token's decimals, a wrapped token's address): `bridge_deposits` leaves
//! them out.

use ct_core::{Address, ArrivalRef, BridgeDeposit, BridgeProtocol, Chain, DepositFee};
use serde_json::Value;
use sha3::{Digest, Keccak256};

use crate::evm::{hex_str_u128, hex_u64, word_address};

mod hop;
mod synapse;
pub(crate) mod wormhole;
mod zksync;

pub(crate) use synapse::{IMPLEMENTATION_SLOT, SYNAPSE_IMPLEMENTATIONS};
pub use zksync::{BRIDGEHUB_GET_HYPERCHAIN, BRIDGEHUB_GET_ZK_CHAIN, ZK_BRIDGEHUB};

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
/// Arbitrum's message kind for a retryable ticket (`L1MessageType_submitRetryableTx`).
pub(crate) const ARB_KIND_RETRYABLE: u128 = 9;
/// Scroll's L1 ether gateway: `DepositETH(address indexed from, address indexed to, uint256
/// amount, bytes data)`.
pub(crate) const SCROLL_DEPOSIT_ETH: &str =
    "0x6670de856ec8bf5cb2b7e957c5dc24759716056f79d97ea5e7c939ca0ba5a675";
/// Scroll's L1 token gateways: `DepositERC20(address indexed l1Token, address indexed
/// l2Token, address indexed from, address to, uint256 amount, bytes data)`.
pub(crate) const SCROLL_DEPOSIT_ERC20: &str =
    "0x31cd3b976e4d654022bf95c68a2ce53f1d5d94afabe0454d2832208eeb40af25";
/// Linea's message service: `MessageSent(address indexed _from, address indexed _to, uint256
/// _fee, uint256 _value, uint256 _nonce, bytes _calldata, bytes32 indexed _messageHash)`.
pub(crate) const LINEA_MESSAGE_SENT: &str =
    "0xe856c2b8bd4eb0027ce32eeaf595c21b0b6b4644b326e5b7bd80a1cf8db72e6c";
/// Linea's token bridge: `BridgingInitiatedV2(address indexed sender, address indexed
/// recipient, address indexed token, uint256 amount)`.
pub(crate) const LINEA_BRIDGING_V2: &str =
    "0x8780a94875b70464f8ac6c28851501d32e7fd4ee574e4b94beb28923a3c42d9c";
/// Linea's token bridge before V2: `BridgingInitiated(address indexed sender, address
/// recipient, address indexed token, uint256 indexed amount)`.
pub(crate) const LINEA_BRIDGING_V1: &str =
    "0xde5fcf0a1aebed387067eb25655de732ccfc43fe5b5a3d91d367c26e773fcd1c";
/// StarkGate bridges: `Deposit(address indexed sender, address indexed token, uint256 amount,
/// uint256 indexed l2Recipient, uint256 nonce, uint256 fee)`.
pub(crate) const STARKGATE_DEPOSIT: &str =
    "0x5f971bd00bf3ffbca8a6d72cdd4fd92cfd4f62636161921d1e5a64f0b64ccb6d";
/// The "token" StarkGate names for ether (`StarkgateConstants.ETH`).
pub(crate) const STARKGATE_ETH: &str = "0x0000000000000000000000000000000000455448";
/// Ronin's mainchain gateway: `DepositRequested(bytes32 receiptHash, (uint256 id, uint8 kind,
/// (address addr, address tokenAddr, uint256 chainId) mainchain, (…) ronin, (uint8 erc,
/// uint256 id, uint256 quantity) info) receipt)`.
pub(crate) const RONIN_DEPOSIT: &str =
    "0xd7b25068d9dc8d00765254cfb7f5070f98d263c8d68931d937c7362fa738048b";
/// Ethereum's WETH9, which Ronin's gateway names for ether deposits, and its `Transfer`.
pub(crate) const ETH_WETH9: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
pub(crate) const ERC20_TRANSFER: &str =
    "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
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
        rlp_bytes(&bytes20(d.depositor.as_ref()?.as_str())?),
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
            if d.relay.as_ref().map(hex_address).as_deref() == Some(ARB_ONE_BRIDGE)
                && d.fee.is_empty() =>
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
            depositor: Some(depositor),
            recipient: hex_address(&recipient),
            token,
            remote_token,
            amount,
            fee: Default::default(),
            arrival: None,
            to_chain: None,
            withdrawal: None,
            swap: None,
            wormhole: None,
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
        SCROLL_DEPOSIT_ETH if t.len() == 3 => {
            let w = words(l)?;
            // amount, offset of data, its length, …
            (w.len() >= 3).then_some(())?;
            let mut x = d(
                BridgeProtocol::Scroll,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, t[2])?,
                None,
                None,
                word_u128(&w[0])?,
            )?;
            // The messenger keeps a messaging fee and refunds the rest to the depositor; the
            // event states neither.
            x.fee.unstated = true;
            Some(x)
        }
        SCROLL_DEPOSIT_ERC20 if t.len() == 4 => {
            let w = words(l)?;
            // to, amount, offset of data, its length, …
            (w.len() >= 4).then_some(())?;
            d(
                BridgeProtocol::Scroll,
                word_address(Chain::Ethereum, t[3])?,
                word_address(Chain::Ethereum, &w[0])?,
                Some(word_address(Chain::Ethereum, t[1])?),
                Some(hex_address(&word_address(Chain::Ethereum, t[2])?)),
                word_u128(&w[1])?,
            )
        }
        LINEA_MESSAGE_SENT if t.len() == 4 => {
            // fee, value, nonce, offset of calldata, its length, …: ether for `_to` only when
            // the message carries some and calls nothing (the token bridge's messages carry
            // none).
            let data = data_bytes(l)?;
            let w = words(l)?;
            (w.len() >= 5).then_some(())?;
            let (fee, value) = (word_u128(&w[0])?, word_u128(&w[1])?);
            if value == 0 || !dynamic_bytes(&data, 3)?.is_empty() {
                return None;
            }
            let mut x = d(
                BridgeProtocol::Linea,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, t[2])?,
                None,
                None,
                value,
            )?;
            x.fee.stated = (fee > 0).then_some(fee);
            Some(x)
        }
        LINEA_BRIDGING_V2 if t.len() == 4 => {
            let w = words(l)?;
            (w.len() == 1).then_some(())?;
            d(
                BridgeProtocol::Linea,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, t[2])?,
                Some(word_address(Chain::Ethereum, t[3])?),
                None,
                word_u128(&w[0])?,
            )
        }
        LINEA_BRIDGING_V1 if t.len() == 4 => {
            let w = words(l)?;
            (w.len() == 1).then_some(())?;
            d(
                BridgeProtocol::Linea,
                word_address(Chain::Ethereum, t[1])?,
                word_address(Chain::Ethereum, &w[0])?,
                Some(word_address(Chain::Ethereum, t[2])?),
                None,
                word_u128(t[3])?,
            )
        }
        STARKGATE_DEPOSIT if t.len() == 4 => {
            // amount, nonce, fee. Ether is named by StarkGate's constant and its fee is paid
            // with it; a token's fee is paid in ether, apart from the token.
            let w = words(l)?;
            (w.len() == 3).then_some(())?;
            let token = word_address(Chain::Ethereum, t[2])?;
            let ether = hex_address(&token) == STARKGATE_ETH;
            let recipient = t[3].to_ascii_lowercase();
            (recipient.len() == 66 && recipient.starts_with("0x")).then_some(())?;
            let fee = word_u128(&w[2])?;
            Some(BridgeDeposit {
                index,
                protocol: BridgeProtocol::Starknet,
                contract: contract.clone(),
                relay: None,
                depositor: Some(word_address(Chain::Ethereum, t[1])?),
                recipient,
                token: (!ether).then_some(token),
                remote_token: None,
                amount: word_u128(&w[0])?,
                fee: DepositFee {
                    stated: (ether && fee > 0).then_some(fee),
                    ..DepositFee::default()
                },
                arrival: None,
                to_chain: None,
                withdrawal: None,
                swap: None,
                wormhole: None,
            })
        }
        RONIN_DEPOSIT if t.len() == 1 => ronin(l, &contract, index, all),
        zksync::ZK_BASE_DEPOSIT | zksync::ZK_BASE_DEPOSIT_V24 => {
            zksync::base_deposit(l, &contract, index, all)
        }
        zksync::ZK_PRIORITY_REQUEST => zksync::priority_deposit(l, all),
        zksync::ZK_BRIDGE_BURN => zksync::bridge_burn(l, &contract, index, all),
        zksync::ZK_DEPOSIT_V24 => zksync::deposit_v24(l, &contract, index),
        zksync::ZK_LEGACY_DEPOSIT => zksync::legacy_deposit(l, &contract, index, all),
        hop::HOP_SENT_TO_L2 => hop::sent_to_l2(l, &contract, index),
        hop::HOP_CCTP_SENT => hop::cctp_sent(l, &contract, index, all),
        synapse::SYNAPSE_DEPOSIT | synapse::SYNAPSE_DEPOSIT_AND_SWAP => {
            synapse::token_deposit(l, &contract, index)
        }
        _ => None,
    }
}

/// A Ronin deposit: the receipt (receipt hash, id, kind, mainchain owner, ronin owner, token
/// info), all static, twelve words. Only ERC-20 deposits (kind 0, standard 0) of a non-zero
/// quantity. The gateway names WETH for ether too: it is WETH only when the receipt has
/// WETH's `Transfer` of that quantity from the depositor to the gateway.
fn ronin(l: &Value, gateway: &Address, index: u32, all: &[&Value]) -> Option<BridgeDeposit> {
    let w = words(l)?;
    (w.len() == 12).then_some(())?;
    let (kind, erc, quantity) = (word_u128(&w[2])?, word_u128(&w[9])?, word_u128(&w[11])?);
    if kind != 0 || erc != 0 || quantity == 0 {
        return None;
    }
    let depositor = word_address(Chain::Ethereum, &w[3])?;
    let token = word_address(Chain::Ethereum, &w[4])?;
    let paid_in_weth = all.iter().any(|m| {
        let mt = topics(m);
        m["address"]
            .as_str()
            .map(str::to_ascii_lowercase)
            .as_deref()
            == Some(ETH_WETH9)
            && mt.len() == 3
            && mt[0].eq_ignore_ascii_case(ERC20_TRANSFER)
            && word_address(Chain::Ethereum, mt[1]).as_ref() == Some(&depositor)
            && word_address(Chain::Ethereum, mt[2]).as_ref() == Some(gateway)
            && words(m).is_some_and(|x| x.len() == 1 && word_u128(&x[0]) == Some(quantity))
    });
    let ether = hex_address(&token) == ETH_WETH9 && !paid_in_weth;
    Some(BridgeDeposit {
        index,
        protocol: BridgeProtocol::Ronin,
        contract: gateway.clone(),
        relay: None,
        depositor: Some(depositor),
        recipient: hex_address(&word_address(Chain::Ethereum, &w[6])?),
        token: (!ether).then_some(token),
        remote_token: Some(hex_address(&word_address(Chain::Ethereum, &w[7])?)),
        amount: quantity,
        fee: DepositFee::default(),
        arrival: None,
        to_chain: None,
        withdrawal: None,
        swap: None,
        wormhole: None,
    })
}

/// Ether an Arbitrum inbox message carries: the inbox's `InboxMessageDelivered`, with exactly
/// one `MessageDelivered` of the same message number naming this inbox, the message's kind
/// and the hash of the message. The sender it names is the depositor.
/// - kind 12 (ether deposit): the message is the recipient (20 bytes) and amount (32 bytes).
/// - kind 9 (retryable ticket, ADR-0028): nine words, to, call value, deposit, submission
///   cost, excess-fee refund address, call-value refund address, gas limit, gas price, data
///   length 0 (a ticket that calls nothing: its call value is ether for `to`). The deposit
///   beyond the call value pays the ticket's submission and gas, what is unused refunded to
///   the excess-fee refund address on Arbitrum.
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
    let word = |i: usize| msg.get(i * 32..i * 32 + 32);
    let address = |i: usize| {
        let w = word(i)?;
        w[..12]
            .iter()
            .all(|b| *b == 0)
            .then(|| format!("0x{}", hex::encode(&w[12..])))
    };
    let (kind, recipient, amount, fee) = match msg.len() {
        52 => (
            ARB_KIND_ETH_DEPOSIT,
            format!("0x{}", hex::encode(&msg[..20])),
            u128_of(&msg[20..52])?,
            DepositFee::default(),
        ),
        288 if u128_of(word(8)?)? == 0 => {
            let (value, deposit) = (u128_of(word(1)?)?, u128_of(word(2)?)?);
            if value == 0 {
                return None;
            }
            let fee = DepositFee {
                stated: Some(deposit.checked_sub(value)?),
                unstated: false,
                refund_to: Some(address(4)?),
            };
            (ARB_KIND_RETRYABLE, address(0)?, value, fee)
        }
        _ => return None,
    };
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
        || word_u128(&w[1]) != Some(kind)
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
        depositor: Some(word_address(Chain::Ethereum, &w[2])?),
        recipient,
        token: None,
        remote_token: None,
        amount,
        fee,
        arrival: None,
        to_chain: None,
        withdrawal: None,
        swap: None,
        wormhole: None,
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
            (
                SCROLL_DEPOSIT_ETH,
                "DepositETH(address,address,uint256,bytes)",
            ),
            (
                SCROLL_DEPOSIT_ERC20,
                "DepositERC20(address,address,address,address,uint256,bytes)",
            ),
            (
                LINEA_MESSAGE_SENT,
                "MessageSent(address,address,uint256,uint256,uint256,bytes,bytes32)",
            ),
            (
                LINEA_BRIDGING_V2,
                "BridgingInitiatedV2(address,address,address,uint256)",
            ),
            (
                LINEA_BRIDGING_V1,
                "BridgingInitiated(address,address,address,uint256)",
            ),
            (
                STARKGATE_DEPOSIT,
                "Deposit(address,address,uint256,uint256,uint256,uint256)",
            ),
            (
                RONIN_DEPOSIT,
                "DepositRequested(bytes32,(uint256,uint8,(address,address,uint256),(address,address,uint256),(uint8,uint256,uint256)))",
            ),
            (ERC20_TRANSFER, "Transfer(address,address,uint256)"),
            (
                zksync::ZK_BASE_DEPOSIT,
                "BridgehubDepositBaseTokenInitiated(uint256,address,bytes32,uint256)",
            ),
            (
                zksync::ZK_BASE_DEPOSIT_V24,
                "BridgehubDepositBaseTokenInitiated(uint256,address,address,uint256)",
            ),
            (
                zksync::ZK_PRIORITY_REQUEST,
                "NewPriorityRequest(uint256,bytes32,uint64,(uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256[4],bytes,bytes,uint256[],bytes,bytes),bytes[])",
            ),
            (
                zksync::ZK_BRIDGE_BURN,
                "BridgeBurn(uint256,bytes32,address,address,uint256)",
            ),
            (
                zksync::ZK_DEPOSIT_V24,
                "BridgehubDepositInitiated(uint256,bytes32,address,address,address,uint256)",
            ),
            (
                zksync::ZK_LEGACY_DEPOSIT,
                "DepositInitiated(bytes32,address,address,address,uint256)",
            ),
            (
                hop::HOP_SENT_TO_L2,
                "TransferSentToL2(uint256,address,uint256,uint256,uint256,address,uint256)",
            ),
            (
                hop::HOP_CCTP_SENT,
                "CCTPTransferSent(uint64,uint256,address,uint256,uint256)",
            ),
            (
                hop::DEPOSIT_FOR_BURN,
                "DepositForBurn(uint64,address,uint256,address,bytes32,uint32,bytes32,bytes32)",
            ),
            (
                synapse::SYNAPSE_DEPOSIT,
                "TokenDeposit(address,uint256,address,uint256)",
            ),
            (
                synapse::SYNAPSE_DEPOSIT_AND_SWAP,
                "TokenDepositAndSwap(address,uint256,address,uint256,uint8,uint8,uint256,uint256)",
            ),
        ] {
            assert_eq!(topic, keccak(sig), "{sig}");
        }
        for (selector, sig) in [
            (BRIDGEHUB_GET_ZK_CHAIN, "getZKChain(uint256)"),
            (BRIDGEHUB_GET_HYPERCHAIN, "getHyperchain(uint256)"),
        ] {
            assert_eq!(selector, &keccak(sig)[..10], "{sig}");
        }
    }

    #[test]
    fn zksync_asset_ids_are_of_ethereum_tokens() {
        for (token, id) in [
            (zksync::ZK_ETH_TOKEN, zksync::ZK_ETH_ASSET),
            (
                "0xdac17f958d2ee523a2206206994597c13d831ec7",
                "0xdde1b8f84d54bbaba65c196655baa8458cbb20c0d62f6b8ae4ff5e801456e6bd",
            ),
            (
                "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48",
                "0x79272c08dbfbb367e07f7607be00657ae4a9c15ba0b08b12aa00fb77a0a4aa83",
            ),
        ] {
            assert_eq!(zksync::token_asset_id(&bytes20(token).unwrap()), id);
        }
    }
}
