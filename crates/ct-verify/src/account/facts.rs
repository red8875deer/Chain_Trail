//! What a second source says a transaction did, in a form every account-chain source can
//! give, and the interface of such a source.

use async_trait::async_trait;
use ct_core::{Chain, TransferKind};
use ct_providers::{ProviderError, Result};

/// One value movement: who paid whom, which asset, how much.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub kind: TransferKind,
    pub from: String,
    pub to: String,
    /// Token contract; `None` for the native coin.
    pub token: Option<String>,
    pub amount: u128,
}

/// Which kinds of movement a source can see in a transaction (a node without traces sees
/// no internal transfers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sees {
    pub native: bool,
    pub internal: bool,
    pub token: bool,
}

impl Sees {
    pub fn kind(&self, k: &TransferKind) -> bool {
        match k {
            TransferKind::Native => self.native,
            TransferKind::Internal => self.internal,
            TransferKind::Token => self.token,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxFacts {
    pub block_height: u64,
    /// Unix seconds.
    pub time: Option<u64>,
    pub tx_index: Option<u32>,
    pub success: bool,
    /// The sender: the fee payer.
    pub from: Option<String>,
    /// Native base units.
    pub fee: Option<u128>,
    pub moves: Vec<Move>,
    pub sees: Sees,
    /// Internal transfers a source that does not see them confirms by an event the paying
    /// contract emits in the call that pays (OP Stack's L2 standard bridge,
    /// `ETHBridgeFinalized`; ADR-0026). They confirm a claimed transfer only: a history that
    /// does not list internal transfers is not expected to hold them.
    pub delivered: Vec<Move>,
    /// Bridge deposits the receipt records (ADR-0025), when this source reads them.
    pub deposits: Option<Vec<DepositFact>>,
    /// The native coin the transaction moved between its sender and something that is not
    /// an address (a Tron Bancor exchange's pool, ADR-0039), when this source reads it.
    pub unaddressed: Option<Vec<UnaddressedFact>>,
}

/// The native coin moved between an address and something that is not an address (a Tron
/// Bancor exchange's pool, ADR-0039), as a source reads it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnaddressedFact {
    pub owner: String,
    /// `true`: it reached `owner`.
    pub inflow: bool,
    pub amount: u128,
}

/// A bridge deposit as a source reads it from the receipt's events (ADR-0025). Addresses are
/// lowercase `0x` hex.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DepositFact {
    pub index: u32,
    pub contract: String,
    pub relay: Option<String>,
    /// `None` where the record names no depositor (Hop, ADR-0031).
    pub depositor: Option<String>,
    pub recipient: String,
    pub token: Option<String>,
    pub remote_token: Option<String>,
    pub amount: u128,
    /// The fee the record states, beyond `amount` (ADR-0028).
    pub fee: Option<u128>,
    /// The bridge took a fee its record does not state (ADR-0028).
    pub fee_unstated: bool,
    /// Where the record says the unused fee is refunded on the other chain.
    pub refund_to: Option<String>,
    /// A withdrawal from a rollup: what Ethereum knows it by (ADR-0027).
    pub withdrawal: Option<WithdrawalFact>,
    /// The chain the record names by id, where one bridge serves several (ZKsync, ADR-0030).
    pub chain_id: Option<u64>,
    /// The chain's contract whose request names the recipient, as Ethereum's Bridgehub names it
    /// for `chain_id` at the deposit's block (ADR-0030).
    pub chain_contract: Option<String>,
    /// The record is Synapse's `TokenDepositAndSwap` (ADR-0032).
    pub asks_swap: bool,
    /// The swap the record asks for on the other chain (Synapse's `TokenDepositAndSwap`, Hop's
    /// minimum and deadline; ADR-0032).
    pub swap: Option<SwapFact>,
    /// `chain_id` is in Wormhole's own numbering, not EIP-155's (ADR-0033).
    pub wormhole_numbering: bool,
    /// What a Wormhole record states in Wormhole's own terms (ADR-0033).
    pub wormhole: Option<WormholeFact>,
}

/// A Wormhole message as a source reads it (ADR-0033): its sequence, whether it is a
/// `TransferWithPayload`, its amounts in Wormhole's units, the token's decimals that scaled
/// them, a wrapped token's home (chain, lowercase `0x` 32-byte word), the payload's length and
/// keccak256, and the core's message fee at the block.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct WormholeFact {
    pub sequence: u64,
    pub with_payload: bool,
    pub amount: u128,
    pub fee: u128,
    pub decimals: u8,
    pub origin: Option<(u16, String)>,
    pub payload: Option<(u64, String)>,
    pub message_fee: Option<u128>,
}

/// A swap a deposit's record asks for: the pool's token indexes (Synapse), the least it is to
/// give and its deadline as recorded (decimal strings of 256-bit words).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SwapFact {
    pub indexes: Option<[u8; 2]>,
    pub min_out: String,
    pub deadline: String,
}

/// What Ethereum's portal or outbox knows a withdrawal by (ADR-0027): lowercase `0x` hex.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct WithdrawalFact {
    pub contract: String,
    pub id: String,
    pub message: Option<String>,
}

/// A range of blocks, both ends included. The times (Unix seconds) are those of the two end
/// blocks when known; a source that filters by time (Tronscan) uses them, or looks them up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from_block: u64,
    pub to_block: u64,
    pub from_time: Option<u64>,
    pub to_time: Option<u64>,
}

/// One movement of an address's history, as a source lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub tx_hash: String,
    pub block: u64,
    pub m: Move,
}

/// A fee an address paid (native histories), as a source lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFee {
    pub tx_hash: String,
    pub block: u64,
    pub amount: u128,
}

/// Every movement of one address in one asset within a span, as a source lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryFacts {
    /// Movements from or to the address, of the kinds in `sees`, in the span only.
    pub moves: Vec<Listed>,
    /// Native histories: the native coin moved between the address and something that is
    /// not an address (ADR-0039), by transaction and block, when the source lists it.
    pub unaddressed: Vec<(String, u64, UnaddressedFact)>,
    /// Fees the address paid (native histories, when `sees_fees`).
    pub fees: Vec<ListedFee>,
    pub sees: Sees,
    pub sees_fees: bool,
}

/// What the busy-wallet check counts (`ct_heuristics::account::service_from_account`: the
/// larger of the two).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    /// Transactions sent by or to the address.
    Transactions,
    /// Token transfers in or out.
    TokenTransfers,
}

/// A contract's verified source as a name source keeps it (Sourcify, ADR-0024).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedName {
    /// The name in the verified source.
    pub name: String,
    /// Keccak-256 of the chain code the source was matched to (`0x` + 64 hex digits).
    pub code_hash: String,
    /// Where the name comes from (`sourcify.dev`).
    pub source: String,
}

#[async_trait]
pub trait FactSource: Send + Sync {
    fn name(&self) -> &str;
    fn chain(&self) -> Chain;
    /// The transaction as this source sees it. `Ok(None)` only when the source can tell the
    /// transaction is not on its chain (`block`: the block the trace's data names), never
    /// because its history does not reach that far (that is an error).
    async fn tx(&self, hash: &str, block: Option<u64>) -> Result<Option<TxFacts>>;
    /// Whether the address holds contract code now.
    async fn is_contract(&self, address: &str) -> Result<bool>;
    /// Every movement of `address` in `token` (`None`: the native coin, with its internal
    /// transfers and the fees it paid) within `span`. `Unsupported` from a source that cannot
    /// list histories; an error, never a short list, when it cannot list all of it.
    async fn history(
        &self,
        address: &str,
        token: Option<&str>,
        span: Span,
    ) -> Result<HistoryFacts> {
        let _ = (address, token, span);
        Err(ProviderError::Unsupported(format!(
            "{}: address histories",
            self.name()
        )))
    }
    /// The native balance of `address` at the end of block `block` (archive state).
    /// `Unsupported` from a source that cannot read past balances.
    async fn balance_at(&self, address: &str, block: u64) -> Result<u128> {
        let _ = (address, block);
        Err(ProviderError::Unsupported(format!(
            "{}: balances",
            self.name()
        )))
    }
    /// The balance of `address` in `token` at the end of block `block` (its contract's
    /// `balanceOf`, archive state).
    async fn token_balance_at(&self, address: &str, token: &str, block: u64) -> Result<u128> {
        let _ = (address, token, block);
        Err(ProviderError::Unsupported(format!(
            "{}: token balances",
            self.name()
        )))
    }
    /// How many transactions `address` had sent by the end of block `block` (its nonce).
    async fn nonce_at(&self, address: &str, block: u64) -> Result<u64> {
        let _ = (address, block);
        Err(ProviderError::Unsupported(format!(
            "{}: nonces",
            self.name()
        )))
    }
    /// Keccak-256 of the address's code now (`None`: no contract code). `Unsupported` from a
    /// source that cannot read code.
    async fn code_hash(&self, address: &str) -> Result<Option<String>> {
        let _ = address;
        Err(ProviderError::Unsupported(format!(
            "{}: contract code",
            self.name()
        )))
    }
    /// The verified source of the contract at `address`, when this source can look names up
    /// (`None`: no verified source for it).
    async fn verified_name(&self, address: &str) -> Result<Option<VerifiedName>> {
        let _ = address;
        Err(ProviderError::Unsupported(format!(
            "{}: contract names",
            self.name()
        )))
    }
    /// What the event at log `index` of transaction `hash` records as delivered when it is an
    /// OP Stack L2 standard bridge's `ETHBridgeFinalized` or `ERC20BridgeFinalized` (ADR-0026);
    /// `None` when that log is not one.
    /// The logs of transaction `hash`'s receipt (ADR-0027: a withdrawal's finalization on
    /// Ethereum, read by the verifier's own decoder). `Unavailable` when there is no receipt.
    async fn receipt_logs(&self, hash: &str) -> Result<Vec<serde_json::Value>> {
        let _ = hash;
        Err(ProviderError::Unsupported(format!(
            "{}: receipt logs",
            self.name()
        )))
    }
    async fn bridge_delivery(&self, hash: &str, index: u32) -> Result<Option<Delivery>> {
        let _ = (hash, index);
        Err(ProviderError::Unsupported(format!(
            "{}: bridge deliveries",
            self.name()
        )))
    }
    /// Whether `address` had at least `n` movements of this kind up to block `to_block`
    /// (included). `Unsupported` from a source that cannot count.
    async fn activity_at_least(
        &self,
        address: &str,
        kind: Activity,
        n: u64,
        to_block: u64,
    ) -> Result<bool> {
        let _ = (address, kind, n, to_block);
        Err(ProviderError::Unsupported(format!(
            "{}: activity counts",
            self.name()
        )))
    }
}

/// A delivery an OP Stack L2 standard bridge's event records. Addresses lowercase `0x` hex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub to: String,
    pub amount: u128,
    /// The token there; `None` for ether.
    pub token: Option<String>,
}

/// The last 20 bytes of a 32-byte hex word (an indexed address topic).
pub(crate) fn word_address(word: &str) -> Option<[u8; 20]> {
    let w = word.trim_start_matches("0x");
    if w.len() != 64 || !w[..24].bytes().all(|b| b == b'0') {
        return None;
    }
    hex::decode(&w[24..]).ok()?.try_into().ok()
}

/// A hex number (with or without `0x`) as u128; `None` if it does not fit.
pub(crate) fn hex_u128(s: &str) -> Option<u128> {
    let s = s.trim_start_matches("0x");
    let s = s.trim_start_matches('0');
    if s.is_empty() {
        return Some(0);
    }
    if s.len() > 32 {
        return None;
    }
    u128::from_str_radix(s, 16).ok()
}
