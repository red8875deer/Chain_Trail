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
}

impl BridgeProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            BridgeProtocol::OpStack => "OP Stack",
            BridgeProtocol::Arbitrum => "Arbitrum",
            BridgeProtocol::PolygonPos => "Polygon PoS",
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
    /// other chain: a contract's address is aliased there (see [`l1_to_l2_alias`]).
    pub depositor: Address,
    /// Who receives on the other chain: a 20-byte address there, lowercase `0x` hex.
    pub recipient: String,
    /// The token deposited on this chain; `None` for ether.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<Address>,
    /// The token on the other chain, when the event names it (OP Stack token deposits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_token: Option<String>,
    /// Base units of the deposited asset.
    #[serde(with = "decimal")]
    pub amount: u128,
    /// The transaction the deposit creates on the chain it goes to, derived from this
    /// receipt's own records (ADR-0026); `None` where this app cannot derive it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrival: Option<ArrivalRef>,
    /// A withdrawal from a rollup: what Ethereum's portal or outbox knows it by (ADR-0027).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawal: Option<WithdrawalRef>,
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

#[cfg(test)]
mod tests {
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
            depositor: Address::parse(
                Chain::Ethereum,
                "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e",
            )
            .unwrap(),
            recipient: "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e".into(),
            token: None,
            remote_token: None,
            amount: u128::MAX,
            arrival: None,
            withdrawal: None,
        };
        let j = serde_json::to_value(&d).unwrap();
        assert_eq!(j["amount"], u128::MAX.to_string());
        assert_eq!(j["protocol"], "op_stack");
        assert_eq!(serde_json::from_value::<BridgeDeposit>(j).unwrap(), d);
    }
}
