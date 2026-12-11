//! Account-model value movements (Ethereum, Tron).
//!
//! Account chains have no coins to follow: an address holds a balance per asset, and value
//! moves by transfers between addresses. Tracing follows an address's own history of one
//! asset in order (`docs/decisions/0012-account-tracing.md`), so every movement carries its
//! exact position on the chain.

use serde::{Deserialize, Serialize};

use crate::address::Address;
use crate::amount::Amount;
use crate::asset::Asset;
use crate::chain::Chain;
use crate::utxo::BlockRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferKind {
    /// Top-level native transfer (the transaction's `value`).
    Native,
    /// Native transfer made by a contract during execution (trace / internal tx).
    Internal,
    /// Token transfer event (ERC-20 / TRC-20 `Transfer`).
    Token,
}

/// Where a movement sits on the chain: block, transaction position in the block, and the
/// movement's position in the transaction. Orders an address's history exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChainPosition {
    pub block_height: u64,
    /// Position of the transaction in its block.
    pub tx_index: u32,
    /// Position within the transaction (log index or trace index). Fees use 0 and come
    /// before the transaction's transfers.
    pub index: u32,
}

/// One movement of value between two accounts in a successful transaction. Always an
/// on-chain fact. Movements of failed transactions are never reported as transfers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Transfer {
    pub tx_hash: String,
    /// Position within the transaction (log index or trace index) so multiple transfers in
    /// one transaction stay distinct and ordered.
    pub index: u32,
    pub block_height: u64,
    /// Position of the transaction in its block (0 when the source does not say; then
    /// several transactions of one block keep the source's order).
    #[serde(default)]
    pub tx_index: u32,
    /// Unix seconds.
    pub time: u64,
    pub from: Address,
    pub to: Address,
    pub asset: Asset,
    pub amount: Amount,
    pub kind: TransferKind,
}

impl Transfer {
    pub fn position(&self) -> ChainPosition {
        ChainPosition {
            block_height: self.block_height,
            tx_index: self.tx_index,
            index: self.index.saturating_add(1),
        }
    }
}

/// A transaction fee paid in the native coin by the sender of a transaction (also when the
/// transaction failed). Fees lower the native balance without a transfer to anyone.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FeePayment {
    pub tx_hash: String,
    pub block_height: u64,
    #[serde(default)]
    pub tx_index: u32,
    pub time: u64,
    pub payer: Address,
    /// Native base units (wei, sun).
    pub amount: u128,
}

impl FeePayment {
    pub fn position(&self) -> ChainPosition {
        ChainPosition {
            block_height: self.block_height,
            tx_index: self.tx_index,
            index: 0,
        }
    }
}

/// Facts about an account-model address, as the data source reports them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSummary {
    pub address: Address,
    /// The address holds contract code (or is a Tron contract account).
    pub is_contract: bool,
    /// Name in the contract's verified source code, when the source has it. A fact about
    /// the code, not an attribution of who runs it.
    pub contract_name: Option<String>,
    /// Where `contract_name` came from (`sourcify.dev`, ADR-0024); `None` in recordings made
    /// before, whose names came with the data source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_name_source: Option<String>,
    /// Keccak-256 of the contract's code (`0x` + 64 hex digits), when the source reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_hash: Option<String>,
    /// Transactions sent by or to the address (native and contract calls), all time.
    pub tx_count: u64,
    /// Token transfers in or out, all time.
    pub token_transfer_count: u64,
    /// `tx_count` is a lower bound: the source counted only this far (busy-wallet bands).
    #[serde(default, skip_serializing_if = "is_false")]
    pub tx_count_at_least: bool,
    /// `token_transfer_count` is a lower bound, as for `tx_count_at_least`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub token_transfer_count_at_least: bool,
    /// Current native balance in base units.
    pub balance: u128,
    /// First and latest activity (Unix seconds), when the source says.
    pub first_seen: Option<u64>,
    pub last_seen: Option<u64>,
}

/// An address's current balance of one token, as the data source reports it now (not at the
/// time of a trace).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenBalance {
    pub asset: Asset,
    /// Base units.
    pub amount: u128,
}

/// One transaction on an account chain with every value movement in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountTx {
    pub chain: Chain,
    pub hash: String,
    /// `None` while unconfirmed.
    pub block: Option<BlockRef>,
    /// Position of the transaction in its block.
    pub tx_index: u32,
    pub from: Address,
    /// `None` for a contract creation.
    pub to: Option<Address>,
    /// Failed transactions pay their fee but move no value (`transfers` is then empty).
    pub success: bool,
    /// Fee paid by `from`, in native base units.
    pub fee: u128,
    /// Function called on a contract, when known (decoded name or 4-byte selector).
    pub method: Option<String>,
    /// Every value movement of the transaction: native, internal and token transfers.
    pub transfers: Vec<Transfer>,
    /// Deposits into canonical bridges recorded by the bridge contracts' events (ADR-0025;
    /// empty for failed transactions). `None`: not read (Tron, or read before they were).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_deposits: Option<Vec<crate::bridge::BridgeDeposit>>,
    /// The source lists no ether moved by contracts on this chain (Arbitrum One and OP
    /// Mainnet from Alchemy, ADR-0026): `transfers` holds the transaction's own ether
    /// transfer and token transfers, not internal ones.
    #[serde(default, skip_serializing_if = "is_false")]
    pub internal_unlisted: bool,
}

/// One page of an address's history of one asset, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HistoryPage {
    /// Transfers of the asset to or from the address (failed transactions excluded).
    pub transfers: Vec<Transfer>,
    /// For the native asset: fees the address paid, including for failed transactions and
    /// for transactions that moved only tokens. Empty for tokens.
    pub fees: Vec<FeePayment>,
    /// Opaque cursor for the next page; `None` when this is the last page.
    pub next: Option<String>,
    /// Native histories on chains whose source does not list internal transfers (ADR-0026):
    /// ether the address's balance shows moving that the page's transfers and fees do not.
    /// Empty when the balance agrees (or was not checked).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlisted: Vec<UnlistedNative>,
    /// Native movements of the address whose other side is not an address (Tron's Bancor
    /// exchanges, ADR-0039): stated, never followed. Empty for tokens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unaddressed: Vec<UnaddressedNative>,
}

/// The native coin moved between the address and something that is not an address, so a
/// trace cannot follow it (ADR-0039): TRX paid into or taken out of a Tron Bancor exchange
/// (`ExchangeCreateContract`, `ExchangeInjectContract`, `ExchangeWithdrawContract`,
/// `ExchangeTransactionContract`), whose other side is the exchange's pool. The transaction,
/// its block, the direction and the amount are facts read from the chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnaddressedNative {
    pub tx_hash: String,
    pub block_height: u64,
    /// Unix seconds.
    pub time: u64,
    /// `true`: it reached the address; `false`: it left it.
    pub inflow: bool,
    #[serde(with = "crate::bridge::decimal")]
    pub amount: u128,
    /// What it moved through, for people: "Bancor exchange 1".
    pub via: String,
}

/// Ether that moved to or from an address in a run of blocks without being listed: its
/// balance after `to_block` minus its balance before `from_block` differs from what the
/// listed transfers and fees add up to (ADR-0026). When or from whom is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlistedNative {
    pub from_block: u64,
    pub to_block: u64,
    /// `true`: more arrived than listed; `false`: more left than listed.
    pub inflow: bool,
    #[serde(with = "crate::bridge::decimal")]
    pub amount: u128,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The function a transaction called, decoded from its 4-byte selector (ADR-0024).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodName {
    /// The selector (`0x` + 8 hex digits).
    pub selector: String,
    /// Full signature, e.g. `transfer(address,uint256)`.
    pub signature: String,
    pub basis: MethodBasis,
}

impl MethodName {
    /// How the name is shown in text: a fact as the name; an inference as "probably …"
    /// with its basis.
    pub fn describe(&self) -> String {
        match &self.basis {
            MethodBasis::VerifiedAbi => format!(
                "{} ({}; in the called contract's verified source)",
                self.name(),
                self.signature
            ),
            MethodBasis::ProxyImplementation { implementation } => format!(
                "probably {} ({}; in the verified source of the proxy's current implementation {implementation}, which may not be the one it had then)",
                self.name(),
                self.signature
            ),
            MethodBasis::SignatureDatabase { others } => format!(
                "probably {} ({}; a signature database's name for {}{})",
                self.name(),
                self.signature,
                self.selector,
                match others {
                    0 => String::new(),
                    1 => "; 1 other name shares it".to_string(),
                    n => format!("; {n} other names share it"),
                }
            ),
        }
    }

    /// The function's name without its parameters.
    pub fn name(&self) -> &str {
        self.signature
            .split_once('(')
            .map_or(self.signature.as_str(), |(n, _)| n)
    }
}

/// Why a method name is believed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum MethodBasis {
    /// The called contract's verified ABI has this selector: a fact about its code.
    VerifiedAbi,
    /// The verified ABI of the proxy's current implementation has it (the implementation at
    /// the time of the transaction may have been another): an inference.
    ProxyImplementation { implementation: String },
    /// A signature database knows this name for the selector (`others`: how many other names
    /// share it): an inference.
    SignatureDatabase { others: u32 },
}

impl MethodBasis {
    /// The name is a fact about the called code, not an inference.
    pub fn is_fact(&self) -> bool {
        matches!(self, MethodBasis::VerifiedAbi)
    }
}

#[cfg(test)]
mod method_tests {
    use super::*;

    fn m(basis: MethodBasis) -> MethodName {
        MethodName {
            selector: "0xa9059cbb".into(),
            signature: "transfer(address,uint256)".into(),
            basis,
        }
    }

    #[test]
    fn method_names_say_what_they_rest_on() {
        let fact = m(MethodBasis::VerifiedAbi);
        assert_eq!(fact.name(), "transfer");
        assert!(fact.basis.is_fact());
        assert!(
            fact.describe()
                .starts_with("transfer (transfer(address,uint256)")
        );
        let proxy = m(MethodBasis::ProxyImplementation {
            implementation: "0x43506849d7c04f9138d1a2050bbf3a0c054402dd".into(),
        });
        assert!(proxy.describe().starts_with("probably transfer"));
        assert!(!proxy.basis.is_fact());
        let db = m(MethodBasis::SignatureDatabase { others: 2 });
        assert!(
            db.describe().contains("2 other names share it"),
            "{}",
            db.describe()
        );
        let json = serde_json::to_string(&db.basis).unwrap();
        assert_eq!(json, r#"{"kind":"signature_database","others":2}"#);
    }
}
