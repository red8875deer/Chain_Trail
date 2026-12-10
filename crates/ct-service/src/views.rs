//! Request and response shapes shared by the desktop app and `chaintrail serve`.
//!
//! These are the UI contract: `app/ui/src/api/types.ts` mirrors them. Amounts are base
//! units (sats) as integers; times are Unix seconds.

use std::collections::BTreeMap;

use ct_core::{AddressSummary, BlockRef, Chain, Confidence, EntityCategory};
use ct_trace::{Direction, GraphView, TraceReport};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct StatusView {
    pub version: String,
    /// The Bitcoin data source.
    pub provider: String,
    /// The data source of each account chain this build serves (Ethereum, Tron).
    pub account_sources: Vec<SourceView>,
    pub cache: Option<String>,
    pub labelled_addresses: usize,
    pub packs: usize,
    pub user_labels_dir: Option<String>,
    /// Problems found at startup that the app worked around (a damaged cache or label file).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    pub chain: Chain,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResolveRequest {
    pub query: String,
}

/// What the user pasted.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResolveView {
    Address {
        chain: Chain,
        address: String,
        /// Lookups and traces are available for this chain.
        supported: bool,
    },
    Transaction {
        /// Normalised id: Ethereum `0x…`, Bitcoin and Tron 64 hex characters.
        txid: String,
        /// Bitcoin and Tron ids look alike: the chain where the transaction was found.
        chain: Chain,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct LabelView {
    pub entity: String,
    pub category: EntityCategory,
    /// Human-readable category, e.g. "swap service".
    pub category_name: String,
    pub confidence: Confidence,
    pub pack: String,
    /// Where the label can be checked.
    pub source: String,
    pub as_of: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddressRequest {
    pub address: String,
    #[serde(default = "one")]
    pub pages: u32,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize)]
pub struct TxBrief {
    pub txid: String,
    pub height: Option<u64>,
    pub time: Option<u64>,
    /// Net change for the address, sats (negative = sent).
    pub net: i64,
    pub fee: u64,
    pub inputs: usize,
    pub outputs: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct AddressView {
    pub address: String,
    pub chain: Chain,
    pub summary: AddressSummary,
    /// Confirmed balance, sats.
    pub balance: u64,
    pub labels: Vec<LabelView>,
    pub transactions: Vec<TxBrief>,
    /// More transactions exist than were fetched.
    pub more: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TxRequest {
    pub txid: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShapeView {
    /// simple | coinbase | coinjoin | consolidation | batch_payout
    pub kind: String,
    pub description: String,
    /// Set when the shape suggests a service wallet.
    pub service_confidence: Option<Confidence>,
    /// Set for CoinJoins.
    pub coinjoin_confidence: Option<Confidence>,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangeView {
    pub output: u32,
    pub confidence: Confidence,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InputView {
    pub address: Option<String>,
    pub value: u64,
    pub script_type: Option<String>,
    pub prev_txid: Option<String>,
    pub prev_vout: u32,
    pub coinbase: bool,
    pub label: Option<LabelView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputView {
    pub index: u32,
    pub address: Option<String>,
    pub value: u64,
    pub script_type: String,
    pub label: Option<LabelView>,
    /// False for data (OP_RETURN) outputs.
    pub spendable: bool,
    pub spent: bool,
    pub spent_by: Option<String>,
    pub spent_height: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TxView {
    pub txid: String,
    pub block: Option<BlockRef>,
    pub fee: u64,
    pub vsize: u32,
    pub total_in: u64,
    pub total_out: u64,
    pub shape: ShapeView,
    pub change: Option<ChangeView>,
    pub peel: bool,
    pub inputs: Vec<InputView>,
    pub outputs: Vec<OutputView>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TraceRequest {
    pub txid: String,
    /// Start from this output only.
    pub vout: Option<u32>,
    /// Start from the outputs paying this address.
    pub to: Option<String>,
    pub direction: Direction,
    pub max_hops: Option<u32>,
    pub max_txs: Option<u32>,
    /// Ignore branches below this many sats (default: 0.1% of the start amount).
    pub min_sats: Option<u64>,
    /// Look up address activity to detect busy service wallets (default true).
    pub check_addresses: Option<bool>,
    /// Continue an earlier trace: follow only this many sats of the seed (its share).
    #[serde(default)]
    pub share_sats: Option<u64>,
    /// Continue an earlier trace whose funds were mixed in this transaction.
    #[serde(default)]
    pub mixed_in: Option<String>,
    /// Continue an earlier trace: that trace's seed ("txid", "txid:vout" or
    /// "txid → address"), recorded in the report's settings. A continuation of a
    /// continuation gives the whole chain from the first trace, " > " between seeds.
    #[serde(default)]
    pub continued_from: Option<String>,
    /// Trace as the chain stood at this block (a saved trace re-run at its recorded tip):
    /// later spends are ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_height: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceView {
    pub report: TraceReport,
    pub graph: GraphView,
    /// When the trace was run (unix seconds). Spend status is at most the cache's volatile
    /// lifetime (10 minutes) older.
    pub generated_at: u64,
    /// What the trace was made with (`None` in traces saved before it was recorded).
    #[serde(default)]
    pub data: Option<TraceData>,
}

/// What a trace was made with, so it can be checked and repeated: the app, the data source,
/// how far the chain had got, and exactly which label data was used (TRACING.md §1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceData {
    pub app_version: String,
    pub chain: Chain,
    /// The traced chain's data source (with its fallbacks).
    pub source: String,
    /// The chain tip when the trace finished: nothing the trace read is in a later block.
    /// `None`: the source did not say.
    pub tip_height: Option<u64>,
    /// Data came through the local cache (confirmed data is kept; spend status and address
    /// activity can be up to the cache's lifetime older than the trace).
    pub cached: bool,
    pub labels: LabelDataView,
    /// The trace was run as the chain stood at this block: later transactions were ignored
    /// (address activity counts and contract checks are still today's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_height: Option<u64>,
    /// The facts this trace read are kept under this id for "Verify facts" (ADR-0016), for
    /// this run of the app; a trace saved in a case keeps them in the case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

/// Check every fact a trace read against independent sources (ADR-0015/0016): a trace of
/// this app run (`evidence`, from its record), or a trace saved in a case (`case` + `trace`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VerifyRequest {
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub case: Option<String>,
    #[serde(default)]
    pub trace: Option<String>,
}

/// The outcome of a verification (as `ct_verify` gives it).
pub type VerificationView = ct_verify::Verification;

/// The settings as the app shows them: never the key itself.
#[derive(Debug, Clone, Serialize)]
pub struct SettingsView {
    pub alchemy_key_set: bool,
    /// Its last four characters, to tell keys apart.
    pub alchemy_key_end: Option<String>,
    /// After a change: what Alchemy said when the key was tried.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alchemy_check: Option<String>,
    pub infura_key_set: bool,
    pub infura_key_end: Option<String>,
    /// After a change: what Infura said when the key was tried.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub infura_check: Option<String>,
    pub trongrid_key_set: bool,
    pub trongrid_key_end: Option<String>,
    /// After a change: what TronGrid said when the key was tried.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trongrid_check: Option<String>,
    pub tronscan_key_set: bool,
    pub tronscan_key_end: Option<String>,
    /// After a change: what Tronscan said when the key was tried.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tronscan_check: Option<String>,
}

/// Save (or, empty, remove) the Infura key.
#[derive(Debug, Clone, Deserialize)]
pub struct SetInfuraKeyRequest {
    pub key: String,
}

/// Save (or, empty, remove) the Alchemy key.
#[derive(Debug, Clone, Deserialize)]
pub struct SetAlchemyKeyRequest {
    pub key: String,
}

/// Save (or, empty, remove) the TronGrid or the Tronscan key (one request type, two
/// commands).
#[derive(Debug, Clone, Deserialize)]
pub struct SetTronKeyRequest {
    pub key: String,
}

/// The label data in use: one digest for all of it and each pack's own.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LabelDataView {
    /// SHA3-256 over every pack's id and digest (`ct_labels::LabelIndex::digest`).
    pub digest: String,
    pub labelled_addresses: usize,
    pub packs: Vec<PackRef>,
}

/// One label pack as used by a trace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackRef {
    pub id: String,
    pub title: String,
    pub as_of: Option<String>,
    pub labels: usize,
    /// "built-in", "user" (the user's labels folder) or "extra" (a folder given at start).
    pub origin: String,
    /// The pack's file name (never its folder: case files and reports may be shared); for a
    /// built-in pack, its file in `data/labels`.
    pub file: Option<String>,
    /// SHA3-256 of the pack file.
    pub digest: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LabelLookupRequest {
    pub address: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackView {
    pub id: String,
    pub title: String,
    pub source: String,
    pub licence: String,
    pub as_of: Option<String>,
    pub labels: usize,
    pub origin: String,
    pub category: EntityCategory,
    pub confidence: Confidence,
    /// SHA3-256 of the pack file.
    pub digest: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddLabelRequest {
    pub address: String,
    pub entity: String,
    pub category: EntityCategory,
    pub confidence: Confidence,
    pub note: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OfacUpdateView {
    pub as_of: Option<String>,
    pub addresses: usize,
    pub entries: usize,
    pub unsupported: BTreeMap<String, usize>,
    pub reassigned: Vec<String>,
    pub invalid: Vec<String>,
    pub path: String,
}

// ---- Ethereum and Tron (account chains, ADR-0012) -------------------------------------------
//
// Amounts are base units of their asset as decimal strings (wei do not fit a JavaScript
// number); every asset says its symbol and decimals.

/// An asset as the UI shows it.
#[derive(Debug, Clone, Serialize)]
pub struct AssetView {
    pub symbol: String,
    pub decimals: u8,
    /// Token contract; `None` for the native coin.
    pub contract: Option<String>,
}

impl From<&ct_core::Asset> for AssetView {
    fn from(a: &ct_core::Asset) -> Self {
        AssetView {
            symbol: a.symbol.clone(),
            decimals: a.decimals,
            contract: a.contract.as_ref().map(ToString::to_string),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountTxRequest {
    pub chain: Chain,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferView {
    /// Position in the transaction.
    pub index: u32,
    pub kind: ct_core::TransferKind,
    pub from: String,
    pub to: String,
    pub from_label: Option<LabelView>,
    pub to_label: Option<LabelView>,
    pub asset: AssetView,
    #[serde(with = "ct_trace::account::report::units")]
    pub amount: u128,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountTxView {
    pub chain: Chain,
    pub hash: String,
    pub block: Option<ct_core::BlockRef>,
    pub success: bool,
    pub from: String,
    pub to: Option<String>,
    pub from_label: Option<LabelView>,
    pub to_label: Option<LabelView>,
    /// Fee in the native coin's base units.
    #[serde(with = "ct_trace::account::report::units")]
    pub fee: u128,
    pub fee_asset: AssetView,
    /// The selector or the name the source gave.
    pub method: Option<String>,
    /// The method decoded (Ethereum, ADR-0024): a fact only when `basis` is `verified_abi`.
    pub method_name: Option<MethodNameView>,
    pub transfers: Vec<TransferView>,
    /// The source lists no ether moved by contracts on this chain (ADR-0026): `transfers`
    /// lacks internal ones.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub internal_unlisted: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MethodNameView {
    pub selector: String,
    /// The function's name, e.g. `transfer`.
    pub name: String,
    /// Its full signature, e.g. `transfer(address,uint256)`.
    pub signature: String,
    pub basis: ct_core::MethodBasis,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountTraceRequest {
    pub chain: Chain,
    pub hash: String,
    /// The recipient whose funds are followed (forward) or traced back (backward).
    pub to: String,
    /// Token contract; `None` or empty for the native coin.
    #[serde(default)]
    pub token: Option<String>,
    pub direction: ct_trace::Direction,
    #[serde(default)]
    pub max_hops: Option<u32>,
    /// Most addresses whose history is read.
    #[serde(default)]
    pub max_addresses: Option<u32>,
    /// Most movements read of one address's history.
    #[serde(default)]
    pub max_history: Option<u32>,
    /// Minimum branch in base units of the seed asset (decimal string).
    #[serde(default)]
    pub min_units: Option<String>,
    #[serde(default)]
    pub rule: Option<ct_trace::account::AllocationRule>,
    #[serde(default)]
    pub check_addresses: Option<bool>,
    /// Continue an earlier trace: follow only this much (base units, decimal string).
    #[serde(default)]
    pub share_units: Option<String>,
    #[serde(default)]
    pub mixed_in: Option<String>,
    #[serde(default)]
    pub continued_from: Option<String>,
    /// Trace as the chain stood at this block (a saved trace re-run at its recorded tip):
    /// later movements are ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_height: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountTraceView {
    pub report: ct_trace::account::AccountTraceReport,
    pub graph: ct_trace::account::AccountGraphView,
    pub generated_at: u64,
    #[serde(default)]
    pub data: Option<TraceData>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountAddressRequest {
    pub chain: Chain,
    pub address: String,
    /// Continue from an earlier page (`next` of the previous view).
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountSummaryView {
    pub is_contract: bool,
    pub contract_name: Option<String>,
    /// Where the name comes from (`sourcify.dev`); `None`: the data source gave it.
    pub contract_name_source: Option<String>,
    pub tx_count: u64,
    pub token_transfer_count: u64,
    /// The counts are lower bounds: the source counted only this far.
    pub tx_count_at_least: bool,
    pub token_transfer_count_at_least: bool,
    /// Native balance in base units.
    #[serde(with = "ct_trace::account::report::units")]
    pub balance: u128,
    pub first_seen: Option<u64>,
    pub last_seen: Option<u64>,
}

/// One movement of the address, as its activity list shows it.
#[derive(Debug, Clone, Serialize)]
pub struct AddressTransferView {
    pub tx_hash: String,
    pub block_height: u64,
    pub time: u64,
    /// "in", "out" or "self" (the address paid itself) for this address.
    pub direction: String,
    pub counterparty: String,
    pub counterparty_label: Option<LabelView>,
    pub kind: ct_core::TransferKind,
    pub asset: AssetView,
    #[serde(with = "ct_trace::account::report::units")]
    pub amount: u128,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountAddressView {
    pub chain: Chain,
    pub address: String,
    pub native: AssetView,
    pub summary: AccountSummaryView,
    pub labels: Vec<LabelView>,
    /// Most recent movements of every asset, newest first.
    pub transfers: Vec<AddressTransferView>,
    /// Cursor for older movements; `None` when there are no more.
    pub next: Option<String>,
    /// Current token balances (first page only; `None` on later pages). Spam tokens are
    /// included: look-alikes of known tokens must be flagged where they are shown.
    pub tokens: Option<Vec<TokenBalanceView>>,
    /// Why the token balances could not be listed, when they could not.
    pub tokens_error: Option<String>,
}

/// One current token balance.
#[derive(Debug, Clone, Serialize)]
pub struct TokenBalanceView {
    pub asset: AssetView,
    /// Base units (decimal string in JSON).
    #[serde(with = "ct_trace::account::report::units")]
    pub amount: u128,
}
