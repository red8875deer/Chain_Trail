//! Bridge deposits as a bridge contract records them on the chain the funds leave (ADR-0025).
//!
//! A deposit into a canonical bridge is recorded by an event of the bridge contract in the
//! deposit transaction's receipt: who deposited, who receives on the other chain, which
//! asset and how much. That record is an on-chain fact about what the contract recorded.
//! Which chain the bridge leads to comes from the contract's label (an attribution), and the
//! arrival on the other chain is a separate fact, read there (ADR-0026).
//!
//! A withdrawal from a rollup back to Ethereum is recorded the same way, by the rollup's own
//! bridge contracts (ADR-0027): it is a [`BridgeDeposit`] read on the rollup, with the
//! [`WithdrawalRef`] that Ethereum's portal or outbox knows it by.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::address::Address;
use crate::asset::Asset;
use crate::chain::Chain;

/// The bridge family whose event records the deposit (how the event was read).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeProtocol {
    /// OP Stack chains (OP Mainnet, Base, …): the L1 standard bridge's
    /// `ETHDepositInitiated` / `ERC20DepositInitiated`, or a deposit made at the portal
    /// itself (`TransactionDeposited`).
    OpStack,
    /// Arbitrum chains: a token gateway's `DepositInitiated`, or an ether deposit at the
    /// delayed inbox (`InboxMessageDelivered` with the bridge's `MessageDelivered` of kind 12).
    Arbitrum,
    /// Polygon PoS bridge: the predicates' `LockedEther` / `LockedERC20`.
    PolygonPos,
    /// Scroll: the L1 gateways' `DepositETH` / `DepositERC20` (ADR-0028).
    Scroll,
    /// Linea: the message service's `MessageSent` carrying ether without a call, or the token
    /// bridge's `BridgingInitiated` / `BridgingInitiatedV2` (ADR-0028).
    Linea,
    /// Starknet: a StarkGate bridge's `Deposit` (ADR-0028).
    Starknet,
    /// Ronin: the mainchain gateway's `DepositRequested` (ADR-0028).
    Ronin,
    /// ZKsync: the shared bridge's records of a deposit into one of the chains Ethereum's
    /// Bridgehub serves, named by chain id, or the legacy bridge's and Era's own before it
    /// (ADR-0030).
    Zksync,
    /// Hop: an L1 bridge's `TransferSentToL2`, which names the chain by id but not the
    /// depositor (ADR-0031).
    Hop,
    /// Hop's CCTP bridge for USDC: `CCTPTransferSent`, which names the chain by id but not
    /// the depositor, read only with Circle's `DepositForBurn` of the rest for the recipient
    /// in the same receipt (ADR-0031).
    HopCctp,
    /// Synapse: the bridge's `TokenDeposit`, which names the chain by id but not the
    /// depositor (ADR-0032).
    Synapse,
    /// Synapse: the bridge's `TokenDepositAndSwap`, the same with a swap asked for on the
    /// other chain (ADR-0032).
    SynapseAndSwap,
}

impl BridgeProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            BridgeProtocol::OpStack => "OP Stack",
            BridgeProtocol::Arbitrum => "Arbitrum",
            BridgeProtocol::PolygonPos => "Polygon PoS",
            BridgeProtocol::Scroll => "Scroll",
            BridgeProtocol::Linea => "Linea",
            BridgeProtocol::Starknet => "StarkGate",
            BridgeProtocol::Ronin => "Ronin",
            BridgeProtocol::Zksync => "ZKsync",
            BridgeProtocol::Hop => "Hop",
            BridgeProtocol::HopCctp => "Hop CCTP",
            BridgeProtocol::Synapse => "Synapse",
            BridgeProtocol::SynapseAndSwap => "Synapse deposit-and-swap",
        }
    }
}

/// One deposit recorded by a bridge contract's event in a successful transaction.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BridgeDeposit {
    /// Log index of the event that records the deposit.
    pub index: u32,
    pub protocol: BridgeProtocol,
    /// The contract that emitted the event.
    pub contract: Address,
    /// A second contract whose event the record also rests on (Arbitrum ether deposits: the
    /// bridge's `MessageDelivered`, giving the message kind and sender).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<Address>,
    /// The depositor as the event names it. Arbitrum names the sender as it appears on the
    /// other chain: a contract's address is aliased there (see [`l1_to_l2_alias`]). `None`
    /// where the record does not name one (Hop, ADR-0031): the record is then a transfer's
    /// only by the rule for such records (TRACING.md §4.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depositor: Option<Address>,
    /// Who receives on the other chain, lowercase `0x` hex: a 20-byte address there, or on
    /// Starknet a 32-byte account address (all 64 digits).
    pub recipient: String,
    /// The token deposited on this chain; `None` for ether.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<Address>,
    /// The token on the other chain, when the event names it (OP Stack token deposits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_token: Option<String>,
    /// Base units of the deposited asset that the record says the recipient is to receive.
    #[serde(with = "decimal")]
    pub amount: u128,
    /// What the depositor also paid the bridge in the deposited asset for this deposit
    /// (ADR-0028); empty when the transfer into the bridge was `amount` itself.
    #[serde(default, skip_serializing_if = "DepositFee::is_empty")]
    pub fee: DepositFee,
    /// The transaction the deposit creates on the chain it goes to, derived from this
    /// receipt's own records (ADR-0026); `None` where this app cannot derive it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrival: Option<ArrivalRef>,
    /// A withdrawal from a rollup: what Ethereum's portal or outbox knows it by (ADR-0027).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawal: Option<WithdrawalRef>,
    /// The chain the deposit goes to, where one bridge serves several and its record names
    /// the chain by id (ZKsync's shared bridge, ADR-0030; Hop, ADR-0031).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_chain: Option<ToChain>,
    /// The swap the record asks for on the other chain (Hop, Synapse), as it states it;
    /// `None` where it asks for none. Records asking for different swaps are different
    /// deposits, even to the same recipient (ADR-0032).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap: Option<SwapAsk>,
}

/// A swap a deposit's record asks for on the chain it goes to (ADR-0032): what the record
/// states, not what happens there.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SwapAsk {
    /// Synapse: the indexes, in its pool there, of the token swapped from and the token
    /// swapped to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexes: Option<[u8; 2]>,
    /// The least the swap is to give, in base units of the token there (a decimal string: the
    /// record's 256-bit word).
    pub min_out: String,
    /// Until when the swap may be made, as recorded (a unix time; a decimal string).
    pub deadline: String,
}

/// A 32-byte word (64 hex digits, `0x` optional) as a decimal string.
pub fn word_decimal(word: &str) -> Option<String> {
    let word = word.strip_prefix("0x").unwrap_or(word);
    if word.len() != 64 || !word.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // Four 64-bit limbs, most significant first, divided by ten until zero.
    let mut limbs = [0u64; 4];
    for (i, l) in limbs.iter_mut().enumerate() {
        *l = u64::from_str_radix(&word[i * 16..i * 16 + 16], 16).ok()?;
    }
    let mut digits = Vec::new();
    while limbs.iter().any(|l| *l != 0) {
        let mut rem: u128 = 0;
        for l in limbs.iter_mut() {
            let cur = (rem << 64) | u128::from(*l);
            *l = (cur / 10) as u64;
            rem = cur % 10;
        }
        digits.push(b'0' + rem as u8);
    }
    if digits.is_empty() {
        return Some("0".into());
    }
    digits.reverse();
    String::from_utf8(digits).ok()
}

/// The chain a deposit goes to, as its record names it (ADR-0030).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToChain {
    /// The chain's id (EIP-155).
    pub id: u64,
    /// Where the recipient is named by that chain's own contract on Ethereum (its
    /// `NewPriorityRequest`) rather than by the recording contract: that contract, the one
    /// Ethereum's Bridgehub named for `id` at the deposit's block (checked when read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Address>,
}

/// Names of the mainnet chains ZKsync's Bridgehub serves on Ethereum, by chain id, as ZKsync's
/// own documentation lists them (`data/chains.json` of matter-labs/zksync-docs, MIT/Apache-2.0,
/// commit f806431): an attribution, not an on-chain fact. A deposit's chain id is the fact.
pub const ZKSYNC_CHAINS: [(u64, &str); 12] = [
    (232, "Lens Chain"),
    (320, "ZKcandy"),
    (324, "ZKsync Era Mainnet"),
    (325, "GRVT Mainnet"),
    (375, "zkXPLA"),
    (388, "Cronos zkEVM Mainnet"),
    (1345, "OpenZK Mainnet"),
    (2741, "Abstract Mainnet"),
    (36900, "ADI Network"),
    (50104, "Sophon Mainnet"),
    (51888, "Memento ZK Chain"),
    (543210, "Zero Network"),
];

/// The name ZKsync's documentation gives chain `id` ([`ZKSYNC_CHAINS`]).
pub fn zksync_chain_name(id: u64) -> Option<&'static str> {
    ZKSYNC_CHAINS
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, n)| *n)
}

/// Names of the chains Hop's Ethereum bridges send to, by chain id, as Hop's own SDK names
/// them (`packages/sdk/src/chains/networks/mainnet.ts` and `shared.ts` of hop-protocol/hop, MIT,
/// commit 3ae90ba): an attribution, not an on-chain fact. A deposit's chain id is the fact.
pub const HOP_CHAINS: [(u64, &str); 8] = [
    (10, "Optimism"),
    (100, "Gnosis"),
    (137, "Polygon"),
    (1101, "Polygon zkEVM"),
    (8453, "Base"),
    (42161, "Arbitrum One"),
    (42170, "Arbitrum Nova"),
    (59144, "Linea"),
];

/// Names of the chains Synapse deploys to, by chain id, as the directories of Synapse's own
/// deployment records name them (`deployments/<name>/.chainId` of synapsecns/synapse-contracts,
/// commit 60f1c25; mainnets other than Ethereum): an attribution, not an on-chain fact. A
/// deposit's chain id is the fact.
pub const SYNAPSE_CHAINS: [(u64, &str); 22] = [
    (10, "optimism"),
    (25, "cronos"),
    (56, "bsc"),
    (137, "polygon"),
    (250, "fantom"),
    (288, "boba"),
    (1088, "metis"),
    (1101, "zkevm"),
    (1284, "moonbeam"),
    (1285, "moonriver"),
    (2000, "dogechain"),
    (7700, "canto"),
    (8217, "klatyn"),
    (8453, "base"),
    (42161, "arbitrum"),
    (43114, "avalanche"),
    (53935, "dfk"),
    (59144, "linea"),
    (81457, "blast"),
    (534352, "scroll"),
    (1313161554, "aurora"),
    (1666600000, "harmony"),
];

/// The name the bridge's own list gives chain `id` of a deposit's record, and whose list that
/// is (an attribution; the id is the record's fact).
pub fn to_chain_name(protocol: BridgeProtocol, id: u64) -> Option<(&'static str, &'static str)> {
    let (list, source): (&[(u64, &str)], _) = match protocol {
        BridgeProtocol::Zksync => (&ZKSYNC_CHAINS, "ZKsync's documentation"),
        BridgeProtocol::Hop | BridgeProtocol::HopCctp => (&HOP_CHAINS, "Hop's SDK"),
        BridgeProtocol::Synapse | BridgeProtocol::SynapseAndSwap => {
            (&SYNAPSE_CHAINS, "Synapse's deployment records")
        }
        _ => return None,
    };
    list.iter()
        .find(|(i, _)| *i == id)
        .map(|(_, n)| (*n, source))
}

/// What a deposit also paid its bridge in the deposited asset, beyond what the recipient is to
/// receive (ADR-0028). The transfer into the bridge was `amount + fee` when the record states
/// the fee, and at least `amount` when it does not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DepositFee {
    /// The fee the record states: Linea's and StarkGate's message fee, an Arbitrum retryable
    /// ticket's deposit beyond its call value (submission and gas on Arbitrum), Hop's relayer
    /// fee (paid to the relayer on the other chain out of the deposited amount; by Hop's CCTP
    /// bridge, to Hop's fee collector on Ethereum in the same call).
    #[serde(default, skip_serializing_if = "Option::is_none", with = "decimal_opt")]
    pub stated: Option<u128>,
    /// The bridge took a fee the record does not state (Scroll's ether deposits: its messenger
    /// keeps the messaging fee and refunds the rest to the depositor in the same transaction).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unstated: bool,
    /// Where the record says what the fee does not use is refunded on the other chain
    /// (Arbitrum retryable tickets), lowercase `0x` hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refund_to: Option<String>,
}

impl DepositFee {
    pub fn is_empty(&self) -> bool {
        *self == DepositFee::default()
    }

    /// Whether a transfer of `transfer` into the bridge paid for a deposit of `amount` with
    /// this fee: exactly `amount` plus a stated fee, or at least `amount` when the fee is not
    /// stated.
    pub fn covers(&self, amount: u128, transfer: u128) -> bool {
        if self.unstated {
            return transfer >= amount;
        }
        amount.checked_add(self.stated.unwrap_or(0)) == Some(transfer)
    }
}

/// What a withdrawal from a rollup is known by on Ethereum, computed from the rollup's own
/// records (ADR-0027), never searched for by amount or time. The withdrawal is finalized on
/// Ethereum by the transaction in which `contract` records `id` as finalized (OP Stack: the
/// portal's `WithdrawalFinalized`; Arbitrum: the outbox's `OutBoxTransactionExecuted`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WithdrawalRef {
    /// Where it is finalized (Ethereum).
    pub chain: Chain,
    /// The portal (OP Stack) or outbox (Arbitrum) of the rollup, a protocol constant;
    /// lowercase `0x` hex.
    pub contract: String,
    /// OP Stack: the withdrawal hash, as the rollup's `MessagePassed` names it and this app
    /// recomputes from its fields. Arbitrum: the outbox position of `L2ToL1Tx`. A 32-byte
    /// word, lowercase `0x` hex.
    pub id: String,
    /// OP Stack withdrawals through the cross-domain messenger: the hash under which the
    /// Ethereum messenger relays the message (`RelayedMessage`), keccak256 of the message
    /// the withdrawal carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The transaction a deposit creates on another chain, as the protocol derives it from the
/// deposit's records (ADR-0026): OP Stack, the deposit transaction of the portal's
/// `TransactionDeposited` (its hash from the Ethereum block hash and log index); Arbitrum,
/// the ether deposit transaction of the inbox message (its hash from the message number).
/// Computed, never searched for by amount or time: a transaction found there under this hash
/// is that deposit's.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArrivalRef {
    /// The chain whose portal or bridge contract recorded the deposit (a protocol constant).
    pub chain: Chain,
    pub tx_hash: String,
}

/// What the chain a deposit went to shows for it, read there by its derived transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ArrivalOutcome {
    /// The funds reached the recipient there (a fact of that chain).
    Arrived(BridgeArrival),
    /// The transaction is there, but the funds did not reach the recipient (a failed relay or
    /// call): where they are instead is said.
    NotDelivered {
        chain: Chain,
        tx_hash: String,
        reason: String,
    },
    /// Not known: the transaction was not found there (not yet processed), or this app does
    /// not derive it for this bridge.
    Unknown { reason: String },
}

/// Funds a deposit brought to its recipient on the other chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeArrival {
    pub chain: Chain,
    pub tx_hash: String,
    pub block_height: u64,
    /// Unix seconds.
    pub time: u64,
    /// The recipient there.
    pub recipient: Address,
    /// What arrived: the chain's ether, or the token the bridge minted or released there.
    pub asset: Asset,
    #[serde(with = "decimal")]
    pub amount: u128,
    /// The event there that records the delivery (log index), when a contract passed the
    /// funds on (the OP Stack standard bridge's `ETHBridgeFinalized` or `ERC20BridgeFinalized`;
    /// for withdrawals, Ethereum's standard bridge's `ETHBridgeFinalized`, the portal's
    /// `WithdrawalFinalized` of a successful call, or Arbitrum's `BridgeCallTriggered`);
    /// `None` when the transaction itself carried them to the recipient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_index: Option<u32>,
    /// For a withdrawal from a rollup: the withdrawal this Ethereum transaction finalizes
    /// (ADR-0027).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawal: Option<Box<WithdrawalRef>>,
}

/// The address an L1 contract acts as on an Arbitrum or OP Stack chain: the address plus
/// `0x1111000000000000000000000000000000001111`, modulo 2^160. `None` for a non-Ethereum
/// address.
pub fn l1_to_l2_alias(address: &Address) -> Option<String> {
    const OFFSET: [u8; 20] = [
        0x11, 0x11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x11,
    ];
    let hex = address.as_str().strip_prefix("0x")?;
    let bytes = hex::decode(hex).ok().filter(|b| b.len() == 20)?;
    let mut out = [0u8; 20];
    let mut carry = 0u16;
    for i in (0..20).rev() {
        let s = u16::from(bytes[i]) + u16::from(OFFSET[i]) + carry;
        out[i] = (s & 0xff) as u8;
        carry = s >> 8;
    }
    Some(format!("0x{}", hex::encode(out)))
}

/// `u128` as a decimal string in JSON (wei do not fit a JavaScript number).
pub(crate) mod decimal {
    use super::*;

    pub fn serialize<S: Serializer>(v: &u128, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u128, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// `Option<u128>` as an optional decimal string in JSON.
pub(crate) mod decimal_opt {
    use super::*;

    pub fn serialize<S: Serializer>(v: &Option<u128>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(v) => s.serialize_str(&v.to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u128>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| s.parse().map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    /// The UI's copy of a list of chains (`app/ui/src/lib/bridge.ts`).
    fn ui_chains(name: &str) -> Vec<(u64, &'static str)> {
        let ui = include_str!("../../../app/ui/src/lib/bridge.ts");
        let start = ui
            .find(&format!("export const {name}"))
            .expect("the UI's list");
        let list = &ui[start..start + ui[start..].find("};").expect("its end")];
        list.lines()
            .filter_map(|l| {
                let (id, name) = l.trim().split_once(": \"")?;
                Some((id.parse().ok()?, name.strip_suffix("\",")?))
            })
            .collect()
    }

    #[test]
    fn the_ui_names_the_same_chains() {
        // `app/ui/src/lib/bridge.ts` keeps its own copy of the lists for the UI.
        assert_eq!(ui_chains("ZKSYNC_CHAINS"), ZKSYNC_CHAINS.to_vec());
        assert_eq!(ui_chains("HOP_CHAINS"), HOP_CHAINS.to_vec());
        assert_eq!(ui_chains("SYNAPSE_CHAINS"), SYNAPSE_CHAINS.to_vec());
        assert_eq!(
            to_chain_name(BridgeProtocol::SynapseAndSwap, 42161),
            Some(("arbitrum", "Synapse's deployment records"))
        );
        assert_eq!(
            serde_json::to_string(&BridgeProtocol::SynapseAndSwap).unwrap(),
            "\"synapse_and_swap\""
        );
        assert_eq!(zksync_chain_name(2741), Some("Abstract Mainnet"));
        assert_eq!(zksync_chain_name(1), None);
        assert_eq!(
            to_chain_name(BridgeProtocol::Hop, 100),
            Some(("Gnosis", "Hop's SDK"))
        );
        assert_eq!(
            to_chain_name(BridgeProtocol::HopCctp, 10),
            Some(("Optimism", "Hop's SDK"))
        );
        assert_eq!(
            serde_json::to_string(&BridgeProtocol::HopCctp).unwrap(),
            "\"hop_cctp\""
        );
        assert_eq!(
            to_chain_name(BridgeProtocol::Zksync, 324),
            Some(("ZKsync Era Mainnet", "ZKsync's documentation"))
        );
        assert_eq!(to_chain_name(BridgeProtocol::Hop, 324), None);
        assert_eq!(to_chain_name(BridgeProtocol::OpStack, 10), None);
    }

    use super::*;
    use crate::Chain;

    #[test]
    fn aliases_add_the_offset() {
        // The L1 cross-domain messenger of OP Mainnet and its alias, as the portal's
        // `TransactionDeposited` of block 26,587,501 names it.
        let a = Address::parse(
            Chain::Ethereum,
            "0x25ace71c97b33cc4729cf772ae268934f7ab5fa1",
        )
        .unwrap();
        assert_eq!(
            l1_to_l2_alias(&a).unwrap(),
            "0x36bde71c97b33cc4729cf772ae268934f7ab70b2"
        );
        // Wraps around past 2^160.
        let top = Address::parse(
            Chain::Ethereum,
            "0xffffffffffffffffffffffffffffffffffffffff",
        )
        .unwrap();
        assert_eq!(
            l1_to_l2_alias(&top).unwrap(),
            "0x1111000000000000000000000000000000001110"
        );
    }

    #[test]
    fn words_read_as_decimals() {
        let w = |h: &str| format!("{h:0>64}");
        assert_eq!(word_decimal(&w("0")).as_deref(), Some("0"));
        assert_eq!(word_decimal(&w("ff")).as_deref(), Some("255"));
        assert_eq!(
            word_decimal(&w(&format!("{:x}", u128::MAX))).unwrap(),
            u128::MAX.to_string()
        );
        // 2^256 - 1, beyond u128.
        assert_eq!(
            word_decimal(&"f".repeat(64)).as_deref(),
            Some("115792089237316195423570985008687907853269984665640564039457584007913129639935")
        );
        assert_eq!(
            word_decimal(&format!("0x{}", w("ff"))).as_deref(),
            Some("255")
        );
        assert_eq!(word_decimal("12"), None);
        assert_eq!(word_decimal(&"g".repeat(64)), None);
    }

    #[test]
    fn amounts_are_decimal_strings() {
        let d = BridgeDeposit {
            index: 1,
            protocol: BridgeProtocol::OpStack,
            contract: Address::parse(
                Chain::Ethereum,
                "0x99c9fc46f92e8a1c0dec1b1747d010903e884be1",
            )
            .unwrap(),
            relay: None,
            depositor: Some(
                Address::parse(
                    Chain::Ethereum,
                    "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e",
                )
                .unwrap(),
            ),
            recipient: "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e".into(),
            token: None,
            remote_token: None,
            amount: u128::MAX,
            fee: DepositFee {
                stated: Some(u128::MAX),
                unstated: false,
                refund_to: None,
            },
            arrival: None,
            to_chain: None,
            withdrawal: None,
            swap: None,
        };
        let j = serde_json::to_value(&d).unwrap();
        assert_eq!(j["amount"], u128::MAX.to_string());
        assert_eq!(j["fee"]["stated"], u128::MAX.to_string());
        assert_eq!(j["protocol"], "op_stack");
        assert_eq!(serde_json::from_value::<BridgeDeposit>(j).unwrap(), d);
        // No fee: nothing written.
        let plain = BridgeDeposit {
            fee: DepositFee::default(),
            ..d
        };
        assert!(serde_json::to_value(&plain).unwrap().get("fee").is_none());
        // No depositor named (Hop): nothing written, and read back as none.
        let unnamed = BridgeDeposit {
            depositor: None,
            protocol: BridgeProtocol::Hop,
            ..plain
        };
        let j = serde_json::to_value(&unnamed).unwrap();
        assert!(j.get("depositor").is_none());
        assert_eq!(j["protocol"], "hop");
        assert_eq!(serde_json::from_value::<BridgeDeposit>(j).unwrap(), unnamed);
    }

    #[test]
    fn a_fee_says_what_the_transfer_paid() {
        let none = DepositFee::default();
        assert!(none.covers(100, 100) && !none.covers(100, 101));
        let stated = DepositFee {
            stated: Some(5),
            ..DepositFee::default()
        };
        assert!(stated.covers(100, 105) && !stated.covers(100, 100));
        assert!(!stated.covers(u128::MAX, u128::MAX));
        let unstated = DepositFee {
            unstated: true,
            ..DepositFee::default()
        };
        assert!(unstated.covers(100, 100) && unstated.covers(100, 140));
        assert!(!unstated.covers(100, 99));
    }
}
