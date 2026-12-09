//! ZKsync deposits read from an Ethereum receipt (ADR-0030).
//!
//! Since the shared bridge (mid-2024) one set of contracts serves every chain Ethereum's
//! Bridgehub registers, and each record names the chain by id:
//! - ether into a chain whose own currency is ether: the asset router's (before it, the shared
//!   bridge's) `BridgehubDepositBaseTokenInitiated` names the chain, the depositor and what
//!   the deposit minted there; the recipient and the value it receives are in the chain's own
//!   `NewPriorityRequest`, paired by depositor and minted amount, one to one. That event's
//!   contract must be the one the Bridgehub names for the chain id, which the reader asks the
//!   Bridgehub (`ToChain::contract`); the decoder only pairs.
//! - tokens (and ether into a chain with another currency): the native token vault's
//!   `BridgeBurn` with a receiver (the shared bridge's `BridgehubDepositInitiated` before the
//!   vault). The vault names the asset by id: ether's, or keccak256(abi.encode(1, the vault's
//!   address on the chains, token)) for a token of Ethereum, which is the token of the
//!   receipt's own logs whose id it is.
//! - before the shared bridge, Era alone: its contract's `NewPriorityRequest` carrying ether
//!   without a call, and the legacy token bridge's `DepositInitiated` (which the legacy bridge
//!   still emits beside the vault's `BridgeBurn`: the vault's record is read then, once).
//!
//! As for every bridge, any contract can emit these events; whether the recording contract is
//! ZKsync's is decided by its label at matching, never here.

use ct_core::{Address, BridgeDeposit, BridgeProtocol, Chain, DepositFee, ToChain};
use serde_json::Value;

use super::{bytes20, data_bytes, hex_address, keccak, topics, u128_of, word_u128, words};
use crate::evm::{hex_u64, word_address};

/// The asset router's (since 2025): `BridgehubDepositBaseTokenInitiated(uint256 indexed
/// chainId, address indexed from, bytes32 assetId, uint256 amount)`.
pub(crate) const ZK_BASE_DEPOSIT: &str =
    "0x0f87e1ea5eb1f034a6071ef630c174063e3d48756f853efaaf4292b929298240";
/// The shared bridge's before it: `BridgehubDepositBaseTokenInitiated(uint256 indexed chainId,
/// address indexed from, address l1Token, uint256 amount)`.
pub(crate) const ZK_BASE_DEPOSIT_V24: &str =
    "0x249bc8a55d0c4a0034b9aaa6be739bec2d4466e5d859bec9566a8553c405c838";
/// A chain's contract: `NewPriorityRequest(uint256 txId, bytes32 txHash, uint64
/// expirationTimestamp, L2CanonicalTransaction transaction, bytes[] factoryDeps)`.
pub(crate) const ZK_PRIORITY_REQUEST: &str =
    "0x4531cd5795773d7101c17bdeb9f5ab7f47d7056017506f937083be5d6e77a382";
/// The native token vault's: `BridgeBurn(uint256 indexed chainId, bytes32 indexed assetId,
/// address indexed sender, address receiver, uint256 amount)`.
pub(crate) const ZK_BRIDGE_BURN: &str =
    "0x1cd02155ad1064c60598a8bd0e4e795d7e7d0a0f3c38aad04d261f1297fb2545";
/// The shared bridge's before the vault: `BridgehubDepositInitiated(uint256 indexed chainId,
/// bytes32 indexed txDataHash, address indexed from, address to, address l1Token, uint256
/// amount)`.
pub(crate) const ZK_DEPOSIT_V24: &str =
    "0x8768405a01370685449c74c293804d6c9cc216d170acdbdba50b33ed4144447f";
/// The legacy token bridge's (Era): `DepositInitiated(bytes32 indexed l2DepositTxHash,
/// address indexed from, address indexed to, address l1Token, uint256 amount)`.
pub(crate) const ZK_LEGACY_DEPOSIT: &str =
    "0xdd341179f4edc78148d894d0213a96d212af2cbaf223d19ef6d483bdd47ab81d";
/// Ether's asset id: keccak256(abi.encode(1, 0x…010004, 0x…01)).
pub(crate) const ZK_ETH_ASSET: &str =
    "0x05e1c3ae4b9732444ae25217ac7666e46fa365fee1768de00c9fcb65532b7609";
/// The address ZKsync's contracts name ether by (`ETH_TOKEN_ADDRESS`).
pub(crate) const ZK_ETH_TOKEN: &str = "0x0000000000000000000000000000000000000001";
/// The native token vault's address on the chains, part of every asset id.
const ZK_L2_TOKEN_VAULT: &str = "0x0000000000000000000000000000000000010004";
/// The type of a transaction Ethereum asks a chain to run (`PRIORITY_OPERATION_L2_TX_TYPE`).
const ZK_PRIORITY_TX_TYPE: u128 = 255;
/// Ethereum's Bridgehub, which names each chain's contract by chain id, and its two names for
/// that lookup: `getZKChain(uint256)` now, `getHyperchain(uint256)` before 2025 (still served).
pub const ZK_BRIDGEHUB: &str = "0x303a465b659cbb0ab36ee643ea362c509eeb5213";
pub const BRIDGEHUB_GET_ZK_CHAIN: &str = "0xe680c4c1";
pub const BRIDGEHUB_GET_HYPERCHAIN: &str = "0xdead6f7f";

/// What a base-token deposit record says: the chain, the depositor, whether the base token is
/// ether, and what the deposit minted.
struct Base {
    chain_id: u64,
    from: Address,
    ether: bool,
    minted: u128,
}

fn chain_id(topic: &str) -> Option<u64> {
    u64::try_from(word_u128(topic)?).ok()
}

fn base(l: &Value) -> Option<Base> {
    let t = topics(l);
    let sig = t.first()?.to_ascii_lowercase();
    let w = words(l)?;
    if t.len() != 3 || w.len() != 2 {
        return None;
    }
    let ether = match sig.as_str() {
        ZK_BASE_DEPOSIT => w[0] == ZK_ETH_ASSET,
        ZK_BASE_DEPOSIT_V24 => hex::encode(bytes20(&w[0])?) == ZK_ETH_TOKEN[2..],
        _ => return None,
    };
    Some(Base {
        chain_id: chain_id(t[1])?,
        from: word_address(Chain::Ethereum, t[2])?,
        ether,
        minted: word_u128(&w[1])?,
    })
}

/// A chain's request for a transaction carrying ether and calling nothing: the sender there
/// (an Ethereum contract's alias), the recipient, the value, what it mints and where what the
/// fee does not use is refunded.
struct Priority {
    contract: Address,
    index: u32,
    from: String,
    to: String,
    value: u128,
    minted: u128,
    refund: String,
}

fn priority(l: &Value) -> Option<Priority> {
    let t = topics(l);
    if t.len() != 1 || !t[0].eq_ignore_ascii_case(ZK_PRIORITY_REQUEST) {
        return None;
    }
    let data = data_bytes(l)?;
    let small = |b: &[u8]| usize::try_from(u128_of(b)?).ok();
    let tx = small(data.get(96..128)?)?;
    let word = |i: usize| data.get(tx.checked_add(i * 32)?..tx.checked_add(i * 32 + 32)?);
    let address = |i: usize| {
        let w = word(i)?;
        w[..12]
            .iter()
            .all(|b| *b == 0)
            .then(|| format!("0x{}", hex::encode(&w[12..])))
    };
    // type, from, to, gas limit, gas per pubdata, max fee, max priority fee, paymaster,
    // nonce, value, reserved[4] (minted, refund recipient, 0, 0), then the offsets of data,
    // signature, factory deps, paymaster input and reserved dynamic, from the struct's start.
    if u128_of(word(0)?)? != ZK_PRIORITY_TX_TYPE {
        return None;
    }
    let calldata = tx.checked_add(small(word(14)?)?)?;
    if u128_of(data.get(calldata..calldata.checked_add(32)?)?)? != 0 {
        return None;
    }
    let (value, minted) = (u128_of(word(9)?)?, u128_of(word(10)?)?);
    if value == 0 || minted < value {
        return None;
    }
    Some(Priority {
        contract: Address::parse(Chain::Ethereum, l["address"].as_str()?).ok()?,
        index: u32::try_from(hex_u64(&l["logIndex"])?).ok()?,
        from: address(1)?,
        to: address(2)?,
        value,
        minted,
        refund: address(11)?,
    })
}

/// Whether the request is the one `b` minted for: the same depositor (an Ethereum contract
/// acts there by its alias) and the same minted amount.
fn pairs(b: &Base, n: &Priority) -> bool {
    n.minted == b.minted
        && (n.from == hex_address(&b.from)
            || ct_core::l1_to_l2_alias(&b.from).is_some_and(|a| a == n.from))
}

fn priority_fee(n: &Priority) -> DepositFee {
    let fee = n.minted - n.value;
    if fee == 0 {
        return DepositFee::default();
    }
    DepositFee {
        stated: Some(fee),
        unstated: false,
        refund_to: Some(n.refund.clone()),
    }
}

/// Ether into a chain whose currency is ether: the base-token record `l` and the one request
/// it pairs with, which pairs with no other base-token record.
pub(super) fn base_deposit(
    l: &Value,
    contract: &Address,
    index: u32,
    all: &[&Value],
) -> Option<BridgeDeposit> {
    let b = base(l)?;
    if !b.ether {
        return None;
    }
    let requests: Vec<Priority> = all
        .iter()
        .filter_map(|m| priority(m))
        .filter(|n| pairs(&b, n))
        .collect();
    let [n] = requests.as_slice() else {
        return None;
    };
    let bases = all
        .iter()
        .filter_map(|m| base(m))
        .filter(|x| pairs(x, n))
        .count();
    if bases != 1 {
        return None;
    }
    Some(BridgeDeposit {
        index,
        protocol: BridgeProtocol::Zksync,
        contract: contract.clone(),
        relay: None,
        depositor: Some(b.from),
        recipient: n.to.clone(),
        token: None,
        remote_token: None,
        amount: n.value,
        fee: priority_fee(n),
        arrival: None,
        withdrawal: None,
        to_chain: Some(ToChain {
            id: b.chain_id,
            contract: Some(n.contract.clone()),
            numbering: Default::default(),
        }),
        swap: None,
        wormhole: None,
    })
}

/// A request no base-token record pairs with (Era before the shared bridge): the chain's
/// contract records it alone.
pub(super) fn priority_deposit(l: &Value, all: &[&Value]) -> Option<BridgeDeposit> {
    let n = priority(l)?;
    if all.iter().filter_map(|m| base(m)).any(|b| pairs(&b, &n)) {
        return None;
    }
    Some(BridgeDeposit {
        index: n.index,
        protocol: BridgeProtocol::Zksync,
        contract: n.contract.clone(),
        relay: None,
        depositor: Some(Address::parse(Chain::Ethereum, &n.from).ok()?),
        recipient: n.to.clone(),
        token: None,
        remote_token: None,
        amount: n.value,
        fee: priority_fee(&n),
        arrival: None,
        withdrawal: None,
        to_chain: None,
        swap: None,
        wormhole: None,
    })
}

/// The asset id of Ethereum token `token` (lowercase `0x` hex).
pub(crate) fn token_asset_id(token: &[u8]) -> String {
    let mut b = [0u8; 96];
    b[31] = 1;
    b[44..64].copy_from_slice(&bytes20(ZK_L2_TOKEN_VAULT).expect("an address"));
    b[76..96].copy_from_slice(token);
    super::hex32(&keccak(&b))
}

fn deposit(
    index: u32,
    contract: &Address,
    depositor: Address,
    recipient: Address,
    token: Option<Address>,
    amount: u128,
    chain: Option<u64>,
) -> Option<BridgeDeposit> {
    (amount > 0).then(|| BridgeDeposit {
        index,
        protocol: BridgeProtocol::Zksync,
        contract: contract.clone(),
        relay: None,
        depositor: Some(depositor),
        recipient: hex_address(&recipient),
        token,
        remote_token: None,
        amount,
        fee: DepositFee::default(),
        arrival: None,
        withdrawal: None,
        to_chain: chain.map(|id| ToChain {
            id,
            contract: None,
            numbering: Default::default(),
        }),
        swap: None,
        wormhole: None,
    })
}

/// The vault's `BridgeBurn` of a deposit with a receiver (a base token's burn has none).
pub(super) fn bridge_burn(
    l: &Value,
    contract: &Address,
    index: u32,
    all: &[&Value],
) -> Option<BridgeDeposit> {
    let t = topics(l);
    let w = words(l)?;
    if t.len() != 4 || w.len() != 2 {
        return None;
    }
    let recipient = word_address(Chain::Ethereum, &w[0])?;
    if hex_address(&recipient) == format!("0x{}", "0".repeat(40)) {
        return None;
    }
    let asset = t[2].to_ascii_lowercase();
    let token = if asset == ZK_ETH_ASSET {
        None
    } else {
        // The asset is the token of the receipt's logs whose id it is.
        let mut emitters: Vec<String> = all
            .iter()
            .filter_map(|m| m["address"].as_str().map(str::to_ascii_lowercase))
            .collect();
        emitters.sort();
        emitters.dedup();
        let token = emitters
            .into_iter()
            .find(|e| bytes20(e).is_some_and(|b| token_asset_id(&b) == asset))?;
        Some(Address::parse(Chain::Ethereum, &token).ok()?)
    };
    deposit(
        index,
        contract,
        word_address(Chain::Ethereum, t[3])?,
        recipient,
        token,
        word_u128(&w[1])?,
        Some(chain_id(t[1])?),
    )
}

/// The shared bridge's token deposit before the vault (ether named by its address).
pub(super) fn deposit_v24(l: &Value, contract: &Address, index: u32) -> Option<BridgeDeposit> {
    let t = topics(l);
    let w = words(l)?;
    if t.len() != 4 || w.len() != 3 {
        return None;
    }
    let token = word_address(Chain::Ethereum, &w[1])?;
    deposit(
        index,
        contract,
        word_address(Chain::Ethereum, t[3])?,
        word_address(Chain::Ethereum, &w[0])?,
        (hex_address(&token) != ZK_ETH_TOKEN).then_some(token),
        word_u128(&w[2])?,
        Some(chain_id(t[1])?),
    )
}

/// The legacy bridge's token deposit, unless the vault records the same deposit.
pub(super) fn legacy_deposit(
    l: &Value,
    contract: &Address,
    index: u32,
    all: &[&Value],
) -> Option<BridgeDeposit> {
    let t = topics(l);
    let w = words(l)?;
    if t.len() != 4 || w.len() != 2 {
        return None;
    }
    let d = deposit(
        index,
        contract,
        word_address(Chain::Ethereum, t[2])?,
        word_address(Chain::Ethereum, t[3])?,
        Some(word_address(Chain::Ethereum, &w[0])?),
        word_u128(&w[1])?,
        None,
    )?;
    let burnt = all.iter().any(|m| {
        let mt = topics(m);
        mt.first()
            .is_some_and(|s| s.eq_ignore_ascii_case(ZK_BRIDGE_BURN))
            && Address::parse(Chain::Ethereum, m["address"].as_str().unwrap_or_default())
                .ok()
                .and_then(|c| bridge_burn(m, &c, 0, all))
                .is_some_and(|b| {
                    (&b.depositor, &b.recipient, &b.token, b.amount)
                        == (&d.depositor, &d.recipient, &d.token, d.amount)
                })
    });
    (!burnt).then_some(d)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::bridges::bridge_deposits;

    const ROUTER: &str = "0x8829ad80e425c646dab305381ff105169feece56";
    const VAULT: &str = "0xbed1eb542f9a5aa6419ff3deb921a372681111f6";
    const CHAIN: &str = "0x2edc71e9991a962c7fe172212d1aa9e50480fbb9";
    const OTHER: &str = "0x00000000000000000000000000000000000000aa";
    const USER: &str = "0xc6bef46812be1a6ae319fc6f8d9bff89a7cbf1b4";
    const USDT: &str = "0xdac17f958d2ee523a2206206994597c13d831ec7";

    fn word(x: u128) -> String {
        format!("{x:064x}")
    }

    fn addr_word(a: &str) -> String {
        format!("{:0>64}", &a[2..])
    }

    fn log(address: &str, index: u64, topics: &[String], data: &[String]) -> Value {
        json!({
            "address": address,
            "logIndex": format!("0x{index:x}"),
            "topics": topics.iter().map(|t| format!("0x{t}")).collect::<Vec<_>>(),
            "data": format!("0x{}", data.concat()),
        })
    }

    fn sig(s: &str) -> String {
        s[2..].to_string()
    }

    /// The asset router's record of `minted` ether into chain 2741 by `USER`.
    fn base_log(index: u64, asset: &str, minted: u128) -> Value {
        log(
            ROUTER,
            index,
            &[sig(ZK_BASE_DEPOSIT), word(2741), addr_word(USER)],
            &[asset[2..].to_string(), word(minted)],
        )
    }

    /// A chain's request: from `USER` to `USER`, `value`, minting `minted`, no calldata.
    fn request_log(contract: &str, index: u64, value: u128, minted: u128) -> Value {
        let mut tx = vec![word(255), addr_word(USER), addr_word(USER)];
        tx.extend((0..6).map(|_| word(0)));
        tx.extend([word(value), word(minted), addr_word(USER), word(0), word(0)]);
        tx.extend((19..24).map(|i| word(i * 32)));
        tx.extend((0..5).map(|_| word(0)));
        let mut data = vec![word(1), word(2), word(0), word(0xa0), word(0xa0 + 24 * 32)];
        data.extend(tx);
        data.push(word(0));
        log(contract, index, &[sig(ZK_PRIORITY_REQUEST)], &data)
    }

    #[test]
    fn ether_is_the_one_request_its_record_pairs_with() {
        let logs = [
            base_log(1, ZK_ETH_ASSET, 1_000),
            request_log(CHAIN, 2, 900, 1_000),
        ];
        let [d] = bridge_deposits(&logs).try_into().unwrap();
        assert_eq!((d.index, d.amount, d.recipient.as_str()), (1, 900, USER));
        assert_eq!(d.fee.stated, Some(100));
        assert_eq!(d.fee.refund_to.as_deref(), Some(USER));
        let c = d.to_chain.unwrap();
        assert_eq!(c.id, 2741);
        assert_eq!(hex_address(&c.contract.unwrap()), CHAIN);
    }

    #[test]
    fn a_second_request_that_could_be_its_pair_leaves_neither() {
        // Another contract's request of the same depositor and minted amount: which one the
        // record minted for is not shown, so neither is read, alone or paired.
        let logs = [
            base_log(1, ZK_ETH_ASSET, 1_000),
            request_log(CHAIN, 2, 900, 1_000),
            request_log(OTHER, 3, 1_000, 1_000),
        ];
        assert_eq!(bridge_deposits(&logs), vec![]);
    }

    #[test]
    fn a_request_minting_another_currency_is_not_ether() {
        // Paired with a record of a base token other than ether: no deposit is read from it.
        let other_asset = token_asset_id(&bytes20(USDT).unwrap());
        let logs = [
            base_log(1, &other_asset, 1_000),
            request_log(CHAIN, 2, 900, 1_000),
        ];
        assert_eq!(bridge_deposits(&logs), vec![]);
    }

    #[test]
    fn a_request_no_record_pairs_with_is_read_alone() {
        let logs = [request_log(CHAIN, 7, 900, 1_000)];
        let [d] = bridge_deposits(&logs).try_into().unwrap();
        assert_eq!((d.index, hex_address(&d.contract)), (7, CHAIN.to_string()));
        assert_eq!(d.to_chain, None);
    }

    #[test]
    fn the_legacy_bridge_record_of_a_burnt_deposit_is_not_read_again() {
        let burn = |index, amount| {
            log(
                VAULT,
                index,
                &[
                    sig(ZK_BRIDGE_BURN),
                    word(324),
                    token_asset_id(&bytes20(USDT).unwrap())[2..].to_string(),
                    addr_word(USER),
                ],
                &[addr_word(USER), word(amount)],
            )
        };
        let token = log(USDT, 1, &[sig(crate::bridges::ERC20_TRANSFER)], &[]);
        let legacy = log(
            "0x57891966931eb4bb6fb81430e6ce0a03aabde063",
            4,
            &[
                sig(ZK_LEGACY_DEPOSIT),
                word(9),
                addr_word(USER),
                addr_word(USER),
            ],
            &[addr_word(USDT), word(500)],
        );
        let same = bridge_deposits(&[token.clone(), burn(2, 500), legacy.clone()]);
        assert_eq!(same.iter().map(|d| d.index).collect::<Vec<_>>(), vec![2]);
        assert_eq!(
            same[0].token.as_ref().map(hex_address).as_deref(),
            Some(USDT)
        );
        // A burn of another amount is another deposit: both are read.
        let other = bridge_deposits(&[token, burn(2, 400), legacy]);
        assert_eq!(
            other.iter().map(|d| d.index).collect::<Vec<_>>(),
            vec![2, 4]
        );
    }
}
